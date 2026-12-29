use crate::{
    State,
    jobs::{Job, Lane},
    operations::{Group, Page},
};
use dubplate_engine::convert::{self, Format, Plan, Progress, Settings};
use dubplate_engine::{
    media::{self, Stamp, Track},
    save::Item,
};
use rune::{FileDialogOptions, TextEdit, Tx};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Debug)]
pub enum Status {
    Preview,
    Pending,
    Progress(Progress),
    Complete(Stamp),
    Stale(Stamp, &'static str),
    Error(String),
    Cancelled,
}
impl Status {
    pub fn label(&self) -> String {
        match self {
            Self::Preview => "Preview".into(),
            Self::Pending => "Waiting".to_owned(),
            Self::Progress(Progress::Encoding(f)) => format!("Encoding  {:.0}%", 100. * f),
            Self::Progress(Progress::Checking) => "Checking audio".into(),
            Self::Progress(Progress::Transferring) => "Metadata".into(),
            Self::Complete(_) => "Verified".into(),
            Self::Stale(_, reason) => (*reason).into(),
            Self::Error(e) => e.clone(),
            Self::Cancelled => "Cancelled".into(),
        }
    }
}
enum InspectOutput {
    Refresh,
    Reveal(usize),
    Compare(usize),
}
enum Validation {
    Statuses(Vec<(usize, Status)>),
    Pair(Box<Result<(Track, Track), String>>),
    Reveal(PathBuf),
}
pub const PRESETS: [(&str, &str, Format); 5] = [
    ("everyday", "Everyday", Format::Aac),
    ("efficient", "Efficient", Format::Opus),
    ("compatible", "Legacy", Format::Mp3),
    ("archive", "Lossless", Format::Flac),
    ("studio", "Editing", Format::Wav),
];
pub type Sizes = [Result<Option<u64>, String>; PRESETS.len()];
enum Event {
    Sizes(Sizes),
    Preview(Result<Vec<convert::Task>, String>),
    Ready(Result<Arc<Plan>, String>),
    Update(usize, Status),
    End,
}
#[derive(Default)]
pub struct Queue {
    pub preset_edit: Option<PresetEdit>,
    pub preset_name: TextEdit,
    pub folder: Option<PathBuf>,
    pub pattern: TextEdit,
    pub group: Group,
    metadata_choice: Option<convert::Metadata>,
    pub plan: Option<Arc<Plan>>,
    preview: Vec<convert::Task>,
    pub statuses: Vec<Status>,
    pub estimate: convert::Estimate,
    pub sizes: Option<Sizes>,
    pub error: Option<String>,
    pub running: bool,
    pub finished: bool,
    last: Option<(Arc<Plan>, Vec<Status>)>,
    pub original: Option<Item>,
    validation: Option<Job<Validation>>,
    task: Option<Job<Event>>,
    checked: Option<(Settings, Group, u64, Option<&'static str>)>,
}
pub enum PresetEdit {
    Save,
    Remove(String),
}
impl Queue {
    pub fn previous(&self) -> bool {
        self.last.is_some()
    }
    pub fn checking(&self) -> bool {
        self.validation.is_some()
    }
    pub fn cancel_validation(&mut self) {
        self.validation = None;
    }
    fn save_results(&mut self) {
        if self.finished
            && let Some(plan) = self.plan.take()
        {
            self.last = Some((plan, std::mem::take(&mut self.statuses)));
        }
    }
    pub fn retryable(&self) -> bool {
        self.statuses
            .iter()
            .any(|v| matches!(v, Status::Error(_) | Status::Cancelled))
    }
    // A verification result describes one file identity. Recheck both
    // endpoints on return to the window and before following either link.
    fn validate_results(&mut self, wake: &rune::Waker, action: InspectOutput) {
        let Some(plan) = self.plan.clone() else {
            return;
        };
        let single = match action {
            InspectOutput::Refresh => None,
            InspectOutput::Reveal(i) | InspectOutput::Compare(i) => Some(i),
        };
        let entries = self
            .statuses
            .iter()
            .enumerate()
            .filter(|(i, _)| single.is_none_or(|n| n == *i))
            .filter_map(|(i, s)| match s {
                Status::Complete(stamp) | Status::Stale(stamp, _) => Some((i, *stamp)),
                _ => None,
            })
            .collect::<Vec<_>>();
        if entries.is_empty() {
            return;
        }
        self.validation = Some(Job::launch(Lane::Preview, wake, move |out| {
            let mut updates = Vec::new();
            for (i, stamp) in entries {
                if out.cancel.cancelled() {
                    return;
                }
                let task = &plan.tasks[i];
                let original = &task.item.track;
                let state = match Stamp::read(&task.target) {
                    Err(_) => Status::Stale(stamp, "Output unavailable"),
                    Ok(file) if file != stamp => Status::Stale(stamp, "Output changed"),
                    Ok(_) if original.stamp.check(&original.path).is_err() => {
                        Status::Stale(stamp, "Source changed")
                    }
                    _ => Status::Complete(stamp),
                };
                if single.is_some() && matches!(state, Status::Complete(_)) {
                    match action {
                        InspectOutput::Compare(_) => {
                            let result = media::read(&task.target, &out.cancel)
                                .and_then(|b| {
                                    stamp.check(&task.target)?;
                                    original.stamp.check(&original.path)?;
                                    Ok((original.clone(), b))
                                })
                                .map_err(|e| format!("Cannot compare these files. {e:#}"));
                            out.send(Validation::Pair(Box::new(result)));
                        }
                        InspectOutput::Reveal(_) => {
                            out.send(Validation::Reveal(task.target.clone()));
                        }
                        _ => {}
                    }
                    return;
                }
                updates.push((i, state));
            }
            out.send(Validation::Statuses(updates));
        }));
    }

