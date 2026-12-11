//! `emaint logs`: old files in the log directory.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::Finding;
use crate::common::Common;

/// Age in days when `-t` is not given (the default clean command of
/// `make.globals` uses 7).
pub(super) const DEFAULT_DAYS: u64 = 7;
const DEFAULT_LOGDIR: &str = "var/log/portuale";

/// The log directory: `PORTUALE_LOGDIR`, else `PORTAGE_LOGDIR`, below `--root`, else
/// `var/log/portuale`.
fn logdir(common: &Common) -> PathBuf {
    let cfg = super::super::useflags::profile_config(&common.root);
    let dir = match cfg.logdir.as_deref() {
        Some(d) if !d.is_empty() => d.trim_start_matches('/'),
        _ => DEFAULT_LOGDIR,
    };
    common.root.join(dir)
}

/// Regular files below `dir` (subdirectories included, symlinks never
/// followed or listed) whose age in whole days is more than `days`, except
/// the `summary.log*` files. `days == 0` lists every file.
fn old_files(dir: &Path, days: u64, now: SystemTime, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut names: Vec<_> = fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .collect();
    names.sort_by_key(fs::DirEntry::file_name);
    for e in names {
        let path = e.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            old_files(&path, days, now, out)?;
        } else if meta.is_file() && !e.file_name().to_string_lossy().starts_with("summary.log") {
            let age = meta
                .modified()
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .unwrap_or(Duration::ZERO);
            if days == 0 || age.as_secs() / 86_400 > days {
                out.push(path);
            }
        }
    }
    Ok(())
}

/// `logs`: log files older than `days`. A missing log directory is nothing
/// to do.
pub(super) fn logs(common: &Common, fix: bool, days: u64) -> Result<Vec<Finding>, String> {
    let dir = logdir(common);
    match fs::metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(format!("{}: not a directory", dir.display())),
        Err(_) => return Ok(Vec::new()),
    }
    let mut files = Vec::new();
    old_files(&dir, days, SystemTime::now(), &mut files)?;
    let mut findings = Vec::new();
    for path in files {
        if fix {
            // `remove_file` unlinks the name itself, whatever it points at.
            fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        findings.push(Finding {
            command: "logs",
            status: "stale",
            item: path.display().to_string(),
            why: "log file is older than the limit",
        });
    }
    Ok(findings)
}
