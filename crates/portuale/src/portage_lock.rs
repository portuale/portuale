//! Advisory file lock in the shape of Portage's `lockfile`: a
//! `.{basename}.portage_lockfile` sibling held with a blocking exclusive
//! `flock(2)` for the guard's lifetime; closing the fd releases it. The
//! `wantnewlockfile` shape additionally unlinks the file on release, like
//! Portage's `unlockfile` with the implied `unlinkfile=1`.
// Portage: locks.py, lockfile

use std::collections::HashMap;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, TryLockError, Weak};

/// A held [`PortageLockfile`] guard. Held open for as long as it lives.
pub(crate) struct PortageLockfile {
    _file: std::fs::File,
    /// Set only for the `wantnewlockfile` shape: the sibling path to unlink
    /// on drop. `None` keeps the file behind, like a plain `lockfile`.
    unlink_on_drop: Option<PathBuf>,
}

impl PortageLockfile {
    /// Portage's `lockfile(path, wantnewlockfile=1)`: the sibling lock file
    /// is removed on release (`locks.py` forces `unlinkfile=1` for this
    /// shape, and `unlockfile` unlinks it once it holds the only link).
    pub(crate) fn acquire_new_lockfile(mypath: &Path) -> Result<Self, String> {
        let lock_path = Self::sibling(mypath);
        Self::acquire_path(&lock_path, Some(lock_path.clone()))
    }

    /// [`Self::acquire_new_lockfile`] without waiting: `None` when another
    /// holder has the lock.
    ///
    /// # Errors
    ///
    /// The lock file cannot be opened or locked.
    fn try_new_lockfile(mypath: &Path) -> Result<Option<Self>, String> {
        let lock_path = Self::sibling(mypath);
        Self::lock_path(&lock_path, Some(lock_path.clone()), false)
    }

    /// `.{basename}.portage_lockfile` beside `mypath`, creating the parent.
    fn sibling(mypath: &Path) -> PathBuf {
        let parent = mypath.parent().unwrap_or_else(|| Path::new("."));
        let basename = mypath.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let lock_path = parent.join(format!(".{basename}.portage_lockfile"));
        if let Some(parent) = lock_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        lock_path
    }

    /// Portage's plain `lockfile(path)`: the target path itself is opened and
    /// locked, left in place on release.
    pub(crate) fn acquire_plain(mypath: &Path) -> Result<Self, String> {
        if let Some(parent) = mypath.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Self::acquire_path(mypath, None)
    }

    fn acquire_path(lock_path: &Path, unlink_on_drop: Option<PathBuf>) -> Result<Self, String> {
        Self::lock_path(lock_path, unlink_on_drop, true)?
            .ok_or_else(|| format!("{}: lock not granted", lock_path.display()))
    }

    fn lock_path(
        lock_path: &Path,
        unlink_on_drop: Option<PathBuf>,
        wait: bool,
    ) -> Result<Option<Self>, String> {
        let operation = if wait {
            libc::LOCK_EX
        } else {
            libc::LOCK_EX | libc::LOCK_NB
        };
        // A holder of the `wantnewlockfile` shape unlinks the file on
        // release, so a waiter can be granted the lock on an inode that no
        // longer has the name. Like Portage, check after locking that the
        // path still names the locked inode, and retry if not.
        // Portage: locks.py, _lockfile_was_removed
        let file = loop {
            let opened = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                // Never truncate: only the lock itself matters, and truncating
                // would race a concurrent holder's in-flight read of the file.
                .truncate(false)
                .open(lock_path);
            let file = match opened {
                Ok(file) => file,
                // A releasing holder removed the emptied directory.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let parent = lock_path.parent().unwrap_or_else(|| Path::new("."));
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("{}: {e}", parent.display()))?;
                    continue;
                }
                Err(e) => return Err(format!("{}: {e}", lock_path.display())),
            };
            // SAFETY: `flock` takes only the fd's own raw handle (no
            // pointers); `file` outlives the call and its fd is valid.
            if unsafe { libc::flock(file.as_raw_fd(), operation) } != 0 {
                let e = std::io::Error::last_os_error();
                if !wait && e.kind() == std::io::ErrorKind::WouldBlock {
                    return Ok(None);
                }
                return Err(format!("{}: {e}", lock_path.display()));
            }
            use std::os::unix::fs::MetadataExt;
            let held = file.metadata().map(|m| (m.dev(), m.ino()));
            let named = std::fs::metadata(lock_path).map(|m| (m.dev(), m.ino()));
            match (held, named) {
                (Ok(h), Ok(n)) if h == n => break file,
                _ => continue,
            }
        };
        Ok(Some(Self {
            _file: file,
            unlink_on_drop,
        }))
    }
}

