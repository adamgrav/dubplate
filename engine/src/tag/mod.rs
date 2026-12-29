//! Format-specific edits on a private staging file. Public callers can only
//! obtain the completed copy after payload, tag and image verification.
mod comments;
mod flac;
mod id3;
mod mp4;
mod ogg;
pub(crate) use id3::fields as id3_fields;
pub(crate) use mp4::fields as mp4_fields;

use crate::{
    art,
    edit::{self, Patch},
    media::{self, Tags, Track},
    tools::{self, Cancel},
};
use anyhow::{Context, Result, bail, ensure};
use lofty::tag::{ItemKey, TagType};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;
use tempfile::NamedTempFile;

/// The field that the general reader shows for a standard frame or atom.
fn reader_key(ty: TagType, id: &str) -> Option<String> {
    ItemKey::from_key(ty, id).map(media::key)
}
const FREEFORM: &str = "----:com.apple.iTunes:";
/// ID3 and MPEG-4 spell some custom names differently from Vorbis comments,
/// such as "MusicBrainz Album Id". Show each under one name and write it back
/// in the form that other programs look for.
fn custom_key(ty: TagType, name: &str) -> String {
    let id = if ty == TagType::Mp4Ilst {
        format!("{FREEFORM}{name}")
    } else {
        name.to_owned()
    };
    ItemKey::from_key(ty, &id)
        .filter(|k| {
            name.contains(' ') && k.map_key(ty).is_some_and(|s| s.eq_ignore_ascii_case(&id))
        })
        .map_or_else(|| name.to_ascii_uppercase(), media::key)
}
fn custom_name(ty: TagType, key: &str) -> &str {
    ItemKey::from_key(TagType::VorbisComments, key)
        .and_then(|k| k.map_key(ty))
        .map(|name| name.strip_prefix(FREEFORM).unwrap_or(name))
        .filter(|name| name.contains(' '))
        .unwrap_or(key)
}

pub(crate) fn native_fields(path: &Path) -> Result<Tags> {
    match media::demuxer(path) {
        Some("flac") => flac::fields(path),
        Some("ogg") => ogg::fields(path),
        _ => bail!("No native comment block"),
    }
}

pub(crate) fn copy(mut input: impl Read, mut output: impl Write, cancel: &Cancel) -> Result<()> {
    let mut buffer = vec![0; 256 * 1024];
    loop {
        cancel.check()?;
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        output.write_all(&buffer[..n])?;
    }
    Ok(())
}

/// Hash only the ordered encoded audio packets, with no tag bytes, headers or
/// embedded images. A format-aware reader also checks unrelated container data.
pub fn payload(path: &Path, cancel: &Cancel) -> Result<blake3::Hash> {
    packet_hash(path, false, cancel)
}

/// Compare the AAC access units, excluding ADTS framing that M4A cannot carry.
pub(crate) fn adts_payload(path: &Path, cancel: &Cancel) -> Result<blake3::Hash> {
    packet_hash(path, true, cancel)
}

fn packet_hash(path: &Path, adts: bool, cancel: &Cancel) -> Result<blake3::Hash> {
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, path)?;
    cmd.args(["-map", "0:a:0", "-c:a", "copy"]);
    if adts {
        cmd.args(["-bsf:a", "aac_adtstoasc"]);
    }
    cmd.args(["-f", "data", "pipe:1"]);
    tools::stream(&mut cmd, cancel, Duration::from_secs(3600), |mut input| {
        let mut h = blake3::Hasher::new();
        let mut data = vec![0; 128 * 1024];
        let mut total = 0u64;
        loop {
            cancel.check()?;
            let n = input.read(&mut data)?;
            if n == 0 {
                break;
            }
            h.update(&data[..n]);
            total += n as u64;
        }
        ensure!(total > 0, "No encoded audio packets");
        Ok(h.finalize())
    })
}

pub fn supported(track: &Track) -> bool {
    track.read_only_reason.is_none()
        && matches!(
            (media::demuxer(&track.path), track.codec.as_str()),
            (Some("flac"), "FLAC")
                | (Some("ogg"), "Vorbis" | "Opus")
                | (Some("mp3"), "MP3")
                | (Some("mov"), "AAC" | "ALAC")
        )
}
pub fn validate(track: &Track, changes: &Patch) -> Result<()> {
    let rules = edit::FieldRules::for_tracks([track]);
    for (k, v) in &changes.fields {
        rules.check(k, v)?;
    }
    rules.check_numbering(&track.tags, &changes.fields)?;
    if let Some(name) = &changes.name {
        edit::check_relative(name)?;
        ensure!(
            name.extension() == track.path.extension(),
            "Cannot change the extension when tagging"
        );
    }
    if changes.fields.is_empty() && changes.art.is_empty() {
        return Ok(());
    }
    if let Some(reason) = &track.read_only_reason {
        bail!("Metadata is read-only. {reason}");
    }
    ensure!(
        supported(track),
        "{} is inspection-only. Choose conversion for a new file.",
        track.codec
    );
    for (&kind, pic) in &changes.art {
        if let Some(reason) = rules.artwork_restriction(kind) {
            bail!(reason);
        }
        if let Some(p) = pic {
            ensure!(
                kind == p.kind && p.data.len() <= art::MAX_PICTURE_BYTES,
                "Invalid artwork"
            );
            ensure!(
                matches!(p.mime.as_str(), "image/jpeg" | "image/png"),
                "Choose JPEG or PNG artwork"
            );
        }
    }
    Ok(())
}

