//! Disposable synthetic files verify tag round trips across independent readers.
use anyhow::Result;
use dubplate_engine::{
    art::{self, Picture},
    edit::Patch,
    media, tag,
    tools::{self, Cancel},
};
use std::path::{Path, PathBuf};
fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples")
}

fn encode(dir: &Path, ext: &str, codec: &str, extra: &[&str]) -> Result<PathBuf> {
    let out = dir.join(format!("untitled.{ext}"));
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, &samples().join("01.flac"))?;
    cmd.args([
        "-map",
        "0:a:0",
        "-t",
        "2",
        "-c:a",
        codec,
        "-metadata",
        "REPLAYGAIN_TRACK_GAIN=-4.23 dB",
        "-metadata",
        "X-DUBPLATE-TEST=retain me",
        "-metadata",
        "CUESHEET=synthetic index",
        "-metadata",
        "genre=Electronic",
    ])
    .args(extra)
    .arg(&out);
    tools::output(&mut cmd, &Cancel::default(), 1024)?;
    Ok(out)
}

fn check_vorbis(ext: &str, codec: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = encode(dir.path(), ext, codec, &[])?;
    let cancel = Cancel::default();
    let track = media::read(&path, &cancel)?;
    assert_eq!(track.get("X-DUBPLATE-TEST"), "retain me");
    let mut draft = Patch::default();
    for (k, v) in [
        ("ARTIST", vec!["One", "Tŵo"]),
        ("TITLE", vec!["Föhn Δ"]),
        ("GENRE", vec![]),
        ("ALBUMARTIST", vec!["Various Artists"]),
        ("TRACKNUMBER", vec!["03"]),
        ("TRACKTOTAL", vec!["9"]),
        ("X-LOCAL", vec!["New"]),
    ] {
        draft.put(&track.tags, k, v.into_iter().map(String::from).collect())?;
    }
    for kind in [3, 4] {
        draft.art.insert(
            kind,
            Some(Picture::from_file(&samples().join("cover.jpg"), kind)?),
        );
    }
    let stage = tag::prepare(&track, &draft, dir.path(), &cancel)?;
    let check = media::read(stage.path(), &cancel)?;
    assert_eq!(check.get("REPLAYGAIN_TRACK_GAIN"), "-4.23 dB");
    assert_eq!(check.get("CUESHEET"), "synthetic index");
    assert_eq!(check.get("X-DUBPLATE-TEST"), "retain me");
    assert_eq!(check.tags["ARTIST"], ["One", "Tŵo"]);
    assert_eq!(art::embedded(stage.path())?.len(), 2);
    let probe = media::probe(stage.path(), &cancel)?;
    let tags = probe
        .format
        .tags
        .iter()
        .chain(probe.audio().tags.iter())
        .collect::<Vec<_>>();
    assert!(
        tags.iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("title") && *v == "Föhn Δ")
    );
    assert!(!tags.iter().any(|(k, _)| k.eq_ignore_ascii_case("genre")));
    let mut remove = Patch::default();
    remove.art.insert(4, None);
    let last = tag::prepare(&check, &remove, dir.path(), &cancel)?;
    assert_eq!(art::embedded(last.path())?.len(), 1);
    assert_eq!(
        tag::payload(&path, &cancel)?,
        tag::payload(last.path(), &cancel)?
    );
    track.stamp.check(&path)?;
    Ok(())
}
#[test]
fn flac() -> Result<()> {
    check_vorbis("flac", "flac")
}
#[test]
fn opus() -> Result<()> {
    check_vorbis("opus", "libopus")
}
#[test]
fn vorbis() -> Result<()> {
    check_vorbis("ogg", "libvorbis")
}
