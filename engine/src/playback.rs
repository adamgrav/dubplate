//! Seekable, cancellable stereo preview. This module has no access to audio devices.
use crate::{
    media::Track,
    tools::{self, Cancel},
};
use anyhow::{Result, ensure};
use std::io::Read;
use std::time::Duration;

pub type Frame = [f32; 2];

pub fn decode(
    track: &Track,
    rate: u32,
    start: f64,
    end: Option<f64>,
    cancel: &Cancel,
    mut deliver: impl FnMut(&[Frame]) -> Result<()>,
) -> Result<u64> {
    cancel.check()?;
    track.stamp.check(&track.path)?;
    ensure!(
        (8_000..=384_000).contains(&rate),
        "Unsupported preview sample rate"
    );
    ensure!(
        start.is_finite() && start >= 0. && start < track.duration,
        "Invalid seek position"
    );
    let seconds = end.unwrap_or(track.duration) - start;
    ensure!(
        seconds.is_finite() && seconds > 0. && seconds <= track.duration,
        "Invalid preview range"
    );
    let mut cmd = tools::command("ffmpeg");
    if start > 0. {
        cmd.args(["-ss", &format!("{start:.9}")]);
    }
    tools::input(&mut cmd, &track.path)?;
    cmd.args(["-map", "0:a:0", "-vn", "-ac", "2", "-ar", &rate.to_string()]);
    if end.is_some() {
        cmd.args(["-t", &format!("{seconds:.9}")]);
    }
    cmd.args(["-c:a", "pcm_f32le", "-f", "f32le", "pipe:1"]);
    let timeout = Duration::from_secs_f64(seconds.min(86400. * 30.) * 2. + 60.);
    let count = tools::stream(&mut cmd, cancel, timeout, |mut pipe| {
        let mut bytes = [0u8; 8192];
        let mut frames = [[0.0; 2]; 1024];
        let mut tail = 0;
        let mut count = 0u64;
        loop {
            cancel.check()?;
            let n = pipe.read(&mut bytes[tail..])?;
            if n == 0 {
                break;
            }
            let used = n + tail;
            for (dst, src) in frames.iter_mut().zip(bytes[..used].as_chunks::<8>().0) {
                for (ch, chunk) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
                    *ch = f32::from_le_bytes(*chunk);
                    ensure!(ch.is_finite(), "Invalid audio samples");
                }
            }
            let nframes = used / 8;
            if nframes > 0 {
                deliver(&frames[..nframes])?;
            }
            count += nframes as u64;
            tail = used % 8;
            bytes.copy_within(used - tail..used, 0);
        }
        ensure!(
            tail == 0 && count > 0,
            "No complete audio frames at this position"
        );
        Ok(count)
    })?;
    track.stamp.check(&track.path)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[test]
    fn seek_matches_continuous_decode_and_cancellation_reaps_the_child() -> Result<()> {
        let cancel = Cancel::default();
        let track = crate::media::read(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/01.flac"),
            &cancel,
        )?;
        let mut linear = vec![];
        let rate = track.rate;
        decode(&track, rate, 0., Some(2.), &cancel, |frames| {
            linear.extend_from_slice(frames);
            Ok(())
        })?;
        let mut seek = vec![];
        let n = decode(&track, rate, 1., Some(2.), &cancel, |frames| {
            seek.extend_from_slice(frames);
            Ok(())
        })?;
        assert_eq!(n, rate as u64);
        assert_eq!(&linear[rate as usize..], &seek);
        assert_eq!(
            decode(&track, 44100, 1., Some(1.5), &cancel, |_| Ok(()))?,
            22050
        );
        let mut blocks = 0;
        let result = decode(&track, 48000, 0., None, &cancel, |_| {
            blocks += 1;
            cancel.cancel();
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(blocks, 1);
        Ok(())
    }
}
