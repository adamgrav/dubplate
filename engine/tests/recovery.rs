//! Exercise failure windows of direct saves only on project-generated, disposable copies.
#![cfg(any(target_os = "macos", windows))]
use anyhow::Result;
use dubplate_engine::{
    edit::Patch,
    media,
    save::{self, Item, Journal, Mode, Phase, Plan},
    tag,
    tools::Cancel,
};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
struct Session {
    _dir: tempfile::TempDir,
    folder: PathBuf,
    journal: PathBuf,
    output: PathBuf,
    cancel: Cancel,
}
impl Session {
    fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let root = save::storage::canonicalize(dir.path())?;
        let folder = root.join("album");
        let output = root.join("exports");
        let journal = root.join("journal");
        fs::create_dir(&folder)?;
        fs::create_dir(&output)?;
        Ok(Self {
            _dir: dir,
            folder,
            journal,
            output,
            cancel: Cancel::default(),
        })
    }
    fn item(&self, name: &str) -> Result<Item> {
        let path = self.folder.join(name);
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../target/samples")
                .join(name),
            &path,
        )?;
        let track = media::read(&path, &self.cancel)?;
        let mut patch = Patch::default();
        patch.put(&track.tags, "ALBUMARTIST", vec!["Anonymous".into()])?;
        Ok(Item { track, patch })
    }
    fn plan(&self, items: &[Item]) -> Result<Plan> {
        Plan::build(items.to_vec(), Mode::Update, &self.cancel)
    }
}
#[test]
fn export_then_update_rename_restore_and_cleanup() -> Result<()> {
    let s = Session::new()?;
    let mut items = vec![s.item("01.flac")?, s.item("03.m4a")?, s.item("04.mp3")?];
    items[1].patch.name = Some("Disc 1/03 - Low Water.m4a".into());
    let export = Plan::build(items.clone(), Mode::Copies(s.output.clone()), &s.cancel)?;
    let result = save::run(export, &s.journal, &s.cancel, |_| {})?;
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(result.completed.len(), 3);
    for (n, (src, out)) in result.completed.iter().enumerate() {
        items[n].track.stamp.check(src)?;
        assert_eq!(media::read(out, &s.cancel)?.get("ALBUMARTIST"), "Anonymous");
        assert_eq!(tag::payload(src, &s.cancel)?, tag::payload(out, &s.cancel)?);
    }
    assert!(Plan::build(items.clone(), Mode::Copies(s.output.clone()), &s.cancel).is_err());
    let result = save::run(s.plan(&items)?, &s.journal, &s.cancel, |_| {})?;
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(result.completed.len(), 3);
    assert!(!items[1].track.path.exists());
    let mut j = Journal::open(&result.journal)?;
    assert_eq!(j.records.len(), 3);
    for (i, item) in items.iter().enumerate() {
        let r = j.records[i].clone();
        assert_eq!(r.phase, Phase::Completed);
        let backup = r.temporary.unwrap();
        assert!(save::storage::matches(&backup, item.track.stamp));
        assert_eq!(
            media::read(&r.destination, &s.cancel)?.get("ALBUMARTIST"),
            "Anonymous"
        );
        j.restore(i)?;
        assert!(save::storage::matches(&r.source, item.track.stamp));
        assert!(backup.exists());
        j.cleanup(i)?;
        assert!(!backup.exists());
    }
    drop(j);
    assert!(
        Journal::open(&result.journal)?
            .records
            .iter()
            .all(|r| r.phase == Phase::Cleaned)
    );
    Ok(())
}

