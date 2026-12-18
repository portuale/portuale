//! The `md5-dict` aux-cache validator (shared by `--regen`'s repo-cache shortcut
//! and the depcachedir rung of the depend-phase fallback): `true` when an
//! on-disk cache entry still validates, so the `depend` phase can be skipped.
//!
//! The formats differ in exactly one field: the pregen cache stores eclasses as
//! `name\tmd5` pairs, the writable depcachedir as `name\tpath\tmd5` triples
//! (`store_eclass_paths` selects which); validation compares the checksum only.
// Portage: portdbapi._pull_valid_cache, cache/template.py, eclass_cache.py

use md5::{Digest as _, Md5};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

/// Whether `EAPI` is supported: `0..=9` plus the testing (`9-pre1`) and
/// deprecated (`3_pre1`/`3_pre2`/`4_pre1`/`5_pre1`/`5_pre2`/`6_pre1`/`7_pre1`)
/// sets. Anything else means the cache entry is disregarded so `depend` re-runs.
/// Callers normalize a missing/empty string to `"0"` first.
// Portage: portage.eapi_is_supported, porttree.py
pub fn eapi_is_supported(eapi: &str) -> bool {
    portage_dep::eapi::eapi_is_supported(eapi)
}

/// Reads one [`portage_dep::eapi::EapiAttrs`] field, keeping this module's
/// documented normalisation: trim, `""` → `false`, and the historical
/// numeric-prefix answer wherever `eapi_attrs` has none — unsupported
/// strings (e.g. `"10"`, where Portage's permissive set says false) and the
/// supported-but-unparseable deprecated spellings (`3_pre1`, where Portage
/// raises `ValueError`, eapi.py:224-229). Unreachable in any vdb or tree in
/// practice; S1 deliberately changes no result (plan task S1, Step 4).
fn eapi_attr(eapi: &str, pick: impl Fn(portage_dep::eapi::EapiAttrs) -> bool) -> bool {
    let trimmed = eapi.trim();
    if trimmed.is_empty() {
        return false;
    }
    if !portage_dep::eapi::eapi_is_supported(trimmed) {
        return pick(historical_prefix_attrs(trimmed));
    }
    match portage_dep::eapi::eapi_attrs(Some(trimmed)) {
        Ok(attrs) => pick(attrs),
        Err(_) => pick(historical_prefix_attrs(trimmed)),
    }
}

/// The pre-S1 numeric-prefix reading, kept for the inputs above.
fn historical_prefix_attrs(eapi: &str) -> portage_dep::eapi::EapiAttrs {
    use portage_dep::eapi::EapiAttrs;
    let at_least = |t: u32| {
        let digits: String = eapi
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse::<u32>().is_ok_and(|n| n >= t)
    };
    let at_most = |t: u32| {
        let digits: String = eapi
            .trim()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse::<u32>().is_ok_and(|n| n <= t)
    };
    EapiAttrs {
        allows_package_provided: at_most(6),
        bdepend: at_least(7),
        broot: at_least(7),
        dosed_dohard: at_most(3),
        empty_groups_always_true: at_most(6),
        exports_aa: at_most(3),
        exports_ebuild_phase_func: at_least(5),
        exports_eclassdir: at_most(6),
        exports_kv: at_most(3),
        exports_merge_type: at_least(4),
        exports_pms_vars: at_most(8),
        exports_portdir: at_most(6),
        exports_replace_vars: at_least(4),
        idepend: at_least(8),
        iuse_defaults: at_least(1),
        iuse_effective: at_least(5),
        masked_use: false,
        posixish_locale: at_least(6),
        path_variables_end_with_trailing_slash: at_most(6),
        pkg_pretend: at_least(4),
        prefix: at_least(3),
        profile_file_dirs: at_least(7),
        profile_eapi_default: at_least(9),
        rdepend_depend: at_most(3),
        repo_deps: false,
        required_use: at_least(4),
        required_use_at_most_one_of: at_least(5),
        selective_src_uri_restriction: at_least(8),
        slot_operator: at_least(5),
        slot_deps: at_least(1),
        src_prepare_src_configure: at_least(2),
        src_uri_arrows: at_least(2),
        stablemask: at_least(5),
        use_stable: at_least(9),
        strong_blocks: at_least(2),
        symlink_rewrite: at_most(8),
        sysroot: at_least(7),
        use_deps: at_least(2),
        use_dep_defaults: at_least(4),
    }
}

