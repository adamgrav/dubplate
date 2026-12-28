//! One append-only local journal per operation. An incomplete final line can
//! be ignored: the prior durable record contains both file identities.
use super::{
    Plan,
    storage::{self, matches, missing, parent},
    undo::{self, Undo},
};
use crate::{
    edit,
    media::{self, Stamp},
    tag,
    tools::Cancel,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Phase {
    Pending,
    Staging,
    Prepared,
    Swapped,
    Completed,
    Failed,
    Restoring,
    Restored,
    Cleaned,
    Conflict,
}
impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "Pending",
            Self::Staging => "Interrupted stage",
            Self::Prepared => "Prepared",
            Self::Swapped => "Interrupted swap",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Restoring => "Interrupted restore",
            Self::Restored => "Restored",
            Self::Cleaned => "Cleaned",
            Self::Conflict => "Changed on disk",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub index: usize,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub update: bool,
    pub original: Stamp,
    pub temporary: Option<PathBuf>,
    pub prepared: Option<Stamp>,
    pub phase: Phase,
    pub message: Option<String>,
    pub installed: Option<Stamp>,
    pub retained: Option<Stamp>,
    /// A separately verified copy of the retained version, if requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovered: Option<(PathBuf, Stamp)>,
    /// Describes undo data stored beside the journal. Updates from before it
    /// existed kept the whole original at `temporary` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Undo>,
    /// An unfinished undo delta or restore, before it takes its final role.
    #[cfg(target_os = "linux")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) scratch: Option<(PathBuf, Stamp)>,
    /// Cleanup was explicitly requested, but its final record isn't durable yet.
    #[cfg(target_os = "linux")]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    cleaning: bool,
}
impl Record {
    pub fn can_restore(&self) -> bool {
        self.update
            && (self.temporary.is_some() || self.undo.is_some())
            && matches!(
                self.phase,
                Phase::Completed | Phase::Swapped | Phase::Restoring
            )
    }
    pub fn can_extract(&self) -> bool {
        self.update
            && self.temporary.is_some()
            && self.retained.is_some()
            && matches!(
                self.phase,
                Phase::Completed | Phase::Restored | Phase::Swapped | Phase::Conflict
            )
    }
    pub fn can_clean(&self) -> bool {
        if self.temporary.is_none() {
            return self.undo.is_some() && matches!(self.phase, Phase::Completed | Phase::Conflict);
        }
        self.temporary.is_some()
            && (self.update && matches!(self.phase, Phase::Completed | Phase::Restored)
                || matches!(self.phase, Phase::Prepared | Phase::Staging)
                || self.phase == Phase::Conflict && self.can_extract() && self.recovered.is_some())
    }
    fn check_paths(&self) -> Result<()> {
        for p in [&self.source, &self.destination] {
            ensure!(
                p.is_absolute() && storage::canonicalize(parent(p)?)? == parent(p)?,
                "Journal folder moved"
            );
        }
        if let Some(tmp) = &self.temporary {
            ensure!(
                parent(tmp)? == parent(&self.destination)?
                    && tmp
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .starts_with(".dubplate-")
                    && tmp != &self.source
                    && tmp != &self.destination,
                "Unexpected recovery path"
            );
        }
        Ok(())
    }
    /// Finish or reverse an exchange that a crash left halfway.
    fn settle(&self) -> Result<()> {
        let (true, Some(tmp), Some(new)) = (self.update, &self.temporary, self.prepared) else {
            return Ok(());
        };
        if self.phase == Phase::Cleaned || !storage::unsettled(tmp) {
            return Ok(());
        }
        self.check_paths()?;
        let known = match self.undo.as_ref().and_then(|u| u.rebuilt) {
            Some(rebuilt) => [self.installed.unwrap_or(new), rebuilt],
            None => [self.original, new],
        };
        storage::settle(&self.source, tmp, known)
    }
    /// Whether the file at the destination still has the content this save
    /// wrote. Undoing a later save recreates that content in a new file.
    fn current(&self, undo: &Undo) -> Result<bool> {
        let Some(known) = self.installed.or(self.prepared) else {
            return Ok(false);
        };
        if matches(&self.destination, known) {
            return Ok(true);
        }
        Ok(
            Stamp::read(&self.destination).is_ok_and(|s| s.size == known.size)
                && undo::digest(&self.destination, &Cancel::default())? == undo.after,
        )
    }
    fn infer_undo(&self, undo: &Undo) -> Result<Phase> {
        self.check_paths()?;
        if let (Phase::Restoring | Phase::Restored, Some(rebuilt)) = (self.phase, undo.rebuilt) {
            let edited = self.installed.context("Missing file identity")?;
            return Ok(if matches(&self.source, rebuilt) {
                Phase::Restored
            } else if matches(&self.destination, edited) {
                Phase::Completed
            } else if matches(&self.source, edited) {
                Phase::Restoring
            } else {
                Phase::Conflict
            });
        }
        Ok(if self.current(undo)? {
            Phase::Completed
        } else {
            Phase::Conflict
        })
    }
    fn infer(&self) -> Result<Phase> {
        let phase = self.infer_by_identity()?;
        #[cfg(target_os = "linux")]
        if self.update {
            self.verify_versions(phase)?;
        }
        Ok(phase)
    }

