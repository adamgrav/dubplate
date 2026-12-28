//! Staged, reversible edits. Every field has three states: missing means
//! preserve, a nonempty vector replaces, and an empty vector explicitly clears.
use crate::{
    art::Picture,
    media::{Stamp, Tags, Track},
};
use anyhow::{Context, Result, bail, ensure};
use regex::RegexBuilder;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Patch {
    pub fields: Tags,
    pub art: BTreeMap<u8, Option<Picture>>,
    /// Relative to the original parent unless an output folder is chosen.
    pub name: Option<PathBuf>,
}
impl Patch {
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.art.is_empty() && self.name.is_none()
    }
    pub fn tags(&self, source: &Tags) -> Tags {
        let mut tags = source.clone();
        self.apply_fields(&mut tags);
        tags
    }
    fn apply_fields(&self, tags: &mut Tags) {
        for (k, v) in &self.fields {
            if v.is_empty() {
                tags.remove(k);
            } else {
                tags.insert(k.clone(), v.clone());
            }
        }
    }
    pub fn preview(&self, source: &Track) -> Track {
        let mut t = source.clone();
        self.apply_fields(&mut t.tags);
        t
    }
    /// Bring an earlier preview of the same track up to date, touching only the
    /// tags in `applied`, which that preview had changed, and in this patch.
    pub fn update_preview(&self, source: &Track, shown: &mut Track, applied: &mut Vec<String>) {
        for key in applied.iter().filter(|k| !self.fields.contains_key(*k)) {
            match source.tags.get(key) {
                Some(values) => shown.tags.insert(key.clone(), values.clone()),
                None => shown.tags.remove(key),
            };
        }
        for (key, values) in &self.fields {
            if values.is_empty() {
                shown.tags.remove(key);
            } else if let Some(current) = shown.tags.get_mut(key) {
                current.clone_from(values);
            } else {
                shown.tags.insert(key.clone(), values.clone());
            }
        }
        if !applied.iter().eq(self.fields.keys()) {
            *applied = self.fields.keys().cloned().collect();
        }
    }
    pub fn pictures(&self, source: &[Picture]) -> Vec<Picture> {
        let mut pics: Vec<_> = source
            .iter()
            .filter(|p| !self.art.contains_key(&p.kind))
            .cloned()
            .collect();
        pics.extend(self.art.values().flatten().cloned());
        pics
    }
    pub fn put(&mut self, source: &Tags, key: &str, values: Vec<String>) -> Result<()> {
        let key = key.trim().to_ascii_uppercase();
        validate(&key, &values)?;
        if values == source.get(&key).map(Vec::as_slice).unwrap_or_default() {
            self.fields.remove(&key);
        } else {
            self.fields.insert(key, values);
        }
        Ok(())
    }
    pub fn rename(&mut self, source: &Path, name: PathBuf) -> Result<()> {
        check_relative(&name)?;
        ensure!(
            name.extension() == source.extension(),
            "Keep the original file extension"
        );
        self.name = (!source.file_name().is_some_and(|s| s == name.as_os_str())).then_some(name);
        Ok(())
    }
}

pub(crate) fn canonical_comment(key: &str) -> String {
    match key.to_ascii_uppercase().as_str() {
        "ALBUM ARTIST" => "ALBUMARTIST",
        "TOTALDISCS" => "DISCTOTAL",
        "TOTALTRACKS" => "TRACKTOTAL",
        other => other,
    }
    .into()
}

