//! The two locks portuale shares with Portage around the installed state:
//! the one of the VDB and the ones of the world files.
// Portage: lib/portage/dbapi/vartree.py, vardbapi.lock

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};

use portage_util::lockfile::{FileLock, OnRelease};

use crate::{Error, Result};

/// Tells the phases of a merge, and what they run, that the VDB lock is held
/// for them: `<pid>:<pid namespace>:<vdb path>`.
pub const VDB_LOCK_VAR: &str = "PORTUALE_VDB_LOCK";

type Slot = Arc<Mutex<Weak<FileLock>>>;

static HELD: LazyLock<Mutex<HashMap<PathBuf, Slot>>> = LazyLock::new(Mutex::default);

/// This process's hold on one VDB, so that no other process merges or
/// unmerges in it. Taking it again while held shares the same hold; threads
/// of one process are kept apart by the scheduler, not by this.
#[derive(Clone, Debug)]
pub struct VdbLock {
    // `None`: an ancestor process holds the lock for us.
    _held: Option<Arc<FileLock>>,
}

impl VdbLock {
    /// Holds the VDB directory `vdb` ([`crate::vdb_dir_path`]), waiting (and saying so) while another process
    /// does.
    ///
    /// # Errors
    ///
    /// The lock file cannot be created or locked.
    pub fn acquire(requested: &Path) -> Result<Self> {
        let vdb = spelled(requested);
        let slot = slot(&vdb);
        let mut held = slot.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(shared) = held.upgrade() {
            return Ok(Self {
                _held: Some(shared),
            });
        }
        if std::env::var(VDB_LOCK_VAR).is_ok_and(|value| held_by_an_ancestor(&value, &vdb)) {
            return Ok(Self { _held: None });
        }
        let lock = Arc::new(lock_sibling(&vdb, &vdb)?);
        if let Some(root) = root_of(requested) {
            portage_util::perms::ensure_state_dirs(root);
        }
        *held = Arc::downgrade(&lock);
        Ok(Self { _held: Some(lock) })
    }
}

/// The value of [`VDB_LOCK_VAR`] for a child of this process: `Some` while
/// the lock of the VDB directory `vdb` is held by us or by an ancestor.
#[must_use]
pub fn vdb_lock_env(vdb: &Path) -> Option<String> {
    let vdb = spelled(vdb);
    if slot(&vdb)
        .try_lock()
        .is_ok_and(|held| held.upgrade().is_some())
    {
        return Some(format!(
            "{}:{}:{}",
            std::process::id(),
            pid_namespace(),
            vdb.display()
        ));
    }
    std::env::var(VDB_LOCK_VAR)
        .ok()
        .filter(|value| held_by_an_ancestor(value, &vdb))
}

/// Holds both world files of a root while one of them is read, changed and
/// written, as Portage's `WorldSelectedSet.lock` does.
#[derive(Debug)]
pub struct WorldLock {
    _world: FileLock,
    _world_sets: FileLock,
}

impl WorldLock {
    /// Waits (and says so) while another process changes them.
    ///
    /// # Errors
    ///
    /// A lock file cannot be created or locked.
    // Portage: lib/portage/_sets/files.py, WorldSelectedSet.lock
    pub fn acquire(root: &Path) -> Result<Self> {
        portage_util::perms::ensure_state_dirs(root);
        let dir = root.join("var/lib/portage");
        let lock = |name: &str| lock_sibling(&dir.join(name), &dir.join(name));
        Ok(Self {
            _world: lock("world")?,
            _world_sets: lock("world_sets")?,
        })
    }
}

/// The root whose installed database `vdb` is, when it is in the usual place.
fn root_of(vdb: &Path) -> Option<&Path> {
    vdb.ends_with("var/db/pkg")
        .then(|| vdb.ancestors().nth(3))
        .flatten()
}

