//! Selection-aware input bindings. One undo group per field edit or batch action.
use crate::{
    State,
    jobs::{Job, Lane},
    library::Library,
    prefs,
};
use anyhow::{Context, Result, ensure};
use dubplate_engine::{
    drafts,
    edit::{self, History, Patch},
    media::{Tags, Track},
    tools::Cancel,
};
use rune::{TextEdit, Tx};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub const BASIC: &[(&str, &str)] = &[
    ("TITLE", "Title"),
    ("ARTIST", "Artist"),
    ("ALBUM", "Album"),
    ("ALBUMARTIST", "Album artist"),
    ("TRACKNUMBER", "Track"),
    ("TRACKTOTAL", "Tracks"),
    ("DISCNUMBER", "Disc"),
    ("DISCTOTAL", "Discs"),
    ("DATE", "Date"),
    ("GENRE", "Genre"),
    ("COMPOSER", "Composer"),
    ("COMMENT", "Comment"),
    ("COMPILATION", "Compilation"),
    ("BPM", "BPM"),
    ("ALBUMSORT", "Album sort"),
    ("ALBUMARTISTSORT", "Album artist sort"),
    ("TITLESORT", "Title sort"),
    ("ARTISTSORT", "Artist sort"),
    ("ISRC", "ISRC"),
    ("LABEL", "Label"),
    ("CATALOGNUMBER", "Catalog number"),
    ("COPYRIGHT", "Copyright"),
];

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Tags,
    Raw,
    Info,
    Artwork,
}

pub struct Field {
    pub key: String,
    pub label: String,
    pub text: TextEdit,
    pub last: String,
    pub mixed: bool,
    pub error: Option<String>,
    pub dirty: bool,
}

/// Display hints for the bound selection. Save still performs fresh checks.
#[derive(Default)]
pub enum TagAccess {
    #[default]
    Editable,
    CopyOnly(String),
    ConversionOnly(String),
}

