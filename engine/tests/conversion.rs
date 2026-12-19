use anyhow::{Context, Result};
use dubplate_engine::{
    art,
    convert::{self, FORMATS, Format, Plan, Settings},
    edit::Patch,
    media,
    save::Item,
    tools::{self, Cancel},
};
use std::path::Path;
fn item(root: &Path) -> Result<Item> {
    let out = root.join("source.flac");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/01.flac");
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, &source)?;
    cmd.args([
        "-t",
        "2",
        "-map",
        "0",
        "-c:a",
        "flac",
        "-sample_fmt",
        "s16",
        "-c:v",
        "copy",
        "-disposition:v",
        "attached_pic",
        "-metadata",
        "REPLAYGAIN_TRACK_GAIN=-5.0 dB",
    ])
    .arg(&out);
    tools::output(&mut cmd, &Cancel::default(), 1024)?;
    let track = media::read(&out, &Cancel::default())?;
    let mut patch = Patch::default();
    patch.put(&track.tags, "TITLE", vec!["Converted ∆".into()])?;
    patch.put(&track.tags, "ARTIST", vec!["Artist".into(), "Other".into()])?;
    Ok(Item { track, patch })
}
#[test]
fn all_presets() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let item = item(root)?;
    let cancel = Cancel::default();
    let mut errors = vec![];
    for &format in FORMATS {
        let mut settings = Settings::default();
        settings.switch(format);
        settings.template = format!("exports/{format:?}/{{track:02}} - {{title}}");
        let names = convert::preview(vec![item.clone()], &settings, &cancel)?;
        assert!(names[0].target.is_relative());
        let plan = Plan::build(vec![item.clone()], root, settings, &cancel)?;
        assert_eq!(plan.tasks[0].target, plan.root.join(&names[0].target));
        assert_eq!(plan.tasks[0].skipped, names[0].skipped);
        let result = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {});
        let path = match result {
            Ok(path) => path,
            Err(e) => {
                errors.push(format!("{format:?}: {e:#}"));
                continue;
            }
        };
        let out =
            media::read(&path, &cancel).with_context(|| format!("{format:?} could not reopen"))?;
        if format.tags() {
            assert_eq!(out.get("TITLE"), "Converted ∆", "{format:?}");
            assert_eq!(out.tags["ARTIST"], ["Artist", "Other"]);
            assert!(!out.tags.contains_key("REPLAYGAIN_TRACK_GAIN"));
            assert_eq!(art::embedded(&path)?.len(), 1, "{format:?}");
        }
        assert!(convert::convert(&plan, &plan.tasks[0], &cancel, |_| {}).is_err());
        // Feed each result through the same input path a later session uses.
        // This exercises PCM and raw AAC inputs as well as tagged sources.
        let mut next = Settings::default();
        if format == Format::Opus {
            next.switch(Format::Flac);
        }
        next.template = format!("reopened/{format:?}/{{filename}}");
        let source = Item {
            track: out,
            patch: Patch::default(),
        };
        let converted = Plan::build(vec![source.clone()], root, next, &cancel)?;
        let second = convert::convert(&converted, &converted.tasks[0], &cancel, |_| {})
            .with_context(|| format!("using {format:?} as input"))?;
        let inspected = media::read(&second, &cancel)?;
        assert_eq!(
            inspected.codec,
            if format == Format::Opus {
                "FLAC"
            } else {
                "Opus"
            }
        );
        if format.tags() {
            assert_eq!(inspected.tags["ARTIST"], ["Artist", "Other"]);
            assert_eq!(art::embedded(&second)?.len(), 1);
        }
        source.track.stamp.check(&path)?;
        item.track.stamp.check(&item.track.path)?;
    }
    assert!(errors.is_empty(), "{errors:#?}");
    Ok(())
}
#[test]
fn cancellation_and_resampling() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let item = item(root)?;
    let token = Cancel::default();
    let mut settings = Settings::default();
    settings.switch(Format::Flac);
    settings.quality = 24;
    settings.rate = 96000;
    settings.template = "new/{filename}".into();
    let plan = Plan::build(vec![item.clone()], root, settings, &token)?;
    let out = convert::convert(&plan, &plan.tasks[0], &token, |_| {})?;
    let track = media::read(&out, &token)?;
    assert_eq!((track.bits, track.rate), (24, 96000));
    let mut opts = Settings::default();
    opts.switch(Format::Wav);
    opts.rate = 44100;
    opts.quality = 16;
    let down = Plan::build(
        vec![Item {
            track,
            patch: Patch::default(),
        }],
        root,
        opts,
        &token,
    )?;
    let wav = convert::convert(&down, &down.tasks[0], &token, |_| {})?;
    let probe = media::probe(&wav, &token)?;
    assert_eq!((probe.depth(), probe.rate()), (16, 44100));
    let opus = Plan::build(vec![item], root, Settings::default(), &token)?;
    assert!(convert::convert(&opus, &opus.tasks[0], &token, |_| token.cancel()).is_err());
    assert!(!opus.tasks[0].target.exists());
    assert!(
        std::fs::read_dir(root)?
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().starts_with(".dubplate-"))
    );
    Ok(())
}

