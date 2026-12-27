//! A check fetches only release metadata. Download and restart are distinct decisions.
use crate::{
    State,
    jobs::{Job, Output},
};
use rune::Tx;
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[cfg(target_os = "macos")]
#[path = "update/mac.rs"]
mod backend;
#[cfg(windows)]
#[path = "update/windows.rs"]
mod backend;
#[cfg(not(any(target_os = "macos", windows)))]
#[path = "update/manual.rs"]
mod backend;
#[cfg(windows)]
mod product;
#[cfg(any(target_os = "macos", windows))]
mod release;
#[cfg(windows)]
pub use backend::launch;
pub use backend::supervise;
use backend::{App, check, install, stage};

/// Whether this build can check for releases and replace itself.
pub const SUPPORTED: bool = cfg!(any(target_os = "macos", windows));
#[cfg(any(target_os = "macos", windows))]
const ID: &str = "io.github.adamgrav.Dubplate";
#[cfg(any(target_os = "macos", windows))]
const VERSION: &str = env!("CARGO_PKG_VERSION");
const DAILY: rune::WakeKey = rune::WakeKey::new(0x445550);
const TOAST: rune::WakeKey = rune::WakeKey::new(0x445551);
/// How long the toast stays when there is nothing to do.
const STAYS: Duration = Duration::from_secs(4);
pub const RELEASES: &str = "https://github.com/adamgrav/dubplate/releases";