/// Constraints common to the tag blocks in a selection. Restrict changes
/// only, so an unrelated edit can preserve unusual pre-existing metadata.
#[derive(Clone, Copy, Default)]
pub struct FieldRules {
    id3: bool,
    legacy: bool,
    mp4: bool,
    flac: bool,
    comments: bool,
}
impl FieldRules {
    pub fn for_tracks<'a>(tracks: impl IntoIterator<Item = &'a Track>) -> Self {
        let mut rules = Self::default();
        for t in tracks {
            match crate::media::demuxer(&t.path) {
                Some("flac") => {
                    rules.flac = true;
                    rules.comments = true;
                }
                Some("ogg") => rules.comments = true,
                Some("mp3") => {
                    rules.id3 = true;
                    rules.legacy |= t.tag_types.iter().any(|k| k == "ID3v2.3");
                }
                Some("mov") => rules.mp4 = true,
                _ => {}
            }
        }
        rules
    }
    pub fn artwork_restriction(self, kind: u8) -> Option<&'static str> {
        (self.mp4 && kind != 3).then_some(
            "M4A uses one cover type. Choose Front or exclude M4A tracks from the selection.",
        )
    }
    /// ID3 stores each number and total in a single frame, e.g. 3/12.
    /// Check the final pair, including values inherited from disk or a draft.
    pub fn check_numbering(self, source: &Tags, changes: &Tags) -> Result<()> {
        if self.id3 {
            for (number, total, name) in [
                ("TRACKNUMBER", "TRACKTOTAL", "track"),
                ("DISCNUMBER", "DISCTOTAL", "disc"),
            ] {
                if changes.contains_key(number) || changes.contains_key(total) {
                    let present = |key: &str| {
                        changes
                            .get(key)
                            .or_else(|| source.get(key))
                            .is_some_and(|v| v.first().is_some_and(|s| !s.is_empty()))
                    };
                    ensure!(
                        !present(total) || present(number),
                        "MP3 needs a {name} number with its total. Set the number or clear the total first."
                    );
                }
            }
        }
        Ok(())
    }
    pub fn protected(self, key: &str) -> bool {
        self.flac && key.eq_ignore_ascii_case("WAVEFORMATEXTENSIBLE_CHANNEL_MASK")
    }
    pub fn check(self, key: &str, values: &[String]) -> Result<()> {
        validate(key, values)?;
        ensure!(
            !self.protected(key),
            "The FLAC channel mask controls speaker assignments and cannot be edited as text."
        );
        if self.comments {
            let name = canonical_comment(key);
            ensure!(name == key, "Use {name} for this field.");
        }
        if let Some(first) = values.first() {
            ensure!(
                !self.legacy || values.len() == 1,
                "Repeated {key} values require ID3v2.4"
            );
            if self.legacy && matches!(key, "DATE" | "ORIGINALDATE") {
                ensure!(first.len() == 4, "Use a four-digit year for ID3v2.3");
            }
            if key == "BPM" && (self.id3 || self.mp4) {
                ensure!(
                    first.parse::<u16>().is_ok(),
                    "{} tempo needs a whole number",
                    if self.mp4 { "M4A" } else { "ID3" }
                );
            }
        }
        Ok(())
    }
    pub fn hint(self, key: &str) -> Option<&'static str> {
        Some(match key {
            "TRACKTOTAL" if self.id3 => "1–65535 · MP3 requires a track number",
            "DISCTOTAL" if self.id3 => "1–65535 · MP3 requires a disc number",
            "TRACKNUMBER" | "TRACKTOTAL" | "DISCNUMBER" | "DISCTOTAL" => {
                "Whole number from 1 to 65535"
            }
            "COMPILATION" => "1 for compilation, 0 for single artist",
            "DATE" | "ORIGINALDATE" if self.legacy => "Four-digit year for ID3v2.3",
            "DATE" | "ORIGINALDATE" | "RELEASEDATE" => "YYYY, YYYY-MM or YYYY-MM-DD",
            "BPM" if self.id3 || self.mp4 => "Whole number from 1 to 65535 BPM",
            "BPM" => "Positive tempo up to 65535 BPM",
            "ARTIST" | "ALBUMARTIST" | "COMPOSER" | "GENRE" | "PERFORMER" | "ARTISTS"
            | "ALBUMARTISTS"
                if self.legacy =>
            {
                "One value for ID3v2.3"
            }
            "ARTIST" | "ALBUMARTIST" | "COMPOSER" | "GENRE" | "PERFORMER" | "ARTISTS"
            | "ALBUMARTISTS" => "Separate values with a semicolon and space",
            _ => return None,
        })
    }
}

