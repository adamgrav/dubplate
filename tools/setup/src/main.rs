//! The Windows installer. The packaging tool appends the app to this program.
//! It installs for the current user, needs no administrator and opens the app.
#![forbid(unsafe_code)]
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
#[path = "../../../desktop/src/update/product.rs"]
mod product;

#[cfg(windows)]
fn main() {
    use rune_update::{dialog, win_install};
    use std::process::{Command, Stdio};

    // With arguments, install directly and report through the exit code.
    if std::env::args_os().len() > 1 {
        let spec = product::product(env!("CARGO_PKG_VERSION"));
        win_install::run_if_asked_with_product(|| Some(spec), || None);
        eprintln!("This installer has no app inside.");
        std::process::exit(2);
    }
    // A double click has no console, so run the installation in a second
    // process and show what went wrong.
    let result = std::env::current_exe()
        .and_then(|exe| {
            Command::new(exe)
                .arg("--install-windows")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
        })
        .map_err(|e| e.to_string())
        .and_then(|out| {
            let text = String::from_utf8_lossy(&out.stderr);
            let text = text.trim().trim_start_matches("error: ").to_owned();
            if out.status.success() {
                Ok(())
            } else {
                Err(text)
            }
        });
    if let Err(message) = result {
        dialog::alert(
            dialog::Kind::Error,
            "Dubplate could not be installed",
            &message,
        );
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This installer runs on Windows.");
    std::process::exit(2);
}
