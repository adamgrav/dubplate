//! File identity, volume checks and publication on Windows.
#![allow(unsafe_code)]
use crate::media::Stamp;
use anyhow::{Context, Result, ensure};
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::windows::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::path::Path;
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ADD_FILE, FILE_ATTRIBUTE_NORMAL, FILE_BASIC_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FileBasicInfo,
    GetDriveTypeW, GetFileInformationByHandle, GetFileInformationByHandleEx, GetVolumeInformationW,
    GetVolumePathNameW, MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileAttributesW,
};
use windows_sys::Win32::System::SystemServices::FILE_READ_ONLY_VOLUME;
use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Null-terminated UTF-16. Long paths need the verbatim prefix, which also
/// turns off separator conversion.
fn wide(path: &Path) -> Result<Vec<u16>> {
    let mut units: Vec<u16> = path.as_os_str().encode_wide().collect();
    ensure!(!units.contains(&0), "Unexpected character in path");
    if units.len() >= 240 && units.get(1) == Some(&u16::from(b':')) {
        for unit in &mut units {
            if *unit == u16::from(b'/') {
                *unit = u16::from(b'\\');
            }
        }
        units.splice(0..0, r"\\?\".encode_utf16());
    }
    units.push(0);
    Ok(units)
}

/// Open the entry itself, never the target of a link. Sharing everything
/// keeps an inspection from blocking other programs.
fn inspect(path: &Path, access: u32) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(access)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}

fn identity(file: &File) -> io::Result<(u64, u64)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: a live handle and a writable structure of the expected type.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    Ok((
        info.dwVolumeSerialNumber.into(),
        u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
    ))
}

/// Seconds and nanoseconds since 1970 from 100 ns intervals since 1601.
fn time(ticks: i64) -> (i64, i64) {
    const EPOCH: i64 = 11_644_473_600;
    (
        ticks.div_euclid(10_000_000) - EPOCH,
        ticks.rem_euclid(10_000_000) * 100,
    )
}

pub fn stamp(path: &Path) -> Result<(Stamp, Metadata)> {
    let file = inspect(path, FILE_READ_ATTRIBUTES)
        .with_context(|| format!("Cannot inspect {}", path.display()))?;
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "Expected a regular file, links are skipped");
    let mut basic = FILE_BASIC_INFO::default();
    // SAFETY: a live handle and a writable buffer with its exact size.
    check(unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            (&raw mut basic).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    })?;
    let (device, inode) = identity(&file)?;
    let stamp = Stamp {
        device,
        inode,
        size: meta.file_size(),
        modified: time(basic.LastWriteTime),
        // Not ChangeTime. Windows updates it without touching the audio, for one
        // when a file dialog adds a tracking ID for the Recent list. An edit
        // that keeps both size and modification time therefore goes unnoticed,
        // which must be solved before originals can be updated here.
        changed: time(basic.LastWriteTime),
    };
    Ok((stamp, meta))
}

pub fn device(path: &Path) -> Result<u64> {
    Ok(identity(&inspect(path, FILE_READ_ATTRIBUTES)?)?.0)
}

/// Ask for permission to add a file without creating one.
pub fn writable(path: &Path) -> Result<()> {
    let folder =
        inspect(path, FILE_READ_ATTRIBUTES | FILE_ADD_FILE).context("Folder is not writable")?;
    ensure!(folder.metadata()?.is_dir(), "Folder is not writable");
    Ok(())
}

