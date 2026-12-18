//! The unmerge filesystem lock and its group form.

use crate::portage_lock::PortageLockfile;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// The process-wide mutex serializing the shared-state writes of parallel
/// unmerges on one root (preserved-libs registry and config memory).
/// Portage: dbapi/vartree.py, vardbapi._fs_lock_group
pub(crate) fn root_unmerge_lock(root: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let locks = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = locks.lock().unwrap_or_else(|p| p.into_inner());
    Arc::clone(
        guard
            .entry(root.to_path_buf())
            .or_insert_with(|| Arc::new(Mutex::new(()))),
    )
}

/// `_fs_lock_group`'s cross-process part: the group leader holds the
/// config-memory lock for every subprocess spawned inside it.
/// Portage: dbapi/vartree.py, vardbapi._fs_lock_group
pub(crate) struct UnmergeFsLockGroup {
    _lock: PortageLockfile,
}

/// The config-memory path: Portage's `_conf_mem_file`
/// (`<root>/var/lib/portage/config`).
fn config_memory_path(root: &Path) -> PathBuf {
    portage_vdb::config_memory_path(root)
}

/// Takes the config-memory lock for a group of unmerges.
/// Portage: dbapi/vartree.py, vardbapi._fs_lock_group
pub(crate) fn fs_lock_group(root: &Path) -> Result<UnmergeFsLockGroup, String> {
    Ok(UnmergeFsLockGroup {
        _lock: PortageLockfile::acquire_plain(&config_memory_path(root))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use portage_util::TempDir;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn a_group_lock_excludes_a_second_holder_until_released() {
        let root = TempDir::new("unmerge-fs-lock-group");
        let held = AtomicBool::new(false);
        let group = fs_lock_group(&root).expect("group lock acquired");
        std::thread::scope(|scope| {
            let handle = scope.spawn(|| {
                let _second = fs_lock_group(&root).expect("second group lock acquired");
                held.store(true, Ordering::SeqCst);
            });
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(
                !held.load(Ordering::SeqCst),
                "second holder must wait while the group lock is held"
            );
            drop(group);
            handle.join().expect("second thread joins");
        });
        assert!(held.load(Ordering::SeqCst));
    }

    #[test]
    fn parallel_stale_confmem_removal_keeps_both_entries() {
        // Two unmerges each drop their own stale config-memory entry; a fresh
        // read under the lock keeps the other one's removal.
        let root = TempDir::new("unmerge-confmem-parallel");
        let lock = root_unmerge_lock(&root);
        let run = |stale: &str| {
            let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            let mut map = crate::ebuild_merge::read_cfgfiledict(&root);
            map.remove(stale);
            crate::ebuild_merge::write_cfgfiledict(&root, &map).unwrap();
        };
        crate::ebuild_merge::write_cfgfiledict(
            &root,
            &std::collections::BTreeMap::from([
                ("/etc/a".to_string(), "a".to_string()),
                ("/etc/b".to_string(), "b".to_string()),
            ]),
        )
        .unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| run("/etc/a"));
            scope.spawn(|| run("/etc/b"));
        });
        assert!(crate::ebuild_merge::read_cfgfiledict(&root).is_empty());
    }
}
