//! Dry-run every destination before creating any directories or temporary files.
use super::storage::{self, parent};
use crate::{
    edit::{Patch, collision_key},
    media::Track,
    tag,
    tools::Cancel,
};
use anyhow::{Context, Result, ensure};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub enum Mode {
    Copies(PathBuf),
    Update,
}
#[derive(Debug, Clone)]
pub struct Item {
    pub track: Track,
    pub patch: Patch,
}
#[derive(Debug, Clone)]
pub struct Step {
    pub item: Item,
    pub source: PathBuf,
    pub root: PathBuf,
    pub destination: PathBuf,
    pub required: u64,
    pub device: u64,
    #[cfg(target_os = "linux")]
    pub(super) reviewed: storage::Directory,
}
#[derive(Debug, Clone)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub update: bool,
    pub bytes: u64,
}
fn source_path(file: &Path) -> Result<PathBuf> {
    ensure!(
        file.is_absolute() && file.to_str().is_some(),
        "Use absolute Unicode file paths"
    );
    Ok(storage::canonicalize(parent(file)?)?.join(file.file_name().context("Missing file name")?))
}

impl Plan {
    pub fn build(items: Vec<Item>, mode: Mode, cancel: &Cancel) -> Result<Self> {
        ensure!(!items.is_empty(), "Choose tracks with pending edits");
        let output = match mode {
            Mode::Copies(path) => Some(storage::canonicalize(&path)?),
            Mode::Update => None,
        };
        let update = output.is_none();
        let mut sources = HashSet::new();
        let mut targets = HashSet::new();
        let mut volumes = HashMap::<u64, (PathBuf, u64)>::new();
        let mut steps = Vec::new();
        #[cfg(target_os = "linux")]
        let mut directories = HashMap::new();
        let mut bytes = 0u64;
        for item in items {
            cancel.check()?;
            let track = &item.track;
            track.stamp.check(&track.path)?;
            tag::preflight(track, &item.patch, cancel).with_context(|| {
                track
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })?;
            let source = source_path(&track.path)?;
            ensure!(
                sources.insert(collision_key(&source)),
                "Two source paths differ only by case or Unicode spelling"
            );
            let root = output.as_deref().unwrap_or(parent(&source)?).to_path_buf();
            let dest = item
                .patch
                .name
                .as_deref()
                .unwrap_or(Path::new(source.file_name().unwrap()));
            let destination = root.join(dest);
            ensure!(
                targets.insert(collision_key(&destination)),
                "Two tracks would produce {}",
                destination.display()
            );
            if update {
                storage::direct(track)?;
            }
            let existing = storage::folder(&root, &destination, false)?;
            storage::local(&existing, update)?;
            let device = storage::device(&existing)?;
            ensure!(
                !update || device == track.stamp.device,
                "Move across devices by exporting copies"
            );
            let artwork = item
                .patch
                .art
                .values()
                .flatten()
                .map(|pic| pic.data.len() as u64 * 2)
                .sum::<u64>();
            let fields = item
                .patch
                .fields
                .values()
                .flatten()
                .map(|s| s.len() as u64 * 2)
                .sum::<u64>();
            let required = track
                .stamp
                .size
                .saturating_add(artwork)
                .saturating_add(fields)
                .saturating_add(65536);
            #[cfg(target_os = "linux")]
            let reviewed = storage::Directory::review(&mut directories, &existing)?;
            let budget = volumes.entry(device).or_insert((existing, 4 * 1024 * 1024));
            budget.1 = budget.1.saturating_add(required);
            bytes = bytes.saturating_add(required);
            steps.push(Step {
                item,
                source,
                root,
                destination,
                device,
                #[cfg(target_os = "linux")]
                reviewed,
                required,
            });
        }
        #[cfg(target_os = "linux")]
        storage::check_folders(steps.iter().map(|s| s.destination.as_path()))?;
        for step in &steps {
            cancel.check()?;
            let dest = &step.destination;
            if update && dest == &step.source {
                continue;
            }
            ensure!(
                !sources.contains(&collision_key(dest)),
                "Name conflicts with a source (cycle, case or Unicode change): {}",
                dest.display()
            );
            ensure!(
                storage::missing(dest)?,
                "File already exists: {}",
                dest.display()
            );
            for ancestor in dest.ancestors().skip(1) {
                ensure!(
                    !targets.contains(&collision_key(ancestor)),
                    "An output is also a folder: {}",
                    ancestor.display()
                );
            }
        }
        for (root, required) in volumes.values() {
            storage::space(root, *required)?;
        }
        Ok(Self {
            steps,
            update,
            bytes,
        })
    }
}
