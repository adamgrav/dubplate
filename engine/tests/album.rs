//! The daily workflow, from an unmodified folder through restart and export.
use anyhow::{Result, ensure};
use dubplate_engine::{
    art, drafts,
    edit::{History, Patch, number},
    media,
    save::{self, Item, Mode, Plan},
    tag,
    template::Template,
    tools::Cancel,
};
use std::path::Path;
use std::process::Command;

fn album(use_kid3: bool) -> Result<()> {
    let root = tempfile::tempdir()?;
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples");
    let inputs = root.path().join("unprocessed");
    let exports = root.path().join("result");
    let state = root.path().join("state");
    std::fs::create_dir(&inputs)?;
    std::fs::create_dir(&exports)?;
    let cancel = Cancel::default();
    let mut tracks = Vec::new();
    let discs = ["01", "1", "2", "02"];
    for (i, name) in ["01.flac", "02.flac", "03.m4a", "04.mp3"]
        .iter()
        .enumerate()
    {
        let master = media::read(&source.join(name), &cancel)?;
        let mut credits = Patch::default();
        credits.put(&master.tags, "ARTIST", vec![format!("Player {}", i + 1)])?;
        credits.put(&master.tags, "DISCNUMBER", vec![discs[i].to_owned()])?;
        let path = inputs.join(name);
        tag::prepare(&master, &credits, &inputs, &cancel)?.persist_noclobber(&path)?;
        tracks.push(media::read(&path, &cancel)?);
    }
    let cover = art::embedded(&tracks[0].path)?[0].resized(320)?;
    let numbers = number(&tracks, 1, 1)?;
    let naming = Template::parse("Disc {disc:01}/{track:02} - {title}")?;
    let mut edits = History::default();
    edits.edit(&tracks, None, |i, t, patch| {
        for (field, value) in [
            ("ALBUMARTIST", "North Pier Collective".to_string()),
            ("DISCTOTAL", "2".into()),
            ("COMPILATION", "1".into()),
        ] {
            patch.put(&t.tags, field, vec![value])?;
        }
        for (field, values) in &numbers[i] {
            patch.put(&t.tags, field, values.clone())?;
        }
        patch.art.insert(3, Some(cover.clone()));
        let target = naming.render(&patch.preview(t), &media::extension(&t.path))?;
        patch.rename(&t.path, target)
    })?;
    assert_eq!(edits.undo().len(), 4);
    assert!(edits.pending().is_empty());
    assert_eq!(edits.redo().len(), 4);
    drafts::Session::open(&state)?
        .0
        .save(edits.pending(), &cancel)?;
    drop(edits);
    let restored = History::restore(drafts::Session::open(&state)?.1);
    let mut items = Vec::new();
    for t in &tracks {
        let track = media::read(&t.path, &cancel)?;
        items.push(Item {
            patch: restored.patch(&track)?,
            track,
        });
    }
    let plan = Plan::build(items, Mode::Copies(exports.clone()), &cancel)?;
    let result = save::run(plan, &state.join("journals"), &cancel, |_| {})?;
    ensure!(result.error.is_none(), "Export failed: {:?}", result.error);
    assert_eq!(result.completed.len(), 4);
    for (i, (path, dest)) in result.completed.iter().enumerate() {
        tracks[i].stamp.check(path)?;
        assert_eq!(tag::payload(path, &cancel)?, tag::payload(dest, &cancel)?);
        let t = media::read(dest, &cancel)?;
        let artist = format!("Player {}", i + 1);
        assert_eq!(t.get("ARTIST"), artist);
        assert_eq!(t.get("ALBUMARTIST"), "North Pier Collective");
        assert_eq!(t.get("COMPILATION"), "1");
        assert_eq!(t.get("TRACKTOTAL"), "2");
        assert_eq!(t.get("DISCTOTAL"), "2");
        assert_eq!(t.get("DISCNUMBER"), discs[i]);
        assert_eq!(t.get("TRACKNUMBER"), (i % 2 + 1).to_string());
        assert_eq!(t.get("TITLE"), tracks[i].title());
        assert!(dest.starts_with(
            save::storage::canonicalize(&exports)?.join(format!("Disc {}", i / 2 + 1))
        ));
        assert_eq!(&art::embedded(dest)?[0].data, &cover.data);
        if use_kid3 {
            let cli = std::env::var_os("KID3_CLI").unwrap_or_else(|| "kid3-cli".into());
            let read = Command::new(cli)
                .env("HOME", &state)
                .env("XDG_CONFIG_HOME", &state)
                .env("LANG", "en_US.UTF-8")
                .args(["-c", "get all 2"])
                .arg(dest)
                .output()?;
            let report = String::from_utf8_lossy(&read.stdout);
            println!("{report}");
            ensure!(
                read.status.success(),
                "Kid3 failed: {}",
                String::from_utf8_lossy(&read.stderr)
            );
            let field = |key| {
                report
                    .lines()
                    .find_map(|line| line.trim_start().strip_prefix(key).map(str::trim))
            };
            for (key, total, expected) in [
                ("Track Number", "Total Tracks", i % 2 + 1),
                ("Disc Number", "Total Discs", i / 2 + 1),
            ] {
                let mut parts = field(key).unwrap_or_default().split('/');
                assert_eq!(parts.next().unwrap().parse::<usize>()?, expected);
                assert_eq!(parts.next().or_else(|| field(total)), Some("2"));
            }
            for value in [
                artist.as_str(),
                "North Pier Collective",
                tracks[i].title(),
                "Picture",
            ] {
                ensure!(report.contains(value), "Kid3 did not find {value}");
            }
        }
    }
    Ok(())
}

#[test]
fn mixed_artist_double_disc_after_restart() -> Result<()> {
    album(false)
}

#[test]
#[ignore = "optional external reader, set KID3_CLI to the executable"]
fn read_export_in_kid3() -> Result<()> {
    album(true)
}