/// Render the proposed metadata without creating output, so a restriction
/// on a later track is visible before saving the first one. Payload and
/// container integrity are checked again on the actual staged copies.
pub(crate) fn preflight(track: &Track, changes: &Patch, cancel: &Cancel) -> Result<()> {
    validate(track, changes)?;
    if changes.fields.is_empty() && changes.art.is_empty() {
        return Ok(());
    }
    let mut sink = std::io::sink();
    match media::demuxer(&track.path) {
        Some("flac") => {
            flac::write_header(&mut File::open(&track.path)?, &mut sink, changes, cancel)
        }
        Some("mp3") => id3::write_header(
            &mut File::open(&track.path)?,
            &mut sink,
            track,
            changes,
            cancel,
        ),
        Some("mov") => mp4::preflight(track, changes),
        Some("ogg") => ogg::preflight(&track.path, changes),
        _ => bail!("No safe writer for this audio format"),
    }
}

pub fn temporary(directory: &Path, extension: &str) -> Result<NamedTempFile> {
    ensure!(
        !extension.is_empty() && extension.bytes().all(|b| b.is_ascii_alphanumeric()),
        "Invalid file extension"
    );
    #[cfg(target_os = "linux")]
    crate::save::storage::local(directory, false)?;
    Ok(tempfile::Builder::new()
        .prefix(".dubplate-")
        .suffix(&format!(".{extension}"))
        .tempfile_in(directory)?)
}

pub fn prepare(
    track: &Track,
    changes: &Patch,
    directory: &Path,
    cancel: &Cancel,
) -> Result<NamedTempFile> {
    let mut tmp = temporary(directory, &media::extension(&track.path))?;
    prepare_into(track, changes, &mut tmp, cancel)?;
    Ok(tmp)
}
pub(crate) fn prepare_into(
    track: &Track,
    changes: &Patch,
    tmp: &mut NamedTempFile,
    cancel: &Cancel,
) -> Result<()> {
    cancel.check()?;
    track.stamp.check(&track.path)?;
    validate(track, changes)?;
    if changes.fields.is_empty() && changes.art.is_empty() {
        exact_copy(&track.path, tmp, cancel)?;
    } else {
        let mut input = File::open(&track.path)?;
        let output = tmp.as_file_mut();
        match media::demuxer(&track.path) {
            Some("flac") => flac::write(&mut input, output, changes, cancel)?,
            Some("mp3") => id3::write(&mut input, output, track, changes, cancel)?,
            Some("mov") => mp4::write(&mut input, output, track, changes, cancel)?,
            Some("ogg") => ogg::write(&mut input, output, changes, cancel)?,
            _ => bail!("No safe writer for this audio format"),
        }
        tmp.as_file_mut().flush()?;
        tmp.as_file().sync_all()?;
        verify(track, changes, tmp.path(), cancel)?;
    }
    track.stamp.check(&track.path)?;
    Ok(())
}

// Plain copies, renames and backup extraction must match every byte, including
// container headers, unsupported tags and any non-audio streams.
pub(crate) fn exact_copy(source: &Path, tmp: &mut NamedTempFile, cancel: &Cancel) -> Result<()> {
    copy(File::open(source)?, tmp.as_file_mut(), cancel)?;
    tmp.as_file_mut().flush()?;
    tmp.as_file().sync_all()?;
    let digest = |path: &Path| -> Result<_> {
        let mut h = blake3::Hasher::new();
        copy(File::open(path)?, &mut h, cancel)?;
        Ok(h.finalize())
    };
    ensure!(
        digest(source)? == digest(tmp.path())?,
        "Copy does not match the source"
    );
    Ok(())
}
fn verify(t: &Track, changes: &Patch, path: &Path, cancel: &Cancel) -> Result<()> {
    let probe = media::probe(&t.path, cancel)?;
    let check = media::probe(path, cancel)?;
    ensure!(
        probe.streams.len() == 1 && check.streams.len() == 1,
        "Multiple audio streams are read-only"
    );
    ensure!(
        probe.audio().codec_name == check.audio().codec_name
            && probe.rate() == check.rate()
            && probe.audio().channels == check.audio().channels
            && probe.audio().channel_layout == check.audio().channel_layout
            && probe.depth() == check.depth(),
        "Audio format changed"
    );
    ensure!(
        payload(&t.path, cancel)? == payload(path, cancel)?,
        "Encoded audio payload changed"
    );
    let reread = media::read(path, cancel).context("Cannot reopen the staged copy")?;
    let mut expected = changes.tags(&t.tags);
    if media::demuxer(&t.path) == Some("mov") {
        for k in [
            "TRACKNUMBER",
            "TRACKTOTAL",
            "DISCNUMBER",
            "DISCTOTAL",
            "BPM",
        ] {
            if let Some(v) = expected.get_mut(k).and_then(|v| v.first_mut())
                && let Ok(n) = v.parse::<u16>()
            {
                *v = n.to_string();
            }
        }
    }
    // A typed "(17)" is a genre number to every reader.
    if media::demuxer(&t.path) == Some("mp3")
        && changes.fields.contains_key("GENRE")
        && let Some(v) = expected.get_mut("GENRE")
    {
        *v = id3::genres(v);
    }
    if expected != reread.tags {
        for k in expected.keys().chain(reread.tags.keys()) {
            ensure!(
                expected.get(k) == reread.tags.get(k),
                "Could not preserve field {k}"
            );
        }
    }
    let mut expected = changes.pictures(&art::embedded(&t.path)?);
    let mut images = art::embedded(path)?;
    expected.sort_by_key(|p| p.kind);
    images.sort_by_key(|p| p.kind);
    ensure!(expected == images, "Could not verify embedded artwork");
    cancel.check()
}