/// Whether `:=` slot-operator dependencies exist in this EAPI (EAPI 5+).
/// Reads `eapi_attrs`; unsupported/unparseable input keeps the historical
/// numeric-prefix answer (see `eapi_attr`).
// Portage: _get_eapi_attrs(eapi).slot_operator, FakeVartree._apply_dynamic_deps
pub fn eapi_has_slot_operator(eapi: &str) -> bool {
    eapi_attr(eapi, |a| a.slot_operator)
}

/// Whether a `||` group an inactive conditional emptied is dropped (EAPI 6 and
/// below). `""` reads `false`.
// Portage: _get_eapi_attrs(eapi).empty_groups_always_true
pub fn eapi_empty_groups_always_true(eapi: &str) -> bool {
    eapi_attr(eapi, |a| a.empty_groups_always_true)
}

/// Whether `IUSE_EFFECTIVE` exists in this EAPI (EAPI 5+) and therefore governs
/// the `PORTAGE_USE` masking and the valid-flag domain.
// Portage: _get_eapi_attrs(eapi).iuse_effective
pub fn eapi_has_iuse_effective(eapi: &str) -> bool {
    eapi_attr(eapi, |a| a.iuse_effective)
}

/// Whether `IDEPEND` exists in this EAPI (EAPI 8+). An older EAPI's `IDEPEND`
/// assignment never reaches saved metadata, so it reads as empty.
// Portage: eapi_has_idepend, bin/ebuild.sh depend phase
pub fn eapi_has_idepend(eapi: &str) -> bool {
    eapi_attr(eapi, |a| a.idepend)
}

/// Whether `MASKED_USE` is supported in this EAPI (`10-pre` only).
// Portage: eapi_has_masked_use, eapi.py
pub fn eapi_has_masked_use(eapi: &str) -> bool {
    eapi_attr(eapi, |a| a.masked_use)
}

/// Arguments of [`cache_entry_is_valid`].
pub struct CacheEntryIsValidArgs<'a> {
    pub ebuild_path: &'a Path,
    pub repo_location: &'a Path,
    pub masters: &'a [PathBuf],
    pub category: &'a str,
    pub pf: &'a str,
    pub store_eclass_paths: bool,
}

/// `true` when `metadata/md5-cache/<category>/<pf>` validates, so the `depend`
/// phase can be skipped. Any I/O failure (no cache file, no ebuild, no eclass
/// dir) is `false` -- `depend` runs, as when no auxdb hits.
// Portage: portdbapi._pull_valid_cache, porttree.py, cache/template.py
pub fn cache_entry_is_valid(args: CacheEntryIsValidArgs<'_>) -> bool {
    let CacheEntryIsValidArgs {
        ebuild_path,
        repo_location,
        masters,
        category,
        pf,
        store_eclass_paths,
    } = args;
    let cache_file = repo_location
        .join("metadata/md5-cache")
        .join(category)
        .join(pf);
    let text = match std::fs::read_to_string(&cache_file) {
        Ok(t) => t,
        Err(_) => return false,
    };
    entry_is_valid(
        &text,
        ebuild_path,
        repo_location,
        masters,
        store_eclass_paths,
    )
}

