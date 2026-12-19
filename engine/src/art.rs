//! Embedded image discovery and bounded thumbnail decoding.
use anyhow::{Context, Result, ensure};
use image::ImageReader;
use lofty::{file::TaggedFileExt, probe::Probe};
use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

pub const MAX_PICTURE_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug)]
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
    pub fn thumbnail(&self, side: u32) -> Result<Thumbnail> {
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
        let image = reader.decode().context("Cannot decode picture")?;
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
                kind: p.pic_type().as_u8(),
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
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples");
        for name in ["01.flac", "03.m4a", "04.mp3"] {
            let pics = embedded(&dir.join(name)).unwrap();
            assert_eq!(pics.len(), 1, "{name}");
            let t = pics[0].thumbnail(96).unwrap();
            assert_eq!(t.w, 96);
            assert_eq!(t.height, 640);
        }
        assert!(Picture::from_file(&dir.join("01.flac"), 3).is_err());
    }
}
