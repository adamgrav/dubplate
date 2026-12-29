use anyhow::{Context, Result};
use dubplate_engine::{
    art,
    convert::{self, FORMATS, Format, Plan, Settings},
    edit::Patch,
    media,
    save::Item,
    tag,
    tools::{self, Cancel},
};
use std::path::Path;
fn item(root: &Path) -> Result<Item> {
    item_with_duration(root, "2")
}
fn item_with_duration(root: &Path, seconds: &str) -> Result<Item> {
    let out = root.join("source.flac");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac");
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, &source)?;
    cmd.args([
        "-t",
        seconds,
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
fn raw_aac_can_receive_tags_without_reencoding() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let cancel = Cancel::default();
    let source = item(root)?;
    assert!(Plan::wrap_adts(source.clone(), root, &cancel).is_err());
    let mut settings = Settings::default();
    settings.switch(Format::Adts);
    let plan = Plan::build(vec![source], root, settings, &cancel)?;
    let raw = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
    let bytes = std::fs::read(&raw)?;
    let track = media::read(&raw, &cancel)?;
    let mut patch = Patch::default();
    patch.put(&track.tags, "TITLE", vec!["Listening copy".into()])?;
    let plan = Plan::wrap_adts(Item { track, patch }, root, &cancel)?;
    let copy = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
    assert_eq!(copy.extension().unwrap(), "m4a");
    assert_eq!(media::read(&copy, &cancel)?.get("TITLE"), "Listening copy");
    assert_eq!(std::fs::read(raw)?, bytes);
    Ok(())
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
        next.switch(Format::Opus);
        if format == Format::Opus {
            next.switch(Format::Flac);
        }
        next.template = format!("reopened/{format:?}/{{filename}}");
        let source = Item {
            track: out,
            patch: Patch::default(),
        };
        let mut converted = Plan::build(vec![source.clone()], root, next, &cancel)?;
        assert_eq!(converted.needs_lossless_override(), format == Format::Opus);
        if format == Format::Opus {
            assert!(convert::convert(&converted, &converted.tasks[0], &cancel, |_| {}).is_err());
            assert!(!converted.tasks[0].target.exists());
            converted.allow_lossless_for_this_plan();
            assert!(!converted.needs_lossless_override());
            let mut changed = converted.clone();
            changed.tasks.push(changed.tasks[0].clone());
            changed.allow_lossless_for_this_plan();
            assert!(changed.needs_lossless_override());
            assert!(convert::convert(&changed, &changed.tasks[0], &cancel, |_| {}).is_err());
            let mut swapped = converted.clone();
            swapped.tasks[0].item.track.path = root.join("other.opus");
            assert!(swapped.needs_lossless_override());
            let mut altered = converted.clone();
            altered.settings.rate = 32_000;
            assert!(altered.needs_lossless_override());
        }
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
    let mut cancelled = Settings::default();
    cancelled.switch(Format::Opus);
    let opus = Plan::build(vec![item], root, cancelled, &token)?;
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

// WAVE_FORMAT_EXTENSIBLE with a distinct sample sequence for each speaker.
// The same six streams can represent either side or rear surrounds.
fn surround(path: &Path, mask: u32) -> Result<()> {
    let frames = 6000u32;
    let bytes = frames * 12;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((60 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(40u32.to_le_bytes());
    wav.extend([0xfe, 0xff, 6, 0]);
    wav.extend(48000u32.to_le_bytes());
    wav.extend((48000u32 * 12).to_le_bytes());
    wav.extend([12, 0, 16, 0, 22, 0, 16, 0]);
    wav.extend(mask.to_le_bytes());
    wav.extend([
        1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
    ]);
    wav.extend(b"data");
    wav.extend(bytes.to_le_bytes());
    for i in 0..frames {
        for channel in 1..=6 {
            wav.extend(((i * channel % 8192) as i16 - 4096).to_le_bytes());
        }
    }
    std::fs::write(path, wav)?;
    Ok(())
}

#[test]
fn surround_conversion_distinguishes_side_and_rear_channels() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let cancel = Cancel::default();
    for (name, mask, incompatible, compatible) in [
        ("5.1", 0x3f, Format::Aiff, Format::Alac),
        ("5.1(side)", 0x60f, Format::Alac, Format::Aiff),
    ] {
        let path = root.join(format!("Surround {name}.wav"));
        surround(&path, mask)?;
        let item = Item {
            track: media::read(&path, &cancel)?,
            patch: Patch::default(),
        };
        assert_eq!(item.track.channels, 6);
        let mut settings = Settings::default();
        settings.switch(incompatible);
        settings.template = "copies/{filename}".into();
        let err = convert::preview(vec![item.clone()], &settings, &cancel)
            .expect_err("preview must catch a speaker layout change");
        assert!(format!("{err:#}").contains(name));
        for format in [compatible, Format::Wav, Format::Flac] {
            settings.switch(format);
            let plan = Plan::build(vec![item.clone()], root, settings.clone(), &cancel)?;
            let out = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
            let mut probe = tools::command("ffprobe");
            tools::input(&mut probe, &out)?;
            probe.args([
                "-select_streams",
                "a:0",
                "-show_entries",
                "stream=channel_layout",
                "-of",
                "csv=p=0",
            ]);
            let output = tools::output(&mut probe, &cancel, 128)?;
            assert_eq!(std::str::from_utf8(&output)?.trim(), name);
            if format == Format::Flac {
                let t = media::read(&out, &cancel)?;
                let mut patch = Patch::default();
                patch.put(&t.tags, "TITLE", vec!["Surround".into()])?;
                let tagged = tag::prepare(&t, &patch, root, &cancel)?;
                assert_eq!(
                    media::probe(tagged.path(), &cancel)?
                        .audio()
                        .channel_layout
                        .as_deref(),
                    Some(name)
                );
                // Some speaker assignments are encoded as a Vorbis comment.
                // Treat it as stream information even if it is visible as text.
                patch
                    .fields
                    .insert("WAVEFORMATEXTENSIBLE_CHANNEL_MASK".into(), vec![]);
                assert!(tag::validate(&t, &patch).is_err());
            }
        }

        // Exercise the final guard independently of the preview. A changed
        // layout must never be published, even when resampling skips the
        // byte-for-byte PCM comparison.
        settings.switch(Format::Wav);
        settings.template = "changed/{filename}".into();
        settings.rate = 44100;
        let mut plan = Plan::build(vec![item], root, settings, &cancel)?;
        let other = if name == "5.1" { "5.1(side)" } else { "5.1" };
        plan.tasks[0].item.track.channel_layout = Some(other.to_owned());
        let err = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {}).unwrap_err();
        assert!(format!("{err:#}").contains("Speaker layout changed"));
        assert!(!plan.tasks[0].target.exists());
    }
    Ok(())
}

#[test]
fn comment_conversions_retain_custom_text_but_leave_stream_tags_behind() -> Result<()> {
    use dubplate_engine::convert::Metadata;
    let dir = tempfile::tempdir()?;
    let token = Cancel::default();
    let mut source = item(dir.path())?;
    for (key, value) in [
        ("MEDIA", "WEB"),
        ("ORGANIZATION", "Studio"),
        ("LANGUAGE", "English"),
        ("RETAIL DATE", "2021-00-00"),
        ("RIP DATE", "2024-12-01"),
        ("RELEASE TYPE", "Album"),
    ] {
        source
            .patch
            .put(&source.track.tags, key, vec![value.into()])?;
    }
    source.patch.put(
        &source.track.tags,
        "STUDIO ROOMS",
        vec!["B".into(), "Lumière".into()],
    )?;
    for key in [
        "ENCODER_OPTIONS",
        "CUESHEET",
        "R128_TRACK_GAIN",
        "WAVEFORMATEXTENSIBLE_CHANNEL_MASK",
        "ALBUM PEAK",
        "CHAPTER001",
    ] {
        source.track.tags.insert(key.into(), vec!["1".into()]);
    }
    let expected = source.patch.tags(&source.track.tags);
    for f in [
        Format::Opus,
        Format::Vorbis,
        Format::Flac,
        Format::Mp3,
        Format::Alac,
    ] {
        let mut settings = Settings::default();
        settings.switch(f);
        settings.template = format!("{f:?}/{{filename}}");
        settings.metadata = Metadata::TagsOnly;
        let p = Plan::build(vec![source.clone()], dir.path(), settings, &token)?;
        let task = &p.tasks[0];
        let compatible = matches!(f, Format::Opus | Format::Vorbis | Format::Flac);
        let path = convert::convert(&p, task, &token, |_| {})?;
        let out = media::read(&path, &token)?;
        for k in ["RETAIL DATE", "RIP DATE", "RELEASE TYPE", "STUDIO ROOMS"] {
            assert_ne!(
                task.skipped.contains(&k.to_string()),
                compatible,
                "{f:?} {k}"
            );
            assert_eq!(
                out.tags.get(k),
                compatible.then_some(&expected[k]),
                "{f:?} {k}"
            );
        }
        for k in ["LANGUAGE", "ORGANIZATION", "MEDIA"] {
            assert_eq!(out.tags[k], expected[k], "{f:?} {k}");
        }
        for k in [
            "REPLAYGAIN_TRACK_GAIN",
            "ENCODER_OPTIONS",
            "CUESHEET",
            "R128_TRACK_GAIN",
            "WAVEFORMATEXTENSIBLE_CHANNEL_MASK",
            "ALBUM PEAK",
            "CHAPTER001",
        ] {
            assert!(task.skipped.contains(&k.to_string()), "{f:?} {k}");
            assert!(!out.tags.contains_key(k), "{f:?} {k}");
        }
        assert!(art::embedded(&path)?.is_empty());
    }
    let opt = Settings {
        format: Format::Opus,
        rate: 48000,
        quality: 160,
        metadata: Metadata::AudioOnly,
        ..Settings::default()
    };
    let p = Plan::build(vec![source], dir.path(), opt, &token)?;
    let path = convert::convert(&p, &p.tasks[0], &token, |_| {})?;
    let out = media::read(&path, &token)?;
    assert!(!out.tags.contains_key("STUDIO ROOMS"));
    assert!(!out.tags.contains_key("LANGUAGE"));
    Ok(())
}

#[test]
fn cleared_totals_are_not_recovered_from_combined_source_numbers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut source = item(dir.path())?;
    source
        .track
        .tags
        .insert("TRACKNUMBER".into(), vec!["3/12".into()]);
    source
        .track
        .tags
        .insert("TRACKTOTAL".into(), vec!["10".into()]);
    source.patch.put(&source.track.tags, "TRACKTOTAL", vec![])?;
    let opts = Settings::default();
    let preview = convert::preview(vec![source], &opts, &Cancel::default())?;
    let written = preview[0].output_tags(&opts);
    assert_eq!(written["TRACKNUMBER"], ["3"]);
    assert!(!written.contains_key("TRACKTOTAL"));
    Ok(())
}
#[test]
fn sample_changes_and_audio_estimates_follow_the_resolved_plan() -> Result<()> {
    use convert::Estimate;
    let dir = tempfile::tempdir()?;
    let mut input = item(dir.path())?;
    input.track.bits = 24;
    let mut opts = Settings::default();
    opts.switch(Format::Flac);
    opts.rate = 32000;
    opts.quality = 16;
    let audio = convert::preview(vec![input.clone()], &opts, &Cancel::default())?;
    let totals = Estimate::from_tasks(&audio);
    assert!(totals.lower_depth && totals.downsample && !totals.upsample);
    assert_eq!(
        totals.audio_bytes,
        Some((input.track.duration * 32000. * f64::from(input.track.channels) * 2.) as u64)
    );
    assert_ne!(totals.audio_bytes, Some(audio[0].required));
    opts.rate = 96000;
    opts.quality = 0;
    let audio = convert::preview(vec![input], &opts, &Cancel::default())?;
    let totals = Estimate::from_tasks(&audio);
    assert!(!totals.lower_depth && !totals.downsample && totals.upsample);
    Ok(())
}

#[test]
fn difference_preserves_lossless_null_and_accounts_for_encoder_delay() -> Result<()> {
    use dubplate_engine::analysis::{
        Request,
        difference::{self, Alignment},
    };
    let dir = tempfile::tempdir()?;
    let item = item_with_duration(dir.path(), "7.5")?;
    let cancel = Cancel::default();
    for &format in FORMATS {
        let mut settings = Settings::default();
        settings.switch(format);
        settings.template = format!("outputs/{format:?}/{{filename}}");
        let plan = Plan::build(vec![item.clone()], dir.path(), settings, &cancel)?;
        let path = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
        let out = media::read(&path, &cancel)?;
        let m =
            difference::compare(&item.track, &out, Request::default(), &cancel, |_| {})?.measures;
        assert!(
            m.duration() > 7.44 && m.duration() <= 7.501,
            "{format:?} {m:?}"
        );
        assert_eq!(m.identical, format.lossless(), "{format:?} {m:?}");
        assert!(m.correlation.unwrap() > 0.95, "{format:?} {m:?}");
        assert!(m.relative_db.unwrap() < -6., "{format:?} {m:?}");
        // A non-integral zoom after the pre-roll must retain the alignment
        // and precision of the full-track comparison, even with VBR seeks.
        let zoom = Request {
            start: 5.311,
            length: Some(0.75),
            ..Request::default()
        };
        let z = difference::compare(&item.track, &out, zoom, &cancel, |_| {})?.measures;
        assert_eq!(z.alignment, m.alignment, "{format:?} {z:?}");
        assert!((z.duration() - 0.75).abs() < 1e-5, "{format:?} {z:?}");
        assert_eq!(z.identical, format.lossless(), "{format:?} {z:?}");
        assert!(z.correlation.unwrap() > 0.95, "{format:?} {z:?}");
        assert!(z.relative_db.unwrap() < -6., "{format:?} {z:?}");
        // Seeking in the player must start at the requested sample, not the
        // next compressed packet. Exercise the same non-integral timestamp.
        let decode = |from: f64| -> Result<Vec<_>> {
            let mut decoded = Vec::new();
            dubplate_engine::playback::decode(
                &out,
                out.rate,
                from,
                Some(zoom.start + 0.75),
                &cancel,
                |chunk| {
                    decoded.extend_from_slice(chunk);
                    Ok(())
                },
            )?;
            Ok(decoded)
        };
        let continuous = decode(0.)?;
        let clip = decode(zoom.start)?;
        let offset = (zoom.start * f64::from(out.rate)).round() as usize;
        assert_eq!(continuous.len(), offset + clip.len(), "{format:?}");
        if matches!(format, Format::Aac | Format::Adts) {
            // AAC noise substitution may synthesize slightly different noise
            // after a seek. The right alignment must score substantially better
            // than either adjacent sample, including after decoder priming.
            let error = |at: usize| {
                continuous[at..]
                    .iter()
                    .flatten()
                    .zip(clip.iter().flatten())
                    .map(|(a, b)| f64::from(a - b).powi(2))
                    .sum::<f64>()
            };
            let aligned = error(offset);
            let adjacent = error(offset - 1).min(error(offset + 1));
            assert!(
                aligned * 10. < adjacent,
                "{format:?} energy {aligned} vs adjacent {adjacent}"
            );
        } else {
            assert!(continuous[offset..] == clip, "{format:?} seek mismatch");
        }
        if format == Format::Adts {
            // Raw AAC carries encoder priming without a container edit list.
            assert!(matches!(m.alignment, Alignment::Matched(1..)), "{m:?}");
        } else {
            assert_eq!(m.alignment, Alignment::Matched(0), "{format:?} {m:?}");
        }
    }
    Ok(())
}

#[test]
#[ignore = "opt-in release measurement of verified listening copies"]
fn measure_conversion() -> Result<()> {
    let cancel = Cancel::default();
    let dir = tempfile::tempdir()?;
    let mut items = Vec::new();
    for name in ["01.flac", "05.flac"] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../target/samples")
            .join(name)
            .canonicalize()?;
        items.push(Item {
            track: media::read(&path, &cancel)?,
            patch: Patch::default(),
        });
    }
    let duration = items.iter().map(|i| i.track.duration).sum::<f64>();
    for format in [Format::Aac, Format::Opus] {
        let mut settings = Settings::default();
        settings.switch(format);
        let start = std::time::Instant::now();
        let plan = Plan::build(items.clone(), dir.path(), settings, &cancel)?;
        for task in &plan.tasks {
            convert::convert(&plan, task, &cancel, |_| {})?;
        }
        let seconds = start.elapsed().as_secs_f64();
        println!(
            "FLAC to {format:?} · {duration:.1} s audio · {seconds:.3} s including verification · {:.1}× realtime",
            duration / seconds
        );
    }
    Ok(())
}

