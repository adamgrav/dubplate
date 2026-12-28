//! Permission checks, attribute copies and atomic renames on Unix.
#[cfg(not(target_os = "linux"))]
use super::parent;
use crate::media::Track;
use anyhow::{Context, Result, ensure};
use rustix::fs::{self, Access, AtFlags, CWD, RenameFlags};
use std::ffi::OsStr;
use std::fs::{self as stdfs, File};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

pub fn device(path: &Path) -> Result<u64> {
    Ok(stdfs::metadata(path)?.dev())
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
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn local(_path: &Path, apfs: bool) -> Result<()> {
    ensure!(
        !apfs,
        "Direct saves are only enabled on macOS with local APFS"
    );
    Ok(())
}
#[cfg(not(target_os = "linux"))]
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
    super::local(&t.path, true)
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

fn xattr_matches(name: &OsStr, original: Option<&[u8]>, staged: Option<&[u8]>) -> bool {
    let (Some(original), Some(staged)) = (original, staged) else {
        return false;
    };
    // macOS can give the new inode its own access entry at creation.
    // fcopyfile can merge the entries before RENAME_SWAP keeps each MACL
    // with its name. Require a readable value without interpreting it.
    original == staged || (cfg!(target_os = "macos") && name == "com.apple.macl")
}

pub fn preserve(t: &Track, tmp: &tempfile::NamedTempFile) -> Result<()> {
    let tmp = tmp.as_file();
    let source = File::open(&t.path)?;
    let meta = source.metadata()?;
    ensure!(
        meta.ino() == t.stamp.inode && meta.dev() == t.stamp.device,
        "Source changed before copying attributes"
    );
    let times = stdfs::FileTimes::new().set_modified(meta.modified()?);
    #[cfg(target_os = "linux")]
    let times = {
        super::linux::attributes::copy(&source, tmp)?;
        times.set_accessed(meta.accessed()?)
    };
    #[cfg(target_os = "macos")]
    let times = {
        use std::os::macos::fs::FileTimesExt;
        copy_metadata(&source, tmp)?;
        // COPYFILE_STAT can leave the creation date equal to the mtime.
        times
            .set_created(meta.created()?)
            .set_accessed(meta.accessed()?)
    };
    tmp.set_times(times)?;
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
    #[cfg(target_os = "linux")]
    ensure!(
        super::linux::attributes::fingerprint(&source)?
            == super::linux::attributes::fingerprint(tmp)?,
        "Could not retain Linux file attributes"
    );
    #[cfg(target_os = "macos")]
    ensure!(
        new.created()? == meta.created()?,
        "Could not retain creation time"
    );
    use xattr::FileExt;
    for name in source.list_xattr()? {
        ensure!(
            xattr_matches(
                &name,
                source.get_xattr(&name)?.as_deref(),
                tmp.get_xattr(&name)?.as_deref(),
            ),
            "Could not retain extended attribute {}",
            name.to_string_lossy()
        );
    }
    t.stamp.check(&t.path)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn only_the_system_managed_macl_can_change_during_copy() {
    // Model a merge without encoding or installing real access records.
    let original = Some(b"source\0\0\0\0\0".as_slice());
    let merged = Some(b"sourcestage".as_slice());
    let macl = OsStr::new("com.apple.macl");
    assert!(xattr_matches(macl, original, merged));
    assert!(!xattr_matches(macl, original, None));
    assert!(!xattr_matches(macl, None, merged));
    for name in [
        "com.apple.macl.extra",
        "com.apple.MACL",
        "com.apple.lastuseddate#PS",
        "com.apple.metadata:_kMDItemUserTags",
        "org.dubplate.test",
    ] {
        assert!(xattr_matches(OsStr::new(name), original, original));
        assert!(!xattr_matches(OsStr::new(name), original, merged));
        assert!(!xattr_matches(OsStr::new(name), original, None));
    }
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
    #[cfg(target_os = "linux")]
    super::check_spelling(b)?;
    fs::renameat_with(CWD, a, CWD, b, RenameFlags::NOREPLACE)
        .with_context(|| format!("Cannot publish {} without overwriting", b.display()))?;
    Ok(())
}
/// The checks around an exchange notice other writers through ctime.
#[cfg(not(target_os = "linux"))]
pub fn hold(_: &Path) -> Result<()> {
    Ok(())
}
/// Open files can be renamed.
pub fn available(_: &Path) -> Result<()> {
    Ok(())
}
/// An atomic exchange has no intermediate state.
pub fn unsettled(_: &Path) -> bool {
    false
}
pub fn settle(_: &Path, _: &Path, _: [crate::media::Stamp; 2]) -> Result<()> {
    Ok(())
}
