//! Conservative ID3v2.3/4 splicing. Untouched frames, padding (when space
//! permits), MPEG headers, audio and trailing tags are carried through verbatim.
//! Unsupported flags are deliberately rejected before publishing the copy.
use crate::{
    edit::Patch,
    media::{Tags, Track, value},
    tools::Cancel,
};
use anyhow::{Context, Result, bail, ensure};
use lofty::{id3::v1::GENRES, tag::TagType};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const FIELDS: &[(&str, &str)] = &[
    ("TIT2", "TITLE"),
    ("TPE1", "ARTIST"),
    ("TPE2", "ALBUMARTIST"),
    ("TALB", "ALBUM"),
    ("TPE3", "CONDUCTOR"),
    ("TPE4", "REMIXER"),
    ("TCOM", "COMPOSER"),
    ("TCON", "GENRE"),
    ("TCOP", "COPYRIGHT"),
    ("TCMP", "COMPILATION"),
    ("TBPM", "BPM"),
    ("TSRC", "ISRC"),
    ("TPUB", "PUBLISHER"),
    ("TENC", "ENCODEDBY"),
    ("TSSE", "ENCODING"),
    ("TMED", "MEDIA"),
    ("TSOA", "ALBUMSORT"),
    ("TSO2", "ALBUMARTISTSORT"),
    ("TSOT", "TITLESORT"),
    ("TSOP", "ARTISTSORT"),
    ("TIT3", "SUBTITLE"),
    ("TDRC", "DATE"),
    ("TDOR", "ORIGINALDATE"),
    ("TDRL", "RELEASEDATE"),
    ("TMOO", "MOOD"),
];
/// The general reader names and decodes these. Edits have to replace the frame,
/// because a custom field beside it would leave the old value for other programs.
const OTHERS: &[&str] = &[
    "TSST", "TIT1", "GRP1", "TOAL", "TOPE", "TOLY", "TSOC", "TEXT", "TRSN", "TRSO", "MVNM", "TOWN",
    "TDTG", "TLEN", "TOFN", "TDEN", "WOAF", "WOAS", "WCOM", "WCOP", "WOAR", "WORS", "WPAY", "WPUB",
    "TKEY", "TDES", "TCAT", "WFED", "TGID", "TKWD", "TLAN", "USLT", "UFID",
];
/// Credits stored together as pairs of role and name in TIPL, or IPLS in ID3v2.3.
const ROLES: &[(&str, &str)] = &[
    ("producer", "PRODUCER"),
    ("arranger", "ARRANGER"),
    ("engineer", "ENGINEER"),
    ("DJ-mix", "DJMIXER"),
    ("mix", "MIXER"),
];
const RECORDING_ID: &[u8] = b"http://musicbrainz.org\0";

