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

#[test]
fn replacing_a_stage_never_truncates_or_unlinks_the_replacement() -> Result<()> {
    for point in ["encode", "transfer", "verify"] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let item = source(root)?;
        let cancel = Cancel::default();
        let plan = convert::Plan::build(vec![item.clone()], root, Settings::default(), &cancel)?;
        let mut replaced = None;
        let result = convert::convert(&plan, &plan.tasks[0], &cancel, |progress| {
            let at = match progress {
                Progress::Encoding(_) => "encode",
                Progress::Transferring => "transfer",
                Progress::Checking => "verify",
            };
            if at == point && replaced.is_none() {
                let name = fs::read_dir(root)
                    .unwrap()
                    .flatten()
                    .find(|e| e.file_name().to_string_lossy().starts_with(".dubplate-"))
                    .unwrap()
                    .path();
                fs::remove_file(&name).unwrap();
                fs::write(&name, b"unrelated file").unwrap();
                replaced = Some(name);
            }
        });
        assert!(result.is_err());
        assert_eq!(fs::read(replaced.unwrap())?, b"unrelated file");
        assert!(!plan.tasks[0].target.exists());
        item.track.stamp.check(&item.track.path)?;
    }
    Ok(())
}

#[test]
fn aliases_in_the_batch_and_image_outputs_are_checked() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let mut first = source(root)?;
    let mut second = first.clone();
    let cancel = Cancel::default();
    let duplicate = root.join("b.flac");
    fs::copy(&first.track.path, &duplicate)?;
    second.track = media::read(&duplicate, &cancel)?;
    first
        .patch
        .rename(&first.track.path, "Disc/a.flac".into())?;
    second
        .patch
        .rename(&second.track.path, "disc/b.flac".into())?;
    let items = vec![first, second];
    assert!(save::Plan::build(items.clone(), Mode::Copies(root.into()), &cancel).is_err());
    let mut items = items;
    for (item, artist) in items.iter_mut().zip(["Café", "CAFE\u{301}"]) {
        item.patch
            .put(&item.track.tags, "ARTIST", vec![artist.into()])?;
    }
    let settings = Settings {
        template: "{artist}/{filename}".into(),
        ..Settings::default()
    };
    assert!(convert::preview(items, &settings, &cancel).is_err());
    assert!(!root.join("Disc").exists());

    let picture = dubplate_engine::art::embedded(&duplicate)?.remove(0);
    picture.export(&root.join("Cover.jpg"))?;
    assert!(picture.export(&root.join("cover.JPG")).is_err());
    assert!(!root.join("cover.JPG").exists());
    Ok(())
}

#[test]
fn interrupted_copies_keep_only_a_recognizable_private_stage() -> Result<()> {
    use std::{env, process};
    if let Some(dir) = env::var_os("DUBPLATE_COPY_TEST") {
        let root = Path::new(&dir);
        let point = env::var("DUBPLATE_COPY_PHASE")?;
        let cancel = Cancel::default();
        let plan = save::Plan::build(vec![source(root)?], Mode::Copies(root.join("out")), &cancel)?;
        save::run(plan, &root.join("journal"), &cancel, |record| {
            if format!("{:?}", record.phase) == point {
                process::exit(57);
            }
        })?;
        panic!("Did not reach {point}");
    }
    for phase in [Phase::Staging, Phase::Prepared, Phase::Completed] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let out = root.join("out");
        fs::create_dir(&out)?;
        let status = process::Command::new(env::current_exe()?)
            .args([
                "--exact",
                "interrupted_copies_keep_only_a_recognizable_private_stage",
            ])
            .env("DUBPLATE_COPY_TEST", root)
            .env("DUBPLATE_COPY_PHASE", format!("{phase:?}"))
            .status()?;
        assert_eq!(status.code(), Some(57));
        let path = save::journals(&root.join("journal"))?.remove(0);
        let mut j = save::Journal::open(&path)?;
        let r = &j.records[0];
        assert_eq!(r.phase, phase);
        r.original.check(&r.source)?;
        assert_eq!(r.destination.exists(), phase == Phase::Completed);
        if phase != Phase::Completed {
            j.cleanup(0)?;
            assert_eq!(fs::read_dir(out)?.count(), 0);
        } else {
            assert_eq!(
                media::read(&r.destination, &Cancel::default())?.get("TITLE"),
                "Edited"
            );
            assert_eq!(fs::read_dir(out)?.count(), 1);
        }
    }
    Ok(())
}