pub fn validate(key: &str, values: &[String]) -> Result<()> {
    ensure!(
        !key.is_empty()
            && key.len() <= 128
            && key.bytes().all(|b| (32..=125).contains(&b) && b != b'='),
        "Use a tag name without control characters or ="
    );
    ensure!(
        !matches!(key, "METADATA_BLOCK_PICTURE" | "COVERART" | "COVERARTMIME"),
        "Use the artwork editor for embedded images"
    );
    if values.is_empty() {
        return Ok(());
    }
    ensure!(
        values.len() <= 256
            && values
                .iter()
                .all(|v| !v.trim().is_empty() && !v.contains('\0') && v.len() <= 1024 * 1024),
        "Use a value or explicitly clear the field"
    );
    match key {
        "TRACKNUMBER" | "TRACKTOTAL" | "DISCNUMBER" | "DISCTOTAL" => ensure!(
            values.len() == 1
                && values[0].bytes().all(|b| b.is_ascii_digit())
                && values[0].parse::<u16>().is_ok_and(|v| v > 0),
            "Use a number from 1 to 65535"
        ),
        "COMPILATION" => ensure!(
            values.len() == 1 && matches!(values[0].as_str(), "0" | "1"),
            "Use 1 for a compilation or 0 for a single artist"
        ),
        "DATE" | "ORIGINALDATE" | "RELEASEDATE" => ensure!(
            values.len() == 1 && valid_date(&values[0]),
            "Use YYYY, YYYY-MM or YYYY-MM-DD"
        ),
        "BPM" => ensure!(
            values.len() == 1
                && values[0]
                    .parse::<f32>()
                    .is_ok_and(|n| n > 0. && n <= 65535.),
            "Use a positive tempo up to 65535 BPM"
        ),
        _ => {}
    }
    Ok(())
}
fn valid_date(value: &str) -> bool {
    if ![4, 7, 10].contains(&value.len())
        || !value.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let y = value[..4].parse::<u16>().unwrap();
    if y == 0 || value.len() == 4 {
        return y > 0;
    }
    let m = value[5..7].parse::<usize>().unwrap();
    if !(1..=12).contains(&m) {
        return false;
    }
    if value.len() == 7 {
        return true;
    }
    let d = value[8..].parse::<u8>().unwrap();
    let leap = y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    (1..=[
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ][m - 1])
        .contains(&d)
}

pub fn check_relative(name: &Path) -> Result<()> {
    ensure!(
        !name.as_os_str().is_empty() && name.components().count() <= 12,
        "Choose a short relative path"
    );
    for part in name.components() {
        let Component::Normal(part) = part else {
            bail!("Choose a relative path inside the output folder")
        };
        let s = part.to_str().context("Use Unicode filenames")?;
        ensure!(
            !s.starts_with('.')
                && !s.ends_with(['.', ' '])
                && s.len() <= 255
                && !s
                    .chars()
                    .any(|c| c.is_control() || ":\\*?\"<>|".contains(c)),
            "Unsafe or hidden name: {s}"
        );
        ensure!(
            !cfg!(windows) || !reserved(s),
            "Windows reserves the name {s}"
        );
    }
    Ok(())
}

/// Windows opens a device for these names in any folder, with any extension.
fn reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .and_then(|n| n.parse::<char>().ok());
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || port.is_some_and(|c| c.is_ascii_digit() || "¹²³".contains(c))
}

pub fn collision_key(path: &Path) -> String {
    path.to_string_lossy()
        .nfkc()
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .replace('ß', "ss")
        .replace('ς', "σ")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub stamp: Stamp,
    /// A digest of the tags that were edited. Drafts up to 0.3.0 have none.
    pub source: Option<[u8; 32]>,
    pub patch: Patch,
}
impl Entry {
    /// Remounting a drive can change its device number, and the system can
    /// touch attributes. Neither writes to the file. A tag editor can restore
    /// the modification time, so a new change time also needs the same tags.
    fn describes(&self, t: &Track) -> bool {
        let (old, new) = (self.stamp, t.stamp);
        (old.inode, old.size, old.modified) == (new.inode, new.size, new.modified)
            && (old.changed == new.changed || self.source == Some(digest(&t.tags)))
    }
}
fn digest(tags: &Tags) -> [u8; 32] {
    let bytes = serde_json::to_vec(tags).expect("tags are plain text");
    blake3::hash(&bytes).into()
}
/// Every keystroke looks up each selected track several times. Ordered maps
/// compare paths by component, which dominated typing in large selections.
pub type Drafts = HashMap<PathBuf, Entry>;
type Diff = Vec<(PathBuf, Option<Entry>)>;

