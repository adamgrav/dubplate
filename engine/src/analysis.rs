//! Streaming spectra. One half-window hop per STFT frame. Adjacent columns
//! keep maxima rather than averaging away short transients. No PCM cache.
use crate::{
    media::Track,
    tools::{self, Cancel},
};
use anyhow::{Result, bail, ensure};
use ebur128::{EbuR128, Mode};
use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub mod difference;

pub const COLUMNS: usize = 1600;
pub const ROWS: usize = 768;
pub const FFT_SIZES: &[usize] = &[512, 1024, 2048, 4096, 8192, 16384];

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Channel {
    #[default]
    Max,
    Left,
    Right,
    Mid,
    Side,
}

impl Channel {
    pub fn name(self) -> &'static str {
        match self {
            Self::Max => "All",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Mid => "Mid",
            Self::Side => "Side",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Request {
    pub fft: usize,
    pub channel: Channel,
    pub start: f64,
    pub length: Option<f64>,
}
impl Default for Request {
    fn default() -> Self {
        Self {
            fft: 2048,
            channel: Channel::Max,
            start: 0.,
            length: None,
        }
    }
}
#[derive(Clone, Debug)]
pub struct Spectrum {
    pub request: Request,
    pub rate: u32,
    pub channels: u16,
    /// Length of the shared time axis in seconds, including any unmeasured tail.
    pub length: f64,
    /// Measured interval [measured_from, measured), relative to request.start.
    pub measured_from: f64,
    pub measured: f64,
    /// Time-major maxima of bin amplitudes, encoded as steps of 0.625 dB.
    pub bins: Arc<[u8]>,
    pub wave: Arc<[f32]>,
    pub peak: f32,
    pub hits: u64,
    pub silence: f64,
    pub high_db: Option<f64>,
    pub lufs: Option<f64>,
    pub lra: Option<f64>,
    pub true_peak_db: Option<f64>,
    pub complete: bool,
    pub short: bool,
}
impl Spectrum {
    pub fn peak_db(&self) -> f32 {
        20. * self.peak.log10()
    }
    pub fn max_freq(&self) -> f64 {
        self.rate as f64 / 2.
    }
    pub fn rows(&self) -> usize {
        self.request.fft / 2
    }
    pub fn level(&self, time: f64, hz: f64) -> Option<f32> {
        let dx = time - self.request.start;
        if !(self.measured_from..self.measured).contains(&dx)
            || !(0.0..self.max_freq()).contains(&hz)
        {
            return None;
        }
        let x = (dx / self.length * COLUMNS as f64) as usize;
        let y = (hz / self.max_freq() * self.rows() as f64) as usize;
        self.bins.get(x * self.rows() + y).map(|&v| level(v))
    }
}
fn level(v: u8) -> f32 {
    v as f32 * 0.625 - 150.
}

struct Accumulator {
    request: Request,
    rate: u32,
    channels: usize,
    expected: usize,
    count: usize,
    window: Vec<f32>,
    fft: Arc<dyn Fft<f32>>,
    scratch: Vec<Complex32>,
    data: Vec<Complex32>,
    // The overlap is interleaved by channel and starts with half a window of silence.
    buffer: Vec<f32>,
    filled: usize,
    // FFT centers arrive in time order. Only the current time column can
    // receive later maxima. Keep those powers at full precision and encode
    // finished columns directly into the display's compact representation.
    powers: Vec<f32>,
    column_start: usize,
    column_end: usize,
    bins: Vec<u8>,
    wave: Vec<f32>,
    peak: f32,
    hits: u64,
    silent: u64,
    high: f64,
    total: f64,
    meter: Option<EbuR128>,
}
impl Accumulator {
    fn new(rate: u32, channels: usize, seconds: f64, request: Request) -> Result<Self> {
        let n = request.fft;
        ensure!(FFT_SIZES.contains(&n), "Unsupported FFT size");
        ensure!(
            (1000..=768000).contains(&rate) && (1..=16).contains(&channels),
            "Unsupported input layout"
        );
        ensure!(
            seconds.is_finite() && seconds > 0. && seconds < 60. * 60. * 24. * 365.,
            "Invalid time range"
        );
        ensure!(
            request.start.is_finite() && request.start >= 0.,
            "Invalid start time"
        );
        ensure!(
            channels > 1 || matches!(request.channel, Channel::Max | Channel::Left),
            "Choose All or Left for mono audio"
        );
        let fft = FftPlanner::<f32>::new().plan_fft_forward(n);
        let meter = if channels <= 2 && request.length.is_none() && request.start == 0. {
            EbuR128::new(
                channels as u32,
                rate,
                Mode::I | Mode::LRA | Mode::TRUE_PEAK | Mode::HISTOGRAM,
            )
            .ok()
        } else {
            None
        };
        Ok(Self {
            request,
            channels,
            rate,
            expected: ((seconds * rate as f64).round() as usize).max(1),
            count: 0,
            window: (0..n)
                .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos())
                .collect(),
            scratch: vec![Complex32::default(); fft.get_inplace_scratch_len()],
            fft,
            data: vec![Complex32::default(); n],
            buffer: vec![0.; n * channels],
            filled: n / 2,
            powers: vec![0.; n / 2],
            column_start: 0,
            column_end: 0,
            bins: vec![0; COLUMNS * (n / 2)],
            wave: vec![0.; COLUMNS],
            peak: 0.,
            hits: 0,
            silent: 0,
            high: 0.,
            total: 0.,
            meter,
        })
    }
    fn column(&self, frame: usize) -> usize {
        (frame as u128 * COLUMNS as u128 / self.expected as u128).min(COLUMNS as u128 - 1) as usize
    }
    // The waveform needs a maximum for each time column. Split at its
    // exact frame boundary once, instead of dividing at every PCM frame.
    fn measure(&mut self, mut samples: &[f32]) {
        while !samples.is_empty() {
            let col = self.column(self.count);
            let mut frames = samples.len() / self.channels;
            if col + 1 < COLUMNS {
                let next =
                    ((col + 1) as u128 * self.expected as u128).div_ceil(COLUMNS as u128) as usize;
                frames = frames.min(next - self.count);
            }
            let (block, tail) = samples.split_at(frames * self.channels);
            let mut peak = 0f32;
            let mut hits = 0u64;
            let mut silent = 0u64;
            let mut sample = |v: f32| {
                let v = v.abs();
                hits += u64::from(v >= 32767. / 32768.);
                v
            };
            let mut frame = |max: f32| {
                silent += u64::from(max < 0.00003162278); // -90 dBFS
                peak = peak.max(max);
            };
            match self.channels {
                1 => {
                    for &v in block {
                        frame(sample(v));
                    }
                }
                2 => {
                    for &[l, r] in block.as_chunks::<2>().0 {
                        frame(sample(l).max(sample(r)));
                    }
                }
                count => {
                    for chunk in block.chunks_exact(count) {
                        frame(chunk.iter().copied().map(&mut sample).fold(0., f32::max));
                    }
                }
            }
            self.hits += hits;
            self.silent += silent;
            self.wave[col] = self.wave[col].max(peak);
            self.peak = self.peak.max(peak);
            self.count += frames;
            samples = tail;
        }
    }
    fn feed(&mut self, mut samples: &[f32]) -> Result<()> {
        ensure!(
            samples.len().is_multiple_of(self.channels),
            "Incomplete PCM frame"
        );
        ensure!(
            samples.iter().all(|v| v.is_finite()),
            "Invalid non-finite audio samples"
        );
        if let Some(meter) = self.meter.as_mut() {
            meter.add_frames_f32(samples)?;
        }
        let n = self.request.fft;
        while !samples.is_empty() {
            let frames = (samples.len() / self.channels).min(n - self.filled);
            let take = frames * self.channels;
            let pos = self.filled * self.channels;
            self.buffer[pos..pos + take].copy_from_slice(&samples[..take]);
            self.measure(&samples[..take]);
            samples = &samples[take..];
            self.filled += frames;
            if self.filled == n {
                self.transform(self.count - n / 2);
                self.buffer.copy_within(n / 2 * self.channels.., 0);
                self.filled = n / 2;
            }
        }
        Ok(())
    }

    fn read_pcm(
        &mut self,
        mut reader: impl Read,
        cancel: &Cancel,
        mut report: impl FnMut(Spectrum),
    ) -> Result<()> {
        let mut next = Instant::now() + Duration::from_millis(180);
        let frame = 4 * self.channels;
        // The loudness filter and true-peak scanner need every decoded frame
        // in order, independently of the FFT. Run them alongside it for full
        // tracks, and recycle a bounded number of blocks. Zooms, multichannel
        // audio and short clips need no extra thread.
        let meter = if self.expected >= self.rate as usize {
            self.meter.take()
        } else {
            None
        };
        std::thread::scope(|scope| {
            let (send, blocks) = std::sync::mpsc::sync_channel::<Vec<f32>>(2);
            let (reuse, recycled) = std::sync::mpsc::channel();
            let worker = meter.map(|mut meter| {
                scope.spawn(move || -> Result<_> {
                    for block in blocks {
                        meter.add_frames_f32(&block)?;
                        let _ = reuse.send(block);
                    }
                    Ok(meter)
                })
            });
            let mut buffer = vec![0; frame * 8192];
            let mut floats = Vec::with_capacity(buffer.len() / 4);
            let mut have = 0;
            loop {
                cancel.check()?;
                let n = reader.read(&mut buffer[have..])?;
                if n == 0 {
                    if have != 0 {
                        bail!("Incomplete audio frame at end of stream")
                    }
                    break;
                }
                have += n;
                let boundary = have / frame * frame;
                floats.clear();
                floats.extend(
                    buffer[..boundary]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|v| f32::from_le_bytes(*v)),
                );
                if !floats.is_empty() {
                    self.feed(&floats)?;
                    if worker.is_some() {
                        if send.send(floats).is_err() {
                            // Joining the worker below returns its measurement error.
                            break;
                        }
                        floats = recycled.try_recv().unwrap_or_default();
                    }
                }
                buffer.copy_within(boundary..have, 0);
                have -= boundary;
                if Instant::now() >= next {
                    report(self.snapshot(false));
                    next = Instant::now() + Duration::from_millis(450);
                }
            }

            drop(send);
            if let Some(worker) = worker {
                self.meter = Some(worker.join().expect("meter worker panicked")?);
            }
            Ok(())
        })
    }
    fn transform(&mut self, center: usize) {
        let n = self.request.fft;
        let x = self.column(center);
        let rows = n / 2;
        // Stretch the frame over one hop for recordings shorter than the display.
        // column() returns an addressable index. The exclusive boundary of
        // the last hop must be one past the image to include its final pixel.
        let end = if center + n / 2 >= self.expected {
            COLUMNS
        } else {
            self.column(center + n / 2).max(x + 1)
        };
        if x != self.column_start {
            self.encode_column();
            self.powers.fill(0.);
            self.column_start = x;
        }
        self.column_end = end;
        let channels = if self.request.channel == Channel::Max {
            self.channels
        } else {
            1
        };
        let high_start = (16000 * n).div_ceil(self.rate as usize);
        for ch in 0..channels {
            let input = self.data.iter_mut().zip(&self.window);
            match self.request.channel {
                Channel::Mid | Channel::Side => {
                    let mid = self.request.channel == Channel::Mid;
                    for ((p, &w), frame) in input.zip(self.buffer.chunks_exact(self.channels)) {
                        let value = if mid {
                            frame[0] + frame[1]
                        } else {
                            frame[0] - frame[1]
                        };
                        *p = Complex32::new(value * 0.5 * w, 0.);
                    }
                }
                channel => {
                    let lane = if channel == Channel::Right { 1 } else { ch };
                    let samples = self.buffer[lane..].iter().step_by(self.channels);
                    for ((p, &w), &v) in input.zip(samples) {
                        *p = Complex32::new(v * w, 0.);
                    }
                }
            }
            self.fft
                .process_with_scratch(&mut self.data, &mut self.scratch);
            for (i, (v, max)) in self.data[..rows].iter().zip(&mut self.powers).enumerate() {
                let power = v.norm_sqr();
                self.total += power as f64;
                if i >= high_start {
                    self.high += power as f64
                }
                *max = max.max(if i == 0 { power * 0.25 } else { power });
            }
        }
    }
    fn encode_column(&mut self) {
        let start = self.column_start;
        if self.column_end <= start {
            return;
        }
        let rows = self.powers.len();
        let scale = (self.request.fft as f32 / 4.).powi(2);
        let column = &mut self.bins[start * rows..(start + 1) * rows];
        for (byte, &power) in column.iter_mut().zip(&self.powers) {
            *byte = if power <= 0. {
                0
            } else {
                ((10. * (power / scale).log10() + 150.) / 0.625).round() as u8
            };
        }
        for j in start + 1..self.column_end {
            self.bins
                .copy_within(start * rows..(start + 1) * rows, j * rows);
        }
    }
    fn snapshot(&mut self, complete: bool) -> Spectrum {
        // A progress report may arrive midway through a column. Never clear
        // its powers until the next column begins.
        self.encode_column();
        let mut lufs = None;
        let mut lra = None;
        let mut true_peak_db = None;
        if complete && let Some(meter) = &self.meter {
            lufs = meter.loudness_global().ok().filter(|v| v.is_finite());
            if self.count >= self.rate as usize * 3 {
                lra = meter.loudness_range().ok().filter(|v| v.is_finite());
            }
            true_peak_db = (0..self.channels as u32)
                .filter_map(|ch| meter.true_peak(ch).ok())
                .reduce(f64::max)
                .filter(|p| *p > 0.)
                .map(|p| 20. * p.log10());
        }
        let measured = self.count as f64 / self.rate as f64;
        let length = self.expected as f64 / self.rate as f64;
        Spectrum {
            request: self.request,
            rate: self.rate,
            channels: self.channels as u16,
            length,
            measured_from: 0.,
            measured,
            peak: self.peak,
            hits: self.hits,
            silence: self.silent as f64 / self.rate as f64,
            high_db: (self.rate > 32000 && self.total > 0.)
                .then(|| 10. * (self.high / self.total).log10()),
            lufs,
            lra,
            true_peak_db,
            complete,
            bins: Arc::from(self.bins.as_slice()),
            wave: self.wave.clone().into(),
            short: complete
                && self.request.length.is_none()
                && (measured - length).abs() > 0.15_f64.max(length * 0.002),
        }
    }
    fn finish(mut self) -> Result<Spectrum> {
        ensure!(self.count > 0, "No audio in the selected time range");
        let half = self.request.fft / 2;
        self.buffer[self.filled * self.channels..].fill(0.);
        self.transform(self.count - (self.filled - half));
        Ok(self.snapshot(true))
    }
}

