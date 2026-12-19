//! Recoverable drafts, with one stored copy of shared artwork per collection.
//! Only private application state is written here. Source files are never opened.
use crate::{
    art::{MAX_PICTURE_BYTES, Picture},
    edit::{Drafts, Entry, Patch, check_relative, validate},
    media::{Stamp, Tags},
    tools::Cancel,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
struct StoredPicture {
    description: String,
    mime: String,
    blob: String,
}
#[derive(Serialize, Deserialize)]
struct Stored {
    stamp: Stamp,
    fields: Tags,
    name: Option<PathBuf>,
    art: BTreeMap<u8, Option<StoredPicture>>,
}
#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    tracks: BTreeMap<PathBuf, Stored>,
}

fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("Missing drafts folder")?)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

pub fn save(base: &Path, drafts: &Drafts, cancel: &Cancel) -> Result<()> {
    cancel.check()?;
    let images = base.join("artwork");
    fs::create_dir_all(&images)?;
    let mut used = HashSet::new();
    let mut seen: HashMap<*const u8, String> = HashMap::new();
    let mut entries = BTreeMap::new();
    for (path, entry) in drafts {
        cancel.check()?;
        let mut art = BTreeMap::new();
        for (&kind, item) in &entry.patch.art {
            let picture = if let Some(p) = item {
                let key = seen
                    .entry(p.data.as_ptr())
                    .or_insert_with(|| blake3::hash(&p.data).to_hex().to_string());
                let file = images.join(key.as_str());
                if used.insert(key.clone()) && !file.is_file() {
                    atomic(&file, &p.data)?;
                }
                Some(StoredPicture {
                    description: p.description.clone(),
                    mime: p.mime.clone(),
                    blob: key.clone(),
                })
            } else {
                None
            };
            art.insert(kind, picture);
        }
        entries.insert(
            path.clone(),
            Stored {
                stamp: entry.stamp,
                fields: entry.patch.fields.clone(),
                name: entry.patch.name.clone(),
                art,
            },
        );
    }
    let bytes = serde_json::to_vec(&Manifest {
        version: 1,
        tracks: entries,
    })?;
    cancel.check()?;
    atomic(&base.join("drafts.json"), &bytes)?;
    // Remove only cache files produced by this store, after publishing the new manifest.
    for e in fs::read_dir(images)?.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if name.len() == 64
            && name.bytes().all(|b| b.is_ascii_hexdigit())
            && !used.contains(&name)
            && e.file_type().is_ok_and(|t| t.is_file())
            && fs::read(e.path()).is_ok_and(|data| blake3::hash(&data).to_hex().as_str() == name)
        {
            let _ = fs::remove_file(e.path());
        }
    }
    Ok(())
}

pub fn load(base: &Path) -> Result<Drafts> {
    let file = base.join("drafts.json");
    if !file.try_exists()? {
        return Ok(Drafts::new());
    }
    let manifest: Manifest = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(manifest.version == 1, "Unknown drafts version");
    let mut blobs = HashMap::<String, Arc<[u8]>>::new();
    let mut drafts = Drafts::new();
    for (path, item) in manifest.tracks {
        ensure!(path.is_absolute(), "Expected an absolute draft path");
        for (k, v) in &item.fields {
            validate(k, v)?;
        }
        if let Some(name) = &item.name {
            check_relative(name)?;
            ensure!(
                name.extension() == path.extension(),
                "Unexpected extension in draft"
            );
        }
        let mut art = BTreeMap::new();
        for (kind, picture) in item.art {
            let picture = if let Some(p) = picture {
                let hash = blake3::Hash::from_hex(&p.blob)?;
                let data = if let Some(data) = blobs.get(&p.blob) {
                    data.clone()
                } else {
                    let file = base.join("artwork").join(&p.blob);
                    let meta = fs::symlink_metadata(&file)?;
                    ensure!(
                        meta.is_file() && meta.len() <= MAX_PICTURE_BYTES as u64,
                        "Invalid artwork cache"
                    );
                    let data: Arc<[u8]> = fs::read(file)?.into();
                    ensure!(
                        blake3::hash(&data) == hash,
                        "The staged artwork has changed"
                    );
                    blobs.insert(p.blob, data.clone());
                    data
                };
                Some(Picture {
                    kind,
                    description: p.description,
                    mime: p.mime,
                    data,
                })
            } else {
                None
            };
            art.insert(kind, picture);
        }
        drafts.insert(
            path,
            Entry {
                stamp: item.stamp,
                patch: Patch {
                    name: item.name,
                    fields: item.fields,
                    art,
                },
            },
        );
    }
    Ok(drafts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{edit::History, media};
    #[test]
    fn restart_and_shared_image_storage() -> Result<()> {
        let cancel = Cancel::default();
        let base = tempfile::tempdir()?;
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples");
        let tracks = [
            media::read(&dir.join("01.flac"), &cancel)?,
            media::read(&dir.join("02.flac"), &cancel)?,
        ];
        let pic = Picture::from_file(&dir.join("cover.jpg"), 3)?;
        let mut h = History::default();
        h.edit(&tracks, None, |_, t, p| {
            p.art.insert(3, Some(pic.clone()));
            p.put(&t.tags, "COMMENT", vec!["Draft".into()])
        })?;
        save(base.path(), h.pending(), &cancel)?;
        assert_eq!(fs::read_dir(base.path().join("artwork"))?.count(), 1);
        let mut restored = History::restore(load(base.path())?);
        assert_eq!(h.pending(), restored.pending());
        let mut changed = tracks[1].clone();
        changed.stamp.inode += 1;
        assert!(restored.patch(&changed).is_err());
        restored.discard(tracks.iter().map(|t| t.path.clone()));
        save(base.path(), restored.pending(), &cancel)?;
        assert_eq!(fs::read_dir(base.path().join("artwork"))?.count(), 0);
        Ok(())
    }
}
