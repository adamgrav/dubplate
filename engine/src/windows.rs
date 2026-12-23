//! File identity, volume checks and publication on Windows.
#![allow(unsafe_code)]
use crate::media::Stamp;
use anyhow::{Context, Result, ensure};
use std::ffi::OsString;
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::windows::{
    ffi::{OsStrExt, OsStringExt},
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use std::path::Path;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{
    ERROR_HANDLE_EOF, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, GetFileSecurityW, SE_DACL_AUTO_INHERIT_REQ, SE_DACL_AUTO_INHERITED,
    SetFileSecurityW,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ADD_FILE, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_TEMPORARY, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_WRITE_DATA, FileBasicInfo, FindClose, FindFirstStreamW, FindNextStreamW,
    FindStreamInfoStandard, GetDriveTypeW, GetFileInformationByHandle,
    GetFileInformationByHandleEx, GetVolumeInformationW, GetVolumePathNameW,
    MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileAttributesW, WIN32_FIND_STREAM_DATA,
};
use windows_sys::Win32::System::SystemServices::FILE_READ_ONLY_VOLUME;
use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;

/// How long to wait for other programs to let go of a file.
const PATIENCE: Duration = Duration::from_secs(3);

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

fn information(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: a live handle and a writable structure of the expected type.
    check(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
    Ok(info)
}

fn identity(file: &File) -> io::Result<(u64, u64)> {
    let info = information(file)?;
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
        // when a file dialog adds a tracking ID for the Recent list. Saves lock
        // out other writers instead, see `hold`.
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
/// refuses an existing destination and never falls back to copying. Virus
/// scanners and players can hold a file for a moment, so wait for them.
pub fn rename(a: &Path, b: &Path) -> Result<()> {
    let (from, to) = (wide(a)?, wide(b)?);
    // SAFETY: both paths are terminated and outlive the call.
    patiently(|| check(unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) }))
        .map_err(|e| explain(e, a))
}

pub fn publish(a: &Path, b: &Path) -> Result<()> {
    // Staged files carry the temporary attribute, which must not outlive them.
    set_attributes(a, attributes(a)? & !FILE_ATTRIBUTE_TEMPORARY)?;
    rename(a, b).with_context(|| format!("Cannot publish {} without overwriting", b.display()))
}

fn busy(error: &io::Error) -> bool {
    error
        .raw_os_error()
        .is_some_and(|e| [ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION].contains(&(e as u32)))
}

fn patiently<T>(mut attempt: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let start = Instant::now();
    loop {
        match attempt() {
            Err(e) if busy(&e) && start.elapsed() < PATIENCE => {
                std::thread::sleep(Duration::from_millis(40));
            }
            result => return result,
        }
    }
}

fn explain(error: io::Error, path: &Path) -> anyhow::Error {
    if busy(&error) {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        anyhow::Error::new(error).context(format!(
            "Another program is using {name}. Close it and try again."
        ))
    } else {
        error.into()
    }
}

pub fn attributes(path: &Path) -> Result<u32> {
    Ok(inspect(path, FILE_READ_ATTRIBUTES)?
        .metadata()?
        .file_attributes())
}

pub fn set_attributes(path: &Path, attributes: u32) -> Result<()> {
    let path = wide(path)?;
    let value = match attributes & !FILE_ATTRIBUTE_NORMAL {
        0 => FILE_ATTRIBUTE_NORMAL,
        value => value,
    };
    // SAFETY: a terminated path that outlives the call.
    Ok(check(unsafe { SetFileAttributesW(path.as_ptr(), value) })?)
}

pub fn links(path: &Path) -> Result<u32> {
    Ok(information(&inspect(path, FILE_READ_ATTRIBUTES)?)?.nNumberOfLinks)
}

/// Check permission to replace a file. One that is merely in use passes,
/// because it may be free again by the time of a save.
pub fn replaceable(path: &Path) -> Result<()> {
    match inspect(path, DELETE | FILE_WRITE_DATA) {
        Err(e) if !busy(&e) => Err(e)
            .context("No permission to replace this file. Check its Properties or export a copy."),
        _ => Ok(()),
    }
}

/// Wait until no program keeps a file from being renamed.
pub fn available(path: &Path) -> Result<()> {
    patiently(|| inspect(path, DELETE))
        .map(drop)
        .map_err(|e| explain(e, path))
}

/// Open for reading and refuse writers until the handle closes.
pub fn hold(path: &Path) -> Result<File> {
    patiently(|| {
        OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
            .open(path)
    })
    .map_err(|e| explain(e, path))
}

/// Write a folder's renames to the disk.
pub fn sync_dir(path: &Path) -> Result<()> {
    inspect(path, FILE_READ_ATTRIBUTES | FILE_ADD_FILE)?.sync_all()?;
    Ok(())
}

/// Names and sizes of the data streams beside a file's main content.
pub fn streams(path: &Path) -> Result<Vec<(OsString, u64)>> {
    let path = wide(path)?;
    let mut data = WIN32_FIND_STREAM_DATA::default();
    let mut found = Vec::new();
    // SAFETY: a terminated path and a writable structure of the standard
    // level. The handle is closed exactly once, after its last use.
    unsafe {
        let search = FindFirstStreamW(
            path.as_ptr(),
            FindStreamInfoStandard,
            (&raw mut data).cast(),
            0,
        );
        if search == INVALID_HANDLE_VALUE {
            let error = io::Error::last_os_error();
            ensure!(
                error.raw_os_error() == Some(ERROR_HANDLE_EOF as i32),
                "Cannot list attached data streams. {error}"
            );
            return Ok(found);
        }
        let end = loop {
            let name = &data.cStreamName;
            let length = name.iter().position(|&u| u == 0).unwrap_or(name.len());
            let name = OsString::from_wide(&name[..length]);
            if name != "::$DATA" {
                found.push((name, data.StreamSize as u64));
            }
            if FindNextStreamW(search, (&raw mut data).cast()) == 0 {
                break io::Error::last_os_error();
            }
        };
        FindClose(search);
        ensure!(
            end.raw_os_error() == Some(ERROR_HANDLE_EOF as i32),
            "Cannot list attached data streams. {end}"
        );
    }
    Ok(found)
}

pub fn copy_streams(from: &Path, to: &Path) -> Result<()> {
    for (name, _) in streams(from)? {
        let at = |path: &Path| {
            let mut path = path.as_os_str().to_owned();
            path.push(&name);
            path
        };
        let data = std::fs::read(at(from))?;
        std::fs::write(at(to), &data)?;
        ensure!(
            std::fs::read(at(to))? == data,
            "Could not retain an attached data stream"
        );
    }
    let sorted = |path| {
        streams(path).map(|mut s| {
            s.sort();
            s
        })
    };
    ensure!(
        sorted(from)? == sorted(to)?,
        "Could not retain attached data streams"
    );
    Ok(())
}

/// The access list as stored, in a self-relative security descriptor.
/// Aligned storage, since the system reads structures from it.
fn permissions(path: &Path) -> Result<Vec<u32>> {
    let path = wide(path)?;
    let mut size = 0;
    // SAFETY: a terminated path. A null buffer of size zero asks for the size.
    unsafe {
        GetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut size,
        )
    };
    let mut data = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: the buffer holds at least the requested number of bytes.
    check(unsafe {
        GetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION,
            data.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    })
    .context("Cannot read permissions")?;
    ensure!(data.len() >= 5, "Cannot read permissions");
    Ok(data)
}

/// Copy the access list without letting the folder's inherited entries alter it.
/// Ownership passes to the current account, like any file it creates.
pub fn copy_permissions(from: &Path, to: &Path) -> Result<()> {
    let wanted = permissions(from)?;
    if permissions(to)? == wanted {
        return Ok(());
    }
    // The control bits fill the upper half of the first field. Asking for
    // the "inherited" bit is what makes the system store it.
    let mut request = wanted.clone();
    if request[0] >> 16 & u32::from(SE_DACL_AUTO_INHERITED) != 0 {
        request[0] |= u32::from(SE_DACL_AUTO_INHERIT_REQ) << 16;
    }
    let path = wide(to)?;
    // SAFETY: a terminated path and a complete descriptor from the system.
    check(unsafe {
        SetFileSecurityW(
            path.as_ptr(),
            DACL_SECURITY_INFORMATION,
            request.as_ptr() as *mut _,
        )
    })
    .context("Cannot retain permissions")?;
    ensure!(permissions(to)? == wanted, "Could not retain permissions");
    Ok(())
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
