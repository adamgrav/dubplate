//! A check fetches only release metadata. Download and restart are distinct decisions.
use crate::{
    State,
    jobs::{Job, Output},
    prefs,
};
use rune::Tx;
use rune_update::{
    config::UpdaterConfig,
    engine::UpdateEngine,
    feed::{CheckCtx, Feed, FeedOutcome, GitHubReleasesFeed},
    hooks::DefaultHooks,
    machine::Target,
    macos::{self, MacPlatform, MacUpdateConfig, receipt},
    model::{DeliveryMode, PayloadFormat, UpdateError},
    platform::Platform,
    store::FileUpdateStore,
    transport::{Transport, UreqTransport},
    trust::{MacCertificate, MacTeamPolicy},
};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const DAILY: rune::WakeKey = rune::WakeKey::new(0x445550);
const ID: &str = "io.github.adamgrav.Dubplate";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const TARGET: &str = "darwin-aarch64";
pub const RELEASES: &str = "https://github.com/adamgrav/dubplate/releases";
fn policy() -> MacTeamPolicy {
    MacTeamPolicy::WithCertificate {
        teams: vec!["RB42W3E6T3".into()],
        certificate: MacCertificate::DeveloperId,
    }
}

struct Stable;
impl Feed for Stable {
    fn id(&self) -> &str {
        "dubplate-stable"
    }
    fn check(&self, ctx: &CheckCtx<'_>) -> Result<FeedOutcome, UpdateError> {
        let result = GitHubReleasesFeed::latest_download("adamgrav", "dubplate").check(ctx)?;
        if let FeedOutcome::Available(c) = &result {
            // The signature covers release identity, size and digest. Restrict URLs separately.
            let v = &c.offer.version;
            let url = format!("{RELEASES}/download/v{v}/Dubplate-{v}-macOS-arm64.zip");
            if c.app != "dubplate"
                || c.artifact != "desktop"
                || c.channel != "stable"
                || c.target_key != TARGET
                || c.offer.sequence.unwrap_or(0) == 0
                || c.offer.delivery != DeliveryMode::InAppRestart
                || c.fallback.is_some()
                || v.split('.').count() != 3
                || !v.split('.').all(|n| n.parse::<u32>().is_ok())
                || !c.offer.payload.as_ref().is_some_and(|p| {
                    p.url == url
                        && p.format == PayloadFormat::Zip
                        && p.deltas.is_empty()
                        && (1..=256 * 1024 * 1024).contains(&p.size)
                })
            {
                return Err(UpdateError::verification("Unexpected Dubplate release"));
            }
        }
        Ok(result)
    }
}
fn public_key() -> [u8; 32] {
    data_encoding::HEXLOWER
        .decode(include_str!("../update.pub").trim().as_bytes())
        .unwrap()
        .try_into()
        .unwrap()
}
fn engine(dir: &Path, version: &str, transport: Arc<dyn Transport>, key: [u8; 32]) -> UpdateEngine {
    let mut cfg = UpdaterConfig::new("Dubplate", version);
    cfg.bundle_id = ID.into();
    cfg.prewarm = false;
    cfg.auto_check = false;
    cfg.updates_dir = Some(dir.into());
    cfg.trust.ed25519_public_keys = vec![key];
    cfg.trust.enforce_monotonic_sequence = true;
    cfg.trust.mac_team = policy();
    UpdateEngine::new(
        cfg,
        Arc::new(Stable),
        transport,
        Arc::new(FileUpdateStore::new(dir.join("state.json"))),
    )
}
fn platform(exe: &Path, engine: UpdateEngine) -> Result<MacPlatform, String> {
    let cfg = MacUpdateConfig {
        preferred_targets: vec![TARGET.into()],
        require_gatekeeper: Some(true),
        ..Default::default()
    };
    let store = engine.store().clone();
    MacPlatform::from_bundle(
        exe,
        engine.config().clone(),
        cfg,
        Some(Arc::new(engine)),
        store,
        Arc::new(DefaultHooks),
    )
    .ok_or_else(|| "Updates require the installed Dubplate app.".into())
}
fn check() -> Result<Event, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let base = prefs::data_dir().ok_or("Missing application data folder")?;
    let app = platform(
        &exe,
        engine(
            &base.join("Updates"),
            VERSION,
            Arc::new(UreqTransport::new()),
            public_key(),
        ),
    )?;
    match app.check()? {
        Some(Target::Restart(v))
            if macos::verify_bundle(&app.bundle().path, ID, &policy(), true).is_ok() =>
        {
            Ok(Event::Available(v, Arc::new(app)))
        }
        Some(_) => Ok(Event::Manual),
        None => Ok(Event::Current),
    }
}

