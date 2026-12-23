use crate::{
    State,
    jobs::{Job, Lane},
};
use anyhow::{Context, Result, ensure};
use dubplate_engine::{
    edit::{self, Case},
    media::{Tags, Track},
    template::Template,
    tools::Cancel,
};
use rune::{TextEdit, Tx};
use std::collections::BTreeSet;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Number,
    Rename,
    Parse,
    Replace,
    Case,
    Paste,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Options {
    mode: Mode,
    total: Option<String>,
    key: String,
    text: String,
    replacement: String,
    regex: bool,
    case: bool,
    transform: Case,
    revision: u64,
    ids: Vec<usize>,
}
pub struct Change {
    pub before: String,
    pub after: String,
    name: Option<PathBuf>,
    fields: Tags,
}
pub struct Batch {
    pub active: bool,
    pub mode: Mode,
    pub set_total: bool,
    pub total: TextEdit,
    pub field: TextEdit,
    pub input: TextEdit,
    pub replacement: TextEdit,
    pub regex: bool,
    pub case: bool,
    pub transform: Case,
    pub changes: Vec<Change>,
    pub error: Option<String>,
    task: Option<Job<Result<Vec<Change>>>>,
    plan: Option<Options>,
}
impl Default for Batch {
    fn default() -> Self {
        Self {
            active: false,
            mode: Mode::Number,
            set_total: false,
            total: TextEdit::new(""),
            field: TextEdit::new("TITLE"),
            input: TextEdit::new("1"),
            replacement: TextEdit::new("2"),
            regex: false,
            case: false,
            transform: Case::Clean,
            changes: vec![],
            error: None,
            task: None,
            plan: None,
        }
    }
}
impl Batch {
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
    pub fn choose(&mut self, mode: Mode) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.set_total = false;
        self.total = TextEdit::new("");
        let (key, a, b) = match mode {
            Mode::Number => ("TITLE", "1", "2"),
            Mode::Replace | Mode::Case => ("TITLE", "", ""),
            Mode::Rename | Mode::Parse => ("TITLE", "{track:02} - {title}", ""),
            Mode::Paste => ("TRACKNUMBER TITLE ARTIST", "", ""),
        };
        self.field = TextEdit::new(key);
        self.input = TextEdit::new(a);
        self.replacement = TextEdit::new(b);
        self.invalidate();
    }
    pub fn invalidate(&mut self) {
        self.changes.clear();
        self.task = None;
        self.error = None;
        self.plan = None;
    }
}
fn preview(opts: Options, tracks: &[Track], cancel: &Cancel) -> Result<Vec<Change>> {
    ensure!(!tracks.is_empty(), "Choose tracks in the table");
    let template = if matches!(opts.mode, Mode::Rename | Mode::Parse) {
        Some(Template::parse(&opts.text)?)
    } else {
        None
    };
    let fields = match opts.mode {
        Mode::Number => {
            let mut rows = edit::number(
                tracks,
                opts.text.parse().context("Enter a starting number")?,
                opts.replacement.parse().context("Choose 1–5 digits")?,
            )?;
            match opts.total.as_deref().map(str::trim) {
                None => {
                    for row in &mut rows {
                        row.remove("TRACKTOTAL");
                    }
                }
                Some("") => {}
                Some(n) => {
                    let total: u16 = n
                        .parse()
                        .context("Use a total from 1 to 65535, or leave it blank for Auto.")?;
                    for row in &mut rows {
                        let last: u16 = row["TRACKTOTAL"][0].parse()?;
                        ensure!(
                            total >= last,
                            "Total must be at least {last} to include the last track."
                        );
                        row.insert("TRACKTOTAL".into(), vec![total.to_string()]);
                    }
                }
            }
            rows
        }
        Mode::Paste => edit::table(
            &opts.text,
            &opts
                .key
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
            tracks.len(),
        )?,
        Mode::Replace => edit::replace(
            tracks,
            &opts.key,
            &opts.text,
            &opts.replacement,
            opts.regex,
            opts.case,
        )?,
        Mode::Case => tracks
            .iter()
            .map(|t| {
                let mut tags = Tags::new();
                if let Some(v) = t.tags.get(&opts.key) {
                    tags.insert(
                        opts.key.clone(),
                        v.iter()
                            .map(|s| edit::transform(s, opts.transform))
                            .collect(),
                    );
                }
                tags
            })
            .collect(),
        _ => vec![Tags::new(); tracks.len()],
    };
    let mut changes = Vec::new();
    let mut destinations = BTreeSet::new();
    for (t, mut fields) in tracks.iter().zip(fields) {
        cancel.check()?;
        let filename = t
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let mut name = None;
        let before;
        let after;
        if let Some(pattern) = &template
            && opts.mode == Mode::Rename
        {
            let extension = t
                .path
                .extension()
                .and_then(|ext| ext.to_str())
                .context("Unsupported file extension")?;
            let relative = pattern.render(t, extension)?;
            let target = t.path.with_file_name(&relative);
            ensure!(
                destinations.insert(edit::collision_key(&target)),
                "Duplicate name: {}",
                relative.display()
            );
            before = filename;
            after = relative.display().to_string();
            name = Some(relative);
        } else {
            if let Some(pattern) = &template {
                fields = pattern.extract(t)?;
            }
            let rules = edit::FieldRules::for_tracks([t]);
            for (k, v) in &fields {
                rules.check(k, v)?;
            }
            rules.check_numbering(&t.tags, &fields)?;
            fields.retain(|k, v| t.tags.get(k).map(Vec::as_slice).unwrap_or_default() != v);
            let format = |k: &str, v: &[String]| {
                format!(
                    "{k}  {}",
                    if v.is_empty() {
                        "—".to_string()
                    } else {
                        v.join("; ")
                    }
                )
            };
            before = if opts.mode == Mode::Parse || fields.is_empty() {
                filename
            } else {
                fields
                    .keys()
                    .map(|k| format(k, t.tags.get(k).map(Vec::as_slice).unwrap_or_default()))
                    .collect::<Vec<_>>()
                    .join("   ·   ")
            };
            after = if fields.is_empty() {
                "Unchanged".into()
            } else {
                fields
                    .iter()
                    .map(|(k, v)| format(k, v))
                    .collect::<Vec<_>>()
                    .join("   ·   ")
            };
        }
        changes.push(Change {
            before,
            after,
            name,
            fields,
        });
    }
    Ok(changes)
}
impl State {
    pub fn batch_open(&mut self, tx: &mut Tx) {
        self.batch.active = !self.batch.active;
        self.batch.set_total = false;
        self.batch.total = TextEdit::new("");
        self.batch.invalidate();
        self.layout = crate::Layout::Split;
        self.editor.inline = None;
        tx.blur();
        tx.instant();
    }
    fn batch_options(&self) -> Options {
        let b = &self.batch;
        Options {
            mode: b.mode,
            total: b.set_total.then(|| b.total.text.clone()),
            key: b.field.text.trim().to_ascii_uppercase(),
            text: b.input.text.clone(),
            replacement: b.replacement.text.clone(),
            regex: b.regex,
            case: b.case,
            transform: b.transform,
            ids: self.library.chosen(),
            revision: self.editor.revision,
        }
    }
    pub fn poll_batch(&mut self) -> bool {
        if !self.batch.active {
            return false;
        }
        let opts = self.batch_options();
        let mut changed = false;
        if self.batch.plan.as_ref() != Some(&opts) {
            let mut tracks = Vec::with_capacity(opts.ids.len());
            self.batch.invalidate();
            for &i in &opts.ids {
                let Some(t) = self.library.rows[i].shown() else {
                    self.batch.error = Some("Wait for tags or omit unreadable tracks".into());
                    return false;
                };
                tracks.push(t.clone());
            }
            self.batch.plan = Some(opts.clone());
            self.batch.task = Some(Job::launch(Lane::Preview, &self.wake, move |out| {
                crate::jobs::debounce(70);
                if !out.cancel.cancelled() {
                    out.send(preview(opts, &tracks, &out.cancel));
                }
            }));
            changed = true;
        }
        let busy = self.batch.busy();
        for result in Job::drain(&mut self.batch.task, 8) {
            match result {
                Ok(changes) => self.batch.changes = changes,
                Err(e) => self.batch.error = Some(format!("{e:#}")),
            }
            changed = true;
        }
        changed || busy != self.batch.busy()
    }
    pub fn stage_batch(&mut self, tx: &mut Tx) {
        let opts = self.batch_options();
        if self.batch.plan.as_ref() != Some(&opts)
            || self.batch.changes.is_empty()
            || self.batch.error.is_some()
        {
            return;
        }
        let changes = std::mem::take(&mut self.batch.changes);
        let result = self.apply_group(&opts.ids, |i, t, patch| {
            let change = &changes[i];
            if let Some(name) = &change.name {
                patch.rename(&t.path, name.clone())?;
            }
            for (key, v) in &change.fields {
                patch.put(&t.tags, key, v.clone())?;
            }
            Ok(())
        });
        if let Err(e) = result {
            self.batch.error = Some(e.to_string());
            return;
        }
        self.batch_open(tx);
        self.status = format!(
            "Applied to {} drafts · {} to undo",
            changes.len(),
            crate::ui::keys("⌘Z")
        );
    }
}