#[test]
fn preview_and_transfer_agree_on_fractional_tempo_and_unpaired_totals() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let token = Cancel::default();
    let mut item = item(dir.path())?;
    for (field, values) in [
        ("BPM", vec!["129.75".to_string()]),
        ("TRACKNUMBER", vec![]),
        ("TRACKTOTAL", vec!["12".into()]),
    ] {
        item.patch.put(&item.track.tags, field, values)?;
    }
    for format in [Format::Opus, Format::Mp3, Format::Aac, Format::Alac] {
        let mut settings = Settings::default();
        settings.switch(format);
        settings.template = format!("{format:?}/{{title}}");
        let p = Plan::build(vec![item.clone()], dir.path(), settings, &token)?;
        let task = &p.tasks[0];
        let keep_tempo = format == Format::Opus;
        let keep_total = format != Format::Mp3;
        assert_eq!(task.skipped.contains(&"BPM".to_owned()), !keep_tempo);
        assert_eq!(task.skipped.contains(&"TRACKTOTAL".to_owned()), !keep_total);
        let path =
            convert::convert(&p, task, &token, |_| {}).with_context(|| format!("{format:?}"))?;
        let out = media::read(&path, &token)?;
        assert_eq!(out.get("BPM"), if keep_tempo { "129.75" } else { "" });
        assert_eq!(out.get("TRACKTOTAL"), if keep_total { "12" } else { "" });
        assert!(out.get("TRACKNUMBER").is_empty());
    }
    Ok(())
}

#[test]
fn preview_catches_bitrate_limits_before_the_encoder_clamps_or_rejects_them() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let cancel = Cancel::default();
    let source = item(root)?;
    for (format, rate, bad, good) in [
        (Format::Opus, 48000, 320, 256),
        (Format::Aac, 44100, 320, 256),
        (Format::Adts, 32000, 256, 192),
        (Format::Mp3, 22050, 192, 128),
        (Format::Mp3, 11025, 128, 2),
    ] {
        let path = root.join(format!("mono-{rate}.wav"));
        let mut cmd = tools::command("ffmpeg");
        tools::input(&mut cmd, &source.track.path)?;
        cmd.args([
            "-map",
            "0:a:0",
            "-vn",
            "-ac",
            "1",
            "-ar",
            &rate.to_string(),
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&path);
        tools::output(&mut cmd, &cancel, 1024)?;
        let mono = Item {
            track: media::read(&path, &cancel)?,
            patch: Patch::default(),
        };
        let mut s = Settings::default();
        s.switch(format);
        s.quality = bad;
        let both = vec![source.clone(), mono.clone()];
        let err = convert::preview(both.clone(), &s, &cancel).unwrap_err();
        let message = format!("{err:#}");
        assert!(
            message.contains("mono-") && message.contains("kbps"),
            "{message}"
        );
        assert!(Plan::build(both, root, s.clone(), &cancel).is_err());
        s.quality = good;
        let plan = Plan::build(vec![mono], root, s, &cancel)?;
        let output = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
        let p = media::probe(&output, &cancel)?;
        assert_eq!(p.audio().channels, 1);
        assert_eq!(p.rate(), rate);
        if format == Format::Mp3 && good >= 128 {
            assert_eq!(p.audio().bit_rate.as_deref(), Some("128000"));
        }
    }
    Ok(())
}
