//! EBU R128 loudness, loudness range and true peak for mono and stereo.
//! Follows ebur128 (Jan Kokemüller and Sebastian Dröge, MIT), including its
//! histograms of 0.1 LU steps. The tests compare the two. Sixteen frames
//! advance together here, which makes the true-peak filters several times faster.

const BINS: usize = 1000;
/// Length of the interpolation filter at the oversampled rate.
const TAPS: usize = 48;
/// Frames filtered at a time.
const BLOCK: usize = 1024;
/// Tenths of a second in the short-term window.
const WINDOW: usize = 30;
const LANES: usize = 16;

/// Left and right. Mono leaves the second value at zero.
type Pair = [f64; 2];

pub(super) struct Loudness {
    channels: usize,
    /// Frames per tenth of a second.
    tenth: usize,
    filled: usize,
    tenths: usize,
    forward: [f64; 5],
    feedback: [f64; 4],
    state: [Pair; 4],
    sum: Pair,
    recent: [Pair; WINDOW],
    momentary: Vec<u64>,
    short_term: Vec<u64>,
    /// Mean energy and lower bound of each histogram bin.
    energies: Vec<f64>,
    bounds: Vec<f64>,
    /// Oversampling for the true peak. From 192 kHz, sample peaks suffice.
    factor: usize,
    /// Filter phases, without the one that falls on the samples themselves.
    taps: Vec<f32>,
    /// One block per channel, after the samples its filters look back on.
    lanes: Vec<f32>,
    peak: f32,
}

fn decibels(energy: f64) -> f64 {
    10. * energy.log10() - 0.691
}

fn energy(decibels: f64) -> f64 {
    10f64.powf((decibels + 0.691) / 10.)
}

/// Both stages of the K weighting as one fourth-order filter.
fn weighting(rate: f64) -> ([f64; 5], [f64; 4]) {
    use std::f64::consts::PI;
    let k = (PI * 1681.974450955533 / rate).tan();
    let q = 0.7071752369554196;
    let vh = 10f64.powf(3.999843853973347 / 20.);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1. + k / q + k * k;
    let p0 = (vh + vb * k / q + k * k) / a0;
    let p1 = 2. * (k * k - vh) / a0;
    let p2 = (vh - vb * k / q + k * k) / a0;
    let c1 = 2. * (k * k - 1.) / a0;
    let c2 = (1. - k / q + k * k) / a0;
    let h = (PI * 38.13547087602444 / rate).tan();
    let r = 0.5003270373238773;
    let d0 = 1. + h / r + h * h;
    let d1 = 2. * (h * h - 1.) / d0;
    let d2 = (1. - h / r + h * h) / d0;
    (
        [p0, p1 - 2. * p0, p0 - 2. * p1 + p2, p1 - 2. * p2, p2],
        [d1 + c1, d2 + c1 * d1 + c2, c1 * d2 + c2 * d1, c2 * d2],
    )
}

/// `mul_add` calls a slow library routine unless the enclosing function may use
/// the instruction, so `FUSED` says whether it can.
#[inline(always)]
fn fused<const FUSED: bool>(a: f64, b: f64, c: f64) -> f64 {
    if FUSED { a.mul_add(b, c) } else { a * b + c }
}

#[inline(always)]
fn add_scaled<const FUSED: bool>(a: Pair, k: f64, to: Pair) -> Pair {
    [
        fused::<FUSED>(a[0], k, to[0]),
        fused::<FUSED>(a[1], k, to[1]),
    ]
}

#[inline(always)]
fn add_squares<const FUSED: bool>(y: Pair, to: Pair) -> Pair {
    [
        fused::<FUSED>(y[0], y[0], to[0]),
        fused::<FUSED>(y[1], y[1], to[1]),
    ]
}