#[test]
fn float_audio_above_full_scale_is_not_clipped_silently() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cancel = Cancel::default();
    // A sine on either side of full scale.
    for (level, fits) in [(0.9f32, true), (1.25, false)] {
        let input = dir.path().join(format!("{level}.wav"));
        let samples: Vec<u8> = (0..48000)
            .map(|n| (n as f32 * std::f32::consts::TAU / 48.).sin() * level)
            .flat_map(f32::to_le_bytes)
            .collect();
        let size = samples.len() as u32;
        let mut wave = b"RIFF".to_vec();
        wave.extend((36 + size).to_le_bytes());
        wave.extend(b"WAVEfmt \x10\0\0\0");
        wave.extend([3, 0, 1, 0]); // floating point, one channel
        wave.extend(48000u32.to_le_bytes());
        wave.extend(192000u32.to_le_bytes());
        wave.extend([4, 0, 32, 0]);
        wave.extend(b"data");
        wave.extend(size.to_le_bytes());
        wave.extend(samples);
        std::fs::write(&input, wave)?;
        for format in [Format::Wav, Format::Flac, Format::Aac] {
            let mut settings = Settings::default();
            settings.switch(format);
            settings.template = format!("{level}/{format:?} {{title}}");
            let track = media::read(&input, &cancel)?;
            let mut patch = Patch::default();
            patch.put(&track.tags, "TITLE", vec!["Tone".into()])?;
            let item = Item { track, patch };
            let plan = Plan::build(vec![item], dir.path(), settings, &cancel)?;
            assert_eq!(
                convert::Estimate::from_tasks(&plan.tasks).rounds_float,
                format.lossless()
            );
            assert_eq!(
                plan.tasks[0]
                    .check_headroom(&plan.settings, &cancel)
                    .is_ok(),
                fits || !format.lossless()
            );
            let result = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {});
            if fits || !format.lossless() {
                result?;
            } else {
                let message = format!("{:#}", result.unwrap_err());
                assert!(message.contains("1.94 dB above full scale"), "{message}");
                assert!(!plan.tasks[0].target.exists());
            }
        }
    }
    Ok(())
}

