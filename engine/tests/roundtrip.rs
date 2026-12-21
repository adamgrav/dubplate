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
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples")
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

fn check_mp3(version: &str) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = encode(
        dir.path(),
        "mp3",
        "libmp3lame",
        &["-id3v2_version", version, "-write_id3v1", "1"],
    )?;
    let bytes = std::fs::read(&path)?;
    assert_eq!(bytes[3], version.parse::<u8>()?);
    let cancel = Cancel::default();
    let t = media::read(&path, &cancel)?;
    assert_eq!(t.get("X-DUBPLATE-TEST"), "retain me");
    let mut patch = Patch::default();
    for (k, v) in [
        ("TITLE", "Voorjaar Δ"),
        ("ALBUMARTIST", "Uitvoerenden"),
        ("COMMENT", "Ellipsis…"),
        ("TRACKNUMBER", "03"),
        ("TRACKTOTAL", "12"),
        ("DISCNUMBER", "1"),
        ("DISCTOTAL", "2"),
        ("DATE", "1998"),
        ("X-LOCAL", "Hidden Δ"),
    ] {
        patch.put(&t.tags, k, vec![v.to_owned()])?;
    }
    patch.put(&t.tags, "GENRE", vec![])?;
    if version == "4" {
        patch.put(&t.tags, "ARTIST", vec!["One".into(), "Tŵo".into()])?;
    }
    patch.art.insert(
        3,
        Some(Picture::from_file(&samples().join("cover.jpg"), 3)?),
    );
    let stage = tag::prepare(&t, &patch, dir.path(), &cancel)?;
    let updated = media::read(stage.path(), &cancel)?;
    assert_eq!(updated.get("REPLAYGAIN_TRACK_GAIN"), "-4.23 dB");
    assert_eq!(updated.get("X-DUBPLATE-TEST"), "retain me");
    assert_eq!(updated.get("X-LOCAL"), "Hidden Δ");
    assert_eq!(updated.get("COMMENT"), "Ellipsis…");
    let check = std::fs::read(stage.path())?;
    assert_eq!(bytes[3], check[3]);
    assert_eq!(&bytes[bytes.len() - 128..], &check[check.len() - 128..]);
    let probe = media::probe(stage.path(), &cancel)?;
    assert_eq!(probe.format.tags["title"], "Voorjaar Δ");
    assert_eq!(probe.format.tags["track"], "03/12");
    assert_eq!(probe.format.tags["album_artist"], "Uitvoerenden");
    assert_eq!(art::embedded(stage.path())?.len(), 1);
    let mut partial = Patch::default();
    partial.put(&updated.tags, "TRACKTOTAL", vec!["15".into()])?;
    let final_copy = tag::prepare(&updated, &partial, dir.path(), &cancel)?;
    assert_eq!(
        media::probe(final_copy.path(), &cancel)?.format.tags["track"],
        "03/15"
    );
    Ok(())
}
#[test]
fn id3v23() -> Result<()> {
    check_mp3("3")
}
#[test]
fn id3v24() -> Result<()> {
    check_mp3("4")
}

#[test]
fn unknown_private_frame_and_flagged_header() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("test.mp3");
    let mut bytes = std::fs::read(samples().join("04.mp3"))?;
    let frame = b"PRIV\0\0\0\x06\0\0demo\0\x1f";
    bytes[9] += frame.len() as u8;
    bytes.splice(10..10, frame.iter().copied());
    std::fs::write(&path, &bytes)?;
    let cancel = Cancel::default();
    let track = media::read(&path, &cancel)?;
    let mut patch = Patch::default();
    patch.put(&track.tags, "TITLE", vec!["Changed".into()])?;
    let copy = tag::prepare(&track, &patch, dir.path(), &cancel)?;
    let edited = std::fs::read(copy.path())?;
    assert_eq!(&edited[10..10 + frame.len()], frame);
    bytes[5] = 0x20;
    std::fs::write(&path, &bytes)?;
    let flagged = media::read(&path, &cancel)?;
    assert!(tag::prepare(&flagged, &patch, dir.path(), &cancel).is_err());
    assert_eq!(std::fs::read(&path)?, bytes);
    Ok(())
}

