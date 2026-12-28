//! Staged edits and replacement art convert to new AAC copies without touching
//! the generated FLAC originals or overwriting an existing copy.
use anyhow::{Context, Result, ensure};
use dubplate_engine::{
    art::{self, Picture},
    convert::{self, Format, Plan, Settings},
    edit::Patch,
    media,
    save::{Item, storage},
    tools::{self, Cancel},
};
use std::path::Path;

fn cover(path: &Path, left: [u8; 3], right: [u8; 3]) -> Result<()> {
    let image = image::RgbImage::from_fn(32, 32, |x, y| {
        let color = if (x / 8 + y / 8) % 2 == 0 {
            left
        } else {
            right
        };
        image::Rgb(color)
    });
    image.save(path)?;
    Ok(())
}

fn flac(path: &Path, title: &str, rate: &str, channels: &str) -> Result<()> {
    // Use the fixture's attached image. Runtime helpers have no image demuxer.
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac");
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, &source)?;
    cmd.args([
        "-t",
        "4",
        "-map",
        "0",
        "-ar",
        rate,
        "-ac",
        channels,
        "-c:a",
        "flac",
        "-sample_fmt",
        "s16",
        "-c:v",
        "copy",
        "-disposition:v",
        "attached_pic",
        "-metadata:s:v",
        "comment=Cover (front)",
        "-metadata",
        &format!("title={title}"),
        "-metadata",
        "artist=Generated Players",
        "-metadata",
        "album=Two Discs",
        "-metadata",
        "genre=Test Tone",
        "-metadata",
        "date=2026",
        "-metadata",
        "comment=drop this comment",
        "-metadata",
        "REPLAYGAIN_TRACK_GAIN=-4.0 dB",
        "-metadata",
        "X-LOCAL=not portable",
    ])
    .arg(path);
    tools::output(&mut cmd, &Cancel::default(), 1024)?;
    Ok(())
}

fn digest(path: &Path) -> Result<blake3::Hash> {
    Ok(blake3::hash(&std::fs::read(path)?))
}

fn run(
    items: &[Item],
    root: &Path,
    cancel: &Cancel,
    quality: u16,
) -> Result<(Plan, Vec<std::path::PathBuf>, Vec<u64>)> {
    let mut settings = Settings::default();
    settings.switch(Format::Aac);
    assert_eq!(settings.quality_name(), "256 kbps");
    settings.quality = quality;
    assert_eq!(settings.quality_name(), format!("{quality} kbps"));
    settings.template = "Disc {disc:02}/{track:02} - {title}".into();
    let plan = Plan::build(items.to_vec(), root, settings, cancel)?;
    let mut paths = Vec::new();
    let mut bitrates = Vec::new();
    for task in &plan.tasks {
        let path = convert::convert(&plan, task, cancel, |_| {})?;
        assert_eq!(path, task.target);
        let probe = media::probe(&path, cancel)?;
        assert_eq!(probe.audio().codec_name, "aac");
        assert_eq!(probe.audio().channels, task.item.track.channels);
        assert_eq!(probe.rate(), task.item.track.rate);
        let bitrate = probe
            .audio()
            .bit_rate
            .as_deref()
            .context("Missing AAC bitrate")?
            .parse::<u64>()?;
        let track = media::read(&path, cancel)?;
        let frames =
            dubplate_engine::playback::decode(&track, track.rate, 0., None, cancel, |_| Ok(()))?;
        let seconds = frames as f64 / f64::from(track.rate);
        ensure!(
            (seconds - task.item.track.duration).abs() < 0.1,
            "Decoded {seconds:.3} s instead of {:.3} s",
            task.item.track.duration
        );
        paths.push(path);
        bitrates.push(bitrate);
    }
    Ok((plan, paths, bitrates))
}

