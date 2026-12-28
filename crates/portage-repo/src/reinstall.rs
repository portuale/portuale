//! When an installed package needs a reinstall (changed deps, slot, repo, USE).

use crate::*;

/// `--changed-deps`: whether `version`'s vdb-recorded dependency strings
/// differ from the repo's *current* ebuild for that exact version, once both
/// are flattened against the installed package's own recorded `USE` (so a
/// purely USE-driven difference never triggers this) and compared key by key
/// (`DEPEND` moving to `RDEPEND` registers as changed), structured (a plain
/// reorder registers as changed; redundant brackets don't), with
/// `strip_slot_operator_slots` and top-level-only `strip_libc_deps`.
/// A vdb-side string that fails to parse counts as "changed"; a repo-side one
/// reports "unchanged" (tolerant fallback).
/// Portage: depgraph.py, _changed_deps.
/// One `*DEPEND` string reduced to a canonical token stream (`(`/`)`
/// around every group, `||` markers kept). `None` if the string -- or any
/// atom in it -- doesn't parse. Shared by `deps_changed` (installed side)
/// and `binary_deps_changed` (a binhost binary's baked deps).
pub(crate) fn canonical_dep_key(
    depstr: &str,
    use_flags: &HashSet<String>,
    libc_cps: &HashSet<(String, String)>,
) -> Option<Vec<String>> {
    let tokens: Vec<String> = depstr.split_whitespace().map(String::from).collect();
    let reduced = portage_use_reduce::use_reduce_structured(
        &tokens,
        use_flags,
        portage_use_reduce::MatchMode::Normal,
    )
    .ok()?;
    let mut out: Vec<String> = Vec::with_capacity(reduced.len());
    let mut depth: usize = 0;
    for tok in reduced {
        match tok.as_str() {
            "(" => {
                depth += 1;
                out.push(tok);
            }
            ")" => {
                depth = depth.saturating_sub(1);
                out.push(tok);
            }
            "||" => out.push(tok),
            _ => {
                let evaluated = portage_dep::evaluate_atom_conditionals(&tok, use_flags)?;
                let stripped = strip_slot_operator_one(&evaluated);
                if depth == 0
                    && !libc_cps.is_empty()
                    && let Some(atom) = portage_dep::parse_atom(&stripped)
                    && libc_cps.contains(&(atom.category, atom.package))
                {
                    continue;
                }
                out.push(stripped);
            }
        }
    }
    Some(out)
}

/// Arguments of [`binary_deps_changed`].
pub(crate) struct BinaryDepsChangedArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) candidate: &'a Candidate,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) with_bdeps: bool,
    pub(crate) gate: CategoryGate<'a>,
}

/// `--binpkg-changed-deps` (auto-enabled whenever `--usepkgonly` is not
/// given): rejects a *binary* candidate whose recorded `*DEPEND` differs
/// from the current ebuild's, so a binhost package built against a
/// since-changed ebuild is rebuilt instead. Same canonical comparison as
/// `deps_changed`, but the built side is the binary's own `Packages`
/// metadata, reduced with the flags it was *actually built with*
/// (`Candidate::binary_use`).
/// Portage: depgraph.py, _wrapped_select_pkg_highest_available_imp.
pub(crate) fn binary_deps_changed(args: BinaryDepsChangedArgs<'_>) -> bool {
    // Pure in its inputs, and asked again for the same binary on every pass
    // and every atom that lists it; the key carries every input by value
    // (the libc providers are read from the VDB, so they ride in the key).
    type Memo = std::sync::Mutex<HashMap<BinaryDepsKey, bool>>;
    static MEMO: OnceLock<Memo> = OnceLock::new();
    let key = BinaryDepsKey::of(&args);
    let memo = MEMO.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Ok(guard) = memo.lock()
        && let Some(&hit) = guard.get(&key)
    {
        return hit;
    }
    let changed = binary_deps_changed_uncached(args);
    if let Ok(mut guard) = memo.lock() {
        guard.insert(key, changed);
    }
    changed
}

/// Everything [`binary_deps_changed`] reads, by value. Large or derived
/// inputs ride as fingerprints, never clones: the key is built per binary
/// per pass, so a VDB scan or five dep-string clones per call would cost
/// as much as the memo saves. `vdb_generation` stands in for the libc
/// provider set (a pure function of the VDB state); the use and dep
/// fingerprints follow `fingerprints.rs`' order-independent shape.
#[derive(PartialEq, Eq, Hash)]
struct BinaryDepsKey {
    root: PathBuf,
    vdb_generation: u64,
    repos: Vec<(PathBuf, i32)>,
    categories_fp: u64,
    category: String,
    package: String,
    version: String,
    repo_name: String,
    with_bdeps: bool,
    built_use_fp: (usize, u64),
    binary_deps_fp: u64,
}