fn check_m4a(codec: &str, fast: bool) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = encode(
        dir.path(),
        "m4a",
        codec,
        if fast {
            &["-movflags", "+faststart"]
        } else {
            &[]
        },
    )?;
    let cancel = Cancel::default();
    let t = media::read(&path, &cancel)?;
    let mut patch = Patch::default();
    for (k, v) in [
        ("TITLE", "Voorjaar Δ"),
        ("ALBUMARTIST", "Uitvoerenden"),
        ("COMMENT", "Ellipsis…"),
        ("TRACKNUMBER", "03"),
        ("TRACKTOTAL", "12"),
        ("DISCNUMBER", "1"),
        ("DISCTOTAL", "2"),
        ("DATE", "1998"),
        ("X-LOCAL", "Hidden Δ"),
        ("COMPILATION", "1"),
        ("BPM", "125"),
        ("ALBUMARTISTSORT", "A"),
    ] {
        patch.put(&t.tags, k, vec![v.to_owned()])?;
    }
    patch.put(&t.tags, "GENRE", vec![])?;
    patch.put(&t.tags, "ARTIST", vec!["One".into(), "Tŵo".into()])?;
    patch.art.insert(
        3,
        Some(Picture::from_file(&samples().join("cover.jpg"), 3)?),
    );
    let stage = tag::prepare(&t, &patch, dir.path(), &cancel)?;
    let updated = media::read(stage.path(), &cancel)?;
    assert_eq!(updated.tags["ARTIST"], ["One", "Tŵo"]);
    assert_eq!(updated.get("X-LOCAL"), "Hidden Δ");
    assert_eq!(updated.get("COMMENT"), "Ellipsis…");
    let probe = media::probe(stage.path(), &cancel)?;
    assert_eq!(probe.format.tags["title"], "Voorjaar Δ");
    assert_eq!(probe.format.tags["track"], "3/12");
    assert_eq!(probe.format.tags["album_artist"], "Uitvoerenden");
    assert_eq!(art::embedded(stage.path())?.len(), 1);
    let mut partial = Patch::default();
    partial.put(&updated.tags, "TRACKTOTAL", vec!["16".into()])?;
    let final_copy = tag::prepare(&updated, &partial, dir.path(), &cancel)?;
    assert_eq!(
        media::probe(final_copy.path(), &cancel)?.format.tags["track"],
        "3/16"
    );
    assert_eq!(
        tag::payload(final_copy.path(), &cancel)?,
        tag::payload(&path, &cancel)?
    );
    partial.art.insert(4, None);
    assert!(tag::prepare(&updated, &partial, dir.path(), &cancel).is_err());
    Ok(())
}
#[test]
fn m4a_aac() -> Result<()> {
    check_m4a("aac", false)
}
#[test]
fn m4a_alac_faststart() -> Result<()> {
    check_m4a("alac", true)
}

#[test]
fn album_preflight_renders_header_for_every_format_before_writing() -> Result<()> {
    use dubplate_engine::save::{Item, Mode, Plan};
    let d = tempfile::tempdir()?;
    let out = tempfile::tempdir()?;
    let cancel = Cancel::default();
    let mut album = vec![];
    for (ext, codec) in [
        ("flac", "flac"),
        ("ogg", "libvorbis"),
        ("opus", "libopus"),
        ("m4a", "aac"),
        ("mp3", "libmp3lame"),
    ] {
        let version: &[&str] = if ext == "mp3" {
            &["-id3v2_version", "3"]
        } else {
            &[]
        };
        let track = media::read(&encode(d.path(), ext, codec, version)?, &cancel)?;
        let mut patch = Patch::default();
        patch.put(&track.tags, "DATE", vec!["2023".into()])?;
        album.push(Item { track, patch });
    }
    let mode = Mode::Copies(out.path().to_owned());
    assert_eq!(
        Plan::build(album.clone(), mode.clone(), &cancel)?
            .steps
            .len(),
        5
    );
    let last = album.last_mut().unwrap();
    last.patch
        .put(&last.track.tags, "DATE", vec!["2023-02".into()])?;
    let err = Plan::build(album.clone(), mode.clone(), &cancel).unwrap_err();
    assert!(format!("{err:#}").contains("untitled.mp3: Use a four-digit year"));
    let mp4 = &mut album[3];
    mp4.patch
        .put(&mp4.track.tags, "BPM", vec!["130.2".into()])?;
    let err = Plan::build(album, mode, &cancel).unwrap_err();
    assert!(format!("{err:#}").contains("untitled.m4a: M4A tempo"));
    assert_eq!(std::fs::read_dir(out.path())?.count(), 0);
    Ok(())
}

