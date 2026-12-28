//! Local volume and file checks used by tagging and conversion.
use crate::media::Stamp;
use anyhow::{Context, Result, bail, ensure};
use std::fs as stdfs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub(crate) use linux::{
    Directory, check_folders, check_pair, check_spelling, fingerprint, journal_dir,
};
#[cfg(target_os = "linux")]
pub use linux::{direct, hold, local};
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

/// Keep the staging name bound to the open file through caller callbacks.
pub(crate) struct Stage {
    #[cfg(target_os = "linux")]
    directory: Directory,
}

impl Stage {
    pub(crate) fn new(_directory: &Path) -> Result<Self> {
        Ok(Self {
            #[cfg(target_os = "linux")]
            directory: Directory::read(_directory)?,
        })
    }

    pub(crate) fn check(&self, _tmp: &mut NamedTempFile) -> Result<()> {
        #[cfg(target_os = "linux")]
        self.directory.check_stage(_tmp)?;
        Ok(())
    }

    pub(crate) fn observe<T>(
        &self,
        tmp: &mut NamedTempFile,
        run: impl FnOnce(&NamedTempFile) -> T,
    ) -> Result<T> {
        #[cfg(not(target_os = "linux"))]
        return Ok(run(tmp));
        #[cfg(target_os = "linux")]
        {
            use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
            // A callback can panic after moving the directory or the file.
            // Only re-arm cleanup for our inode, even while unwinding.
            tmp.disable_cleanup(true);
            let result = catch_unwind(AssertUnwindSafe(|| run(tmp)));
            let checked = self.check(tmp);
            let value = result.unwrap_or_else(|panic| resume_unwind(panic));
            checked?;
            Ok(value)
        }
    }
}

/// Resolve links. Windows paths avoid the verbatim prefix when they can.
pub fn canonicalize(path: &Path) -> Result<PathBuf> {
    Ok(dunce::canonicalize(path)?)
}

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
/// Artwork and analysis exports share a single no-clobber publication path.
pub(crate) fn write_image(
    path: &Path,
    write: impl FnOnce(&mut tempfile::NamedTempFile) -> Result<()>,
) -> Result<()> {
    let dir = parent(path)?;
    #[cfg(target_os = "linux")]
    let reviewed = {
        let reviewed = Directory::read(dir)?;
        reviewed.check()?;
        check_spelling(path)?;
        reviewed
    };
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    write(&mut tmp)?;
    tmp.as_file().sync_all()?;
    #[cfg(target_os = "linux")]
    {
        reviewed.check_stage(&mut tmp)?;
        check_spelling(path)?;
    }
    tmp.persist_noclobber(path)
        .context("Choose an unused image name")?;
    #[cfg(target_os = "linux")]
    sync_dir(dir)?;
    Ok(())
}
/// Reject symlinks in derived subdirectories. The user-chosen root may
/// itself be an alias (including macOS /var), resolved before planning.
pub fn folder(root: &Path, target: &Path, create: bool) -> Result<PathBuf> {
    let rel = parent(target)?
        .strip_prefix(root)
        .context("Output left the selected folder")?;
    let mut at = root.to_path_buf();
    ensure!(canonicalize(root)? == root, "Output folder moved");
    #[cfg(target_os = "linux")]
    let volume = {
        local(root, false)?;
        Directory::read(root)?
    };
    for component in rel.components() {
        let std::path::Component::Normal(part) = component else {
            bail!("Unexpected output path")
        };
        let next = at.join(part);
        #[cfg(target_os = "linux")]
        check_spelling(&next)?;
        if missing(&next)? {
            if !create {
                break;
            }
            stdfs::create_dir(&next)?;
            #[cfg(target_os = "linux")]
            sync_dir(&at)?;
        }
        ensure!(
            stdfs::symlink_metadata(&next)?.is_dir(),
            "Output path includes a file or link"
        );
        #[cfg(target_os = "linux")]
        volume.check_child(&next)?;
        at = next;
    }
    #[cfg(target_os = "linux")]
    if at == parent(target)? {
        check_spelling(target)?;
    }
    writable(&at)?;
    Ok(at)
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
    use std::fs::File;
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
        }
        Ok(())
    }

    #[test]
    fn sibling_swap_and_restore() -> Result<()> {
        use std::os::macos::fs::FileTimesExt;
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        use std::time::{Duration, UNIX_EPOCH};

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("input.flac");
        stdfs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac"),
            &path,
        )?;
        let attributes: [(&str, &[u8]); 3] = [
            ("org.dubplate.test", b"fixture\0\xff"),
            ("com.apple.lastuseddate#PS", &[0; 16]),
            (
                "com.apple.metadata:_kMDItemUserTags",
                br#"<plist version="1.0"><array><string>Demo</string></array></plist>"#,
            ),
        ];
        for (name, value) in attributes {
            xattr::set(&path, name, value)?;
        }
        let created = UNIX_EPOCH + Duration::new(1_600_000_000, 123_456_789);
        File::options().write(true).open(&path)?.set_times(
            stdfs::FileTimes::new()
                .set_created(created)
                .set_modified(created + Duration::from_secs(60)),
        )?;
        stdfs::set_permissions(&path, stdfs::Permissions::from_mode(0o640))?;
        let before = stdfs::metadata(&path)?;
        let check_metadata = |file: &Path| -> Result<()> {
            let after = stdfs::metadata(file)?;
            assert_eq!(after.mode(), before.mode());
            assert_eq!(after.uid(), before.uid());
            assert_eq!(after.gid(), before.gid());
            assert_eq!(after.created()?, before.created()?);
            assert_eq!(after.modified()?, before.modified()?);
            for (name, value) in attributes {
                assert_eq!(xattr::get(file, name)?.as_deref(), Some(value), "{name}");
            }
            Ok(())
        };
        let t = media::read(&path, &Cancel::default())?;
        direct(&t)?;
        let tmp = tempfile::NamedTempFile::new_in(dir.path())?;
        preserve(&t, &tmp)?;
        let stamp = Stamp::read(tmp.path())?;
        exchange(&path, tmp.path())?;
        sync_dir(dir.path())?;
        assert!(matches(&path, stamp));
        assert!(matches(tmp.path(), t.stamp));
        check_metadata(&path)?;
        check_metadata(tmp.path())?;
        exchange(&path, tmp.path())?;
        assert!(matches(&path, t.stamp));
        check_metadata(&path)?;
        assert!(space(dir.path(), u64::MAX).is_err());
        Ok(())
    }
}
