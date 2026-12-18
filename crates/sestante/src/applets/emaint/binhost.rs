//! `emaint binhost`: the `Packages` index of the binary package directory.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use portage_binpkg::{
    fill_missing_index_digests, populate_local_pkgdir, render_packages_index, same_stanzas,
};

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
    let mut fresh = populate_local_pkgdir(&dir, false, false)?;
    let without_digests = |entries: &[std::collections::HashMap<String, String>]| {
        entries
            .iter()
            .map(|e| {
                let mut e = e.clone();
                for key in portage_binpkg::PKGINDEX_HASHES {
                    e.remove(key);
                }
                e
            })
            .collect::<Vec<_>>()
    };
    let same = same_stanzas(&without_digests(&old_entries), &without_digests(&fresh));
    let old_missing_sha512 = old_entries
        .iter()
        .any(|e| e.get("SHA512").is_none_or(|v| v.is_empty()));
    let why = match &old {
        None if fresh.is_empty() => return Ok(Vec::new()),
        None => "the index is missing",
        Some(_) if same && !old_missing_sha512 => return Ok(Vec::new()),
        Some(_) if same => "the index lacks SHA512 checksums",
        Some(_) => "the index differs from the packages in the directory",
    };
    if fix {
        fill_missing_index_digests(&dir, &mut fresh)?;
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
