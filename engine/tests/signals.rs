//! End-to-end measurements of locally generated signals. These go through
//! the same file reader, external decoder and zoom paths as the desktop.
use anyhow::{Result, ensure};
use dubplate_engine::{
    analysis::{self, COLUMNS, Request, Spectrum},
    media,
    tools::{self, Cancel},
};
use std::f64::consts::TAU;
use std::fs;
use std::path::Path;

fn wave(path: &Path, rate: u32, seconds: f64, sample: impl Fn(f64) -> f64) -> Result<()> {
    let count = (seconds * rate as f64).round() as u32;
    let mut buffer = Vec::with_capacity(44 + 2 * count as usize);
    buffer.extend(b"RIFF");
    buffer.extend((36 + count * 2).to_le_bytes());
    buffer.extend(b"WAVEfmt ");
    buffer.extend(16u32.to_le_bytes());
    buffer.extend([1, 0, 1, 0]); // integer PCM, one channel
    buffer.extend(rate.to_le_bytes());
    buffer.extend((2 * rate).to_le_bytes());
    buffer.extend([2, 0, 16, 0]);
    buffer.extend(b"data");
    buffer.extend((2 * count).to_le_bytes());
    for i in 0..count {
        let v = (sample(f64::from(i) / f64::from(rate)) * 24576.).round() as i16;
        buffer.extend(v.to_le_bytes());
    }
    fs::write(path, buffer)?;
    Ok(())
}

fn strongest(s: &Spectrum, time: f64) -> f64 {
    let x = ((time - s.request.start) / s.length * COLUMNS as f64) as usize;
    let col = &s.bins[x * s.rows()..(x + 1) * s.rows()];
    let (i, &height) = col.iter().enumerate().max_by_key(|(_, p)| **p).unwrap();
    assert!(
        height > 175,
        "No strong tone at {time}s · {} Hz · {height}",
        s.rate
    );
    i as f64 * s.rate as f64 / s.request.fft as f64
}

#[test]
fn sweep_and_last_pixel_at_native_sample_rates() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let token = Cancel::default();
    for rate in [44100, 48000, 96000, 192000] {
        let source = folder.path().join(format!("Sweep · {rate}.wav"));
        wave(&source, rate, 3.25, |t| {
            if t < 3. {
                (TAU * (1500. * t + 2750. * t * t)).sin()
            } else {
                (TAU * 18000. * t).sin()
            }
        })?;
        let track = media::read(&source, &token)?;
        let scan = analysis::analyze(&track, Request::default(), &token, |_| {})?;
        assert_eq!(scan.rate, rate);
        assert!(scan.complete && !scan.short);
        for at in [0.20, 0.5, 1.37, 2.1, 2.85] {
            let expected = 1500. + 5500. * at;
            let peak = strongest(&scan, at);
            assert!(
                (peak - expected).abs() < 220.,
                "{rate} Hz at {at}s: got {peak}, expected {expected}"
            );
        }
        let end = scan.measured - 1. / rate as f64;
        assert!((strongest(&scan, end) - 18000.).abs() < 110.);
    }
    Ok(())
}
#[test]
fn last_minute_transient_survives_overview_and_seek() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let token = Cancel::default();
    let source = folder.path().join("Distant buoy.wav");
    wave(&source, 48000, 72., |t| {
        if (71.2..71.38).contains(&t) {
            (TAU * 18000. * t).sin()
        } else {
            0.
        }
    })?;
    let track = media::read(&source, &token)?;
    for request in [
        Request::default(),
        Request {
            start: 71.,
            length: Some(0.7),
            ..Request::default()
        },
    ] {
        let scan = analysis::analyze(&track, request, &token, |_| {})?;
        assert_eq!(scan.level(71.05, 18000.), Some(-150.));
        assert!(scan.level(71.29, 18000.).unwrap() > -5.);
        assert_eq!(scan.level(71.55, 18000.), Some(-150.));
    }
    Ok(())
}