fn standard(key: &str) -> Option<&'static str> {
    let other = |id: &&&str| super::reader_key(TagType::Id3v2, id).as_deref() == Some(key);
    FIELDS
        .iter()
        .find(|f| f.1 == key)
        .map(|f| f.0)
        .or_else(|| OTHERS.iter().find(other).copied())
}
fn number(bytes: &[u8]) -> Result<usize> {
    ensure!(
        bytes.len() == 4 && bytes.iter().all(|b| *b < 128),
        "Invalid ID3 size"
    );
    Ok(bytes.iter().fold(0usize, |acc, &v| acc * 128 + v as usize))
}
fn encoded(n: usize) -> Result<[u8; 4]> {
    ensure!(n < 1 << 28, "ID3 data too large");
    Ok([
        ((n >> 21) & 127) as u8,
        ((n >> 14) & 127) as u8,
        ((n >> 7) & 127) as u8,
        (n & 127) as u8,
    ])
}
struct Header {
    version: u8,
    size: usize,
}
impl Header {
    fn read(file: &mut File) -> Result<Option<Self>> {
        let mut bytes = [0; 10];
        file.read_exact(&mut bytes)?;
        if &bytes[..3] != b"ID3" {
            file.rewind()?;
            return Ok(None);
        }
        ensure!(
            matches!(bytes[3], 3 | 4) && bytes[4] == 0 && bytes[5] == 0,
            "Extended, flagged or older ID3 tags are read-only"
        );
        let size = number(&bytes[6..])?;
        ensure!(
            size <= 96 * 1024 * 1024 && size as u64 + 10 < file.metadata()?.len(),
            "Invalid ID3 tag length"
        );
        Ok(Some(Self {
            version: bytes[3],
            size,
        }))
    }
    fn visit(
        &self,
        f: &mut File,
        all: bool,
        mut visit: impl FnMut(&str, [u8; 10], &[u8]) -> Result<()>,
    ) -> Result<()> {
        let mut remaining = self.size;
        let mut count = 0;
        while remaining >= 10 {
            let mut raw = [0; 10];
            f.read_exact(&mut raw)?;
            remaining -= 10;
            if raw[0] == 0 {
                ensure!(raw == [0; 10], "Malformed ID3 padding");
                break;
            }
            ensure!(
                raw[..4]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()),
                "Unsupported ID3 frame name"
            );
            let id = std::str::from_utf8(&raw[..4])?;
            let n = if self.version == 4 {
                number(&raw[4..8])?
            } else {
                u32::from_be_bytes(raw[4..8].try_into()?) as usize
            };
            count += 1;
            ensure!(
                n > 0 && n <= remaining && count <= 65536,
                "Malformed ID3 frame"
            );
            remaining -= n;
            if all || id.starts_with('T') || id == "COMM" {
                let mut bytes = vec![0; n];
                f.read_exact(&mut bytes)?;
                visit(id, raw, &bytes)?;
            } else {
                f.seek(SeekFrom::Current(n as i64))?;
            }
        }
        if remaining > 0 {
            if all {
                let mut padding = vec![0; remaining];
                f.read_exact(&mut padding)?;
                ensure!(padding.iter().all(|b| *b == 0), "Nonempty ID3 padding");
            } else {
                f.seek(SeekFrom::Current(remaining as i64))?;
            }
        }
        Ok(())
    }
}
fn decode(encoding: u8, bytes: &[u8]) -> Result<String> {
    Ok(match encoding {
        0 => bytes.iter().copied().map(char::from).collect(),
        1 | 2 => {
            let little = encoding == 1 && bytes.starts_with(&[255, 254]);
            let (words, extra) = bytes.as_chunks::<2>();
            ensure!(extra.is_empty(), "Truncated UTF-16 text");
            let chars = words.iter().map(|b| {
                if little {
                    u16::from_le_bytes(*b)
                } else {
                    u16::from_be_bytes(*b)
                }
            });
            char::decode_utf16(chars)
                .collect::<std::result::Result<String, _>>()?
                .replace('\u{feff}', "")
        }
        3 => std::str::from_utf8(bytes)?.to_owned(),
        _ => bail!("Unknown ID3 text encoding"),
    })
}
/// Older tags name a genre by its number, as 17 or (17), with optional text
/// after it. Two opening parentheses stand for a literal one.
fn genre(value: &str, names: &mut Vec<String>) {
    let named = |code: &str| match code {
        "RX" => Some("Remix"),
        "CR" => Some("Cover"),
        _ if code.bytes().all(|b| b.is_ascii_digit()) => {
            GENRES.get(code.parse::<usize>().ok()?).copied()
        }
        _ => None,
    };
    let mut add = |name: &str| {
        if !names.iter().any(|n| n == name) {
            names.push(name.to_owned());
        }
    };
    let mut rest = value;
    while let Some((code, after)) = rest.strip_prefix('(').and_then(|s| s.split_once(')')) {
        let Some(name) = named(code) else { break };
        add(name);
        rest = after;
    }
    if rest.starts_with("((") {
        rest = &rest[1..];
    }
    if !rest.is_empty() || value.is_empty() {
        add(named(rest).unwrap_or(rest));
    }
}
pub(super) fn genres(values: &[String]) -> Vec<String> {
    let mut names = Vec::new();
    for value in values {
        genre(value, &mut names);
    }
    names
}
fn text(id: &str, data: &[u8]) -> Result<Option<(String, Vec<String>)>> {
    if !id.starts_with('T') && id != "COMM" {
        return Ok(None);
    }
    let start = if id == "COMM" { 4 } else { 1 };
    let text = decode(data[0], data.get(start..).context("Truncated ID3 text")?)?;
    let (key, values) = if id == "TXXX" || id == "COMM" {
        let (desc, v) = text.split_once('\0').context("Missing ID3 description")?;
        if id == "COMM" {
            if !desc.is_empty() {
                return Ok(None);
            }
            ("COMMENT".into(), v)
        } else {
            (super::custom_key(TagType::Id3v2, desc), v)
        }
    } else {
        let key = match id {
            "TRCK" => "TRACKNUMBER",
            "TPOS" => "DISCNUMBER",
            "TYER" => "DATE",
            "TORY" => "ORIGINALDATE",
            _ => {
                if let Some((_, k)) = FIELDS.iter().find(|f| f.0 == id) {
                    *k
                } else {
                    return Ok(None);
                }
            }
        };
        (key.to_owned(), text.as_str())
    };
    let mut values: Vec<_> = values
        .trim_end_matches('\0')
        .split('\0')
        .map(str::to_owned)
        .collect();
    if id == "TCON" {
        values = genres(&values);
    }
    Ok(Some((key, values)))
}