impl BinaryDepsKey {
    fn of(args: &BinaryDepsChangedArgs<'_>) -> Self {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let mut len = 0;
        let mut acc: u64 = 0;
        for flag in args.candidate.binary_use.iter().flatten() {
            len += 1;
            let mut e = std::collections::hash_map::DefaultHasher::new();
            flag.hash(&mut e);
            acc ^= e.finish();
        }
        for key in ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"] {
            args.candidate
                .binary_deps
                .get(key)
                .map(String::as_str)
                .unwrap_or_default()
                .hash(&mut hasher);
        }
        let mut cat_hasher = std::collections::hash_map::DefaultHasher::new();
        for cat in args.gate.categories.set.iter() {
            cat.hash(&mut cat_hasher);
        }
        Self {
            root: args.root.to_path_buf(),
            vdb_generation: portage_vdb::for_root(args.root).generation().unwrap_or(0),
            categories_fp: cat_hasher.finish(),
            repos: args
                .gate
                .repos
                .iter()
                .map(|r| (r.location.clone(), r.priority))
                .collect(),
            category: args.category.to_string(),
            package: args.package.to_string(),
            version: args.candidate.version.clone(),
            repo_name: args.candidate.repo_name.clone(),
            with_bdeps: args.with_bdeps,
            built_use_fp: (len, acc),
            binary_deps_fp: hasher.finish(),
        }
    }
}

fn binary_deps_changed_uncached(args: BinaryDepsChangedArgs<'_>) -> bool {
    let BinaryDepsChangedArgs {
        root,
        candidate,
        category,
        package,
        with_bdeps,
        gate,
    } = args;
    let dep_keys: &[&str] = if with_bdeps {
        &["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"]
    } else {
        &["RDEPEND", "PDEPEND", "IDEPEND"]
    };
    let built_use = candidate.binary_use.clone().unwrap_or_default();
    let binary_metadata = &candidate.binary_deps;
    let Ok(repo_candidates) = gate.repo_candidates(category, package) else {
        return false;
    };
    let Some(resolved) =
        equivalent_ebuild(&repo_candidates, &candidate.version, &candidate.repo_name)
    else {
        return false;
    };
    let pf = format!("{package}-{}", candidate.version);
    let Ok(ebuild_metadata) = repo_aux_metadata(&resolved.repo_location, category, &pf) else {
        return false;
    };
    let libc_cps = libc_provider_cps(root);

    let mut built_by_key: Vec<Vec<String>> = Vec::with_capacity(dep_keys.len());
    for key in dep_keys {
        match canonical_dep_key(
            binary_metadata
                .get(*key)
                .map(String::as_str)
                .unwrap_or_default(),
            &built_use,
            &libc_cps,
        ) {
            Some(canon) => built_by_key.push(canon),
            None => return true,
        }
    }
    let mut ebuild_by_key: Vec<Vec<String>> = Vec::with_capacity(dep_keys.len());
    for key in dep_keys {
        match canonical_dep_key(
            ebuild_metadata
                .get(*key)
                .map(String::as_str)
                .unwrap_or_default(),
            &built_use,
            &libc_cps,
        ) {
            Some(canon) => ebuild_by_key.push(canon),
            None => return false,
        }
    }
    built_by_key != ebuild_by_key
}

/// The ebuild a built package is compared with: the one of the repository it
/// came from, else the one of the first repository that has the version.
// Portage: depgraph.py, _equiv_ebuild
fn equivalent_ebuild<'a>(
    candidates: &'a [Candidate],
    version: &str,
    repo: &str,
) -> Option<&'a Candidate> {
    candidates
        .iter()
        .filter(|c| c.version == version)
        .max_by_key(|c| (c.repo_name == repo, c.repo_priority))
}

/// Arguments of [`deps_changed`].
pub(crate) struct DepsChangedArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    pub(crate) with_bdeps: bool,
    pub(crate) gate: CategoryGate<'a>,
}

