//! Embedded image discovery and bounded thumbnail decoding.
use anyhow::{Context, Result, ensure};
use image::ImageReader;
use lofty::{file::TaggedFileExt, probe::Probe};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

pub const MAX_PICTURE_BYTES: usize = 32 * 1024 * 1024;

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
    pub fn dimensions(&self) -> Result<(u32, u32)> {
        Ok(ImageReader::new(Cursor::new(&self.data[..]))
            .with_guessed_format()?
            .into_dimensions()?)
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
        ensure!((32..=4096).contains(&side), "Choose 32 to 4096 pixels");
        let img = self.decode()?;
        if img.width() <= side && img.height() <= side {
            return Ok(self.clone());
        }
        let small = img.resize(side, side, image::imageops::FilterType::Lanczos3);
        let mut bytes = std::io::Cursor::new(Vec::new());
        if self.mime == "image/png" {
            small.write_to(&mut bytes, image::ImageFormat::Png)?;
        } else {
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 92)
                .encode_image(&small)?;
        }
        ensure!(
            bytes.get_ref().len() <= MAX_PICTURE_BYTES,
            "Resized image exceeds 32 MiB"
        );
        let mut picture = self.clone();
        picture.data = bytes.into_inner().into();
        Ok(picture)
    }
    pub fn export(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        let mut tmp = tempfile::NamedTempFile::new_in(
            path.parent().context("Missing artwork output directory")?,
        )?;
        tmp.write_all(&self.data)?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(path)
            .context("Choose an unused image name")?;
        Ok(())
    }
    fn decode(&self) -> Result<image::DynamicImage> {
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
        reader.limits(limits);
        reader.decode().context("Cannot decode picture")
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
}
