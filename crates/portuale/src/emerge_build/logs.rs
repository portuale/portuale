//! Build logs.

use crate::emerge_build::*;
use std::collections::BTreeMap;

/// Log paths of builds whose directory `FEATURES=fail-clean` removed, by `${T}`.
static CLEANED_LOGS: std::sync::Mutex<BTreeMap<PathBuf, PathBuf>> =
    std::sync::Mutex::new(BTreeMap::new());

/// Keeps the log path of a build whose `t_dir` is about to be removed.
pub(crate) fn remember_cleaned_log(t_dir: &Path, log: &Path) {
    CLEANED_LOGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(t_dir.to_path_buf(), log.to_path_buf());
}

/// The log to report for a failed build: the one kept before its directory was
/// removed, else `derive()`.
pub(crate) fn failure_log_path(t_dir: &Path, derive: impl FnOnce() -> PathBuf) -> PathBuf {
    let kept = CLEANED_LOGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(t_dir)
        .cloned();
    kept.unwrap_or_else(derive)
}

/// Also used by the binary-merge digest-failure path, which logs to the
/// same `PORTAGE_LOG_FILE`.
pub(crate) fn build_log_path(
    portage_tmpdir: &Path,
    category: &str,
    package: &str,
    version: &str,
    features: &str,
) -> PathBuf {
    let builddir = portage_tmpdir
        .join("portage")
        .join(category)
        .join(format!("{package}-{version}"));
    // The log directory, `PORTAGE_LOG_FILE_SEP` and `FEATURES=split-log` are read
    // here, where the log path is decided, and handed to the pure
    // `ensure_portage_logdir_symlink` so it stays unit-testable with no
    // env involvement.
    let (logdir, sep) = foreground_log_env();
    let split_log = features.split_whitespace().any(|t| t == "split-log");
    // The `.gz` suffix applies to both the `${T}` path and the
    // `PORTAGE_LOG_FILE` below, so the symlink and its target agree.
    let compress = features
        .split_whitespace()
        .any(|t| t == "compress-build-logs");
    let path = builddir.join("temp").join(if compress {
        "build.log.gz"
    } else {
        "build.log"
    });
    ensure_portage_logdir_symlink(EnsurePortageLogdirSymlinkArgs {
        tmpdir_log_path: &path,
        builddir: &builddir,
        category,
        pf: &format!("{package}-{version}"),
        logdir: logdir.as_deref(),
        sep: &sep,
        split_log,
        compress,
    });
    path
}

/// Arguments of [`ensure_portage_logdir_symlink`].
pub(crate) struct EnsurePortageLogdirSymlinkArgs<'a> {
    pub(crate) tmpdir_log_path: &'a Path,
    pub(crate) builddir: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) logdir: Option<&'a Path>,
    pub(crate) sep: &'a str,
    pub(crate) split_log: bool,
    pub(crate) compress: bool,
}

/// How `build_log_path` places the log when `PORTAGE_LOGDIR` is set: the
/// build log lives under `logdir` permanently and `tmpdir_log_path`
/// (`${T}/build.log`) becomes a symlink to it. A no-op when `logdir` is
/// `None` or cannot be created (then logging is disabled for the build).
///
/// `logid_time` is the `.logid` marker file's mtime, created on first use
/// and reused afterwards, so every phase of one build shares a timestamp.
// Portage: prepare_build_dirs.py, prepare_build_dirs
pub(crate) fn ensure_portage_logdir_symlink(args: EnsurePortageLogdirSymlinkArgs<'_>) {
    ensure_portage_logdir_symlink_with(crate::deterministic::enabled(), args);
}

/// [`ensure_portage_logdir_symlink`] with the deterministic mode supplied, so
/// the tests can run both.
pub(crate) fn ensure_portage_logdir_symlink_with(
    deterministic: bool,
    args: EnsurePortageLogdirSymlinkArgs<'_>,
) {
    let EnsurePortageLogdirSymlinkArgs {
        tmpdir_log_path,
        builddir,
        category,
        pf,
        logdir,
        sep,
        split_log,
        compress,
    } = args;
    let Some(logdir) = logdir else {
        return;
    };
    if crate::log_dirs::create_log_dirs(logdir, logdir).is_err() {
        return;
    }

    let logid_path = builddir.join(".logid");
    let logid_time = std::fs::metadata(&logid_path)
        .and_then(|m| m.modified())
        .or_else(|_| {
            std::fs::create_dir_all(builddir)?;
            std::fs::write(&logid_path, [])?;
            std::fs::metadata(&logid_path)?.modified()
        })
        .unwrap_or_else(|_| std::time::SystemTime::now());
    let stamp = build_log_stamp(logid_time, deterministic);

    // The `.gz` goes on the log file name itself, in both layouts.
    let ext = if compress { ".log.gz" } else { ".log" };
    let (log_subdir, real_log) = if split_log {
        let subdir = logdir.join("build").join(category);
        let file = subdir.join(format!("{pf}{sep}{stamp}{ext}"));
        (subdir, file)
    } else {
        let file = logdir.join(format!("{category}{sep}{pf}{sep}{stamp}{ext}"));
        (logdir.to_path_buf(), file)
    };
    if crate::log_dirs::create_log_dirs(logdir, &log_subdir).is_err() {
        return;
    }

    // Skip if the symlink already points at the right place.
    let needs_new = std::fs::read_link(tmpdir_log_path)
        .map(|target| target != real_log)
        .unwrap_or(true);
    if needs_new {
        if let Some(parent) = tmpdir_log_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::remove_file(tmpdir_log_path);
        let _ = std::os::unix::fs::symlink(&real_log, tmpdir_log_path);
    }
}

