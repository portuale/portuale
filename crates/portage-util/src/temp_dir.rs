//! A scratch directory that removes itself, plus a process-level stale
//! sweep: [`TempDir`] closes the unwind/success paths with `Drop`, and the
//! *next* process reclaims what a dead one left behind (nothing can run on
//! the way out of an abort/kill).
//!
//! Naming: `$TMPDIR/portuale-td-{tag}-{seq}-{pid}-{nanos}`. The prefix is the
//! sweep's match key; the pid/nanos tail tells a live run's directories
//! from a dead one's, and `seq` (a per-process counter) keeps two threads
//! that read the same clock tick apart.

use std::fs;
use std::ops::Deref;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// The prefix every [`TempDir`] directory carries, and the sweep's match key.
pub const TEMP_DIR_PREFIX: &str = "portuale-td-";

/// A scratch directory under `$TMPDIR` that is removed when the guard
/// drops -- including when the enclosing test panics and unwinds.
///
/// Derefs to [`Path`].
pub struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Create `{$TMPDIR}/portuale-td-{tag}-{seq}-{pid}-{nanos}/`, sweeping any
    /// dead process's leftovers first (once per process).
    pub fn new(tag: &str) -> Self {
        Self::new_in(&std::env::temp_dir(), tag)
    }

    /// [`TempDir::new`] under an explicit parent.
    pub fn new_in(parent: &Path, tag: &str) -> Self {
        stale_sweep_once(parent);
        static SEQ: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(parent).expect("create test temp dir parent");
        // Exclusive creation: an existing directory is never adopted, so
        // two guards can never share (and then delete) one scratch root.
        loop {
            let path = parent.join(format!(
                "{TEMP_DIR_PREFIX}{tag}-{}-{}-{}",
                SEQ.fetch_add(1, Ordering::Relaxed),
                std::process::id(),
                nanos()
            ));
            // 0700, as `mkdtemp`: some hold a client's `/etc/portage`.
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Self { path },
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create test temp dir {path:?}: {e}"),
            }
        }
    }

    /// The directory itself.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Relinquish cleanup and hand the path back.
    pub fn keep(self) -> PathBuf {
        let path = self.path.clone();
        std::mem::forget(self);
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl Deref for TempDir {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.path
    }
}

impl std::fmt::Display for TempDir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.path.display().fmt(f)
    }
}

impl std::fmt::Debug for TempDir {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.path.display().fmt(f)
    }
}

fn nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// Reclaim dead processes' `portuale-td-*` directories, at most once per
/// process (first [`TempDir::new`]). Recycled pids read as alive.
fn stale_sweep_once(parent: &Path) {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    ONCE.call_once(|| stale_sweep(parent));
}

fn stale_sweep(parent: &Path) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(rest) = name.strip_prefix(TEMP_DIR_PREFIX) else {
            continue;
        };
        let Some(pid) = parse_owner_pid(rest) else {
            continue;
        };
        if pid == std::process::id() || pid_is_alive(pid) {
            continue;
        }
        let _ = fs::remove_dir_all(entry.path());
    }
}

/// `{tag}-{pid}-{nanos}` -> the pid. The tag may itself contain `-`, so
/// take the last two `-`-separated components rather than the first.
fn parse_owner_pid(rest: &str) -> Option<u32> {
    let mut parts = rest.rsplitn(3, '-');
    let _nanos = parts.next()?;
    let pid = parts.next()?;
    // Require the third component to exist (the tag) so a stray
    // `portuale-td-x-12` without a nanos tail is not read as pid `x`.
    parts.next()?;
    pid.parse().ok()
}

