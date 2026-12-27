//! Signed in-place updates of a copy that the installer put in place.
use super::{
    Event, ID, VERSION,
    product::product,
    release::{TARGET, config, public_key},
};
use crate::prefs;
use rune_update::{
    apply::{WindowsApplyArgs, parse_windows_apply_argv},
    engine::UpdateEngine,
    feed::FeedOutcome,
    machine::Target,
    model::{InstallKind, TargetArch, TargetOs, TargetPlatform},
    platform::Platform,
    store::FileUpdateStore,
    transport::{Transport, UreqTransport},
    win_install,
    windows::{
        WindowsOptions, WindowsPlatform, receipt,
        supervisor::{SupervisorConfig, run_apply_args},
    },
};
use std::{path::Path, sync::Arc};

pub type App = WindowsPlatform;

/// Handle a request from Windows Settings or from an update, before any window opens.
pub fn launch() {
    let first = std::env::args_os().nth(1);
    if matches!(
        first.as_deref().and_then(|arg| arg.to_str()),
        Some("--uninstall" | "--uninstall-cleanup")
    ) {
        win_install::run_if_asked_with_product(|| Some(product(VERSION)), prefs::data_dir);
    }
    // Match the Start menu shortcut, so the taskbar shows one icon for both.
    let _ = rune_notify::adopt(&rune_notify::Identity::new(ID, "Dubplate"));
}

fn engine(dir: &Path, version: &str, transport: Arc<dyn Transport>, key: [u8; 32]) -> UpdateEngine {
    super::release::engine(dir, config(dir, version, key), transport)
}

/// An update replaces the whole folder that holds the app. Only the installer
/// creates a folder with nothing else in it, so other copies update by hand.
fn installed(root: &Path) -> bool {
    win_install::has_receipt(&product(VERSION), root)
}

fn look(exe: &Path, engine: UpdateEngine) -> Result<Event, String> {
    let root = exe.parent().ok_or("Missing application folder")?;
    if !installed(root) {
        let platform = TargetPlatform {
            os: TargetOs::Windows,
            arch: TargetArch::X86_64,
            install: InstallKind::WindowsBundle,
        };
        let found = engine.check_feed_required(platform, &[TARGET]);
        return Ok(match found.map_err(|e| e.to_string())? {
            FeedOutcome::Available(_) => Event::Manual,
            _ => Event::Current,
        });
    }
    let options = WindowsOptions {
        preferred_targets: vec![TARGET.into()],
        relaunch_args: Some(vec![]),
        external_installer_url: Some(super::RELEASES.into()),
        ..Default::default()
    };
    let app = WindowsPlatform::with_engine(exe, Arc::new(engine), None, options)
        .ok_or("Updates are unavailable for this copy.")?;
    Ok(match app.check()? {
        Some(Target::Restart(version)) => Event::Available(version, app),
        Some(_) => Event::Manual,
        None => Event::Current,
    })
}

pub fn check() -> Result<Event, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = prefs::data_dir()
        .ok_or("Missing application data folder")?
        .join("Updates");
    look(
        &exe,
        engine(&dir, VERSION, Arc::new(UreqTransport::new()), public_key()),
    )
}

/// Accept only the folders of the update that this data folder staged.
fn expected(a: &WindowsApplyArgs, dir: &Path, store: &FileUpdateStore) -> Option<()> {
    let staged = receipt::staged(store)?;
    let valid = a.updates == dir
        && a.wait != 0
        && a.relaunch
        && a.exe == "Dubplate.exe"
        && a.version == VERSION
        && staged.version == VERSION
        && staged.sha256 == a.sha256
        && staged.staged_path(&a.root) == a.staged
        && a.staged.parent() == a.root.parent()
        && a.staged != a.root
        && installed(&a.root);
    valid.then_some(())
}

// Rune starts a supervisor from the staged app, which then replaces the folder.
pub fn supervise() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let code = (|| {
        let mut a = parse_windows_apply_argv(&args)?;
        let dir = prefs::data_dir()?.join("Updates");
        let store = FileUpdateStore::new(dir.join("state.json"));
        expected(&a, &dir, &store)?;
        a.rest.clear();
        let cfg = SupervisorConfig {
            product: Some(product(VERSION)),
            store: Some(Arc::new(store)),
            ..Default::default()
        };
        Some(run_apply_args(&a, &cfg))
    })();
    std::process::exit(code.unwrap_or(2))
}

pub fn stage(app: &App, report: &(dyn Fn(u64, u64) + Sync)) -> Result<(), String> {
    app.stage(&|step, n, total| {
        if step.downloads() {
            report(n, total)
        }
    })
}
pub fn install(app: &App) -> Result<(), String> {
    app.install()
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
