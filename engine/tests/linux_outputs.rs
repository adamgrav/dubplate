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
    assert!(!root.join("bind/new").exists());
    if root.join("sub").exists() {
        assert!(storage::folder(root, &root.join("sub/new/a.flac"), true).is_err());
        assert!(!root.join("sub/new").exists());
    }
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
            drop(j);
            // Lose the acknowledgement after the atomic rename. Restart
            // must confirm publication once and clear the interruption.
            let bytes = fs::read(&path)?;
            let end = bytes[..bytes.len() - 1]
                .iter()
                .rposition(|b| *b == b'\n')
                .unwrap()
                + 1;
            fs::write(&path, &bytes[..end])?;
            let journal = root.join("journal");
            assert!(save::latest_interruption(&journal)?.is_some());
            assert_eq!(save::settle(&journal)?, 1);
            assert_eq!(save::latest_interruption(&journal)?, None);
            assert_eq!(save::settle(&journal)?, 0);
            assert_eq!(
                save::Journal::open(&path)?.records[0].phase,
                Phase::Completed
            );
        }
    }
    Ok(())
}

#[test]
#[ignore = "reserves space on the disposable VM test disk only"]
fn filesystem_full_during_staging() -> Result<()> {
    fill_test_disk(false)?;
    fill_test_disk(true)
}

fn fill_test_disk(update: bool) -> Result<()> {
    use rustix::fs::{FallocateFlags, fallocate};
    let root = Path::new("/mnt/work");
    assert_eq!(std::env::var("DUBPLATE_VM_ROOT")?, "/mnt/work");
    assert!(Path::new("/mnt/dubplate-test-disk").is_file());
    assert!(fs2::total_space(root)? <= 1024 * 1024 * 1024);
    let tmp = tempfile::tempdir_in(root)?;
    let dir = tmp.path();
    let item = source(dir)?;
    let cancel = Cancel::default();
    let out = dir.join("out");
    fs::create_dir(&out)?;
    let mode = if update {
        Mode::Update
    } else {
        Mode::Copies(out.clone())
    };
    let plan = save::Plan::build(vec![item.clone()], mode, &cancel)?;
    let filler = tempfile::tempfile_in(dir)?;
    let result = save::run(plan, &dir.join("journal"), &cancel, |record| {
        if record.phase == Phase::Staging {
            // Reserve the remaining space only after the actual space checks.
            let mut offset = 0;
            for step in [64 << 20, 1 << 20, 256 << 10] {
                loop {
                    match fallocate(&filler, FallocateFlags::empty(), offset, step) {
                        Ok(()) => offset += step,
                        Err(rustix::io::Errno::NOSPC) => break,
                        Err(e) => panic!("Cannot reserve test space: {e}"),
                    }
                }
            }
        }
    });
    filler.set_len(0)?;
    let message = match result {
        Ok(report) => report.error.expect("Unexpected success on a full disk"),
        Err(e) => format!("{e:#}"),
    };
    assert!(message.contains("os error 28"), "{message}");
    item.track.stamp.check(&item.track.path)?;
    assert_eq!(fs::read_dir(out)?.count(), 0);
    assert!(
        fs::read_dir(dir)?
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().starts_with(".dubplate-"))
    );
    Ok(())
}

#[test]
fn moving_a_directory_during_encoding_keeps_the_new_location_untouched() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let item = source(root)?;
    let cancel = Cancel::default();
    let out = root.join("out");
    let moved = root.join("old");
    fs::create_dir(&out)?;
    let plan = convert::Plan::build(vec![item.clone()], &out, Settings::default(), &cancel)?;
    let result = convert::convert(&plan, &plan.tasks[0], &cancel, |progress| {
        if matches!(progress, Progress::Encoding(_)) && !moved.exists() {
            fs::rename(&out, &moved).unwrap();
            fs::create_dir(&out).unwrap();
            let name = fs::read_dir(&moved)
                .unwrap()
                .next()
                .unwrap()
                .unwrap()
                .file_name();
            fs::write(out.join(name), b"unrelated").unwrap();
        }
    });
    assert!(result.is_err());
    assert_eq!(fs::read_dir(moved)?.count(), 0);
    assert!(!plan.tasks[0].target.exists());
    assert_eq!(
        fs::read(fs::read_dir(out)?.next().unwrap()?.path())?,
        b"unrelated"
    );
    item.track.stamp.check(&item.track.path)
}

#[test]
fn unwinding_a_callback_does_not_remove_a_replacement() -> Result<()> {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    for copy in [false, true] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let item = source(root)?;
        let cancel = Cancel::default();
        let out = root.join("output");
        fs::create_dir(&out)?;
        let replace = || {
            let path = fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
            fs::remove_file(&path).unwrap();
            fs::write(&path, b"unrelated").unwrap();
            panic!("simulated consumer panic");
        };
        let result = catch_unwind(AssertUnwindSafe(|| -> Result<()> {
            if copy {
                let plan =
                    save::Plan::build(vec![item.clone()], Mode::Copies(out.clone()), &cancel)?;
                save::run(plan, &root.join("journal"), &cancel, |r| {
                    if r.phase == Phase::Prepared {
                        replace()
                    }
                })?;
            } else {
                let plan =
                    convert::Plan::build(vec![item.clone()], &out, Settings::default(), &cancel)?;
                convert::convert(&plan, &plan.tasks[0], &cancel, |p| {
                    if matches!(p, Progress::Checking) {
                        replace()
                    }
                })?;
            }
            Ok(())
        }));
        assert!(result.is_err());
        assert_eq!(fs::read_dir(&out)?.count(), 1);
        assert_eq!(
            fs::read(fs::read_dir(&out)?.next().unwrap()?.path())?,
            b"unrelated"
        );
        item.track.stamp.check(&item.track.path)?;
    }
    Ok(())
}
