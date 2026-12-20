//! Render pixels without a GPU, to share the same scale between the inspector and exports.
use crate::analysis::{COLUMNS, ROWS, Spectrum};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Scale {
    pub logarithmic: bool,
    pub floor: i16,
    pub palette: ColorMap,
    /// 0 uses the signal Nyquist limit, or the largest limit in a comparison.
    pub ceiling: u32,
}
impl Default for Scale {
    fn default() -> Self {
        Self {
            logarithmic: false,
            floor: -108,
            palette: ColorMap::default(),
            ceiling: 0,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub scale: Scale,
    pub max_hz: f64,
    pub length: f64,
}
impl Axis {
    pub fn from_spectra(scale: Scale, s: &Spectrum, other: Option<&Spectrum>) -> Self {
        let mut max_hz = s
            .max_freq()
            .max(other.map(Spectrum::max_freq).unwrap_or_default());
        if scale.ceiling > 0 {
            max_hz = max_hz.min(scale.ceiling as f64);
        }
        let length = s.length.max(other.map(|o| o.length).unwrap_or_default());
        Self {
            scale,
            max_hz,
            length,
        }
    }
    pub fn freq(&self, fraction: f64) -> f64 {
        if self.scale.logarithmic {
            20. * ((self.max_hz / 20.).ln() * fraction).exp()
        } else {
            self.max_hz * fraction
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorMap {
    #[default]
    Breakwater,
    Classic,
}

impl ColorMap {
    /// Zero is the chosen noise floor, one is 0 dBFS. The desktop, PNG
    /// export and both legends use the same colours at a given level.
    pub fn ramp(self, fraction: f32) -> [u8; 4] {
        let f = fraction.clamp(0., 1.);
        match self {
            Self::Classic => classic(f),
            Self::Breakwater => {
                static COLORS: std::sync::LazyLock<[[u8; 4]; 256]> =
                    std::sync::LazyLock::new(|| {
                        std::array::from_fn(|i| breakwater(i as f32 / 255.))
                    });
                COLORS[(255. * f).round() as usize]
            }
        }
    }

    fn colour(self, v: u8, floor: i16) -> [u8; 4] {
        let low = floor.clamp(-144, -18) as f32;
        self.ramp((v as f32 * 0.625 - 150. - low) / -low)
    }
}

fn linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn breakwater(fraction: f32) -> [u8; 4] {
    const STOPS: [[u8; 3]; 7] = [
        [6, 30, 40],
        [9, 52, 60],
        [18, 84, 90],
        [76, 153, 144],
        [255, 116, 64],
        [255, 192, 83],
        [255, 245, 204],
    ];
    let x = fraction.powf(0.86) * 6.;
    let i = (x as usize).min(5);
    let mix = |a: f32, b: f32| a + (b - a) * (x - i as f32);
    let mut out = [255; 4];
    for (j, p) in out[..3].iter_mut().enumerate() {
        let (a, b) = (STOPS[i][j], STOPS[i + 1][j]);
        // The mint-to-vermilion transition gets darker midway in sRGB.
        // Mix in linear light here so stronger signals always get brighter.
        let v = if i == 3 {
            255. * (1.055 * mix(linear(a), linear(b)).powf(1. / 2.4) - 0.055)
        } else {
            mix(f32::from(a), f32::from(b))
        };
        *p = v.round() as u8;
    }
    out
}

fn classic(fraction: f32) -> [u8; 4] {
    const STOPS: [[u8; 3]; 10] = [
        [8, 11, 27],
        [24, 24, 66],
        [52, 33, 101],
        [100, 38, 135],
        [170, 49, 132],
        [229, 70, 86],
        [254, 120, 51],
        [255, 189, 81],
        [255, 239, 160],
        [255, 253, 232],
    ];
    let x = fraction.clamp(0., 1.) * 9.;
    let i = (x as usize).min(8);
    let mut out = [255; 4];
    for (j, p) in out[..3].iter_mut().enumerate() {
        let a = STOPS[i][j] as f32;
        *p = (a + (STOPS[i + 1][j] as f32 - a) * (x - i as f32)) as u8;
    }
    out
}

pub fn render(s: &Spectrum, axis: Axis) -> Vec<u8> {
    let lookup: Vec<_> = (0..=255)
        .map(|v| axis.scale.palette.colour(v, axis.scale.floor))
        .collect();
    let mut rgba = vec![0; COLUMNS * ROWS * 4];
    // Integrate all source bins covered by a pixel to retain narrow spectral lines.
    let mut bounds = [None; ROWS];
    let rows = s.rows();
    for (y, range) in bounds.iter_mut().enumerate() {
        let hz = axis.freq(y as f64 / ROWS as f64);
        let lo = (hz / s.max_freq() * rows as f64) as usize;
        let hi = (axis.freq((y + 1) as f64 / ROWS as f64) / s.max_freq() * rows as f64) as usize;
        if lo < rows {
            *range = Some((lo, hi.clamp(lo + 1, rows)));
        }
    }
    for x in 0..COLUMNS {
        let ratio = axis.length / s.length;
        let start = (x as f64 * ratio) as usize;
        let end = (((x + 1) as f64 * ratio) as usize)
            .min(COLUMNS)
            .max(start + 1);
        let time = x as f64 * axis.length / COLUMNS as f64;
        let missing = start >= COLUMNS || !(s.measured_from..s.measured).contains(&time);
        for (y, bound) in bounds.iter().enumerate() {
            let mut px = if !missing && let Some((lo, hi)) = *bound {
                let mut max = 0;
                for col in start..end {
                    for v in &s.bins[col * rows + lo..col * rows + hi] {
                        max = max.max(*v);
                    }
                }
                lookup[max as usize]
            } else {
                let c = if (x + y) % 24 < 4 { 51 } else { 37 };
                [c, c, c + 7, 255]
            };
            if y > 0 && y % (ROWS / 6) == 0 {
                for p in &mut px[..3] {
                    *p = p.saturating_add(18);
                }
            }
            let j = ((ROWS - 1 - y) * COLUMNS + x) * 4;
            rgba[j..j + 4].copy_from_slice(&px);
        }
    }
    rgba
}

pub const WAVE_W: usize = 1200;
pub const WAVE_H: usize = 96;
pub fn waveform(s: &Spectrum) -> Vec<u8> {
    let mut image = vec![0; WAVE_H * WAVE_W * 4];
    for x in (0..WAVE_W).step_by(4) {
        let start = x * COLUMNS / WAVE_W;
        let end = (x + 4) * COLUMNS / WAVE_W;
        let p = s.wave[start..end].iter().copied().fold(0., f32::max);
        let radius = ((p / s.peak.max(0.001) * 47.) as usize).clamp(1, 48);
        for y in 48 - radius..48 + radius {
            for dx in 0..3 {
                let i = (y * WAVE_W + x + dx) * 4;
                let pixel = if p >= 32767. / 32768. {
                    [244, 87, 46, 255]
                } else {
                    [167, 202, 189, 255]
                };
                image[i..i + 4].copy_from_slice(&pixel);
            }
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legend_matches_decibel_mapping() {
        for palette in [ColorMap::Breakwater, ColorMap::Classic] {
            for floor in [-60, -80, -96, -108, -120, -144] {
                assert_eq!(palette.colour(0, floor), palette.ramp(0.));
                assert_eq!(palette.colour(240, floor), palette.ramp(1.));
                assert_eq!(
                    palette.colour(192, floor),
                    palette.ramp(1. - 30. / -floor as f32)
                );
            }
        }
    }
    #[test]
    fn breakwater_brightens_through_the_entire_scale() {
        let mut last = 0.;
        for i in 0..=255 {
            let [r, g, b, _] = ColorMap::Breakwater.ramp(i as f32 / 255.);
            let l = linear(r) * 0.2126 + linear(g) * 0.7152 + linear(b) * 0.0722;
            assert!(l >= last, "brightness fell at step {i}");
            last = l;
        }
    }
}