    /// Rename changes ctime. Before a destructive action the remaining
    /// stamp fields are insufficient, especially after an interrupted swap.
    #[cfg(target_os = "linux")]
    pub(super) fn verify_versions(&self, phase: Phase) -> Result<()> {
        use Phase::*;
        if !matches!(phase, Prepared | Swapped | Completed | Restoring | Restored)
            || (phase == Restored && self.undo.is_none() && self.temporary.is_none())
        {
            return Ok(());
        }
        self.check_paths()?;
        storage::check_pair(&self.source, &self.destination)?;
        ensure!(
            media::extension(&self.source) == "flac"
                && media::extension(&self.destination) == "flac",
            "Only FLAC updates can be recovered on Linux"
        );
        let undo = self
            .undo
            .as_ref()
            .context("Missing verified Linux undo record")?;
        let cancel = Cancel::default();
        let (active, retained) = if phase == Restored || phase == Prepared {
            (&undo.before, &undo.after)
        } else {
            (&undo.after, &undo.before)
        };
        if phase != Prepared {
            let path = if phase == Completed {
                &self.destination
            } else {
                &self.source
            };
            undo.check_version(path, active, &cancel)?;
        }
        if let Some(tmp) = &self.temporary
            && !missing(tmp)?
        {
            undo.check_version(tmp, retained, &cancel)?;
        } else {
            ensure!(
                matches!(phase, Completed | Restored),
                "Missing staged or retained file"
            );
        }
        Ok(())
    }

    fn infer_by_identity(&self) -> Result<Phase> {
        use Phase::*;
        if let Some(undo) = &self.undo
            && (matches!(self.phase, Completed | Conflict)
                || matches!(self.phase, Restoring | Restored) && undo.rebuilt.is_some())
        {
            return self.infer_undo(undo);
        }
        if self.undo.is_some() && self.phase == Restored && matches(&self.source, self.original) {
            return Ok(Restored);
        }
        let (Some(tmp), Some(new)) = (&self.temporary, self.prepared) else {
            return Ok(self.phase);
        };
        if self.phase == Cleaned {
            return Ok(Cleaned);
        }
        self.check_paths()?;
        if self.phase == Staging {
            return if missing(tmp)? {
                Ok(Failed)
            } else if Stamp::read(tmp).is_ok_and(|s| s.device == new.device && s.inode == new.inode)
            {
                Ok(Staging)
            } else {
                Ok(Conflict)
            };
        }
        if self.phase == Failed && missing(tmp)? && !matches(&self.destination, new) {
            return Ok(Failed);
        }
        if !self.update {
            if matches(&self.destination, new) {
                if self
                    .installed
                    .is_some_and(|s| s.check(&self.destination).is_err())
                {
                    return Ok(Conflict);
                }
                return Ok(Completed);
            }
            if new.check(tmp).is_ok() {
                return Ok(Prepared);
            }
            if self.phase == Prepared && missing(tmp)? && missing(&self.destination)? {
                return Ok(Failed);
            }
            return Ok(Conflict);
        }
        if matches(tmp, self.original) {
            if self.retained.is_some_and(|s| s.check(tmp).is_err()) {
                return Ok(Conflict);
            }
            if matches(&self.destination, new) {
                if matches!(self.phase, Completed | Conflict)
                    && self
                        .installed
                        .is_some_and(|s| s.check(&self.destination).is_err())
                {
                    return Ok(Conflict);
                }
                return Ok(Completed);
            }
            if matches(&self.source, new) {
                return Ok(Swapped);
            }
        }
        if matches(tmp, new) {
            #[cfg(target_os = "linux")]
            if self.phase == Swapped && matches(&self.source, self.original) {
                // A failed publish swapped back before its acknowledgement.
                return Ok(Restored);
            }
            if matches!(self.phase, Restoring | Restored) && matches(&self.source, self.original) {
                return Ok(Restored);
            }
            if matches!(self.phase, Prepared | Failed) {
                return Ok(Prepared);
            }
        }
        Ok(Conflict)
    }
}

