//! Aligned signal subtraction. Measure the overlap of two decodes without
//! normalizing, time-stretching, or retaining a recording's worth of PCM.
use super::{Accumulator, Channel, Request, Spectrum};
use crate::{
    media::Track,
    tools::{self, Cancel},
};
use anyhow::{Result, ensure};
use rustfft::{FftPlanner, num_complex::Complex32};
use std::{
    io::{self, Read},
    process::Command,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    /// B arrives this many frames after A. Skip that lead-in on B.
    Matched(i64),
    /// No reliable peak. Use the original timestamps and say so.
    Uncertain,
}
impl Alignment {
    pub fn delay(self) -> i64 {
        match self {
            Self::Matched(d) => d,
            Self::Uncertain => 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Measures {
    pub alignment: Alignment,
    pub rate: u32,
    pub frames: u64,
    pub identical: bool,
    /// RMS of B minus A in dBFS, or -infinity for an exact null.
    pub residual_dbfs: f64,
    /// RMS of B minus A relative to RMS of A. Undefined for silent A.
    pub relative_db: Option<f64>,
    /// RMS level of B relative to A, on the same overlapping interval.
    pub level_db: Option<f64>,
    /// Zero-lag normalized dot product after compensating for delay.
    pub correlation: Option<f64>,
}
impl Measures {
    pub fn duration(&self) -> f64 {
        self.frames as f64 / f64::from(self.rate)
    }
    pub fn delay_ms(&self) -> f64 {
        self.alignment.delay() as f64 * 1000. / f64::from(self.rate)
    }
}

pub struct Difference {
    pub spectrum: Spectrum,
    pub measures: Measures,
}

fn decoder(track: &Track, rate: u32, start: u64, seconds: f64) -> Result<Command> {
    let mut cmd = tools::command("ffmpeg");
    if start > 0 {
        cmd.args(["-ss", &start.to_string()]);
    }
    tools::input(&mut cmd, &track.path)?;
    cmd.args([
        "-map",
        "0:a:0",
        "-vn",
        "-sn",
        "-dn",
        "-t",
        &format!("{seconds:.9}"),
        "-ar",
        &rate.to_string(),
        "-ac",
        &track.channels.to_string(),
        "-threads",
        "1",
        "-f",
        "f32le",
        "pipe:1",
    ]);
    Ok(cmd)
}

// Cross-correlate a fixed interior window of A against B. The guard
// on each side prevents circular wrap and keeps the overlap constant.
// Evaluate the normalization separately at every integer lag.
fn estimate(a: &[f32], b: &[f32], rate: usize) -> Alignment {
    let n = a.len().min(b.len());
    if n < rate / 25 {
        return Alignment::Uncertain;
    }
    let margin = (rate / 4).min(n / 4);
    let len = n - 2 * margin;
    let size = n.next_power_of_two();
    let mut x = vec![Complex32::default(); size];
    let mut y = x.clone();
    let a_mean = a[margin..n - margin]
        .iter()
        .map(|&v| f64::from(v))
        .sum::<f64>()
        / len as f64;
    let b_mean = b[..n].iter().map(|&v| f64::from(v)).sum::<f64>() / n as f64;
    let mut ax = 0.;
    let mut prefix = Vec::with_capacity(n + 1);
    let (mut sum, mut energy) = (0., 0.);
    prefix.push((0., 0.));
    for i in 0..n {
        if i >= margin && i < n - margin {
            let v = f64::from(a[i]) - a_mean;
            ax += v * v;
            x[i].re = v as f32;
        }
        let v = f64::from(b[i]) - b_mean;
        sum += v;
        energy += v * v;
        prefix.push((sum, energy));
        y[i].re = v as f32;
    }
    let floor = 1e-12 * len as f64;
    if ax <= floor || energy <= floor {
        return Alignment::Uncertain;
    }
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(size);
    fft.process(&mut x);
    fft.process(&mut y);
    for (x, y) in x.iter_mut().zip(y) {
        *x = x.conj() * y;
    }
    planner.plan_fft_inverse(size).process(&mut x);
    let value = |at: usize| {
        let (p0, s0) = prefix[at];
        let (p1, s1) = prefix[at + len];
        let by = s1 - s0 - (p1 - p0).powi(2) / len as f64;
        if by <= floor {
            return 0.;
        }
        let lag = (size + at - margin) % size;
        (f64::from(x[lag].re) / (size as f64 * (ax * by).sqrt()))
            .abs()
            .min(1.)
    };
    let (best, peak) = (0..=2 * margin)
        .map(|i| (i, value(i)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    // Prefer the file timestamps for an already convincing match. A
    // periodic tone can otherwise suggest almost any multiple of a cycle.
    if value(margin) > 0.98 && peak - value(margin) < 0.0001 {
        return Alignment::Matched(0);
    }
    if peak < 0.72 || best == 0 || best == 2 * margin {
        return Alignment::Uncertain;
    }
    let other = (0..=2 * margin)
        .filter(|i| i.abs_diff(best) > rate / 500)
        .map(value)
        .fold(0., f64::max);
    if peak - other < 0.005 {
        return Alignment::Uncertain;
    }
    Alignment::Matched(best as i64 - margin as i64)
}

fn align(a: &Track, b: &Track, rate: u32, cancel: &Cancel) -> Result<Alignment> {
    let channels = a.channels as usize;
    let common = a.duration.min(b.duration);
    let limit = (f64::from(rate) * 1.3).ceil() as u64 * 4 * channels as u64;
    let mut previous = None;
    // Probe again if a silent intro or a repeating passage is inconclusive.
    for start in [0, (common * 0.35) as u64, (common * 0.68) as u64] {
        if previous == Some(start) {
            continue;
        }
        previous = Some(start);
        let sample = |t: &Track| -> Result<Vec<f32>> {
            let raw = tools::output(&mut decoder(t, rate, start, 1.25)?, cancel, limit)?;
            ensure!(
                raw.len().is_multiple_of(4 * channels),
                "Incomplete alignment sample"
            );
            let signal = raw
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| f32::from_le_bytes(*p))
                .collect::<Vec<_>>();
            ensure!(
                signal.iter().all(|x| x.is_finite()),
                "Non-finite alignment sample"
            );
            Ok(signal)
        };
        let left = sample(a)?;
        let right = sample(b)?;
        cancel.check()?;
        // Never fold opposite-polarity stereo to silence when finding lag.
        let mut energy = vec![0.; channels];
        for frame in left.chunks_exact(channels) {
            for (p, &x) in energy.iter_mut().zip(frame) {
                *p += f64::from(x).powi(2);
            }
        }
        let ch = energy
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        let channel = |v: &[f32]| {
            v.iter()
                .skip(ch)
                .step_by(channels)
                .copied()
                .collect::<Vec<_>>()
        };
        let result = estimate(&channel(&left), &channel(&right), rate as usize);
        if matches!(result, Alignment::Matched(_)) {
            return Ok(result);
        }
    }
    Ok(Alignment::Uncertain)
}

#[derive(Default)]
struct Sums {
    a: f64,
    b: f64,
    error: f64,
    ab: f64,
    count: u64,
}
impl Sums {
    fn add(&mut self, a: f32, b: f32) {
        let (x, y) = (f64::from(a), f64::from(b));
        self.a += x * x;
        self.b += y * y;
        self.error += (y - x).powi(2);
        self.ab += x * y;
        self.count += 1;
    }
    fn finish(self, rate: u32, frames: u64, alignment: Alignment) -> Measures {
        let db = |v: f64| 10. * v.log10();
        Measures {
            alignment,
            rate,
            frames,
            identical: self.error == 0.,
            residual_dbfs: db(self.error / self.count as f64),
            relative_db: (self.a > 0.).then(|| db(self.error / self.a)),
            level_db: (self.a > 0.).then(|| db(self.b / self.a)),
            correlation: (self.a > 0. && self.b > 0.)
                .then(|| (self.ab / (self.a * self.b).sqrt()).clamp(-1., 1.)),
        }
    }
}

fn block(input: &mut impl Read, bytes: &mut [u8], frame: usize) -> Result<usize> {
    let mut have = 0;
    while have < bytes.len() {
        let n = input.read(&mut bytes[have..])?;
        if n == 0 {
            break;
        }
        have += n;
    }
    ensure!(have.is_multiple_of(frame), "Incomplete audio frame");
    Ok(have / frame)
}

fn sample(bytes: &[u8]) -> f32 {
    f32::from_le_bytes(bytes.try_into().expect("PCM sample"))
}

pub fn compare(
    a: &Track,
    b: &Track,
    request: Request,
    cancel: &Cancel,
    mut progress: impl FnMut(f32),
) -> Result<Difference> {
    cancel.check()?;
    a.stamp.check(&a.path)?;
    b.stamp.check(&b.path)?;
    ensure!(
        a.channels == b.channels && (1..=8).contains(&a.channels),
        "Difference needs the same channel count on A and B (up to 8)."
    );
    ensure!(
        a.channels <= 2 || (a.channel_layout.is_some() && a.channel_layout == b.channel_layout),
        "Difference needs matching speaker layouts."
    );
    let available =
        |duration: f64| duration.is_finite() && duration > 0. && duration < 365. * 86400.;
    ensure!(
        available(a.duration)
            && available(b.duration)
            && request.start < a.duration.max(b.duration),
        "No common audio in this range"
    );
    let rate = a.rate.max(b.rate);
    ensure!(
        (1000..=192000).contains(&rate),
        "Difference supports sample rates up to 192 kHz."
    );
    let channels = a.channels as usize;
    let seconds = request
        .length
        .unwrap_or_else(|| a.duration.max(b.duration) - request.start);
    let mut acc = Accumulator::new(rate, channels, seconds, request)?;
    acc.meter = None;
    let alignment = align(a, b, rate, cancel)?;
    cancel.check()?;
    let delay = alignment.delay();
    let hz = f64::from(rate);
    let start = (request.start * hz).round() as i64;
    let first = start.max(-delay);
    let gap = (first - start) as usize;
    ensure!(gap < acc.expected, "No common audio in this range");
    // Seek both decoders to the same whole second, with pre-roll, so
    // resamplers share the same phase on a zoom as on a full decode.
    let base = (request.start as u64).saturating_sub(2);
    let base_frame = base as i64 * i64::from(rate);
    let drop_a = (first - base_frame) as u64;
    let drop_b = (first + delay - base_frame) as u64;
    let frame = 4 * channels;
    let limit = acc.expected - gap;
    let span = seconds.min(a.duration.min(b.duration) - request.start + 0.5);
    ensure!(span > 0., "No common audio in this range");
    let length = span + drop_a.max(drop_b) as f64 / hz + 0.01;
    let timeout = Duration::from_secs((length as u64).clamp(60, 86400));
    let mut commands = [
        decoder(a, rate, base, length)?,
        decoder(b, rate, base, length)?,
    ];
    let [cmd_a, cmd_b] = &mut commands;
    let mut sums = Sums::default();
    let mut frames = 0usize;
    acc.count = gap;
    let mut last = Instant::now();
    tools::stream(cmd_a, cancel, timeout, |mut ra| {
        tools::stream(cmd_b, cancel, timeout, |mut rb| {
            io::copy(
                &mut ra.by_ref().take(drop_a * frame as u64),
                &mut io::sink(),
            )?;
            io::copy(
                &mut rb.by_ref().take(drop_b * frame as u64),
                &mut io::sink(),
            )?;
            let mut left = vec![0; frame * 4096];
            let mut right = left.clone();
            let mut residual = Vec::with_capacity(4096 * channels);
            while frames < limit {
                cancel.check()?;
                let want = (limit - frames).min(4096) * frame;
                let n = block(&mut ra, &mut left[..want], frame)?.min(block(
                    &mut rb,
                    &mut right[..want],
                    frame,
                )?);
                if n == 0 {
                    break;
                }
                residual.clear();
                for (x, y) in left[..n * frame]
                    .chunks_exact(frame)
                    .zip(right.chunks_exact(frame))
                {
                    for (ch, (a, b)) in x
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .zip(y.as_chunks::<4>().0)
                        .enumerate()
                    {
                        let (a, b) = (sample(a), sample(b));
                        residual.push(b - a);
                        match request.channel {
                            Channel::Max => sums.add(a, b),
                            Channel::Left if ch == 0 => sums.add(a, b),
                            Channel::Right if ch == 1 => sums.add(a, b),
                            _ => {}
                        }
                    }
                    if matches!(request.channel, Channel::Mid | Channel::Side) {
                        let mix = |v: &[u8]| {
                            0.5 * (sample(&v[..4])
                                + if request.channel == Channel::Mid {
                                    sample(&v[4..8])
                                } else {
                                    -sample(&v[4..8])
                                })
                        };
                        sums.add(mix(x), mix(y));
                    }
                }
                acc.feed(&residual)?;
                frames += n;
                if last.elapsed() > Duration::from_millis(150) {
                    progress((frames as f64 / (span * hz)).min(1.) as f32);
                    last = Instant::now();
                }
            }
            // Let each tool finish normally, including an unpaired tail.
            io::copy(&mut ra, &mut io::sink())?;
            io::copy(&mut rb, &mut io::sink())?;
            Ok(())
        })
    })?;
    cancel.check()?;
    a.stamp.check(&a.path)?;
    b.stamp.check(&b.path)?;
    ensure!(frames > 0, "No common audio in this range");
    let mut spectrum = acc.finish()?;
    spectrum.measured_from = gap as f64 / hz;
    spectrum.short = false;
    let measures = sums.finish(rate, frames as u64, alignment);
    Ok(Difference { spectrum, measures })
}
