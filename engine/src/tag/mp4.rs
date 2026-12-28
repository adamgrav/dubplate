//! Scoped MPEG-4 metadata edits. Leave all media offsets fixed. If a changed
//! movie box is not last, put a same-size free box in its old location and
//! write the new movie box at EOF. Never patch sample tables heuristically.
use crate::{
    edit::Patch,
    media::{Tags, Track, value},
    tools::Cancel,
};
use anyhow::{Context, Result, bail, ensure};
use lofty::tag::TagType;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

type Code = [u8; 4];
const FIELDS: &[(&Code, &str)] = &[
    (b"\xa9nam", "TITLE"),
    (b"\xa9ART", "ARTIST"),
    (b"\xa9alb", "ALBUM"),
    (b"aART", "ALBUMARTIST"),
    (b"\xa9wrt", "COMPOSER"),
    (b"\xa9cmt", "COMMENT"),
    (b"\xa9gen", "GENRE"),
    (b"\xa9day", "DATE"),
    (b"\xa9too", "ENCODER"),
    (b"cprt", "COPYRIGHT"),
    (b"\xa9lyr", "LYRICS"),
    (b"sonm", "TITLESORT"),
    (b"soal", "ALBUMSORT"),
    (b"soar", "ARTISTSORT"),
    (b"soaa", "ALBUMARTISTSORT"),
    (b"soco", "COMPOSERSORT"),
    (b"trkn", "TRACKNUMBER"),
    (b"disk", "DISCNUMBER"),
    (b"cpil", "COMPILATION"),
    (b"tmpo", "BPM"),
];
/// Text atoms that the general reader names and decodes. Edits replace the atom.
const OTHERS: &[&Code] = &[
    b"\xa9grp", b"\xa9wrk", b"\xa9mvn", b"\xa9dir", b"\xa9enc", b"tvsh", b"sosn", b"catg", b"purl",
    b"egid", b"keyw", b"ldes", b"desc", b"xid ",
];
fn reader_key(code: &Code) -> Option<String> {
    let id: String = code.iter().copied().map(char::from).collect();
    super::reader_key(TagType::Mp4Ilst, &id)
}
const MAX: usize = 128 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Atom<'a> {
    kind: Code,
    data: &'a [u8],
    raw: &'a [u8],
}
fn atoms(mut data: &[u8]) -> Result<Vec<Atom<'_>>> {
    let mut list = vec![];
    while !data.is_empty() {
        ensure!(
            list.len() < 65536 && data.len() >= 8,
            "Unexpected MPEG-4 box layout"
        );
        let n = u32::from_be_bytes(data[..4].try_into()?) as usize;
        ensure!(
            (8..=data.len()).contains(&n),
            "Invalid or extended MPEG-4 metadata box"
        );
        list.push(Atom {
            kind: data[4..8].try_into()?,
            data: &data[8..n],
            raw: &data[..n],
        });
        data = &data[n..];
    }
    Ok(list)
}
fn atom(kind: &Code, data: &[u8]) -> Result<Vec<u8>> {
    ensure!(data.len() < MAX, "Oversized MPEG-4 metadata");
    let mut out = Vec::with_capacity(data.len() + 8);
    out.extend(((data.len() + 8) as u32).to_be_bytes());
    out.extend(kind);
    out.extend(data);
    Ok(out)
}
fn data_atom(ty: u32, bytes: &[u8]) -> Result<Vec<u8>> {
    let mut v = ty.to_be_bytes().to_vec();
    v.extend([0; 4]);
    v.extend(bytes);
    atom(b"data", &v)
}
struct Movie {
    start: u64,
    end: u64,
    size: u64,
    data: Vec<u8>,
}
fn movie(file: &mut File) -> Result<Movie> {
    let size = file.metadata()?.len();
    let mut found = None;
    let mut position = 0u64;
    let mut media = 0;
    let mut count = 0;
    while position < size {
        count += 1;
        ensure!(count <= 65536, "Too many MPEG-4 boxes");
        file.seek(SeekFrom::Start(position))?;
        let mut h = [0; 8];
        file.read_exact(&mut h)?;
        let mut len = u32::from_be_bytes(h[..4].try_into()?) as u64;
        let extended = len == 1;
        if extended {
            let mut large = [0; 8];
            file.read_exact(&mut large)?;
            len = u64::from_be_bytes(large);
        }
        ensure!(
            len >= if extended { 16 } else { 8 } && len <= size - position,
            "Invalid or open-ended MPEG-4 box"
        );
        match &h[4..8] {
            b"moov" => {
                ensure!(
                    found.is_none() && !extended && len <= MAX as u64,
                    "Unsupported movie header"
                );
                let mut data = vec![0; len as usize - 8];
                file.read_exact(&mut data)?;
                found = Some(Movie {
                    start: position,
                    end: position + len,
                    size,
                    data,
                });
            }
            b"mdat" => media += 1,
            b"moof" | b"mfra" | b"sidx" => bail!("Fragmented MPEG-4 is read-only"),
            _ => {}
        }
        position += len;
    }
    ensure!(media > 0, "No media data");
    let moov = found.context("Missing MPEG-4 movie header")?;
    let children = atoms(&moov.data)?;
    ensure!(
        !children
            .iter()
            .any(|a| matches!(&a.kind, b"cmov" | b"mvex")),
        "Compressed or fragmented movie header"
    );
    ensure!(
        children.iter().filter(|a| a.kind == *b"trak").count() == 1,
        "Multiple MPEG-4 tracks are read-only"
    );
    Ok(moov)
}