#[test]
fn legacy_tag_does_not_get_shadowed_by_a_new_id3_block() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = encode(
        dir.path(),
        "mp3",
        "libmp3lame",
        &["-id3v2_version", "3", "-write_id3v1", "1"],
    )?;
    let bytes = std::fs::read(&path)?;
    assert_eq!(&bytes[bytes.len() - 128..bytes.len() - 125], b"TAG");
    let offset = 10
        + bytes[6..10]
            .iter()
            .fold(0usize, |x, b| x * 128 + *b as usize);
    std::fs::write(&path, &bytes[offset..])?;
    let cancel = Cancel::default();
    let t = media::read(&path, &cancel)?;
    assert!(!tag::supported(&t));
    let mut patch = Patch {
        name: Some("Renamed.mp3".into()),
        ..Default::default()
    };
    let copy = tag::prepare(&t, &patch, dir.path(), &cancel)?;
    assert_eq!(&std::fs::read(copy.path())?[..], &bytes[offset..]);
    patch.put(&t.tags, "TITLE", vec!["Replacement".into()])?;
    assert!(tag::prepare(&t, &patch, dir.path(), &cancel).is_err());
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn album_swap_preserves_pcm_timing_and_restores_every_writable_format() -> Result<()> {
    use anyhow::ensure;
    use dubplate_engine::save::{self, Item, Journal, Mode, Plan};
    use std::fs;
    fn decoded(path: &Path) -> Result<Vec<u8>> {
        let mut cmd = tools::command("ffmpeg");
        tools::input(&mut cmd, path)?;
        cmd.args([
            "-map",
            "0:a:0",
            "-vn",
            "-c:a",
            "pcm_f32le",
            "-f",
            "f32le",
            "pipe:1",
        ]);
        tools::output(&mut cmd, &Cancel::default(), 4 * 1024 * 1024)
    }
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let cancel = Cancel::default();
    let mut items = vec![];
    let mut originals = vec![];
    let cover = Picture::from_file(&samples().join("cover.jpg"), 3)?;
    for (i, (ext, codec, args)) in [
        ("flac", "flac", &[][..]),
        ("mp3", "libmp3lame", &["-id3v2_version", "3"]),
        ("mp3", "libmp3lame", &["-id3v2_version", "4"]),
        ("ogg", "libvorbis", &[]),
        ("opus", "libopus", &[]),
        ("m4a", "aac", &[]),
        ("m4a", "alac", &["-movflags", "+faststart"]),
    ]
    .into_iter()
    .enumerate()
    {
        let path = root.join(format!("Étude {i}.{ext}"));
        fs::rename(encode(&root, ext, codec, args)?, &path)?;
        xattr::set(&path, "org.dubplate.test", b"retained")?;
        let track = media::read(&path, &cancel)?;
        let mut patch = Patch::default();
        for (k, v) in [
            ("TITLE", "Lumière · 潮"),
            ("ALBUMARTIST", "North Pier Collective"),
            ("ARTISTSORT", "Pier, North"),
            ("ALBUMSORT", "Studies, Tidal"),
            ("COMPOSER", "Duo ∆"),
            ("COMPILATION", "1"),
            ("TRACKNUMBER", "3"),
            ("TRACKTOTAL", "12"),
            ("DISCNUMBER", "2"),
            ("DISCTOTAL", "3"),
            ("BPM", "122"),
            ("COMMENT", "North; south"),
            ("ISRC", "ZZAAA2600001"),
            ("CATALOGNUMBER", "DP-001"),
            ("GENRE", "Electronic"),
            ("DATE", "2026"),
        ] {
            patch.put(&track.tags, k, vec![v.to_owned()])?;
        }
        patch.art.insert(3, Some(cover.clone()));
        patch.rename(&path, format!("Final/{i:02} · Lumière.{ext}").into())?;
        originals.push((fs::read(&path)?, decoded(&path)?));
        items.push(Item { track, patch });
    }
    let plan = Plan::build(items, Mode::Update, &cancel)?;
    let result = save::run(plan, &root.join("journal"), &cancel, |_| {})?;
    ensure!(
        result.error.is_none(),
        "Direct save failed: {:?}",
        result.error
    );
    assert_eq!(result.completed.len(), originals.len());
    for (i, (source, dest)) in result.completed.iter().enumerate() {
        assert!(!source.exists());
        let t = media::read(dest, &cancel)?;
        assert_eq!(t.title(), "Lumière · 潮");
        assert_eq!(t.get("ARTISTSORT"), "Pier, North");
        assert_eq!(t.get("TRACKTOTAL"), "12");
        assert_eq!(t.get("COMMENT"), "North; south");
        assert_eq!(art::embedded(dest)?[0].data, cover.data);
        assert_eq!(
            xattr::get(dest, "org.dubplate.test")?,
            Some(b"retained".to_vec())
        );
        let pcm = decoded(dest)?;
        ensure!(
            !pcm.is_empty() && pcm == originals[i].1,
            "Decoded bytes or timing changed on {}",
            dest.display()
        );
    }
    for (i, (source, dest)) in result.completed.iter().enumerate().rev() {
        Journal::open(&result.journal)?.restore(i)?;
        assert!(!dest.exists());
        ensure!(fs::read(source)? == originals[i].0, "Restored bytes differ");
        Journal::open(&result.journal)?.cleanup(i)?;
    }
    Ok(())
}