pub(crate) fn deps_changed(args: DepsChangedArgs<'_>) -> bool {
    let dep_keys: &[&str] = if args.with_bdeps {
        &["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"]
    } else {
        &["RDEPEND", "PDEPEND", "IDEPEND"]
    };
    deps_changed_for(args, dep_keys)
}

/// Whether the installed `category/package-version` has run-time dependency
/// strings (`RDEPEND`, `IDEPEND`, `PDEPEND`) that differ from the ones of its
/// repository ebuild, each reduced with the installed `USE`, slot operators
/// cut to `:=` and the libc dependency injected at merge time left out. False
/// when the package has no ebuild.
// Portage: depgraph.py, _changed_deps; _sets/dbapi.py, ChangedDepsSet
pub fn installed_deps_changed(
    root: &Path,
    (category, package, version): (&str, &str, &str),
    gate: CategoryGate<'_>,
) -> bool {
    let args = DepsChangedArgs {
        root,
        category,
        package,
        version,
        with_bdeps: false,
        gate,
    };
    deps_changed_for(args, &["RDEPEND", "IDEPEND", "PDEPEND"])
}

fn deps_changed_for(args: DepsChangedArgs<'_>, dep_keys: &[&str]) -> bool {
    let DepsChangedArgs {
        root,
        category,
        package,
        version,
        gate,
        ..
    } = args;
    let installed_use = read_vdb_flag_set(root, category, package, version, "USE");

    let Ok(repo_candidates) = gate.repo_candidates(category, package) else {
        return false;
    };
    let repo = read_vdb_string(root, category, package, version, "repository");
    let Some(resolved) = equivalent_ebuild(&repo_candidates, version, &repo) else {
        return false;
    };
    let pf = format!("{package}-{version}");
    let Ok(metadata) = repo_aux_metadata(&resolved.repo_location, category, &pf) else {
        return false;
    };

    let libc_cps = libc_provider_cps(root);
    let canonical_key = |depstr: &str| canonical_dep_key(depstr, &installed_use, &libc_cps);

    // vdb side first: an unparsable vdb string is unconditionally "changed".
    let mut vdb_by_key: Vec<Vec<String>> = Vec::with_capacity(dep_keys.len());
    for key in dep_keys {
        match canonical_key(&read_vdb_string(root, category, package, version, key)) {
            Some(canon) => vdb_by_key.push(canon),
            None => return true,
        }
    }

    // repo side: the ebuild is assumed well-formed, so an unparsable one
    // stays the tolerant "can't tell, don't crash" `false`.
    let mut repo_by_key: Vec<Vec<String>> = Vec::with_capacity(dep_keys.len());
    for key in dep_keys {
        match canonical_key(metadata.get(*key).map(String::as_str).unwrap_or_default()) {
            Some(canon) => repo_by_key.push(canon),
            None => return false,
        }
    }

    // Per-key comparison, element-wise like Portage's `built_deps` vs
    // `unbuilt_deps`.
    vdb_by_key != repo_by_key
}

/// Splits a raw `SLOT` string into `(slot, sub_slot)`: `SLOT="main/sub"`,
/// `sub_slot` defaulting to the slot itself when no `/` is present. An
/// empty string (missing `SLOT` file/key) defaults to `("0", "0")`, the
/// same `"0"` fallback `list_candidates`/`installed_candidates` use.
/// Portage: portage.versions slot parsing.
pub(crate) fn split_slot(raw: &str) -> (String, String) {
    if raw.is_empty() {
        return ("0".to_string(), "0".to_string());
    }
    match raw.split_once('/') {
        Some((slot, sub_slot)) => (slot.to_string(), sub_slot.to_string()),
        None => (raw.to_string(), raw.to_string()),
    }
}

/// Reads `<root>/var/db/pkg/<category>/<package>-<version>/SLOT` and
/// splits it via `split_slot` (the sub-slot kept, not discarded).
pub(crate) fn read_vdb_slot(
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
) -> (String, String) {
    split_slot(&read_vdb_string(root, category, package, version, "SLOT"))
}

/// `--changed-slot`: whether the installed `version` has another `SLOT` than
/// its ebuild has now.
pub(crate) fn slot_changed(
    gate: CategoryGate<'_>,
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
) -> bool {
    let recorded = read_vdb_slot(root, category, package, version);
    let repo = read_vdb_string(root, category, package, version, "repository");
    ebuild_slot_differs(gate, (category, package, version), &repo, &recorded)
}