#[derive(Default, PartialEq, Debug)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Current,
    /// The first launch of a new version.
    Updated,
    Available,
    /// How much has arrived, in percent.
    Downloading(u64),
    Ready,
    Manual,
    Failed,
}
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
pub enum Event {
    Available(String, Arc<App>),
    Current,
    Manual,
    Progress(u64),
    Ready,
    Failed(String),
}
#[derive(Default)]
pub struct Updates {
    /// Whether the toast is open.
    pub visible: bool,
    pub phase: Phase,
    pub version: String,
    /// Why the last step failed or a restart has to wait.
    pub detail: String,
    pub restarting: bool,
    platform: Option<Arc<App>>,
    task: Option<Job<Event>>,
    next: Option<std::time::Instant>,
    until: Option<std::time::Instant>,
}
fn clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
impl Updates {
    fn run(
        &mut self,
        wake: &rune::Waker,
        work: impl FnOnce(&Output<Event>) -> Result<Event, String> + Send + 'static,
    ) {
        let (task, out) = Job::pipe(wake, 4);
        self.task = Some(task);
        self.detail.clear();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&out)))
                .unwrap_or_else(|_| Err("The update task stopped unexpectedly.".to_owned()));
            out.finish(result.unwrap_or_else(Event::Failed));
        });
    }
}
impl State {
    pub fn show_updates(&mut self, _: &mut Tx) {
        self.updates.visible = true;
        self.updates.until = None;
    }
    pub fn check_updates(&mut self, tx: &mut Tx) {
        self.show_updates(tx);
        if SUPPORTED {
            self.start_check();
        } else {
            self.updates.phase = Phase::Manual;
        }
    }
    /// Close the toast and forget results that need no answer. Pending updates
    /// stay in the status bar.
    pub fn hide_updates(&mut self, tx: &mut Tx) {
        let u = &mut self.updates;
        u.visible = false;
        u.until = None;
        u.detail.clear();
        if matches!(u.phase, Phase::Current | Phase::Updated | Phase::Failed) {
            u.phase = Phase::Idle;
        }
        tx.cancel_wake(TOAST);
    }
    /// Close the toast by itself once it has been read. Returns whether it closed.
    pub fn poll_toast(&mut self, tx: &mut Tx) -> bool {
        let u = &mut self.updates;
        if !u.visible || !matches!(u.phase, Phase::Current | Phase::Updated) {
            u.until = None;
            return false;
        }
        let now = std::time::Instant::now();
        let left = u
            .until
            .get_or_insert(now + STAYS)
            .saturating_duration_since(now);
        if left.is_zero() {
            self.hide_updates(tx);
            return true;
        }
        tx.wake_after_key(TOAST, left);
        false
    }
    pub fn open_releases(&mut self, tx: &mut Tx) {
        if let Err(error) = tx.open_url(RELEASES) {
            self.status = error.to_string();
        }
    }
    /// Report how the last restart went, on the first launch after it.
    pub fn report_update(&mut self) {
        let Some(previous) = self.prefs.updating_from.take() else {
            return;
        };
        self.persist();
        self.updates.visible = true;
        self.updates.phase = if previous == env!("CARGO_PKG_VERSION") {
            self.updates.detail = format!("This is still Dubplate {previous}.");
            Phase::Failed
        } else {
            Phase::Updated
        };
    }
    fn start_check(&mut self) {
        if !SUPPORTED
            || self.ephemeral
            || self.updates.task.is_some()
            || matches!(self.updates.phase, Phase::Available | Phase::Ready)
        {
            return;
        }
        self.prefs.last_check = clock();
        self.updates.next = None;
        self.updates.platform = None;
        self.updates.phase = Phase::Checking;
        self.updates.run(&self.wake, |_| check());
    }
    pub fn download_update(&mut self, _: &mut Tx) {
        let Some(app) = self.updates.platform.clone() else {
            return;
        };
        if self.updates.phase != Phase::Available {
            return;
        }
        self.updates.phase = Phase::Downloading(0);
        self.updates.run(&self.wake, move |out| {
            stage(&app, &|n, total| {
                if let Some(percent) = n.saturating_mul(100).checked_div(total) {
                    out.try_send(Event::Progress(percent.min(100)));
                }
            })?;
            Ok(Event::Ready)
        })
    }
    pub fn schedule_check(&mut self, tx: &mut Tx) {
        self.updates.next = None;
        if SUPPORTED && !self.ephemeral && self.prefs.auto_check {
            let delay = Duration::from_secs(
                86400u64
                    .saturating_sub(clock().saturating_sub(self.prefs.last_check))
                    .max(30),
            );
            self.updates.next = Some(std::time::Instant::now() + delay);
            tx.wake_after_key(DAILY, delay);
        } else {
            tx.cancel_wake(DAILY);
        }
    }
    pub fn poll_updates(&mut self, tx: &mut Tx) -> bool {
        if let Some(d) = self.updates.next {
            let remaining = d.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                self.updates.next = None;
                if self.prefs.auto_check {
                    self.start_check();
                }
            }
        }
        if self.updates.task.is_none() {
            return false;
        }
        let mut changed = false;
        for event in Job::drain(&mut self.updates.task, 8) {
            changed = true;
            if let Event::Progress(percent) = event {
                self.updates.phase = Phase::Downloading(percent);
                continue;
            }
            self.updates.task = None;
            self.updates.detail.clear();
            self.updates.phase = match event {
                Event::Current => Phase::Current,
                Event::Manual => Phase::Manual,
                Event::Available(v, app) => {
                    self.updates.version = v;
                    self.updates.platform = Some(app);
                    Phase::Available
                }
                Event::Ready => Phase::Ready,
                Event::Failed(error) => {
                    self.updates.detail = error;
                    Phase::Failed
                }
                Event::Progress(_) => unreachable!(),
            };
            self.schedule_check(tx);
            if self.updates.phase == Phase::Available
                && self.prefs.auto_download
                && self.prefs.auto_check
            {
                self.download_update(tx);
            }
        }
        changed
    }
    /// What has to finish before a restart. Playback simply stops.
    pub fn restart_waits(&self) -> Option<&'static str> {
        if self.ops.writing {
            Some("Restart once files are saved")
        } else if self.queue.running {
            Some("Restart once conversions finish")
        } else if self.artwork.pending() {
            Some("Restart once artwork is ready")
        } else if self.editor.saving() {
            Some("Restart once drafts are saved")
        } else if self.editor.confirm_exit {
            Some("Save drafts before restarting")
        } else {
            None
        }
    }
    pub fn restart_update(&mut self, tx: &mut Tx) {
        if self.updates.phase == Phase::Ready && self.restart_waits().is_none() {
            self.updates.detail.clear();
            self.updates.restarting = true;
            tx.request_quit();
        }
    }
    pub fn quit_for_update(&mut self, tx: &mut Tx) -> rune::QuitResponse {
        self.updates.restarting = false;
        self.poll_edits();
        if let Some(reason) = self.restart_waits() {
            self.updates.detail = reason.into();
        } else if !self.editor.safe_to_close() {
            self.updates.detail = "Save drafts before restarting".into();
        } else if let Some(app) = self.updates.platform.clone() {
            self.prefs.updating_from = Some(env!("CARGO_PKG_VERSION").into());
            self.persist();
            match install(&app) {
                Ok(()) => return rune::QuitResponse::Quit,
                Err(error) => {
                    self.prefs.updating_from = None;
                    self.persist();
                    self.updates.detail = error;
                    self.updates.phase = Phase::Failed;
                }
            }
        }
        self.updates.visible = true;
        tx.cancel_quit();
        rune::QuitResponse::Defer
    }
}
