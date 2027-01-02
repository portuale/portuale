//! `emerge.log`, the history `genlop` and `qlop` read: one line per merge
//! and removal, in the wording those tools look for.
// Portage: _emerge/emergelog.py, emergelog

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use portage_repo::root_with_trailing_slash;

/// The log's directory; `None` until an `emerge` run sets it, so `ebuild`
/// and tests that call the merge code write no history.
static LOG_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Log this run in `EMERGE_LOG_DIR`, from the environment or the
/// configuration, else in `/var/log`.
pub(crate) fn configure_emerge_log(config: &portage_profile::Config) {
    let dir = portage_profile::env_over_config_scalar(config, "EMERGE_LOG_DIR")
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(|| "/var/log".to_string());
    *LOG_DIR.lock().unwrap_or_else(|p| p.into_inner()) = Some(PathBuf::from(dir));
}

/// Append one message with its time. History is no reason to fail a merge:
/// a log that cannot be written is left alone.
pub(crate) fn append_emerge_log(message: &str) {
    let Some(dir) = LOG_DIR.lock().unwrap_or_else(|p| p.into_inner()).clone() else {
        return;
    };
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("emerge.log");
    let new = !path.exists();
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        if new {
            portage_util::perms::set_portage_owned(&path, 0o660);
        }
        // One write, so that parallel merges do not mix their lines.
        let _ = file.write_all(format!("{secs}: {message}\n").as_bytes());
    }
}

/// Merging `cpv` begins.
// Portage: _emerge/MergeListItem.py, _start
pub(crate) fn merge_started(progress: mrg_director::MergeProgress, cpv: &str, root: &Path) {
    append_emerge_log(&format!(
        " >>> emerge ({} of {}) {cpv} to {}",
        progress.cur,
        progress.max,
        root_with_trailing_slash(root)
    ));
}

/// `cpv` is merged.
// Portage: _emerge/EbuildMerge.py, _merge_exit
pub(crate) fn merge_completed(progress: mrg_director::MergeProgress, cpv: &str, root: &Path) {
    append_emerge_log(&format!(
        " ::: completed emerge ({} of {}) {cpv} to {}",
        progress.cur,
        progress.max,
        root_with_trailing_slash(root)
    ));
}

/// Removing `cpv` begins. The leading space tells a replaced version from a
/// package the user removes; `qlop` reads the two apart by it.
// Portage: _emerge/unmerge.py, unmerge; dbapi/vartree.py, treewalk
pub(crate) fn unmerge_started(cpv: &str, replaced: bool) {
    let indent = if replaced { " " } else { "" };
    append_emerge_log(&format!("{indent}=== Unmerging... ({cpv})"));
}

/// Removing `cpv` ended.
// Portage: _emerge/unmerge.py, unmerge
pub(crate) fn unmerge_finished(cpv: &str, ok: bool) {
    let outcome = if ok {
        ">>> unmerge success"
    } else {
        "!!! unmerge FAILURE"
    };
    append_emerge_log(&format!(" {outcome}: {cpv}"));
}