/// The build log's stamp: the `.logid` mtime outside the deterministic mode,
/// the fixed placeholder inside it, so the printed path stays the same.
fn build_log_stamp(logid_time: std::time::SystemTime, deterministic: bool) -> String {
    if deterministic {
        crate::deterministic::PLACEHOLDER_STAMP.to_string()
    } else {
        crate::elog::utc_stamp_at(logid_time)
    }
}

/// Arguments of [`foreground_log_path`].
pub(crate) struct ForegroundLogArgs<'a> {
    pub(crate) t_dir: &'a Path,
    pub(crate) builddir: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) pf: &'a str,
    pub(crate) features: &'a str,
    /// `PORTAGE_LOGDIR` (already resolved by the caller, so this stays
    /// unit-testable with no env involvement, like
    /// [`ensure_portage_logdir_symlink`]).
    pub(crate) logdir: Option<&'a Path>,
    /// `PORTAGE_LOG_FILE_SEP` (likewise caller-resolved, `":"` default).
    pub(crate) sep: &'a str,
}

/// The log directory ([`crate::elog::known_logdir`]) and
/// `PORTAGE_LOG_FILE_SEP`, for [`build_log_path`] and [`foreground_log_path`]
/// callers. `PORT_LOGDIR` is honored as the deprecated alias, exactly like
/// Portage's settings lookup (`config.py`, `_deprecated_keys`: the direct
/// key first, then the alias), since the S0 `m07-port-logdir` cell exports
/// that spelling.
pub(crate) fn foreground_log_env() -> (Option<PathBuf>, String) {
    let logdir = crate::elog::known_logdir();
    let sep = std::env::var("PORTAGE_LOG_FILE_SEP").unwrap_or_else(|_| ":".to_string());
    (logdir, sep)
}

/// Portage's `PORTAGE_LOG_FILE` for a foreground build: `${T}/build.log`
/// (`.gz` under `compress-build-logs`), or the real `PORT_LOGDIR` path
/// when that dir is usable — with `${T}/build.log` left as a symlink to
/// it, exactly like [`build_log_path`]. Reads `split-log` /
/// `compress-build-logs` from `features`; `logdir`/`sep` arrive resolved
/// (see [`foreground_log_env`]). A stale symlink from an older
/// `PORT_LOGDIR` run is removed rather than followed anywhere else.
///
/// Returns the real path Portage exports (never the symlink): `die`
/// prints it as `The complete build log is located at '…'`.
// Portage: prepare_build_dirs.py, prepare_build_dirs
pub(crate) fn foreground_log_path(args: ForegroundLogArgs<'_>) -> PathBuf {
    let ForegroundLogArgs {
        t_dir,
        builddir,
        category,
        pf,
        features,
        logdir,
        sep,
    } = args;
    let tokens: Vec<&str> = features.split_whitespace().collect();
    let split_log = tokens.contains(&"split-log");
    let compress = tokens.contains(&"compress-build-logs");
    let tmpdir_log_path = t_dir.join(if compress {
        "build.log.gz"
    } else {
        "build.log"
    });
    let Some(logdir) = logdir else {
        // No logdir configured: a stale symlink must not divert the log
        // outside the build dir.
        if std::fs::symlink_metadata(&tmpdir_log_path).is_ok_and(|m| m.is_symlink()) {
            let _ = std::fs::remove_file(&tmpdir_log_path);
        }
        return tmpdir_log_path;
    };
    ensure_portage_logdir_symlink(EnsurePortageLogdirSymlinkArgs {
        tmpdir_log_path: &tmpdir_log_path,
        builddir,
        category,
        pf,
        logdir: Some(logdir),
        sep,
        split_log,
        compress,
    });
    // Trust the fresh symlink only when it still lands inside the
    // configured logdir (a leftover from an unwritable-dir run keeps its
    // old target, which Portage would not log to either).
    match std::fs::read_link(&tmpdir_log_path) {
        Ok(target) => {
            let real = if target.is_absolute() {
                target
            } else {
                tmpdir_log_path
                    .parent()
                    .map(|p| p.join(target))
                    .unwrap_or_else(|| tmpdir_log_path.clone())
            };
            if real.starts_with(logdir) {
                real
            } else {
                tmpdir_log_path
            }
        }
        Err(_) => tmpdir_log_path,
    }
}
