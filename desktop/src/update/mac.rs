//! Signed in-place updates of the installed app bundle.
use super::{Event, RELEASES};
use crate::prefs;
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
use std::{path::Path, sync::Arc};

pub type App = MacPlatform;

const ID: &str = "io.github.adamgrav.Dubplate";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const TARGET: &str = "darwin-aarch64";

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
        .decode(include_str!("../../update.pub").trim().as_bytes())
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
pub fn check() -> Result<Event, String> {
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

pub fn stage(app: &App, report: &(dyn Fn(&str, u64, u64) + Sync)) -> Result<(), String> {
    app.stage(&|step, n, total| report(step.as_str(), n, total))?;
    Ok(())
}
pub fn install(app: &App) -> Result<(), String> {
    app.install()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
