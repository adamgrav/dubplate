//! Exercise failure windows of direct saves only on project-generated, disposable copies.
#![cfg(any(target_os = "macos", target_os = "linux", windows))]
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
    /// Hidden files in the album, which no finished operation may leave.
    fn leftovers(&self) -> usize {
        fs::read_dir(&self.folder)
            .unwrap()
            .filter(|e| {
                let name = e.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with(".dubplate-")
            })
            .count()
    }
    fn undo_files(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.journal)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "undo"))
            .collect()
    }
    /// A save as versions up to 0.2.1 made it, with the original kept whole.
    #[cfg(not(target_os = "linux"))]
    fn save_keeping_original(&self, item: &Item) -> Result<PathBuf> {
        let path = &item.track.path;
        let tmp = tag::prepare(&item.track, &item.patch, &self.folder, &self.cancel)?;
        save::storage::preserve(&item.track, &tmp)?;
        let prepared = media::Stamp::read(tmp.path())?;
        let (_, kept) = tmp.keep()?;
        save::storage::exchange(path, &kept)?;
        fs::create_dir_all(&self.journal)?;
        let journal = self.journal.join("save-1-old.jsonl");
        let record = save::Record {
            index: 0,
            source: path.clone(),
            destination: path.clone(),
            update: true,
            original: item.track.stamp,
            temporary: Some(kept.clone()),
            prepared: Some(prepared),
            phase: Phase::Completed,
            message: None,
            installed: Some(media::Stamp::read(path)?),
            retained: Some(media::Stamp::read(&kept)?),
            recovered: None,
            undo: None,
        };
        fs::write(&journal, serde_json::to_string(&record)? + "\n")?;
        Ok(journal)
    }
}
#[test]
fn export_then_update_rename_and_restore() -> Result<()> {
    let s = Session::new()?;
    let names = if cfg!(target_os = "linux") {
        ["01.flac", "02.flac", "05.flac"]
    } else {
        ["01.flac", "03.m4a", "04.mp3"]
    };
    let mut items = vec![s.item(names[0])?, s.item(names[1])?, s.item(names[2])?];
    items[1].patch.name = Some(
        if cfg!(target_os = "linux") {
            "Disc 1/03 - Low Water.flac"
        } else {
            "Disc 1/03 - Low Water.m4a"
        }
        .into(),
    );
    let export = Plan::build(items.clone(), Mode::Copies(s.output.clone()), &s.cancel)?;
    let result = save::run(export, &s.journal, &s.cancel, |_| {})?;
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(result.completed.len(), 3);
    let mut originals = vec![];
    for (n, (src, out)) in result.completed.iter().enumerate() {
        items[n].track.stamp.check(src)?;
        originals.push(fs::read(src)?);
        assert_eq!(media::read(out, &s.cancel)?.get("ALBUMARTIST"), "Anonymous");
        assert_eq!(tag::payload(src, &s.cancel)?, tag::payload(out, &s.cancel)?);
    }
    assert!(Plan::build(items.clone(), Mode::Copies(s.output.clone()), &s.cancel).is_err());
    let result = save::run(s.plan(&items)?, &s.journal, &s.cancel, |_| {})?;
    assert!(result.error.is_none(), "{:?}", result.error);
    assert_eq!(result.completed.len(), 3);
    assert!(!items[1].track.path.exists());
    assert_eq!(s.leftovers(), 0);
    assert_eq!(s.undo_files().len(), 3);
    for path in s.undo_files() {
        let size = fs::metadata(&path)?.len();
        assert!(size < 4096, "{size} bytes for {}", path.display());
    }
    let mut j = Journal::open(&result.journal)?;
    assert_eq!(j.records.len(), 3);
    for (i, original) in originals.iter().enumerate() {
        let r = j.records[i].clone();
        assert_eq!(r.phase, Phase::Completed);
        assert!(r.temporary.is_none());
        assert_eq!(
            media::read(&r.destination, &s.cancel)?.get("ALBUMARTIST"),
            "Anonymous"
        );
        j.restore(i)?;
        assert!(&fs::read(&r.source)? == original);
        assert!(r.source == r.destination || !r.destination.exists());
        assert!(j.restore(i).is_err());
    }
    drop(j);
    assert_eq!(s.leftovers(), 0);
    assert!(s.undo_files().is_empty());
    assert!(
        Journal::open(&result.journal)?
            .records
            .iter()
            .all(|r| r.phase == Phase::Restored)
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
    let names = if cfg!(target_os = "linux") {
        ["01.flac", "02.flac", "05.flac"]
    } else {
        ["01.flac", "02.flac", "03.m4a"]
    };
    let items = vec![s.item(names[0])?, s.item(names[1])?, s.item(names[2])?];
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
fn no_space_cancellation_and_later_changes() -> Result<()> {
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
    assert_eq!(s.leftovers(), 0);
    assert!(s.undo_files().is_empty());
    let path = item.track.path.clone();
    let ok = save::run(s.plan(&[item])?, &s.journal, &s.cancel, |_| {})?;
    let mut j = Journal::open(&ok.journal)?;
    // The same size and dates cannot disguise a change.
    let modified = fs::metadata(&path)?.modified()?;
    let mut bytes = fs::read(&path)?;
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&path, &bytes)?;
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_modified(modified)?;
    assert!(j.restore(0).is_err());
    assert!(fs::read(&path)? == bytes);
    #[cfg(target_os = "linux")]
    {
        drop(j);
        j = Journal::open(&ok.journal)?;
        assert_eq!(j.records[0].phase, Phase::Conflict);
    }
    fs::write(&path, b"edited")?;
    assert!(j.restore(0).is_err());
    drop(j);
    let mut j = Journal::open(&ok.journal)?;
    assert_eq!(j.records[0].phase, Phase::Conflict);
    j.cleanup(0)?;
    assert_eq!(fs::read(path)?, b"edited");
    assert_eq!(s.leftovers(), 0);
    assert!(s.undo_files().is_empty());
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
fn consecutive_saves_undo_from_the_newest() -> Result<()> {
    let s = Session::new()?;
    let a = s.item("01.flac")?;
    let path = a.track.path.clone();
    let mut versions = vec![fs::read(&path)?];
    let mut journals = vec![];
    for title in ["", "One", "Two"] {
        let track = media::read(&path, &s.cancel)?;
        let mut patch = a.patch.clone();
        if !title.is_empty() {
            patch = Patch::default();
            patch.put(&track.tags, "TITLE", vec![title.into()])?;
        }
        let report = save::run(
            s.plan(&[Item { track, patch }])?,
            &s.journal,
            &s.cancel,
            |_| {},
        )?;
        assert_eq!(report.error, None);
        versions.push(fs::read(&path)?);
        journals.push(report.journal);
    }
    for (n, journal) in journals.iter().enumerate().rev() {
        // One and Two leave files of equal size, so only their content differs.
        for older in &journals[..n] {
            let mut j = Journal::open(older)?;
            assert_eq!(j.records[0].phase, Phase::Conflict);
            assert!(j.restore(0).is_err());
        }
        Journal::open(journal)?.restore(0)?;
        assert!(fs::read(&path)? == versions[n], "version {n}");
    }
    assert_eq!(s.leftovers(), 0);
    Ok(())
}

#[test]
fn a_crash_before_removing_the_original_is_finished_at_launch() -> Result<()> {
    let s = Session::new()?;
    let item = s.item("01.flac")?;
    let path = item.track.path.clone();
    let original = fs::read(&path)?;
    let plan = s.plan(&[item])?;
    let interrupted = std::panic::catch_unwind(|| {
        let _ = save::run(plan, &s.journal, &s.cancel, |r| {
            if r.phase == Phase::Completed {
                panic!("simulated application exit")
            }
        });
    });
    assert!(interrupted.is_err());
    assert_eq!(s.leftovers(), 1);
    assert_eq!(save::settle(&s.journal)?, 0);
    assert_eq!(s.leftovers(), 0);
    let journal = save::journals(&s.journal)?.remove(0);
    Journal::open(&journal)?.restore(0)?;
    assert!(fs::read(&path)? == original);
    Ok(())
}

#[test]
fn an_interrupted_undo_resumes_or_starts_over() -> Result<()> {
    // Stop before anything moved, after the old name returned, and after the
    // reconstructed original is in place.
    for stop in 0..3 {
        let s = Session::new()?;
        let (fixture, renamed) = if cfg!(target_os = "linux") {
            ("05.flac", "renamed.flac")
        } else {
            ("03.m4a", "renamed.m4a")
        };
        let mut item = s.item(fixture)?;
        item.patch.name = Some(renamed.into());
        let original = fs::read(&item.track.path)?;
        let report = save::run(s.plan(&[item])?, &s.journal, &s.cancel, |_| {})?;
        let mut r = Journal::open(&report.journal)?.records.remove(0);
        let rebuilt = s.folder.join(format!(
            ".dubplate-undo.{}",
            media::extension(Path::new(renamed))
        ));
        fs::write(&rebuilt, &original)?;
        #[cfg(target_os = "linux")]
        {
            // A real restore also copies the saved metadata before recording
            // the rebuilt version. Simulate that step on this synthetic file.
            let meta = fs::metadata(&r.destination)?;
            fs::set_permissions(&rebuilt, meta.permissions())?;
            fs::File::options()
                .write(true)
                .open(&rebuilt)?
                .set_modified(meta.modified()?)?;
        }
        r.phase = Phase::Restoring;
        r.temporary = Some(rebuilt.clone());
        r.installed = Some(media::Stamp::read(&r.destination)?);
        r.undo.as_mut().unwrap().rebuilt = Some(media::Stamp::read(&rebuilt)?);
        let mut log = fs::OpenOptions::new().append(true).open(&report.journal)?;
        writeln!(log, "{}", serde_json::to_string(&r)?)?;
        drop(log);
        if stop > 0 {
            save::storage::publish(&r.destination, &r.source)?;
        }
        if stop > 1 {
            save::storage::exchange(&r.source, &rebuilt)?;
        }
        assert!(save::latest_interruption(&s.journal)?.is_some());
        let mut j = Journal::open(&report.journal)?;
        let expected = [Phase::Completed, Phase::Restoring, Phase::Restored][stop];
        assert_eq!(j.records[0].phase, expected);
        if stop < 2 {
            j.restore(0)?;
        }
        drop(j);
        assert!(fs::read(&r.source)? == original, "stop {stop}");
        assert!(!r.destination.exists());
        assert_eq!(s.leftovers(), 0);
        assert_eq!(
            Journal::open(&report.journal)?.records[0].phase,
            Phase::Restored
        );
        assert_eq!(save::latest_interruption(&s.journal)?, None);
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
#[test]
fn recover_an_original_kept_by_an_earlier_version() -> Result<()> {
    let s = Session::new()?;
    let a = s.item("01.flac")?;
    let path = a.track.path.clone();
    let original = fs::read(&path)?;
    let first = s.save_keeping_original(&a)?;
    assert_eq!(save::settle(&s.journal)?, 0);
    assert_eq!(s.leftovers(), 1);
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
    assert_eq!(s.leftovers(), 1);
    let mut history = Journal::open(&first)?;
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
    let mut history = Journal::open(&first)?;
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

#[cfg(not(target_os = "linux"))]
#[test]
fn crash_after_restore_swap_rebinds_the_retained_version() -> Result<()> {
    let s = Session::new()?;
    let item = s.item("04.mp3")?;
    let original = fs::read(&item.track.path)?;
    let journal = s.save_keeping_original(&item)?;
    let latest = fs::read(&item.track.path)?;
    let mut entry = Journal::open(&journal)?.records.remove(0);
    entry.phase = Phase::Restoring;
    let mut log = fs::OpenOptions::new().append(true).open(&journal)?;
    writeln!(log, "{}", serde_json::to_string(&entry)?)?;
    log.sync_all()?;
    drop(log);
    save::storage::exchange(&entry.source, entry.temporary.as_ref().unwrap())?;
    // Simulate exit before the post-exchange journal entry was appended.
    let mut j = Journal::open(&journal)?;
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
    assert_eq!(
        media::read(path, &s.cancel)?.get("ALBUMARTIST"),
        "North Pier"
    );
    assert_eq!(s.leftovers(), 0);
    assert_eq!(save::latest_interruption(&s.journal)?, None);
    Ok(())
}