#[test]
fn crashed_move_recovers_from_last_complete_record() -> Result<()> {
    let s = Session::new()?;
    let mut item = s.item("01.flac")?;
    item.patch.name = Some("CD 1/01.flac".into());
    let plan = s.plan(std::slice::from_ref(&item))?;
    let interrupted = std::panic::catch_unwind(|| {
        let _ = save::run(plan, &s.journal, &s.cancel, |r| {
            if r.phase == Phase::Swapped {
                panic!("simulated application exit")
            }
        });
    });
    assert!(interrupted.is_err());
    let path = save::journals(&s.journal)?.remove(0);
    // Simulate losing the swapped record and only part of its last line reaching disk.
    let mut bytes = fs::read(&path)?;
    bytes.truncate(bytes.len() - 80);
    fs::write(&path, bytes)?;
    assert_eq!(
        save::latest_interruption(&s.journal)?.as_deref(),
        path.file_name().unwrap().to_str()
    );
    let mut j = Journal::open(&path)?;
    assert_eq!(j.records[0].phase, Phase::Swapped);
    j.restore(0)?;
    assert_eq!(save::latest_interruption(&s.journal)?, None);
    assert!(save::storage::matches(&item.track.path, item.track.stamp));
    assert_eq!(
        media::read(&item.track.path, &s.cancel)?.get("ALBUMARTIST"),
        "North Pier"
    );
    drop(j);
    assert_eq!(Journal::open(&path)?.records[0].phase, Phase::Restored);
    Ok(())
}
#[test]
fn external_edit_between_stage_and_swap_stops_album() -> Result<()> {
    let s = Session::new()?;
    let items = vec![s.item("01.flac")?, s.item("02.flac")?, s.item("03.m4a")?];
    let report = save::run(s.plan(&items)?, &s.journal, &s.cancel, |r| {
        if r.index == 1 && r.phase == Phase::Prepared {
            let open = fs::OpenOptions::new().append(true).open(&r.source);
            if cfg!(windows) {
                // Nobody can write in place during a save, but an editor can
                // still put another file under this name.
                assert!(open.is_err());
                let other = r.source.with_extension("other");
                let mut bytes = fs::read(&r.source).unwrap();
                bytes.extend(b"external");
                fs::write(&other, bytes).unwrap();
                fs::rename(other, &r.source).unwrap();
            } else {
                open.unwrap().write_all(b"external").unwrap();
            }
        }
    })?;
    assert!(report.error.is_some());
    let j = Journal::open(&report.journal)?;
    assert_eq!(
        j.records.iter().map(|r| r.phase).collect::<Vec<_>>(),
        [Phase::Completed, Phase::Failed, Phase::Pending]
    );
    assert!(fs::read(&items[1].track.path)?.ends_with(b"external"));
    items[2].track.stamp.check(&items[2].track.path)?;
    Ok(())
}
#[test]
fn no_space_cancellation_and_changed_backup() -> Result<()> {
    let s = Session::new()?;
    let item = s.item("01.flac")?;
    let mut plan = s.plan(std::slice::from_ref(&item))?;
    plan.steps[0].required = u64::MAX;
    let err = save::run(plan, &s.journal, &s.cancel, |_| {})?
        .error
        .unwrap();
    assert!(err.contains("free space"));
    item.track.stamp.check(&item.track.path)?;
    let token = Cancel::default();
    let result = save::run(
        s.plan(std::slice::from_ref(&item))?,
        &s.journal,
        &token,
        |r| {
            if r.phase == Phase::Prepared {
                token.cancel()
            }
        },
    )?;
    assert!(result.error.is_some());
    item.track.stamp.check(&item.track.path)?;
    let ok = save::run(s.plan(&[item])?, &s.journal, &s.cancel, |_| {})?;
    let mut j = Journal::open(&ok.journal)?;
    let path = j.records[0].temporary.clone().unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&path)?
        .write_all(b"edited")?;
    assert!(j.restore(0).is_err());
    assert!(j.cleanup(0).is_err());
    assert!(fs::read(path)?.ends_with(b"edited"));
    Ok(())
}
#[cfg(unix)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}
/// Junctions need no special privileges, unlike symbolic links.
#[cfg(windows)]
fn link(target: &Path, at: &Path) -> std::io::Result<()> {
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([at, target])
        .stdout(std::process::Stdio::null())
        .status()?;
    assert!(status.success());
    Ok(())
}
#[test]
fn collisions_and_links_are_blocked() -> Result<()> {
    let s = Session::new()?;
    let a = s.item("01.flac")?;
    let b = s.item("02.flac")?;
    for (one, two) in [
        ("02.flac", "01.flac"),
        ("01.FLAC", "03.flac"),
        ("café.flac", "CAFE\u{301}.flac"),
        ("a.flac", "a.flac/other.flac"),
    ] {
        let mut x = a.clone();
        let mut y = b.clone();
        x.patch.name = Some(one.into());
        y.patch.name = Some(two.into());
        assert!(s.plan(&[x, y]).is_err());
    }
    let mut x = a.clone();
    x.patch.name = Some("link/new.flac".into());
    link(&s.output, &s.folder.join("link"))?;
    assert!(s.plan(&[x]).is_err());
    let mut readonly = b;
    let mut permissions = fs::metadata(&readonly.track.path)?.permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&readonly.track.path, permissions)?;
    readonly.track = media::read(&readonly.track.path, &s.cancel)?;
    assert!(s.plan(&[readonly]).is_err());
    fs::hard_link(&a.track.path, s.folder.join("copy.flac"))?;
    let t = media::read(&a.track.path, &s.cancel)?;
    assert!(
        s.plan(&[Item {
            track: t,
            patch: a.patch
        }])
        .is_err()
    );
    Ok(())
}
#[test]
fn output_appearing_late_survives() -> Result<()> {
    let s = Session::new()?;
    let item = s.item("01.flac")?;
    let plan = Plan::build(
        vec![item.clone()],
        Mode::Copies(s.output.clone()),
        &s.cancel,
    )?;
    let path = plan.steps[0].destination.clone();
    let report = save::run(plan, &s.journal, &s.cancel, |r| {
        if r.phase == Phase::Prepared {
            fs::write(&path, b"mine").unwrap();
        }
    })?;
    assert!(report.error.is_some());
    assert_eq!(fs::read(path)?, b"mine");
    item.track.stamp.check(&item.track.path)?;
    Ok(())
}

