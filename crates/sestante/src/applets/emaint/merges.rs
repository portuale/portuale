//! `emaint merges`: `-MERGING-` entries an interrupted merge left behind.

use portage_vdb::{BackendKind, FilesDb, InstalledDb as _};

use super::Finding;
use crate::common::Common;
use crate::ctx::ReadDb;

/// `merges`: pending entries of the installed-package database. `--fix`
/// removes them (on a `files` database only); it does not finish the merge.
pub(super) fn merges(common: &Common, fix: bool) -> Result<Vec<Finding>, String> {
    let db = ReadDb::open(common)?;
    // `--fix` removes what is listed: wait for a running merge to finish, so
    // its entry is not taken for a stale one.
    let _vdb = fix
        .then(|| portage_vdb::VdbLock::acquire(&portage_vdb::vdb_dir_path(&common.root)))
        .transpose()
        .map_err(|e| e.to_string())?;
    let pending = db.pending_entries()?;
    if fix && !pending.is_empty() {
        if db.kind() != BackendKind::Files {
            return Err("--fix is only done on a files database; the entries are left".into());
        }
        let files = FilesDb::new(&common.root);
        let mut txn = files.begin_write().map_err(|e| e.to_string())?;
        for key in &pending {
            txn.discard_pending(key).map_err(|e| e.to_string())?;
        }
        txn.commit().map_err(|e| e.to_string())?;
    }
    Ok(pending
        .iter()
        .map(|k| Finding {
            command: "merges",
            status: "stale",
            item: format!("{}/{}", k.category, k.pf),
            why: "merge was interrupted and left a pending entry",
        })
        .collect())
}