/// Decode directly from the selected local audio stream at its native rate.
/// Optional progress snapshots are rate-limited independently of the decoder.
pub fn analyze(
    track: &Track,
    request: Request,
    cancel: &Cancel,
    report: impl FnMut(Spectrum),
) -> Result<Spectrum> {
    cancel.check()?;
    track.stamp.check(&track.path)?;
    let seconds = request.length.unwrap_or(track.duration - request.start);
    let mut acc = Accumulator::new(track.rate, track.channels as usize, seconds, request)?;
    if request.start >= track.duration && request.length.is_some() {
        // Linked zoom entirely beyond the shorter track.
        return Ok(acc.snapshot(true));
    }
    let mut cmd = tools::command("ffmpeg");
    tools::seek_input(&mut cmd, &track.path, request.start)?;
    cmd.args(["-map", "0:a:0", "-vn", "-sn", "-dn"]);
    if request.length.is_some() {
        cmd.args(["-t", &format!("{seconds:.8}")]);
    }
    cmd.args([
        "-ar",
        &track.rate.to_string(),
        "-ac",
        &track.channels.to_string(),
        "-f",
        "f32le",
        "pipe:1",
    ]);
    let timeout = Duration::from_secs((seconds as u64).clamp(60, 86400));
    tools::stream(&mut cmd, cancel, timeout, |reader| {
        acc.read_pcm(reader, cancel, report)
    })?;
    cancel.check()?;
    track.stamp.check(&track.path)?;
    acc.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{f32::consts::TAU, path::Path};
    #[test]
    fn progress_inside_a_time_column_retains_early_maxima() {
        // Each column spans three FFT hops. Only the first hop contains
        // signal. On the third transform it has left the overlap buffer.
        let rate = 48000;
        let fft = 512;
        let frames = COLUMNS * 3 * fft / 2;
        let seconds = frames as f64 / rate as f64;
        let request = Request {
            fft,
            length: Some(seconds),
            ..Default::default()
        };
        let mut a = Accumulator::new(rate, 1, seconds, request).unwrap();
        let signal = tone(rate, fft as f64 / (2. * rate as f64), 3000., 0.9);
        a.feed(&signal).unwrap();
        let early = a.snapshot(false);
        let peak = early.level(0., 3000.).unwrap();
        assert!(peak > -12.);
        a.feed(&vec![0.; fft]).unwrap();
        let middle = a.snapshot(false);
        assert!(middle.level(0., 3000.).unwrap() >= peak);
        a.feed(&vec![0.; fft * 2]).unwrap();
        let last = a.finish().unwrap();
        assert_eq!(last.level(0., 3000.), middle.level(0., 3000.));
        assert_eq!(last.level(0.02, 3000.), Some(-150.));
        assert_eq!(early.level(0.02, 3000.), None);
    }
    fn tone(rate: u32, seconds: f64, freq: f32, amplitude: f32) -> Vec<f32> {
        (0..(rate as f64 * seconds) as usize)
            .map(|i| (TAU * freq * i as f32 / rate as f32).sin() * amplitude)
            .collect()
    }
    #[test]
    fn waveform_agrees_with_per_frame_measurement_across_column_boundaries() {
        let rate = 48000;
        for channels in [1, 2, 3, 6, 16] {
            for frames in [1, 23, 1599, 1600, 1601, 48000, 96011] {
                let seconds = frames as f64 / rate as f64;
                let mut a = Accumulator::new(
                    rate,
                    channels,
                    seconds,
                    Request {
                        fft: 512,
                        ..Default::default()
                    },
                )
                .unwrap();
                // Include short columns, fractional boundaries, exact clipping
                // and silence thresholds, and samples beyond the expected end.
                let samples: Vec<_> = (0..(frames + 17) * channels)
                    .map(|i| match (i / channels) % 13 {
                        0 => 0.,
                        1 => 0.00003162278,
                        2 => -0.00003,
                        3 => 32767. / 32768.,
                        4 => -1.25,
                        _ => ((i * 37) % 199) as f32 / 100. - 1.,
                    })
                    .collect();
                let mut wave = vec![0f32; COLUMNS];
                let (mut hits, mut silent) = (0, 0);
                for (i, frame) in samples.chunks_exact(channels).enumerate() {
                    let col = (i * COLUMNS / frames).min(COLUMNS - 1);
                    let mut peak = 0f32;
                    for &value in frame {
                        peak = peak.max(value.abs());
                        hits += u64::from(value.abs() >= 32767. / 32768.);
                    }
                    wave[col] = wave[col].max(peak);
                    silent += u64::from(peak < 0.00003162278);
                }
                for chunk in samples.chunks(97 * channels) {
                    a.measure(chunk);
                }
                assert_eq!(a.count, frames + 17);
                assert_eq!(a.wave, wave);
                assert_eq!(a.peak, wave.into_iter().fold(0., f32::max));
                assert_eq!((a.hits, a.silent), (hits, silent));
            }
        }
    }

    #[test]
    fn overlapped_meter_matches_serial_analysis_and_drains_on_error() {
        let rate = 48000;
        let signal: Vec<f32> = tone(rate, 3.2, 740., 0.9)
            .into_iter()
            .flat_map(|x| [x, x * 0.25])
            .collect();
        let data: Vec<_> = signal.iter().flat_map(|v| v.to_le_bytes()).collect();
        let make = || Accumulator::new(rate, 2, 3.2, Request::default()).unwrap();
        let mut serial = make();
        for block in signal.chunks(8192) {
            serial.feed(block).unwrap();
        }
        let expected = serial.finish().unwrap();
        let mut parallel = make();
        parallel
            .read_pcm(data.as_slice(), &Cancel::default(), |_| {})
            .unwrap();
        let result = parallel.finish().unwrap();
        assert_eq!(expected.bins, result.bins);
        assert_eq!(expected.wave, result.wave);
        assert_eq!(expected.true_peak_db, result.true_peak_db);
        assert_eq!(expected.lufs, result.lufs);
        assert_eq!(expected.lra, result.lra);
        assert_eq!(expected.high_db, result.high_db);
        let mut bad = make();
        let error = bad
            .read_pcm(&data[..data.len() - 1], &Cancel::default(), |_| {})
            .unwrap_err();
        assert!(error.to_string().contains("Incomplete audio frame"));
    }

    #[test]
    fn exact_bin_amplitude_and_stereo_phase() {
        let samples: Vec<_> = tone(48000, 1., 3000., 0.5)
            .iter()
            .flat_map(|x| [*x, -*x])
            .collect();
        for channel in [
            Channel::Max,
            Channel::Left,
            Channel::Right,
            Channel::Mid,
            Channel::Side,
        ] {
            let mut a = Accumulator::new(
                48000,
                2,
                1.,
                Request {
                    channel,
                    ..Request::default()
                },
            )
            .unwrap();
            for chunk in samples.chunks(146) {
                a.feed(chunk).unwrap();
            }
            let s = a.finish().unwrap();
            let level = s.level(0.5, 3000.).unwrap();
            if channel == Channel::Mid {
                assert_eq!(level, -150.)
            } else {
                assert!((level + 6.02).abs() < 0.4, "{level}")
            };
            assert_eq!(s.hits, 0);
            assert!(s.lufs.is_some());
        }
    }
    #[test]
    fn one_sample_silence_full_scale_and_invalid_frames() {
        for n in [1, 555, 1024, 2048, 8191] {
            let mut a = Accumulator::new(44100, 1, n as f64 / 44100., Request::default()).unwrap();
            a.feed(&vec![0.; n]).unwrap();
            let s = a.finish().unwrap();
            assert!(s.bins.iter().all(|v| *v == 0));
            assert_eq!(s.peak, 0.);
            assert_eq!(s.high_db, None);
            assert_eq!(s.lufs, None);
        }
        let mut a = Accumulator::new(48000, 2, 2., Request::default()).unwrap();
        assert!(a.feed(&[0.]).is_err());
        assert!(a.feed(&[f32::NAN, 0.]).is_err());
        a.feed(&[1., 0., 1.1, -1.]).unwrap();
        let s = a.finish().unwrap();
        assert_eq!(s.hits, 3);
        assert!(s.short);
        assert!(s.level(1., 500.).is_none());
    }
    #[test]
    fn last_burst_and_native_rates() {
        for rate in [44100, 48000, 96000, 192000] {
            let seconds = if rate == 48000 { 85 } else { 2 };
            let mut a = Accumulator::new(rate, 1, seconds as f64, Request::default()).unwrap();
            for _ in 0..seconds - 1 {
                a.feed(&vec![0.; rate as usize]).unwrap();
            }
            a.feed(&tone(rate, 1., 18000., 0.8)).unwrap();
            let s = a.finish().unwrap();
            assert_eq!(s.level(0.2, 18000.), Some(-150.));
            assert!(s.level(seconds as f64 - 0.1, 18000.).unwrap() > -9.);
            assert!(s.high_db.unwrap() > -0.1);
        }
    }
    #[test]
    fn full_preview_filtered_detail_and_cancellation() {
        let cancel = Cancel::default();
        let run = |file: &str, request| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../target/samples")
                .join(file);
            let track = crate::media::read(&path, &cancel)?;
            analyze(&track, request, &cancel, |_| {})
        };
        let full = run("01.flac", Request::default()).unwrap();
        let low = run("02.flac", Request::default()).unwrap();
        assert!(!full.short && full.complete && full.measured > 38.);
        assert!(full.high_db.unwrap() > low.high_db.unwrap() + 35.);
        assert!(full.true_peak_db.is_some() && full.lra.is_some());
        let detail = run(
            "01.flac",
            Request {
                start: 12.,
                length: Some(0.75),
                fft: 4096,
                ..Request::default()
            },
        )
        .unwrap();
        assert_eq!(detail.measured, 0.75);
        assert!(detail.level(12.1, 200.).is_some());
        assert!(detail.lufs.is_none());
        cancel.cancel();
        assert!(run("01.flac", Request::default()).is_err());
    }
}