pub struct Journal {
    pub path: PathBuf,
    pub records: Vec<Record>,
    file: File,
}
impl Drop for Journal {
    fn drop(&mut self) {
        // File locks are shared by duplicated descriptors. Release explicitly
        // before reporting completion, including while a helper is spawning.
        let _ = self.file.unlock();
    }
}
impl Journal {
    pub fn into_records(mut self) -> Vec<Record> {
        std::mem::take(&mut self.records)
    }
    pub(super) fn create(base: &Path, plan: &Plan) -> Result<Self> {
        #[cfg(target_os = "linux")]
        storage::journal_dir(base)?;
        #[cfg(not(target_os = "linux"))]
        fs::create_dir_all(base)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let tmp = tempfile::Builder::new()
            .prefix(&format!("save-{now}-"))
            .suffix(".jsonl")
            .tempfile_in(base)?;
        let (file, path) = tmp.keep()?;
        file.try_lock()?;
        let mut journal = Self {
            path,
            records: vec![],
            file,
        };
        for (index, step) in plan.steps.iter().enumerate() {
            journal.records.push(Record {
                index,
                source: step.source.clone(),
                destination: step.destination.clone(),
                update: plan.update,
                original: step.item.track.stamp,
                temporary: None,
                prepared: None,
                phase: Phase::Pending,
                message: None,
                installed: None,
                retained: None,
                recovered: None,
                undo: None,
                #[cfg(target_os = "linux")]
                scratch: None,
                #[cfg(target_os = "linux")]
                cleaning: false,
            });
            journal.append(index)?;
        }
        journal.file.sync_all()?;
        storage::sync_dir(base)?;
        Ok(journal)
    }
    fn append(&mut self, index: usize) -> Result<()> {
        let mut bytes = serde_json::to_vec(&self.records[index])?;
        bytes.push(b'\n');
        // Windows cannot truncate a file opened for appending, so seek instead.
        // The lock keeps other writers out.
        let start = self.file.seek(SeekFrom::End(0))?;
        if let Err(e) = self.file.write_all(&bytes) {
            // Do not append a second event to part of a line after a short write.
            self.file.set_len(start)?;
            return Err(e.into());
        }
        Ok(())
    }
    pub(super) fn persist(&mut self, index: usize) -> Result<()> {
        self.append(index)?;
        self.file.sync_all()?;
        Ok(())
    }
    pub(super) fn undo_path(&self, index: usize) -> PathBuf {
        self.path.with_extension(format!("{index}.undo"))
    }
    pub(super) fn register_scratch(&mut self, _index: usize, _path: &Path) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            self.records[_index].scratch = Some((_path.into(), Stamp::read(_path)?));
            self.persist(_index)?;
        }
        Ok(())
    }

    /// These files have no committed content yet. Never unlink an unknown
    /// name, even in a private journal directory, after a process exit.
    #[cfg(target_os = "linux")]
    fn discard_scratch(&mut self, index: usize) -> Result<()> {
        let r = &self.records[index];
        let Some((path, stamp)) = &r.scratch else {
            return Ok(());
        };
        let delta = r.undo.is_none();
        let (dir, prefix) = if delta {
            (parent(&self.path)?, ".dubplate-delta-")
        } else {
            (parent(&r.destination)?, ".dubplate-")
        };
        ensure!(
            r.update
                && parent(path)? == dir
                && path != &r.destination
                && path != &r.source
                && path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .starts_with(prefix),
            "Unexpected unfinished recovery file"
        );
        storage::local(dir, true)?;
        let mut path = path.clone();
        // A crash between publishing the delta and marking the edit
        // prepared leaves the same inode at its final name.
        if delta && missing(&path)? {
            path = self.undo_path(index);
        }
        if !missing(&path)? {
            let _lock = storage::hold(&path)?;
            let now = Stamp::read(&path)?;
            ensure!(
                now.device == stamp.device && now.inode == stamp.inode,
                "Recovery file was replaced"
            );
            if let Some(undo) = &r.undo {
                r.verify_versions(Phase::Completed)?;
                undo.verify_rebuild(&r.destination, &self.undo_path(index))?;
            }
            now.check(&path)?;
            fs::remove_file(&path)?;
            storage::sync_dir(dir)?;
        }
        self.records[index].scratch = None;
        self.persist(index)
    }
    fn forget_undo(&mut self, index: usize) -> Result<()> {
        if self.records[index].undo.is_some() {
            let path = self.undo_path(index);
            if !missing(&path)? {
                #[cfg(target_os = "linux")]
                self.records[index]
                    .undo
                    .as_ref()
                    .unwrap()
                    .check_delta(&path)?;
                fs::remove_file(&path)?;
                storage::sync_dir(parent(&path)?)?;
            }
            self.records[index].undo = None;
        }
        Ok(())
    }
    /// Hold both names until the last whole copy is no longer needed.
    #[cfg(target_os = "linux")]
    fn verify_displaced(&self, index: usize) -> Result<(File, File)> {
        let r = &self.records[index];
        let tmp = r.temporary.as_ref().context("Missing displaced file")?;
        let installed = if r.phase == Phase::Completed {
            &r.destination
        } else {
            &r.source
        };
        let locks = (storage::hold(installed)?, storage::hold(tmp)?);
        let active = Stamp::read(installed)?;
        let retained = Stamp::read(tmp)?;
        r.verify_versions(r.phase)?;
        if r.phase == Phase::Completed {
            r.undo
                .as_ref()
                .context("Missing undo data")?
                .verify_rebuild(installed, &self.undo_path(index))?;
        }
        active.check(installed)?;
        retained.check(tmp)?;
        Ok(locks)
    }
    /// Remove the hidden file that a verified update or restore displaced.
    /// Leave anything whose identity isn't in the record.
    pub(super) fn tidy(&mut self, index: usize) -> Result<()> {
        #[cfg(target_os = "linux")]
        self.discard_scratch(index)?;
        let r = &self.records[index];
        let (Some(undo), Some(tmp)) = (&r.undo, &r.temporary) else {
            return Ok(());
        };
        if storage::unsettled(tmp) {
            // The displaced file still waits under another name.
            return Ok(());
        }
        let gone = missing(tmp)?;
        match r.phase {
            Phase::Completed | Phase::Restored => {}
            // A stage that never replaced anything has nothing to undo.
            Phase::Failed if gone => {
                self.forget_undo(index)?;
                return self.persist(index);
            }
            _ => return Ok(()),
        }
        if !gone {
            #[cfg(target_os = "linux")]
            let _locks = self.verify_displaced(index)?;
            let known = [
                Some(r.original),
                r.prepared,
                r.installed,
                r.retained,
                undo.rebuilt,
            ];
            ensure!(
                known.into_iter().flatten().any(|s| matches(tmp, s)),
                "The displaced file changed"
            );
            fs::remove_file(tmp)?;
            #[cfg(all(test, target_os = "linux"))]
            super::crash::stop(if r.phase == Phase::Restored {
                "restore-cleaned"
            } else {
                "displaced-removed"
            });
            storage::sync_dir(parent(tmp)?)?;
        }
        let restored = r.phase == Phase::Restored;
        let r = &mut self.records[index];
        r.temporary = None;
        r.retained = None;
        if let Some(undo) = &mut r.undo {
            undo.rebuilt = None;
        }
        if restored {
            self.forget_undo(index)?;
        }
        self.persist(index)
    }
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(fs::symlink_metadata(path)?.is_file(), "Not a journal file");
        #[cfg(target_os = "linux")]
        storage::local(path, false)?;
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        file.try_lock().context("Operation is still active")?;
        let mut input = BufReader::new(&file);
        let mut line = Vec::new();
        let mut records = Vec::new();
        let mut len = 0u64;
        loop {
            line.clear();
            if input.read_until(b'\n', &mut line)? == 0 {
                break;
            }
            if !line.ends_with(b"\n") {
                file.set_len(len)?;
                break;
            }
            len += line.len() as u64;
            let record: Record = serde_json::from_slice(&line)?;
            ensure!(record.index <= records.len(), "Invalid journal sequence");
            if record.index == records.len() {
                records.push(record)
            } else {
                let index = record.index;
                records[index] = record;
            }
        }
        let mut settled_copies = Vec::new();
        for r in &mut records {
            let previous = r.phase;
            if let Err(error) = r.settle() {
                r.message = Some(format!("{error:#}"));
            }
            r.phase = r.infer().unwrap_or(Phase::Conflict);
            // A crash can land after the no-replace rename or removal
            // but before its acknowledgement. Record the observed result
            // so the fast startup check won't keep reporting a pending copy.
            if !r.update
                && matches!(previous, Phase::Staging | Phase::Prepared)
                && matches!(r.phase, Phase::Completed | Phase::Failed)
            {
                if r.phase == Phase::Completed {
                    r.installed = Some(Stamp::read(&r.destination)?);
                    storage::sync_dir(parent(&r.destination)?)?;
                }
                settled_copies.push(r.index);
            }
            // An exchange can finish before its next journal record. Once
            // infer has matched both inodes, bind the post-rename ctimes to
            // their current roles. The old retained version changed sides.
            if r.update
                && let Some(tmp) = &r.temporary
                && !(r.undo.is_some() && missing(tmp).unwrap_or(false))
            {
                if r.phase == Phase::Restored
                    && matches!(previous, Phase::Restoring | Phase::Swapped)
                {
                    r.retained = Some(Stamp::read(tmp)?);
                    r.installed = Some(Stamp::read(&r.source)?);
                    r.recovered = None;
                } else if matches!(r.phase, Phase::Completed | Phase::Swapped)
                    && r.retained.is_none()
                {
                    r.retained = Some(Stamp::read(tmp)?);
                }
                // An exchange can precede both the retained stamp and a
                // subsequent conflict. Verify the original independently.
                #[cfg(target_os = "linux")]
                if r.phase == Phase::Conflict
                    && r.retained.is_none()
                    && matches(tmp, r.original)
                    && let Some(undo) = &r.undo
                    && undo
                        .check_version(tmp, &undo.before, &Cancel::default())
                        .is_ok()
                {
                    r.retained = Some(Stamp::read(tmp)?);
                }
            }
        }
        let mut journal = Self {
            path: path.to_path_buf(),
            records,
            file,
        };
        for index in settled_copies {
            journal.persist(index)?;
        }
        for index in 0..journal.records.len() {
            // Finish what a crash or a busy file prevented. The displaced
            // file stays recorded if this fails again.
            #[cfg(target_os = "linux")]
            if journal.records[index].cleaning {
                let r = &journal.records[index];
                // Never retry an unlink by name after a crash. Only finish
                // the bookkeeping if the authorized removal took place.
                if let Some(tmp) = &r.temporary
                    && missing(tmp)?
                {
                    r.check_paths()?;
                    storage::local(parent(tmp)?, r.update)?;
                    storage::sync_dir(parent(tmp)?)?;
                    journal.finish_cleanup(index)?;
                    continue;
                }
                journal.records[index].cleaning = false;
                journal.persist(index)?;
            }
            if let Err(error) = journal.tidy(index) {
                journal.records[index].message = Some(format!("Pending cleanup: {error:#}"));
            }
            // A whole retained version can still be restored without a
            // delta. Once it is gone, never offer an unusable restore.
            #[cfg(target_os = "linux")]
            {
                let path = journal.undo_path(index);
                let r = &mut journal.records[index];
                if r.phase == Phase::Completed
                    && r.temporary.is_none()
                    && let Some(undo) = &r.undo
                    && let Err(error) = undo.check_delta(&path)
                {
                    r.phase = Phase::Conflict;
                    r.message = Some(format!("Cannot use undo data: {error:#}"));
                }
            }
        }
        Ok(journal)
    }

    pub fn restore(&mut self, index: usize) -> Result<()> {
        #[cfg(target_os = "linux")]
        if self.records.get(index).is_some_and(|r| r.scratch.is_some()) {
            self.discard_scratch(index)?;
        }
        let r = self
            .records
            .get(index)
            .context("No such operation")?
            .clone();
        ensure!(
            r.can_restore() && r.infer()? == r.phase,
            "File or backup changed. Review recovery again."
        );
        if let Some(undo) = &r.undo
            && (r.phase == Phase::Completed || undo.rebuilt.is_some())
            && (!cfg!(target_os = "linux") || r.temporary.is_none() || undo.rebuilt.is_some())
        {
            self.revert(index)?;
            let _ = self.tidy(index);
            return Ok(());
        }
        let backup = r.temporary.clone().context("No retained original")?;
        let new = r.prepared.context("No installed copy")?;
        storage::local(parent(&r.source)?, true)?;
        let move_back = r.source != r.destination && r.phase == Phase::Completed;
        if move_back {
            ensure!(missing(&r.source)?, "The old name is occupied");
        }
        #[cfg(target_os = "linux")]
        let _locks = (
            storage::hold(if move_back { &r.destination } else { &r.source })?,
            storage::hold(&backup)?,
        );
        storage::available(if move_back { &r.destination } else { &r.source })?;
        storage::available(&backup)?;
        self.records[index].phase = Phase::Restoring;
        self.persist(index)?;
        if move_back {
            if let Err(error) = storage::publish(&r.destination, &r.source) {
                // A competing file can appear between preflight and the
                // no-replace rename. Nothing moved, so there is no unfinished
                // restore to resume and the original stamps still apply.
                self.records[index].phase = r.phase;
                self.persist(index)?;
                return Err(error);
            }
            storage::sync_dir(parent(&r.destination)?)?;
        }
        ensure!(
            matches(&r.source, new) && matches(&backup, r.original),
            "Interrupted restore. Check both file identities."
        );
        #[cfg(target_os = "linux")]
        r.verify_versions(Phase::Swapped)?;
        storage::exchange(&r.source, &backup)?;
        storage::sync_dir(parent(&r.source)?)?;
        storage::sync_dir(parent(&backup)?)?;
        ensure!(
            matches(&r.source, r.original) && matches(&backup, new),
            "Check the restored files"
        );
        #[cfg(target_os = "linux")]
        {
            r.verify_versions(Phase::Restored)?;
            drop(_locks);
        }
        let done = &mut self.records[index];
        done.phase = Phase::Restored;
        done.recovered = None;
        done.retained = Some(Stamp::read(&backup)?);
        done.installed = Some(Stamp::read(&r.source)?);
        done.message = None;
        self.persist(index)?;
        let _ = self.tidy(index);
        Ok(())
    }
    /// Rebuild the original from the installed file and its undo data, then
    /// swap it in. The edited file is only removed after that.
    fn revert(&mut self, index: usize) -> Result<()> {
        let cancel = Cancel::default();
        let r = self.records[index].clone();
        let moved = r.source != r.destination;
        storage::local(parent(&r.source)?, true)?;
        let _hold;
        #[cfg(target_os = "linux")]
        let _replacement;
        if r.phase == Phase::Completed {
            let undo = r.undo.as_ref().context("The undo data is missing")?;
            if moved {
                ensure!(missing(&r.source)?, "The old name is occupied");
            }
            _hold = Some(storage::hold(&r.destination)?);
            #[cfg(target_os = "linux")]
            {
                r.verify_versions(Phase::Completed)?;
                undo.check_delta(&self.undo_path(index))?;
            }
            let track = media::read(&r.destination, &cancel)?;
            storage::direct(&track)?;
            let folder = parent(&r.destination)?;
            storage::space(folder, r.original.size.saturating_add(1024 * 1024))?;
            #[cfg(not(target_os = "linux"))]
            ensure!(
                undo::digest(&r.destination, &cancel)? == undo.after,
                "The file changed after this save"
            );
            let mut tmp = tag::temporary(folder, &media::extension(&r.destination))?;
            self.register_scratch(index, tmp.path())?;
            #[cfg(target_os = "linux")]
            {
                _replacement = storage::hold(tmp.path())?;
            }
            undo::rebuild(
                &r.destination,
                &self.undo_path(index),
                tmp.as_file_mut(),
                &cancel,
            )?;
            #[cfg(all(test, target_os = "linux"))]
            super::crash::stop("restore-written");
            ensure!(
                undo::digest(tmp.path(), &cancel)? == undo.before,
                "The undo data does not match this file"
            );
            storage::preserve(&track, &tmp)?;
            let rebuilt = Stamp::read(tmp.path())?;
            let mut next = r.clone();
            next.phase = Phase::Restoring;
            next.temporary = Some(tmp.path().to_path_buf());
            next.installed = Some(track.stamp);
            next.retained = None;
            if let Some(undo) = &mut next.undo {
                undo.rebuilt = Some(rebuilt);
            }
            self.records[index] = next;
            self.persist(index)?;
            let (_file, temp) = tmp.keep()?;
            storage::sync_dir(folder)?;
            #[cfg(all(test, target_os = "linux"))]
            super::crash::stop("restore-ready");
            if moved {
                #[cfg(target_os = "linux")]
                self.records[index].verify_versions(Phase::Completed)?;
                if let Err(error) = storage::publish(&r.destination, &r.source) {
                    // Nothing moved, so there is no unfinished restore.
                    #[cfg(target_os = "linux")]
                    rebuilt.check(&temp)?;
                    fs::remove_file(temp)?;
                    #[cfg(target_os = "linux")]
                    storage::sync_dir(folder)?;
                    self.records[index] = r;
                    self.persist(index)?;
                    return Err(error);
                }
                storage::sync_dir(folder)?;
                #[cfg(all(test, target_os = "linux"))]
                super::crash::stop("restore-renamed");
            }
        } else {
            _hold = Some(storage::hold(&r.source)?);
            #[cfg(target_os = "linux")]
            {
                _replacement =
                    storage::hold(r.temporary.as_ref().context("Missing restored file")?)?;
            }
        }
        let r = self.records[index].clone();
        let temp = r.temporary.as_ref().context("No reconstructed original")?;
        let edited = r.installed.context("Missing file identity")?;
        let rebuilt = r
            .undo
            .as_ref()
            .and_then(|u| u.rebuilt)
            .context("Missing file identity")?;
        ensure!(
            matches(&r.source, edited) && matches(temp, rebuilt),
            "Interrupted restore. Check both file identities."
        );
        #[cfg(target_os = "linux")]
        r.verify_versions(Phase::Restoring)?;
        storage::exchange(&r.source, temp)?;
        #[cfg(all(test, target_os = "linux"))]
        super::crash::stop("restore-exchanged");
        storage::sync_dir(parent(&r.source)?)?;
        storage::sync_dir(parent(temp)?)?;
        ensure!(
            matches(&r.source, rebuilt) && matches(temp, edited),
            "Check the restored files"
        );
        #[cfg(target_os = "linux")]
        r.verify_versions(Phase::Restored)?;
        let done = &mut self.records[index];
        done.phase = Phase::Restored;
        done.retained = Some(Stamp::read(temp)?);
        done.installed = Some(Stamp::read(&r.source)?);
        done.message = None;
        self.persist(index)
    }
    /// Recover retained bytes without replacing either version. This still
    /// works when the installed file changed after another save.
    pub fn extract(&mut self, index: usize, path: &Path, cancel: &Cancel) -> Result<PathBuf> {
        let r = self.records.get(index).context("No such operation")?;
        ensure!(r.can_extract(), "No retained version is available");
        r.check_paths()?;
        let source = r.temporary.as_ref().context("Backup path missing")?;
        let stamp = r.retained.context("Missing backup identity")?;
        stamp
            .check(source)
            .context("The retained file has changed")?;
        let name = Path::new(path.file_name().context("Name the recovered copy")?);
        edit::check_relative(name)?;
        ensure!(
            media::extension(name) == media::extension(source),
            "Keep the original file extension"
        );
        let dir = storage::canonicalize(parent(path)?)?;
        let target = dir.join(name);
        ensure!(missing(&target)?, "Choose an unused filename");
        storage::writable(&dir)?;
        storage::local(&dir, false)?;
        storage::space(&dir, stamp.size.saturating_add(1024 * 1024))?;
        #[cfg(target_os = "linux")]
        let directory = storage::Directory::read(&dir)?;
        let mut tmp = tag::temporary(&dir, &media::extension(name))?;
        tag::exact_copy(source, &mut tmp, cancel)?;
        #[cfg(target_os = "linux")]
        {
            directory.check_stage(&mut tmp)?;
            storage::check_spelling(&target)?;
        }
        let prepared = Stamp::read(tmp.path())?;
        cancel.check()?;
        stamp.check(source)?;
        ensure!(storage::canonicalize(&dir)? == dir, "Output folder moved");
        prepared.check(tmp.path())?;
        tmp.persist_noclobber(&target)
            .context("Cannot publish recovered copy")?
            .sync_all()?;
        storage::sync_dir(&dir)?;
        ensure!(
            matches(&target, prepared),
            "Recovered copy changed during publication"
        );
        self.records[index].recovered = Some((target.clone(), Stamp::read(&target)?));
        self.persist(index)?;
        Ok(target)
    }
    /// Called only on an explicit cleanup action, never during startup or save.
    pub fn cleanup(&mut self, index: usize) -> Result<()> {
        #[cfg(target_os = "linux")]
        if self.records.get(index).is_some_and(|r| r.scratch.is_some()) {
            self.discard_scratch(index)?;
        }
        let r = self.records.get(index).context("No such operation")?;
        ensure!(
            r.can_clean() && r.infer()? == r.phase,
            "Recovery state changed. Reload before cleaning up."
        );
        let Some(backup) = &r.temporary else {
            self.forget_undo(index)?;
            self.records[index].phase = Phase::Cleaned;
            return self.persist(index);
        };
        #[cfg(target_os = "linux")]
        storage::local(parent(backup)?, r.update)?;
        #[cfg(target_os = "linux")]
        let _locks = (r.update && matches!(r.phase, Phase::Completed | Phase::Restored))
            .then(|| self.verify_displaced(index))
            .transpose()?;
        if let Some(retained) = r.retained {
            retained.check(backup)?;
        }
        if r.phase == Phase::Conflict {
            let (path, stamp) = r
                .recovered
                .as_ref()
                .context("Extract the retained version before cleanup")?;
            stamp
                .check(path)
                .context("Extracted copy moved or changed. Recover a fresh copy first.")?;
        }
        if r.phase == Phase::Restored && !matches(&r.source, r.original) {
            bail!("The restored file is no longer available");
        }
        let backup = backup.clone();
        #[cfg(target_os = "linux")]
        {
            self.records[index].cleaning = true;
            self.persist(index)?;
        }
        fs::remove_file(&backup)?;
        storage::sync_dir(parent(&backup)?)?;
        #[cfg(all(test, target_os = "linux"))]
        super::crash::stop("cleanup-removed");
        self.finish_cleanup(index)
    }

    fn finish_cleanup(&mut self, index: usize) -> Result<()> {
        self.forget_undo(index)?;
        #[cfg(target_os = "linux")]
        {
            self.records[index].cleaning = false;
            self.records[index].retained = None;
            self.records[index].temporary = None;
        }
        self.records[index].phase = Phase::Cleaned;
        self.persist(index)
    }
}

