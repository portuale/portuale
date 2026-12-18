//! Writing the `<pkgdir>/Packages` index text.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// Header keys the writer sets itself.
const OWN_HEADER_KEYS: &[&str] = &["TIMESTAMP", "PACKAGES", "VERSION"];

/// The name a stanza key is sorted by: `MTIME` and `REPO` are written under
/// those names but sort as the scan's `_mtime_` and `repository`.
fn sort_name(key: &str) -> &str {
    match key {
        "MTIME" => "_mtime_",
        "REPO" => "repository",
        _ => key,
    }
}

/// One stanza as text: keys sorted, empty values and the defaults
/// `SLOT: 0` and `EAPI: 0` left out, `_mtime_` and `repository` written as
/// `MTIME` and `REPO`.
fn stanza_text(entry: &HashMap<String, String>) -> String {
    let mut fields: Vec<(&str, &str)> = entry
        .iter()
        .map(|(k, v)| {
            let key = match k.as_str() {
                "_mtime_" => "MTIME",
                "repository" => "REPO",
                other => other,
            };
            (key, v.as_str())
        })
        .filter(|(k, v)| !v.is_empty() && !matches!((*k, *v), ("SLOT", "0") | ("EAPI", "0")))
        .collect();
    fields.sort_by(|a, b| (sort_name(a.0), a.1).cmp(&(sort_name(b.0), b.1)));
    fields.iter().map(|(k, v)| format!("{k}: {v}\n")).collect()
}

/// The text of a `Packages` file: a header block, then one block per entry
/// in the order given, each followed by a blank line. `header` supplies the
/// keys to keep (the three the writer owns are replaced by `TIMESTAMP`,
/// `PACKAGES` and `VERSION: 0`). The same input always gives the same text.
///
/// Portage: getbinpkg.py, PackageIndex.write
#[must_use]
pub fn render_packages_index(
    entries: &[HashMap<String, String>],
    header: &HashMap<String, String>,
    timestamp: u64,
) -> String {
    let mut head: BTreeMap<&str, String> = header
        .iter()
        .filter(|(k, v)| !OWN_HEADER_KEYS.contains(&k.as_str()) && !v.is_empty())
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    head.insert("TIMESTAMP", timestamp.to_string());
    head.insert("PACKAGES", entries.len().to_string());
    head.insert("VERSION", "0".to_string());
    let mut text: String = head.iter().map(|(k, v)| format!("{k}: {v}\n")).collect();
    text.push('\n');
    for entry in entries {
        text.push_str(&stanza_text(entry));
        text.push('\n');
    }
    text
}

/// Whether two entry lists say the same, ignoring order, key order, empty
/// values and the `SLOT: 0` / `EAPI: 0` defaults.
#[must_use]
pub fn same_stanzas(a: &[HashMap<String, String>], b: &[HashMap<String, String>]) -> bool {
    let norm = |v: &[HashMap<String, String>]| {
        let mut t: Vec<String> = v.iter().map(stanza_text).collect();
        t.sort();
        t
    };
    norm(a) == norm(b)
}

/// Adds every `PKGINDEX_HASHES` field to any stanza whose `SHA512` is missing
/// (Portage's `_need_update` signal), hashing the file named by its `PATH`.
/// Stanzas that already carry `SHA512` are left untouched.
///
/// # Errors
///
/// Returns `Err` when a file named by a stale stanza's `PATH` cannot be read.
// Portage: emaint/modules/binhost/binhost.py, BinhostHandler._need_update
pub fn fill_missing_index_digests(
    pkgdir: &Path,
    entries: &mut [HashMap<String, String>],
) -> Result<(), String> {
    for entry in entries {
        if entry.get("SHA512").is_some_and(|v| !v.is_empty()) {
            continue;
        }
        let Some(path) = entry.get("PATH").filter(|p| !p.is_empty()) else {
            continue;
        };
        let full = pkgdir.join(path);
        let bytes = std::fs::read(&full).map_err(|e| format!("{}: {e}", full.display()))?;
        for (name, hex) in crate::pkgindex_digests(&bytes) {
            entry.insert(name.to_string(), hex);
        }
    }
    Ok(())
}