pub(crate) fn fields(path: &Path, tags: &mut Tags) -> Result<u8> {
    let mut f = File::open(path)?;
    let h = Header::read(&mut f)?.context("No ID3v2")?;
    let mut values = Tags::new();
    h.visit(&mut f, false, |id, raw, data| {
        if raw[9] != 0 {
            return Ok(());
        }
        if let Some((k, v)) = text(id, data)? {
            if matches!(id, "TPOS" | "TRCK") {
                let pair = v[0].split_once('/');
                let n = pair.map_or(v[0].as_str(), |v| v.0);
                if let Some((_, total)) = pair {
                    values.insert(
                        if id == "TPOS" {
                            "DISCTOTAL"
                        } else {
                            "TRACKTOTAL"
                        }
                        .into(),
                        vec![total.into()],
                    );
                }
                values.insert(k, vec![n.into()]);
            } else if !k.is_empty() {
                values.entry(k).or_default().extend(v);
            }
        }
        Ok(())
    })?;
    if h.version == 3
        && tags
            .get("DATE")
            .is_some_and(|v| v.first().is_some_and(|s| s.len() > 4))
    {
        values.remove("DATE");
    }
    tags.extend(values);
    Ok(h.version)
}

fn utf(bytes: &mut Vec<u8>, s: &str, version: u8) {
    if version == 3 {
        bytes.extend([255, 254]);
        for word in s.encode_utf16() {
            bytes.extend(word.to_le_bytes());
        }
    } else {
        bytes.extend(s.as_bytes());
    }
}
fn frame(out: &mut Vec<u8>, version: u8, id: &str, bytes: &[u8]) -> Result<()> {
    out.extend(id.as_bytes());
    out.extend(if version == 3 {
        u32::try_from(bytes.len())?.to_be_bytes()
    } else {
        encoded(bytes.len())?
    });
    out.extend([0, 0]);
    out.extend(bytes);
    Ok(())
}
/// The language and description of a replaced lyrics frame.
type Lyrics = ([u8; 3], String);

