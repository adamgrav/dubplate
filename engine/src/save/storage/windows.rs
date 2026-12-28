//! Replace originals on Windows. It has no atomic exchange, so three renames
//! stand in for one. None overwrites a file, and `settle` finishes or reverses
//! them after a crash, so both versions survive at every step.
use super::{missing, parent};
use crate::{media::Stamp, media::Track, windows};
use anyhow::{Context, Result, anyhow, ensure};
use std::fs::File;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_TEMPORARY,
};

pub use windows::{available, device, publish, sync_dir, writable};

/// Named streams hold small notes such as a download's origin.
const STREAMS: u64 = 1024 * 1024;

pub fn local(path: &Path, _direct: bool) -> Result<()> {
    windows::local(path)
}

pub fn direct(t: &Track) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    let attributes = t.stamp.checked_metadata(&t.path)?.file_attributes();
    ensure!(
        attributes & FILE_ATTRIBUTE_READONLY == 0,
        "This file is read-only. Change that in its Properties or export a copy."
    );
    let ordinary = FILE_ATTRIBUTE_ARCHIVE
        | FILE_ATTRIBUTE_NORMAL
        | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED
        | FILE_ATTRIBUTE_TEMPORARY;
    ensure!(
        attributes & !ordinary == 0,
        "This file is hidden, compressed, encrypted or kept in the cloud. Dubplate cannot preserve that during replacement. Export a copy."
    );
    ensure!(
        windows::links(&t.path)? == 1,
        "Multiple filenames share this file. Export a copy to keep those links intact."
    );
    let streams: u64 = windows::streams(&t.path)?.iter().map(|s| s.1).sum();
    ensure!(
        streams <= STREAMS,
        "This file has large attached data streams. Export a copy."
    );
    windows::replaceable(&t.path)?;
    writable(parent(&t.path)?)?;
    local(&t.path, true)
}

/// Keep other programs from writing to a file until this is dropped. Reading
/// stays possible, and so do the renames of an exchange.
pub fn hold(path: &Path) -> Result<File> {
    available(path)?;
    windows::hold(path)
}

pub fn preserve(t: &Track, tmp: &tempfile::NamedTempFile) -> Result<()> {
    t.stamp.check(&t.path)?;
    windows::copy_streams(&t.path, tmp.path())?;
    windows::copy_permissions(&t.path, tmp.path())?;
    // Writing a stream changes the modification time, so restore it last.
    let meta = std::fs::metadata(&t.path)?;
    use std::os::windows::fs::FileTimesExt;
    tmp.as_file().set_times(
        std::fs::FileTimes::new()
            .set_modified(meta.modified()?)
            .set_created(meta.created()?),
    )?;
    tmp.as_file().sync_all()?;
    let new = Stamp::read(tmp.path())?;
    ensure!(
        new.modified == t.stamp.modified,
        "Could not retain modification time"
    );
    t.stamp.check(&t.path)
}

/// Where the file at `a` waits during an exchange. The name isn't audio, so
/// media servers leave it alone.
fn aside(b: &Path) -> PathBuf {
    let mut name = b.as_os_str().to_owned();
    name.push(".swap");
    name.into()
}

/// Whether an exchange involving this retained file stopped halfway.
pub fn unsettled(b: &Path) -> bool {
    !missing(&aside(b)).unwrap_or(true)
}

#[cfg(test)]
pub(crate) const STOP: &str = "DUBPLATE_TEST_STOP";
/// Tests end the process here to stand in for a crash.
fn step(_number: u32) {
    #[cfg(test)]
    if std::env::var(STOP).is_ok_and(|v| v == _number.to_string()) {
        std::process::exit(86);
    }
}