#[test]
fn truncated_flac_does_not_pass_for_a_complete_spectrum() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let token = Cancel::default();
    let input = folder.path().join("Source.wav");
    let source = folder.path().join("Damaged.flac");
    wave(&input, 48000, 5., |t| (TAU * 440. * t).sin())?;
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, &input)?;
    cmd.args(["-c:a", "flac", "-n"]).arg(&source);
    tools::output(&mut cmd, &token, 128)?;
    let before = media::read(&source, &token)?;
    assert!(!analysis::analyze(&before, Request::default(), &token, |_| {})?.short);
    fs::OpenOptions::new()
        .write(true)
        .open(&source)?
        .set_len(before.stamp.size * 2 / 3)?;
    assert!(before.stamp.check(&source).is_err());
    if let Ok(damaged) = media::read(&source, &token)
        && let Ok(scan) = analysis::analyze(&damaged, Request::default(), &token, |_| {})
    {
        ensure!(
            scan.short && scan.measured < 4.,
            "Expected a truncated recording"
        );
        assert!(scan.level(4.5, 440.).is_none());
    }
    Ok(())
}

#[test]
fn raw_aac_uses_the_packet_timeline_even_after_a_quiet_intro() -> Result<()> {
    use dubplate_engine::{
        convert::{self, Format, Plan, Settings},
        edit::Patch,
        save::Item,
    };
    let folder = tempfile::tempdir()?;
    let root = folder.path();
    let token = Cancel::default();
    let path = root.join("Intro.wav");
    wave(&path, 44100, 16., |t| {
        if t < 11. {
            0.
        } else if t < 15. {
            (TAU * 900. * t).sin()
        } else {
            (TAU * 3300. * t).sin()
        }
    })?;
    let encode = |path: &Path, settings| -> Result<_> {
        let item = Item {
            track: media::read(path, &token)?,
            patch: Patch::default(),
        };
        let plan = Plan::build(vec![item], root, settings, &token)?;
        convert::convert(&plan, &plan.tasks[0], &token, |_| {})
    };
    let mut settings = Settings::default();
    settings.switch(Format::Adts);
    settings.quality = 128;
    let aac = encode(&path, settings)?;
    let track = media::read(&aac, &token)?;
    let s = analysis::analyze(&track, Request::default(), &token, |_| {})?;
    // The encoder adds whole frames of priming and padding. Compare the
    // file's time axis directly to the decoded sample count.
    assert!((16.0..16.06).contains(&s.measured));
    assert!(
        (s.measured - track.duration).abs() < 1. / 44100.,
        "decoded {} s but indexed {} s",
        s.measured,
        track.duration
    );
    assert!(!s.short);
    let tail = analysis::analyze(
        &track,
        Request {
            start: 15.2,
            length: Some(0.55),
            ..Request::default()
        },
        &token,
        |_| {},
    )?;
    assert!((strongest(&tail, 15.5) - 3300.).abs() < 50.);
    let mut opus_settings = Settings::default();
    opus_settings.switch(Format::Opus);
    let opus = encode(&aac, opus_settings)?;
    let reopened = media::read(&opus, &token)?;
    let output = analysis::analyze(&reopened, Request::default(), &token, |_| {})?;
    assert!((s.measured - output.measured).abs() < 0.001);
    assert!((strongest(&output, 15.5) - 3300.).abs() < 50.);
    Ok(())
}

