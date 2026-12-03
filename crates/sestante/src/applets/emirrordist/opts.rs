//! The option table and the up-front validations of `emirrordist`.

use std::fs;
use std::path::Path;

pub(super) const USAGE: &str = "usage: emirrordist --distfiles DIR [--repo NAME] [--dry-run] [--delete] \
     [--recycle-dir DIR] [--layout-conf FILE] [--whitelist-from FILE] \
     [--success-log F] [--failure-log F] [--deletion-log F]";
pub(super) const WITH_VALUE: &[&str] = &[
    "repo",
    "distfiles",
    "layout-conf",
    "recycle-dir",
    "whitelist-from",
    "success-log",
    "failure-log",
    "deletion-log",
    // Accepted and ignored.
    "changed-log",
    "scheduled-deletion-log",
    "j",
    "jobs",
    "l",
    "fetch-log-dir",
    "distfiles-db",
    "distfiles-local",
    "restrict-mirror-exemptions",
    "deletion-db",
    "deletion-delay",
    "temp-dir",
    "recycle-db",
    "recycle-deletion-delay",
    "load-average",
    "tries",
];
pub(super) const FLAGS: &[&str] = &[
    "dry-run",
    "delete",
    "h",
    "help",
    "v",
    "verbose",
    "mirror",
    "ignore-use",
    "verify-existing-digest",
];

/// Whether `path` is a directory we may write to.
pub(super) fn writable_dir(path: &str) -> bool {
    let p = Path::new(path);
    p.is_dir() && fs::metadata(p).is_ok_and(|m| !m.permissions().readonly())
}

/// Whether the one-minute load at the start of `loadavg` is over `limit`.
fn over_limit(loadavg: &str, limit: f64) -> bool {
    loadavg
        .split_whitespace()
        .next()
        .and_then(|l| l.parse::<f64>().ok())
        .is_some_and(|l| l > limit)
}

/// Whether the one-minute load in `/proc/loadavg` is over `limit`; unreadable
/// means no.
pub(super) fn over_load(limit: Option<f64>) -> bool {
    let Some(limit) = limit else {
        return false;
    };
    fs::read_to_string("/proc/loadavg").is_ok_and(|t| over_limit(&t, limit))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_limit_is_strictly_over() {
        assert!(over_limit("12.5 1.0 0.5 1/100 4242\n", 10.0));
        assert!(!over_limit("10.0 1.0 0.5 1/100 4242\n", 10.0));
        assert!(!over_limit("not-a-load 1.0 0.5\n", 10.0));
    }
}
