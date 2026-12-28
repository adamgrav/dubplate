use crate::jobs::{Job, Output};
use dubplate_engine::media::{self, Track};
use dubplate_engine::save::storage::canonicalize;
use rune::Waker;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
pub enum Column {
    #[default]
    File,
    Number,
    Title,
    Artist,
    Album,
    AlbumArtist,
    Disc,
    Genre,
    Date,
    Composer,
    Comment,
    Format,
    Rate,
    Bits,
    Bitrate,
    Duration,
    Size,
}
pub const COLUMNS: &[Column] = &[
    Column::File,
    Column::Number,
    Column::Title,
    Column::Artist,
    Column::Album,
    Column::AlbumArtist,
    Column::Disc,
    Column::Genre,
    Column::Date,
    Column::Composer,
    Column::Comment,
    Column::Format,
    Column::Rate,
    Column::Bits,
    Column::Bitrate,
    Column::Duration,
    Column::Size,
];
impl Column {
    pub fn tag(self) -> Option<&'static str> {
        Some(match self {
            Self::Number => "TRACKNUMBER",
            Self::Disc => "DISCNUMBER",
            Self::Title => "TITLE",
            Self::Artist => "ARTIST",
            Self::Album => "ALBUM",
            Self::AlbumArtist => "ALBUMARTIST",
            Self::Genre => "GENRE",
            Self::Date => "DATE",
            Self::Composer => "COMPOSER",
            Self::Comment => "COMMENT",
            _ => return None,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Number => "#",
            Self::Title => "Title",
            Self::Artist => "Artist",
            Self::Album => "Album",
            Self::AlbumArtist => "Album artist",
            Self::Disc => "Disc",
            Self::Genre => "Genre",
            Self::Date => "Date",
            Self::Composer => "Composer",
            Self::Comment => "Comment",
            Self::Format => "Codec",
            Self::Rate => "Rate",
            Self::Bits => "Depth",
            Self::Bitrate => "Bitrate",
            Self::Duration => "Time",
            Self::Size => "Size",
            Self::File => "Filename",
        }
    }
    pub fn width(self) -> f32 {
        match self {
            Self::Number | Self::Disc => 38.,
            Self::Date => 78.,
            Self::Format => 68.,
            Self::Bits => 58.,
            Self::Rate | Self::Size | Self::Bitrate => 78.,
            Self::Duration => 64.,
            _ => 120.,
        }
    }
}

pub fn time(s: f64) -> String {
    let secs = s.max(0.).round() as u64;
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}
pub fn bytes(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2} GB", n as f64 / 1e9)
    } else if n >= 1_000_000 {
        format!("{:.1} MB", n as f64 / 1e6)
    } else {
        format!("{} KB", n / 1000)
    }
}

pub struct Row {
    pub path: PathBuf,
    pub track: Option<Track>,
    pub error: Option<String>,
    pub edited: Option<Track>,
    /// Tags that `edited` changes, so that the next edit can update it in place.
    applied: Vec<String>,
    pub conflict: bool,
    pub copy_only: Option<String>,
}
impl Row {
    pub fn shown(&self) -> Option<&Track> {
        self.edited.as_ref().or(self.track.as_ref())
    }
    pub fn sync(&mut self, history: &mut dubplate_engine::edit::History) {
        self.conflict = false;
        if let Some(t) = &self.track {
            history.relocate(t);
        }
        let earlier = self.edited.take();
        if let Some(t) = &self.track
            && let Some(entry) = history.pending().get(&self.path)
        {
            if entry.stamp == t.stamp {
                // Copying whole tracks was much of the time spent typing.
                let same = |e: &Track| e.stamp == t.stamp && e.path == t.path;
                let mut shown = earlier.filter(same).unwrap_or_else(|| {
                    self.applied.clear();
                    t.clone()
                });
                entry.patch.update_preview(t, &mut shown, &mut self.applied);
                self.edited = Some(shown);
            } else {
                self.conflict = true;
            }
        }
    }
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    fn lowercase_cell(&self, col: Column) -> String {
        let mut value = self.cell(col);
        if value.is_ascii() {
            value.make_ascii_lowercase();
            value
        } else {
            value.to_lowercase()
        }
    }
    pub fn cell(&self, col: Column) -> String {
        let Some(t) = self.shown() else {
            return match col {
                Column::File | Column::Title => self.name(),
                Column::Format if self.error.is_some() => "Error".to_owned(),
                _ => String::new(),
            };
        };
        match col {
            Column::Number => t.get("TRACKNUMBER").to_owned(),
            Column::Title => t.title().into(),
            Column::Artist => t
                .tags
                .get("ARTIST")
                .map(|v| v.join(" · "))
                .unwrap_or_default(),
            Column::AlbumArtist
            | Column::Disc
            | Column::Genre
            | Column::Date
            | Column::Composer
            | Column::Comment => t
                .tags
                .get(col.tag().unwrap())
                .map(|vs| vs.join(" · "))
                .unwrap_or_default(),
            Column::Album => t.get("ALBUM").into(),
            Column::Format => t.codec.clone(),
            Column::Rate => format!("{} kHz", t.rate as f64 / 1000.),
            Column::Bits => {
                if t.bits == 0 {
                    "—".to_owned()
                } else {
                    format!("{} bit", t.bits)
                }
            }
            Column::Bitrate => format!("{} kbps", t.kbps),
            Column::Duration => time(t.duration),
            Column::Size => bytes(t.stamp.size),
            Column::File => self.name(),
        }
    }
}

