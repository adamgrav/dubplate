//! Exports and direct saves with Windows locks, attributes and streams.
#![cfg(windows)]
use anyhow::Result;
use dubplate_engine::{
    edit::{Patch, check_relative},
    media,
    save::{self, Item, Journal, Mode, Phase, Plan},
    tools::Cancel,
};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::fs::{FileTimesExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

#[test]
fn copies_are_tagged_and_originals_stay_untouched() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cancel = Cancel::default();
    let source = dir.path().join("Source ∆.flac");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
        &source,
    )?;
    let original = fs::read(&source)?;
    let out = dir.path().join("out");
    fs::create_dir(&out)?;
    let track = media::read(&source, &cancel)?;
    let mut patch = Patch::default();
    patch.put(&track.tags, "TITLE", vec!["Exported".into()])?;
    let items = vec![Item { track, patch }];

    let plan = Plan::build(items.clone(), Mode::Copies(out.clone()), &cancel)?;
    let report = save::run(plan, &dir.path().join("journal"), &cancel, |_| {})?;
    assert_eq!(report.error, None);
    let copy = &report.completed[0].1;
    assert_eq!(media::read(copy, &cancel)?.get("TITLE"), "Exported");
    assert_eq!(fs::read(&source)?, original);
    assert_eq!(fs::read_dir(&out)?.count(), 1);
    assert!(Plan::build(items, Mode::Copies(out), &cancel).is_err());

    // Reopening drops a torn final line and keeps the completed record.
    let intact = fs::read(&report.journal)?;
    OpenOptions::new()
        .append(true)
        .open(&report.journal)?
        .write_all(b"{\"index\":0")?;
    assert_eq!(
        Journal::open(&report.journal)?.records[0].phase,
        Phase::Completed
    );
    assert_eq!(fs::read(&report.journal)?, intact);
    Ok(())
}

#[test]
fn device_names_are_refused() {
    for name in [
        "NUL.flac",
        "aux",
        "com1.tag.mp3",
        "folder/LPT³.flac",
        "Con .flac",
    ] {
        assert!(check_relative(Path::new(name)).is_err(), "{name}");
    }
    for name in [
        "Contact.flac",
        "COM.flac",
        "COM10.flac",
        "Auxiliary/01.flac",
    ] {
        assert!(check_relative(Path::new(name)).is_ok(), "{name}");
    }
}

fn album() -> Result<(tempfile::TempDir, PathBuf, Item)> {
    let dir = tempfile::tempdir()?;
    let path = save::storage::canonicalize(dir.path())?.join("Τραγούδι.flac");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
        &path,
    )?;
    let item = edit(&path)?;
    Ok((dir, path, item))
}
fn edit(path: &Path) -> Result<Item> {
    let track = media::read(path, &Cancel::default())?;
    let mut patch = Patch::default();
    patch.put(&track.tags, "TITLE", vec!["Saved".into()])?;
    Ok(Item { track, patch })
}
fn save(dir: &Path, item: Item) -> Result<save::Report> {
    let cancel = Cancel::default();
    let plan = Plan::build(vec![item], Mode::Update, &cancel)?;
    save::run(plan, &dir.join("journal"), &cancel, |_| {})
}
fn icacls(path: &Path, args: &[&str]) -> Result<String> {
    let run = Command::new("icacls").arg(path).args(args).output()?;
    assert!(run.status.success());
    // The first line starts with the path.
    let text = String::from_utf8_lossy(&run.stdout).into_owned();
    Ok(text.replace(&*path.to_string_lossy(), ""))
}

#[test]
fn saves_keep_streams_permissions_dates_and_attributes() -> Result<()> {
    let (dir, path, _) = album()?;
    let mut origin = path.clone().into_os_string();
    origin.push(":Zone.Identifier");
    fs::write(&origin, b"[ZoneTransfer]\r\nZoneId=3\r\n")?;
    // *S-1-5-32-545 is the local Users group in every language.
    icacls(&path, &["/grant", "*S-1-5-32-545:(R,WA)"])?;
    let earlier = SystemTime::now() - Duration::from_secs(86_400 * 400);
    OpenOptions::new().write(true).open(&path)?.set_times(
        fs::FileTimes::new()
            .set_modified(earlier)
            .set_created(earlier),
    )?;
    let original = fs::read(&path)?;
    let before = fs::metadata(&path)?;
    let access = icacls(&path, &[])?;

    let report = save(dir.path(), edit(&path)?)?;
    assert_eq!(report.error, None);
    let mut journal = Journal::open(&report.journal)?;
    let backup = journal.records[0].temporary.clone().unwrap();
    let hidden = |path: &Path| fs::metadata(path).map(|m| m.file_attributes() & 2 != 0);
    for restored in [false, true] {
        if restored {
            journal.restore(0)?;
        }
        let title = media::read(&path, &Cancel::default())?
            .get("TITLE")
            .to_string();
        assert_eq!(title == "Saved", !restored);
        let after = fs::metadata(&path)?;
        assert_eq!(after.modified()?, before.modified()?);
        assert_eq!(after.created()?, before.created()?);
        assert_eq!(after.file_attributes(), before.file_attributes());
        assert_eq!(icacls(&path, &[])?, access);
        assert_eq!(fs::read(&origin)?, b"[ZoneTransfer]\r\nZoneId=3\r\n");
        assert!(hidden(&backup)? && !hidden(&path)?);
    }
    assert_eq!(fs::read(&path)?, original);
    journal.cleanup(0)?;
    // The album and the journal folder remain.
    assert_eq!(fs::read_dir(dir.path())?.count(), 2);
    Ok(())
}

#[test]
fn a_file_in_use_stops_the_save_and_stays_as_it_was() -> Result<()> {
    let (dir, path, item) = album()?;
    let original = fs::read(&path)?;
    // Players commonly allow reading and writing but not renaming.
    let player = OpenOptions::new().read(true).share_mode(3).open(&path)?;
    let error = save(dir.path(), item.clone())?.error.unwrap();
    assert!(error.contains("Another program is using"), "{error}");
    assert_eq!(fs::read(&path)?, original);
    drop(player);
    // A short lock, such as a virus scan, only delays it.
    let scanner = OpenOptions::new().read(true).share_mode(3).open(&path)?;
    let waiting = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        drop(scanner);
    });
    let report = save(dir.path(), item)?;
    waiting.join().unwrap();
    assert_eq!(report.error, None);

    // The same holds for a restore, which can be repeated afterwards.
    let mut journal = Journal::open(&report.journal)?;
    let player = OpenOptions::new().read(true).share_mode(3).open(&path)?;
    assert!(journal.restore(0).is_err());
    assert_eq!(journal.records[0].phase, Phase::Completed);
    drop(player);
    journal.restore(0)?;
    assert_eq!(fs::read(&path)?, original);
    Ok(())
}

#[test]
fn unusual_files_are_copy_only() -> Result<()> {
    let (_dir, path, item) = album()?;
    save::storage::direct(&item.track)?;
    for (set, clear) in [("+R", "-R"), ("+H", "-H"), ("+S", "-S")] {
        let attrib = |flag| Command::new("attrib").arg(flag).arg(&path).status();
        assert!(attrib(set)?.success());
        assert!(save::storage::direct(&item.track).is_err(), "{set}");
        assert!(attrib(clear)?.success());
    }
    save::storage::direct(&item.track)?;
    fs::hard_link(&path, path.with_extension("copy"))?;
    assert!(save::storage::direct(&item.track).is_err());
    Ok(())
}