pub fn journals(base: &Path) -> Result<Vec<PathBuf>> {
    if !base.try_exists()? {
        return Ok(vec![]);
    }
    let mut list = Vec::new();
    for entry in fs::read_dir(base)? {
        let e = entry?;
        let name = e.file_name();
        let name = name.to_string_lossy();
        if e.file_type()?.is_file() && name.starts_with("save-") && name.ends_with(".jsonl") {
            list.push(e.path());
        }
    }
    list.sort();
    list.reverse();
    Ok(list)
}

/// Put files back in place after a crash during an exchange. A file can be
/// missing from its folder until then, so this runs at launch. Also remove
/// files that a finished save or restore had no time to remove. Returns how
/// many files were settled.
pub fn settle(base: &Path) -> Result<usize> {
    let mut count = 0;
    for path in journals(base)? {
        let mut pending = std::collections::HashSet::new();
        let mut copies = std::collections::HashSet::new();
        #[cfg(target_os = "linux")]
        let mut scratch = std::collections::HashSet::new();
        let mut displaced = std::collections::HashMap::new();
        for line in BufReader::new(File::open(&path)?).split(b'\n') {
            // History reports damaged journals. One in use can be unreadable.
            let Some(record) = line
                .ok()
                .and_then(|line| serde_json::from_slice::<Record>(&line).ok())
            else {
                break;
            };
            if !record.update {
                if matches!(record.phase, Phase::Staging | Phase::Prepared) {
                    copies.insert(record.index);
                } else {
                    copies.remove(&record.index);
                }
                continue;
            }
            #[cfg(target_os = "linux")]
            if record.scratch.is_some() || record.cleaning {
                scratch.insert(record.index);
            } else {
                scratch.remove(&record.index);
            }
            // Records from before undo data existed keep their originals.
            let finished =
                record.undo.is_some() && !matches!(record.phase, Phase::Conflict | Phase::Cleaned);
            displaced.insert(record.index, record.temporary.clone().filter(|_| finished));
            if let Some(tmp) = record.temporary {
                pending.insert(tmp);
            }
        }
        let displaced = displaced
            .into_values()
            .flatten()
            .any(|tmp| !missing(&tmp).unwrap_or(true));
        pending.retain(|tmp| storage::unsettled(tmp));
        #[cfg(target_os = "linux")]
        let displaced = displaced || !scratch.is_empty();
        if pending.is_empty() && !displaced && copies.is_empty() {
            continue;
        }
        // Opening settles. Another running copy of the app may hold the lock.
        let Ok(journal) = Journal::open(&path) else {
            continue;
        };
        #[cfg(target_os = "linux")]
        for r in &journal.records {
            ensure!(
                r.scratch.is_none(),
                "{}",
                r.message.as_deref().unwrap_or("Unfinished recovery file")
            );
        }
        count += copies
            .into_iter()
            .filter(|&i| {
                journal
                    .records
                    .get(i)
                    .is_some_and(|r| matches!(r.phase, Phase::Completed | Phase::Failed))
            })
            .count();
        // Settled files may be off the record already, so go by their paths.
        for tmp in &pending {
            let record = journal
                .records
                .iter()
                .find(|r| r.temporary.as_ref() == Some(tmp));
            ensure!(
                !storage::unsettled(tmp),
                "{}",
                record
                    .and_then(|r| r.message.as_deref())
                    .unwrap_or("A save is unfinished")
            );
            count += 1;
        }
    }
    Ok(count)
}

