//! Verbatim Vorbis comments shared by FLAC, Opus and Vorbis. Preserve vendor,
//! field order, unknown keys, duplicates, spelling and trailing framing bytes.
use crate::{art::Picture, edit::Patch, media::Tags};
use anyhow::{Context, Result, ensure};
use data_encoding::BASE64;
use std::io::Cursor;

pub(super) fn canonical(key: &str) -> String {
    match key.to_ascii_uppercase().as_str() {
        "ALBUM ARTIST" => "ALBUMARTIST",
        "TOTALDISCS" => "DISCTOTAL",
        "TOTALTRACKS" => "TRACKTOTAL",
        other => other,
    }
    .into()
}
fn take<'a>(input: &mut &'a [u8], size: usize) -> Result<&'a [u8]> {
    let (a, b) = input
        .split_at_checked(size)
        .context("Truncated Vorbis comment")?;
    *input = b;
    Ok(a)
}
fn size(input: &mut &[u8]) -> Result<usize> {
    Ok(u32::from_le_bytes(take(input, 4)?.try_into()?) as usize)
}
fn string<'a>(input: &mut &'a [u8]) -> Result<&'a str> {
    let n = size(input)?;
    Ok(std::str::from_utf8(take(input, n)?)?)
}
fn put(bytes: &mut Vec<u8>, s: &str) -> Result<()> {
    let n = u32::try_from(s.len())?;
    bytes.extend(n.to_le_bytes());
    bytes.extend(s.as_bytes());
    Ok(())
}

pub(super) struct Comments<'a> {
    vendor: &'a str,
    entries: Vec<(&'a str, &'a str)>,
    trailer: &'a [u8],
}
impl<'a> Comments<'a> {
    pub fn fresh() -> Self {
        Self {
            vendor: "Dubplate",
            entries: Vec::new(),
            trailer: &[],
        }
    }
    pub fn parse(mut input: &'a [u8]) -> Result<Self> {
        let vendor = string(&mut input)?;
        let n = size(&mut input)?;
        ensure!(
            n <= 65536 && n <= input.len() / 4,
            "Too many or truncated Vorbis comments"
        );
        let mut entries = Vec::with_capacity(n);
        for _ in 0..n {
            let entry = string(&mut input)?;
            let (key, value) = entry.split_once('=').context("Invalid Vorbis comment")?;
            entries.push((key, value));
        }
        Ok(Self {
            vendor,
            entries,
            trailer: input,
        })
    }
    pub fn tags(&self) -> Tags {
        let mut tags = Tags::new();
        for &(name, v) in &self.entries {
            let key = canonical(name);
            if !matches!(
                key.as_str(),
                "METADATA_BLOCK_PICTURE" | "COVERART" | "COVERARTMIME"
            ) {
                tags.entry(key).or_default().push(v.into());
            }
        }
        tags
    }
    pub fn patch(&self, changes: &Patch, embedded: bool) -> Result<Vec<u8>> {
        let mut result = Vec::new();
        put(&mut result, self.vendor)?;
        let count_pos = result.len();
        result.extend([0; 4]);
        let mut count = 0u32;
        for &(k, v) in &self.entries {
            let key = canonical(k);
            if changes.fields.contains_key(&key) {
                continue;
            }
            if !changes.art.is_empty() {
                ensure!(
                    !matches!(key.as_str(), "COVERART" | "COVERARTMIME"),
                    "Legacy cover comments must be retained"
                );
                if key == "METADATA_BLOCK_PICTURE" {
                    ensure!(embedded, "Nonstandard artwork in FLAC comment");
                    let raw = BASE64.decode(v.as_bytes())?;
                    if changes.art.contains_key(&picture_kind(&raw)?) {
                        continue;
                    }
                }
            }
            put(&mut result, &format!("{k}={v}"))?;
            count += 1;
        }
        for (k, values) in &changes.fields {
            ensure!(canonical(k) == *k, "Use the canonical tag {}", canonical(k));
            for v in values {
                put(&mut result, &format!("{k}={v}"))?;
                count += 1;
            }
        }
        if embedded {
            for pic in changes.art.values().flatten() {
                put(
                    &mut result,
                    &format!("METADATA_BLOCK_PICTURE={}", BASE64.encode(&picture(pic)?)),
                )?;
                count += 1;
            }
        }
        result[count_pos..count_pos + 4].copy_from_slice(&count.to_le_bytes());
        result.extend(self.trailer);
        ensure!(
            result.len() <= 96 * 1024 * 1024,
            "Metadata exceeds the supported size"
        );
        Ok(result)
    }
}
pub(super) fn picture_kind(data: &[u8]) -> Result<u8> {
    let code = u32::from_be_bytes(data.get(..4).context("Truncated image block")?.try_into()?);
    Ok(u8::try_from(code)?)
}
pub(super) fn picture(p: &Picture) -> Result<Vec<u8>> {
    let mut result = Vec::new();
    result.extend((p.kind as u32).to_be_bytes());
    for text in [&p.mime, &p.description] {
        result.extend(u32::try_from(text.len())?.to_be_bytes());
        result.extend(text.as_bytes());
    }
    let reader = image::ImageReader::new(Cursor::new(&p.data[..])).with_guessed_format()?;
    use image::ImageDecoder;
    let decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    let depth = decoder.color_type().bits_per_pixel() as u32;
    for n in [w, h, depth, 0, u32::try_from(p.data.len())?] {
        result.extend(n.to_be_bytes());
    }
    result.extend(&*p.data);
    Ok(result)
}