impl Drop for PortageLockfile {
    fn drop(&mut self) {
        // Portage's `unlockfile` with `unlinkfile=1`: re-take the lock
        // non-blocking (trivially held: this fd still owns it) and unlink
        // the path while it has no other link, before closing releases the
        // `flock`. Failures are ignored: dropping must not panic.
        // Portage: locks.py, unlockfile
        if let Some(lock_path) = &self.unlink_on_drop {
            // SAFETY: as in `acquire_inner`; the fd is open until the end
            // of `drop`.
            let relocked =
                unsafe { libc::flock(self._file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
            if relocked {
                use std::os::unix::fs::MetadataExt;
                let single_link = self
                    ._file
                    .metadata()
                    .map(|st| st.nlink() == 1)
                    .unwrap_or(false);
                if single_link {
                    let _ = std::fs::remove_file(lock_path);
                }
            }
        }
    }
}

/// This process's hold on one `${PORTAGE_BUILDDIR}`, so that no other process
/// cleans or builds in it. Taking it again while held shares the same hold;
/// threads of one process are kept apart by the scheduler, not by this.
// Portage: _emerge/EbuildBuildDir.py, EbuildBuildDir
#[derive(Clone)]
pub(crate) struct BuildDirLock {
    _held: Arc<HeldBuildDir>,
}

/// The lock file and the category directory it sits in.
struct HeldBuildDir {
    lockfile: Option<PortageLockfile>,
    category_dir: PathBuf,
}

impl Drop for HeldBuildDir {
    fn drop(&mut self) {
        if self.lockfile.take().is_none() {
            return;
        }
        // The lock file kept both from being removed as empty. `rmdir` fails
        // while something else is inside, which is what is wanted; removing
        // `portage/` too is a portuale choice.
        let _ = std::fs::remove_dir(&self.category_dir);
        if let Some(portage_dir) = self.category_dir.parent() {
            let _ = std::fs::remove_dir(portage_dir);
        }
    }
}

type BuildDirSlot = Arc<Mutex<Weak<HeldBuildDir>>>;

static BUILD_DIRS: LazyLock<Mutex<HashMap<PathBuf, BuildDirSlot>>> = LazyLock::new(Mutex::default);

impl BuildDirLock {
    /// Holds `builddir`, waiting (and saying so) while another process does.
    ///
    /// # Errors
    ///
    /// The lock file cannot be opened or locked.
    pub(crate) fn acquire(builddir: &Path) -> Result<Self, String> {
        let slot = Self::slot(builddir);
        let mut held = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(shared) = held.upgrade() {
            return Ok(Self { _held: shared });
        }
        Self::take(builddir, &mut held, true)?
            .ok_or_else(|| format!("{}: lock not granted", builddir.display()))
    }

    /// [`Self::acquire`] without waiting: `None` when the directory is busy.
    ///
    /// # Errors
    ///
    /// The lock file cannot be opened or locked.
    pub(crate) fn try_acquire(builddir: &Path) -> Result<Option<Self>, String> {
        let slot = Self::slot(builddir);
        let mut held = match slot.try_lock() {
            Ok(held) => held,
            Err(TryLockError::Poisoned(p)) => p.into_inner(),
            Err(TryLockError::WouldBlock) => return Ok(None),
        };
        if let Some(shared) = held.upgrade() {
            return Ok(Some(Self { _held: shared }));
        }
        Self::take(builddir, &mut held, false)
    }

    fn slot(builddir: &Path) -> BuildDirSlot {
        let mut dirs = BUILD_DIRS.lock().unwrap_or_else(PoisonError::into_inner);
        dirs.entry(builddir.to_path_buf()).or_default().clone()
    }

    fn take(
        builddir: &Path,
        slot: &mut Weak<HeldBuildDir>,
        wait: bool,
    ) -> Result<Option<Self>, String> {
        let category_dir = builddir.parent().unwrap_or(builddir).to_path_buf();
        let portage_dir = category_dir.parent().unwrap_or(&category_dir);
        // Without a `${PORTAGE_TMPDIR}` there is nothing to share, and the
        // phase that follows reports it; do not create it here.
        let lockfile = if portage_dir.parent().is_some_and(Path::is_dir) {
            Some(match PortageLockfile::try_new_lockfile(builddir)? {
                Some(lockfile) => lockfile,
                None if wait => {
                    eprintln!(">>> Waiting for lock on {}", builddir.display());
                    PortageLockfile::acquire_new_lockfile(builddir)?
                }
                None => return Ok(None),
            })
        } else {
            None
        };
        let held = Arc::new(HeldBuildDir {
            lockfile,
            category_dir,
        });
        *slot = Arc::downgrade(&held);
        Ok(Some(Self { _held: held }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The unlink-on-release shape keeps mutual exclusion: a waiter granted
    /// the lock on an inode the previous holder just unlinked retries on the
    /// new file instead of running beside a newcomer that created it.
    // Portage: locks.py, _lockfile_was_removed
    #[test]
    fn new_lockfile_holders_never_overlap() {
        let dir = portage_util::TempDir::new("portage_lock_overlap");
        let target = dir.path().join("Packages");
        let inside = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        std::thread::scope(|s| {
            for _ in 0..8 {
                let (target, inside) = (&target, inside.clone());
                s.spawn(move || {
                    for _ in 0..200 {
                        let _lock = PortageLockfile::acquire_new_lockfile(target).unwrap();
                        let n = inside.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        assert_eq!(n, 0, "two holders inside the lock at once");
                        std::thread::yield_now();
                        inside.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                    }
                });
            }
        });
        assert!(!dir.path().join(".Packages.portage_lockfile").exists());
    }

    /// A directory another holder has is reported busy; once free it is
    /// shared within the process and leaves nothing behind.
    #[test]
    fn build_dir_lock_excludes_others_and_cleans_up() {
        let dir = portage_util::TempDir::new("portage_lock_builddir");
        let builddir = dir.path().join("portage/cat/pkg-1");
        let other = PortageLockfile::acquire_new_lockfile(&builddir).unwrap();
        assert!(BuildDirLock::try_acquire(&builddir).unwrap().is_none());
        drop(other);
        std::fs::remove_dir_all(dir.path().join("portage")).unwrap();

        let first = BuildDirLock::try_acquire(&builddir).unwrap().unwrap();
        let second = BuildDirLock::acquire(&builddir).unwrap();
        drop(first);
        assert!(
            PortageLockfile::try_new_lockfile(&builddir)
                .unwrap()
                .is_none()
        );
        drop(second);
        assert!(!dir.path().join("portage").exists());
    }
}