/// Drafts lent to a delayed save. The next edit takes them back if the save has
/// not started, so typing never copies them. Afterwards they are its to keep.
pub struct Snapshot(Arc<Mutex<Option<Arc<Drafts>>>>);
impl Snapshot {
    /// Nothing is left once a later edit has replaced these drafts.
    pub fn take(&self) -> Option<Arc<Drafts>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[derive(Default)]
pub struct History {
    pending: Arc<Drafts>,
    lent: Option<Snapshot>,
    undo: VecDeque<Diff>,
    redo: Vec<Diff>,
    merge: Option<(String, Vec<PathBuf>)>,
}
impl History {
    pub fn restore(drafts: Drafts) -> Self {
        Self {
            pending: Arc::new(drafts),
            ..Self::default()
        }
    }
    pub fn pending(&self) -> &Drafts {
        &self.pending
    }
    /// Schedule a save of the current drafts. Lend them again after every edit.
    pub fn lend(&mut self) -> Snapshot {
        let slot = Arc::new(Mutex::new(Some(self.pending.clone())));
        self.lent = Some(Snapshot(slot.clone()));
        Snapshot(slot)
    }
    /// Keep a draft whose file still has the same contents. Call this whenever
    /// a track or a draft for it arrives, before comparing their stamps.
    pub fn relocate(&mut self, t: &Track) {
        if self
            .pending
            .get(&t.path)
            .is_some_and(|e| e.stamp != t.stamp && e.describes(t))
            && let Some(entry) = Arc::make_mut(&mut self.pending).get_mut(&t.path)
        {
            entry.stamp = t.stamp;
        }
    }
    fn current(&self, t: &Track) -> Result<Option<&Entry>> {
        let Some(e) = self.pending.get(&t.path) else {
            return Ok(None);
        };
        ensure!(
            t.stamp == e.stamp,
            "File changed since the draft. Discard its draft before editing."
        );
        Ok(Some(e))
    }
    pub fn patch(&self, t: &Track) -> Result<Patch> {
        Ok(self
            .current(t)?
            .map(|e| e.patch.clone())
            .unwrap_or_default())
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn boundary(&mut self) {
        self.merge = None;
    }
    /// Validate the complete edit group before changing any state.
    pub fn edit<'a>(
        &mut self,
        tracks: impl IntoIterator<Item = &'a Track>,
        merge: Option<&str>,
        mut update: impl FnMut(usize, &Track, &mut Patch) -> Result<()>,
    ) -> Result<Vec<PathBuf>> {
        let mut changes = Vec::new();
        // Keep the full selection. A keystroke can already match some
        // tracks, so the set of rows that actually changed can vary.
        let mut group = merge.map(|key| (key.to_owned(), Vec::new()));
        for (i, t) in tracks.into_iter().enumerate() {
            ensure!(
                t.path.to_str().is_some(),
                "Editing requires a Unicode file path"
            );
            if let Some((_, paths)) = &mut group {
                paths.push(t.path.clone());
            }
            let before = self.current(t)?;
            let mut patch = before.map(|e| e.patch.clone()).unwrap_or_default();
            update(i, t, &mut patch)?;
            let entry = (!patch.is_empty()).then_some(Entry {
                stamp: t.stamp,
                source: before
                    .and_then(|e| e.source)
                    .or_else(|| Some(digest(&t.tags))),
                patch,
            });
            if before.map(|e| &e.patch) != entry.as_ref().map(|e| &e.patch) {
                changes.push((t.path.clone(), entry));
            }
        }
        Ok(self.apply(changes, group))
    }
    pub fn discard(&mut self, files: impl IntoIterator<Item = PathBuf>) -> Vec<PathBuf> {
        let diff = files
            .into_iter()
            .filter(|p| self.pending.contains_key(p))
            .map(|p| (p, None))
            .collect();
        self.apply(diff, None)
    }
    pub fn saved(&mut self, path: &Path) {
        Arc::make_mut(&mut self.pending).remove(path);
        self.undo
            .iter_mut()
            .chain(self.redo.iter_mut())
            .for_each(|group| group.retain(|(p, _)| p != path));
        self.undo.retain(|d| !d.is_empty());
        self.redo.retain(|d| !d.is_empty());
        self.boundary();
    }
    fn swap(&mut self, diff: &mut Diff) -> Vec<PathBuf> {
        if let Some(snapshot) = self.lent.take() {
            snapshot.take();
        }
        // Copies only while a save that has started still reads them.
        let pending = Arc::make_mut(&mut self.pending);
        diff.iter_mut()
            .map(|(p, value)| {
                *value = if let Some(e) = value.take() {
                    pending.insert(p.clone(), e)
                } else {
                    pending.remove(p)
                };
                p.clone()
            })
            .collect()
    }
    fn apply(&mut self, mut diff: Diff, merge: Option<(String, Vec<PathBuf>)>) -> Vec<PathBuf> {
        if diff.is_empty() {
            return vec![];
        }
        let paths = self.swap(&mut diff);
        if merge.is_some() && self.merge == merge {
            let prior = self.undo.back_mut().expect("active typing group");
            let seen: HashSet<_> = prior.iter().map(|(path, _)| path).collect();
            diff.retain(|(path, _)| !seen.contains(path));
            prior.extend(diff);
            prior.retain(|(path, before)| before.as_ref() != self.pending.get(path));
            if prior.is_empty() {
                self.undo.pop_back();
                self.boundary();
            }
        } else {
            self.undo.push_back(diff);
            if self.undo.len() > 100 {
                self.undo.pop_front();
            }
            self.merge = merge;
        }
        self.redo.clear();
        paths
    }
    pub fn undo(&mut self) -> Vec<PathBuf> {
        let Some(mut group) = self.undo.pop_back() else {
            return vec![];
        };
        let paths = self.swap(&mut group);
        self.redo.push(group);
        self.boundary();
        paths
    }
    pub fn redo(&mut self) -> Vec<PathBuf> {
        let Some(mut group) = self.redo.pop() else {
            return vec![];
        };
        let paths = self.swap(&mut group);
        self.undo.push_back(group);
        self.boundary();
        paths
    }
}

/// A spreadsheet paste is rectangular. Empty cells leave that value alone.
/// A literal minus explicitly removes a value.
pub fn table(data: &str, keys: &[String], count: usize) -> Result<Vec<Tags>> {
    ensure!(!keys.is_empty(), "Choose the paste columns");
    let rows = data.lines().collect::<Vec<_>>();
    ensure!(
        rows.len() == count,
        "Paste has {} rows for {count} tracks",
        rows.len()
    );
    let mut result = vec![];
    for (i, row) in rows.iter().enumerate() {
        let cells = row.split('\t').collect::<Vec<_>>();
        ensure!(
            cells.len() == keys.len(),
            "Row {} needs {} columns",
            i + 1,
            keys.len()
        );
        let mut tags = Tags::new();
        for (k, v) in keys.iter().zip(cells) {
            if v.is_empty() {
                continue;
            }
            let key = k.to_ascii_uppercase();
            let values = if v == "-" {
                vec![]
            } else {
                field_values(&key, v)
            };
            validate(&key, &values)?;
            ensure!(tags.insert(key, values).is_none(), "Duplicate column {k}");
        }
        result.push(tags);
    }
    Ok(result)
}
/// Keep punctuation in prose. The table and inspector must interpret the
/// same text identically when a column is pasted back from the clipboard.
pub fn field_values(key: &str, text: &str) -> Vec<String> {
    match key {
        "ARTIST" | "ALBUMARTIST" | "COMPOSER" | "GENRE" | "PERFORMER" | "ARTISTS"
        | "ALBUMARTISTS" => split(text),
        _ if text.is_empty() => Vec::new(),
        _ => vec![text.into()],
    }
}

/// Plain TSV has no quoting convention here. Refuse ambiguous cells instead
/// of turning data into an extra row, an erase command or a spreadsheet formula.
pub fn table_cell(tags: &Tags, key: &str) -> Result<String> {
    let Some(values) = tags.get(key) else {
        return Ok(String::new());
    };
    validate(key, values)?;
    let cell = values.join("; ");
    ensure!(
        !cell.is_empty()
            && !cell.contains(['\n', '\r', '\t'])
            && !cell.trim_start().starts_with(['=', '+', '-', '@', '"'])
            && field_values(key, &cell) == *values,
        "Cannot copy {key} as plain tabular text. Copy it from the inspector instead."
    );
    Ok(cell)
}

/// The editor uses a semicolon followed by a space between repeated entries.
pub fn split(text: &str) -> Vec<String> {
    if text.is_empty() {
        vec![]
    } else {
        text.split("; ").map(|s| s.trim().into()).collect()
    }
}
pub fn number(tracks: &[Track], first: u16, width: usize) -> Result<Vec<Tags>> {
    ensure!(
        first > 0 && width <= 5,
        "Choose a positive start number and at most five digits"
    );
    let mut groups = HashMap::<(&str, &str), (usize, usize)>::new();
    fn group(t: &Track) -> (&str, &str) {
        let disc = t.get("DISCNUMBER");
        // Compare numeric labels without changing their stored spelling.
        // Leave missing and nonnumeric labels in their own groups.
        let key = if disc.parse::<u16>().is_ok_and(|n| n > 0) {
            disc.trim_start_matches('0')
        } else {
            disc
        };
        (t.get("ALBUM"), key)
    }
    for t in tracks {
        groups.entry(group(t)).or_default().0 += 1;
    }
    tracks
        .iter()
        .map(|t| {
            let (count, offset) = groups.get_mut(&group(t)).unwrap();
            let total = *count + first as usize - 1;
            ensure!(total <= 65535, "More than 65535 tracks in one disc");
            let value = first as usize + *offset;
            *offset += 1;
            Ok(Tags::from([
                ("TRACKNUMBER".to_owned(), vec![format!("{value:0width$}")]),
                ("TRACKTOTAL".to_owned(), vec![total.to_string()]),
            ]))
        })
        .collect()
}
pub fn replace(
    tracks: &[Track],
    key: &str,
    needle: &str,
    replacement: &str,
    regex: bool,
    case: bool,
) -> Result<Vec<Tags>> {
    ensure!(!needle.is_empty(), "Enter a search term");
    let expression = if regex {
        needle.to_string()
    } else {
        regex::escape(needle)
    };
    let re = RegexBuilder::new(&expression)
        .case_insensitive(!case)
        .size_limit(1024 * 1024)
        .build()?;
    tracks
        .iter()
        .map(|t| {
            let mut out = Tags::new();
            if let Some(v) = t.tags.get(key) {
                let mut values = vec![];
                for s in v {
                    let mut next = String::new();
                    let mut last = 0;
                    for hit in re.captures_iter(s) {
                        let m = hit.get(0).unwrap();
                        next.push_str(&s[last..m.start()]);
                        if regex {
                            hit.expand(replacement, &mut next);
                        } else {
                            next.push_str(replacement);
                        }
                        ensure!(next.len() <= 1024 * 1024, "Replacement value too long");
                        last = m.end();
                    }
                    next.push_str(&s[last..]);
                    if !next.is_empty() {
                        values.push(next);
                    }
                }
                if &values != v {
                    validate(key, &values)?;
                    out.insert(key.to_owned(), values);
                }
            }
            Ok(out)
        })
        .collect()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Clean,
    Title,
    Lower,
    Upper,
}
pub fn transform(s: &str, mode: Case) -> String {
    match mode {
        Case::Clean => s
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .nfc()
            .collect(),
        Case::Lower => s.to_lowercase(),
        Case::Upper => s.to_uppercase(),
        Case::Title => s
            .split(' ')
            .map(|word| {
                let mut c = word.chars();
                c.next()
                    .map(|first| {
                        first.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()
                    })
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" "),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{media, template::Template, tools::Cancel};
    fn album() -> Vec<Track> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples");
        (0..4)
            .map(|i| {
                let mut t = media::read(
                    &dir.join(["01.flac", "02.flac", "03.m4a", "04.mp3"][i]),
                    &Cancel::default(),
                )
                .unwrap();
                t.tags
                    .insert("DISCNUMBER".into(), vec![(i / 2 + 1).to_string()]);
                t.tags
                    .insert("ARTIST".into(), vec![format!("Player {i}"), "Guest".into()]);
                t
            })
            .collect()
    }
    #[test]
    fn a_save_that_started_keeps_its_drafts_and_a_waiting_one_is_replaced() -> Result<()> {
        let tracks = album();
        let mut h = History::default();
        let set = |h: &mut History, value: &str| {
            h.edit(&tracks, Some("ALBUM"), |_, t, p| {
                p.put(&t.tags, "ALBUM", vec![value.into()])
            })
        };
        set(&mut h, "One")?;
        let waiting = h.lend();
        // An edit that changes nothing leaves the waiting save alone.
        assert!(set(&mut h, "One")?.is_empty());
        let started = h.lend();
        let drafts = started.take().unwrap();
        assert!(Arc::ptr_eq(&drafts, &waiting.take().unwrap()));
        set(&mut h, "Two")?;
        let path = &tracks[0].path;
        assert_eq!(drafts[path].patch.fields["ALBUM"], ["One"]);
        assert_eq!(h.pending()[path].patch.fields["ALBUM"], ["Two"]);

        let waiting = h.lend();
        let at = Arc::as_ptr(&h.pending);
        set(&mut h, "Three")?;
        assert!(waiting.take().is_none());
        assert_eq!(at, Arc::as_ptr(&h.pending), "copied while nothing read it");
        let waiting = h.lend();
        h.saved(path);
        let drafts = waiting.take().unwrap();
        assert!(drafts.contains_key(path) && !h.pending().contains_key(path));
        Ok(())
    }
    #[test]
    fn a_draft_follows_its_file_until_the_contents_change() -> Result<()> {
        let track = album().remove(0);
        let mut h = History::default();
        h.edit([&track], None, |_, t, p| {
            p.put(&t.tags, "TITLE", vec!["Draft".into()])
        })?;
        let usable = |mut h: History, change: &dyn Fn(&mut Track)| {
            let mut t = track.clone();
            change(&mut t);
            h.relocate(&t);
            h.patch(&t).is_ok()
        };
        let restored = |known: bool| {
            let mut drafts = h.pending().clone();
            if !known {
                drafts.get_mut(&track.path).unwrap().source = None;
            }
            History::restore(drafts)
        };
        let retag = |t: &mut Track| {
            t.stamp.changed.0 += 1;
            t.tags.insert("TITLE".into(), vec!["Elsewhere".into()]);
        };
        assert!(usable(restored(true), &|t| t.stamp.device += 1));
        assert!(usable(restored(true), &|t| t.stamp.changed.0 += 1));
        assert!(!usable(restored(true), &retag));
        assert!(!usable(restored(true), &|t| t.stamp.modified.0 += 1));
        assert!(!usable(restored(true), &|t| t.stamp.size += 1));
        assert!(!usable(restored(true), &|t| t.stamp.inode += 1));
        assert!(usable(restored(false), &|t| t.stamp.device += 1));
        assert!(!usable(restored(false), &|t| t.stamp.changed.0 += 1));
        Ok(())
    }
    #[test]
    fn an_updated_preview_matches_a_new_one() {
        let track = &album()[0];
        let patch = |fields: &[(&str, &[&str])]| Patch {
            fields: fields
                .iter()
                .map(|(k, v)| (k.to_string(), v.iter().map(|s| s.to_string()).collect()))
                .collect(),
            ..Patch::default()
        };
        assert!(track.tags.contains_key("ALBUM") && !track.tags.contains_key("MOOD"));
        let mut shown = track.clone();
        let mut applied = vec![];
        for patch in [
            patch(&[("ALBUM", &["N"])]),
            patch(&[("ALBUM", &["No"]), ("MOOD", &["Calm", "Late"])]),
            patch(&[("ALBUM", &[]), ("MOOD", &["Calm"])]),
            patch(&[("MOOD", &[])]),
            patch(&[("ARTIST", &["Solo"]), ("ALBUM", &["North"])]),
            patch(&[("TITLE", &[])]),
            patch(&[]),
        ] {
            patch.update_preview(track, &mut shown, &mut applied);
            assert_eq!(shown.tags, patch.preview(track).tags, "{patch:?}");
        }
        assert_eq!(shown.tags, track.tags);
    }
    #[test]
    fn double_album_changes_are_reversible_and_keep_credit() -> Result<()> {
        let tracks = album();
        let mut h = History::default();
        for v in ["V", "Various Artists"] {
            h.edit(&tracks, Some("ALBUMARTIST"), |_, t, p| {
                p.put(&t.tags, "ALBUMARTIST", vec![v.into()])
            })?;
        }
        let numbers = number(&tracks, 1, 2)?;
        h.edit(&tracks, None, |i, t, p| {
            for (k, v) in &numbers[i] {
                p.put(&t.tags, k, v.clone())?
            }
            p.put(&t.tags, "DATE", vec![])
        })?;
        for (i, t) in tracks.iter().enumerate() {
            let patch = h.patch(t)?;
            let tags = patch.tags(&t.tags);
            assert_eq!(patch.preview(t).tags, tags);
            assert_eq!(tags["ARTIST"], t.tags["ARTIST"]);
            assert_eq!(tags["ALBUMARTIST"], ["Various Artists"]);
            assert_eq!(tags["TRACKNUMBER"], [format!("0{}", i % 2 + 1)]);
            assert_eq!(tags["TRACKTOTAL"], ["2"]);
            assert!(!tags.contains_key("DATE"));
        }
        h.undo();
        assert!(
            h.patch(&tracks[0])?
                .tags(&tracks[0].tags)
                .contains_key("DATE")
        );
        h.undo();
        assert!(h.pending.is_empty());
        h.redo();
        h.redo();
        assert_eq!(h.pending.len(), 4);
        let before = h.pending.clone();
        assert!(
            h.edit(&tracks, None, |i, t, p| p.put(
                &t.tags,
                "DISCNUMBER",
                vec![(2 - i.min(2)).to_string()]
            ))
            .is_err()
        );
        assert_eq!(h.pending, before);
        Ok(())
    }
    #[test]
    fn templates_tables_and_collisions() -> Result<()> {
        let mut t = album().remove(0);
        let pattern = Template::parse("Disc {disc}/{track:02} - {title}")?;
        t.path = pattern.render(&t, "flac")?;
        assert_eq!(t.path, Path::new("Disc 1/01 - Breakwater.flac"));
        assert_eq!(pattern.extract(&t)?["TITLE"], ["Breakwater"]);
        assert!(Template::parse("../{title}")?.render(&t, "mp3").is_err());
        assert_eq!(
            collision_key(Path::new("café.MP3")),
            collision_key(Path::new("CAFE\u{301}.mp3"))
        );
        let keys = vec!["TITLE".into(), "DATE".into()];
        let data = table("A\t2024-02-29\n\t-", &keys, 2)?;
        assert!(!data[1].contains_key("TITLE") && data[1]["DATE"].is_empty());
        assert!(table("A\t2023-02-29", &keys, 1).is_err());
        let edits = replace(&[t], "TITLE", "(Break)(water)", "$2 $1", true, false)?;
        assert_eq!(edits[0]["TITLE"], ["water Break"]);
        Ok(())
    }
}