fn texture(t: f64) -> f64 {
    let n = (t * 48000.).round() as u32;
    let x = n.wrapping_mul(123456789) ^ n.wrapping_mul(4189).rotate_left(17);
    let v = x.wrapping_mul(85736101).rotate_right(8);
    (f64::from(v) / f64::from(u32::MAX) - 0.5) * 1.6
}
#[test]
fn signed_delay_overlap_and_unscaled_difference() -> Result<()> {
    use analysis::difference::{Alignment::*, compare};
    let temp = tempfile::tempdir()?;
    let token = Cancel::default();
    let source = temp.path().join("Source.wav");
    let later = temp.path().join("Later.wav");
    let quiet = temp.path().join("Half gain.wav");
    let delay = 5309;
    let shift = delay as f64 / 48000.;
    wave(&source, 48000, 4., texture)?;
    wave(&later, 48000, 4. + shift, |t| {
        if t + 1e-10 < shift {
            0.
        } else {
            texture(t - shift)
        }
    })?;
    wave(&quiet, 48000, 4., |t| 0.5 * texture(t))?;
    let a = media::read(&source, &token)?;
    let b = media::read(&later, &token)?;
    let c = media::read(&quiet, &token)?;
    let full = Request::default();
    let ab = compare(&a, &b, full, &token, |_| {})?;
    assert_eq!(ab.measures.alignment, Matched(delay));
    assert!(ab.measures.identical);
    assert_eq!(ab.measures.relative_db, Some(f64::NEG_INFINITY));
    assert_eq!(ab.measures.frames, 192000);
    assert_eq!(ab.spectrum.peak, 0.);
    assert_eq!(ab.spectrum.level(4.01, 400.), None);
    let ba = compare(&b, &a, full, &token, |_| {})?;
    assert_eq!(ba.measures.alignment, Matched(-delay));
    assert_eq!(ba.spectrum.level(shift / 2., 400.), None);
    assert_eq!(ba.spectrum.level(shift + 0.01, 400.), Some(-150.));
    assert_eq!(ba.measures.frames, ab.measures.frames);
    assert!(ba.measures.identical);
    let zoom = Request {
        start: 3.119,
        length: Some(0.5),
        ..full
    };
    let clip = compare(&b, &a, zoom, &token, |_| {})?;
    assert!(clip.measures.identical);
    assert_eq!(clip.measures.frames, 24000);
    let different = compare(&a, &c, full, &token, |_| {})?;
    let m = different.measures;
    assert!(!m.identical);
    assert_eq!(m.alignment, Matched(0));
    assert!((m.level_db.unwrap() + 6.0206).abs() < 0.001);
    assert!((m.relative_db.unwrap() + 6.0206).abs() < 0.001);
    assert!(m.correlation.unwrap() > 0.99999);
    Ok(())
}

#[test]
fn unrelated_silent_and_stale_pairs_do_not_imply_a_match() -> Result<()> {
    use analysis::difference::{Alignment::*, compare};
    let temp = tempfile::tempdir()?;
    let token = Cancel::default();
    let a = temp.path().join("Silence.wav");
    let b = temp.path().join("Tone.wav");
    let c = temp.path().join("Noise.wav");
    wave(&a, 48000, 1., |_| 0.)?;
    wave(&b, 48000, 1., |t| (440. * TAU * t).sin())?;
    wave(&c, 48000, 1., texture)?;
    let a = media::read(&a, &token)?;
    let b = media::read(&b, &token)?;
    let c = media::read(&c, &token)?;
    let compare = |a, b| compare(a, b, Request::default(), &token, |_| {});
    let null = compare(&a, &a)?.measures;
    assert_eq!(null.alignment, Uncertain);
    assert_eq!(null.level_db, None);
    assert_eq!(null.relative_db, None);
    assert!(null.identical);
    assert_eq!(compare(&a, &b)?.measures.correlation, None);
    assert_eq!(compare(&b, &c)?.measures.alignment, Uncertain);
    let mut stereo = a.clone();
    stereo.channels = 2;
    assert!(compare(&stereo, &c).is_err());
    fs::write(&b.path, b"replaced")?;
    assert!(compare(&b, &c).is_err());
    token.cancel();
    assert!(compare(&c, &c).is_err());
    Ok(())
}