#[test]
fn staged_album_converts_to_targeted_aac_copies() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = storage::canonicalize(dir.path())?;
    let inputs = root.join("inputs");
    let exports = root.join("exports");
    let exports_192 = root.join("exports-192");
    std::fs::create_dir(&inputs)?;
    std::fs::create_dir(&exports)?;
    std::fs::create_dir(&exports_192)?;
    let old_cover = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/cover.jpg");
    let new_cover = inputs.join("new.png");
    cover(&new_cover, [180, 60, 30], [240, 200, 80])?;
    let old_picture = Picture::from_file(&old_cover, 3)?;
    let new_picture = Picture::from_file(&new_cover, 3)?;
    let first = inputs.join("disc1.flac");
    let second = inputs.join("disc2.flac");
    flac(&first, "Harbour Light", "44100", "2")?;
    flac(&second, "Night Ferry", "48000", "1")?;
    let tracks = [
        (first.clone(), 1u8, 1u8, "Harbour Light"),
        (second.clone(), 2, 2, "Night Ferry"),
    ];
    let originals: Vec<_> = tracks.iter().map(|t| digest(&t.0)).collect::<Result<_>>()?;
    let cancel = Cancel::default();
    let mut items = Vec::new();
    for (path, disc, track_number, title) in &tracks {
        let track = media::read(path, &cancel)?;
        let embedded = art::embedded(path)?;
        assert_eq!(embedded.len(), 1);
        assert_eq!(embedded[0].digest(), old_picture.digest());
        let mut patch = Patch::default();
        for (key, value) in [
            ("TITLE", format!("{title} (Staged)")),
            ("ARTIST", "Staged Players".into()),
            ("ALBUMARTIST", "Generated Ensemble".into()),
            ("ALBUM", "Two Discs (Edition)".into()),
            ("TRACKNUMBER", track_number.to_string()),
            ("TRACKTOTAL", "2".into()),
            ("DISCNUMBER", disc.to_string()),
            ("DISCTOTAL", "2".into()),
            ("COMPILATION", "1".into()),
        ] {
            patch.put(&track.tags, key, vec![value])?;
        }
        patch.put(&track.tags, "COMMENT", vec![])?;
        patch.art.insert(3, Some(new_picture.clone()));
        items.push(Item { track, patch });
    }

    let (plan_256, paths_256, bitrates_256) = run(&items, &exports, &cancel, 256)?;
    assert_eq!(plan_256.tasks.len(), 2);
    for ((task, path), (_, disc, track_number, title)) in
        plan_256.tasks.iter().zip(&paths_256).zip(&tracks)
    {
        let expected = exports
            .join(format!("Disc {disc:02}"))
            .join(format!("{track_number:02} - {title} (Staged).m4a"));
        assert_eq!(path, &expected);
        for key in ["REPLAYGAIN_TRACK_GAIN", "X-LOCAL"] {
            assert!(
                task.skipped.iter().any(|k| k == key),
                "{key} not skipped: {:?}",
                task.skipped
            );
        }
        let out = media::read(path, &cancel)?;
        for (key, value) in [
            ("TITLE", format!("{title} (Staged)")),
            ("ARTIST", "Staged Players".into()),
            ("ALBUMARTIST", "Generated Ensemble".into()),
            ("ALBUM", "Two Discs (Edition)".into()),
            ("GENRE", "Test Tone".into()),
            ("DATE", "2026".into()),
            ("TRACKNUMBER", track_number.to_string()),
            ("TRACKTOTAL", "2".into()),
            ("DISCNUMBER", disc.to_string()),
            ("DISCTOTAL", "2".into()),
            ("COMPILATION", "1".into()),
        ] {
            assert_eq!(out.get(key), value, "{key}");
        }
        assert!(!out.tags.contains_key("COMMENT"));
        for key in ["REPLAYGAIN_TRACK_GAIN", "X-LOCAL"] {
            assert!(!out.tags.contains_key(key), "{key}");
        }
        let embedded = art::embedded(path)?;
        assert_eq!(embedded.len(), 1);
        assert_eq!(embedded[0].kind, 3);
        assert_eq!(embedded[0].digest(), new_picture.digest());
        assert_ne!(embedded[0].digest(), old_picture.digest());
    }

    let before = digest(&paths_256[0])?;
    assert!(Plan::build(items.clone(), &exports, plan_256.settings.clone(), &cancel).is_err());
    assert!(convert::convert(&plan_256, &plan_256.tasks[0], &cancel, |_| {}).is_err());
    assert_eq!(digest(&paths_256[0])?, before);

    let (_, paths_192, bitrates_192) = run(&items, &exports_192, &cancel, 192)?;
    assert_eq!(paths_192.len(), 2);
    // Compare the stereo fixture. A mono stream can saturate below the
    // requested AAC target, even on the same encoder.
    let (high, low) = (bitrates_256[0], bitrates_192[0]);
    assert!(high > low + 20_000, "{high} vs {low}");
    assert!(low.abs_diff(192_000) < 20_000, "{low}");
    assert!(high.abs_diff(256_000) < 30_000, "{high}");
    for (original, (path, disc, track_number, title)) in originals.iter().zip(&tracks) {
        assert_eq!(
            digest(path)?,
            *original,
            "original {title} on disc {disc} track {track_number} changed"
        );
    }
    Ok(())
}