impl Loudness {
    pub(super) fn new(channels: usize, rate: u32) -> Self {
        debug_assert!((1..=2).contains(&channels) && rate >= 1000);
        let factor = match rate {
            0..96000 => 4,
            96000..192000 => 2,
            _ => 1,
        };
        let taps = (1..factor)
            .flat_map(|phase| (0..TAPS / factor).map(move |k| k * factor + phase))
            .map(|i| {
                let i = i as f64;
                let window = 0.5 * (1. - (std::f64::consts::TAU * i / TAPS as f64).cos());
                let x = (i - TAPS as f64 / 2.) * std::f64::consts::PI / factor as f64;
                (window * x.sin() / x) as f32
            })
            .collect();
        let (forward, feedback) = weighting(rate as f64);
        Self {
            channels,
            tenth: (rate as usize + 5) / 10,
            filled: 0,
            tenths: 0,
            forward,
            feedback,
            state: Default::default(),
            sum: Pair::default(),
            recent: [Pair::default(); WINDOW],
            momentary: vec![0; BINS],
            short_term: vec![0; BINS],
            energies: (0..BINS).map(|i| energy(i as f64 / 10. - 69.95)).collect(),
            bounds: (0..=BINS).map(|i| energy(i as f64 / 10. - 70.)).collect(),
            factor,
            taps,
            lanes: vec![0.; channels * (TAPS + BLOCK)],
            peak: 0.,
        }
    }

