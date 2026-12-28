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
    let source = root.join("original.flac");
    let cancel = Cancel::default();
    let track = media::read(&source, &cancel)?;
    let mut patch = Patch::default();
    patch.put(&track.tags, "TITLE", vec!["Changed".into()])?;
    patch.rename(&source, "Sub/new.flac".into())?;
    let plan = Plan::build(vec![Item { track, patch }], Mode::Update, &cancel)?;
    let report = run(plan, &root.join("journal"), &cancel, |r| {
        stop(&format!("{:?}", r.phase))
    })?;
    assert_eq!(report.error, None);
    Journal::open(&report.journal)?.restore(0)?;
    panic!("Missed process stop");
}

fn interrupted(root: &Path, point: &str) -> Result<std::path::PathBuf> {
    let source = root.join("original.flac");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
        &source,
    )?;
    let result = process::Command::new(env::current_exe()?)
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
        ("renamed", Completed),
        ("Completed", Completed),
        ("displaced-removed", Completed),
        ("restore-written", Completed),
        ("restore-ready", Completed),
        ("restore-renamed", Restoring),
        ("restore-exchanged", Restored),
        ("restore-cleaned", Restored),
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
        assert_eq!(fs::read_dir(root.join("Sub"))?.count(), 0, "{point}");
        assert_eq!(fs::read_dir(root.join("journal"))?.count(), 1, "{point}");
    }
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