#[test]
fn residual_at_common_rate_localizes_missing_high_frequencies() -> Result<()> {
    use analysis::difference::{Alignment::*, compare};
    let temp = tempfile::tempdir()?;
    let token = Cancel::default();
    let a = temp.path().join("Wide.wav");
    let b = temp.path().join("Narrow.wav");
    let base = |t: f64| 0.72 * (TAU * (600. * t + 2100. * t * t)).sin();
    wave(&a, 44100, 2., |t| base(t) + 0.13 * (TAU * 18000. * t).sin())?;
    wave(&b, 48000, 2., base)?;
    let a = media::read(&a, &token)?;
    let b = media::read(&b, &token)?;
    let result = compare(&a, &b, Request::default(), &token, |_| {})?;
    assert_eq!(result.measures.rate, 48000);
    assert_eq!(result.measures.alignment, Matched(0));
    assert!((result.measures.relative_db.unwrap() + 15.).abs() < 0.4);
    assert!((strongest(&result.spectrum, 0.5) - 18000.).abs() < 32.);
    assert!(result.spectrum.level(0.5, 2700.).unwrap() < -70.);
    Ok(())
}

#[test]
fn opus_bandwidth_and_zoomed_residual_at_every_stereo_preset() -> Result<()> {
    use dubplate_engine::{
        analysis::difference::{self, Alignment},
        convert::{self, Format, Plan, Settings},
        edit::Patch,
        save::Item,
    };
    let folder = tempfile::tempdir()?;
    let token = Cancel::default();
    let wavefile = folder.path().join("Wide band.wav");
    let source = folder.path().join("Source.flac");
    // A wide, non-periodic sweep anchors the delay estimate. The 21 kHz
    // component is representable in the source but outside fullband Opus.
    wave(&wavefile, 44100, 7.5, |t| {
        0.75 * (TAU * (340. * t + 370. * t * t)).sin() + 0.10 * (TAU * 21000. * t).sin()
    })?;
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, &wavefile)?;
    cmd.args(["-ac", "2", "-c:a", "flac", "-sample_fmt", "s16"])
        .arg(&source);
    tools::output(&mut cmd, &token, 1024)?;
    let track = media::read(&source, &token)?;
    let zoom = Request {
        start: 5.311,
        length: Some(0.75),
        ..Request::default()
    };
    let wide = analysis::analyze(&track, zoom, &token, |_| {})?;
    let strength = |s: &Spectrum| {
        (0..15)
            .map(|k| s.level(5.4 + k as f64 * 0.04, 21000.).unwrap())
            .fold(-150., f32::max)
    };
    assert!(strength(&wide) > -36.);
    assert_eq!(wide.level(5.4, 23000.), None);
    for &(quality, _) in Format::Opus.choices() {
        let settings = Settings {
            format: Format::Opus,
            rate: 48000,
            quality,
            template: format!("out-{quality}/{{filename}}"),
            ..Settings::default()
        };
        let item = Item {
            track: track.clone(),
            patch: Patch::default(),
        };
        let plan = Plan::build(vec![item], folder.path(), settings, &token)?;
        let dest = convert::convert(&plan, &plan.tasks[0], &token, |_| {})?;
        let output = media::read(&dest, &token)?;
        let narrow = analysis::analyze(&output, zoom, &token, |_| {})?;
        let residual = difference::compare(&track, &output, zoom, &token, |_| {})?;
        let m = residual.measures;
        assert_eq!(narrow.rate, 48000);
        assert!(narrow.level(5.4, 23000.).is_some());
        assert!(
            strength(&narrow) < -55.,
            "{quality} kbps, {} dBFS",
            strength(&narrow)
        );
        assert!(strength(&residual.spectrum) > -42., "{quality} kbps");
        assert_eq!(m.alignment, Alignment::Matched(0), "{quality} kbps, {m:?}");
        assert!(m.correlation.unwrap() > 0.93, "{quality} kbps, {m:?}");
        assert_eq!(m.frames, 36000);
    }
    Ok(())
}
