//! Direct FLAC updates and compact undo on local Linux filesystems.
#![cfg(target_os = "linux")]

use anyhow::{Context, Result};
use dubplate_engine::{
    art,
    edit::Patch,
    media,
    save::{self, Item, Journal, Mode, Phase, Plan},
    tag,
    tools::Cancel,
};
use std::{
    fs::{self, File},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const XATTR: &str = "user.dubplate.binary";
const VALUE: &[u8] = b"\0dubplate\xffbinary\x01\x00";

fn observed(path: &Path) -> Result<(u32, u32, u32, SystemTime, Vec<u8>)> {
    let meta = fs::symlink_metadata(path)?;
    Ok((
        meta.mode(),
        meta.uid(),
        meta.gid(),
        meta.modified()?,
        xattr::get(path, XATTR)?.context("Missing binary extended attribute")?,
    ))
}

fn fixture(dir: &Path, name: &str) -> Result<PathBuf> {
    let path = dir.join(name);
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/samples")
            .join(name),
        &path,
    )?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640))?;
    Ok(path)
}

fn change(path: &Path) -> Result<Item> {
    let track = media::read(path, &Cancel::default())?;
    let mut patch = Patch::default();
    patch.put(
        &track.tags,
        "TITLE",
        vec!["Edited title with extra words".into()],
    )?;
    Ok(Item { track, patch })
}

fn plan(path: &Path) -> Result<Plan> {
    Plan::build(vec![change(path)?], Mode::Update, &Cancel::default())
}

#[test]
fn direct_flac_update_preserves_metadata_audio_and_restores_rename() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let source = fixture(root, "01.flac")?;
    let modified = UNIX_EPOCH + Duration::new(1_700_000_123, 456_789_012);
    File::options()
        .write(true)
        .open(&source)?
        .set_modified(modified)?;
    xattr::set(&source, XATTR, VALUE)?;
    let before = observed(&source)?;
    assert_eq!(before.0 & 0o777, 0o640);
    assert_eq!(before.3, modified);
    assert_eq!(before.4, VALUE);

    let cancel = Cancel::default();
    let original = fs::read(&source)?;
    let payload = tag::payload(&source, &cancel)?;
    let cover = art::embedded(&source)?;
    assert_eq!(cover.len(), 1);
    let mut item = change(&source)?;
    let expected = item.patch.tags(&item.track.tags);
    item.patch.rename(&source, "Disc 1/renamed.flac".into())?;
    let plan = Plan::build(vec![item], Mode::Update, &cancel)?;
    let report = save::run(plan, &root.join("journal"), &cancel, |_| {})?;
    assert_eq!(report.error, None);
    let destination = root.join("Disc 1/renamed.flac");
    assert_eq!(
        report.completed,
        vec![(source.clone(), destination.clone())]
    );
    assert!(!source.exists());
    assert_eq!(observed(&destination)?, before);
    assert_eq!(media::read(&destination, &cancel)?.tags, expected);
    assert_eq!(art::embedded(&destination)?, cover);
    assert_eq!(tag::payload(&destination, &cancel)?, payload);

    let undo = report.journal.with_extension("0.undo");
    assert!(fs::metadata(&undo)?.len() < 4096);
    let mut journal = Journal::open(&report.journal)?;
    assert_eq!(journal.records[0].phase, Phase::Completed);
    assert!(journal.records[0].temporary.is_none());
    journal.restore(0)?;
    assert!(!destination.exists());
    assert_eq!(observed(&source)?, before);
    assert_eq!(fs::read(&source)?, original);
    assert_eq!(journal.records[0].phase, Phase::Restored);
    assert!(!undo.exists());
    Ok(())
}

