//! Linux-only child processes stop without running any Rust destructors.
//! The parent reopens the actual on-disk journal with no live file handles.
use super::{Item, Journal, Mode, Phase, Plan, journals, run};
use crate::{edit::Patch, media, tools::Cancel};
use anyhow::Result;
use std::{env, fs, path::Path, process};

pub(super) fn stop(point: &str) {
    if env::var("DUBPLATE_TEST_STOP").as_deref() == Ok(point) {
        process::exit(86);
    }
}

fn child(root: &Path) -> Result<()> {
    if env::var("DUBPLATE_TEST_STOP").as_deref() == Ok("cleanup-removed") {
        let log = journals(&root.join("journal"))?.remove(0);
        Journal::open(&log)?.cleanup(0)?;
        panic!("Missed cleanup stop");
    }
    let source = root.join("original.flac");
    let cancel = Cancel::default();
    let track = media::read(&source, &cancel)?;
    let mut patch = Patch::default();
    patch.put(&track.tags, "TITLE", vec!["Changed".into()])?;
    if env::var_os("DUBPLATE_TEST_IN_PLACE").is_none() {
        patch.rename(&source, "Sub/new.flac".into())?;
    }
    let plan = Plan::build(vec![Item { track, patch }], Mode::Update, &cancel)?;
    let report = run(plan, &root.join("journal"), &cancel, |r| {
        if r.phase == Phase::Swapped
            && env::var("DUBPLATE_TEST_STOP").as_deref() == Ok("rolled-back")
        {
            fs::write(&r.destination, b"late arrival").unwrap();
        }
        stop(&format!("{:?}", r.phase))
    })?;
    assert_eq!(report.error, None);
    Journal::open(&report.journal)?.restore(0)?;
    panic!("Missed process stop");
}

fn interrupted(root: &Path, point: &str) -> Result<std::path::PathBuf> {
    let source = root.join("original.flac");
    if point != "cleanup-removed" {
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
            &source,
        )?;
    }
    let mut command = process::Command::new(env::current_exe()?);
    let point = if let Some(point) = point.strip_prefix("in-place/") {
        command.env("DUBPLATE_TEST_IN_PLACE", "1");
        point
    } else {
        point
    };
    let result = command
        .args(["--exact", "save::crash::restart_across_save_and_restore"])
        .env("DUBPLATE_TEST_DIR", root)
        .env("DUBPLATE_TEST_STOP", point)
        .status()?;
    assert_eq!(result.code(), Some(86), "{point}");
    Ok(journals(&root.join("journal"))?.remove(0))
}

#[test]
fn restart_across_save_and_restore() -> Result<()> {
    if let Some(dir) = env::var_os("DUBPLATE_TEST_DIR") {
        return child(Path::new(&dir));
    }
    use Phase::*;
    let original =
        fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"))?;
    for (point, expected) in [
        ("Staging", Staging),
        ("delta-written", Staging),
        ("delta-published", Staging),
        ("Prepared", Prepared),
        ("exchanged", Swapped),
        ("Swapped", Swapped),
        ("rolled-back", Restored),
        ("renamed", Completed),
        ("Completed", Completed),
        ("displaced-removed", Completed),
        ("restore-written", Completed),
        ("restore-ready", Completed),
        ("restore-renamed", Restoring),
        ("restore-exchanged", Restored),
        ("restore-cleaned", Restored),
        ("in-place/exchanged", Completed),
        ("in-place/restore-ready", Completed),
        ("in-place/restore-exchanged", Restored),
    ] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let log = interrupted(root, point)?;
        let mut j = Journal::open(&log)?;
        assert_eq!(j.records[0].phase, expected, "{point}");
        match expected {
            Staging | Prepared => j.cleanup(0)?,
            Swapped | Completed | Restoring => j.restore(0)?,
            Restored => (),
            _ => unreachable!(),
        }
        drop(j);
        let reopened = Journal::open(&log)?;
        assert!(
            matches!(reopened.records[0].phase, Restored | Cleaned),
            "{point}"
        );
        assert_eq!(fs::read(root.join("original.flac"))?, original, "{point}");
        if point == "rolled-back" {
            assert_eq!(fs::read(root.join("Sub/new.flac"))?, b"late arrival");
        } else if !point.starts_with("in-place/") {
            assert_eq!(fs::read_dir(root.join("Sub"))?.count(), 0, "{point}");
        }
        assert_eq!(fs::read_dir(root.join("journal"))?.count(), 1, "{point}");
    }
    Ok(())
}