/// Whether the ebuild of a version now has another `(slot, sub-slot)` than
/// `recorded`, the one a package from `repo` was built with. `false` when that version has
/// no readable ebuild.
/// Portage: depgraph.py, _changed_slot
pub(crate) fn ebuild_slot_differs(
    gate: CategoryGate<'_>,
    (category, package, version): (&str, &str, &str),
    repo: &str,
    recorded: &(String, String),
) -> bool {
    let Ok(repo_candidates) = gate.repo_candidates(category, package) else {
        return false;
    };
    equivalent_ebuild(&repo_candidates, version, repo)
        .is_some_and(|ebuild| (&ebuild.slot, &ebuild.sub_slot) != (&recorded.0, &recorded.1))
}

/// Arguments of [`excluded_slot_moves`].
pub struct ExcludedSlotMovesArgs<'a> {
    pub root: &'a Path,
    pub repos: &'a [RepoConfig],
    pub config: &'a portage_profile::Config,
    pub excluded: &'a [String],
}

/// Installed packages kept by `--exclude` whose visible tree ebuild at their
/// own version moved `(slot, sub-slot)`: `(cpv, slot, sub-slot, tree slot,
/// tree sub-slot)`, sorted.
pub fn excluded_slot_moves(
    args: ExcludedSlotMovesArgs<'_>,
) -> Vec<(String, String, String, String, String)> {
    let ExcludedSlotMovesArgs {
        root,
        repos,
        config,
        excluded,
    } = args;
    let mut out = Vec::new();
    if excluded.is_empty() {
        return out;
    }
    for pkg in all_installed_packages(root).iter() {
        let cpv = pkg.cpv();
        if !excluded.iter().any(|ex| matches_cli_option_atom(ex, &cpv)) {
            continue;
        }
        let Ok(candidates) = list_candidates(repos, &pkg.category, &pkg.package) else {
            continue;
        };
        let Some(tree) = candidates
            .iter()
            .filter(|c| {
                c.version == pkg.version && is_visible(c, &pkg.category, &pkg.package, config)
            })
            .max_by_key(|c| c.repo_priority)
        else {
            continue;
        };
        let (slot, sub_slot) = read_vdb_slot(root, &pkg.category, &pkg.package, &pkg.version);
        if (slot.as_str(), sub_slot.as_str()) != (tree.slot.as_str(), tree.sub_slot.as_str()) {
            out.push((
                cpv,
                slot,
                sub_slot,
                tree.slot.clone(),
                tree.sub_slot.clone(),
            ));
        }
    }
    out.sort();
    out
}

/// `--newrepo`: whether `version`'s vdb-recorded `repository` file differs
/// from `current_repo_name` (already resolved by the caller -- no md5-cache
/// re-read needed, unlike `slot_changed`). A vdb entry with no
/// `repository` file at all is `"__unknown__"`, a distinct value that
/// either equals `current_repo_name` or doesn't.
/// Portage: depgraph.py's straight repo-name comparison.
pub(crate) fn new_repo_changed(
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
    current_repo_name: &str,
) -> bool {
    let vdb_repo = read_vdb_string(root, category, package, version, "repository");
    let vdb_repo = if vdb_repo.is_empty() {
        "__unknown__"
    } else {
        &vdb_repo
    };
    vdb_repo != current_repo_name
}

/// Arguments of [`rebuilt_binary_changed`].
pub(crate) struct RebuiltBinaryChangedArgs<'a> {
    pub(crate) root: &'a Path,
    /// The `BUILD_TIME` of the binary candidate for this exact version --
    /// local `$PKGDIR` *or* a `--getbinpkg` remote binhost. `None` when no
    /// binary candidate exists, or its `Packages` entry carried no
    /// `BUILD_TIME`.
    pub(crate) binary_build_time: Option<i64>,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    pub(crate) rebuilt_binaries_timestamp: Option<u64>,
}

