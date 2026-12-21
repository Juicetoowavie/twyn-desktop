//! Resolve one component at a time, then stage and publish relative to the same
//! open directory. A renamed ancestor cannot redirect any of these operations.
use super::*;
use std::{
    ffi::{CStr, CString},
    fs::{Metadata, Permissions},
    io::{self, ErrorKind},
    os::unix::{
        ffi::OsStrExt,
        fs::{MetadataExt, PermissionsExt},
        io::{AsRawFd, FromRawFd},
    },
};

pub(super) struct Destination {
    parent: File,
    missing: Vec<CString>,
    name: CString,
    original: Option<Metadata>,
}

fn open(dir: &File, name: &CStr, flags: i32) -> io::Result<File> {
    // SAFETY: the directory and terminated component live through the call.
    let fd = unsafe {
        libc::openat(
            dir.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600 as libc::c_int,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(target_os = "linux")]
const DIRECTORY: i32 = libc::O_DIRECTORY | libc::O_PATH;
#[cfg(not(target_os = "linux"))]
const DIRECTORY: i32 = libc::O_DIRECTORY | libc::O_RDONLY;

fn parent(path: &Path) -> Result<(File, Vec<CString>)> {
    let mut dir = File::open("/")?;
    let mut missing = Vec::new();
    for component in path.parent().unwrap().components() {
        let Component::Normal(name) = component else {
            continue;
        };
        let name = CString::new(name.as_bytes())?;
        if missing.is_empty() {
            match open(&dir, &name, DIRECTORY) {
                Ok(next) => {
                    dir = next;
                    continue;
                }
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Err(_) => anyhow::bail!("Use an accessible folder without symbolic links."),
            }
        }
        missing.push(name);
    }
    Ok((dir, missing))
}

fn same(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

fn unchanged(a: &Metadata, b: &Metadata) -> bool {
    same(a, b)
        && a.len() == b.len()
        && (a.uid(), a.gid()) == (b.uid(), b.gid())
        && a.mode() == b.mode()
        && a.nlink() == b.nlink()
        && (a.ctime(), a.ctime_nsec()) == (b.ctime(), b.ctime_nsec())
        && (a.mtime(), a.mtime_nsec()) == (b.mtime(), b.mtime_nsec())
}

// Inspect the entry without opening a device, pipe, or symbolic link.
fn entry(dir: &File, name: &CStr) -> io::Result<libc::stat> {
    let mut stat = std::mem::MaybeUninit::uninit();
    // SAFETY: fstatat initializes stat on success; both input handles are live.
    if unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { stat.assume_init() })
}

#[allow(clippy::unnecessary_cast)] // stat field widths vary by OS.
fn matches_entry(dir: &File, name: &CStr, m: &Metadata) -> bool {
    entry(dir, name).is_ok_and(|s| {
        s.st_dev as u64 == m.dev()
            && s.st_ino as u64 == m.ino()
            && s.st_nlink as u64 == m.nlink()
            && s.st_mode as u32 == m.mode()
    })
}

fn check_acl(file: &File) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: a null buffer with length zero queries the attribute size.
        let n = unsafe {
            libc::fgetxattr(
                file.as_raw_fd(),
                c"system.posix_acl_access".as_ptr(),
                std::ptr::null_mut(),
                0,
            )
        };
        ensure!(
            n < 0
                && matches!(
                    io::Error::last_os_error().raw_os_error(),
                    Some(libc::ENODATA | libc::ENOTSUP)
                ),
            "Cannot safely preserve extended access permissions."
        );
    }
    #[cfg(not(target_os = "linux"))]
    let _ = file;
    Ok(())
}

fn snapshot(dir: &File, name: &CStr) -> Result<(Option<Metadata>, Option<String>)> {
    match entry(dir, name) {
        Ok(s) => ensure!(
            s.st_mode & libc::S_IFMT == libc::S_IFREG,
            "Choose a regular file without symbolic links."
        ),
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok((None, None)),
        Err(e) => return Err(e.into()),
    }
    let mut file = open(
        dir,
        name,
        libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY,
    )?;
    let m = file.metadata()?;
    ensure!(
        m.is_file() && m.nlink() == 1 && m.mode() & 0o7200 == 0o200,
        "Only writable regular files without links or special permission bits can be replaced."
    );
    check_acl(&file)?;
    let text = read_text(&mut file)?;
    ensure!(unchanged(&m, &file.metadata()?), "{CHANGED}");
    Ok((Some(m), Some(text)))
}