/// The worker checks permissions as part of the scan. The save
/// planner and the publisher still validate the live filesystem.
pub type Scanned = Result<(Track, Option<String>), String>;
pub enum Found {
    Paths(Vec<PathBuf>),
    Tracks(Vec<(usize, Scanned)>),
    Error(String),
}
pub fn read_one(path: &Path, cancel: &dubplate_engine::tools::Cancel) -> Scanned {
    static DEMO: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
        let path = samples();
        canonicalize(&path).unwrap_or(path)
    });
    std::panic::catch_unwind(|| media::read(path, cancel))
        .map_err(|_| "Parser failed".into())
        .and_then(|r| r.map_err(|e| format!("{e:#}")))
        .map(|track| {
            let restriction = if path.starts_with(&*DEMO) {
                Some("The demo album is protected.".into())
            } else {
                dubplate_engine::save::storage::direct(&track)
                    .err()
                    .map(|e| e.to_string())
            };
            (track, restriction)
        })
}
fn scan(paths: Vec<PathBuf>, recursive: bool, out: Output<Found>) {
    let mut batch = vec![];
    let mut files = vec![];
    let mut last = Instant::now();
    media::discover(&paths, recursive, &out.cancel, |result| match result {
        Ok(path) => {
            batch.push(path.clone());
            files.push(path);
            if batch.len() >= 256 || files.len() == 1 || last.elapsed().as_millis() > 40 {
                out.send(Found::Paths(std::mem::take(&mut batch)));
                last = Instant::now();
            }
        }
        Err(error) => {
            out.send(Found::Error(format!("{error:#}")));
        }
    });
    if !batch.is_empty() {
        out.send(Found::Paths(batch));
    }
    // Discovery fixes the row indices before readers run. Keep small
    // albums sequential and cap even very large scans at two readers.
    if files.len() >= 128 {
        let mid = files.len().div_ceil(2);
        let tail = files.split_off(mid);
        std::thread::scope(|scope| {
            scope.spawn(|| read_range(tail, mid, &out));
            read_range(files, 0, &out);
        });
    } else {
        read_range(files, 0, &out);
    }
}

fn read_range(files: Vec<PathBuf>, offset: usize, out: &Output<Found>) {
    let mut last = Instant::now();
    let mut tracks = vec![];
    for (i, path) in files.into_iter().enumerate() {
        if out.cancel.cancelled() {
            return;
        }
        let result = read_one(&path, &out.cancel);
        tracks.push((offset + i, result));
        if i == 0 || tracks.len() == 64 || last.elapsed().as_millis() > 60 {
            if !out.send(Found::Tracks(std::mem::take(&mut tracks))) {
                return;
            }
            last = Instant::now();
        }
    }
    if !tracks.is_empty() {
        out.send(Found::Tracks(tracks));
    }
}

