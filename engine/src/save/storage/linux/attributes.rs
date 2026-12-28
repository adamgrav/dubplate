//! Linux metadata supported by the direct FLAC writer.
use anyhow::{Context, Result, ensure};
use rustix::fs::{self, Gid};
use std::ffi::OsString;
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use xattr::FileExt;

// An ordinary ext4 extent layout carries FS_EXTENT_FL even on a new file.
const FS_EXTENT_FL: u32 = 0x80000;

fn attributes(file: &File) -> Result<Vec<(OsString, Vec<u8>)>> {
    let mut attributes = Vec::new();
    for name in file.list_xattr()? {
        ensure!(
            name.as_bytes().starts_with(b"user."),
            "Cannot preserve extended attribute {}",
            name.to_string_lossy()
        );
        let value = file
            .get_xattr(&name)?
            .context("Missing extended attribute")?;
        attributes.push((name, value));
    }
    attributes.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(attributes)
}

pub(super) fn check_folder(file: &File) -> Result<()> {
    let meta = file.metadata()?;
    ensure!(
        meta.is_dir()
            && meta.uid() == rustix::process::geteuid().as_raw()
            && meta.mode() & 0o022 == 0,
        "Direct saves require an owned folder without group or public write access"
    );
    for name in file.list_xattr()? {
        ensure!(
            !name.as_bytes().starts_with(b"system.posix_acl_"),
            "Folder has an access or default ACL"
        );
    }
    Ok(())
}

pub(super) fn check_file(file: &File) -> Result<()> {
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1,
        "Expected a single-link regular file"
    );
    ensure!(
        meta.uid() == rustix::process::geteuid().as_raw(),
        "Only the owner can replace this file"
    );
    ensure!(
        meta.mode() & 0o600 == 0o600 && meta.mode() & 0o7133 == 0,
        "Direct saves require ordinary owner-writable files without execute, group or public write permissions"
    );
    let flags = fs::ioctl_getflags(file).context("Cannot read file flags")?;
    ensure!(
        matches!(flags.bits(), 0 | FS_EXTENT_FL),
        "Cannot preserve these file flags"
    );
    Ok(())
}

/// Record a digest of everything promised across replacement, including
/// the names and binary values of all visible user attributes. Exclude
/// inode identity, ctime, creation and access times, which can change.
pub(crate) fn fingerprint(file: &File) -> Result<String> {
    check_file(file)?;
    let meta = file.metadata()?;
    let mut hash = blake3::Hasher::new();
    for value in [
        meta.uid(),
        meta.gid(),
        meta.mode(),
        fs::ioctl_getflags(file)?.bits(),
    ] {
        hash.update(&value.to_le_bytes());
    }
    hash.update(&meta.mtime().to_le_bytes());
    hash.update(&meta.mtime_nsec().to_le_bytes());
    for (name, value) in attributes(file)? {
        for bytes in [name.as_bytes(), value.as_slice()] {
            hash.update(&(bytes.len() as u64).to_le_bytes());
            hash.update(bytes);
        }
    }
    Ok(hash.finalize().to_hex().to_string())
}

pub(crate) fn copy(source: &File, dest: &File) -> Result<()> {
    check_file(source)?;
    check_file(dest)?;
    let meta = source.metadata()?;
    ensure!(
        attributes(dest)?.is_empty(),
        "Unexpected attributes on the staging file"
    );
    if dest.metadata()?.gid() != meta.gid() {
        fs::fchown(dest, None, Some(Gid::from_raw(meta.gid()))).context("Cannot preserve group")?;
    }
    for (name, value) in attributes(source)? {
        dest.set_xattr(&name, &value)?;
    }
    dest.set_permissions(meta.permissions())?;
    Ok(())
}
