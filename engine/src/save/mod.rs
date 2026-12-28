//! Save reviewed changes one file at a time. Never write into a source file.
//! Before atomic exchange we relinquish the tempfile's automatic cleanup: its
//! path will hold the original and must survive an error, a panic or a crash.
//! Once the update is verified, a compact undo record takes its place.
#[cfg(all(test, target_os = "linux"))]
mod crash;
mod journal;
mod plan;
pub mod storage;
mod undo;
pub use journal::{Journal, Phase, Record, journals, latest_interruption, settle};
pub use plan::{Item, Mode, Plan, Step};
pub use undo::Undo;

use crate::{
    media::{self, Stamp},
    tag,
    tools::Cancel,
};
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use storage::{matches, parent, sync_dir};

#[derive(Debug)]
pub struct Report {
    pub journal: PathBuf,
    pub completed: Vec<(PathBuf, PathBuf)>,
    pub error: Option<String>,
}

type StageFile =
    fn(&media::Track, &crate::edit::Patch, &mut tempfile::NamedTempFile, &Cancel) -> Result<()>;

fn perform(
    stage: StageFile,
    step: &Step,
    index: usize,
    j: &mut Journal,
    cancel: &Cancel,
    report: &mut impl FnMut(&Record),
) -> Result<()> {
    let t = &step.item.track;
    let update = j.records[index].update;
    cancel.check()?;
    t.stamp.check(&t.path)?;
    if update {
        storage::direct(t)?;
    }
    // An edit that keeps the size and modification time leaves no trace on
    // Windows, so nobody may write from before staging until the exchange.
    let _hold = update.then(|| storage::hold(&t.path)).transpose()?;
    t.stamp.check(&t.path)?;
    #[cfg(target_os = "linux")]
    if update {
        step.reviewed.check_direct()?;
    } else {
        step.reviewed.check()?;
    }
    let folder = storage::folder(&step.root, &step.destination, true)?;
    storage::local(&folder, update)?;
    ensure!(
        storage::device(&folder)? == step.device,
        "Output volume changed"
    );
    let staging_dir = storage::Stage::new(&folder)?;
    storage::space(&folder, step.required)?;
    let mut tmp = tag::temporary(&folder, &media::extension(&t.path))?;
    #[cfg(target_os = "linux")]
    if update {
        tmp.as_file().try_lock()?;
    }
    let staging = &mut j.records[index];
    staging.phase = Phase::Staging;
    staging.temporary = Some(tmp.path().to_path_buf());
    staging.prepared = Some(Stamp::read(tmp.path())?);
    j.persist(index)?;
    staging_dir.observe(&mut tmp, |_| report(&j.records[index]))?;
    stage(t, &step.item.patch, &mut tmp, cancel)?;
    if update {
        storage::preserve(t, &tmp)?;
        let undo = undo::record(&t.path, tmp.path(), &j.undo_path(index), cancel, |path| {
            j.register_scratch(index, path)
        })?;
        #[cfg(all(test, target_os = "linux"))]
        crash::stop("delta-published");
        #[cfg(target_os = "linux")]
        {
            j.records[index].scratch = None;
        }
        j.records[index].undo = Some(undo);
    }
    let prepared = Stamp::read(tmp.path())?;
    sync_dir(&folder)?;
    j.records[index].prepared = Some(prepared);
    j.records[index].phase = Phase::Prepared;
    j.persist(index)?;
    staging_dir.observe(&mut tmp, |_| report(&j.records[index]))?;
    cancel.check()?;
    t.stamp.check(&t.path)?;
    t.stamp.check(&step.source)?;
    ensure!(
        storage::canonicalize(&folder)? == folder,
        "Target folder changed"
    );
    prepared.check(tmp.path())?;
    if step.source != step.destination || !update {
        #[cfg(target_os = "linux")]
        storage::check_spelling(&step.destination)?;
        ensure!(
            storage::missing(&step.destination)?,
            "Destination appeared after review"
        );
    }
    if update {
        storage::direct(t)?;
        #[cfg(target_os = "linux")]
        {
            let record = &j.records[index];
            record.verify_versions(Phase::Prepared)?;
            let undo = record
                .undo
                .as_ref()
                .context("Missing verified undo record")?;
            undo.check_version(&step.source, &undo.before, cancel)?;
            undo.check_delta(&j.undo_path(index))?;
            cancel.check()?;
        }
    }
    let (_handle, temp) = tmp.keep()?;
    if update {
        storage::exchange(&step.source, &temp)?;
        #[cfg(all(test, target_os = "linux"))]
        crash::stop("exchanged");
        sync_dir(parent(&step.source)?)?;
        sync_dir(&folder)?;
        if !matches(&temp, t.stamp) || !matches(&step.source, prepared) {
            if matches(&step.source, prepared) {
                storage::exchange(&step.source, &temp)?;
                sync_dir(parent(&step.source)?)?;
            }
            anyhow::bail!("Source changed during exchange. Inspect the recovery entry.");
        }
        let swapped = &mut j.records[index];
        swapped.phase = Phase::Swapped;
        swapped.retained = Some(Stamp::read(&temp)?);
        if step.destination != step.source {
            j.persist(index)?;
            report(&j.records[index]);
            #[cfg(target_os = "linux")]
            {
                j.records[index].verify_versions(Phase::Swapped)?;
                ensure!(
                    matches(&step.source, prepared) && matches(&temp, t.stamp),
                    "The files changed during the rename"
                );
            }
            if let Err(error) = storage::publish(&step.source, &step.destination) {
                if matches(&step.source, prepared) && matches(&temp, t.stamp) {
                    storage::exchange(&step.source, &temp)?;
                    sync_dir(parent(&step.source)?)?;
                    sync_dir(&folder)?;
                    let record = &mut j.records[index];
                    record.phase = Phase::Restored;
                    record.retained = Some(Stamp::read(&temp)?);
                    #[cfg(all(test, target_os = "linux"))]
                    crash::stop("rolled-back");
                }
                return Err(error);
            }
            #[cfg(all(test, target_os = "linux"))]
            crash::stop("renamed");
            sync_dir(parent(&step.source)?)?;
        }
    } else {
        storage::publish(&temp, &step.destination)?;
    }
    sync_dir(&folder)?;
    ensure!(
        matches(&step.destination, prepared),
        "Published file changed. Inspect the recovery record."
    );
    let record = &mut j.records[index];
    #[cfg(target_os = "linux")]
    if update {
        record.verify_versions(Phase::Completed)?;
    }
    record.installed = Some(Stamp::read(&step.destination)?);
    record.phase = Phase::Completed;
    j.persist(index)?;
    report(&j.records[index]);
    #[cfg(target_os = "linux")]
    if update {
        j.records[index].verify_versions(Phase::Completed)?;
    }
    Ok(())
}