/// `--rebuilt-binaries`: compares a binary candidate's `BUILD_TIME`
/// against the installed package's recorded `BUILD_TIME` ("replace
/// installed packages with binary packages that have been rebuilt").
/// Portage: depgraph.py's reinstall trigger.
///
/// `rebuilt_binaries_timestamp` mirrors `--rebuilt-binaries-timestamp`:
/// when given, only a strictly *newer* binary at or above that cutoff
/// triggers a reinstall; when absent, any *different* `BUILD_TIME` does.
/// A missing/unparseable `BUILD_TIME` on either side never triggers one.
/// Both call sites gate this on `usepkg || usepkgonly`.
pub(crate) fn rebuilt_binary_changed(args: RebuiltBinaryChangedArgs<'_>) -> bool {
    let RebuiltBinaryChangedArgs {
        root,
        binary_build_time,
        category,
        package,
        version,
        rebuilt_binaries_timestamp,
    } = args;
    let Some(built_timestamp) = binary_build_time else {
        return false;
    };
    let Some(installed_timestamp) = read_vdb_string(root, category, package, version, "BUILD_TIME")
        .parse::<i64>()
        .ok()
    else {
        return false;
    };
    match rebuilt_binaries_timestamp {
        Some(minimal) => built_timestamp > installed_timestamp && built_timestamp >= minimal as i64,
        None => built_timestamp != installed_timestamp,
    }
}

/// The highest `BUILD_TIME` among binary candidates at exactly `version`.
/// `None` if there's no binary candidate for that version.
pub(crate) fn best_binary_build_time(candidates: &[Candidate], version: &str) -> Option<i64> {
    candidates
        .iter()
        .filter(|c| c.source == CandidateSource::Binary && c.version == version)
        .filter_map(|c| c.build_time)
        .max()
}

/// Whether a *visible* ebuild still exists in the tree at `version`
/// (no slot comparison). Queried from the tree independently of the
/// resolver's candidate pool, so it stays meaningful under `--usepkgonly`.
/// Portage: depgraph.py, _equiv_ebuild_visible.
pub fn ebuild_visible_at(
    gate: CategoryGate<'_>,
    category: &str,
    package: &str,
    version: &str,
    config: &portage_profile::Config,
) -> bool {
    gate.repo_candidates(category, package)
        .map(|tree| {
            tree.iter()
                .any(|c| c.version == version && is_visible(c, category, package, config))
        })
        .unwrap_or(false)
}

/// Arguments of [`binary_reinstall_warranted`].
pub(crate) struct BinaryReinstallWarrantedArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    pub(crate) binary_build_time: Option<i64>,
    pub(crate) rebuilt_binaries: bool,
    pub(crate) rebuilt_binaries_timestamp: Option<u64>,
    pub(crate) update: bool,
    pub(crate) gate: CategoryGate<'a>,
}

/// Whether a binary at the installed `version` warrants a reinstall:
///   - `--rebuilt-binaries`: any `BUILD_TIME` difference (or a strictly-
///     newer one past `--rebuilt-binaries-timestamp`), ebuild-visibility
///     notwithstanding.
///   - without it (gated on `update`): a binary whose `BUILD_TIME` differs
///     *and* whose ebuild is no longer visible is merged over the
///     installed package.
///
/// Portage: depgraph.py's two `rebuilt_binary` triggers folded into one.
pub(crate) fn binary_reinstall_warranted(args: BinaryReinstallWarrantedArgs<'_>) -> bool {
    let BinaryReinstallWarrantedArgs {
        root,
        config,
        category,
        package,
        version,
        binary_build_time,
        rebuilt_binaries,
        rebuilt_binaries_timestamp,
        update,
        gate,
    } = args;
    if rebuilt_binaries {
        return rebuilt_binary_changed(RebuiltBinaryChangedArgs {
            root,
            binary_build_time,
            category,
            package,
            version,
            rebuilt_binaries_timestamp,
        });
    }
    update
        && !ebuild_visible_at(gate, category, package, version, config)
        && rebuilt_binary_changed(RebuiltBinaryChangedArgs {
            root,
            binary_build_time,
            category,
            package,
            version,
            rebuilt_binaries_timestamp: None,
        })
}

/// A candidate's own `is_valid_flag` domain: its declared `IUSE` unioned
/// with the profile's EAPI 5+ `IUSE_EFFECTIVE` (`config.iuse_effective`).
/// Used only for a USE-dep's `.required`/`(+)`/`(-)` check -- deliberately
/// NOT for `--newuse`'s IUSE-*presence* diff, which must stay strictly
/// declared-IUSE.
/// Portage: pkg.iuse.is_valid_flag.
pub(crate) fn valid_iuse(
    declared: &HashSet<String>,
    config: &portage_profile::Config,
) -> HashSet<String> {
    if config.iuse_effective.is_empty() {
        return declared.clone();
    }
    declared.union(&config.iuse_effective).cloned().collect()
}

