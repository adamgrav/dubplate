//! File dialogs and review are snapshots. Edits remain in memory until a
//! verified direct save returns, including when a batch stops partway through.
use crate::{
    State,
    jobs::{Job, Lane},
    prefs,
};
use anyhow::{Context, Result, bail, ensure};
use dubplate_engine::{
    art::{self, Picture},
    media,
    save::{self, Item, Journal, Mode, Phase, Plan, Record},
    tools::Cancel,
};
use rune::{FileDialogOptions, Tx};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Library,
    Review,
    History,
    Convert,
    Drafts,
    Help,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Group {
    #[default]
    Edits,
    Selection,
    Folder,
}
pub struct Line {
    pub count: usize,
    pub source: String,
    pub file: String,
    pub field: String,
    pub before: String,
    pub after: String,
}
pub struct Archive {
    pub files: Vec<PathBuf>,
    pub which: usize,
    pub entries: Vec<Record>,
}
impl Archive {
    fn fetch(base: &Path, which: usize, exact: Option<&Path>) -> Result<Self> {
        let files = save::journals(base)?;
        let which = if let Some(path) = exact {
            files
                .iter()
                .position(|p| p == path)
                .context("Journal moved")?
        } else {
            which
        };
        let entries = if let Some(path) = files.get(which) {
            Journal::open(path)?.into_records()
        } else {
            vec![]
        };
        Ok(Self {
            files,
            which,
            entries,
        })
    }
}
enum Event {
    Lines(Vec<Line>),
    Checked(Plan),
    Progress(String),
    Archive(Archive),
    Written {
        archive: Archive,
        message: String,
        reload: Vec<Refresh>,
        failed: bool,
    },
}
struct Refresh {
    old: PathBuf,
    path: PathBuf,
    track: crate::library::Scanned,
    saved: bool,
}
impl Refresh {
    fn load(old: PathBuf, path: PathBuf, saved: bool) -> Self {
        let track = crate::library::read_one(&path, &Cancel::default());
        Self {
            old,
            path,
            track,
            saved,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Restore,
    Clean,
}
#[derive(Default, PartialEq, Eq)]
pub enum Exit {
    #[default]
    Idle,
    Waiting,
    Ready,
}
/// Files put back in place at launch and the name of an interrupted journal.
pub type Notice = Result<(usize, Option<String>), String>;
#[derive(Default)]
pub struct Operations {
    pub page: Page,
    pub direct: bool,
    pub group: Group,
    pub output: Option<PathBuf>,
    pub lines: Vec<Line>,
    pub grouped: Vec<usize>,
    pub by_file: bool,
    pub needs_conversion: bool,
    pub count: usize,
    pub plan: Option<Plan>,
    pub archive: Option<Archive>,
    pub confirmation: Option<(Action, Option<usize>)>,
    pub error: Option<String>,
    pub message: String,
    pub writing: bool,
    waiting_inputs: bool,
    waiting_queue: bool,
    pub quit: Exit,
    pub revision: u64,
    pub draft_paths: Vec<PathBuf>,
    pub notice_job: Option<Job<Notice>>,
    pub interrupted: Option<String>,
    task: Option<Job<Result<Event>>>,
    pub base: Option<PathBuf>,
}
impl Operations {
    pub fn visible_line(&self, n: usize) -> Option<&Line> {
        self.lines.get(if self.by_file {
            n
        } else {
            *self.grouped.get(n)?
        })
    }
    pub fn setup() -> Self {
        Self {
            base: prefs::data_dir().map(|d| d.join("Operations")),
            ..Self::default()
        }
    }
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
    pub fn cancel(&mut self) {
        if let Some(job) = &self.task {
            job.cancel.cancel();
        }
        self.message = "Stopping after the current file…".into();
    }
    fn reset(&mut self) {
        self.waiting_inputs = false;
        self.waiting_queue = false;
        self.task = None;
        self.error = None;
        self.plan = None;
        self.needs_conversion = false;
        self.confirmation = None;
        self.message.clear();
    }
}

fn describe(p: &Picture) -> String {
    let dimensions = p
        .dimensions()
        .map(|(w, h)| format!("{w} × {h} · "))
        .unwrap_or_default();
    let mime = p
        .mime
        .strip_prefix("image/")
        .unwrap_or(&p.mime)
        .to_ascii_uppercase();
    format!(
        "{dimensions}{mime} · {}",
        crate::library::bytes(p.data.len() as u64)
    )
}
fn lines(items: &[Item], cancel: &Cancel) -> Result<Vec<Line>> {
    // Group by exact tag values, never by abbreviated display strings.
    // Only collapse cover insertions when the destination image is identical.
    #[derive(PartialEq, Eq, Hash)]
    enum Shared<'a> {
        Field(&'a str, Option<&'a Vec<String>>, &'a Vec<String>),
        Artwork(u8, &'a Picture),
    }
    let mut list: Vec<Line> = vec![];
    let mut seen: std::collections::HashMap<Shared<'_>, usize> = std::collections::HashMap::new();
    for item in items {
        cancel.check()?;
        let t = &item.track;
        let file = t
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let change = &item.patch;
        let number = t.get("TRACKNUMBER");
        let title = if number.is_empty() {
            t.title().to_string()
        } else {
            format!("{number}  {}", t.title())
        };
        let mut add = |key, field: &str, before: String, after: String| {
            let count = if let Some(key) = key {
                let first = *seen.entry(key).or_insert(list.len());
                if first < list.len() {
                    list[first].count += 1;
                    0
                } else {
                    1
                }
            } else {
                1
            };
            list.push(Line {
                count,
                source: t.path.display().to_string(),
                file: title.clone(),
                field: field.to_string(),
                before,
                after,
            })
        };
        if let Some(name) = &change.name {
            add(None, "Filename", file.clone(), name.display().to_string());
        }
        for (k, v) in &change.fields {
            add(
                Some(Shared::Field(k, t.tags.get(k), v)),
                k,
                t.tags
                    .get(k)
                    .map(|v| v.join(" · "))
                    .unwrap_or_else(|| "—".into()),
                if v.is_empty() {
                    "Clear".into()
                } else {
                    v.join(" · ")
                },
            );
        }
        let embedded = if change.art.is_empty() {
            vec![]
        } else {
            t.stamp.check(&t.path)?;
            art::embedded(&t.path).with_context(|| format!("Cannot inspect artwork in {file}"))?
        };
        for (&kind, pic) in &change.art {
            let name = match kind {
                3 => "Front",
                4 => "Back",
                5 => "Booklet",
                _ => "Image",
            };
            let images = embedded
                .iter()
                .filter(|p| p.kind == kind)
                .map(describe)
                .collect::<Vec<_>>();
            let before = if images.is_empty() {
                "—".to_owned()
            } else {
                images.join(" / ")
            };
            add(
                pic.as_ref()
                    .filter(|_| images.is_empty())
                    .map(|p| Shared::Artwork(kind, p)),
                &format!("{name} artwork"),
                before,
                pic.as_ref()
                    .map(describe)
                    .unwrap_or_else(|| "Remove".into()),
            );
        }
        if change.is_empty() {
            add(None, "Copy", file.clone(), "No tag changes".into());
        }
    }
    Ok(list)
}

impl State {
    pub fn update_restriction(&self) -> Option<&str> {
        if self.ops.needs_conversion {
            return Some("Some formats can only apply tag edits during conversion.");
        }
        if self.library.demo {
            return Some("The demo album is protected.");
        }
        self.library
            .rows
            .iter()
            .filter(|row| row.edited.is_some())
            .find_map(|row| row.copy_only.as_deref())
    }
    pub fn can_update(&self) -> bool {
        self.update_restriction().is_none()
    }
    pub fn show_review(&mut self, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        self.poll_edits();
        self.transport.pause();
        self.end_comparison(tx);
        self.ops.page = Page::Review;
        self.ops.by_file = false;
        let dirty = self.artwork.pending() || self.library.rows.iter().any(|r| r.edited.is_some());
        self.ops.direct = self.can_update() && dirty;
        self.ops.group = if dirty {
            Group::Edits
        } else {
            Group::Selection
        };
        self.check_plan(tx);
    }
    pub fn exit_review(&mut self, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        if self.editor.confirm_exit {
            self.editor.confirm_exit = false;
            tx.cancel_quit();
        }
        if self.ops.page == Page::Convert {
            self.restore_scroll(tx);
        }
        self.queue.cancel_validation();
        self.ops.page = Page::Library;
        self.ops.draft_paths.clear();
        self.ops.reset();
        self.ops.lines.clear();
        self.ops.archive = None;
        tx.blur();
        tx.instant();
    }
    pub fn waiting_for(&self, group: Group) -> Option<&'static str> {
        if self.artwork.pending() {
            return Some("Waiting for artwork…");
        }
        if group == Group::Selection
            && self.library.priority.is_some()
            && self.library.track().is_none()
        {
            return Some("Reading the selected track…");
        }
        (self.library.scan.is_some()
            && (group != Group::Selection
                || self
                    .library
                    .selected
                    .iter()
                    .any(|&i| self.library.rows[i].track.is_none())))
        .then_some("Waiting for the folder scan…")
    }
    pub fn items(&self, group: Group) -> Result<Vec<Item>> {
        ensure!(
            !self.editor.fields.iter().any(|f| f.error.is_some()),
            "Correct invalid tag values before continuing."
        );
        if let Some(message) = self.waiting_for(group) {
            bail!("{message}");
        }
        if group == Group::Folder {
            ensure!(
                !self.library.cancelled,
                "Reopen the folder to complete its scan, or choose individual tracks."
            );
            ensure!(
                self.library.failed == 0,
                "Some files could not be read. Select the readable tracks to continue."
            );
        }
        let ids = match group {
            Group::Edits => self
                .library
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.edited.is_some() || r.conflict)
                .map(|(i, _)| i)
                .collect(),
            Group::Selection => self.library.chosen(),
            Group::Folder => (0..self.library.rows.len()).collect(),
        };
        ensure!(
            !ids.is_empty(),
            "Choose tracks or stage a change before continuing."
        );
        ids.into_iter()
            .map(|i| {
                let row = &self.library.rows[i];
                let track = row
                    .track
                    .clone()
                    .with_context(|| format!("Cannot read {}", row.name()))?;
                let patch = self.editor.history.patch(&track)?;
                Ok(Item { track, patch })
            })
            .collect()
    }
    pub fn check_plan(&mut self, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        self.ops.reset();
        self.ops.lines.clear();
        self.ops.grouped.clear();
        self.ops.count = 0;
        tx.scroll_to_instant("review-scroll", 0., 0.);
        tx.blur();
        tx.instant();
        self.ops.revision = self.editor.revision;
        if self.editor.fields.iter().any(|f| f.error.is_some()) {
            self.ops.error = Some("Correct the invalid tag values before saving.".into());
            return;
        }
        if self.ops.direct {
            self.ops.group = Group::Edits;
            if !self.can_update() {
                // Pending artwork or a draft loaded late can change eligibility.
                self.ops.direct = false;
            }
        }
        if let Some(message) = self.waiting_for(self.ops.group) {
            self.ops.waiting_inputs = true;
            self.ops.message = message.into();
            return;
        }
        let items = match self.items(self.ops.group) {
            Ok(v) => v,
            Err(e) => {
                self.ops.error = Some(format!("{e:#}"));
                return;
            }
        };
        self.ops.count = items.len();
        self.ops.needs_conversion = items.iter().any(|i| {
            (!i.patch.art.is_empty() || !i.patch.fields.is_empty())
                && !dubplate_engine::tag::supported(&i.track)
        });
        if self.ops.needs_conversion {
            self.ops.direct = false;
        }
        let reading = self.queue.sources();
        let mode = if self.ops.needs_conversion {
            None
        } else if self.ops.direct {
            if items
                .iter()
                .any(|i| reading.contains(&(i.track.stamp.device, i.track.stamp.inode)))
            {
                self.ops.waiting_queue = true;
                self.ops.message =
                    "Waiting for conversion to finish reading these originals…".into();
                None
            } else {
                Some(Mode::Update)
            }
        } else {
            self.ops.output.clone().map(Mode::Copies)
        };
        if self.ops.needs_conversion {
            self.ops.message = "This selection includes read-only tags. Convert to a format that supports your edits.".into();
        } else if mode.is_some() {
            self.ops.message =
                "Checking metadata, source files, permissions, names and available space…".into();
        } else if !self.ops.waiting_queue {
            self.ops.message = "Choose a destination for new files.".into();
        }
        self.ops.task = Some(Job::launch(Lane::Preview, &self.wake, move |out| {
            let review = lines(&items, &out.cancel).map(Event::Lines);
            let ok = review.is_ok();
            if out.send(review)
                && ok
                && let Some(mode) = mode
            {
                out.send(Plan::build(items, mode, &out.cancel).map(Event::Checked));
            }
        }));
    }
    pub fn choose_copies(&mut self, tx: &mut Tx) {
        tx.open_folder(
            FileDialogOptions {
                title: "Choose a folder for tagged copies".into(),
                ..Default::default()
            },
            |s: &mut State, result, tx| match result {
                Ok(Some(folder)) => {
                    s.ops.output = Some(folder);
                    s.ops.direct = false;
                    s.check_plan(tx);
                }
                Err(e) => s.ops.error = Some(e.to_string()),
                _ => {}
            },
        );
    }
    pub fn write_review(&mut self, tx: &mut Tx) {
        if self.ops.writing || self.ops.page != Page::Review {
            return;
        }
        if self.ops.revision != self.editor.revision {
            self.check_plan(tx);
            return;
        }
        let Some(plan) = self.ops.plan.take() else {
            return;
        };
        let Some(base) = self.ops.base.clone() else {
            self.ops.error = Some("Missing local journal directory".into());
            return;
        };
        if plan.update {
            self.release_files();
        }
        self.ops.writing = true;
        self.ops.message = "Preparing verified files…".into();
        self.ops.task = Some(Job::launch(Lane::Output, &self.wake, move |out| {
            let update = plan.update;
            let count = plan.steps.len();
            let result = (|| -> Result<Event> {
                let result = save::run(plan, &base, &out.cancel, |r| {
                    let name = r.source.file_name().unwrap_or_default().to_string_lossy();
                    if r.phase == Phase::Staging {
                        out.send(Ok(Event::Progress(format!(
                            "Verifying {} / {count}   ·   {name}",
                            r.index + 1
                        ))));
                    }
                })?;
                let n = result.completed.len();
                let failed = result.error.is_some();
                let message = match result.error {
                    Some(e) => format!("{n} of {count} finished. {e}"),
                    None if update => format!("Saved {n} tracks. Originals retained for recovery."),
                    None => format!(
                        "Exported {n} verified copies. Source files and drafts are unchanged."
                    ),
                };
                let archive = Archive::fetch(&base, 0, Some(&result.journal))?;
                let reload = if update {
                    result
                        .completed
                        .into_iter()
                        .map(|(old, path)| Refresh::load(old, path, true))
                        .collect()
                } else {
                    vec![]
                };
                Ok(Event::Written {
                    archive,
                    message,
                    reload,
                    failed,
                })
            })();
            out.finish(result);
        }));
        tx.instant();
    }
}

impl State {
    pub fn history_page(&mut self, tx: &mut Tx) {
        self.load_journal(0, tx)
    }
    pub fn load_journal(&mut self, which: usize, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        self.transport.pause();
        self.end_comparison(tx);
        self.ops.page = Page::History;
        self.ops.reset();
        self.ops.archive = None;
        tx.blur();
        tx.scroll_to_instant("activity-scroll", 0., 0.);
        tx.instant();
        let Some(base) = self.ops.base.clone() else {
            return;
        };
        self.ops.message = "Reading operations…".into();
        self.ops.task = Some(Job::launch(Lane::Preview, &self.wake, move |out| {
            out.send(Archive::fetch(&base, which, None).map(Event::Archive));
        }));
    }
    pub fn extract_retained(&mut self, index: usize, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        let Some(archive) = &self.ops.archive else {
            return;
        };
        let Some(entry) = archive.entries.get(index).filter(|r| r.can_extract()) else {
            return;
        };
        let Some(journal) = archive.files.get(archive.which).cloned() else {
            return;
        };
        let Some(base) = self.ops.base.clone() else {
            return;
        };
        let ext = media::extension(&entry.source);
        let stem = entry
            .source
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy();
        let identity = entry.retained;
        tx.save_file(
            FileDialogOptions {
                title: "Export retained version".into(),
                file_name: Some(format!("{stem} (recovered).{ext}")),
                filters: vec![("Audio".into(), vec![ext])],
                ..Default::default()
            },
            move |s: &mut State, result, tx| {
                let path = match result {
                    Ok(Some(path)) => path,
                    Ok(None) => return,
                    Err(e) => {
                        s.ops.error = Some(e.to_string());
                        return;
                    }
                };
                if s.ops.writing || s.ops.page != Page::History {
                    return;
                }
                s.ops.error = None;
                s.ops.message = "Verifying a separate copy of the retained version…".into();
                s.ops.writing = true;
                s.ops.task = Some(Job::launch(Lane::Output, &s.wake, move |out| {
                    let result = (|| -> Result<Event> {
                        let mut j = Journal::open(&journal)?;
                        ensure!(
                            j.records.get(index).is_some_and(|r| r.retained == identity),
                            "Retained file changed. Refresh History."
                        );
                        let copy = j.extract(index, &path, &out.cancel)?;
                        drop(j);
                        Ok(Event::Written {
                            archive: Archive::fetch(&base, 0, Some(&journal))?,
                            failed: false,
                            message: format!("Verified recovered copy at {}", copy.display()),
                            reload: Vec::new(),
                        })
                    })();
                    out.finish(result);
                }));
                tx.instant();
            },
        );
    }
    pub fn confirm_recovery(&mut self, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        let Some((action, index)) = self.ops.confirmation.take() else {
            return;
        };
        let Some(archive) = &self.ops.archive else {
            return;
        };
        let reading = self.queue.sources();
        if action == Action::Restore
            && archive.entries.iter().any(|r| {
                index.is_none_or(|i| i == r.index)
                    && r.can_restore()
                    && r.installed
                        .or(r.prepared)
                        .is_some_and(|stamp| reading.contains(&(stamp.device, stamp.inode)))
            })
        {
            self.ops.error =
                Some("An active conversion uses these tracks. Restore after it finishes.".into());
            return;
        }
        let Some(path) = archive.files.get(archive.which).cloned() else {
            return;
        };
        let Some(base) = self.ops.base.clone() else {
            return;
        };
        self.release_files();
        self.ops.writing = true;
        self.ops.error = None;
        self.ops.message = "Checking file identities…".into();
        self.ops.task = Some(Job::launch(Lane::Output, &self.wake, move |out| {
            let result = (|| -> Result<Event> {
                let mut j = Journal::open(&path)?;
                let mut count = 0;
                let mut reload = vec![];
                let mut failed = None;
                for i in 0..j.records.len() {
                    if index.is_some_and(|x| x != i) {
                        continue;
                    }
                    if out.cancel.cancelled() {
                        failed = Some("Cancelled".to_string());
                        break;
                    }
                    let r = j.records[i].clone();
                    let result = match action {
                        Action::Restore if r.can_restore() => j.restore(i),
                        Action::Clean if r.can_clean() => j.cleanup(i),
                        _ if index.is_some() => {
                            bail!("Recovery status changed. Reload the operation.")
                        }
                        _ => continue,
                    };
                    if let Err(e) = result {
                        failed = Some(format!("{e:#}"));
                        break;
                    }
                    if action == Action::Restore {
                        reload.push(Refresh::load(r.destination, r.source, false));
                    }
                    count += 1;
                }
                drop(j);
                let archive = Archive::fetch(&base, 0, Some(&path))?;
                let message = if let Some(error) = &failed {
                    format!("Stopped after {count} files. {error}")
                } else if action == Action::Restore {
                    format!(
                        "Restored {count} originals. Displaced edits are retained until cleanup."
                    )
                } else {
                    format!("Removed {count} retained files.")
                };
                Ok(Event::Written {
                    archive,
                    message,
                    reload,
                    failed: failed.is_some(),
                })
            })();
            out.finish(result);
        }));
        tx.instant();
    }
    /// Windows can’t replace a file that a decoder has open.
    fn release_files(&mut self) {
        if !cfg!(windows) {
            return;
        }
        self.transport.pause();
        if self.inspect.busy() {
            self.inspect = Default::default();
        }
        if let Some(r) = &mut self.scope.reference {
            r.view.cancel();
        }
        if let Some(d) = &mut self.scope.difference {
            d.cancel();
        }
    }
    fn reload_published(&mut self, rows: Vec<Refresh>) {
        if rows.is_empty() {
            if cfg!(windows) {
                // Resume an analysis that made way for the save.
                self.refresh();
            }
            return;
        }
        let mut changed = vec![];
        for item in rows {
            if item.saved {
                self.editor.history.saved(&item.old);
                changed.push(item.old.clone());
            }
            for root in &mut self.library.roots {
                if *root == item.old {
                    root.clone_from(&item.path);
                }
            }
            if let Some(i) = self
                .library
                .index
                .remove(&item.old)
                .or_else(|| self.library.index.remove(&item.path))
            {
                let row = &mut self.library.rows[i];
                row.path = item.path.clone();
                row.edited = None;
                row.error = None;
                row.conflict = false;
                self.library.index.insert(item.path, i);
                match item.track {
                    Ok((t, restriction)) => {
                        row.copy_only = restriction;
                        row.track = Some(t);
                    }
                    Err(msg) => {
                        row.track = None;
                        row.error = Some(msg);
                    }
                }
                row.sync(&self.editor.history);
            }
        }
        self.library.bytes = self
            .library
            .rows
            .iter()
            .filter_map(|r| r.track.as_ref())
            .map(|t| t.stamp.size)
            .sum();
        self.sync_paths(changed, false);
        self.library.rebuild();
        self.inspect = Default::default();
        self.scope.reference = None;
        self.scope.difference = None;
        self.scope.range = None;
        self.editor.bind(&self.library, true);
        self.refresh();
    }
    pub fn poll_ops(&mut self, tx: &mut Tx) -> bool {
        let busy = self.ops.busy();
        let mut changed = false;
        for result in Job::drain(&mut self.ops.task, 32) {
            changed = true;
            match result {
                Err(e) => {
                    self.ops.writing = false;
                    self.ops.message.clear();
                    self.ops.error = Some(format!("{e:#}"));
                    if cfg!(windows) {
                        self.refresh();
                    }
                }
                Ok(Event::Lines(rows)) => {
                    self.ops.grouped = (0..rows.len()).filter(|&i| rows[i].count > 0).collect();
                    self.ops.lines = rows;
                }
                Ok(Event::Checked(plan)) => {
                    self.ops.message = format!(
                        "{} tracks   ·   {} estimated space",
                        plan.steps.len(),
                        crate::library::bytes(plan.bytes)
                    );
                    self.ops.plan = Some(plan);
                }
                Ok(Event::Progress(msg)) => self.ops.message = msg,
                Ok(Event::Archive(archive)) => {
                    if let Some(name) = &self.ops.interrupted
                        && archive
                            .files
                            .get(archive.which)
                            .is_some_and(|p| p.file_name().is_some_and(|n| n == name.as_str()))
                    {
                        self.prefs.reviewed = self.ops.interrupted.take();
                    }
                    self.ops.archive = Some(archive);
                    self.ops.message.clear();
                }
                Ok(Event::Written {
                    archive,
                    message,
                    failed,
                    reload,
                }) => {
                    self.ops.writing = false;
                    self.ops.archive = Some(archive);
                    self.ops.page = Page::History;
                    self.ops.lines.clear();
                    self.ops.message = message.clone();
                    self.ops.error = failed.then_some(message.clone());
                    self.status = message;
                    self.reload_published(reload);
                    self.browser.refresh(&self.wake);
                    tx.scroll_to_instant("activity-scroll", 0., 0.);
                }
            }
        }
        if busy && !self.ops.busy() && self.ops.writing {
            self.ops.writing = false;
            self.ops.error = Some("Operation stopped. Open History to check the journal.".into());
        }
        if self.ops.page == Page::Review
            && !self.ops.writing
            && (self.editor.revision != self.ops.revision
                || self.ops.waiting_inputs && self.waiting_for(self.ops.group).is_none()
                || self.ops.waiting_queue && !self.queue.running)
        {
            self.check_plan(tx);
            changed = true;
        }
        if self.ops.quit == Exit::Waiting
            && !self.ops.writing
            && !self.queue.running
            && !self.artwork.pending()
            && !self.editor.saving()
        {
            self.ops.quit = Exit::Ready;
            tx.request_quit();
        }
        changed || busy != self.ops.busy()
    }
}