/// Linux: `/proc/{pid}` exists iff some process owns that pid. Without
/// procfs this returns `true` and the sweep stays out of the way.
fn pid_is_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temp_dir_removes_itself_on_drop() {
        let tmp = TempDir::new("drop-probe");
        let path = tmp.path().to_path_buf();
        assert!(path.is_dir(), "{path:?} must exist while the guard is held");
        assert!(
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("portuale-td-drop-probe-"),
            "name carries the prefix and tag: {path:?}"
        );
        drop(tmp);
        assert!(!path.exists(), "{path:?} must be gone after drop");
    }

    #[test]
    fn temp_dir_removes_itself_on_unwind() {
        // The trailing `remove_dir_all` is skipped when the test panics;
        // `catch_unwind` stands in for the panic.
        let probe = std::sync::Arc::new(std::sync::Mutex::new(None::<PathBuf>));
        let slot = probe.clone();
        let result = std::panic::catch_unwind(move || {
            let tmp = TempDir::new("unwind-probe");
            *slot.lock().unwrap() = Some(tmp.path().to_path_buf());
            panic!("test failure under the guard");
        });
        assert!(result.is_err(), "the inner panic must propagate");
        let path = probe.lock().unwrap().take().expect("guard created");
        assert!(
            !path.exists(),
            "{path:?} must be reclaimed even when the test panics"
        );
    }

    #[test]
    fn temp_dir_keep_relinquishes_cleanup() {
        let tmp = TempDir::new("keep-probe");
        let path = tmp.keep();
        assert!(path.is_dir(), "{path:?} survives keep()");
        let _ = fs::remove_dir_all(&path);
    }

    #[test]
    fn temp_dir_is_private_whatever_the_umask() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new("mode-probe");
        let mode = fs::metadata(tmp.path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn temp_dir_derefs_to_path() {
        let tmp = TempDir::new("deref-probe");
        let child = tmp.join("child");
        std::fs::create_dir_all(&child).unwrap();
        assert!(child.is_dir());
        assert!(AsRef::<Path>::as_ref(&tmp).is_dir());
        assert!(format!("{tmp}").contains("portuale-td-deref-probe-"));
    }

    #[test]
    fn stale_sweep_reclaims_a_dead_pids_directories_and_keeps_our_own() {
        // One live directory (must survive) and one dead one (`u32::MAX`).
        let parent = TempDir::new("sweep-parent");
        let live = parent.path().join(format!(
            "{TEMP_DIR_PREFIX}sweep-live-{}-1",
            std::process::id()
        ));
        let dead = parent
            .path()
            .join(format!("{TEMP_DIR_PREFIX}sweep-dead-{}-1", u32::MAX));
        fs::create_dir_all(&live).unwrap();
        fs::create_dir_all(&dead).unwrap();
        let foreign = parent.path().join("not-ours-1");
        fs::create_dir_all(&foreign).unwrap();

        stale_sweep(parent.path());

        assert!(live.is_dir(), "our own live directories must survive");
        assert!(!dead.exists(), "a dead pid's directories must be reclaimed");
        assert!(
            foreign.is_dir(),
            "unrecognised names are not ours to remove"
        );
    }

    #[test]
    fn parse_owner_pid_takes_the_last_two_components() {
        assert_eq!(parse_owner_pid("tag-123-456"), Some(123));
        // A tag with dashes and digits of its own must not shift the parse.
        assert_eq!(parse_owner_pid("161-run-missdep-999-888"), Some(999));
        assert_eq!(parse_owner_pid("a-b-c-1-2"), Some(1));
        // Missing the nanos tail (or not numeric) is not one of ours.
        assert_eq!(parse_owner_pid("tag-123"), None);
        assert_eq!(parse_owner_pid("tag-pid-nanos"), None);
        assert_eq!(parse_owner_pid(""), None);
    }
}

#[cfg(test)]
mod collision_tests {
    use super::*;

    /// Two guards created in the same clock tick must never
    /// share a path (they used to, and one's `Drop` then deleted the
    /// other's scratch root mid-test).
    #[test]
    fn concurrent_temp_dirs_never_share_a_path() {
        let parent = TempDir::new("collision-parent");
        let guards: Vec<TempDir> = (0..16)
            .map(|_| {
                let p = parent.path().to_path_buf();
                std::thread::spawn(move || {
                    (0..2000)
                        .map(|_| TempDir::new_in(&p, "p"))
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect();
        let uniq: std::collections::HashSet<_> = guards.iter().map(|g| g.path()).collect();
        assert_eq!(uniq.len(), guards.len(), "duplicate temp dir names");
    }
}
