//! Which distfiles `eclean-dist` must keep.
//!
//! A file is deleted only when it is known not to be wanted. When the list of
//! distfiles of a wanted package cannot be learnt, nothing is deleted. An
//! ebuild with neither metadata nor a `Manifest` uses none; an installed
//! version of it is read from its saved environment.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;

use md5::{Digest, Md5};

use super::pkgmatch::Pkg;
use crate::ctx::ReadDb;
use crate::tree::Ebuild;

/// How many package names an error lists.
const SHOWN: usize = 10;

/// What decides whether a tree ebuild is wanted.
pub(super) struct Rules<'a> {
    pub deep: bool,
    pub fetch_restricted: bool,
    /// Whether an ebuild is wanted for its package alone (excluded, `-n`).
    pub package: &'a dyn Fn(&Ebuild) -> bool,
}

/// The distfile names the installed packages and the wanted ebuilds use.
///
/// # Errors
/// The database or a `Manifest` cannot be read, or the distfiles of some
/// wanted package cannot be learnt.
pub(super) fn distfiles(
    db: &ReadDb,
    installed: &[Pkg],
    tree: &[Ebuild],
    rules: &Rules<'_>,
) -> Result<HashSet<String>, String> {
    let mut keep = HashSet::new();
    let mut unknown: Vec<String> = Vec::new();
    let in_tree: HashSet<String> = tree.iter().map(Ebuild::cpv).collect();
    let installed_cpvs: HashSet<String> = installed.iter().map(Pkg::cpv).collect();
    // Installed versions with an ebuild that tells nothing about them.
    let silent: HashSet<String> = tree
        .iter()
        .filter(|e| {
            installed_cpvs.contains(&e.cpv())
                && nothing_recorded(e)
                && current_metadata(e, &HashMap::new()).is_none()
        })
        .map(Ebuild::cpv)
        .collect();
    for pkg in installed {
        let recorded = db.file(&pkg.key, "SRC_URI")?;
        if let Some(bytes) = &recorded {
            keep.extend(src_uri_names(&String::from_utf8_lossy(bytes)));
        }
        let cpv = pkg.cpv();
        if recorded.is_none() {
            match saved_distfiles(db, pkg)? {
                // Read even for an in-tree ebuild: it may name other files now.
                Some(names) => keep.extend(names),
                None if !in_tree.contains(&cpv) || silent.contains(&cpv) => unknown.push(cpv),
                None => {}
            }
        }
    }
    for e in tree {
        // The database often records no `SRC_URI`, so an installed version
        // is also read from its ebuild.
        let by_name = !rules.deep || installed_cpvs.contains(&e.cpv()) || (rules.package)(e);
        if !by_name && !rules.fetch_restricted {
            continue;
        }
        let cached = e.metadata();
        let meta = current_metadata(e, &cached);
        let restricted = meta.as_ref().is_none_or(|m| {
            m.get("RESTRICT")
                .is_some_and(|r| r.split_whitespace().any(|t| t == "fetch"))
        });
        if !by_name && !restricted {
            continue;
        }
        if let Some(meta) = meta {
            keep.extend(meta.get("SRC_URI").iter().flat_map(|s| src_uri_names(s)));
            continue;
        }
        // Everything the package's `Manifest` lists, and what an outdated
        // cache entry names.
        keep.extend(cached.get("SRC_URI").iter().flat_map(|s| src_uri_names(s)));
        let listed = manifest_distfiles(e)?;
        if listed.is_empty() && !nothing_recorded(e) {
            unknown.push(e.cpv());
        }
        keep.extend(listed);
    }
    if unknown.is_empty() {
        Ok(keep)
    } else {
        Err(refusal(&unknown))
    }
}

/// The metadata of `e` as its ebuild is now: the md5-cache entry `cached`
/// when its ebuild and eclass checksums match the tree, or else a fresh
/// depcache entry. `None`: neither.
fn current_metadata(
    e: &Ebuild,
    cached: &HashMap<String, String>,
) -> Option<HashMap<String, String>> {
    if !cached.is_empty() && fresh(e, cached) {
        return Some(cached.clone());
    }
    portage_repo::depcache_aux_metadata(&e.location, &e.category, &e.pf()).ok()
}