/// The path-independent half of [`cache_entry_is_valid`]: one entry's bytes in
/// `flat_hash` format, accepted or not against the current ebuild. Shared by
/// `--regen`, the depcachedir rung and `repo_aux_metadata`'s read-path validation.
// Portage: cache/template.py::validate_entry
pub fn entry_is_valid(
    text: &str,
    ebuild_path: &Path,
    repo_location: &Path,
    masters: &[PathBuf],
    store_eclass_paths: bool,
) -> bool {
    let mut fields: HashMap<&str, &str> = HashMap::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            return false;
        };
        fields.insert(k, v);
    }
    let ebuild_bytes = match std::fs::read(ebuild_path) {
        Ok(b) => b,
        Err(_) => return false,
    };
    let ebuild_md5 = portage_util::hex_lower(&Md5::digest(&ebuild_bytes));
    if fields.get("_md5_").is_none_or(|v| *v != ebuild_md5) {
        return false;
    }
    let eapi = fields.get("EAPI").map(|s| s.trim()).unwrap_or("");
    let eapi = if eapi.is_empty() { "0" } else { eapi };
    if !eapi_is_supported(eapi) {
        return false;
    }
    let eclasses_raw = fields.get("_eclasses_").map(|s| s.trim()).unwrap_or("");
    if eclasses_raw.is_empty() {
        return true;
    }
    let parts: Vec<&str> = eclasses_raw.split('\t').collect();
    let width = if store_eclass_paths { 3 } else { 2 };
    if !parts.len().is_multiple_of(width) {
        return false;
    }
    let porttrees = crate::repo_tree_chain_from_parts(masters, repo_location);
    for pair in parts.chunks(width) {
        // Only the checksum is compared; a triple's path element is ignored.
        let (name, want_md5) = if store_eclass_paths {
            (pair[0], pair[2])
        } else {
            (pair[0], pair[1])
        };
        // `md5` values are 32 hex digits; anything else is corruption.
        // Portage: _md5_deserializer
        if want_md5.len() != 32 || !want_md5.bytes().all(|b| b.is_ascii_hexdigit()) {
            return false;
        }
        let Some(got_md5) = porttrees
            .iter()
            .rev()
            .find_map(|tree| eclass_md5(&tree.join("eclass").join(format!("{name}.eclass"))))
        else {
            return false;
        };
        if got_md5 != want_md5 {
            return false;
        }
    }
    true
}

/// The md5 of one eclass file, memoised per path and invalidated on mtime/size
/// change. Only matters when one process reads the same eclass many times (the
/// resolver's per-candidate validation).
// Portage: eclass_cache.hashed_path
fn eclass_md5(path: &Path) -> Option<String> {
    struct Cached {
        mtime: Option<std::time::SystemTime>,
        size: u64,
        md5: Option<String>,
    }
    type Memo = HashMap<PathBuf, Cached>;
    static MEMO: OnceLock<RwLock<Memo>> = OnceLock::new();
    let memo = MEMO.get_or_init(|| RwLock::new(HashMap::new()));

    let (mtime, size) = match std::fs::metadata(path) {
        Ok(meta) => (meta.modified().ok(), meta.len()),
        Err(_) => (None, 0),
    };
    if let Ok(guard) = memo.read()
        && let Some(hit) = guard.get(path)
        && hit.mtime == mtime
        && hit.size == size
    {
        return hit.md5.clone();
    }
    let md5 = std::fs::read(path)
        .ok()
        .map(|bytes| portage_util::hex_lower(&Md5::digest(&bytes)));
    if let Ok(mut guard) = memo.write() {
        guard.insert(
            path.to_path_buf(),
            Cached {
                mtime,
                size,
                md5: md5.clone(),
            },
        );
    }
    md5
}