    /// Adds whole interleaved frames of finite samples.
    pub(super) fn add(&mut self, samples: &[f32]) {
        #[cfg(target_arch = "x86_64")]
        {
            if is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") {
                // SAFETY: the processor supports both features.
                #[allow(unsafe_code)]
                unsafe {
                    self.add_avx2(samples)
                }
            } else {
                self.add_blocks::<false>(samples);
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        self.add_blocks::<{ cfg!(target_arch = "aarch64") }>(samples);
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    fn add_avx2(&mut self, samples: &[f32]) {
        self.add_blocks::<true>(samples);
    }

    // Inlined with everything it calls, so the features above reach the filters.
    #[inline(always)]
    fn add_blocks<const FUSED: bool>(&mut self, mut samples: &[f32]) {
        while !samples.is_empty() {
            let frames = (samples.len() / self.channels)
                .min(BLOCK)
                .min(self.tenth - self.filled);
            let (block, rest) = samples.split_at(frames * self.channels);
            if self.channels == 2 {
                self.weigh::<FUSED>(block.as_chunks::<2>().0.iter().map(|v| v.map(f64::from)));
            } else {
                self.weigh::<FUSED>(block.iter().map(|&v| [f64::from(v), 0.]));
            }
            self.scan_peaks::<FUSED>(block, frames);
            self.filled += frames;
            if self.filled == self.tenth {
                self.close_tenth();
            }
            samples = rest;
        }
    }

    /// Filters a block and adds up its squares.
    #[inline(always)]
    fn weigh<const FUSED: bool>(&mut self, frames: impl Iterator<Item = Pair>) {
        let [b0, b1, b2, b3, b4] = self.forward;
        let [a1, a2, a3, a4] = self.feedback;
        let [mut s1, mut s2, mut s3, mut s4] = self.state;
        let mut sum = self.sum;
        for x in frames {
            // The newest term comes last, so only it waits for the previous frame.
            let s0 = add_scaled::<FUSED>(s4, -a4, x);
            let s0 = add_scaled::<FUSED>(s3, -a3, s0);
            let s0 = add_scaled::<FUSED>(s2, -a2, s0);
            let s0 = add_scaled::<FUSED>(s1, -a1, s0);
            let y = [s4[0] * b4, s4[1] * b4];
            let y = add_scaled::<FUSED>(s3, b3, y);
            let y = add_scaled::<FUSED>(s2, b2, y);
            let y = add_scaled::<FUSED>(s1, b1, y);
            let y = add_scaled::<FUSED>(s0, b0, y);
            sum = add_squares::<FUSED>(y, sum);
            (s4, s3, s2, s1) = (s3, s2, s1, s0);
        }
        // Subnormal state would slow down silence after a fade.
        let flush = |v: f64| if v.abs() < f64::MIN_POSITIVE { 0. } else { v };
        self.state = [s1, s2, s3, s4].map(|s| s.map(flush));
        self.sum = sum;
    }

    #[inline(always)]
    fn scan_peaks<const FUSED: bool>(&mut self, block: &[f32], frames: usize) {
        for (ch, lane) in self
            .lanes
            .as_chunks_mut::<{ TAPS + BLOCK }>()
            .0
            .iter_mut()
            .enumerate()
        {
            let source = block[ch..].iter().step_by(self.channels);
            for (to, &from) in lane[TAPS..].iter_mut().zip(source) {
                *to = from;
            }
            let samples = &lane[TAPS..TAPS + frames];
            self.peak = samples.iter().fold(self.peak, |max, v| max.max(v.abs()));
            match self.factor {
                4 => {
                    for taps in self.taps.as_chunks::<12>().0 {
                        self.peak = self
                            .peak
                            .max(interpolated_peak::<12, FUSED>(lane, taps, frames));
                    }
                }
                2 => {
                    for taps in self.taps.as_chunks::<24>().0 {
                        self.peak = self
                            .peak
                            .max(interpolated_peak::<24, FUSED>(lane, taps, frames));
                    }
                }
                _ => {}
            }
            lane.copy_within(frames..frames + TAPS, 0);
        }
    }

    /// Gating blocks of 400 ms start every tenth of a second, short-term
    /// windows of 3 s every second. Both add up the same tenths.
    fn close_tenth(&mut self) {
        self.recent[self.tenths % WINDOW] = std::mem::take(&mut self.sum);
        self.tenths += 1;
        self.filled = 0;
        if self.tenths >= 4
            && let Some(i) = self.bin(self.recent_energy(4))
        {
            self.momentary[i] += 1;
        }
        if self.tenths >= WINDOW
            && self.tenths.is_multiple_of(10)
            && let Some(i) = self.bin(self.recent_energy(WINDOW))
        {
            self.short_term[i] += 1;
        }
    }

    fn recent_energy(&self, tenths: usize) -> f64 {
        let (mut left, mut right) = (0., 0.);
        for i in self.tenths - tenths..self.tenths {
            let [l, r] = self.recent[i % WINDOW];
            left += l;
            right += r;
        }
        (left + right) / (tenths * self.tenth) as f64
    }

    /// The histogram bin of an energy, or None below the gate of -70 LUFS.
    fn bin(&self, energy: f64) -> Option<usize> {
        let above = self.bounds.partition_point(|&bound| bound <= energy);
        above.checked_sub(1).map(|i| i.min(BINS - 1))
    }

    /// The first bin whose mean reaches a relative gate.
    fn gate(&self, energy: f64) -> usize {
        self.bin(energy)
            .map_or(0, |i| i + usize::from(energy > self.energies[i]))
    }

    /// Count and mean energy of the blocks from a bin upwards.
    fn mean(&self, counts: &[u64], from: usize) -> Option<(u64, f64)> {
        let mut count = 0;
        let mut sum = 0.;
        for (&n, &energy) in counts.iter().zip(&self.energies).skip(from) {
            count += n;
            sum += n as f64 * energy;
        }
        (count > 0).then(|| (count, sum / count as f64))
    }

    /// Integrated loudness in LUFS. None if every block is below the gate.
    pub(super) fn integrated(&self) -> Option<f64> {
        let (_, all) = self.mean(&self.momentary, 0)?;
        let (_, gated) = self.mean(&self.momentary, self.gate(all * 0.1))?;
        Some(decibels(gated))
    }

    /// Loudness range in LU, between the 10th and 95th percentile.
    pub(super) fn range(&self) -> f64 {
        let Some((_, all)) = self.mean(&self.short_term, 0) else {
            return 0.;
        };
        let from = self.gate(all * 0.01);
        let Some((count, _)) = self.mean(&self.short_term, from) else {
            return 0.;
        };
        let percentile = |share: f64| {
            let rank = ((count - 1) as f64 * share + 0.5) as u64;
            let mut seen = 0;
            let bin = (from..BINS).find(|&i| {
                seen += self.short_term[i];
                seen > rank
            });
            decibels(self.energies[bin.unwrap_or(BINS - 1)])
        };
        percentile(0.95) - percentile(0.1)
    }

    /// The highest sample or interpolated magnitude, where 1 is full scale.
    pub(super) fn true_peak(&self) -> f64 {
        f64::from(self.peak)
    }
}

/// The highest magnitude between samples for one phase of the filter. The
/// sums of neighboring frames are independent, so they share registers.
#[inline(always)]
fn interpolated_peak<const N: usize, const FUSED: bool>(
    lane: &[f32],
    taps: &[f32; N],
    frames: usize,
) -> f32 {
    let mut top = [0f32; LANES];
    let whole = frames / LANES * LANES;
    for i in (0..whole).step_by(LANES) {
        let near = &lane[TAPS + i + 1 - N..TAPS + i + LANES];
        let mut sums = [0f32; LANES];
        for (k, &tap) in taps.iter().enumerate() {
            for (sum, &v) in sums.iter_mut().zip(&near[N - 1 - k..][..LANES]) {
                *sum = if FUSED {
                    v.mul_add(tap, *sum)
                } else {
                    v * tap + *sum
                };
            }
        }
        for (top, sum) in top.iter_mut().zip(sums) {
            *top = top.max(sum.abs());
        }
    }
    let rest = (whole..frames).map(|i| {
        let mut sum = 0f32;
        for (k, &tap) in taps.iter().enumerate() {
            let v = lane[TAPS + i - k];
            sum = if FUSED {
                v.mul_add(tap, sum)
            } else {
                v * tap + sum
            };
        }
        sum.abs()
    });
    top.into_iter().chain(rest).fold(0., f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ebur128::{EbuR128, Mode};

    /// Filtered noise with a slow swell and a quiet end, from a fixed seed.
    fn program(rate: u32, channels: usize, frames: usize) -> Vec<f32> {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut low = 0f32;
        (0..frames * channels)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let noise = (seed >> 40) as f32 / 8388608. - 1.;
                low += 0.2 * (noise - low);
                let t = (i / channels) as f32 / rate as f32;
                let swell = 0.15 + 0.85 * (t * 0.7).sin().abs();
                let side = if i % channels == 0 { 1.4 } else { 0.6 };
                low * swell * side * if t > 8. { 0.05 } else { 1. }
            })
            .collect()
    }

    fn compare(rate: u32, channels: usize, samples: &[f32], chunk: usize) {
        let modes = Mode::I | Mode::LRA | Mode::TRUE_PEAK | Mode::HISTOGRAM;
        let mut expected = EbuR128::new(channels as u32, rate, modes).unwrap();
        let mut meter = Loudness::new(channels, rate);
        let mut plain = Loudness::new(channels, rate);
        for block in samples.chunks(chunk * channels) {
            expected.add_frames_f32(block).unwrap();
            meter.add(block);
            plain.add_blocks::<false>(block);
        }
        for meter in [meter, plain] {
            check(&expected, &meter, rate, channels, samples.len());
        }
    }

    fn check(expected: &EbuR128, meter: &Loudness, rate: u32, channels: usize, samples: usize) {
        let label = format!("{rate} Hz, {channels} ch, {samples} samples");
        let global = expected.loudness_global().unwrap();
        match meter.integrated() {
            Some(v) => assert!((v - global).abs() < 1e-9, "{label}: {v} vs {global}"),
            None => assert!(!global.is_finite(), "{label}: none vs {global}"),
        }
        let range = expected.loudness_range().unwrap();
        assert!((meter.range() - range).abs() < 1e-9, "{label}: range");
        let peak = (0..channels as u32)
            .map(|ch| expected.true_peak(ch).unwrap())
            .fold(0., f64::max);
        let error = (meter.true_peak() - peak).abs();
        assert!(error <= peak * 1e-5, "{label}: true peak off by {error}");
    }

    #[test]
    fn agrees_with_ebur128() {
        for rate in [8000, 11025, 44100, 48000, 88200, 96000, 192000] {
            for channels in [1, 2] {
                let samples = program(rate, channels, rate as usize * 12);
                compare(rate, channels, &samples, 8192);
            }
        }
    }

    #[test]
    fn agrees_at_the_edges() {
        let rate = 48000;
        let samples = program(rate, 2, rate as usize * 4);
        // Short clips, block boundaries, odd chunk sizes.
        for frames in [1, 15, 16, 17, 1023, 1025, 4800, 19199, 19200, 144000] {
            compare(rate, 2, &samples[..frames * 2], 4096);
        }
        for chunk in [1, 7, 146, 5000] {
            compare(rate, 2, &samples[..rate as usize * 2], chunk);
        }
        // Silence, a level below the gate, clipping and full-scale edges.
        compare(rate, 2, &vec![0.; rate as usize * 8], 4096);
        let quiet: Vec<_> = samples.iter().map(|v| v * 1e-4).collect();
        compare(rate, 2, &quiet, 4096);
        let loud: Vec<_> = samples.iter().map(|v| v * 40.).collect();
        compare(rate, 2, &loud, 4096);
        let square: Vec<_> = (0..rate as usize * 4)
            .map(|i| if i / 24 % 2 == 0 { 1. } else { -1. })
            .collect();
        compare(rate, 1, &square, 4096);
        // A fade into silence leaves subnormal filter state behind.
        let mut fade = samples[..rate as usize].to_vec();
        fade.resize(rate as usize * 12, 0.);
        compare(rate, 2, &fade, 4096);
    }
}
