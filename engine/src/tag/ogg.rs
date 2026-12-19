//! Only rebuild header packets. Keep the timing, segment boundaries and payload
//! of every audio page intact, adjusting page numbers and checksums as needed.
use super::comments::Comments;
use crate::{edit::Patch, media::Tags, tools::Cancel};
use anyhow::{Result, ensure};
use ogg_pager::{Page, paginate};
use std::fs::File;
use std::io::{BufReader, Read, Seek, Write};
use std::path::Path;

struct Headers {
    serial: u32,
    next: u32,
    packets: Vec<Vec<u8>>,
    offset: usize,
}
fn read_page<R: Read + Seek>(input: &mut R, seq: u32, serial: Option<u32>) -> Result<Page> {
    let mut page = Page::read(input)?;
    ensure!(
        serial.is_none_or(|s| s == page.header().stream_serial),
        "Multiplexed Ogg is read-only"
    );
    ensure!(
        seq == page.header().sequence_number,
        "Ogg page sequence is incomplete"
    );
    let crc = page.header().checksum();
    page.gen_crc();
    ensure!(crc == page.header().checksum(), "Ogg checksum mismatch");
    Ok(page)
}
fn headers(input: &mut BufReader<File>) -> Result<Headers> {
    let mut serial = None;
    let mut packets = Vec::new();
    let mut current = Vec::new();
    let mut count = 2;
    let mut total = 0;
    for seq in 0..16384 {
        let page = read_page(input, seq, serial)?;
        serial = Some(page.header().stream_serial);
        let flags = page.header().header_type_flag();
        ensure!(
            (flags & 2 != 0) == (seq == 0)
                && flags & 4 == 0
                && (flags & 1 == 0) == current.is_empty(),
            "Unexpected Ogg header sequence"
        );
        let bytes = page.as_bytes();
        let segments = &bytes[27..27 + bytes[26] as usize];
        let mut start = 0;
        for (i, &len) in segments.iter().enumerate() {
            let end = start + len as usize;
            total += len as usize;
            ensure!(total <= 96 * 1024 * 1024, "Oversized Ogg headers");
            current.extend(&page.content()[start..end]);
            start = end;
            if len < 255 {
                if packets.is_empty() {
                    ensure!(
                        seq == 0 && i + 1 == segments.len(),
                        "Expected one Ogg identification header"
                    );
                    count = if current.starts_with(b"\x01vorbis") {
                        3
                    } else {
                        ensure!(
                            current.starts_with(b"OpusHead"),
                            "Only Opus and Vorbis may be edited in Ogg"
                        );
                        2
                    };
                }
                packets.push(std::mem::take(&mut current));
                if packets.len() == count {
                    ensure!(
                        i + 1 == segments.len(),
                        "Audio sharing an Ogg header page is read-only"
                    );
                    let offset = if count == 3 {
                        ensure!(
                            packets[1].starts_with(b"\x03vorbis")
                                && packets[2].starts_with(b"\x05vorbis"),
                            "Missing Vorbis setup"
                        );
                        7
                    } else {
                        ensure!(packets[1].starts_with(b"OpusTags"), "Missing Opus comments");
                        8
                    };
                    return Ok(Headers {
                        serial: page.header().stream_serial,
                        next: seq + 1,
                        packets,
                        offset,
                    });
                }
            }
        }
    }
    anyhow::bail!("Incomplete Ogg headers")
}
pub(super) fn fields(path: &Path) -> Result<Tags> {
    let h = headers(&mut BufReader::new(File::open(path)?))?;
    Ok(Comments::parse(&h.packets[1][h.offset..])?.tags())
}
fn patched(input: &mut BufReader<File>, patch: &Patch) -> Result<Headers> {
    let mut h = headers(input)?;
    let tags = Comments::parse(&h.packets[1][h.offset..])?.patch(patch, true)?;
    h.packets[1].truncate(h.offset);
    h.packets[1].extend(tags);
    Ok(h)
}
pub(super) fn preflight(path: &Path, patch: &Patch) -> Result<()> {
    patched(&mut BufReader::new(File::open(path)?), patch).map(drop)
}
pub(super) fn write(
    input: &mut File,
    output: &mut File,
    patch: &Patch,
    cancel: &Cancel,
) -> Result<()> {
    let mut input = BufReader::new(input.try_clone()?);
    let h = patched(&mut input, patch)?;
    let mut seq = 0;
    let mut emit = |mut page: Page| -> Result<()> {
        cancel.check()?;
        page.header_mut().sequence_number = seq;
        seq += 1;
        page.gen_crc();
        output.write_all(&page.as_bytes())?;
        Ok(())
    };
    for (i, packet) in h.packets.iter().enumerate() {
        for page in paginate([packet.as_slice()], h.serial, 0, if i == 0 { 2 } else { 0 })? {
            emit(page)?;
        }
    }
    for old in h.next..u32::MAX {
        cancel.check()?;
        let page = read_page(&mut input, old, Some(h.serial))?;
        let last = page.header().header_type_flag() & 4 != 0;
        emit(page)?;
        if last {
            ensure!(
                input.read(&mut [0])? == 0,
                "Chained Ogg and trailing tags are read-only"
            );
            return Ok(());
        }
    }
    anyhow::bail!("Missing final Ogg page")
}
