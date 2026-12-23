//! Platforms without a signed release feed. New versions are installed by hand.
use super::Event;

/// Never constructed, since a check cannot offer an update.
pub enum App {}

pub fn check() -> Result<Event, String> {
    Err("This copy can’t check for updates.".into())
}
pub fn stage(app: &App, _: &(dyn Fn(&str, u64, u64) + Sync)) -> Result<(), String> {
    match *app {}
}
pub fn install(app: &App) -> Result<(), String> {
    match *app {}
}
pub fn supervise() {
    std::process::exit(2)
}
