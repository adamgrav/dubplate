//! Windows can publish new files safely but has no atomic exchange. Refuse
//! replacing originals until recovery covers its intermediate states.
use crate::{media::Track, windows};
use anyhow::{Result, bail};
use std::fs::File;
use std::path::Path;

pub use windows::{device, publish, writable};

const DIRECT: &str =
    "Saving into original files isn't available on Windows yet. Export copies instead.";

pub fn local(path: &Path, direct: bool) -> Result<()> {
    if direct {
        bail!(DIRECT);
    }
    windows::local(path)
}
pub fn direct(_: &Track) -> Result<()> {
    bail!(DIRECT)
}
pub fn preserve(_: &Track, _: &File) -> Result<()> {
    bail!(DIRECT)
}
pub fn exchange(_: &Path, _: &Path) -> Result<()> {
    bail!(DIRECT)
}
/// Publication already waits for the rename to reach the disk, and Windows
/// has no documented flush for a folder.
pub fn sync_dir(_: &Path) -> Result<()> {
    Ok(())
}
