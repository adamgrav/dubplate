//! Signed in-place updates of the installed app bundle.
use super::{
    Event, ID, VERSION,
    release::{TARGET, config, public_key},
};
use crate::prefs;
use rune_update::{
    engine::UpdateEngine,
    hooks::DefaultHooks,
    machine::Target,
    macos::{self, MacPlatform, MacUpdateConfig, receipt},
    platform::Platform,
    transport::{Transport, UreqTransport},
    trust::{MacCertificate, MacTeamPolicy},
};
use std::{path::Path, sync::Arc};

pub type App = MacPlatform;

fn policy() -> MacTeamPolicy {
    MacTeamPolicy::WithCertificate {
        teams: vec!["RB42W3E6T3".into()],
        certificate: MacCertificate::DeveloperId,
    }
}

fn engine(dir: &Path, version: &str, transport: Arc<dyn Transport>, key: [u8; 32]) -> UpdateEngine {
    let mut cfg = config(dir, version, key);
    cfg.trust.mac_team = policy();
    super::release::engine(dir, cfg, transport)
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

pub fn stage(app: &App, report: &(dyn Fn(u64, u64) + Sync)) -> Result<(), String> {
    app.stage(&|step, n, total| {
        if step.downloads() {
            report(n, total)
        }
    })?;
    Ok(())
}
pub fn install(app: &App) -> Result<(), String> {
    app.install()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