#[derive(Default)]
pub struct Editor {
    pub history: History,
    pub revision: u64,
    pub fields: Vec<Field>,
    pub tab: Tab,
    pub inline: Option<String>,
    pub picker: crate::fields::Picker,
    pub rules: edit::FieldRules,
    pub access: TagAccess,
    pub custom_key: TextEdit,
    pub custom_value: TextEdit,
    pub open_more: bool,
    pub conflicts: usize,
    pub storage_error: Option<String>,
    pub confirm_exit: bool,
    bound: BTreeSet<usize>,
    initial: Vec<Option<Tags>>,
    autosave: Option<Job<Result<(), String>>>,
    store: Option<Arc<Mutex<drafts::Session>>>,
    modified: bool,
}
impl Editor {
    pub fn load() -> Self {
        match prefs::data_dir() {
            Some(base) => Self::open_drafts(&base),
            None => Self::default(),
        }
    }
    pub(crate) fn open_drafts(base: &std::path::Path) -> Self {
        match drafts::Session::open(base) {
            Ok((store, records)) => Self {
                history: History::restore(records),
                store: Some(Arc::new(Mutex::new(store))),
                ..Self::default()
            },
            Err(e) => Self {
                store: Some(Arc::new(Mutex::new(drafts::Session::empty(base)))),
                storage_error: Some(format!("Cannot open drafts: {e:#}")),
                ..Self::default()
            },
        }
    }
    pub fn saving(&self) -> bool {
        self.autosave.is_some()
    }
    pub fn safe_to_close(&mut self) -> bool {
        if self.modified
            && self.storage_error.is_some()
            && !self.confirm_exit
            && (self.store.is_some() || !self.history.pending().is_empty())
        {
            return false;
        }
        self.flush()
    }
    // Retry an explicitly requested save or finish an unconditional OS quit.
    // Normal exits wait for the worker and take the unmodified fast path.
    pub fn flush(&mut self) -> bool {
        if !self.modified {
            return true;
        }
        self.autosave = None;
        let Some(store) = &self.store else {
            // A corrupt manifest must never be replaced with an empty one.
            if self.history.pending().is_empty() {
                return true;
            }
            self.storage_error
                .get_or_insert_with(|| "No draft folder is available".into());
            return false;
        };
        let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
        match store.save(self.history.pending(), &Cancel::default()) {
            Ok(()) => {
                self.modified = false;
                self.storage_error = None;
                true
            }
            Err(e) => {
                self.storage_error = Some(format!("Drafts not saved: {e:#}"));
                false
            }
        }
    }
    pub fn abandon(&mut self) {
        self.autosave = None;
        self.modified = false;
    }
    pub fn field(&self, key: &str) -> Option<usize> {
        self.fields.iter().position(|f| f.key == key)
    }
    pub fn bind(&mut self, lib: &Library, force: bool) {
        if !force && self.bound == lib.selected && self.initial.len() == lib.selected.len() {
            return;
        }
        self.bound = lib.selected.clone();
        self.history.boundary();
        self.fields.clear();
        self.initial.clear();
        self.conflicts = 0;
        self.inline = None;
        self.picker = Default::default();
        self.rules = Default::default();
        self.custom_key = TextEdit::new("");
        self.custom_value = TextEdit::new("");
        let rows: Vec<_> = self.bound.iter().map(|&i| &lib.rows[i]).collect();
        self.access = if let Some(t) = rows
            .iter()
            .filter_map(|r| r.track.as_ref())
            .find(|t| !dubplate_engine::tag::supported(t))
        {
            TagAccess::ConversionOnly(
                t.read_only_reason
                    .clone()
                    .unwrap_or_else(|| format!("{} metadata is read-only", t.codec)),
            )
        } else if let Some(reason) = lib.selection_restriction() {
            TagAccess::CopyOnly(reason.to_owned())
        } else {
            TagAccess::Editable
        };
        if rows.is_empty() || rows.iter().any(|r| r.track.is_none()) {
            return;
        }
        self.conflicts = rows.iter().filter(|r| r.conflict).count();
        self.rules = edit::FieldRules::for_tracks(rows.iter().filter_map(|row| row.track.as_ref()));
        let mut keys: Vec<(String, String)> = BASIC
            .iter()
            .map(|(k, l)| (k.to_string(), l.to_string()))
            .collect();
        // Visit only tags that exist. Count tracks that agree with the
        // first value seen, so an absent tag also makes the field mixed.
        let mut values: BTreeMap<&str, (&[String], usize)> = BTreeMap::new();
        let mut edited = HashSet::new();
        for row in &rows {
            let original = row.track.as_ref().unwrap();
            let patch = self
                .history
                .pending()
                .get(&row.path)
                .filter(|e| e.stamp == original.stamp);
            self.initial.push(patch.map(|e| e.patch.fields.clone()));
            if let Some(e) = patch {
                edited.extend(e.patch.fields.keys().map(String::as_str));
            }
            for (key, value) in &row.shown().unwrap().tags {
                let (first, count) = values.entry(key).or_insert((value, 0));
                if *first == value.as_slice() {
                    *count += 1;
                }
            }
        }
        // A removed custom field remains available until the draft is saved.
        let extra: BTreeSet<_> = values.keys().chain(&edited).copied().collect();
        for key in extra {
            if !BASIC.iter().any(|(k, _)| *k == key) {
                keys.push((key.to_owned(), key.to_owned()));
            }
        }
        for (key, label) in keys {
            let (value, mixed) = match values.get(key.as_str()) {
                Some((v, n)) if *n == rows.len() => (v.join("; "), false),
                Some(_) => (String::new(), true),
                None => (String::new(), false),
            };
            self.fields.push(Field {
                dirty: edited.contains(key.as_str()),
                key,
                label,
                text: TextEdit::new(&value),
                mixed,
                last: value,
                error: None,
            });
        }
    }
}