/// Swap the visible file `a` with the hidden file `b` in the same or another
/// folder of the volume. The file that ends up at `a` takes on its attributes.
pub fn exchange(a: &Path, b: &Path) -> Result<()> {
    let side = aside(b);
    ensure!(missing(&side)?, "An earlier exchange is unfinished");
    let attributes = windows::attributes(a)?;
    windows::set_attributes(b, attributes & !FILE_ATTRIBUTE_HIDDEN)?;
    step(1);
    windows::rename(a, &side).context("Cannot set the current file aside")?;
    step(2);
    if let Err(error) = windows::rename(b, a) {
        finish(a, b)?;
        windows::set_attributes(b, attributes | FILE_ATTRIBUTE_HIDDEN)?;
        return Err(error.context("Cannot move the new file into place"));
    }
    step(3);
    finish(a, b)?;
    step(4);
    Ok(())
}

/// Bring an interrupted exchange to one of its two ends. A missing `a` gets
/// its file back. Otherwise the new file is in place and the old one becomes `b`.
fn finish(a: &Path, b: &Path) -> Result<()> {
    let side = aside(b);
    let moved = if missing(a)? {
        windows::rename(&side, a)
    } else if missing(b)? {
        windows::rename(&side, b).and_then(|()| {
            windows::set_attributes(b, windows::attributes(b)? | FILE_ATTRIBUTE_HIDDEN)
        })
    } else {
        Err(anyhow!("Another file has taken this name"))
    };
    moved.with_context(|| {
        format!(
            "The file from {} is safe at {}. Close programs that use this folder, then reopen History.",
            a.display(),
            side.display()
        )
    })
}