#[test]
fn recover_an_older_version_after_two_direct_saves() -> Result<()> {
    let s = Session::new()?;
    let a = s.item("01.flac")?;
    let path = a.track.path.clone();
    let original = fs::read(&path)?;
    let first = save::run(s.plan(&[a])?, &s.journal, &s.cancel, |_| {})?;
    let track = media::read(&path, &s.cancel)?;
    let mut patch = Patch::default();
    patch.put(&track.tags, "TITLE", vec!["Second edit".into()])?;
    let second = save::run(
        s.plan(&[Item { track, patch }])?,
        &s.journal,
        &s.cancel,
        |_| {},
    )?;
    assert!(second.error.is_none());
    let latest = fs::read(&path)?;
    let mut history = Journal::open(&first.journal)?;
    assert_eq!(history.records[0].phase, Phase::Conflict);
    assert!(history.restore(0).is_err());
    assert!(history.cleanup(0).is_err());
    assert!(history.extract(0, &path, &s.cancel).is_err());
    let copy = s.output.join("First.flac");
    let cancelled = Cancel::default();
    cancelled.cancel();
    assert!(history.extract(0, &copy, &cancelled).is_err());
    assert!(!copy.exists());
    history.extract(0, &copy, &s.cancel)?;
    assert_eq!(fs::read(&copy)?, original);
    drop(history);
    let mut history = Journal::open(&first.journal)?;
    assert!(history.records[0].can_clean());
    fs::write(&copy, b"external change")?;
    assert!(history.cleanup(0).is_err());
    assert!(history.extract(0, &copy, &s.cancel).is_err());
    let next = s.output.join("Fresh.flac");
    history.extract(0, &next, &s.cancel)?;
    history.cleanup(0)?;
    assert_eq!(fs::read(next)?, original);
    assert_eq!(fs::read(path)?, latest);
    assert_eq!(fs::read(copy)?, b"external change");
    Ok(())
}

#[test]
fn crash_after_restore_swap_rebinds_the_retained_version() -> Result<()> {
    let s = Session::new()?;
    let item = s.item("04.mp3")?;
    let original = fs::read(&item.track.path)?;
    let result = save::run(
        s.plan(std::slice::from_ref(&item))?,
        &s.journal,
        &s.cancel,
        |_| {},
    )?;
    let latest = fs::read(&item.track.path)?;
    let mut entry = Journal::open(&result.journal)?.records.remove(0);
    entry.phase = Phase::Restoring;
    let mut log = fs::OpenOptions::new().append(true).open(&result.journal)?;
    writeln!(log, "{}", serde_json::to_string(&entry)?)?;
    log.sync_all()?;
    drop(log);
    save::storage::exchange(&entry.source, entry.temporary.as_ref().unwrap())?;
    // Simulate exit before the post-exchange journal entry was appended.
    let mut j = Journal::open(&result.journal)?;
    assert_eq!(j.records[0].phase, Phase::Restored);
    assert_eq!(fs::read(&entry.source)?, original);
    let recovered = j.extract(0, &s.output.join("Displaced.mp3"), &s.cancel)?;
    assert_eq!(fs::read(recovered)?, latest);
    j.cleanup(0)?;
    assert_eq!(fs::read(&entry.source)?, original);
    Ok(())
}

#[test]
fn occupied_old_name_refuses_restore_without_leaving_an_interruption() -> Result<()> {
    let s = Session::new()?;
    let mut item = s.item("01.flac")?;
    item.patch.name = Some("renamed.flac".into());
    let report = save::run(
        s.plan(std::slice::from_ref(&item))?,
        &s.journal,
        &s.cancel,
        |_| {},
    )?;
    let mut history = Journal::open(&report.journal)?;
    let path = &item.track.path;
    fs::write(path, b"another recording")?;
    assert!(history.restore(0).is_err());
    assert_eq!(fs::read(path)?, b"another recording");
    assert_eq!(history.records[0].phase, Phase::Completed);
    assert_eq!(save::latest_interruption(&s.journal)?, None);
    fs::rename(path, s.folder.join("other.flac"))?;
    history.restore(0)?;
    assert!(save::storage::matches(path, item.track.stamp));
    assert_eq!(save::latest_interruption(&s.journal)?, None);
    Ok(())
}