/// The `masters`-then-self chain a validator needs for `_eclasses_`, memoised per
/// repo location. An undescribed repo (or unreadable config) yields an empty
/// chain: `_eclasses_` then fails validation, so `depend` re-runs (the safe side).
pub fn repo_masters_for_location(repo_location: &Path) -> Vec<PathBuf> {
    type Memo = HashMap<PathBuf, Vec<PathBuf>>;
    static MEMO: OnceLock<RwLock<Memo>> = OnceLock::new();
    let memo = MEMO.get_or_init(|| RwLock::new(HashMap::new()));

    if let Ok(guard) = memo.read()
        && let Some(masters) = guard.get(repo_location)
    {
        return masters.clone();
    }
    let masters = crate::repo_config_for_location(repo_location)
        .map(|repo| repo.masters)
        .unwrap_or_default();
    if let Ok(mut guard) = memo.write() {
        guard.insert(repo_location.to_path_buf(), masters.clone());
    }
    masters
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    struct Layout {
        dir: PathBuf,
    }

    impl Layout {
        fn new() -> Self {
            let n = SEQ.fetch_add(1, Ordering::SeqCst);
            let dir = std::env::temp_dir().join(format!(
                "portage-repo-md5-dict-{}-{}",
                std::process::id(),
                n
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self { dir }
        }

        fn path(&self) -> &Path {
            &self.dir
        }
    }

    impl Drop for Layout {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn write_repo(
        dir: &Layout,
        ebuild_text: &str,
        eclass_text: Option<&str>,
        cache_text: Option<&str>,
    ) -> (PathBuf, PathBuf, Vec<PathBuf>) {
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join("dev-libs/pkg")).unwrap();
        std::fs::create_dir_all(repo.join("eclass")).unwrap();
        let ebuild_path = repo.join("dev-libs/pkg/pkg-1.0.ebuild");
        std::fs::write(&ebuild_path, ebuild_text).unwrap();
        if let Some(ec) = eclass_text {
            std::fs::write(repo.join("eclass/myclass.eclass"), ec).unwrap();
        }
        if let Some(cache) = cache_text {
            let cache_dir = repo.join("metadata/md5-cache/dev-libs");
            std::fs::create_dir_all(&cache_dir).unwrap();
            let mut f = std::fs::File::create(cache_dir.join("pkg-1.0")).unwrap();
            f.write_all(cache.as_bytes()).unwrap();
        }
        (ebuild_path, repo, Vec::new())
    }

    fn md5_hex(bytes: &[u8]) -> String {
        portage_util::hex_lower(&Md5::digest(bytes))
    }

    fn valid_repo(
        ebuild: &str,
        eclass: Option<&str>,
        cache: Option<&str>,
        store_paths: bool,
    ) -> bool {
        let dir = Layout::new();
        let (ebuild_path, repo, masters) = write_repo(&dir, ebuild, eclass, cache);
        cache_entry_is_valid(CacheEntryIsValidArgs {
            ebuild_path: &ebuild_path,
            repo_location: &repo,
            masters: &masters,
            category: "dev-libs",
            pf: "pkg-1.0",
            store_eclass_paths: store_paths,
        })
    }

    #[test]
    fn valid_entry_without_eclasses_is_valid() {
        let ebuild = "EAPI=8\nDESCRIPTION=x\n";
        assert!(valid_repo(
            ebuild,
            None,
            Some(&format!(
                "EAPI=8\nSLOT=0\n_md5_={}\n",
                md5_hex(ebuild.as_bytes())
            )),
            false,
        ));
    }

    #[test]
    fn stale_ebuild_md5_invalidates() {
        assert!(!valid_repo(
            "EAPI=8\nDESCRIPTION=new\n",
            None,
            Some("EAPI=8\nSLOT=0\n_md5_=00000000000000000000000000000000\n"),
            false,
        ));
    }

    #[test]
    fn missing_cache_file_is_invalid() {
        assert!(!valid_repo("EAPI=8\n", None, None, false));
    }

    #[test]
    fn corrupt_line_and_unsupported_eapi_invalidate() {
        let ebuild = "EAPI=8\n";
        let md5 = md5_hex(ebuild.as_bytes());
        // No "=" on one line: `flat_hash._parse_data` corruption.
        assert!(!valid_repo(
            ebuild,
            None,
            Some(&format!("EAPI=8\nNOEQUALS\n_md5_={md5}\n")),
            false,
        ));
        // Unsupported EAPI is disregarded (Portage: porttree.py, _pull_valid_cache).
        assert!(!valid_repo(
            ebuild,
            None,
            Some(&format!("EAPI=99\n_md5_={md5}\n")),
            false,
        ));
    }

    #[test]
    fn pair_eclass_format() {
        let ebuild = "EAPI=8\n";
        let ebuild_md5 = md5_hex(ebuild.as_bytes());
        let eclass_md5 = md5_hex(b"# eclass\n");
        let good = format!("EAPI=8\n_eclasses_=myclass\t{eclass_md5}\n_md5_={ebuild_md5}\n");
        assert!(valid_repo(ebuild, Some("# eclass\n"), Some(&good), false));
        // Changed eclass content.
        assert!(!valid_repo(ebuild, Some("# changed\n"), Some(&good), false));
        // Missing eclass file.
        assert!(!valid_repo(ebuild, None, Some(&good), false));
        // Odd-count `_eclasses_` (malformed).
        assert!(!valid_repo(
            ebuild,
            Some("# eclass\n"),
            Some(&format!("EAPI=8\n_eclasses_=myclass\n_md5_={ebuild_md5}\n")),
            false,
        ));
        // The pair form is not a triple form.
        assert!(!valid_repo(ebuild, Some("# eclass\n"), Some(&good), true));
    }

    /// Triple form (`store_eclass_paths`): `name\tpath\tmd5`, path ignored.
    #[test]
    fn triple_eclass_format() {
        let ebuild = "EAPI=8\n";
        let ebuild_md5 = md5_hex(ebuild.as_bytes());
        let eclass_md5 = md5_hex(b"# eclass\n");
        let good = format!(
            "EAPI=8\n_eclasses_=myclass\t/some/where/eclass\t{eclass_md5}\n_md5_={ebuild_md5}\n"
        );
        assert!(valid_repo(ebuild, Some("# eclass\n"), Some(&good), true));
        // A wrong path element does not matter, only the checksum.
        let wrong_path = format!(
            "EAPI=8\n_eclasses_=myclass\t/elsewhere/eclass\t{eclass_md5}\n_md5_={ebuild_md5}\n"
        );
        assert!(valid_repo(
            ebuild,
            Some("# eclass\n"),
            Some(&wrong_path),
            true
        ));
        // A stale checksum invalidates.
        let stale = format!(
            "EAPI=8\n_eclasses_=myclass\t/some/where/eclass\t{}\n_md5_={ebuild_md5}\n",
            md5_hex(b"# old\n")
        );
        assert!(!valid_repo(ebuild, Some("# eclass\n"), Some(&stale), true));
        // The triple form is not a pair form.
        assert!(!valid_repo(ebuild, Some("# eclass\n"), Some(&good), false));
    }

    /// A changed eclass must be re-hashed, not served from the memo.
    #[test]
    fn eclass_change_after_a_validation_is_seen() {
        let dir = Layout::new();
        let ebuild = "EAPI=8\n";
        let ebuild_md5 = md5_hex(ebuild.as_bytes());
        let first = md5_hex(b"# eclass\n");
        let cache = format!("EAPI=8\n_eclasses_=myclass\t{first}\n_md5_={ebuild_md5}\n");
        let (ebuild_path, repo, masters) =
            write_repo(&dir, ebuild, Some("# eclass\n"), Some(&cache));
        assert!(cache_entry_is_valid(CacheEntryIsValidArgs {
            ebuild_path: &ebuild_path,
            repo_location: &repo,
            masters: &masters,
            category: "dev-libs",
            pf: "pkg-1.0",
            store_eclass_paths: false
        }));
        // Content changes (size and mtime change) -> invalid.
        std::fs::write(repo.join("eclass/myclass.eclass"), "# changed!\n").unwrap();
        assert!(!cache_entry_is_valid(CacheEntryIsValidArgs {
            ebuild_path: &ebuild_path,
            repo_location: &repo,
            masters: &masters,
            category: "dev-libs",
            pf: "pkg-1.0",
            store_eclass_paths: false
        }));
    }

    #[test]
    fn md5_chain_uses_the_shared_order() {
        // Masters-then-repo with the repo winning, pinned against the
        // shared chain (Portage eclass_locations: direct masters only).
        let dir = Layout::new();
        let master1 = dir.path().join("m1");
        let master2 = dir.path().join("m2");
        let grand = dir.path().join("gm");
        let repo = dir.path().join("repo");
        for d in [&master1, &master2, &grand, &repo] {
            std::fs::create_dir_all(d.join("eclass")).unwrap();
        }
        let ebuild = dir.path().join("pkg.ebuild");
        std::fs::write(&ebuild, "EAPI=8\n").unwrap();
        let ebuild_md5 = md5_hex(b"EAPI=8\n");
        let (m1_md5, m2_md5, gm_md5, repo_md5) = (
            md5_hex(b"# m1\n"),
            md5_hex(b"# m2\n"),
            md5_hex(b"# gm\n"),
            md5_hex(b"# repo\n"),
        );
        std::fs::write(master1.join("eclass/myclass.eclass"), "# m1\n").unwrap();
        std::fs::write(master2.join("eclass/myclass.eclass"), "# m2\n").unwrap();
        std::fs::write(grand.join("eclass/myclass.eclass"), "# gm\n").unwrap();
        std::fs::write(repo.join("eclass/myclass.eclass"), "# repo\n").unwrap();
        let masters = vec![master1.clone(), master2.clone()];
        assert_eq!(
            crate::repo_tree_chain_from_parts(&masters, &repo),
            vec![master1.as_path(), master2.as_path(), repo.as_path()]
        );
        let entry =
            |want: &str| format!("EAPI=8\n_eclasses_=myclass\t{want}\n_md5_={ebuild_md5}\n");
        // The repo shadows both masters.
        assert!(entry_is_valid(
            &entry(&repo_md5),
            &ebuild,
            &repo,
            &masters,
            false
        ));
        assert!(!entry_is_valid(
            &entry(&m1_md5),
            &ebuild,
            &repo,
            &masters,
            false
        ));
        // Without the repo's own copy the later master shadows the earlier.
        std::fs::remove_file(repo.join("eclass/myclass.eclass")).unwrap();
        assert!(entry_is_valid(
            &entry(&m2_md5),
            &ebuild,
            &repo,
            &masters,
            false
        ));
        assert!(!entry_is_valid(
            &entry(&m1_md5),
            &ebuild,
            &repo,
            &masters,
            false
        ));
        // Non-transitive: a grandmaster holding the file is never consulted.
        std::fs::remove_file(master1.join("eclass/myclass.eclass")).unwrap();
        std::fs::remove_file(master2.join("eclass/myclass.eclass")).unwrap();
        assert!(!entry_is_valid(
            &entry(&gm_md5),
            &ebuild,
            &repo,
            &masters,
            false
        ));
    }

    #[test]
    fn eapi_support_matches_portage() {
        for eapi in ["0", "5", "8", "9", "9-pre1", "5_pre1", " 8 "] {
            assert!(eapi_is_supported(eapi), "{eapi}");
        }
        for eapi in ["", "99", "10", "8-pre1"] {
            assert!(!eapi_is_supported(eapi), "{eapi:?}");
        }
    }

    #[test]
    fn eapi_slot_operator_matches_portage() {
        for eapi in ["5", "6", "7", "8", "9", "9-pre1", " 8 "] {
            assert!(eapi_has_slot_operator(eapi), "{eapi}");
        }
        for eapi in ["0", "1", "2", "3", "4", ""] {
            assert!(!eapi_has_slot_operator(eapi), "{eapi:?}");
        }
    }

    #[test]
    fn eapi_idepend_matches_portage() {
        for eapi in ["8", "9", "9-pre1", " 8 "] {
            assert!(eapi_has_idepend(eapi), "{eapi}");
        }
        for eapi in ["0", "1", "5", "6", "7", "7-pre1", ""] {
            assert!(!eapi_has_idepend(eapi), "{eapi:?}");
        }
    }

    #[test]
    fn eapi_empty_groups_matches_portage() {
        for eapi in ["0", "1", "5", "6", " 6 "] {
            assert!(eapi_empty_groups_always_true(eapi), "{eapi}");
        }
        for eapi in ["7", "7-pre1", "8", "9", "9-pre1", ""] {
            assert!(!eapi_empty_groups_always_true(eapi), "{eapi:?}");
        }
    }
}
