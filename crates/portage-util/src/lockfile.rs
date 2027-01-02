//! The exclusive whole-file lock shared with Portage: a Linux open file
//! description lock (`F_OFD_SETLK`). It excludes Portage's `fcntl.lockf` in
//! both directions and, unlike `lockf`, also a second holder in this process.
//! Closing the descriptor releases it.
// Portage: lib/portage/locks.py, lockfile

use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::io::AsRawFd as _;
use std::path::{Path, PathBuf};

/// The mode of a lock file we create, as Portage's.
const LOCK_MODE: u32 = 0o660;

/// What happens to the lock file when the lock is released.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnRelease {
    /// Leave it in place.
    Keep,
    /// Remove it while still holding the lock.
    Unlink,
}

/// A held exclusive lock on one file.
#[derive(Debug)]
pub struct FileLock {
    file: File,
    path: PathBuf,
    on_release: OnRelease,
}

impl FileLock {
    /// Locks `path`, creating it and its directory if absent, and waits while
    /// another holder has it.
    ///
    /// # Errors
    ///
    /// The file cannot be created, opened or locked.
    pub fn acquire(path: &Path, on_release: OnRelease) -> io::Result<Self> {
        loop {
            // A blocking attempt is never `Busy`.
            if let Attempt::Locked(lock) = Self::attempt(path, on_release, libc::F_OFD_SETLKW)? {
                return Ok(lock);
            }
        }
    }

    /// [`Self::acquire`] without waiting: `None` when another holder has it.
    ///
    /// # Errors
    ///
    /// The file cannot be created, opened or locked.
    pub fn try_acquire(path: &Path, on_release: OnRelease) -> io::Result<Option<Self>> {
        loop {
            match Self::attempt(path, on_release, libc::F_OFD_SETLK)? {
                Attempt::Locked(lock) => return Ok(Some(lock)),
                // The file was replaced under us: try the new one.
                Attempt::Replaced => {}
                Attempt::Busy => return Ok(None),
            }
        }
    }

    /// One lock attempt.
    fn attempt(path: &Path, on_release: OnRelease, command: libc::c_int) -> io::Result<Attempt> {
        let file = open_lock_file(path)?;
        if !set_write_lock(&file, command)? {
            return Ok(Attempt::Busy);
        }
        // A holder that unlinks on release leaves a waiter with a lock on a
        // nameless file, which protects nothing.
        // Portage: lib/portage/locks.py, _lockfile_was_removed
        let held = file.metadata()?;
        match std::fs::metadata(path) {
            Ok(named) if (held.dev(), held.ino()) == (named.dev(), named.ino()) => {
                Ok(Attempt::Locked(Self {
                    file,
                    path: path.to_path_buf(),
                    on_release,
                }))
            }
            _ => Ok(Attempt::Replaced),
        }
    }
}

/// What one lock attempt found.
enum Attempt {
    Locked(FileLock),
    /// Another holder has the lock.
    Busy,
    /// The locked file no longer has the name.
    Replaced,
}