pub(super) struct Stage {
    pub(super) file: File,
    dir: File,
    name: CString,
}

impl Drop for Stage {
    fn drop(&mut self) {
        // Only remove the entry if it still refers to our file.
        if let Ok(m) = self.file.metadata()
            && matches_entry(&self.dir, &self.name, &m)
        {
            unsafe {
                libc::unlinkat(self.dir.as_raw_fd(), self.name.as_ptr(), 0);
            }
        }
    }
}

impl Destination {
    pub(super) fn review(path: &Path) -> Result<(Self, Option<String>)> {
        let (parent, missing) = parent(path)?;
        let name = CString::new(path.file_name().unwrap().as_bytes())?;
        let (original, text) = if missing.is_empty() {
            snapshot(&parent, &name)?
        } else {
            (None, None)
        };
        Ok((
            Self {
                parent,
                missing,
                name,
                original,
            },
            text,
        ))
    }

    pub(super) fn stage(&self, path: &Path, name: &str) -> Result<Stage> {
        let (mut dir, missing) = parent(path)?;
        ensure!(
            missing == self.missing && same(&dir.metadata()?, &self.parent.metadata()?),
            "{CHANGED}"
        );
        for part in missing {
            if unsafe { libc::mkdirat(dir.as_raw_fd(), part.as_ptr(), 0o700) } != 0 {
                return Err(io::Error::last_os_error().into());
            }
            dir = open(&dir, &part, DIRECTORY)?;
        }
        let name = CString::new(name)?;
        let file = open(&dir, &name, libc::O_RDWR | libc::O_CREAT | libc::O_EXCL)?;
        Ok(Stage { file, dir, name })
    }

    pub(super) fn permissions(&self, file: &File) -> Result<()> {
        check_acl(file)?;
        if let Some(m) = &self.original {
            let staged = file.metadata()?;
            ensure!(
                (m.uid(), m.gid()) == (staged.uid(), staged.gid()),
                "Cannot preserve file owner or group."
            );
            file.set_permissions(Permissions::from_mode(m.mode() & 0o777))?;
            ensure!(
                file.metadata()?.mode() == m.mode(),
                "Cannot preserve file permissions."
            );
        }
        Ok(())
    }

    pub(super) fn publish(
        &self,
        path: &Path,
        stage: &Stage,
        verified: &Metadata,
        before: Option<&str>,
    ) -> Result<()> {
        let (dir, missing) = parent(path)?;
        ensure!(
            missing.is_empty() && same(&dir.metadata()?, &stage.dir.metadata()?),
            "{CHANGED}"
        );
        let fd = dir.as_raw_fd();
        let from = stage.name.as_ptr();
        let to = self.name.as_ptr();
        // Serialize cooperating Twyn writers across processes. Hold the lock
        // through rename; a later opener must still match the reviewed inode.
        let _lock = if let Some(original) = &self.original {
            ensure!(matches_entry(&dir, &self.name, original), "{CHANGED}");
            let lock = open(
                &dir,
                &self.name,
                libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOCTTY,
            )?;
            ensure!(unchanged(original, &lock.metadata()?), "{CHANGED}");
            fs2::FileExt::try_lock_exclusive(&lock)
                .map_err(|_| anyhow::anyhow!("The file is busy or does not support locking."))?;
            let (current, text) = snapshot(&dir, &self.name)?;
            ensure!(
                current.is_some_and(|m| unchanged(original, &m)) && text.as_deref() == before,
                "{CHANGED}"
            );
            Some(lock)
        } else {
            None
        };
        ensure!(
            crate::abilities::enabled("write_file"),
            "File writing is disabled."
        );
        let staged = stage.file.metadata()?;
        ensure!(
            unchanged(verified, &staged)
                && staged.nlink() == 1
                && matches_entry(&dir, &stage.name, &staged),
            "Staging file changed."
        );
        if let Some(original) = &self.original {
            ensure!(matches_entry(&dir, &self.name, original), "{CHANGED}");
        }
        // Both names are single components in the pinned directory. linkat
        // publishes a new file exclusively; Drop then removes its staging link.
        let result = unsafe {
            if self.original.is_some() {
                libc::renameat(fd, from, fd, to)
            } else {
                libc::linkat(fd, from, fd, to, 0)
            }
        };
        if result != 0 {
            return Err(io::Error::last_os_error().into());
        }
        Ok(())
    }
}
