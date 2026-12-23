//! Offline audio operations shared by the Rune desktop and verification tests.
#![deny(unsafe_code)]
pub mod analysis;
pub mod art;
pub mod drafts;
pub mod edit;
pub mod media;
pub mod png;
pub mod raster;
pub mod save;
pub mod tag;
pub mod template;
pub mod tools;
#[cfg(windows)]
mod windows;

pub mod convert;

pub mod playback;