pub fn run(
    plan: Plan,
    base: &Path,
    cancel: &Cancel,
    report: impl FnMut(&Record),
) -> Result<Report> {
    run_with_stage(plan, base, cancel, report, tag::prepare_into)
}
fn run_with_stage(
    plan: Plan,
    base: &Path,
    cancel: &Cancel,
    mut report: impl FnMut(&Record),
    stage: StageFile,
) -> Result<Report> {
    cancel.check()?;
    let mut j = Journal::create(base, &plan)?;
    let mut result = Report {
        journal: j.path.clone(),
        completed: vec![],
        error: None,
    };
    for (index, step) in plan.steps.iter().enumerate() {
        match perform(stage, step, index, &mut j, cancel, &mut report)
            .with_context(|| step.item.track.title().to_string())
        {
            Ok(()) => {
                // The save stands even if the replaced file can't be removed
                // yet. Opening the journal tries again.
                let _ = j.tidy(index);
                result
                    .completed
                    .push((step.item.track.path.clone(), step.destination.clone()));
            }
            Err(e) => {
                let r = &mut j.records[index];
                let msg = format!("{e:#}");
                r.message = Some(msg.clone());
                #[cfg(target_os = "linux")]
                if r.update
                    && matches!(r.phase, Phase::Completed | Phase::Swapped)
                    && r.verify_versions(r.phase).is_err()
                {
                    // A callback or another writer changed one of the files.
                    // Leave both names intact and expose the retained bytes.
                    r.phase = Phase::Conflict;
                }
                if !matches!(
                    r.phase,
                    Phase::Completed | Phase::Swapped | Phase::Restored | Phase::Conflict
                ) {
                    r.phase = Phase::Failed;
                }
                j.persist(index)?;
                let _ = j.tidy(index);
                report(&j.records[index]);
                result.error = Some(msg);
                break;
            }
        }
    }
    Ok(result)
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux", windows)))]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    #[test]
    fn short_write_enospc_drops_the_private_stage_and_stops_before_the_next_track() -> Result<()> {
        short_write(false)?;
        short_write(true)
    }

    fn short_write(update: bool) -> Result<()> {
        let cancel = Cancel::default();
        let dir = tempfile::tempdir()?;
        let root = storage::canonicalize(dir.path())?;
        let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples");
        let mut items = Vec::new();
        for filename in ["01.flac", "02.flac"] {
            let path = root.join(filename);
            fs::copy(samples.join(filename), &path)?;
            let track = media::read(&path, &cancel)?;
            let mut patch = crate::edit::Patch::default();
            patch.put(&track.tags, "TITLE", vec!["Retitle".into()])?;
            items.push(Item { track, patch });
        }
        let out = root.join("copies");
        fs::create_dir(&out)?;
        let mode = if update {
            Mode::Update
        } else {
            Mode::Copies(out.clone())
        };
        let plan = Plan::build(items.clone(), mode, &cancel)?;
        let result = run_with_stage(
            plan,
            &root.join("operations"),
            &cancel,
            |_| {},
            |_, _, tmp, _| {
                tmp.write_all(&[1; 4096])?;
                Err(std::io::Error::from(std::io::ErrorKind::StorageFull).into())
            },
        )?;
        assert!(result.completed.is_empty());
        assert!(result.error.is_some());
        let j = Journal::open(&result.journal)?;
        assert_eq!(j.records[0].phase, Phase::Failed);
        assert!(storage::missing(j.records[0].temporary.as_ref().unwrap())?);
        assert_eq!(j.records[1].phase, Phase::Pending);
        assert_eq!(fs::read_dir(out)?.count(), 0);
        for i in items {
            i.track.stamp.check(&i.track.path)?;
        }
        Ok(())
    }
}
