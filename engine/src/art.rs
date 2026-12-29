//! Embedded image discovery and bounded thumbnail decoding.
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageDecoder, ImageReader, metadata::Orientation};
use lofty::{file::TaggedFileExt, probe::Probe};
use std::io::{Cursor, Write};
use std::path::Path;
use std::sync::Arc;

pub const MAX_PICTURE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Original,
    Jpeg,
    Png,
}

/// Edit one picture in memory. Defaults preserve the encoded image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Transform {
    pub format: Format,
    /// Optional maximum in pixels (32–4096). Never enlarges an image.
    pub longest_edge: Option<u32>,
    /// An explicit quality (1–100) requests JPEG recompression even at
    /// original size. Otherwise use 92 only if an encode is necessary.
    pub jpeg_quality: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Picture {
    pub kind: u8,
    pub description: String,
    pub mime: String,
    pub data: Arc<[u8]>,
}

impl Picture {
    pub fn from_file(path: &Path, kind: u8) -> Result<Self> {
        let meta = std::fs::symlink_metadata(path)?;
        ensure!(
            meta.is_file() && meta.len() <= MAX_PICTURE_BYTES as u64,
            "Choose a regular JPEG or PNG up to 32 MiB"
        );
        let bytes = std::fs::read(path)?;
        let mime = image::guess_format(&bytes)?.to_mime_type().to_owned();
        let picture = Self {
            kind,
            description: String::new(),
            mime,
            data: bytes.into(),
        };
        picture.thumbnail(16)?;
        Ok(picture)
    }
    /// Identifies the image itself, whichever file it came from.
    pub fn digest(&self) -> [u8; 32] {
        blake3::hash(&self.data).into()
    }
    /// The size as shown, after any rotation that the image asks for.
    pub fn dimensions(&self) -> Result<(u32, u32)> {
        let mut decoder = ImageReader::new(Cursor::new(&self.data[..]))
            .with_guessed_format()?
            .into_decoder()?;
        let (w, h) = decoder.dimensions();
        Ok(match orientation(&mut decoder) {
            Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH => (h, w),
            _ => (w, h),
        })
    }
    pub fn name(&self) -> &'static str {
        match self.kind {
            3 => "Front",
            4 => "Back",
            5 => "Leaflet",
            6 => "Media",
            8 => "Artist",
            _ => "Other",
        }
    }
    pub fn resized(&self, side: u32) -> Result<Self> {
        self.transform(Transform {
            longest_edge: Some(side),
            ..Default::default()
        })
    }

    /// Identify the encoded bytes even when a container has a stale MIME type.
    pub fn format(&self) -> Result<Format> {
        match image::guess_format(&self.data)? {
            image::ImageFormat::Jpeg => Ok(Format::Jpeg),
            image::ImageFormat::Png => Ok(Format::Png),
            _ => anyhow::bail!("Choose JPEG or PNG artwork"),
        }
    }

    /// Produce the actual bytes to preview and stage in a patch. Re-encoding
    /// bakes in orientation. JPEG composites transparency over white.
    pub fn transform(&self, options: Transform) -> Result<Self> {
        if let Some(side) = options.longest_edge {
            ensure!((32..=4096).contains(&side), "Choose 32 to 4096 pixels");
        }
        let quality = options.jpeg_quality.unwrap_or(92);
        ensure!(
            (1..=100).contains(&quality),
            "Choose JPEG quality from 1 to 100"
        );
        let source = self.format()?;
        let format = match options.format {
            Format::Original => source,
            other => other,
        };
        let jpeg = format == Format::Jpeg;
        let mut picture = self.clone();
        picture.mime = if jpeg { "image/jpeg" } else { "image/png" }.into();
        let mut img = self.decode()?;
        let shrink = options
            .longest_edge
            .filter(|&edge| edge < img.width().max(img.height()));
        if shrink.is_none() && source == format && !(jpeg && options.jpeg_quality.is_some()) {
            return Ok(picture);
        }
        if jpeg && img.color().has_alpha() {
            alpha(&mut img, Alpha::White);
            img = DynamicImage::ImageRgb8(img.into_rgb8());
        }
        if let Some(edge) = shrink {
            // The resampler expects premultiplied samples. Keep invisible
            // colors out of the edges, then return to straight alpha for PNG.
            alpha(&mut img, Alpha::Multiply);
            img = img.resize(edge, edge, image::imageops::FilterType::Lanczos3);
            alpha(&mut img, Alpha::Divide);
        }
        let mut bytes = Encoded(Vec::new());
        if jpeg {
            img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut bytes, quality,
            ))?;
        } else {
            img.write_with_encoder(image::codecs::png::PngEncoder::new(&mut bytes))?;
        }
        picture.data = bytes.0.into();
        Ok(picture)
    }
    pub fn export(&self, path: &Path) -> Result<()> {
        crate::save::storage::write_image(path, |tmp| {
            tmp.write_all(&self.data)?;
            Ok(())
        })
    }
    /// Decode upright. Encoding again drops the note that asks for rotation.
    fn decode(&self) -> Result<DynamicImage> {
        ensure!(
            self.data.len() <= MAX_PICTURE_BYTES,
            "Picture exceeds 32 MiB"
        );
        let mut reader = ImageReader::new(Cursor::new(&self.data[..])).with_guessed_format()?;
        ensure!(
            matches!(
                reader.format(),
                Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)
            ),
            "Preview supports JPEG and PNG"
        );
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(12000);
        limits.max_image_height = Some(12000);
        limits.max_alloc = Some(192 * 1024 * 1024);
        reader.limits(limits.clone());
        let mut decoder = reader.into_decoder().context("Cannot decode picture")?;
        limits.reserve(decoder.total_bytes())?;
        decoder.set_limits(limits)?;
        let orientation = orientation(&mut decoder);
        let mut image = DynamicImage::from_decoder(decoder).context("Cannot decode picture")?;
        image.apply_orientation(orientation);
        Ok(image)
    }
    pub fn thumbnail(&self, side: u32) -> Result<Thumbnail> {
        let image = self.decode()?;
        let (width, height) = (image.width(), image.height());
        let small = image.thumbnail(side, side).into_rgba8();
        let (w, h) = small.dimensions();
        Ok(Thumbnail {
            width,
            height,
            w,
            h,
            rgba: small.into_raw(),
        })
    }
}