impl State {
    fn schedule_drafts(&mut self) {
        if self.ephemeral {
            return;
        }
        self.editor.modified = true;
        let Some(store) = self.editor.store.clone() else {
            return;
        };
        let snapshot = self.editor.history.lend();
        self.editor.autosave = Some(Job::launch(Lane::Storage, &self.wake, move |out| {
            crate::jobs::debounce(140);
            let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
            if !out.cancel.cancelled()
                && let Some(drafts) = snapshot.take()
            {
                out.send(
                    store
                        .save(&drafts, &out.cancel)
                        .map_err(|e| format!("{e:#}")),
                );
            }
        }));
    }
    pub fn sync_paths(&mut self, paths: Vec<PathBuf>, rebind: bool) {
        if paths.is_empty() {
            return;
        }
        self.editor.revision += 1;
        for path in paths {
            if let Some(&i) = self.library.index.get(&path) {
                self.library.rows[i].sync(&mut self.editor.history);
            }
        }
        if rebind {
            self.editor.bind(&self.library, true);
        }
        self.schedule_drafts();
    }
    pub fn history(&mut self, redo: bool, tx: &mut Tx) {
        let paths = if redo {
            self.editor.history.redo()
        } else {
            self.editor.history.undo()
        };
        self.sync_paths(paths, true);
        tx.blur();
        tx.instant();
    }
    pub fn discard(&mut self, tx: &mut Tx) {
        let paths = self.editor.history.discard(
            self.library
                .selected
                .iter()
                .map(|&i| self.library.rows[i].path.clone()),
        );
        self.sync_paths(paths, true);
        tx.blur();
        tx.instant();
    }
    pub fn apply_group(
        &mut self,
        ids: &[usize],
        mut change: impl FnMut(usize, &Track, &mut Patch) -> Result<()>,
    ) -> Result<()> {
        ensure!(!ids.is_empty(), "Choose tracks to edit");
        let tracks = ids
            .iter()
            .map(|&i| {
                self.library.rows[i]
                    .track
                    .as_ref()
                    .context("Wait for all tags to load")
            })
            .collect::<Result<Vec<_>>>()?;
        let paths = self.editor.history.edit(tracks, None, |n, t, p| {
            change(n, t, p)?;
            let rules = edit::FieldRules::for_tracks([t]);
            for (key, values) in &p.fields {
                rules.check(key, values)?;
            }
            rules.check_numbering(&t.tags, &p.fields)
        })?;
        self.sync_paths(paths, true);
        Ok(())
    }
    pub fn set_field(&mut self, key: &str, values: Vec<String>) {
        let ids = self.library.selected.iter().copied().collect::<Vec<_>>();
        if let Err(e) = self.apply_group(&ids, |_, t, p| p.put(&t.tags, key, values.clone())) {
            self.status = e.to_string();
        }
    }
    pub fn check_field(&self, key: &str, values: &[String]) -> Result<()> {
        self.editor.rules.check(key, values)?;
        if matches!(
            key,
            "TRACKNUMBER" | "TRACKTOTAL" | "DISCNUMBER" | "DISCTOTAL"
        ) {
            let change = Tags::from([(key.to_owned(), values.to_vec())]);
            for &i in &self.library.selected {
                if let Some(t) = self.library.rows[i].shown() {
                    edit::FieldRules::for_tracks([t]).check_numbering(&t.tags, &change)?;
                }
            }
        }
        Ok(())
    }
    fn update_input(&mut self, index: usize) {
        let field = &self.editor.fields[index];
        let values = edit::field_values(&field.key, &field.text.text);
        let invalid = if field.mixed && values.is_empty() {
            None
        } else {
            self.check_field(&field.key, &values).err()
        };
        let e = &mut self.editor;
        let f = &mut e.fields[index];
        f.last = f.text.text.clone();
        let key = &f.key;
        let tracks = e
            .bound
            .iter()
            .filter_map(|&i| self.library.rows[i].track.as_ref());
        // A valid prefix (e.g. 2026-02) must not survive as a draft if
        // the complete typed value (2026-02-29) is invalid. Preserve the
        // pre-edit value separately for each track while the error is shown.
        let result = e.history.edit(tracks, Some(key), |n, t, p| {
            if invalid.is_some() || f.mixed && values.is_empty() {
                match e.initial[n].as_ref().and_then(|tags| tags.get(key)) {
                    Some(v) => {
                        p.fields.insert(key.clone(), v.clone());
                    }
                    None => {
                        p.fields.remove(key);
                    }
                }
                edit::FieldRules::for_tracks([t]).check_numbering(&t.tags, &p.fields)
            } else {
                p.put(&t.tags, key, values.clone())
            }
        });
        match result {
            Ok(paths) => {
                f.error = invalid.map(|e| e.to_string());
                f.dirty = e.bound.iter().any(|&i| {
                    e.history
                        .pending()
                        .get(&self.library.rows[i].path)
                        .is_some_and(|entry| entry.patch.fields.contains_key(key))
                });
                self.sync_paths(paths, false);
            }
            Err(error) => f.error = Some(error.to_string()),
        }
    }
    pub fn poll_edits(&mut self) -> bool {
        let mut changed = false;
        for result in Job::drain(&mut self.editor.autosave, 10) {
            match result {
                Ok(()) => {
                    self.editor.modified = false;
                    if self.editor.storage_error.as_ref() == Some(&self.status) {
                        self.status.clear();
                    }
                    self.editor.storage_error = None;
                }
                Err(error) => {
                    let msg = format!("Drafts not saved: {error}");
                    self.editor.storage_error = Some(msg.clone());
                    self.status = msg;
                }
            }
            changed = true;
        }
        let mut numbering_changed = false;
        for i in 0..self.editor.fields.len() {
            let field = &self.editor.fields[i];
            if field.last != field.text.text {
                numbering_changed |= matches!(
                    field.key.as_str(),
                    "TRACKNUMBER" | "TRACKTOTAL" | "DISCNUMBER" | "DISCTOTAL"
                );
                self.update_input(i);
                changed = true;
            }
        }
        // A missing number can be added after typing a total, or the
        // total cleared after erasing a number. Recheck the visible partner.
        if numbering_changed {
            for i in 0..self.editor.fields.len() {
                let field = &self.editor.fields[i];
                if field.error.is_some()
                    && matches!(
                        field.key.as_str(),
                        "TRACKNUMBER" | "TRACKTOTAL" | "DISCNUMBER" | "DISCTOTAL"
                    )
                    && self
                        .check_field(&field.key, &edit::field_values(&field.key, &field.last))
                        .is_ok()
                {
                    self.update_input(i);
                }
            }
        }
        changed
    }
    pub fn inline(&mut self, i: usize, key: &str, tx: &mut Tx) {
        self.library.select(i, false, false);
        self.refresh();
        self.focus_inline(key, tx);
    }
    fn focus_inline(&mut self, key: &str, tx: &mut Tx) {
        let Some(index) = self
            .editor
            .field(key)
            .filter(|_| self.editor.conflicts == 0)
        else {
            self.editor.inline = None;
            tx.blur();
            return;
        };
        // A text input owns its selection. Select the model even when the
        // next row reuses the same focus key as the previous one.
        let text = &mut self.editor.fields[index].text;
        text.set_selection(0, text.text.len());
        self.editor.inline = Some(key.to_owned());
        tx.focus_when_shown("inline", true);
        tx.scroll_into_view("inline");
        tx.instant();
    }
    pub fn next_inline(&mut self, tx: &mut Tx) {
        self.poll_edits();
        if self.editor.fields.iter().any(|f| f.error.is_some()) {
            return;
        }
        let field = self.editor.inline.take();
        let old = self.library.active;
        self.step(1, false, tx);
        if old != self.library.active
            && let Some(key) = field
        {
            self.focus_inline(&key, tx);
        } else {
            tx.blur();
        }
    }
    fn tag_columns(&self) -> Vec<String> {
        self.prefs
            .columns
            .iter()
            .filter_map(|k| k.tag().map(str::to_string))
            .collect()
    }
    fn table_text(&self, ids: &[usize]) -> Result<String> {
        let keys = self.tag_columns();
        ensure!(
            !keys.is_empty(),
            "Show at least one editable column to copy"
        );
        ensure!(!ids.is_empty(), "Select tracks to copy");
        let mut tsv = String::new();
        for &id in ids {
            let item = self.library.rows[id]
                .shown()
                .context("Wait for the selected tracks to load")?;
            for (n, key) in keys.iter().enumerate() {
                if n != 0 {
                    tsv.push('\t');
                }
                tsv.push_str(&edit::table_cell(&item.tags, key)?);
            }
            tsv.push('\n');
        }
        Ok(tsv)
    }
    pub fn copy_table(&mut self, tx: &mut Tx) {
        self.poll_edits();
        let ids = self.library.chosen();
        match self.table_text(&ids) {
            Ok(tsv) => {
                let count = ids.len();
                tx.copy_then(tsv, move |s: &mut State, result, _| {
                    s.status = match result {
                        Ok(_) => format!("Copied editable columns from {count} tracks"),
                        Err(_) => "Could not write to the clipboard".into(),
                    }
                });
            }
            Err(e) => self.status = e.to_string(),
        }
        tx.instant();
    }
    pub fn paste_table(&mut self, tsv: &str) {
        let keys = self.tag_columns();
        let count = tsv.lines().next().unwrap_or("").split('\t').count();
        let ids = self.library.chosen();
        let result =
            edit::table(tsv, &keys[..count.min(keys.len())], ids.len()).and_then(|values| {
                self.apply_group(&ids, |n, t, p| {
                    for (k, v) in &values[n] {
                        p.put(&t.tags, k, v.clone())?;
                    }
                    Ok(())
                })
            });
        self.status = match result {
            Ok(()) => format!("Pasted {} rows", ids.len()),
            Err(e) => e.to_string(),
        };
    }
}
