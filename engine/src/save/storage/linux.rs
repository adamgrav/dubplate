//! Linux writes are for local, caller-controlled trees. Check the actual
//! mount, including bind mounts, rather than inferring it from a path prefix.
use super::{canonicalize, parent};
use crate::edit::collision_key;
use anyhow::{Context, Result, ensure};
use rustix::fs::{self, AtFlags, CWD, OFlags, StatVfsMountFlags, StatxFlags};
use std::collections::HashMap;
use std::fs as stdfs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tempfile::NamedTempFile;

fn mount(path: &Path) -> Result<u64> {
    let flag = StatxFlags::MNT_ID;
    let stat = fs::statx(CWD, path, AtFlags::SYMLINK_NOFOLLOW, flag)?;
    ensure!(
        stat.stx_mask & flag.bits() != 0,
        "Cannot identify output mount"
    );
    Ok(stat.stx_mnt_id)
}

pub fn local(path: &Path, direct: bool) -> Result<()> {
    ensure!(!direct, "Direct saves are unavailable on Linux");
    ensure!(
        !stdfs::symlink_metadata(path)?.is_symlink(),
        "Output is a symbolic link"
    );
    let id = mount(path)?.to_string();
    // ext2, ext3 and ext4 share a statfs magic number. Ask the mount
    // namespace for the actual driver, failing closed without procfs.
    let mounts = stdfs::read("/proc/self/mountinfo")?;
    let mounts = String::from_utf8_lossy(&mounts);
    let kind = mounts
        .lines()
        .find(|line| line.split_once(' ').is_some_and(|(key, _)| key == id))
        .and_then(|line| line.split_once(" - "))
        .and_then(|(_, tail)| tail.split_ascii_whitespace().next());
    ensure!(
        matches!(kind, Some("ext4" | "btrfs")),
        "Linux outputs require local ext4 or Btrfs"
    );
    ensure!(
        !fs::statvfs(path)?
            .f_flag
            .contains(StatVfsMountFlags::RDONLY),
        "Volume is read-only"
    );
    Ok(())
}

/// The journal directory can be new. Validate the nearest existing
/// ancestor before creating anything and sync the new directory entries.
pub(crate) fn journal_dir(path: &Path) -> Result<()> {
    let path = std::path::absolute(path)?;
    let mut at = path.as_path();
    while super::missing(at)? {
        at = parent(at)?;
    }
    ensure!(
        canonicalize(at)? == at,
        "Expected a local journal directory"
    );
    local(at, false)?;
    let rel = path.strip_prefix(at)?;
    let mut at = at.to_path_buf();
    for part in rel.components() {
        ensure!(
            matches!(part, std::path::Component::Normal(_)),
            "Invalid journal path"
        );
        let next = at.join(part);
        stdfs::create_dir(&next)?;
        super::sync_dir(&at)?;
        at = next;
    }
    Ok(())
}

/// Bind review to the deepest existing parent. During staging bind the
/// actual output directory too, including any newly created components.
#[derive(Clone, Debug)]
pub(crate) struct Directory {
    path: PathBuf,
    mount: u64,
    device: u64,
    // Keep the inode allocated. A removed folder can otherwise lend its
    // inode number to its replacement before we next check the path.
    handle: Arc<stdfs::File>,
}

impl Directory {
    pub(crate) fn review(cache: &mut HashMap<PathBuf, Self>, path: &Path) -> Result<Self> {
        if let Some(reviewed) = cache.get(path) {
            return Ok(reviewed.clone());
        }
        let reviewed = Self::read(path)?;
        cache.insert(path.into(), reviewed.clone());
        Ok(reviewed)
    }

    pub(crate) fn read(path: &Path) -> Result<Self> {
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let handle = stdfs::File::from(fs::open(path, flags, fs::Mode::empty())?);
        let meta = handle.metadata()?;
        let dir = Self {
            path: path.into(),
            mount: mount(path)?,
            device: meta.dev(),
            handle: Arc::new(handle),
        };
        dir.check_identity()?;
        Ok(dir)
    }

    fn check_identity(&self) -> Result<()> {
        let meta = stdfs::symlink_metadata(&self.path)?;
        ensure!(
            canonicalize(&self.path)? == self.path
                && meta.is_dir()
                && mount(&self.path)? == self.mount
                && meta.dev() == self.device
                && meta.ino() == self.handle.metadata()?.ino(),
            "Output directory changed since review"
        );
        Ok(())
    }

    pub(crate) fn check(&self) -> Result<()> {
        self.check_identity()?;
        local(&self.path, false)?;
        super::writable(&self.path)
    }

    /// Do not let automatic tempfile cleanup unlink a different file if
    /// the caller moved the parent or replaced the temporary name.
    pub(crate) fn check_stage(&self, tmp: &mut NamedTempFile) -> Result<()> {
        tmp.disable_cleanup(true);
        let open = tmp.as_file().metadata()?;
        if let Err(moved) = self.check_identity() {
            // The old folder may still contain our file. Address it through
            // its pinned directory, never through an aliased parent.
            let name = tmp.path().file_name().context("Missing staging name")?;
            if let Ok(at) = fs::statat(&*self.handle, name, AtFlags::SYMLINK_NOFOLLOW)
                && at.st_dev == open.dev()
                && at.st_ino == open.ino()
            {
                fs::unlinkat(&*self.handle, name, AtFlags::empty())?;
                self.handle.sync_all()?;
            }
            return Err(moved);
        }
        let named = stdfs::symlink_metadata(tmp.path())?;
        ensure!(
            named.is_file() && named.dev() == open.dev() && named.ino() == open.ino(),
            "Staging file was replaced"
        );
        tmp.disable_cleanup(false);
        ensure!(named.nlink() == 1, "Staging file was linked");
        local(&self.path, false)?;
        super::writable(&self.path)
    }

    pub(super) fn check_child(&self, path: &Path) -> Result<()> {
        ensure!(
            mount(path)? == self.mount && stdfs::metadata(path)?.dev() == self.device,
            "Output crosses a mount or subvolume"
        );
        Ok(())
    }
}

/// Detect differently spelled parents in a batch before the first track
/// creates a directory that would prevent a later track from being saved.
pub(crate) fn check_folders<'a>(targets: impl Iterator<Item = &'a Path>) -> Result<()> {
    let mut folders = HashMap::new();
    for path in targets {
        for dir in path.ancestors().skip(1) {
            if let Some(other) = folders.insert(collision_key(dir), dir) {
                ensure!(
                    other == dir,
                    "Ambiguous output folders: {} and {}",
                    other.display(),
                    dir.display()
                );
                break;
            }
        }
    }
    Ok(())
}

/// The exact name is checked separately, atomically at publication. Also
/// refuse other spellings that would be ambiguous on a desktop volume.
pub(crate) fn check_spelling(path: &Path) -> Result<()> {
    let dir = parent(path)?;
    let name = path.file_name().context("Missing output name")?;
    let key = collision_key(Path::new(name));
    for entry in stdfs::read_dir(dir)? {
        let other = entry?.file_name();
        ensure!(
            other == name || collision_key(Path::new(&other)) != key,
            "Name conflicts by case or Unicode spelling: {}",
            path.display()
        );
    }
    Ok(())
}
