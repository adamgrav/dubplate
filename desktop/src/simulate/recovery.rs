//! Use disposable, real APFS files. Open the journal afresh between actions,
//! as a second launch would, and check the visible bytes independently.
use super::*;
use dubplate_engine::{
    edit::Patch,
    save::{self, Item, Journal, Mode, Phase, Plan},
};
use std::{fs, os::unix::fs::MetadataExt, path::PathBuf};

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    Publish,
    Cancel,
    RaceAtSwap,
    OccupyOldName,
    ChangeInstalled,
    Restore,
    Extract,
    ChangeExtraction,
    Clean,
    Reopen,
    NewAlbum,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Debug)]
enum Stage {
    Ready,
    Installed,
    Changed,
    Restored,
    Cleaned,
}

pub(super) struct Recovery {
    _dir: tempfile::TempDir,
    root: PathBuf,
    journal: Option<PathBuf>,
    original: u64,
    stage: Stage,
    occupied: bool,
    raced: bool,
    extracted: bool,
    altered: bool,
}

const OTHER: &[u8] = b"created outside this operation";

impl Recovery {
    fn run(&mut self, action: Action) -> anyhow::Result<()> {
        use Action::*;
        use Stage::*;
        use anyhow::ensure;
        let old = self.root.join("01.wav");
        let new = self.root.join("Track 01.wav");
        let output = self.root.join("Extract.wav");
        let store = self.root.join("journal");
        let cancel = dubplate_engine::tools::Cancel::default();
        let wav = crate::tests::silent_wav();
        let before = self.stage;
        match action {
            Publish | Cancel | RaceAtSwap => {
                let item = Item {
                    track: media::read(&old, &cancel)?,
                    patch: Patch {
                        name: Some("Track 01.wav".into()),
                        ..Default::default()
                    },
                };
                let plan = Plan::build(vec![item], Mode::Update, &cancel)?;
                let result = save::run(plan, &store, &cancel, |entry| {
                    if entry.phase == Phase::Prepared && matches!(action, Cancel) {
                        cancel.cancel();
                    }
                    if entry.phase == Phase::Swapped && matches!(action, RaceAtSwap) {
                        fs::write(&new, OTHER).unwrap();
                    }
                })?;
                let success = matches!(action, Publish);
                ensure!(result.error.is_none() == success, "publication result");
                ensure!(
                    result.completed.len() == usize::from(success),
                    "publication count"
                );
                self.raced = matches!(action, RaceAtSwap);
                if success || self.raced {
                    self.stage = if success { Installed } else { Restored };
                    self.journal = Some(result.journal);
                } else {
                    ensure!(!new.exists(), "cancel left an output");
                    ensure!(
                        Journal::open(&result.journal)?.records[0].phase == Phase::Failed,
                        "cancel phase"
                    );
                }
            }
            OccupyOldName => {
                ensure!(!old.exists(), "old name should be free");
                fs::write(&old, OTHER)?;
                self.occupied = true;
            }
            ChangeInstalled => {
                fs::write(&new, OTHER)?;
                self.stage = Changed;
            }
            ChangeExtraction => {
                fs::write(&output, OTHER)?;
                self.altered = true;
            }
            NewAlbum => return Ok(()),
            _ => {
                let mut journal = Journal::open(self.journal.as_ref().unwrap())?;
                match action {
                    Restore => {
                        let allowed = self.stage == Installed && !self.occupied;
                        let result = journal.restore(0);
                        ensure!(
                            result.is_ok() == allowed,
                            "restore should succeed: {allowed}"
                        );
                        if allowed {
                            self.stage = Restored;
                            self.extracted = false;
                            self.altered = false;
                            if output.exists() {
                                fs::rename(&output, self.root.join("previous.wav"))?;
                            }
                        }
                    }
                    Extract => {
                        let result = journal.extract(0, &output, &cancel);
                        ensure!(
                            result.is_err() == self.extracted,
                            "extract must create a new file"
                        );
                        self.extracted = true;
                    }
                    Clean => {
                        let allowed = self.stage != Changed || (self.extracted && !self.altered);
                        let result = journal.cleanup(0);
                        ensure!(
                            result.is_ok() == allowed,
                            "cleanup should succeed: {allowed}"
                        );
                        if allowed {
                            self.stage = Cleaned;
                        }
                    }
                    Reopen => ensure!(
                        Journal::open(self.journal.as_ref().unwrap()).is_err(),
                        "journal lock"
                    ),
                    _ => unreachable!(),
                }
            }
        }
        ensure!(
            save::latest_interruption(&store)?.is_none(),
            "spurious interruption"
        );
        if self.extracted {
            ensure!(
                fs::read(output)? == if self.altered { OTHER } else { &wav },
                "extracted copy was replaced"
            );
        }
        if self.occupied {
            ensure!(fs::read(&old)? == OTHER, "old name was overwritten");
        }
        if self.raced {
            ensure!(
                fs::read(&new)? == OTHER,
                "competing publication was overwritten"
            );
        }
        let visible = if self.stage == Cleaned {
            before
        } else {
            self.stage
        };
        if visible == Changed {
            ensure!(fs::read(&new)? == OTHER, "newer file was replaced");
        }
        if visible == Installed {
            ensure!(
                fs::read(&new)? == wav && fs::metadata(&new)?.ino() != self.original,
                "missing publication"
            );
        }
        if matches!(visible, Ready | Restored) {
            ensure!(
                fs::read(&old)? == wav && fs::metadata(&old)?.ino() == self.original,
                "original changed"
            );
        }
        if let Some(path) = &self.journal {
            let journal = Journal::open(path)?;
            let record = &journal.records[0];
            let expected = match self.stage {
                Installed => Phase::Completed,
                Restored => Phase::Restored,
                Changed => Phase::Conflict,
                Cleaned => Phase::Cleaned,
                Ready => unreachable!(),
            };
            ensure!(
                record.phase == expected,
                "reopened {:?} instead of {expected:?}",
                record.phase
            );
            let backup = record.temporary.as_ref().unwrap();
            if self.stage == Cleaned {
                ensure!(!backup.exists(), "orphan after cleanup");
            } else {
                ensure!(fs::read(backup)? == wav, "retained bytes changed");
            }
        }
        Ok(())
    }
}

