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
    #[serde(default)]
    source: Option<[u8; 32]>,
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

/// A manifest revision belongs to one app instance. Do not let a stale
/// window replace drafts or reclaim artwork published by another window.
pub struct Session {
    base: PathBuf,
    revision: Option<blake3::Hash>,
}

struct Guard(fs::File);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn lock(base: &Path) -> Result<Guard> {
    fs::create_dir_all(base)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(base.join("drafts.lock"))?;
    file.try_lock()
        .context("Another window is storing drafts. Try again.")?;
    Ok(Guard(file))
}

fn read(base: &Path) -> Result<Option<Vec<u8>>> {
    let path = base.join("drafts.json");
    match fs::symlink_metadata(&path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        result => {
            ensure!(result?.is_file(), "Expected a regular drafts file");
            Ok(Some(fs::read(path)?))
        }
    }
}

impl Session {
    /// Allow a later retry after a transient opening error. This session
    /// can only publish if there is still no manifest on disk.
    pub fn empty(base: &Path) -> Self {
        Self {
            base: base.into(),
            revision: None,
        }
    }

    pub fn open(base: &Path) -> Result<(Self, Drafts)> {
        let _guard = lock(base)?;
        let bytes = read(base)?;
        let revision = bytes.as_deref().map(blake3::hash);
        let records = match bytes {
            Some(data) => decode(base, &data)?,
            None => Drafts::new(),
        };
        Ok((
            Self {
                base: base.into(),
                revision,
            },
            records,
        ))
    }

    pub fn save(&mut self, drafts: &Drafts, cancel: &Cancel) -> Result<()> {
        cancel.check()?;
        let base = &self.base;
        let _guard = lock(base)?;
        ensure!(
            read(base)?.as_deref().map(blake3::hash) == self.revision,
            "The drafts on disk changed in another session. Export your edits before quitting."
        );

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
                    if used.insert(key.clone()) {
                        if file.try_exists()? {
                            ensure!(
                                fs::symlink_metadata(&file)?.is_file()
                                    && fs::read(&file)?.as_slice() == p.data.as_ref(),
                                "The staged artwork has changed"
                            );
                        } else {
                            atomic(&file, &p.data)?;
                        }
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
                    source: entry.source,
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
        self.revision = Some(blake3::hash(&bytes));
        // Remove only cache files produced by this store, after publishing the new manifest.
        let Ok(files) = fs::read_dir(images) else {
            return Ok(());
        };
        for e in files.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.len() == 64
                && name.bytes().all(|b| b.is_ascii_hexdigit())
                && !used.contains(&name)
                && e.file_type().is_ok_and(|t| t.is_file())
                && fs::read(e.path())
                    .is_ok_and(|data| blake3::hash(&data).to_hex().as_str() == name)
            {
                let _ = fs::remove_file(e.path());
            }
        }
        Ok(())
    }
}

fn decode(base: &Path, bytes: &[u8]) -> Result<Drafts> {
    let manifest: Manifest = serde_json::from_slice(bytes)?;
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
                source: item.source,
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
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples");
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
        let (mut original, _) = Session::open(base.path())?;
        let (mut stale, _) = Session::open(base.path())?;
        original.save(h.pending(), &cancel)?;
        assert!(stale.save(&Drafts::new(), &cancel).is_err());
        assert_eq!(fs::read_dir(base.path().join("artwork"))?.count(), 1);
        let (mut session, drafts) = Session::open(base.path())?;
        let mut restored = History::restore(drafts);
        assert_eq!(h.pending(), restored.pending());
        let mut changed = tracks[1].clone();
        changed.stamp.inode += 1;
        assert!(restored.patch(&changed).is_err());
        restored.discard(tracks.iter().map(|t| t.path.clone()));
        session.save(restored.pending(), &cancel)?;
        assert_eq!(fs::read_dir(base.path().join("artwork"))?.count(), 0);
        assert!(original.save(h.pending(), &cancel).is_err());
        assert!(
            Session::empty(base.path())
                .save(h.pending(), &cancel)
                .is_err()
        );
        assert!(Session::open(base.path())?.1.is_empty());
        Ok(())
    }
}