pub struct Selection {
    active: Option<PathBuf>,
    paths: BTreeSet<PathBuf>,
}
#[derive(Default)]
pub struct Library {
    pub restore: Option<Selection>,
    pub jump: Option<PathBuf>,
    pub index: std::collections::HashMap<PathBuf, usize>,
    pub rows: Vec<Row>,
    pub order: Vec<usize>,
    pub active: Option<usize>,
    pub selected: BTreeSet<usize>,
    anchor: Option<usize>,
    pub roots: Vec<PathBuf>,
    pub demo: bool,
    pub scan: Option<Job<Found>>,
    pub cancelled: bool,
    pub priority: Option<Job<Found>>,
    requested: Option<usize>,
    pub sort: Option<(Column, bool)>,
    pub failed: usize,
    pub loaded: usize,
    pub seconds: f64,
    pub bytes: u64,
    pub query: String,
    pub scroll: [f32; 2],
}
impl Library {
    pub fn open(&mut self, paths: Vec<PathBuf>, recursive: bool, demo: bool, wake: &Waker) {
        let roots = paths.clone();
        *self = Self {
            demo,
            roots,
            scan: Some(Job::launch(crate::jobs::Lane::Scan, wake, move |out| {
                scan(paths, recursive, out)
            })),
            ..Self::default()
        };
    }
    pub fn selection(&self) -> Selection {
        Selection {
            active: self.current().map(|r| r.path.clone()),
            paths: self
                .selected
                .iter()
                .map(|&i| self.rows[i].path.clone())
                .collect(),
        }
    }
    pub fn finish_reload(&mut self) -> Option<usize> {
        let selection = self.restore.take()?;
        let mut ids = BTreeSet::new();
        for &i in &self.order {
            if selection.paths.contains(&self.rows[i].path) {
                ids.insert(i);
            }
        }
        let active = selection
            .active
            .and_then(|path| self.index.get(&path).copied())
            .filter(|i| ids.contains(i))
            .or_else(|| self.order.iter().copied().find(|i| ids.contains(i)))
            .or_else(|| self.order.first().copied());
        self.active = active;
        self.anchor = active;
        self.selected = ids;
        self.selected.insert(active?);
        self.order.iter().position(|&i| Some(i) == active)
    }
    pub fn push(&mut self, path: PathBuf) {
        let i = self.rows.len();
        self.index.insert(path.clone(), i);
        self.rows.push(Row {
            edited: None,
            applied: vec![],
            copy_only: None,
            conflict: false,
            path,
            track: None,
            error: None,
        });
        if !self.query.is_empty()
            && !self.rows[i]
                .name()
                .to_lowercase()
                .contains(&self.query.to_lowercase())
        {
            return;
        }
        self.order.push(i);
        if self.active.is_none() && self.restore.is_none() && self.jump.is_none() {
            self.select(i, false, false);
        }
    }
    pub fn focus_on_discovery(&mut self, path: PathBuf) {
        self.jump = Some(path);
    }
    pub fn stop_priority(&mut self) {
        self.priority = None;
        self.jump = None;
        // Don't immediately restart a cancelled read in refresh(). An
        // explicit selection, even of this same row, may retry it.
        self.requested = self.active;
    }
    pub fn prioritize(&mut self, wake: &Waker) {
        let pending = self.active.filter(|&i| {
            (self.scan.is_some() || self.cancelled)
                && self.rows[i].track.is_none()
                && self.rows[i].error.is_none()
        });
        if self.requested == pending {
            return;
        }
        self.requested = pending;
        self.priority = pending.map(|i| {
            let path = self.rows[i].path.clone();
            Job::launch(crate::jobs::Lane::Inspect, wake, move |out| {
                let result = read_one(&path, &out.cancel);
                out.send(Found::Tracks(vec![(i, result)]));
            })
        });
    }
    pub fn loaded(&mut self, index: usize, result: Scanned) {
        let row = &mut self.rows[index];
        // Scan and focused reads can race. Count and bind a row only once.
        if row.track.is_some() || row.error.is_some() {
            return;
        }
        self.loaded += 1;
        match result {
            Ok((track, restriction)) => {
                row.copy_only = restriction;
                self.seconds += track.duration;
                self.bytes += track.stamp.size;
                row.track = Some(track);
            }
            Err(message) => {
                self.failed += 1;
                row.error = Some(message);
            }
        }
    }
    pub fn selection_restriction(&self) -> Option<&str> {
        if self.demo {
            return Some("The demo album is protected.");
        }
        self.selected
            .iter()
            .find_map(|&i| self.rows[i].copy_only.as_deref())
    }
    pub fn current(&self) -> Option<&Row> {
        self.active.and_then(|i| self.rows.get(i))
    }
    pub fn track(&self) -> Option<&Track> {
        self.current()?.shown()
    }
    pub fn select(&mut self, i: usize, range: bool, toggle: bool) {
        self.select_in(i, range, toggle, None)
    }
    pub fn select_in(&mut self, i: usize, range: bool, toggle: bool, order: Option<&[usize]>) {
        if i >= self.rows.len() {
            return;
        }
        self.restore = None;
        self.jump = None;
        if self.cancelled && self.priority.is_none() {
            self.requested = None;
        }
        if !toggle {
            self.selected.clear();
        }
        if range {
            let order = order.unwrap_or(&self.order);
            let a = order.iter().position(|v| Some(*v) == self.anchor);
            let b = order.iter().position(|v| *v == i);
            if let (Some(a), Some(b)) = (a, b) {
                self.selected.extend(&order[a.min(b)..=a.max(b)]);
            } else {
                self.anchor = Some(i);
            }
        } else {
            self.anchor = Some(i);
        }
        if toggle && !range && self.selected.len() > 1 && self.selected.remove(&i) {
            if self.active == Some(i) {
                self.active = self.selected.first().copied();
            }
            self.anchor = self.active;
        } else {
            self.active = Some(i);
            self.selected.insert(i);
        }
    }
    pub fn chosen(&self) -> Vec<usize> {
        self.order
            .iter()
            .copied()
            .filter(|i| self.selected.contains(i))
            .collect()
    }
    pub fn select_all(&mut self) {
        self.restore = None;
        self.jump = None;
        self.selected = self.order.iter().copied().collect();
        if self.active.is_none() {
            self.active = self.order.first().copied();
        }
    }
    pub fn step(&mut self, step: isize, range: bool) -> Option<usize> {
        if self.order.is_empty() {
            return None;
        }
        let pos = self
            .order
            .iter()
            .position(|v| Some(*v) == self.active)
            .unwrap_or_default();
        let pos = pos.saturating_add_signed(step).min(self.order.len() - 1);
        self.select(self.order[pos], range, false);
        Some(pos)
    }
    pub fn rebuild(&mut self) {
        let q = self.query.to_lowercase();
        self.order = (0..self.rows.len())
            .filter(|&i| {
                q.is_empty()
                    || [
                        Column::File,
                        Column::Title,
                        Column::Album,
                        Column::Artist,
                        Column::Format,
                    ]
                    .iter()
                    .any(|&col| self.rows[i].lowercase_cell(col).contains(&q))
            })
            .collect();
        if let Some((col, desc)) = self.sort {
            let rows = &self.rows;
            if col == Column::File {
                self.order.sort_by(|&a, &b| {
                    let name = |i: usize| rows[i].path.file_name().unwrap_or_default();
                    media::filename_order(name(a), name(b))
                });
            } else if matches!(
                col,
                Column::Title
                    | Column::Artist
                    | Column::Album
                    | Column::Format
                    | Column::AlbumArtist
                    | Column::Genre
                    | Column::Date
                    | Column::Composer
                    | Column::Comment
            ) {
                self.order
                    .sort_by_cached_key(|&i| rows[i].lowercase_cell(col));
            } else {
                self.order.sort_by_key(|&i| {
                    rows[i].shown().map(|t| match col {
                        Column::Number | Column::Disc => t
                            .get(col.tag().unwrap())
                            .split('/')
                            .next()
                            .unwrap_or_default()
                            .parse()
                            .unwrap_or(0),
                        Column::Rate => t.rate as u64,
                        Column::Bits => t.bits as u64,
                        Column::Duration => (t.duration * 1000.) as u64,
                        Column::Size => t.stamp.size,
                        Column::Bitrate => t.kbps as u64,
                        _ => 0,
                    })
                });
            }
            if desc {
                self.order.reverse();
            }
        }
        if self.order.len() != self.rows.len() {
            let mut visible = vec![false; self.rows.len()];
            for &i in &self.order {
                visible[i] = true;
            }
            self.selected.retain(|&i| visible[i]);
        }
        if self.active.is_none_or(|i| !self.selected.contains(&i)) {
            self.active = self
                .selected
                .first()
                .copied()
                .or_else(|| self.order.first().copied());
            if let Some(i) = self.active {
                self.selected.insert(i);
            }
        }
        // A filter can hide the range anchor even if the active track
        // survives. Shift-navigation must start from a visible selection.
        if self.anchor.is_none_or(|i| !self.selected.contains(&i)) {
            self.anchor = self.active;
        }
    }
    pub fn sort(&mut self, col: Column) {
        self.sort = Some((col, self.sort == Some((col, false))));
        self.rebuild();
    }
}