fn field(a: Atom<'_>) -> Result<Option<String>> {
    if &a.kind == b"----" {
        let children = atoms(a.data)?;
        let get = |key: &Code| {
            children
                .iter()
                .find(|x| &x.kind == key)
                .and_then(|x| x.data.get(4..))
        };
        if get(b"mean") == Some(b"com.apple.iTunes")
            && let Some(n) = get(b"name")
        {
            return Ok(Some(super::custom_key(
                TagType::Mp4Ilst,
                std::str::from_utf8(n)?,
            )));
        }
    }
    if &a.kind == b"gnre" {
        return Ok(Some("GENRE".into()));
    }
    Ok(FIELDS
        .iter()
        .find(|(code, _)| **code == a.kind)
        .map(|p| p.1.into()))
}

fn one<'a>(parent: &'a [u8], kind: &Code) -> Result<Option<&'a [u8]>> {
    let entries = atoms(parent)?;
    let mut matching = entries.iter().filter(|a| &a.kind == kind);
    let first = matching.next();
    ensure!(matching.next().is_none(), "Multiple metadata containers");
    Ok(first.map(|a| a.data))
}

pub(crate) fn fields(path: &Path, tags: &mut Tags) -> Result<()> {
    let moov = movie(&mut File::open(path)?)?;
    let Some(udta) = one(&moov.data, b"udta")? else {
        return Ok(());
    };
    let Some(meta) = one(udta, b"meta")? else {
        return Ok(());
    };
    let Some(ilst) = one(meta.get(4..).context("Malformed meta box")?, b"ilst")? else {
        return Ok(());
    };
    let mut values = Tags::new();
    for a in atoms(ilst)? {
        if let Some(key) = field(a)? {
            for data in atoms(a.data)?
                .into_iter()
                .filter(|c| &c.kind == b"data" && c.data.len() >= 8)
            {
                let ty = u32::from_be_bytes(data.data[..4].try_into()?);
                let bytes = &data.data[8..];
                if ty == 1 {
                    values
                        .entry(key.clone())
                        .or_default()
                        .push(std::str::from_utf8(bytes)?.to_owned());
                } else if matches!(&a.kind, b"tmpo" | b"cpil") && bytes.len() <= 4 {
                    let n = bytes.iter().fold(0u32, |v, b| (v << 8) | *b as u32);
                    values.insert(key.clone(), vec![n.to_string()]);
                }
            }
        }
    }
    tags.extend(values);
    Ok(())
}

