use crate::library::Column;
use anyhow::{Context, Result};
use dubplate_engine::{analysis::Channel, raster::Scale};
use serde::{Deserialize, Serialize};
use serde_json::Value;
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
/// Lists that can lose a single entry. A conversion preset cannot, because its
/// remaining values may not work together.
const LISTS: &[&str] = &["columns", "widths", "recent", "favorites", "presets"];

/// Read every value that still makes sense, and name the settings that don't.
fn recover(bytes: &[u8]) -> (Settings, Vec<String>) {
    if let Ok(settings) = serde_json::from_slice(bytes) {
        return (settings, vec![]);
    }
    let Ok(Value::Object(stored)) = serde_json::from_slice(bytes) else {
        return (Settings::default(), vec!["all settings".into()]);
    };
    let reads = |key: &str, value: Value| {
        let one = Value::Object([(key.to_owned(), value)].into_iter().collect());
        serde_json::from_value::<Settings>(one).is_ok()
    };
    let mut kept = serde_json::Map::new();
    let mut reset = Vec::new();
    for (key, value) in stored {
        if reads(&key, value.clone()) {
            kept.insert(key, value);
            continue;
        }
        reset.push(key.replace('_', " "));
        let rest = match value {
            Value::Array(items) => items
                .into_iter()
                .filter(|item| reads(&key, vec![item.clone()].into()))
                .collect(),
            Value::Object(entries) => Value::Object(
                entries
                    .into_iter()
                    .filter(|(name, item)| {
                        let one = [(name.clone(), item.clone())].into_iter().collect();
                        reads(&key, Value::Object(one))
                    })
                    .collect(),
            ),
            _ => continue,
        };
        if LISTS.contains(&key.as_str()) && reads(&key, rest.clone()) {
            kept.insert(key, rest);
        }
    }
    let settings = serde_json::from_value(Value::Object(kept)).unwrap_or_default();
    (settings, reset)
}

impl Settings {
    /// The settings, and a message if some of them could not be read.
    pub fn load() -> (Self, Option<String>) {
        data_dir().map_or_else(Default::default, |dir| Self::read(&dir))
    }
    fn read(dir: &Path) -> (Self, Option<String>) {
        let file = dir.join("preferences.json");
        let Ok(bytes) = fs::read(&file) else {
            return Default::default();
        };
        let (settings, reset) = recover(&bytes);
        let notice = (!reset.is_empty()).then(|| {
            // The next change replaces the file, so set the original aside.
            let copy = "preferences-damaged.json";
            let saved = match fs::copy(&file, dir.join(copy)) {
                Ok(_) => format!("The earlier file is kept as {copy}."),
                Err(e) => format!("The earlier file could not be kept: {e}"),
            };
            format!("Could not read preferences: {}. {saved}", reset.join(", "))
        });
        (settings.checked(), notice)
    }
    fn checked(mut self) -> Self {
        let settings = &mut self;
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
        self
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

#[cfg(test)]
mod tests {
    use super::*;

    fn read(change: impl FnOnce(&mut Value)) -> (Settings, Option<String>, bool) {
        let mut settings = Settings {
            theme: Theme::Dark,
            volume: 0.25,
            favorites: vec!["/Music".into()],
            ..Settings::default()
        };
        settings.presets.insert("Phone".into(), Default::default());
        settings.presets.insert("Car".into(), Default::default());
        let mut value = serde_json::to_value(settings).unwrap();
        change(&mut value);
        let dir = tempfile::tempdir().unwrap();
        let bytes = match value {
            Value::String(text) => text.into_bytes(),
            other => serde_json::to_vec(&other).unwrap(),
        };
        fs::write(dir.path().join("preferences.json"), &bytes).unwrap();
        let (settings, notice) = Settings::read(dir.path());
        let copy = fs::read(dir.path().join("preferences-damaged.json")).ok();
        assert!(copy.as_ref().is_none_or(|c| *c == bytes));
        (settings, notice, copy.is_some())
    }

    #[test]
    fn a_damaged_value_leaves_the_other_preferences_alone() {
        let (s, notice, copied) = read(|v| v["added_later"] = 1.into());
        assert_eq!((s.volume, notice, copied), (0.25, None, false));

        let (s, notice, copied) = read(|v| {
            v["theme"] = "Sepia".into();
            v["presets"]["Car"]["format"] = "Wax".into();
            v["columns"] = serde_json::json!(["Title", "Mystery", "Artist"]);
            v["encoding"]["format"] = "Wax".into();
            v["encoding"]["quality"] = 128.into();
        });
        assert_eq!((s.theme, s.volume), (Theme::System, 0.25));
        assert_eq!(s.favorites, [PathBuf::from("/Music")]);
        assert_eq!(s.presets.keys().collect::<Vec<_>>(), ["Phone"]);
        assert_eq!(s.columns, [Column::Title, Column::Artist]);
        assert_eq!(s.encoding, Default::default());
        let notice = notice.unwrap();
        for name in ["theme", "presets", "columns", "encoding"] {
            assert!(notice.contains(name), "{notice}");
        }
        assert!(copied && !notice.contains("volume"));

        let (s, notice, copied) = read(|v| *v = "{\"volume\": 0.2".into());
        assert_eq!(s.volume, Settings::default().volume);
        assert!(copied && notice.unwrap().contains("all settings"));
    }
}