pub fn samples() -> PathBuf {
    if let Ok(exe) = std::env::current_exe()
        && let Some(p) = exe.parent()
    {
        let dir = p.join("../Resources/samples");
        if p.ends_with("Contents/MacOS") {
            return canonicalize(&dir).unwrap_or(dir);
        }
        let beside = p.join("samples");
        if cfg!(windows) && beside.is_dir() {
            return beside;
        }
        // Cargo runs unit tests from the package directory. Find fixtures
        // inside the workspace target without baking a user path into releases.
        for ancestor in p.ancestors().take(4) {
            if ancestor.ends_with("target") {
                return ancestor.join("samples");
            }
        }
    }
    canonicalize(Path::new("target/samples")).unwrap_or_else(|_| PathBuf::from("target/samples"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shift_and_command_selection_survive_sort() {
        let mut l = Library::default();
        for f in ["a.mp3", "c.mp3", "b.mp3", "z.mp3"] {
            l.push(f.into());
        }
        l.select(2, true, false);
        assert_eq!(l.selected.len(), 3);
        l.select(1, false, true);
        assert_eq!(l.selected.iter().copied().collect::<Vec<_>>(), [0, 2]);
        l.sort(Column::File);
        assert_eq!(l.order, [0, 2, 1, 3]);
        assert_eq!(l.active, Some(2));
        l.step(1, false);
        assert_eq!(l.active, Some(1));
        l.query = "z".into();
        l.rebuild();
        assert_eq!(l.active, Some(3));
        assert_eq!(l.selected.len(), 1);
    }
}