fn render_field(key: &str, values: &[String]) -> Result<Vec<u8>> {
    if values.is_empty() {
        return Ok(vec![]);
    }
    let mut body = Vec::new();
    let other = |code: &&&Code| reader_key(code).as_deref() == Some(key);
    let code = if let Some((code, _)) = FIELDS.iter().find(|f| f.1 == key) {
        *code
    } else if let Some(code) = OTHERS.iter().find(other) {
        *code
    } else {
        let mut scope = vec![0; 4];
        scope.extend(b"com.apple.iTunes");
        body.extend(atom(b"mean", &scope)?);
        let mut name = vec![0; 4];
        name.extend(super::custom_name(TagType::Mp4Ilst, key).as_bytes());
        body.extend(atom(b"name", &name)?);
        b"----"
    };
    for v in values {
        match code {
            b"cpil" => body.extend(data_atom(21, &[v.parse()?])?),
            b"tmpo" => body.extend(data_atom(
                21,
                &v.parse::<u16>()
                    .context("M4A tempo needs a whole number")?
                    .to_be_bytes(),
            )?),
            _ => body.extend(data_atom(1, v.as_bytes())?),
        }
    }
    atom(code, &body)
}
fn rewrite_list(old: &[u8], t: &Track, patch: &Patch) -> Result<Vec<u8>> {
    let mut list = Vec::new();
    let mut change = patch.fields.clone();
    let effective = patch.tags(&t.tags);
    let mut extra = Vec::new();
    for (number, total, code) in [
        ("TRACKNUMBER", "TRACKTOTAL", b"trkn"),
        ("DISCNUMBER", "DISCTOTAL", b"disk"),
    ] {
        if change.contains_key(number) || change.contains_key(total) {
            let read = |k| -> Result<u16> {
                let s = value(&effective, k);
                if s.is_empty() { Ok(0) } else { Ok(s.parse()?) }
            };
            let n = read(number)?;
            let count = read(total)?;
            if n > 0 || count > 0 {
                let mut data = vec![0, 0];
                data.extend(n.to_be_bytes());
                data.extend(count.to_be_bytes());
                if number == "TRACKNUMBER" {
                    data.extend([0, 0]);
                }
                extra.extend(atom(code, &data_atom(0, &data)?)?);
            }
            change.insert(number.into(), vec![]);
            change.remove(total);
        }
    }
    if let Some(Some(pic)) = patch.art.get(&3) {
        extra.extend(atom(
            b"covr",
            &data_atom(if pic.mime == "image/jpeg" { 13 } else { 14 }, &pic.data)?,
        )?);
    }
    for a in atoms(old)? {
        if &a.kind == b"covr" && patch.art.contains_key(&3) {
            continue;
        }
        if let Some(key) = field(a)? {
            if change.contains_key(&key) {
                continue;
            }
        } else if let Some(key) = reader_key(&a.kind).filter(|k| change.contains_key(k)) {
            ensure!(
                OTHERS.contains(&&a.kind),
                "{key} is read-only in this MPEG-4 file"
            );
            continue;
        }
        list.extend(a.raw);
    }
    for (key, v) in &change {
        list.extend(render_field(key, v)?);
    }
    list.extend(extra);
    atom(b"ilst", &list)
}
fn replace(parent: &[u8], kind: &Code, updated: &[u8]) -> Result<Vec<u8>> {
    let mut out = vec![];
    let mut found = false;
    for a in atoms(parent)? {
        if &a.kind == kind {
            ensure!(!found, "Duplicate metadata boxes");
            found = true;
            out.extend(updated);
        } else {
            out.extend(a.raw);
        }
    }
    if !found {
        out.extend(updated);
    }
    Ok(out)
}

pub(super) fn preflight(t: &Track, patch: &Patch) -> Result<()> {
    render(&mut File::open(&t.path)?, t, patch).map(drop)
}

fn render(input: &mut File, t: &Track, patch: &Patch) -> Result<(Movie, Vec<u8>)> {
    let moov = movie(input)?;
    let udta = one(&moov.data, b"udta")?.unwrap_or_default();
    let original = one(udta, b"meta")?.unwrap_or(&[0; 4]);
    ensure!(
        original.starts_with(&[0; 4]),
        "Unknown MPEG-4 metadata version"
    );
    let children = &original[4..];
    let mut meta = vec![0; 4];
    if let Some(handler) = one(children, b"hdlr")? {
        ensure!(
            handler.get(8..12) == Some(b"mdir"),
            "MPEG-4 key-based metadata is read-only"
        );
    } else {
        let mut data = vec![0; 8];
        data.extend(b"mdirappl");
        data.extend([0; 9]);
        meta.extend(atom(b"hdlr", &data)?);
    }
    let old = one(children, b"ilst")?.unwrap_or_default();
    let new = rewrite_list(old, t, patch)?;
    meta.extend(replace(children, b"ilst", &new)?);
    let udta = atom(b"udta", &replace(udta, b"meta", &atom(b"meta", &meta)?)?)?;
    let new_moov = atom(b"moov", &replace(&moov.data, b"udta", &udta)?)?;
    Ok((moov, new_moov))
}
pub(super) fn write(
    input: &mut File,
    output: &mut File,
    t: &Track,
    patch: &Patch,
    cancel: &Cancel,
) -> Result<()> {
    let (moov, new_moov) = render(input, t, patch)?;
    input.rewind()?;
    super::copy((&mut *input).take(moov.start), &mut *output, cancel)?;
    if moov.end < moov.size {
        output.write_all(&((moov.end - moov.start) as u32).to_be_bytes())?;
        output.write_all(b"free")?;
        output.seek(SeekFrom::Start(moov.end))?;
        input.seek(SeekFrom::Start(moov.end))?;
        super::copy(input, &mut *output, cancel)?;
    }
    output.write_all(&new_moov)?;
    Ok(())
}