    pub fn tasks(&self) -> &[convert::Task] {
        self.plan.as_ref().map_or(&self.preview, |p| &p.tasks)
    }
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
    pub fn stop(&self) {
        if let Some(j) = &self.task {
            j.cancel.cancel();
        }
    }
    pub fn reset(&mut self) {
        if self.running {
            return;
        }
        self.cancel_validation();
        self.checked = None;
        self.task = None;
        self.error = None;
        self.finished = false;
        self.statuses.clear();
        self.estimate = Default::default();
        self.sizes = None;
        self.preview.clear();
        self.plan = None;
    }
    pub fn sources(&self) -> std::collections::HashSet<(u64, u64)> {
        if !self.running {
            return Default::default();
        }
        self.plan
            .iter()
            .flat_map(|p| &p.tasks)
            .zip(&self.statuses)
            .filter(|(_, status)| matches!(status, Status::Pending | Status::Progress(_)))
            .map(|(task, _)| (task.item.track.stamp.device, task.item.track.stamp.inode))
            .collect()
    }
    pub fn completed(&self) -> usize {
        self.statuses
            .iter()
            .filter(|v| matches!(v, Status::Complete(_)))
            .count()
    }
    pub fn summary(&self) -> String {
        let count = self.statuses.len();
        let files = if count == 1 {
            "1 file".to_owned()
        } else {
            format!("{count} files")
        };
        if self.running {
            let progress = self
                .statuses
                .iter()
                .find(|status| matches!(status, Status::Progress(_)))
                .map(|s| s.label())
                .unwrap_or_default();
            format!("{} / {count} verified   ·   {progress}", self.completed())
        } else if self.finished {
            let failed = self
                .statuses
                .iter()
                .filter(|v| matches!(v, Status::Error(_)))
                .count();
            let stale = self
                .statuses
                .iter()
                .filter(|v| matches!(v, Status::Stale(..)))
                .count();
            let cancelled = self
                .statuses
                .iter()
                .filter(|v| matches!(v, Status::Cancelled))
                .count();
            let mut msg = format!("{} verified", self.completed());
            for (n, title) in [
                (stale, "unavailable"),
                (failed, "failed"),
                (cancelled, "cancelled"),
            ] {
                if n > 0 {
                    msg.push_str(&format!("   ·   {n} {title}"));
                }
            }
            msg
        } else if self.busy() && self.folder.is_none() {
            "Previewing filenames…".into()
        } else if self.busy() {
            "Checking names and disk space…".into()
        } else if self.folder.is_none() {
            format!("{files}   ·   Choose a folder to check available space and existing names.")
        } else {
            format!("{files}   ·   Originals will stay in place")
        }
    }
}
impl State {
    pub fn conversion_settings(&self) -> Settings {
        let mut settings = self.prefs.encoding.clone();
        settings.template = self.queue.pattern.text.clone();
        settings
    }
    pub fn load_conversion(&mut self, settings: Settings) {
        self.queue.metadata_choice = Some(settings.metadata);
        self.queue.pattern = TextEdit::new(&settings.template);
        self.prefs.encoding = settings;
    }
    pub fn cancel_preset_edit(&mut self, tx: &mut Tx) {
        self.queue.preset_edit = None;
        self.queue.preset_name = TextEdit::default();
        tx.blur();
        tx.instant();
    }
    pub fn set_format(&mut self, format: convert::Format) {
        let settings = &mut self.prefs.encoding;
        // A trip through an audio-only container must not silently turn
        // metadata sharing back on when switching to a tagged format.
        if settings.format.tags() {
            self.queue.metadata_choice = Some(settings.metadata);
        }
        settings.switch(format);
        if format.tags()
            && let Some(previous) = self.queue.metadata_choice
        {
            settings.metadata = previous;
        }
    }
    pub fn show_queue(&mut self, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        if self.scope.conversion.is_none() {
            self.remember_scroll(tx);
        }
        self.end_comparison(tx);
        self.poll_edits();
        self.transport.pause();
        self.ops.page = Page::Convert;
        if !self.queue.running {
            let finished = self.queue.finished;
            self.new_conversion(tx);
            if finished {
                self.queue.folder = None;
                self.status.clear();
            }
            self.queue.pattern = TextEdit::new(&self.prefs.encoding.template);
            self.queue.group = Group::Selection;
        }
        tx.blur();
        tx.instant();
    }
    pub fn choose_target(&mut self, tx: &mut Tx) {
        tx.open_folder(
            FileDialogOptions {
                title: "Choose conversion destination".into(),
                ..Default::default()
            },
            |s: &mut State, result, _| match result {
                Ok(Some(folder)) => {
                    s.queue.reset();
                    s.queue.folder = Some(folder);
                }
                Err(e) => s.queue.error = Some(e.to_string()),
                _ => {}
            },
        );
    }
    fn check_queue(&mut self) -> bool {
        if self.ops.page != Page::Convert || self.queue.running || self.queue.finished {
            return false;
        }
        let settings = self.conversion_settings();
        let group = self.queue.group;
        let key = (
            settings.clone(),
            group,
            self.editor.revision,
            self.waiting_for(group),
        );
        if self.queue.checked.as_ref() == Some(&key) {
            return false;
        }
        self.queue.reset();
        self.queue.checked = Some(key);
        let folder = self.queue.folder.clone();
        let items = match self
            .queue
            .original
            .clone()
            .map_or_else(|| self.items(group), |item| Ok(vec![item]))
        {
            Ok(items) => items,
            Err(e) => {
                self.queue.error = Some(e.to_string());
                return true;
            }
        };
        self.queue.task = Some(Job::launch(Lane::Preview, &self.wake, move |out| {
            crate::jobs::debounce(100);
            if !out.cancel.cancelled() {
                let sizes = PRESETS.map(|(_, _, format)| {
                    let mut preset = Settings::default();
                    preset.switch(format);
                    preset
                        .estimated_size(&items, &out.cancel)
                        .map_err(|e| e.to_string())
                });
                if out.cancel.cancelled() {
                    return;
                }
                out.send(Event::Sizes(sizes));
                let event = if let Some(folder) = folder {
                    Event::Ready(
                        Plan::build(items, &folder, settings, &out.cancel)
                            .map(Arc::new)
                            .map_err(|e| format!("{e:#}")),
                    )
                } else {
                    Event::Preview(
                        convert::preview(items, &settings, &out.cancel)
                            .map_err(|e| format!("{e:#}")),
                    )
                };
                out.send(event);
            }
        }));
        true
    }
    pub fn allow_lossless_once(&mut self) {
        if self.queue.running
            || self.queue.finished
            || self.queue.preset_edit.is_some()
            || self.check_queue()
        {
            return;
        }
        if let Some(plan) = &mut self.queue.plan {
            Arc::make_mut(plan).allow_lossless_for_this_plan();
        }
    }