/// Detect an interrupted save without following any paths from the journal.
/// Opening the full History view performs the potentially slow volume checks.
pub fn latest_interruption(base: &Path) -> Result<Option<String>> {
    let Some(path) = journals(base)?.into_iter().next() else {
        return Ok(None);
    };
    let file = File::open(&path)?;
    let mut phases = Vec::new();
    let mut partial = false;
    for line in BufReader::new(&file).split(b'\n') {
        let bytes = match line {
            Ok(bytes) => bytes,
            // Windows locks also block reading (ERROR_LOCK_VIOLATION). The
            // operation is still active rather than interrupted.
            Err(e) if cfg!(windows) && e.raw_os_error() == Some(33) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let Ok(record) = serde_json::from_slice::<Record>(&bytes) else {
            partial = true;
            break;
        };
        ensure!(record.index <= phases.len(), "Invalid journal sequence");
        if record.index == phases.len() {
            phases.push(record.phase);
        } else {
            phases[record.index] = record.phase;
        }
        #[cfg(target_os = "linux")]
        if record.scratch.is_some() || record.cleaning {
            phases[record.index] = Phase::Staging;
        }
    }
    let interrupted = partial
        || phases.iter().any(|p| {
            matches!(
                p,
                Phase::Staging | Phase::Prepared | Phase::Swapped | Phase::Restoring
            )
        })
        || (phases.contains(&Phase::Pending) && !phases.contains(&Phase::Failed));
    Ok(interrupted.then(|| {
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exclusive_during_use_then_immediately_reopenable_with_a_duplicate_handle() -> Result<()> {
        let root = tempfile::tempdir()?;
        let plan = Plan {
            steps: vec![],
            update: false,
            bytes: 0,
        };
        let journal = Journal::create(root.path(), &plan)?;
        let file = journal.file.try_clone()?;
        let path = journal.path.clone();
        assert!(Journal::open(&path).is_err());
        assert!(journal.into_records().is_empty());
        let next = Journal::open(&path)?;
        assert!(Journal::open(&path).is_err());
        drop(file);
        assert!(Journal::open(&path).is_err());
        drop(next);
        Journal::open(&path)?;
        Ok(())
    }
}