#[test]
fn several_covers_of_one_type_are_reported_at_review() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cancel = Cancel::default();
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples");
    let input = dir.path().join("Two covers.flac");
    // Repeat the picture block of the demo track.
    let mut bytes = std::fs::read(samples.join("01.flac"))?;
    let mut at = 4;
    loop {
        let size = u32::from_be_bytes([0, bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        let end = at + 4 + size as usize;
        if bytes[at] & 127 == 6 {
            let mut copy = bytes[at..end].to_vec();
            copy[0] = 6;
            bytes.splice(at..at, copy);
            break;
        }
        at = end;
    }
    std::fs::write(&input, bytes)?;
    assert_eq!(art::embedded(&input)?.len(), 2);
    let mut item = Item {
        track: media::read(&input, &cancel)?,
        patch: Patch::default(),
    };
    let build = |item: &Item, format, metadata| {
        let mut settings = Settings::default();
        settings.switch(format);
        settings.metadata = metadata;
        Plan::build(vec![item.clone()], dir.path(), settings, &cancel)
    };
    use convert::Metadata::{TagsOnly, WithArt};
    let error = format!("{:#}", build(&item, Format::Mp3, WithArt).unwrap_err());
    assert!(
        error.contains("Two covers.flac: Several Front images"),
        "{error}"
    );
    build(&item, Format::Mp3, TagsOnly)?;
    let plan = build(&item, Format::Aac, WithArt)?;
    let output = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
    assert_eq!(art::embedded(&output)?.len(), 1);
    // Choosing one cover settles it.
    let cover = art::Picture::from_file(&samples.join("cover.jpg"), 3)?;
    item.patch.art.insert(3, Some(cover));
    build(&item, Format::Mp3, WithArt)?;
    Ok(())
}

#[test]
fn paired_numbers_and_lyrics_reach_every_tagged_format() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cancel = Cancel::default();
    let base = item(dir.path())?;
    let run = |tags: &[(&str, &str)], format, name: &str| -> Result<_> {
        let mut item = base.clone();
        for key in ["TRACKNUMBER", "TRACKTOTAL", "DISCNUMBER", "DISCTOTAL"] {
            item.track.tags.remove(key);
        }
        for (key, value) in tags {
            item.track
                .tags
                .insert(key.to_string(), vec![value.to_string()]);
        }
        let mut settings = Settings::default();
        settings.switch(format);
        settings.metadata = convert::Metadata::TagsOnly;
        settings.template = format!("{name} {format:?}/{{track:02}} {{title}}");
        let plan = Plan::build(vec![item], dir.path(), settings, &cancel)?;
        let path = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
        Ok((media::read(&path, &cancel)?, plan.tasks[0].skipped.clone()))
    };
    let words = "First line\nSecond line ♪";
    let tagged = [Format::Mp3, Format::Aac, Format::Flac, Format::Opus];
    for format in tagged {
        let (out, skipped) = run(
            &[
                ("TRACKNUMBER", "3/12"),
                ("DISCNUMBER", "1 / 2"),
                ("LYRICS", words),
            ],
            format,
            "pair",
        )?;
        for (key, value) in [
            ("TRACKNUMBER", "3"),
            ("TRACKTOTAL", "12"),
            ("DISCNUMBER", "1"),
            ("DISCTOTAL", "2"),
        ] {
            assert_eq!(out.get(key), value, "{format:?} {key}");
        }
        let key = if format == Format::Mp3 {
            "UNSYNCEDLYRICS"
        } else {
            "LYRICS"
        };
        assert_eq!(out.get(key), words, "{format:?}");
        for key in ["TRACKNUMBER", "DISCNUMBER", "LYRICS"] {
            assert!(!skipped.contains(&key.to_owned()), "{format:?} {key}");
        }
        assert!(
            out.path
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("03 ")
        );
    }
    let both = [
        ("TRACKNUMBER", "3/12"),
        ("TRACKTOTAL", "10"),
        ("LYRICS", "[00:01.00]Timed"),
        ("UNSYNCEDLYRICS", words),
    ];
    for (format, key) in [(Format::Mp3, "UNSYNCEDLYRICS"), (Format::Aac, "LYRICS")] {
        let (out, skipped) = run(&both, format, "both")?;
        assert_eq!(out.get("TRACKTOTAL"), "10");
        assert_eq!(out.get(key), words);
        assert!(skipped.contains(&"LYRICS".to_owned()));
    }
    Ok(())
}

#[test]
fn lyrics_survive_leaving_an_mp3() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cancel = Cancel::default();
    let mut source = item(dir.path())?;
    let words = vec!["Words".to_string()];
    source.track.tags.insert("LYRICS".into(), words.clone());
    for (n, format) in [Format::Mp3, Format::Flac, Format::Aac]
        .into_iter()
        .enumerate()
    {
        let mut settings = Settings::default();
        settings.switch(format);
        settings.template = format!("{n} {{title}}");
        let mut plan = Plan::build(vec![source], dir.path(), settings, &cancel)?;
        assert_eq!(plan.needs_lossless_override(), format == Format::Flac);
        if plan.needs_lossless_override() {
            plan.allow_lossless_for_this_plan();
        }
        let path = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
        source = Item {
            track: media::read(&path, &cancel)?,
            patch: Patch::default(),
        };
        let key = ["UNSYNCEDLYRICS", "UNSYNCEDLYRICS", "LYRICS"][n];
        assert_eq!(source.track.tags[key], words);
    }
    Ok(())
}
