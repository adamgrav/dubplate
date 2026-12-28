//! Exercise the public write paths on an ext4 or Btrfs scratch directory.
#![cfg(target_os = "linux")]

use anyhow::Result;
use dubplate_engine::{
    convert::{self, Progress, Settings},
    edit::Patch,
    media,
    save::{self, Item, Mode, Phase, storage},
    tools::Cancel,
};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

fn source(dir: &Path) -> Result<Item> {
    let path = dir.join("Café.flac");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
        &path,
    )?;
    let track = media::read(&path, &Cancel::default())?;
    let mut patch = Patch::default();
    patch.put(&track.tags, "TITLE", vec!["Edited".into()])?;
    Ok(Item { track, patch })
}

#[test]
fn mount_permissions_and_links_are_checked_before_writing() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    storage::local(root, false)?;
    assert!(storage::local(Path::new("/proc"), false).is_err());
    let item = source(root)?;
    let cancel = Cancel::default();
    let plan = || {
        convert::Plan::build(
            vec![item.clone()],
            root,
            Settings {
                template: "Disc/Set/{filename}".into(),
                ..Settings::default()
            },
            &cancel,
        )
    };
    let disc = root.join("Disc");
    fs::create_dir(&disc)?;
    fs::set_permissions(&disc, fs::Permissions::from_mode(0o500))?;
    assert!(plan().is_err());
    fs::set_permissions(&disc, fs::Permissions::from_mode(0o700))?;
    let pending = plan()?;
    fs::rename(&disc, root.join("old"))?;
    fs::create_dir(&disc)?;
    assert!(convert::convert(&pending, &pending.tasks[0], &cancel, |_| {}).is_err());
    assert!(!disc.join("Set").exists());
    symlink(root, disc.join("Set"))?;
    assert!(plan().is_err());
    Ok(())
}

#[test]
fn equivalent_existing_and_late_names_survive() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let item = source(root)?;
    let original = fs::read(&item.track.path)?;
    let cancel = Cancel::default();
    let alias = root.join("CAFE\u{301}.M4A");
    let plan = || convert::Plan::build(vec![item.clone()], root, Settings::default(), &cancel);
    let p = plan()?;
    let result = convert::convert(&p, &p.tasks[0], &cancel, |progress| {
        if matches!(progress, Progress::Checking) {
            fs::write(&alias, b"other").unwrap();
        }
    });
    assert!(result.is_err());
    assert!(!p.tasks[0].target.exists());
    assert_eq!(fs::read(&alias)?, b"other");
    assert!(plan().is_err());

    let copies = root.join("copies");
    fs::create_dir(&copies)?;
    let copy = || save::Plan::build(vec![item.clone()], Mode::Copies(copies.clone()), &cancel);
    let alias = copies.join("cafe\u{301}.flac");
    let r = save::run(copy()?, &root.join("journal"), &cancel, |record| {
        if record.phase == Phase::Prepared {
            fs::write(&alias, b"another").unwrap();
        }
    })?;
    assert!(r.error.is_some());
    assert!(copy().is_err());
    assert_eq!(fs::read(&alias)?, b"another");
    assert_eq!(fs::read_dir(&copies)?.count(), 1);
    assert_eq!(fs::read(&item.track.path)?, original);
    Ok(())
}

#[test]
fn changed_source_and_replaced_output_folder_stop_a_copy() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut item = source(root)?;
    let cancel = Cancel::default();
    let out = root.join("output");
    fs::create_dir(&out)?;
    item.patch
        .rename(&item.track.path, "new/track.flac".into())?;
    let plan = || save::Plan::build(vec![item.clone()], Mode::Copies(out.clone()), &cancel);
    let reviewed = plan()?;
    fs::rename(&out, root.join("moved"))?;
    fs::create_dir(&out)?;
    let journal = root.join("journal");
    assert!(
        save::run(reviewed, &journal, &cancel, |_| {})?
            .error
            .is_some()
    );
    assert!(!out.join("new").exists());
    let r = save::run(plan()?, &journal, &cancel, |record| {
        if record.phase == Phase::Prepared {
            fs::write(&item.track.path, b"new source").unwrap();
        }
    })?;
    assert!(r.error.is_some());
    assert_eq!(fs::read_dir(out.join("new"))?.count(), 0);
    assert_eq!(fs::read(item.track.path)?, b"new source");
    Ok(())
}

#[test]
#[ignore = "requires the read-only and bind mounts from the Linux filesystem VM"]
fn mount_boundaries_in_the_disposable_vm() -> Result<()> {
    let path = std::env::var_os("DUBPLATE_VM_ROOT").expect("Run in the filesystem VM");
    let root = Path::new(&path);
    storage::local(root, false)?;
    assert!(storage::local(&root.join("readonly"), false).is_err());
    assert!(storage::local(Path::new("/run"), false).is_err());
    assert!(storage::folder(root, &root.join("bind/new/a.flac"), true).is_err());
    assert!(!root.join("new").exists());
    Ok(())
}