fn text_frame(
    out: &mut Vec<u8>,
    version: u8,
    key: &str,
    v: &[String],
    lyrics: Option<&Lyrics>,
) -> Result<()> {
    if v.is_empty() {
        return Ok(());
    }
    ensure!(
        version == 4 || v.len() == 1,
        "Repeated {key} values require ID3v2.4"
    );
    if key == "BPM" {
        ensure!(
            v[0].parse::<u16>().is_ok(),
            "ID3 tempo needs a whole number"
        );
    }
    let id = match key {
        "TRACKNUMBER" => "TRCK",
        "DISCNUMBER" => "TPOS",
        "COMMENT" => "COMM",
        "DATE" | "ORIGINALDATE" if version == 3 => {
            ensure!(v[0].len() == 4, "Use a four-digit year for ID3v2.3");
            if key == "DATE" { "TYER" } else { "TORY" }
        }
        _ => standard(key).unwrap_or("TXXX"),
    };
    if id.starts_with('W') || id == "UFID" {
        ensure!(v.len() == 1, "{key} takes one value in an MP3");
        ensure!(
            v[0].is_ascii() && (id != "UFID" || v[0].len() <= 64),
            "{key} needs plain characters in an MP3"
        );
        let owner = if id == "UFID" { RECORDING_ID } else { b"" };
        return frame(out, version, id, &[owner, v[0].as_bytes()].concat());
    }
    let mut data = vec![if version == 3 { 1 } else { 3 }];
    if matches!(id, "COMM" | "USLT" | "TXXX") {
        if id == "TXXX" {
            utf(&mut data, super::custom_name(TagType::Id3v2, key), version);
        } else {
            let (language, description) = lyrics
                .filter(|_| id == "USLT")
                .map_or((b"eng", ""), |(l, d)| (l, d.as_str()));
            data.extend(language);
            utf(&mut data, description, version);
        }
        data.push(0);
        if version == 3 {
            data.push(0);
        }
    }
    utf(&mut data, &v.join("\0"), version);
    frame(out, version, id, &data)
}

/// Replace the changed roles in a list of people. Other roles keep their place.
fn people(
    out: &mut Vec<u8>,
    version: u8,
    id: &str,
    data: &[u8],
    new: &Tags,
    placed: &mut BTreeSet<String>,
) -> Result<()> {
    let text = decode(data[0], &data[1..])?;
    let entries: Vec<_> = text.trim_end_matches('\0').split('\0').collect();
    let mut pairs = Vec::new();
    for pair in entries.chunks(2) {
        let role = ROLES.iter().find(|r| r.0 == pair[0]);
        if !role.is_some_and(|r| new.contains_key(r.1)) {
            pairs.push((pair[0], pair.get(1).copied().unwrap_or_default()));
        }
    }
    for (role, key) in ROLES {
        if let Some(names) = new.get(*key)
            && placed.insert((*key).into())
        {
            pairs.extend(names.iter().map(|name| (*role, name.as_str())));
        }
    }
    if pairs.is_empty() {
        return Ok(());
    }
    let mut data = vec![if version == 3 { 1 } else { 3 }];
    for value in pairs.iter().flat_map(|(role, name)| [role, name]) {
        utf(&mut data, value, version);
        data.push(0);
        if version == 3 {
            data.push(0);
        }
    }
    frame(out, version, id, &data)
}

pub(super) fn write(
    input: &mut File,
    output: &mut File,
    t: &Track,
    patch: &Patch,
    cancel: &Cancel,
) -> Result<()> {
    write_header(input, output, t, patch, cancel)?;
    super::copy(input, output, cancel)
}

