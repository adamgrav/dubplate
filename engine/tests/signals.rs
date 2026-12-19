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
    let opus = encode(&aac, Settings::default())?;
    let reopened = media::read(&opus, &token)?;
    let output = analysis::analyze(&reopened, Request::default(), &token, |_| {})?;
    assert!((s.measured - output.measured).abs() < 0.001);
    assert!((strongest(&output, 15.5) - 3300.).abs() < 50.);
    Ok(())
}