/// Whether the cache entry's ebuild and eclass checksums match the tree now.
/// An entry without a checksum is trusted.
fn fresh(e: &Ebuild, cached: &HashMap<String, String>) -> bool {
    let Ok(ebuild) = fs::read(e.path()) else {
        return cached.get("_md5_").is_none();
    };
    let ebuild_md5 = portage_util::hex_lower(&Md5::digest(&ebuild));
    if cached.get("_md5_").is_some_and(|want| *want != ebuild_md5) {
        return false;
    }
    let Some(eclasses) = cached
        .get("_eclasses_")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    else {
        return true;
    };
    // The shared validator checks the eclass list against the ebuild's
    // current checksum, so an unchanged ebuild needs no second hash.
    let text = format!("_md5_={ebuild_md5}\n_eclasses_={eclasses}\n");
    let masters = portage_repo::md5_dict::repo_masters_for_location(&e.location);
    portage_repo::md5_dict::entry_is_valid(&text, &e.path(), &e.location, &masters, false)
}

/// Whether nothing at all says what `e` fetches: its repository has neither a
/// cache entry for it nor a `Manifest` for its package. A file that is there
/// but cannot be read counts as present.
fn nothing_recorded(e: &Ebuild) -> bool {
    [e.cache_path(), e.path().with_file_name("Manifest")]
        .iter()
        .all(|path| fs::symlink_metadata(path).is_err_and(|err| err.kind() == ErrorKind::NotFound))
}

/// The `DIST` names of the package's `Manifest`.
fn manifest_distfiles(e: &Ebuild) -> Result<Vec<String>, String> {
    let path = e.path().with_file_name("Manifest");
    portage_fetch::parse_manifest(&path)
        .map(|m| m.into_keys().collect())
        .map_err(|err| format!("{}: {err}; nothing was deleted", path.display()))
}

/// The distfiles an installed package was built from: `A` in its saved
/// environment. `None`: the environment cannot tell.
fn saved_distfiles(db: &ReadDb, pkg: &Pkg) -> Result<Option<Vec<String>>, String> {
    let Some(bytes) = db.file(&pkg.key, "environment.bz2")? else {
        return Ok(None);
    };
    Ok(portage_repo::env_vars_from_bz2(&bytes, &["A"])
        .and_then(|mut vars| vars.remove("A"))
        .map(|a| a.split_whitespace().map(str::to_string).collect()))
}

/// The error naming the packages whose distfiles are unknown.
fn refusal(unknown: &[String]) -> String {
    let mut shown = unknown[..unknown.len().min(SHOWN)].join(", ");
    if unknown.len() > SHOWN {
        shown.push_str(&format!(" and {} more", unknown.len() - SHOWN));
    }
    format!(
        "cannot tell which distfiles these use: {shown}; nothing was deleted \
         (run `emerge --regen` or `egencache --update --repo NAME`)"
    )
}

/// The distfile names a `SRC_URI` value names: the last part of each URL, or
/// the name after `->`. Conditions are ignored, so the result is a superset.
fn src_uri_names(src_uri: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut toks = src_uri.split_whitespace();
    while let Some(t) = toks.next() {
        if t == "->" {
            if let (Some(new), Some(last)) = (toks.next(), names.last_mut()) {
                *last = new.to_string();
            }
        } else if !matches!(t, "(" | ")" | "||") && !t.ends_with('?') {
            let name = t.rsplit('/').next().unwrap_or(t);
            if !name.is_empty() {
                names.push(name.to_string());
            }
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn src_uri_gives_file_names() {
        let s = "https://a/b/x-1.tar.gz mirror://gnu/y.tgz -> z.tgz foo? ( http://q/w.zip ) || ( a.bz2 )";
        assert_eq!(src_uri_names(s), ["x-1.tar.gz", "z.tgz", "w.zip", "a.bz2"]);
    }
}