struct Encoded(Vec<u8>);
impl Write for Encoded {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > MAX_PICTURE_BYTES - self.0.len() {
            return Err(std::io::Error::other("Encoded picture exceeds 32 MiB"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

enum Alpha {
    White,
    Multiply,
    Divide,
}

fn alpha(image: &mut DynamicImage, mode: Alpha) {
    fn map<T: Copy + Into<u32> + TryFrom<u32>>(
        samples: &mut [T],
        channels: usize,
        max: u32,
        mode: Alpha,
    ) {
        for pixel in samples.chunks_exact_mut(channels) {
            let (a, colors) = pixel.split_last_mut().unwrap();
            let a = (*a).into();
            if a == max {
                continue;
            }
            for c in colors {
                let v = (*c).into();
                let value = match mode {
                    Alpha::White => (v * a + max / 2) / max + (max - a),
                    Alpha::Multiply => (v * a + max / 2) / max,
                    Alpha::Divide if a == 0 => 0,
                    Alpha::Divide => ((v * max + a / 2) / a).min(max),
                };
                *c = T::try_from(value).ok().unwrap();
            }
        }
    }
    match image {
        DynamicImage::ImageLumaA8(i) => map(i.as_mut(), 2, 255, mode),
        DynamicImage::ImageRgba8(i) => map(i.as_mut(), 4, 255, mode),
        DynamicImage::ImageLumaA16(i) => map(i.as_mut(), 2, 65535, mode),
        DynamicImage::ImageRgba16(i) => map(i.as_mut(), 4, 65535, mode),
        _ => {}
    }
}

/// Damaged camera details are no reason to refuse an image.
fn orientation(decoder: &mut impl ImageDecoder) -> Orientation {
    decoder.orientation().unwrap_or(Orientation::NoTransforms)
}

pub struct Thumbnail {
    pub width: u32,
    pub height: u32,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

pub fn embedded(path: &Path) -> Result<Vec<Picture>> {
    let file = Probe::open(path)?
        .options(lofty::config::ParseOptions::new().read_properties(false))
        .guess_file_type()?
        .read()?;
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else {
        return Ok(vec![]);
    };
    let mut total = 0usize;
    tag.pictures()
        .iter()
        .map(|p| {
            total = total.saturating_add(p.data().len());
            ensure!(
                total <= 64 * 1024 * 1024,
                "Embedded artwork exceeds the 64 MiB preview budget"
            );
            Ok(Picture {
                kind: if crate::media::demuxer(path) == Some("mov") {
                    3
                } else {
                    p.pic_type().as_u8()
                },
                description: p.description().unwrap_or("").into(),
                mime: p
                    .mime_type()
                    .map(|m| m.as_str())
                    .unwrap_or("application/octet-stream")
                    .into(),
                data: p.data().into(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_art_and_decoder_limits() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples");
        for name in ["01.flac", "03.m4a", "04.mp3"] {
            let pics = embedded(&dir.join(name)).unwrap();
            assert_eq!(pics.len(), 1, "{name}");
            let t = pics[0].thumbnail(96).unwrap();
            assert_eq!(t.w, 96);
            assert_eq!(t.height, 640);
        }
        assert!(Picture::from_file(&dir.join("01.flac"), 3).is_err());
        let pic = Picture::from_file(&dir.join("cover.jpg"), 4)
            .unwrap()
            .resized(320)
            .unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("export.jpg");
        pic.export(&path).unwrap();
        assert_eq!(image::image_dimensions(&path).unwrap(), (320, 320));
        assert!(pic.export(&path).is_err());
    }
    #[test]
    fn a_rotated_photo_stays_upright_when_resized() {
        // Stored on its side: the red top of the picture is at the left.
        let stored = image::RgbImage::from_fn(200, 100, |x, _| {
            image::Rgb(if x < 100 { [220, 0, 0] } else { [0, 0, 220] })
        });
        let mut data = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 95)
            .encode_image(&stored)
            .unwrap();
        // An EXIF block with one entry, orientation 6: rotate 90 degrees clockwise.
        let mut exif = b"\xff\xe1\0\x22Exif\0\0MM\0\x2a\0\0\0\x08\0\x01".to_vec();
        exif.extend(b"\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0");
        data.splice(2..2, exif);
        let photo = Picture {
            kind: 3,
            description: String::new(),
            mime: "image/jpeg".into(),
            data: data.into(),
        };
        assert_eq!(photo.dimensions().unwrap(), (100, 200));
        let png = photo
            .transform(Transform {
                format: Format::Png,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(png.dimensions().unwrap(), (100, 200));
        assert_eq!(png.mime, "image/png");
        for picture in [photo.clone(), photo.resized(64).unwrap(), png] {
            let shown = picture.thumbnail(64).unwrap();
            assert_eq!((shown.w, shown.h), (32, 64));
            let (top, bottom) = (&shown.rgba[..3], &shown.rgba[shown.rgba.len() - 4..]);
            assert!(top[0] > 180 && top[2] < 60, "{top:?}");
            assert!(bottom[2] > 180 && bottom[0] < 60, "{bottom:?}");
        }
    }

    #[test]
    fn hidden_colors_do_not_bleed_into_a_resized_png() -> Result<()> {
        let rgba = image::RgbaImage::from_fn(128, 64, |x, _| {
            image::Rgba(if x % 2 == 0 {
                [255, 0, 0, 0]
            } else {
                [0, 0, 255, 255]
            })
        });
        let mut data = Cursor::new(Vec::new());
        rgba.write_to(&mut data, image::ImageFormat::Png)?;
        let source = Picture {
            kind: 3,
            description: String::new(),
            mime: "image/png".into(),
            data: data.into_inner().into(),
        };
        let img = source.resized(64)?.decode()?.into_rgba8();
        let [r, _, b, a] = img.get_pixel(30, 10).0;
        assert!(r == 0 && b > 250 && (120..=135).contains(&a));
        Ok(())
    }
}
