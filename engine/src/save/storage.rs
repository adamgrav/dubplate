//! Local volume and file checks used by tagging and conversion.
use crate::media::{Stamp, Track};
use anyhow::{Context, Result, bail, ensure};
use rustix::fs::{self, Access, AtFlags, CWD, RenameFlags};
use std::fs::{self as stdfs, File};
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub fn parent(path: &Path) -> Result<&Path> {
    path.parent().context("Expected a parent folder")
}

pub fn missing(path: &Path) -> Result<bool> {
    match stdfs::symlink_metadata(path) {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e.into()),
    }
}
/// Reject symlinks in derived subdirectories. The user-chosen root may
/// itself be an alias (including macOS /var), resolved before planning.
pub fn folder(root: &Path, target: &Path, create: bool) -> Result<PathBuf> {
    let rel = parent(target)?
        .strip_prefix(root)
        .context("Output left the selected folder")?;
    let mut at = root.to_path_buf();
    ensure!(stdfs::canonicalize(root)? == root, "Output folder moved");
    for component in rel.components() {
        let std::path::Component::Normal(part) = component else {
            bail!("Unexpected output path")
        };
        let next = at.join(part);
        if missing(&next)? {
            if !create {
                break;
            }
            stdfs::create_dir(&next)?;
        }
        ensure!(
            stdfs::symlink_metadata(&next)?.is_dir(),
            "Output path includes a file or link"
        );
        at = next;
    }
    writable(&at)?;
    Ok(at)
}
pub fn writable(path: &Path) -> Result<()> {
    let meta = stdfs::symlink_metadata(path)?;
    ensure!(
        meta.is_dir() && meta.mode() & 0o222 != 0,
        "Folder is read-only"
    );
    fs::accessat(
        CWD,
        path,
        Access::WRITE_OK | Access::EXEC_OK,
        AtFlags::empty(),
    )
    .context("Folder is not writable")?;
    Ok(())
}
pub fn space(path: &Path, required: u64) -> Result<()> {
    let available = fs2::available_space(path)?;
    ensure!(
        available >= required,
        "Not enough free space. Need {} MB, have {} MB.",
        required.div_ceil(1_000_000),
        available / 1_000_000
    );
    Ok(())
}
#[cfg(target_os = "macos")]
pub fn local(path: &Path, apfs: bool) -> Result<()> {
    let vol = fs::statfs(path)?;
    ensure!(
        vol.f_flags & libc::MNT_LOCAL as u32 != 0,
        "Network volumes are read-only"
    );
    ensure!(
        vol.f_flags & libc::MNT_RDONLY as u32 == 0,
        "Volume is read-only"
    );
    if apfs {
        let kind: Vec<u8> = vol
            .f_fstypename
            .iter()
            .take_while(|&&v| v != 0)
            .map(|&v| v as u8)
            .collect();
        ensure!(
            kind == b"apfs",
            "Direct saves require local APFS. Export a copy instead."
        );
    }
    Ok(())
}
#[cfg(not(target_os = "macos"))]
pub fn local(_path: &Path, apfs: bool) -> Result<()> {
    ensure!(
        !apfs,
        "Direct saves are only enabled on macOS with local APFS"
    );
    Ok(())
}
pub fn direct(t: &Track) -> Result<()> {
    // Check permissions and flags on the same metadata as the stamp.
    let meta = t.stamp.checked_metadata(&t.path)?;
    ensure!(
        meta.nlink() == 1,
        "Multiple filenames share this file. Export a copy to keep those links intact."
    );
    ensure!(
        meta.mode() & 0o222 != 0,
        "This file is read-only. Check its permissions in Finder or export a copy."
    );
    ensure!(
        meta.mode() & 0o7000 == 0,
        "Dubplate cannot preserve these access permissions during replacement. Export a copy."
    );
    ensure!(
        meta.uid() == rustix::process::geteuid().as_raw(),
        "Only the owner can replace this file"
    );
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::MetadataExt as MacMetadataExt;
        // APFS exchanges document IDs with the names on RENAME_SWAP.
        // UF_TRACKED alone is common on writable documents. Never clear
        // flags on an original or whitelist a second flag along with it.
        let flags = MacMetadataExt::st_flags(&meta);
        ensure!(
            flags & (libc::UF_IMMUTABLE | libc::SF_IMMUTABLE) == 0,
            "This file is locked. Unlock it in Finder or export a copy."
        );
        ensure!(
            flags & !libc::UF_TRACKED == 0,
            "Dubplate cannot preserve a macOS file attribute during replacement. Export a copy."
        );
    }
    fs::accessat(CWD, &t.path, Access::WRITE_OK, AtFlags::empty()).context(
        "No permission to replace this file. Check permissions in Finder or export a copy.",
    )?;
    writable(parent(&t.path)?)?;
    local(&t.path, true)
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn copy_metadata(source: &File, dest: &File) -> Result<()> {
    let state = fs::copyfile_state_alloc()?;
    // SAFETY: this opaque state was just allocated by copyfile_state_alloc.
    // The two live descriptors and unique state outlive the synchronous call.
    // Only metadata is copied. The state is freed exactly once, even on error.
    let (result, cleanup) = unsafe {
        let copied = fs::fcopyfile(source, dest, state, fs::CopyfileFlags::METADATA);
        (copied, fs::copyfile_state_free(state))
    };
    result.context("Cannot preserve file metadata")?;
    cleanup?;
    Ok(())
}
pub fn preserve(t: &Track, tmp: &File) -> Result<()> {
    let source = File::open(&t.path)?;
    let meta = source.metadata()?;
    ensure!(
        meta.ino() == t.stamp.inode && meta.dev() == t.stamp.device,
        "Source changed before copying attributes"
    );
    #[cfg(target_os = "macos")]
    copy_metadata(&source, tmp)?;
    tmp.set_modified(meta.modified()?)?;
    tmp.sync_all()?;
    let new = tmp.metadata()?;
    ensure!(
        meta.mode() == new.mode() && meta.uid() == new.uid() && meta.gid() == new.gid(),
        "Could not retain permissions and ownership"
    );
    ensure!(
        new.mtime() == meta.mtime() && new.mtime_nsec() == meta.mtime_nsec(),
        "Could not retain modification time"
    );
    use xattr::FileExt;
    for name in source.list_xattr()? {
        ensure!(
            source.get_xattr(&name)? == tmp.get_xattr(&name)?,
            "Could not retain extended attribute {}",
            name.to_string_lossy()
        );
    }
    t.stamp.check(&t.path)
}

