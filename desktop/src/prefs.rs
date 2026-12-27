use crate::library::Column;
use anyhow::{Context, Result};
use dubplate_engine::{analysis::Channel, raster::Scale};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub auto_check: bool,
    pub auto_download: bool,
    pub last_check: u64,
    /// The version that last restarted to update, until the next launch.
    pub updating_from: Option<String>,
    pub theme: Theme,
    pub volume: f32,
    pub encoding: dubplate_engine::convert::Settings,
    pub conversion_default: Option<dubplate_engine::convert::Settings>,
    pub presets: std::collections::BTreeMap<String, dubplate_engine::convert::Settings>,
    pub sidebar: f32,
    pub inspector: f32,
    pub list_height: f32,
    pub show_side: bool,
    pub show_inspector: bool,
    pub recursive: bool,
    pub resume: bool,
    pub reviewed: Option<String>,
    pub columns: Vec<Column>,
    pub widths: std::collections::BTreeMap<Column, f32>,
    pub recent: Vec<PathBuf>,
    pub folders_only: bool,
    pub large_cover: bool,
    pub favorites: Vec<PathBuf>,
    pub hide_favorites: bool,
    pub hide_recent: bool,
    pub scale: Scale,
    pub fft: usize,
    pub channel: Channel,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_check: false,
            auto_download: false,
            last_check: 0,
            updating_from: None,
            theme: Theme::System,
            volume: 0.6,
            encoding: Default::default(),
            conversion_default: None,
            presets: Default::default(),
            sidebar: 236.,
            inspector: 264.,
            list_height: 224.,
            show_side: true,
            show_inspector: true,
            recursive: false,
            resume: false,
            reviewed: None,
            widths: Default::default(),
            columns: vec![
                Column::Number,
                Column::Title,
                Column::Artist,
                Column::Format,
                Column::Rate,
                Column::Duration,
            ],
            recent: Vec::new(),
            folders_only: false,
            large_cover: false,
            favorites: Vec::new(),
            hide_favorites: false,
            hide_recent: false,
            scale: Scale::default(),
            fft: 2048,
            channel: Channel::Max,
        }
    }
}

pub fn data_dir() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(|dir| PathBuf::from(dir).join("Dubplate"))
    } else {
        std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library/Application Support/Dubplate"))
    }
}

pub fn store(file: &Path, data: &impl Serialize) -> Result<()> {
    let dir = file.parent().context("No state directory")?;
    fs::create_dir_all(dir)?;
    let temp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&temp, data)?;
    temp.as_file().sync_all()?;
    temp.persist(file)?;
    Ok(())
}
impl Settings {
    pub fn load() -> Self {
        let mut settings: Self = data_dir()
            .and_then(|d| fs::read(d.join("preferences.json")).ok())
            .and_then(|d| serde_json::from_slice(&d).ok())
            .unwrap_or_default();
        if settings.columns.is_empty()
            || settings
                .columns
                .iter()
                .any(|c| settings.columns.iter().filter(|x| *x == c).count() > 1)
        {
            settings.columns = Self::default().columns;
        }
        if !dubplate_engine::analysis::FFT_SIZES.contains(&settings.fft) {
            settings.fft = 2048;
        }
        settings.volume = settings.volume.clamp(0., 1.);
        settings
    }
    pub fn save(&self) {
        if let Some(dir) = data_dir()
            && let Err(error) = store(&dir.join("preferences.json"), self)
        {
            eprintln!("Could not save preferences: {error}");
        }
    }
    pub fn remember(&mut self, folder: PathBuf) {
        self.recent.retain(|p| p != &folder);
        self.recent.insert(0, folder);
        self.recent.truncate(8);
    }
}