pub(super) fn write_header(
    input: &mut File,
    output: &mut impl Write,
    t: &Track,
    patch: &Patch,
    cancel: &Cancel,
) -> Result<()> {
    let header = Header::read(input)?;
    let version = header.as_ref().map_or(4, |h| h.version);
    let mut new = patch.fields.clone();
    let effective = patch.tags(&t.tags);
    for (number, total) in [("TRACKNUMBER", "TRACKTOTAL"), ("DISCNUMBER", "DISCTOTAL")] {
        if new.contains_key(number) || new.contains_key(total) {
            let mut n = value(&effective, number).to_owned();
            let count = value(&effective, total);
            if !count.is_empty() {
                ensure!(!n.is_empty(), "Set {number} as well as {total} for ID3");
                n.push('/');
                n.push_str(count);
            }
            new.insert(number.into(), if n.is_empty() { vec![] } else { vec![n] });
            new.remove(total);
        }
    }
    let mut out = Vec::new();
    let mut removed_comments = 0;
    let mut lyrics: Option<Lyrics> = None;
    // Fields that went back into a frame shared with others.
    let mut placed = BTreeSet::new();
    if let Some(h) = &header {
        h.visit(input, true, |id, raw, data| {
            cancel.check()?;

            let relevant =
                id.starts_with('T') || id == "COMM" || id == "APIC" && !patch.art.is_empty();
            if relevant {
                ensure!(
                    raw[9] == 0,
                    "Compressed or flagged ID3 frame {id} is read-only"
                );
            }
            let remove = if id == "APIC" && !patch.art.is_empty() {
                let pos = data[1..]
                    .iter()
                    .position(|b| *b == 0)
                    .context("Malformed APIC MIME")?
                    + 2;
                patch
                    .art
                    .contains_key(data.get(pos).context("Missing APIC type")?)
            } else if matches!(id, "TDAT" | "TIME") && new.contains_key("DATE") {
                true
            } else if matches!(id, "TIPL" | "IPLS")
                && ROLES.iter().any(|(_, key)| new.contains_key(*key))
            {
                ensure!(raw[9] == 0, "Compressed or flagged {id} is read-only");
                people(&mut out, version, id, data, &new, &mut placed)?;
                true
            } else if id == "MVIN"
                && ["MOVEMENT", "MOVEMENTTOTAL"]
                    .iter()
                    .any(|k| new.contains_key(*k))
            {
                let number = value(&effective, "MOVEMENT");
                let total = value(&effective, "MOVEMENTTOTAL");
                ensure!(
                    total.is_empty() || !number.is_empty(),
                    "Set MOVEMENT as well as MOVEMENTTOTAL for ID3"
                );
                if !number.is_empty() && placed.insert("MOVEMENT".into()) {
                    let pair = if total.is_empty() {
                        number.to_owned()
                    } else {
                        format!("{number}/{total}")
                    };
                    let mut data = vec![if version == 3 { 1 } else { 3 }];
                    utf(&mut data, &pair, version);
                    frame(&mut out, version, id, &data)?;
                }
                placed.extend(["MOVEMENT".into(), "MOVEMENTTOTAL".into()]);
                true
            } else if let Some((key, _)) = text(id, data)? {
                let target = new.contains_key(&key);
                if target && id == "COMM" {
                    removed_comments += 1;
                    ensure!(
                        removed_comments <= 1,
                        "Several language-specific comments exist"
                    );
                }

                target
            } else if id != "COMM"
                && (id != "UFID" || data.starts_with(RECORDING_ID))
                && let Some(key) = super::reader_key(TagType::Id3v2, id)
                && new.contains_key(&key)
            {
                ensure!(OTHERS.contains(&id), "{key} is read-only in this MP3");
                if id == "USLT" {
                    ensure!(raw[9] == 0, "Compressed or flagged lyrics are read-only");
                    ensure!(lyrics.is_none(), "Several language-specific lyrics exist");
                    let text = decode(data[0], data.get(4..).context("Truncated lyrics")?)?;
                    let (description, _) = text
                        .split_once('\0')
                        .context("Missing lyrics description")?;
                    lyrics = Some((data[1..4].try_into()?, description.to_owned()));
                }
                true
            } else {
                false
            };
            if remove {
                ensure!(raw[8] == 0, "Protected ID3 frame {id} is read-only");
            } else {
                out.extend(raw);
                out.extend(data);
            }
            Ok(())
        })?;
    }
    for (k, v) in new.iter().filter(|(k, _)| !placed.contains(*k)) {
        text_frame(&mut out, version, k, v, lyrics.as_ref())?;
    }
    for pic in patch.art.values().flatten() {
        let mut bytes = vec![if version == 3 { 1 } else { 3 }];
        bytes.extend(pic.mime.as_bytes());
        bytes.extend([0, pic.kind]);
        utf(&mut bytes, &pic.description, version);
        bytes.push(0);
        if version == 3 {
            bytes.push(0);
        }
        bytes.extend(&*pic.data);
        frame(&mut out, version, "APIC", &bytes)?;
    }
    ensure!(out.len() <= 96 * 1024 * 1024, "ID3 metadata exceeds 96 MiB");
    let prior = header.map_or(0, |h| h.size);
    let size = if out.len() <= prior {
        prior
    } else {
        out.len() + 1024
    };
    out.resize(size, 0);
    output.write_all(b"ID3")?;
    output.write_all(&[version, 0, 0])?;
    output.write_all(&encoded(size)?)?;
    output.write_all(&out)?;
    Ok(())
}
