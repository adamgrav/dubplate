//! Linux writes are for local, caller-controlled trees. Check the actual
//! mount, including bind mounts, rather than inferring it from a path prefix.
use super::{canonicalize, parent};
use crate::edit::collision_key;
use anyhow::{Context, Result, ensure};
use rustix::fs::{self, AtFlags, CWD, StatVfsMountFlags, StatxFlags};
use std::fs as stdfs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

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
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Directory {
    path: PathBuf,
    mount: u64,
    device: u64,
    inode: u64,
}

impl Directory {
    pub(crate) fn read(path: &Path) -> Result<Self> {
        let meta = stdfs::symlink_metadata(path)?;
        ensure!(meta.is_dir(), "Expected an output directory");
        Ok(Self {
            path: path.into(),
            mount: mount(path)?,
            device: meta.dev(),
            inode: meta.ino(),
        })
    }

    pub(crate) fn check(&self) -> Result<()> {
        ensure!(
            canonicalize(&self.path)? == self.path && Self::read(&self.path)? == *self,
            "Output directory changed since review"
        );
        local(&self.path, false)
    }

    pub(super) fn check_child(&self, path: &Path) -> Result<()> {
        ensure!(
            mount(path)? == self.mount && stdfs::metadata(path)?.dev() == self.device,
            "Output crosses a mount or subvolume"
        );
        Ok(())
    }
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