impl Drop for FileLock {
    fn drop(&mut self) {
        // Unlink while the lock is still held, and only a file with no other
        // link. A failure is ignored: dropping must not panic.
        // Portage: lib/portage/locks.py, unlockfile
        if self.on_release == OnRelease::Unlink
            && self.file.metadata().is_ok_and(|st| st.nlink() == 1)
        {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Opens the lock file for writing. A file created here gets [`LOCK_MODE`]
/// and the `portage` group, as far as the caller may set them.
fn open_lock_file(path: &Path) -> io::Result<File> {
    loop {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(LOCK_MODE)
            .open(path)
        {
            Ok(file) => {
                // The umask narrowed the mode given to `open`.
                let _ = file.set_permissions(std::fs::Permissions::from_mode(LOCK_MODE));
                if let Some(gid) = crate::portage_gid() {
                    let _ = std::os::unix::fs::fchown(&file, None, Some(gid));
                }
                return Ok(file);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            // A releasing holder removed the emptied directory.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                std::fs::create_dir_all(path.parent().unwrap_or_else(|| Path::new(".")))?;
                continue;
            }
            Err(e) => return Err(e),
        }
        // Never truncate: the target of a plain lock has contents. `create`
        // covers a symlink to a file that is not there yet.
        let opened = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(LOCK_MODE)
            .open(path);
        match opened {
            // Removed with its directory in between: start over.
            Err(e) if e.kind() == io::ErrorKind::NotFound && !path.is_symlink() => {}
            opened => return opened,
        }
    }
}

/// Takes a write lock on the whole of `file` with `command`, `F_OFD_SETLK`
/// or `F_OFD_SETLKW`: `false` when another holder has it.
fn set_write_lock(file: &File, command: libc::c_int) -> io::Result<bool> {
    // SAFETY: `flock` is plain data and all zeroes is a valid value: the
    // whole file, and the zero `l_pid` that open file description locks need.
    let mut request: libc::flock = unsafe { std::mem::zeroed() };
    request.l_type = libc::F_WRLCK as libc::c_short;
    request.l_whence = libc::SEEK_SET as libc::c_short;
    loop {
        // SAFETY: the fd is open and `request` outlives the call.
        if unsafe { libc::fcntl(file.as_raw_fd(), command, &request) } == 0 {
            return Ok(true);
        }
        let e = io::Error::last_os_error();
        match e.raw_os_error() {
            Some(libc::EINTR) => {}
            Some(libc::EAGAIN | libc::EACCES) => return Ok(false),
            _ => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TempDir;
    use std::os::unix::io::AsRawFd;

    /// Portage locks with `fcntl.lockf`, so a record lock must be refused
    /// while ours is held, even on another descriptor of this process.
    #[test]
    fn ofd_lock_excludes_a_posix_record_lock() {
        let dir = TempDir::new("portage-util-lock-posix");
        let path = dir.path().join("target");
        let _held = FileLock::acquire(&path, OnRelease::Keep).unwrap();
        let other = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        // SAFETY: `flock` is plain data and all zeroes is a valid value.
        let mut request: libc::flock = unsafe { std::mem::zeroed() };
        request.l_type = libc::F_WRLCK as libc::c_short;
        // SAFETY: the fd is open and `request` outlives the call.
        let rc = unsafe { libc::fcntl(other.as_raw_fd(), libc::F_SETLK, &request) };
        assert_eq!(rc, -1, "a record lock was granted beside ours");
    }

    /// A second holder in the same process is refused, and `Unlink` leaves
    /// nothing behind.
    #[test]
    fn a_second_holder_is_refused_until_release() {
        let dir = TempDir::new("portage-util-lock-second");
        let path = dir.path().join("sub/target.lock");
        let held = FileLock::acquire(&path, OnRelease::Unlink).unwrap();
        assert!(
            FileLock::try_acquire(&path, OnRelease::Keep)
                .unwrap()
                .is_none()
        );
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o660);
        drop(held);
        assert!(!path.exists());
    }

    /// A lock file that cannot be created is an error, not a busy lock: a
    /// caller would announce a wait for nobody.
    #[test]
    fn a_denied_lock_file_is_not_reported_busy() {
        // SAFETY: `geteuid` takes no arguments.
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let dir = TempDir::new("portage-util-lock-denied");
        let closed = dir.path().join("closed");
        std::fs::create_dir(&closed).unwrap();
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o555)).unwrap();
        let tried = FileLock::try_acquire(&closed.join("x.lock"), OnRelease::Keep);
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            tried.unwrap_err().kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }

    /// An existing target keeps its contents.
    #[test]
    fn locking_a_file_does_not_truncate_it() {
        let dir = TempDir::new("portage-util-lock-keep");
        let path = dir.path().join("world");
        std::fs::write(&path, "cat/pkg\n").unwrap();
        drop(FileLock::acquire(&path, OnRelease::Keep).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "cat/pkg\n");
    }
}
