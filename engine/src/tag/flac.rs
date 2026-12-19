use super::comments::{Comments, picture, picture_kind};
use crate::{edit::Patch, media::Tags, tools::Cancel};
use anyhow::{Result, ensure};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

fn magic(input: &mut File) -> Result<()> {
    let mut m = [0; 4];
    input.read_exact(&mut m)?;
    ensure!(
        &m == b"fLaC",
        "Only native FLAC files without prefix tags are writable"
    );
    Ok(())
}
fn header(input: &mut File) -> Result<(bool, u8, usize)> {
    let mut buf = [0; 4];
    input.read_exact(&mut buf)?;
    let kind = buf[0] & 127;
    let last = buf[0] & 128 != 0;
    buf[0] = 0;
    Ok((last, kind, u32::from_be_bytes(buf) as usize))
}
pub(super) fn fields(path: &Path) -> Result<Tags> {
    let mut input = File::open(path)?;
    magic(&mut input)?;
    for _ in 0..4096 {
        let (last, kind, n) = header(&mut input)?;
        if kind == 4 {
            let mut data = vec![0; n];
            input.read_exact(&mut data)?;
            return Ok(Comments::parse(&data)?.tags());
        }
        if last {
            return Ok(Tags::new());
        }
        input.seek(SeekFrom::Current(n as i64))?;
    }
    anyhow::bail!("Too many FLAC blocks")
}

pub(super) fn write(
    input: &mut File,
    output: &mut File,
    patch: &Patch,
    cancel: &Cancel,
) -> Result<()> {
    write_header(input, output, patch, cancel)?;
    super::copy(input, output, cancel)
}

pub(super) fn write_header(
    input: &mut File,
    output: &mut impl Write,
    patch: &Patch,
    cancel: &Cancel,
) -> Result<()> {
    magic(input)?;
    let mut blocks = Vec::new();
    let mut seen = false;
    let mut total = 0;
    loop {
        cancel.check()?;
        let (last, kind, len) = header(input)?;
        ensure!(
            kind != 127
                && (if blocks.is_empty() {
                    kind == 0 && len == 34
                } else {
                    kind != 0
                }),
            "Unexpected FLAC block order"
        );
        total += len;
        ensure!(
            total <= 128 * 1024 * 1024 && blocks.len() < 4096,
            "Oversized FLAC metadata"
        );
        let mut data = vec![0; len];
        input.read_exact(&mut data)?;
        if kind == 4 {
            ensure!(!seen, "More than one Vorbis comment block");
            seen = true;
            data = Comments::parse(&data)?.patch(patch, false)?;
        }
        let removed =
            kind == 6 && !patch.art.is_empty() && patch.art.contains_key(&picture_kind(&data)?);
        if !removed {
            blocks.push((kind, data));
        }
        if last {
            break;
        }
    }
    if !seen && !patch.fields.is_empty() {
        blocks.push((4, Comments::fresh().patch(patch, false)?));
    }
    for pic in patch.art.values().flatten() {
        blocks.push((6, picture(pic)?));
    }
    let n = blocks.len();
    output.write_all(b"fLaC")?;
    for (i, (kind, data)) in blocks.into_iter().enumerate() {
        ensure!(
            data.len() < 1 << 24,
            "FLAC blocks must be under 16 MiB. Resize the cover first."
        );
        let mut bytes = (data.len() as u32).to_be_bytes();
        bytes[0] = kind | if i + 1 == n { 128 } else { 0 };
        output.write_all(&bytes)?;
        output.write_all(&data)?;
    }
    Ok(())
}