#[test]
fn interrupted_cleanup_finishes_only_the_recorded_removal() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let log = interrupted(root, "Prepared")?;
    let original = fs::read(root.join("original.flac"))?;
    interrupted(root, "cleanup-removed")?;
    assert!(super::latest_interruption(&root.join("journal"))?.is_some());
    super::settle(&root.join("journal"))?;
    assert!(super::latest_interruption(&root.join("journal"))?.is_none());
    assert_eq!(Journal::open(&log)?.records[0].phase, Phase::Cleaned);
    assert_eq!(fs::read(root.join("original.flac"))?, original);
    assert_eq!(fs::read_dir(root.join("journal"))?.count(), 1);
    Ok(())
}

#[test]
fn unverified_restore_scratch_survives_and_is_reported() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let log = interrupted(root, "restore-written")?;
    let base = root.join("journal");
    fs::write(root.join("Sub/new.flac"), b"new contents")?;
    assert!(super::latest_interruption(&base)?.is_some());
    assert!(super::settle(&base).is_err());
    let j = Journal::open(&log)?;
    let r = &j.records[0];
    assert_eq!(r.phase, Phase::Conflict);
    assert!(r.message.is_some());
    assert!(r.scratch.as_ref().unwrap().0.is_file());
    Ok(())
}

#[test]
fn missing_delta_requires_a_verified_whole_original() -> Result<()> {
    for (point, retained) in [("Completed", true), ("displaced-removed", false)] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let log = interrupted(root, point)?;
        fs::remove_file(log.with_extension("0.undo"))?;
        let mut j = Journal::open(&log)?;
        assert_eq!(j.records[0].can_restore(), retained);
        if retained {
            let original = fs::read(j.records[0].temporary.as_ref().unwrap())?;
            j.restore(0)?;
            assert_eq!(fs::read(root.join("original.flac"))?, original);
            drop(j);
            assert_eq!(Journal::open(&log)?.records[0].phase, Phase::Restored);
        } else {
            let edited = fs::read(&j.records[0].destination)?;
            assert_eq!(j.records[0].phase, Phase::Conflict);
            assert!(j.restore(0).is_err());
            assert_eq!(fs::read(&j.records[0].destination)?, edited);
        }
    }
    Ok(())
}

#[test]
fn changed_edition_keeps_the_whole_original_available_for_extraction() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let log = interrupted(root, "Completed")?;
    let path = root.join("Sub/new.flac");
    let mtime = fs::metadata(&path)?.modified()?;
    let mut changed = fs::read(&path)?;
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&path, &changed)?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(mtime)?;
    let mut j = Journal::open(&log)?;
    let backup = j.records[0].temporary.clone().unwrap();
    let original = fs::read(&backup)?;
    assert_eq!(j.records[0].phase, Phase::Conflict);
    assert!(j.restore(0).is_err());
    assert!(j.cleanup(0).is_err());
    let output = root.join("recovered.flac");
    fs::write(root.join("RECOVERED.flac"), b"occupied")?;
    assert!(j.extract(0, &output, &Cancel::default()).is_err());
    assert!(!output.exists());
    let copy = j.extract(0, &root.join("safe.flac"), &Cancel::default())?;
    assert_eq!(fs::read(copy)?, original);
    assert_eq!(fs::read(backup)?, original);
    assert_eq!(fs::read(&path)?, changed);
    Ok(())
}

#[test]
fn a_modified_reconstruction_is_never_installed_on_restart() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let log = interrupted(tmp.path(), "restore-renamed")?;
    let r = Journal::open(&log)?.records.remove(0);
    assert_eq!(r.phase, Phase::Restoring);
    let backup = r.temporary.unwrap();
    let mtime = fs::metadata(&backup)?.modified()?;
    let mut damaged = fs::read(&backup)?;
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&backup, &damaged)?;
    fs::File::options()
        .write(true)
        .open(&backup)?
        .set_modified(mtime)?;
    let edited = fs::read(&r.source)?;
    let mut j = Journal::open(&log)?;
    assert_eq!(j.records[0].phase, Phase::Conflict);
    assert!(j.restore(0).is_err());
    assert_eq!(fs::read(&r.source)?, edited);
    assert_eq!(fs::read(&backup)?, damaged);
    assert!(log.with_extension("0.undo").is_file());
    Ok(())
}
