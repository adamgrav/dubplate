use crate::{
    State,
    jobs::{Job, Lane},
    operations::{Group, Page},
};
use dubplate_engine::convert::{self, Plan, Progress, Settings};
use rune::{FileDialogOptions, TextEdit, Tx};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Debug)]
pub enum Status {
    Preview,
    Pending,
    Progress(Progress),
    Complete,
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
            Self::Complete => "Verified".into(),
            Self::Error(e) => e.clone(),
            Self::Cancelled => "Cancelled".into(),
        }
    }
}
enum Event {
    Preview(Result<Vec<convert::Task>, String>),
    Ready(Result<Arc<Plan>, String>),
    Update(usize, Status),
    End,
}
#[derive(Default)]
pub struct Queue {
    pub folder: Option<PathBuf>,
    pub pattern: TextEdit,
    pub group: Group,
    pub plan: Option<Arc<Plan>>,
    preview: Vec<convert::Task>,
    pub statuses: Vec<Status>,
    pub error: Option<String>,
    pub running: bool,
    pub finished: bool,
    pub auto_compare: bool,
    task: Option<Job<Event>>,
    checked: Option<(Settings, Group, u64, Option<&'static str>)>,
}
impl Queue {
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
        self.checked = None;
        self.task = None;
        self.error = None;
        self.finished = false;
        self.statuses.clear();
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
            .filter(|v| matches!(v, Status::Complete))
            .count()
    }
    pub fn summary(&self) -> String {
        let count = self.statuses.len();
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
            format!(
                "{} verified   ·   {failed} failed   ·   {} cancelled",
                self.completed(),
                count - self.completed() - failed
            )
        } else if self.busy() && self.folder.is_none() {
            "Previewing filenames…".into()
        } else if self.busy() {
            "Checking names and disk space…".into()
        } else if self.folder.is_none() {
            format!(
                "{count} files   ·   Choose a folder to check available space and existing names."
            )
        } else {
            format!("{count} files   ·   Originals will stay in place")
        }
    }
}
impl State {
    pub fn show_queue(&mut self, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        self.poll_edits();
        self.transport.pause();
        self.ops.page = Page::Convert;
        if !self.queue.running && !self.queue.finished {
            self.queue.reset();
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
        let mut settings = self.prefs.encoding.clone();
        settings.template = self.queue.pattern.text.clone();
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
        let items = match self.items(group) {
            Ok(items) => items,
            Err(e) => {
                self.queue.error = Some(e.to_string());
                return true;
            }
        };
        self.queue.task = Some(Job::launch(Lane::Preview, &self.wake, move |out| {
            crate::jobs::debounce(100);
            if !out.cancel.cancelled() {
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
    pub fn start_queue(&mut self) {
        if self.queue.running || self.queue.finished || self.check_queue() {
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
        self.queue.running = true;
        self.queue.task = Some(Job::launch(Lane::Conversion, &self.wake, move |out| {
            for i in pending {
                let task = &plan.tasks[i];
                if out.cancel.cancelled() {
                    break;
                }
                let mut last = Instant::now();
                let result = convert::convert(&plan, task, &out.cancel, |progress| {
                    if !matches!(progress,Progress::Encoding(f) if f>0.)
                        || last.elapsed().as_millis() >= 100
                    {
                        out.send(Event::Update(i, Status::Progress(progress)));
                        last = Instant::now();
                    }
                });
                let status = match result {
                    Ok(_) => Status::Complete,
                    Err(_) if out.cancel.cancelled() => Status::Cancelled,
                    Err(e) => Status::Error(format!("{e:#}")),
                };
                out.finish(Event::Update(i, status));
            }
            out.finish(Event::End);
        }));
    }
    pub fn compare_output(&mut self, index: usize, tx: &mut Tx) {
        let Some(t) = self.queue.plan.as_ref().and_then(|p| p.tasks.get(index)) else {
            return;
        };
        let pair = (t.item.track.path.clone(), t.target.clone());
        self.open(vec![pair.0.clone(), pair.1.clone()], false, tx);
        self.scope.conversion = Some(pair);
        self.queue.auto_compare = true;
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
                Event::Preview(Ok(tasks)) => {
                    self.queue.statuses = vec![Status::Preview; tasks.len()];
                    self.queue.preview = tasks;
                }
                Event::Ready(Ok(plan)) => {
                    self.queue.statuses = vec![Status::Pending; plan.tasks.len()];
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
        if self.queue.auto_compare && self.library.scan.is_none() {
            self.queue.auto_compare = false;
            if self.library.loaded == 2 && self.library.failed == 0 {
                self.library.select(0, false, false);
                self.refresh();
                self.compare(tx);
                self.switch_layout(crate::Layout::Spectrum, tx);
            } else {
                self.status = "Could not open both comparison tracks".into();
            }
            changed = true;
        }
        changed || busy != self.queue.busy()
    }
    fn end_queue(&mut self) {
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
