use rustfft::{FftPlanner, num_complex::Complex32};
use std::f32::consts::TAU;

const N: usize = 2048;
pub const WIDTH: usize = 1100;
pub const HEIGHT: usize = 512;

pub struct Spectrum {
    pub pixels: Vec<u8>,
    pub wave: Vec<f32>,
    pub peak: f32,
    pub hits: usize,
    pub high: Option<f64>,
}

// Sample one Hann window per column. Max over channels and adjacent bins
// preserves narrow lines, including phase-inverted stereo content.
pub fn measure(samples: &[f32], channels: usize, rate: usize) -> Spectrum {
    assert!(channels > 0 && rate > 0 && samples.len().is_multiple_of(channels));
    let frames = samples.len() / channels;
    let fft = FftPlanner::new().plan_fft_forward(N);
    let window: Vec<_> = (0..N)
        .map(|i| 0.5 - 0.5 * (TAU * i as f32 / N as f32).cos())
        .collect();
    let mut buffer = vec![Complex32::default(); N];
    let mut pixels = vec![0u8; WIDTH * HEIGHT];
    let mut wave = Vec::new();
    let mut peak = 0f32;
    let mut hits = 0;
    let mut high = 0f64;
    let mut total = 0f64;
    for col in 0..WIDTH {
        let start = col * frames / WIDTH;
        let end = (col + 1) * frames / WIDTH;
        let mut level = 0f32;
        for &x in &samples[start * channels..end * channels] {
            level = level.max(x.abs());
            hits += usize::from(x.abs() >= 32767. / 32768.);
        }
        peak = peak.max(level);
        wave.push(level);
        let mid = (start + end) / 2;
        let mut bins = [0f32; HEIGHT];
        for ch in 0..channels {
            for (i, p) in buffer.iter_mut().enumerate() {
                let index = (mid + i).wrapping_sub(N / 2);
                let x = if index < frames {
                    samples[index * channels + ch]
                } else {
                    0.
                };
                *p = Complex32::new(x * window[i], 0.);
            }
            fft.process(&mut buffer);
            for (i, p) in buffer[..N / 2].iter().enumerate() {
                let power = p.norm_sqr();
                bins[i / 2] = bins[i / 2].max(power);
                total += power as f64;
                if i * rate >= 16000 * N {
                    high += power as f64
                }
            }
        }
        for (j, p) in bins.into_iter().enumerate() {
            let db = 10. * (p / (N as f32 / 4.).powi(2)).log10();
            pixels[(HEIGHT - j - 1) * WIDTH + col] = ((db + 108.) * 255. / 108.) as u8;
        }
    }
    Spectrum {
        pixels,
        wave,
        peak,
        hits,
        high: (rate > 32000 && total > 0.).then(|| high / total),
    }
}

pub mod media;
pub mod tools;

pub mod art;

pub mod analysis;