#[test]
fn callback_metadata_conflict_preserves_both_files() -> Result<()> {
    for phase in [Phase::Swapped, Phase::Completed] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let path = fixture(root, "01.flac")?;
        let original = fs::read(&path)?;
        let mut item = change(&path)?;
        if phase == Phase::Swapped {
            item.patch.rename(&path, "renamed.flac".into())?;
        }
        let cancel = Cancel::default();
        let plan = Plan::build(vec![item], Mode::Update, &cancel)?;
        let mut events = Vec::new();
        let report = save::run(plan, &root.join("journal"), &cancel, |r| {
            events.push(r.phase);
            if r.phase == phase {
                xattr::set(&r.source, XATTR, VALUE).unwrap();
            }
        })?;
        assert!(report.error.is_some());
        assert!(report.completed.is_empty());
        assert!(events.ends_with(&[phase, Phase::Conflict]));
        assert_eq!(observed(&path)?.4, VALUE);
        let mut j = Journal::open(&report.journal)?;
        assert_eq!(j.records[0].phase, Phase::Conflict);
        assert!(j.restore(0).is_err());
        let copy = j.extract(0, &root.join("copy.flac"), &cancel)?;
        assert_eq!(fs::read(copy)?, original);
    }
    Ok(())
}

#[test]
fn unsupported_modes_and_non_flac_sources_are_copy_only() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let out = root.join("out");
    fs::create_dir(&out)?;
    for (name, mode) in [
        ("04.mp3", 0o644),
        ("03.m4a", 0o644),
        ("01.flac", 0o444),
        ("01.flac", 0o664),
        ("01.flac", 0o755),
        ("01.flac", 0o4644),
    ] {
        let path = fixture(root, name)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(mode))?;
        let item = change(&path)?;
        assert!(Plan::build(vec![item.clone()], Mode::Update, &Cancel::default()).is_err());
        Plan::build(
            vec![item.clone()],
            Mode::Copies(out.clone()),
            &Cancel::default(),
        )?;
        item.track.stamp.check(&path)?;
        fs::remove_file(path)?;
    }
    let file = fixture(root, "01.flac")?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o770))?;
    assert!(plan(&file).is_err());
    Ok(())
}

#[test]
fn locked_original_and_edited_files_block_save_and_restore() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let path = fixture(root, "01.flac")?;
    let original = fs::read(&path)?;
    let cancel = Cancel::default();
    let base = root.join("journal");
    let held = File::open(&path)?;
    held.try_lock()?;
    assert!(
        save::run(plan(&path)?, &base, &cancel, |_| {})?
            .error
            .is_some()
    );
    assert_eq!(fs::read(&path)?, original);
    drop(held);

    let report = save::run(plan(&path)?, &base, &cancel, |_| {})?;
    assert_eq!(report.error, None);
    let edited = fs::read(&path)?;
    assert_ne!(edited, original);
    let mut journal = Journal::open(&report.journal)?;
    let held = File::open(&path)?;
    held.try_lock()?;
    assert!(journal.restore(0).is_err());
    assert_eq!(journal.records[0].phase, Phase::Completed);
    assert_eq!(fs::read(&path)?, edited);
    drop(held);
    journal.restore(0)?;
    assert_eq!(fs::read(&path)?, original);
    Ok(())
}

#[test]
#[ignore = "requires filesystem flags, ACLs and ownership fixtures from the VM"]
fn real_access_controls_and_supplementary_group() -> Result<()> {
    let path = std::env::var_os("DUBPLATE_VM_ROOT").expect("Run in the filesystem VM");
    let root = Path::new(&path);
    for name in ["foreign.flac", "flags.flac", "acl.flac"] {
        let path = root.join(name);
        let item = change(&path)?;
        assert!(
            Plan::build(vec![item.clone()], Mode::Update, &Cancel::default()).is_err(),
            "{name}"
        );
        item.track.stamp.check(&path)?;
    }
    let file = root.join("group.flac");
    let mut item = change(&file)?;
    item.patch.rename(&file, "inherited/file.flac".into())?;
    assert!(Plan::build(vec![item], Mode::Update, &Cancel::default()).is_err());
    assert_eq!(fs::read_dir(root.join("inherited"))?.count(), 0);

    let group = fs::metadata(&file)?.gid();
    assert_ne!(group, rustix::process::getegid().as_raw());
    let original = fs::read(&file)?;
    let report = save::run(
        plan(&file)?,
        &root.join("operations"),
        &Cancel::default(),
        |_| {},
    )?;
    assert_eq!(report.error, None);
    assert_eq!(fs::metadata(&file)?.gid(), group);
    Journal::open(&report.journal)?.restore(0)?;
    assert_eq!(fs::read(&file)?, original);
    assert_eq!(fs::metadata(&file)?.gid(), group);
    Ok(())
}