/// FAT and exFAT derive file identities from directory positions, so a rename
/// changes them and a published file can't be told from a replacement.
pub fn local(path: &Path) -> Result<()> {
    let path = wide(path)?;
    let mut root = vec![0u16; path.len().max(261)];
    // SAFETY: a terminated path and a writable buffer with its exact length.
    check(unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), root.len() as u32) })?;
    // SAFETY: the call above terminated the volume root.
    ensure!(
        unsafe { GetDriveTypeW(root.as_ptr()) } != DRIVE_REMOTE,
        "Network volumes are read-only"
    );
    let mut flags = 0;
    let mut kind = [0u16; 32];
    // SAFETY: a terminated root and writable outputs. Unused outputs are null.
    check(unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            std::ptr::null_mut(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut flags,
            kind.as_mut_ptr(),
            kind.len() as u32,
        )
    })?;
    ensure!(flags & FILE_READ_ONLY_VOLUME == 0, "Volume is read-only");
    let kind = String::from_utf16_lossy(&kind);
    let kind = kind.trim_end_matches('\0');
    ensure!(
        kind == "NTFS",
        "Dubplate can only write to NTFS drives on Windows. This one uses {kind}."
    );
    Ok(())
}

/// Rename within one volume. Without the replace and copy flags, Windows
/// refuses an existing destination and never falls back to copying.
pub fn publish(a: &Path, b: &Path) -> Result<()> {
    let (from, to) = (wide(a)?, wide(b)?);
    // Staged files carry the temporary attribute, which must not outlive them.
    // SAFETY: both paths are terminated and outlive these calls.
    check(unsafe { SetFileAttributesW(from.as_ptr(), FILE_ATTRIBUTE_NORMAL) })?;
    check(unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) })
        .with_context(|| format!("Cannot publish {} without overwriting", b.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;

    #[test]
    fn publishing_keeps_identity_and_never_overwrites() -> Result<()> {
        let dir = tempfile::tempdir()?;
        local(dir.path())?;
        writable(dir.path())?;
        let staged = tempfile::NamedTempFile::new_in(dir.path())?;
        fs::write(staged.path(), b"new")?;
        let taken = dir.path().join("taken.flac");
        fs::write(&taken, b"old")?;
        assert!(publish(staged.path(), &taken).is_err());
        assert_eq!(fs::read(&taken)?, b"old");
        assert_eq!(fs::read(staged.path())?, b"new");

        let before = Stamp::read(staged.path())?;
        let mut deep = dir.path().to_path_buf();
        for _ in 0..6 {
            deep.push("a folder name that makes this path very long");
        }
        fs::create_dir_all(&deep)?;
        for target in [dir.path().join("free ∆.flac"), deep.join("free.flac")] {
            let from = if target.starts_with(&deep) {
                dir.path().join("free ∆.flac")
            } else {
                staged.path().to_path_buf()
            };
            publish(&from, &target)?;
            assert!(!from.exists());
            assert!(crate::save::storage::matches(&target, before));
            assert_eq!(fs::metadata(&target)?.file_attributes() & 0x100, 0);
        }
        Ok(())
    }

    #[test]
    fn stamps_notice_edits_and_replacements() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("track.flac");
        fs::write(&path, b"first")?;
        let first = Stamp::read(&path)?;
        first.check(&path)?;
        // Attributes are not an edit. New bytes are.
        let hidden = wide(&path)?;
        // SAFETY: a terminated path that outlives the call.
        check(unsafe { SetFileAttributesW(hidden.as_ptr(), FILE_ATTRIBUTE_HIDDEN) })?;
        first.check(&path)?;
        check(unsafe { SetFileAttributesW(hidden.as_ptr(), FILE_ATTRIBUTE_NORMAL) })?;
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&path, b"other")?;
        let edited = Stamp::read(&path)?;
        assert_eq!(edited.size, first.size);
        assert!(first.check(&path).is_err());

        let copy = dir.path().join("copy.flac");
        fs::write(&copy, b"other")?;
        fs::rename(&copy, &path)?;
        assert_ne!(Stamp::read(&path)?.inode, edited.inode);
        assert!(Stamp::read(dir.path()).is_err());
        Ok(())
    }

    #[test]
    fn times_use_the_unix_epoch() {
        assert_eq!(time(116_444_736_000_000_000), (0, 0));
        assert_eq!(time(116_444_736_000_000_001), (0, 100));
        assert_eq!(time(116_444_735_999_999_999), (-1, 999_999_900));
    }
}
