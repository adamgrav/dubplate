//! Windows exports new files but never replaces originals.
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
use std::path::Path;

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

    let Err(error) = Plan::build(items.clone(), Mode::Update, &cancel) else {
        panic!("updates must be refused");
    };
    assert!(format!("{error:#}").contains("Export copies"), "{error:#}");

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
