//! One append-only local journal per operation. An incomplete final line can
//! be ignored: the prior durable record contains both file identities.
use super::{
    Plan,
    storage::{self, matches, missing, parent},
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
}
impl Record {
    pub fn can_restore(&self) -> bool {
        self.update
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
        storage::settle(&self.source, tmp, [self.original, new])
    }
    fn infer(&self) -> Result<Phase> {
        use Phase::*;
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
                return Ok(Completed);
            }
            if matches(tmp, new) {
                return Ok(Prepared);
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
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(fs::symlink_metadata(path)?.is_file(), "Not a journal file");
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
        for r in &mut records {
            let previous = r.phase;
            if let Err(error) = r.settle() {
                r.message = Some(format!("{error:#}"));
            }
            r.phase = r.infer().unwrap_or(Phase::Conflict);
            // An exchange can finish before its next journal record. Once
            // infer has matched both inodes, bind the post-rename ctimes to
            // their current roles. The old retained version changed sides.
            if r.update
                && let Some(tmp) = &r.temporary
            {
                if r.phase == Phase::Restored && previous == Phase::Restoring {
                    r.retained = Some(Stamp::read(tmp)?);
                    r.installed = Some(Stamp::read(&r.source)?);
                    r.recovered = None;
                } else if matches!(r.phase, Phase::Completed | Phase::Swapped)
                    && r.retained.is_none()
                {
                    r.retained = Some(Stamp::read(tmp)?);
                }
            }
        }
        Ok(Self {
            path: path.to_path_buf(),
            records,
            file,
        })
    }

    pub fn restore(&mut self, index: usize) -> Result<()> {
        let r = self
            .records
            .get(index)
            .context("No such operation")?
            .clone();
        ensure!(
            r.can_restore() && r.infer()? == r.phase,
            "File or backup changed. Review recovery again."
        );
        let backup = r.temporary.context("No retained original")?;
        let new = r.prepared.context("No installed copy")?;
        storage::local(parent(&r.source)?, true)?;
        let move_back = r.source != r.destination && r.phase == Phase::Completed;
        if move_back {
            ensure!(missing(&r.source)?, "The old name is occupied");
        }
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
        storage::exchange(&r.source, &backup)?;
        storage::sync_dir(parent(&r.source)?)?;
        storage::sync_dir(parent(&backup)?)?;
        ensure!(
            matches(&r.source, r.original) && matches(&backup, new),
            "Check the restored files"
        );
        let done = &mut self.records[index];
        done.phase = Phase::Restored;
        done.recovered = None;
        done.retained = Some(Stamp::read(&backup)?);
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
        let mut tmp = tag::temporary(&dir, &media::extension(name))?;
        tag::exact_copy(source, &mut tmp, cancel)?;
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
        let r = self.records.get(index).context("No such operation")?;
        ensure!(
            r.can_clean() && r.infer()? == r.phase,
            "Recovery state changed. Reload before cleaning up."
        );
        let backup = r.temporary.as_ref().context("No retained file")?;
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
        fs::remove_file(backup)?;
        storage::sync_dir(parent(backup)?)?;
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
/// missing from its folder until then, so this runs at launch. Returns how many
/// files were settled.
pub fn settle(base: &Path) -> Result<usize> {
    let mut count = 0;
    for path in journals(base)? {
        let mut pending = std::collections::HashSet::new();
        for line in BufReader::new(File::open(&path)?).split(b'\n') {
            // History reports damaged journals. One in use can be unreadable.
            let Some(record) = line
                .ok()
                .and_then(|line| serde_json::from_slice::<Record>(&line).ok())
            else {
                break;
            };
            if record.update
                && let Some(tmp) = record.temporary
            {
                pending.insert(tmp);
            }
        }
        pending.retain(|tmp| storage::unsettled(tmp));
        if pending.is_empty() {
            continue;
        }
        // Opening settles. Another running copy of the app may hold the lock.
        let Ok(journal) = Journal::open(&path) else {
            continue;
        };
        for record in &journal.records {
            let Some(tmp) = record.temporary.as_ref().filter(|t| pending.contains(*t)) else {
                continue;
            };
            ensure!(
                !storage::unsettled(tmp),
                "{}",
                record.message.as_deref().unwrap_or("A save is unfinished")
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
