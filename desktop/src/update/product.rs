//! How Dubplate appears in Windows Settings and the Start menu. The app, its
//! installer and the packaging tool include this file, so they always agree.
use rune_update::win_install::ProductSpec;

pub fn product(version: &str) -> ProductSpec {
    let mut spec = ProductSpec::new(
        "Dubplate",
        "io.github.adamgrav.Dubplate",
        "Dubplate.exe",
        version,
    )
    .with_app_artifact("dubplate", "desktop")
    .with_publisher("Dubplate contributors")
    .with_homepage("https://github.com/adamgrav/dubplate")
    .with_scheme("");
    // Uninstalling leaves drafts and saving history alone, so an install must
    // never land on top of them.
    spec.protected_data_dirs = std::env::var_os("LOCALAPPDATA")
        .map(|dir| std::path::PathBuf::from(dir).join("Dubplate"))
        .into_iter()
        .collect();
    spec
}