/// Called with the journal locked, so no exchange can be in progress.
pub fn settle(a: &Path, b: &Path, known: [Stamp; 2]) -> Result<()> {
    if !unsettled(b) {
        return Ok(());
    }
    let side = aside(b);
    ensure!(
        known.iter().any(|&s| super::matches(&side, s)),
        "Unexpected file at {}",
        side.display()
    );
    finish(a, b)?;
    sync_dir(parent(a)?)?;
    sync_dir(parent(b)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        edit::Patch,
        media,
        save::{self, Item, Journal, Mode, Phase, Plan},
        tools::Cancel,
    };
    use std::fs;

    const ROOT: &str = "DUBPLATE_TEST_ROOT";
    const ACTION: &str = "DUBPLATE_TEST_ACTION";

    /// Save in another process that ends at the given step of the exchange.
    fn crash(root: &Path, action: &str, stop: u32) -> Result<()> {
        let status = std::process::Command::new(std::env::current_exe()?)
            .args(["--ignored", "--exact"])
            .arg("save::storage::windows::tests::crashing_process")
            .env(ROOT, root)
            .env(ACTION, action)
            .env(STOP, stop.to_string())
            .stdout(std::process::Stdio::null())
            .status()?;
        assert_eq!(status.code(), Some(86), "{action}, step {stop}");
        Ok(())
    }

    fn save(root: &Path, rename: bool) -> Result<save::Report> {
        let cancel = Cancel::default();
        let track = media::read(&root.join("a.flac"), &cancel)?;
        let mut patch = Patch::default();
        patch.put(&track.tags, "TITLE", vec!["New".into()])?;
        if rename {
            patch.name = Some("Disc 1/b.flac".into());
        }
        let plan = Plan::build(vec![Item { track, patch }], Mode::Update, &cancel)?;
        save::run(plan, &root.join("journal"), &cancel, |_| {})
    }

    /// Runs in the process that `crash` ends.
    #[test]
    #[ignore = "started by another test"]
    fn crashing_process() -> Result<()> {
        let Ok(root) = std::env::var(ROOT) else {
            return Ok(());
        };
        let root = PathBuf::from(root);
        match std::env::var(ACTION)?.as_str() {
            "restore" => {
                let path = save::journals(&root.join("journal"))?.remove(0);
                Journal::open(&path)?.restore(0)
            }
            action => save(&root, action == "rename").map(drop),
        }
    }

    #[test]
    fn every_crash_keeps_both_versions() -> Result<()> {
        let cancel = Cancel::default();
        for action in ["save", "rename", "restore"] {
            for stop in 1..=4 {
                let label = format!("{action}, step {stop}");
                let dir = tempfile::tempdir()?;
                let root = save::storage::canonicalize(dir.path())?;
                let path = root.join("a.flac");
                fs::copy(
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
                    &path,
                )?;
                let original = fs::read(&path)?;
                if action == "restore" {
                    assert_eq!(save(&root, false)?.error, None);
                }
                crash(&root, action, stop)?;

                let base = root.join("journal");
                let halfway = usize::from(stop == 2 || stop == 3);
                assert_eq!(save::settle(&base)?, halfway, "{label}");
                assert_eq!(save::settle(&base)?, 0, "{label}");
                // One complete version is back under the name.
                let shown = fs::read(&path)?;
                let swapped = stop > 2;
                assert_eq!(
                    shown == original,
                    swapped == (action == "restore"),
                    "{label}"
                );
                assert!(media::read(&path, &cancel).is_ok(), "{label}");
                let journal = save::journals(&base)?.remove(0);
                let mut journal = Journal::open(&journal)?;
                let record = journal.records[0].clone();
                if let Some(kept) = &record.temporary {
                    let kept = fs::read(kept)?;
                    assert_ne!(kept, shown, "{label}");
                    assert!(shown == original || kept == original, "{label}");
                } else {
                    assert!(shown == original || record.can_restore(), "{label}");
                }
                let expected = match (action, swapped) {
                    ("restore", true) => Phase::Restored,
                    ("save", true) | ("restore", false) => Phase::Completed,
                    ("rename", true) => Phase::Swapped,
                    _ => Phase::Prepared,
                };
                assert_eq!(record.phase, expected, "{label}");
                // History can always get back to the original.
                if record.can_restore() {
                    journal.restore(0)?;
                }
                assert_eq!(fs::read(&path)?, original, "{label}");
            }
        }
        Ok(())
    }

    #[test]
    fn a_busy_original_stays_on_record_until_it_can_be_removed() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir()?;
        let root = save::storage::canonicalize(dir.path())?;
        let path = root.join("a.flac");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
            &path,
        )?;
        let original = fs::read(&path)?;
        crash(&root, "save", 3)?;
        let base = root.join("journal");
        let aside = fs::read_dir(&root)?
            .filter_map(|e| Some(e.ok()?.path()))
            .find(|p| p.extension().is_some_and(|e| e == "swap"))
            .context("Nothing was set aside")?;
        // Another program has the file open and refuses to share it.
        let busy = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&aside)?;
        assert!(save::settle(&base).is_err());
        drop(busy);
        assert_eq!(fs::read(&aside)?, original);
        assert_eq!(save::settle(&base)?, 1);
        assert_eq!(fs::read_dir(&root)?.count(), 2, "only the file and journal");
        Journal::open(&save::journals(&base)?[0])?.restore(0)?;
        assert_eq!(fs::read(&path)?, original);
        Ok(())
    }

    #[test]
    fn a_newcomer_under_the_old_name_is_never_replaced() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let (a, b) = (
            dir.path().join("a.flac"),
            dir.path().join(".dubplate-b.flac"),
        );
        fs::write(&a, b"original")?;
        fs::write(&b, b"edited")?;
        let known = [Stamp::read(&a)?, Stamp::read(&b)?];
        windows::rename(&a, &aside(&b))?;
        fs::write(&a, b"newcomer")?;
        let error = settle(&a, &b, known).unwrap_err();
        assert!(format!("{error:#}").contains("is safe at"), "{error:#}");
        assert_eq!(fs::read(&a)?, b"newcomer");
        assert_eq!(fs::read(&b)?, b"edited");
        assert_eq!(fs::read(aside(&b))?, b"original");
        // Once the name is free again, the original returns to it.
        fs::remove_file(&a)?;
        settle(&a, &b, known)?;
        assert_eq!(fs::read(&a)?, b"original");
        Ok(())
    }
}