/// `candidate`'s current IUSE (fresh from its md5-cache entry) and its
/// effective (computed) USE set. Shared by `reinstall_flags_for_use_change`
/// and `resolve_pretend`'s USE-dep filtering. Returns `None` if the
/// candidate's metadata can't be read at all.
pub(crate) fn candidate_iuse_and_use(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> Option<(HashSet<String>, Rc<HashSet<String>>)> {
    // A binary candidate carries the flags it was *actually built with*
    // over its own recorded `IUSE`, not a profile-recomputed set.
    if candidate.source == CandidateSource::Binary {
        let iuse: HashSet<String> = candidate
            .iuse
            .split_whitespace()
            .map(|tok| tok.trim_start_matches(['+', '-']).to_string())
            .collect();
        // Fresh `Rc`: no shared source exists for the baked set.
        let use_flags = Rc::new(candidate.binary_use.clone().unwrap_or_default());
        return Some((iuse, use_flags));
    }
    let pf = format!("{package}-{}", candidate.version);
    let metadata = repo_aux_metadata(&candidate.repo_location, category, &pf).ok()?;
    // A missing IUSE key means "declares no USE flags at all", not
    // "unreadable" -- unlike a missing md5-cache entry (the `?` above).
    let iuse: HashSet<String> = metadata
        .get("IUSE")
        .map(|s| s.as_str())
        .unwrap_or_default()
        .split_whitespace()
        .map(|tok| tok.trim_start_matches(['+', '-']).to_string())
        .collect();
    let candidate_str = candidate.match_str(category, package);
    let use_flags = effective_use_flags(EffectiveUseFlagsArgs {
        config,
        iuse: metadata.get("IUSE").map(String::as_str).unwrap_or_default(),
        keywords: &candidate.keywords,
        candidate_str: &candidate_str,
        build_id: candidate.build_id.as_deref(),
        category,
        package,
        eapi: &candidate.eapi,
        masked_use: &candidate.masked_use,
        restrict: &candidate.restrict,
        properties: &candidate.properties,
    });
    Some((iuse, use_flags))
}

/// Arguments of [`reinstall_flags_for_use_change`].
pub(crate) struct ReinstallFlagsForUseChangeArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) candidate: &'a Candidate,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) newuse: bool,
}

/// `--newuse`/`--changed-use`: whether `candidate` (a version already
/// installed) needs reinstalling because its currently-effective USE
/// differs from what the vdb recorded at merge time. Returns the sorted
/// list of flags that triggered it, or `None` if nothing did. If both
/// flags are given, `newuse` wins.
/// Portage: depgraph.py, _reinstall_for_flags.
///
/// Both branches share one term -- the enablement change of a flag present
/// in IUSE on both sides -- which alone is the *entire* `--changed-use`
/// formula. `--newuse` adds IUSE presence changes on top, minus the flags the
/// profile forces or masks for this package.
pub(crate) fn reinstall_flags_for_use_change(
    args: ReinstallFlagsForUseChangeArgs<'_>,
) -> Option<Vec<String>> {
    let ReinstallFlagsForUseChangeArgs {
        root,
        category,
        package,
        candidate,
        config,
        newuse,
    } = args;
    let version = &candidate.version;
    let orig_use = read_vdb_flag_set(root, category, package, version, "USE");
    let orig_iuse = read_vdb_flag_set(root, category, package, version, "IUSE");

    let (cur_iuse, cur_use) = candidate_iuse_and_use(candidate, category, package, config)?;

    let orig_enabled: HashSet<String> = orig_iuse.intersection(&orig_use).cloned().collect();
    let cur_enabled: HashSet<String> = cur_iuse.intersection(&cur_use).cloned().collect();
    let mut flags: HashSet<String> = orig_enabled
        .symmetric_difference(&cur_enabled)
        .cloned()
        .collect();

    if newuse && orig_iuse != cur_iuse {
        let forced = forced_or_masked_flags_unfiltered(
            &candidate.keywords,
            &candidate.match_str(category, package),
            candidate.build_id.as_deref(),
            category,
            package,
            config,
        );
        let masked = candidate_masked_use_decision(candidate, category, package, config);
        flags.extend(
            orig_iuse
                .symmetric_difference(&cur_iuse)
                .filter(|flag| !forced.contains(*flag))
                .filter(|flag| !masked.conditional_usemask.contains(*flag))
                .cloned(),
        );
    }

    if flags.is_empty() {
        return None;
    }
    let mut sorted: Vec<String> = flags.into_iter().collect();
    sorted.sort();
    Some(sorted)
}