// Rune starts a supervisor from the staged app. Validate the paths before allowing
// a swap or cleanup, including when somebody invokes the executable directly.
pub fn supervise() {
    use rune_update::apply::parse_macos_apply_argv;
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let Some(mut a) = parse_macos_apply_argv(&args) else {
        std::process::exit(2)
    };
    let valid = || -> Option<()> {
        let dir = prefs::data_dir()?.join("Updates");
        let staged = receipt::read_staged_receipt(&dir)?;
        let ready = staged.ready_dir(&dir)?;
        if a.updates != dir
            || a.wait == 0
            || !a.relaunch
            || a.exe_rel != Path::new("Contents/MacOS/Dubplate")
            || a.version != VERSION
            || staged.version != VERSION
            || a.sha256 != staged.sha256
            || a.ready_dir != ready
            || ready.parent()? != receipt::resolve_stage_root(&a.dest, &dir, "dubplate")
            || a.staged != ready.join("unpacked/Dubplate.app")
            || std::env::current_exe().ok()?.canonicalize().ok()?
                != a.staged.join(&a.exe_rel).canonicalize().ok()?
            || a.dest.starts_with(&ready)
            || a.dest.canonicalize().ok()? != a.dest
        {
            return None;
        }
        macos::verify_bundle(&a.dest, ID, &policy(), true).ok()?;
        macos::verify_bundle(&a.staged, ID, &policy(), true).ok()?;
        Some(())
    };
    if valid().is_none() {
        std::process::exit(2)
    }
    a.rest.clear();
    std::process::exit(macos::run_supervisor(&a, &Default::default(), None))
}

#[derive(Default, PartialEq, Debug)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Current,
    Available,
    Downloading,
    Ready,
    Manual,
    Failed,
}
enum Event {
    Available(String, Arc<MacPlatform>),
    Current,
    Manual,
    Progress(String),
    Ready,
    Failed(String),
}
#[derive(Default)]
pub struct Updates {
    pub visible: bool,
    pub phase: Phase,
    pub version: String,
    pub detail: String,
    pub restarting: bool,
    platform: Option<Arc<MacPlatform>>,
    task: Option<Job<Event>>,
    next: Option<std::time::Instant>,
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
    pub fn show_updates(&mut self, tx: &mut Tx) {
        self.poll_edits();
        self.updates.visible = true;
        tx.instant();
    }
    pub fn check_updates(&mut self, tx: &mut Tx) {
        self.show_updates(tx);
        self.start_check();
    }
    fn start_check(&mut self) {
        if self.ephemeral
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
        self.updates.phase = Phase::Downloading;
        self.updates.run(&self.wake, move |out| {
            app.stage(&|step, n, total| {
                let pct = n
                    .saturating_mul(100)
                    .checked_div(total)
                    .map(|p| format!(" · {p}%"))
                    .unwrap_or_default();
                out.try_send(Event::Progress(format!("{}{pct}", step.as_str())));
            })?;
            Ok(Event::Ready)
        })
    }
    pub fn schedule_check(&mut self, tx: &mut Tx) {
        self.updates.next = None;
        if !self.ephemeral && self.prefs.auto_check {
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
            if let Event::Progress(text) = event {
                self.updates.detail = text;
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
    pub fn restart_blocked(&self) -> bool {
        self.transport.playing()
            || self.ops.writing
            || self.queue.running
            || self.artwork.pending()
            || self.editor.saving()
            || self.editor.confirm_exit
    }
    pub fn restart_update(&mut self, tx: &mut Tx) {
        if self.updates.phase == Phase::Ready && !self.restart_blocked() {
            self.updates.restarting = true;
            tx.request_quit();
        }
    }
    pub fn quit_for_update(&mut self, tx: &mut Tx) -> rune::QuitResponse {
        self.updates.restarting = false;
        self.poll_edits();
        if self.restart_blocked() || !self.editor.safe_to_close() {
            self.updates.detail = "Finish current work and save drafts before restarting.".into();
        } else if let Some(app) = &self.updates.platform {
            self.persist();
            match app.install() {
                Ok(()) => return rune::QuitResponse::Quit,
                Err(error) => {
                    self.updates.detail = error;
                    self.updates.phase = Phase::Failed;
                }
            }
        }
        tx.cancel_quit();
        rune::QuitResponse::Defer
    }
}

#[cfg(test)]
mod tests;
