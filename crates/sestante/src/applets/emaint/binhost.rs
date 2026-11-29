//! `emaint binhost`: the `Packages` index of the binary package directory.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use portage_binpkg::{populate_local_pkgdir, render_packages_index, same_stanzas};

use super::{Finding, read_state, replace_file};
use crate::common::Common;

/// `PKGDIR` below `--root`, default `var/cache/binpkgs`.
fn pkgdir(common: &Common) -> PathBuf {
    let cfg = super::super::useflags::profile_config(&common.root);
    let dir = if cfg.pkgdir.is_empty() {
        "var/cache/binpkgs"
    } else {
        cfg.pkgdir.trim_start_matches('/')
    };
    common.root.join(dir)
}

/// `binhost`: `Packages` is missing or says something other than a fresh scan
/// of the packages in the directory. `--fix` writes the fresh index. An
/// unchanged index is never rewritten, and a missing directory is nothing to
/// do. A `Packages.gz` is left as it is.
pub(super) fn binhost(common: &Common, fix: bool) -> Result<Vec<Finding>, String> {
    let dir = pkgdir(common);
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let path = dir.join("Packages");
    let old = read_state(&path)?;
    let (header, old_entries) = old
        .as_deref()
        .map(portage_repo::parse_packages_index)
        .unwrap_or_default();
    let fresh = populate_local_pkgdir(&dir, false, false)?;
    let why = match &old {
        None if fresh.is_empty() => return Ok(Vec::new()),
        None => "the index is missing",
        Some(_) if same_stanzas(&old_entries, &fresh) => return Ok(Vec::new()),
        Some(_) => "the index differs from the packages in the directory",
    };
    if fix {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        replace_file(&path, &render_packages_index(&fresh, &header, now))?;
    }
    Ok(vec![Finding {
        command: "binhost",
        status: "stale",
        item: path.display().to_string(),
        why,
    }])
}