/// `vdb` spelled the same whatever spelling of the root the caller has.
fn spelled(vdb: &Path) -> PathBuf {
    match (vdb.parent(), vdb.file_name()) {
        (Some(parent), Some(name)) => parent
            .canonicalize()
            .map_or_else(|_| vdb.to_path_buf(), |parent| parent.join(name)),
        _ => vdb.to_path_buf(),
    }
}

/// Locks `.<name>.portage_lockfile` beside `target`, removed on release.
fn lock_sibling(target: &Path, shown: &Path) -> Result<FileLock> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let base = target
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let path = parent.join(format!(".{base}.portage_lockfile"));
    std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, e))?;
    if let Some(free) =
        FileLock::try_acquire(&path, OnRelease::Unlink).map_err(|e| Error::io(&path, e))?
    {
        return Ok(free);
    }
    eprintln!(">>> Waiting for lock on {}", shown.display());
    FileLock::acquire(&path, OnRelease::Unlink).map_err(|e| Error::io(&path, e))
}

fn slot(vdb: &Path) -> Slot {
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    held.entry(vdb.to_path_buf()).or_default().clone()
}

/// Whether `value` of [`VDB_LOCK_VAR`] names `vdb` and a holder that is still
/// our ancestor. Inside a phase's own pid namespace the holder cannot be
/// seen; that namespace ends with the phase, so the value is current.
fn held_by_an_ancestor(value: &str, vdb: &Path) -> bool {
    let mut parts = value.splitn(3, ':');
    let (Some(pid), Some(namespace), Some(path)) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    let Ok(pid) = pid.parse::<u32>() else {
        return false;
    };
    if Path::new(path) != vdb {
        return false;
    }
    if namespace != pid_namespace() {
        return true;
    }
    // A daemon a phase started keeps the variable but not the ancestor.
    let mut next = std::os::unix::process::parent_id();
    while next > 0 {
        if next == pid {
            return true;
        }
        let Some(parent) = parent_of(next) else {
            break;
        };
        next = parent;
    }
    false
}

fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The command name in parentheses may hold anything.
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

fn pid_namespace() -> String {
    std::fs::read_link("/proc/self/ns/pid")
        .map(|link| {
            link.to_string_lossy()
                .trim_start_matches("pid:[")
                .trim_end_matches(']')
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use portage_util::TempDir;

    fn free(root: &Path) -> bool {
        FileLock::try_acquire(&root.join("var/db/.pkg.portage_lockfile"), OnRelease::Keep)
            .unwrap()
            .is_some()
    }

    #[test]
    fn vdb_lock_is_reentrant_in_one_process() {
        let root = TempDir::new("portage-vdb-lock-reentrant");
        std::fs::create_dir_all(root.join("var/db/pkg")).unwrap();
        assert_eq!(vdb_lock_env(&root.join("var/db/pkg")), None);
        let vdb = root.join("var/db/pkg");
        let outer = VdbLock::acquire(&vdb).unwrap();
        let inner = VdbLock::acquire(&vdb).unwrap();
        assert!(vdb_lock_env(&vdb).is_some());
        drop(outer);
        assert!(!free(root.path()), "still held by the inner guard");
        drop(inner);
        assert!(free(root.path()));
    }

    #[test]
    fn the_variable_counts_only_for_an_ancestor_and_its_vdb() {
        let vdb = Path::new("/r/var/db/pkg");
        let ns = pid_namespace();
        let parent = std::os::unix::process::parent_id();
        let value = |pid: u32, ns: &str| format!("{pid}:{ns}:{}", vdb.display());
        assert!(held_by_an_ancestor(&value(parent, &ns), vdb));
        assert!(!held_by_an_ancestor(
            &value(parent, &ns),
            Path::new("/other/var/db/pkg")
        ));
        // A pid that is not above us, as a daemon sees after its starter ended.
        assert!(!held_by_an_ancestor(&value(u32::MAX, &ns), vdb));
        // Another pid namespace: the holder cannot be looked up.
        assert!(held_by_an_ancestor(&value(u32::MAX, "1"), vdb));
        assert!(!held_by_an_ancestor("nonsense", vdb));
    }
}