    pub fn start_queue(&mut self) {
        if self.queue.running
            || self.queue.finished
            || self.queue.preset_edit.is_some()
            || self.check_queue()
        {
            return;
        }
        self.run_pending();
    }
    pub fn retry_queue(&mut self) {
        if self.ops.writing || self.queue.running || !self.queue.finished {
            return;
        }
        for status in &mut self.queue.statuses {
            if matches!(status, Status::Error(_) | Status::Cancelled) {
                *status = Status::Pending;
            }
        }
        self.run_pending();
    }
    fn run_pending(&mut self) {
        let Some(plan) = self.queue.plan.clone() else {
            return;
        };
        if plan.needs_lossless_override() {
            return;
        }
        // Reuse the reviewed sources, drafts and destinations even if the
        // user browsed elsewhere. convert() rechecks each source and target.
        let pending: Vec<_> = self
            .queue
            .statuses
            .iter()
            .enumerate()
            .filter_map(|(i, s)| matches!(s, Status::Pending).then_some(i))
            .collect();
        if pending.is_empty() {
            return;
        }
        self.prefs.encoding = plan.settings.clone();
        self.queue.error = None;
        self.queue.finished = false;
        self.queue.cancel_validation();
        self.queue.running = true;
        self.queue.task = Some(Job::launch(Lane::Conversion, &self.wake, move |out| {
            for i in pending {
                let task = &plan.tasks[i];
                if out.cancel.cancelled() {
                    break;
                }
                let mut last = Instant::now();
                let result = convert::convert_verified(&plan, task, &out.cancel, |progress| {
                    if !matches!(progress,Progress::Encoding(f) if f>0.)
                        || last.elapsed().as_millis() >= 100
                    {
                        out.send(Event::Update(i, Status::Progress(progress)));
                        last = Instant::now();
                    }
                });
                let status = match result {
                    Ok(stamp) => Status::Complete(stamp),
                    Err(_) if out.cancel.cancelled() => Status::Cancelled,
                    Err(e) => Status::Error(format!("{e:#}")),
                };
                out.finish(Event::Update(i, status));
            }
            out.finish(Event::End);
        }));
    }
    pub fn last_results(&mut self, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        if self.queue.running {
            self.show_queue(tx);
            return;
        }
        self.end_comparison(tx);
        self.transport.pause();
        if !self.queue.finished {
            let Some((plan, statuses)) = self.queue.last.take() else {
                return;
            };
            self.queue.reset();
            self.queue.preset_edit = None;
            self.queue.statuses = statuses;
            self.queue.estimate = convert::Estimate::from_tasks(&plan.tasks);
            self.queue.plan = Some(plan);
            self.queue.finished = true;
        }
        self.ops.page = Page::Convert;
        self.queue.error = None;
        self.refresh_results();
        tx.blur();
        tx.instant();
    }
    pub fn new_conversion(&mut self, tx: &mut Tx) {
        if self.queue.running {
            return;
        }
        self.queue.save_results();
        self.queue.reset();
        self.queue.preset_edit = None;
        if let Some(default) = self.prefs.conversion_default.clone() {
            self.load_conversion(default);
        }
        self.queue.original = None;
        self.queue.group = Group::Selection;
        tx.blur();
        tx.instant();
    }
    pub fn reconvert(&mut self, index: usize, tx: &mut Tx) {
        if !self.queue.finished {
            return;
        }
        let Some(plan) = self.queue.plan.clone() else {
            return;
        };
        let Some(task) = plan.tasks.get(index) else {
            return;
        };
        self.new_conversion(tx);
        self.load_conversion(plan.settings.clone());
        self.queue.original = Some(task.item.clone());
        self.queue.folder = Some(plan.root.clone());
    }
    pub fn refresh_results(&mut self) {
        if self.queue.finished && !self.queue.checking() {
            self.queue
                .validate_results(&self.wake, InspectOutput::Refresh);
        }
    }
    pub fn compare_output(&mut self, index: usize, tx: &mut Tx) {
        self.queue.error = None;
        self.queue
            .validate_results(&self.wake, InspectOutput::Compare(index));
        tx.instant();
    }
    pub fn reveal_output(&mut self, index: usize) {
        self.queue.error = None;
        self.queue
            .validate_results(&self.wake, InspectOutput::Reveal(index));
    }
    fn poll_validation(&mut self, tx: &mut Tx) -> bool {
        if self.ops.page != Page::Convert {
            self.queue.cancel_validation();
            return false;
        }
        let originally_busy = self.queue.checking();
        let mut changed = false;
        for event in Job::drain(&mut self.queue.validation, 2) {
            changed = true;
            match event {
                Validation::Statuses(entries) => {
                    for (i, state) in entries {
                        if let Some(slot) = self.queue.statuses.get_mut(i) {
                            *slot = state;
                        }
                    }
                }
                Validation::Pair(pair) => match *pair {
                    Ok((a, b)) => self.begin_comparison(a, b, tx),
                    Err(message) => {
                        self.queue.error = Some(message);
                        self.queue.cancel_validation();
                        self.refresh_results();
                    }
                },
                Validation::Reveal(path) => {
                    if let Err(e) = tx.reveal_path(&path) {
                        self.queue.error = Some(e.to_string());
                    }
                }
            }
        }
        changed || originally_busy != self.queue.checking()
    }
    pub fn poll_queue(&mut self, tx: &mut Tx) -> bool {
        let mut changed = self.check_queue();
        let busy = self.queue.busy();
        // Cancel can win before the worker starts and sends its End event.
        // Capture intent before drain drops the receiver and cancels its job.
        let stopping = self
            .queue
            .task
            .as_ref()
            .is_some_and(|job| job.cancel.cancelled());
        for event in Job::drain(&mut self.queue.task, 32) {
            changed = true;
            match event {
                Event::Sizes(sizes) => self.queue.sizes = Some(sizes),
                Event::Preview(Ok(tasks)) => {
                    self.queue.statuses = vec![Status::Preview; tasks.len()];
                    self.queue.estimate = convert::Estimate::from_tasks(&tasks);
                    self.queue.preview = tasks;
                }
                Event::Ready(Ok(plan)) => {
                    self.queue.statuses = vec![Status::Pending; plan.tasks.len()];
                    self.queue.estimate = convert::Estimate::from_tasks(&plan.tasks);
                    self.queue.plan = Some(plan);
                }
                Event::Preview(Err(e)) | Event::Ready(Err(e)) => self.queue.error = Some(e),
                Event::Update(i, status) => {
                    if let Some(item) = self.queue.statuses.get_mut(i) {
                        *item = status;
                    }
                }
                Event::End => self.end_queue(),
            }
        }
        if busy
            && !self.queue.busy()
            && !self.queue.finished
            && self.queue.tasks().is_empty()
            && self.queue.error.is_none()
        {
            self.queue.error = Some("The preview stopped. Change a setting to retry.".into());
        }
        if self.queue.running && !self.queue.busy() {
            self.end_queue();
            if !stopping {
                self.queue.error = Some(
                    "Conversion was interrupted. Check the completed files and retry the others."
                        .into(),
                );
            }
        }
        changed |= self.poll_validation(tx);
        changed || busy != self.queue.busy()
    }
    fn end_queue(&mut self) {
        self.browser.refresh(&self.wake);
        self.queue.running = false;
        self.queue.finished = true;
        for v in &mut self.queue.statuses {
            if matches!(v, Status::Pending | Status::Progress(_)) {
                *v = Status::Cancelled;
            }
        }
        self.status = self.queue.summary();
    }
}