impl Model for Recovery {
    const ID: &'static str = "recovery";
    const DESCRIPTION: &'static str =
        "Rename, cancel, encounter newer files and recover with a reopened journal";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let path = root.join("01.wav");
        fs::write(&path, crate::tests::silent_wav()).unwrap();
        Ok(Self {
            _dir: dir,
            root,
            journal: None,
            original: fs::metadata(path).unwrap().ino(),
            stage: Stage::Ready,
            occupied: false,
            raced: false,
            extracted: false,
            altered: false,
        })
    }

    fn choices(s: &Value) -> Vec<Action> {
        use Action::*;
        if s["stage"] == "Ready" {
            return vec![Publish, Cancel, RaceAtSwap];
        }
        if s["stage"] == "Cleaned" {
            return vec![NewAlbum];
        }
        let mut choices = vec![Restore, Clean, Extract, Reopen, NewAlbum];
        if s["stage"] == "Installed" {
            choices.push(ChangeInstalled);
            if s["occupied"] == false {
                choices.push(OccupyOldName);
            }
        }
        if s["extracted"] == true && s["altered"] == false {
            choices.push(ChangeExtraction);
        }
        choices
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        if matches!(action, Action::NewAlbum) {
            *self = Self::start()?;
            return Ok(());
        }
        self.run(action)
            .map_err(|e| Failure::assert("recovery", e.to_string()))
    }

    fn observe(&self) -> Value {
        json!({"stage":self.stage, "occupied":self.occupied, "raced":self.raced,
            "extracted":self.extracted, "altered":self.altered})
    }
}