pub fn sync_dir(path: &Path) -> Result<()> {
    File::open(path)?.sync_all()?;
    Ok(())
}
pub fn exchange(a: &Path, b: &Path) -> Result<()> {
    fs::renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE)
        .context("Cannot atomically exchange files")?;
    Ok(())
}
pub fn publish(a: &Path, b: &Path) -> Result<()> {
    fs::renameat_with(CWD, a, CWD, b, RenameFlags::NOREPLACE)
        .with_context(|| format!("Cannot publish {} without overwriting", b.display()))?;
    Ok(())
}
pub fn matches(path: &Path, s: Stamp) -> bool {
    // Renaming changes ctime. Retain all other identity checks across a swap.
    Stamp::read(path).is_ok_and(|t| {
        t.device == s.device && t.inode == s.inode && t.size == s.size && t.modified == s.modified
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::{media, tools::Cancel};
    #[allow(unsafe_code)]
    fn document_id(file: &File) -> u32 {
        use std::os::fd::AsRawFd;
        let mut attrs = libc::attrlist {
            bitmapcount: 5,
            reserved: 0,
            commonattr: libc::ATTR_CMN_DOCUMENT_ID,
            volattr: 0,
            dirattr: 0,
            fileattr: 0,
            forkattr: 0,
        };
        let mut data = [0u32; 2];
        // SAFETY: an open descriptor and live, aligned buffers for the
        // attribute selector and returned length + document ID.
        let status = unsafe {
            libc::fgetattrlist(
                file.as_raw_fd(),
                (&raw mut attrs).cast(),
                data.as_mut_ptr().cast(),
                std::mem::size_of_val(&data),
                libc::FSOPT_ATTR_CMN_EXTENDED,
            )
        };
        assert_eq!(status, 0, "{}", std::io::Error::last_os_error());
        assert_eq!(data[0], 8);
        data[1]
    }

    #[test]
    #[allow(unsafe_code)]
    fn tracked_documents_keep_their_id_across_save_rename_and_restore() -> Result<()> {
        use crate::{
            edit::Patch,
            save::{self, Item, Mode, Plan},
        };
        use std::os::fd::AsRawFd;
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let path = root.join("original.flac");
        let target = root.join("moved.flac");
        stdfs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
            &path,
        )?;
        let original = stdfs::read(&path)?;
        let file = File::open(&path)?;
        let cancel = Cancel::default();
        for flags in [libc::UF_TRACKED | libc::UF_HIDDEN, libc::UF_TRACKED] {
            // SAFETY: the live descriptor belongs to this disposable fixture.
            assert_eq!(unsafe { libc::fchflags(file.as_raw_fd(), flags) }, 0);
            let audio = media::read(&path, &cancel)?;
            assert_eq!(direct(&audio).is_ok(), flags == libc::UF_TRACKED);
        }
        let id = document_id(&file);
        assert_ne!(id, 0);
        drop(file);
        for rename in [false, true] {
            let track = media::read(&path, &cancel)?;
            let mut patch = Patch::default();
            patch.put(&track.tags, "TITLE", vec!["Tracked".into()])?;
            if rename {
                patch.rename(&path, "moved.flac".into())?;
            }
            let plan = Plan::build(vec![Item { track, patch }], Mode::Update, &cancel)?;
            let report = save::run(plan, &root.join("journal"), &cancel, |_| {})?;
            assert_eq!(report.error, None);
            let saved = if rename { &target } else { &path };
            assert_eq!(document_id(&File::open(saved)?), id);
            assert_eq!(media::read(saved, &cancel)?.get("TITLE"), "Tracked");
            let mut journal = save::Journal::open(&report.journal)?;
            journal.restore(0)?;
            assert_eq!(document_id(&File::open(&path)?), id);
            assert_eq!(stdfs::read(&path)?, original);
            journal.cleanup(0)?;
        }
        Ok(())
    }

    #[test]
    fn sibling_swap_and_restore() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("input.flac");
        stdfs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
            &path,
        )?;
        xattr::set(&path, "org.dubplate.test", b"fixture")?;
        let t = media::read(&path, &Cancel::default())?;
        direct(&t)?;
        let tmp = tempfile::NamedTempFile::new_in(dir.path())?;
        preserve(&t, tmp.as_file())?;
        let stamp = Stamp::read(tmp.path())?;
        exchange(&path, tmp.path())?;
        sync_dir(dir.path())?;
        assert!(matches(&path, stamp));
        assert!(matches(tmp.path(), t.stamp));
        assert_eq!(
            xattr::get(&path, "org.dubplate.test")?,
            Some(b"fixture".to_vec())
        );
        exchange(&path, tmp.path())?;
        assert!(matches(&path, t.stamp));
        assert!(space(dir.path(), u64::MAX).is_err());
        Ok(())
    }
}
