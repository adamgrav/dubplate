//! Shareable plots. The export uses the same axes and unmeasured hatching as the desktop.
use crate::{
    analysis::{COLUMNS, ROWS, Spectrum},
    raster::{self, Axis},
    tools::Cancel,
};
use ab_glyph::{Font, FontArc, ScaleFont, point};
use anyhow::{Context, Result, ensure};
use image::{Rgba, RgbaImage};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

pub struct Panel {
    pub title: String,
    pub data: Arc<Spectrum>,
    pub axis: Axis,
}

struct Canvas {
    image: RgbaImage,
    font: FontArc,
}
impl Canvas {
    fn new(height: u32) -> Result<Self> {
        let defaults = [
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            r"C:\Windows\Fonts\arial.ttf",
        ];
        let configured = std::env::var_os("DUBPLATE_PLOT_FONT");
        let font = configured
            .as_deref()
            .map(Path::new)
            .into_iter()
            .chain(defaults.map(Path::new))
            .find_map(|p| FontArc::try_from_vec(std::fs::read(p).ok()?).ok())
            .context("Could not load a system font for the plot")?;
        Ok(Self {
            image: RgbaImage::from_pixel(1760, height, Rgba([25, 25, 34, 255])),
            font,
        })
    }
    fn text(&mut self, message: &str, left: f32, baseline: f32, size: f32, max_width: f32) {
        let font = self.font.as_scaled(size);
        let mut x = left;
        for c in message.chars().filter(|c| !c.is_control()).take(200) {
            let mut glyph = font.scaled_glyph(c);
            glyph.position = point(x, baseline);
            x += font.h_advance(glyph.id);
            if x > left + max_width {
                break;
            }
            if let Some(outline) = font.outline_glyph(glyph) {
                let bounds = outline.px_bounds();
                outline.draw(|a, b, alpha| {
                    if let Some(p) = self.image.get_pixel_mut_checked(
                        (bounds.min.x as i32 + a as i32) as u32,
                        (bounds.min.y as i32 + b as i32) as u32,
                    ) {
                        for ch in &mut p.0[..3] {
                            *ch = (*ch as f32 + (245. - *ch as f32) * alpha) as u8;
                        }
                    }
                });
            }
        }
    }
    fn draw(&mut self, p: &Panel, top: u32) -> Result<()> {
        let data = &p.data;
        let y = top as f32;
        let axis = p.axis;
        ensure!(data.complete, "Finish analysis before exporting");
        self.text(&p.title, 42., y + 44., 36., 1190.);
        self.text(
            &format!(
                "{} Hz   /   {}   /   FFT {}   /   Hann",
                data.rate,
                data.request.channel.name(),
                data.request.fft
            ),
            1255.,
            y + 44.,
            24.,
            475.,
        );
        let pixels = RgbaImage::from_raw(COLUMNS as u32, ROWS as u32, raster::render(data, axis))
            .context("Invalid image dimensions")?;
        image::imageops::replace(&mut self.image, &pixels, 122, (top + 74) as i64);
        for i in 0..=6 {
            let f = i as f64 / 6.;
            self.text(
                &format!("{:.0}", axis.freq(1. - f)),
                36.,
                y + 81. + (ROWS as f64 * f) as f32,
                23.,
                83.,
            );
            self.text(
                &format!("{:.2}", data.request.start + axis.length * f),
                (122. + COLUMNS as f64 * f - 28.).clamp(122., 1630.) as f32,
                y + 876.,
                23.,
                123.,
            );
        }
        let title = format!(
            "Dubplate    /    Time (s)    ·    Frequency (Hz, {})    ·    {} to 0 dBFS    ·    Hatching marks unmeasured regions",
            if axis.scale.logarithmic {
                "log"
            } else {
                "linear"
            },
            axis.scale.floor
        );
        self.text(&title, 42., y + 922., 24., 1350.);
        for dx in 0..300u32 {
            let col = axis.scale.palette.ramp(dx as f32 / 299.);
            for j in 0..14 {
                self.image.put_pixel(1422 + dx, top + 909 + j, Rgba(col))
            }
        }
        Ok(())
    }
}

/// Publish complete images only, with the same no-clobber semantics as audio export.
pub fn save(path: &Path, plots: &[Panel], cancel: &Cancel) -> Result<()> {
    ensure!(
        (1..=2).contains(&plots.len()),
        "Choose a track or linked comparison"
    );
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("png")),
        "Choose a PNG filename"
    );
    cancel.check()?;
    let mut canvas = Canvas::new(950 * plots.len() as u32)?;
    for (i, p) in plots.iter().enumerate() {
        cancel.check()?;
        canvas.draw(p, i as u32 * 950)?;
    }
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("Missing output folder")?)?;
    let mut w = std::io::BufWriter::new(&mut tmp);
    canvas.image.write_to(&mut w, image::ImageFormat::Png)?;
    w.flush()?;
    drop(w);
    tmp.as_file().sync_all()?;
    cancel.check()?;
    tmp.persist_noclobber(path)
        .context("Choose an unused image name")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        analysis::{Request, analyze},
        media,
        raster::Scale,
    };
    #[test]
    fn linked_seconds_frequency_and_export() -> Result<()> {
        let cancel = Cancel::default();
        let a = media::read(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
            &cancel,
        )?;
        let mut s = analyze(
            &a,
            Request {
                start: 1.,
                length: Some(1.),
                fft: 16384,
                ..Default::default()
            },
            &cancel,
            |_| {},
        )?;
        assert_eq!(s.rows(), 8192);
        // On this shared axis the bottom-left pixel spans two columns
        // and 21 frequency bins. Keep a single peak in its last source bin.
        let rows = s.rows();
        let data = Arc::make_mut(&mut s.bins);
        data[..2 * rows].fill(0);
        data[rows + 20] = 240;
        let mut b = s.clone();
        b.rate = 96000;
        b.length = 2.;
        b.measured = 2.;
        let axis = Axis::from_spectra(Scale::default(), &s, Some(&b));
        assert_eq!(axis.max_hz, 48000.);
        assert_eq!(axis.length, 2.);
        let rgba = raster::render(&s, axis);
        let pixel = |x: usize, y: usize| {
            let j = (y * COLUMNS + x) * 4;
            &rgba[j..j + 4]
        };
        assert_eq!(pixel(0, ROWS - 1), axis.scale.palette.ramp(1.));
        assert_eq!(pixel(0, ROWS - 2), axis.scale.palette.ramp(0.));
        assert_eq!(pixel(110, 100), pixel(1118, 700)); // both beyond the source
        assert_ne!(pixel(110, 700), pixel(1118, 700));
        s.short = false;
        let temp = tempfile::tempdir()?;
        let path = temp.path().join("comparison.png");
        let p = [
            Panel {
                title: "Full bandwidth".into(),
                data: Arc::new(s),
                axis,
            },
            Panel {
                title: "Reference".into(),
                data: Arc::new(b),
                axis,
            },
        ];
        save(&path, &p, &cancel)?;
        assert_eq!(image::image_dimensions(&path)?, (1760, 1900));
        let exported = image::open(&path)?.into_rgba8();
        for x in 0..300 {
            assert_eq!(
                exported.get_pixel(1422 + x, 910).0,
                axis.scale.palette.ramp(x as f32 / 299.)
            );
        }
        assert!(save(&path, &p, &cancel).is_err());
        Ok(())
    }
}
