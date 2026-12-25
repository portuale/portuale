//! Alternate `--solver=` backend: PubGrub over the same repo facts.
//!
//! Portuale-only (Portage's `emerge` has no `--solver`): [`super::SolverKind`]'s
//! `PubGrub` variant lands here. The backend drives lu-zero's
//! `portage-atom-pubgrub` bridge instead of the
//! backtracking walk -- the same md5-cache facts in, a [`super::GraphResult`]
//! out, so `pretend.rs` never knows which algorithm resolved the graph.
//!
//! Portuale computes all policy (resolved USE, target atoms, installed set) and
//! hands it in; the engines only pick versions. Facts load on demand per
//! `cat/pkg` over a reachability-closure BFS, so cost scales with the request,
//! not the tree.
//!
//! Deliberate v1 cuts (each would be its own slice):
//! - Keyword/license/mask suggestions come from a relaxed re-solve after a
//!   failed strict one; USE flips go through the post-solve
//!   validator.
//! - `slot_conflicts` and `skipped_updates` stay empty (no missed-update
//!   warning for a solvable plan; the route-less-holder note, is filled
//!   from repo facts and is not this cut) and a bridge failure is one `Error::Detail`
//!   line of engine-native text, not a Portage notice. Since S9 the pubgrub
//!   path replays the walk's abort predicates read-only over the solved plan,
//!   so `autounmask_use_changes` and the miss disclosures can fill.
//! - When the solver fails and the default walk fails too, `PubGrubResolver`
//!   returns the walk's own report (partial merge list, notices, exit), since
//!   a solver stops at one failing branch where Portage prints all it walked.
//! - Merge order is the walk's own `topological_merge_order`; engine install
//!   order only seeds positions.
//! - Unparsable dep-string classes feed empty deps; unparsable versions and
//!   top-level blocker atoms are skipped.
//! - Binaries join the pool under `--usepkg` (a built package's
//!   DEPEND/BDEPEND are dropped unless bdeps is on, a binary whose built
//!   `:S/SS=` dep went stale is masked and re-solved, and `--usepkgonly` drops
//!   the ebuild pool); `--deep=N` bounds kept
//!   expansion through a pre-solve BFS allowlist (the engine cannot carry
//!   depth).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::{
    ProactiveRebuildArgs, binpkg_changed_deps_active, parse_dep_atom, proactive_rebuild_wanted,
};

use super::{
    AbortOutcomeArgs, AutounmaskChange, Candidate, Deep, EffectiveUseFlagsArgs, GraphEntry,
    GraphResult, InstalledDepStringArgs, InstalledMetaLayer, InstalledRef, InstalledUseState,
    MaskedDepChainArgs, MaskedDepReport, PlainMissDepReport, PretendOutcome,
    ReinstallFlagsForUseChangeArgs, RenderRequiredUseBlockArgs, RepoConfig, ResolveRequest,
    Resolver as PortualeResolver, TopLevel, UseUnsatCandidatesForAtomArgs, UseUnsatDepReport,
    VisibilityChangesArgs, VisibleWithRelaxArgs, abort_outcome, all_installed_packages,
    autounmask_use_atom_form, effective_use_flags, fill_non_use_change_chains,
    fill_use_change_chains, find_repos, implicit_iuse_set, installed_candidates,
    installed_dep_string, installed_pkg_iuse_and_use, installed_pkg_repo, is_visible,
    live_metadata_for_installed, masked_candidates_for_atom, masked_dep_chain, pkg_use_display_for,
    read_vdb_flag_set, read_vdb_slot, read_vdb_string, reinstall_flags_for_use_change,
    render_required_use_block, repo_aux_metadata, required_use_dep_chain, split_slot,
    suggested_parent_use_candidate, suggested_use_flip, use_unsat_candidates_for_atom,
    visibility_changes, visible_with_relax,
};
use crate::{
    BinaryBuild, BinaryIndex, CandidateSource, CategoryGate, CollectBinaryCandidatesArgs,
    ReadBinaryMetadataAnyInstanceArgs, build_local_binpkg_index, collect_binary_candidates,
    installed_refs, read_binary_metadata_any_instance,
};

// --- Lazy fact loading -----------------------------------------------------

/// One repo version with everything a bridge needs except resolved USE
/// (computed on demand by [`LazyRepo::use_of`]).
#[derive(Clone)]
struct LoadedVersion {
    category: String,
    package: String,
    version: String,
    slot: String,
    sub_slot: String,
    repo_name: String,
    iuse: String,
    keywords: Vec<String>,
    /// Raw `REQUIRED_USE` for the post-solve abort validator (the engine
    /// never sees it: `version_row` keeps passing `None`).
    required_use: String,
    /// DEPEND, RDEPEND, BDEPEND, PDEPEND, IDEPEND in that order.
    deps: [Vec<portage_solver::DepEntry>; 5],
    /// The raw md5-cache strings the trees parsed from, for merge-order edge
    /// building over the exact walk-path helper.
    raw_deps: [String; 5],
    /// `Some` for a binary package (`--usepkg`): the build-time facts that
    /// replace what an ebuild computes. `None` for an ebuild or an installed-only record.
    binary: Option<BinaryFacts>,
    /// Raw `SRC_URI` and the repo directory it was read from, for the row's
    /// download size (empty for a binary or an installed-only record).
    src_uri: String,
    repo_location: PathBuf,
    /// Raw `RESTRICT` (empty for a binary or an installed-only record).
    restrict: String,
    /// Raw `EAPI` (gates `MASKED_USE`).
    eapi: String,
    /// Raw `MASKED_USE` metadata (empty for installed-only records).
    masked_use: String,
}

/// What a binary candidate carries that an ebuild computes: the USE it was
/// built with (not recomputed), where it lives, and which build it is.
#[derive(Clone)]
struct BinaryFacts {
    use_set: HashSet<String>,
    remote: bool,
    build_id: Option<String>,
    build_time: Option<i64>,
    /// `SIZE` from the `Packages` index (the download size of a remote binary).
    size: Option<u64>,
}

/// The `--usepkg` request options the binary pool needs, with the local index.
#[derive(Clone)]
struct BinPool {
    index: std::sync::Arc<BinaryIndex>,
    usepkg: bool,
    usepkgonly: bool,
    getbinpkg: bool,
    respect_use: bool,
    respect_user_patches: bool,
    newuse: bool,
    changed_use: bool,
    with_bdeps: bool,
    exclude: Vec<String>,
    include: Vec<String>,
    /// `cat/pkg-ver` of binaries a solve found stale: not offered, so the
    /// ebuild of that version is.
    masked: HashSet<String>,
}

impl LoadedVersion {
    /// `category/package-version` spelling (the plan/map join key).
    fn cpv(&self) -> String {
        format!("{}/{}-{}", self.category, self.package, self.version)
    }
}

/// Every CPN referenced by parsed dep trees (both conditional branches): the
/// over-approximating closure edge.
fn referenced_cpns(entries: &[portage_solver::DepEntry], out: &mut Vec<String>) {
    for entry in entries {
        match entry {
            portage_solver::DepEntry::Atom(dep) => out.push(format!("{}", dep.cpn)),
            portage_solver::DepEntry::UseConditional { children, .. } => {
                referenced_cpns(children, out);
            }
            portage_solver::DepEntry::AllOf(children)
            | portage_solver::DepEntry::AnyOf(children)
            | portage_solver::DepEntry::ExactlyOneOf(children)
            | portage_solver::DepEntry::AtMostOneOf(children) => {
                referenced_cpns(children, out);
            }
        }
    }
}

/// Whether `cat/pkg` names a repo directory: the closure admits only resolvable
/// names, so a dropped dependency stays genuinely absent downstream.
fn cp_exists(repos: &[RepoConfig], categories: &BTreeSet<String>, cp: &str) -> bool {
    let Some((category, package)) = cp.split_once('/') else {
        return false;
    };
    if !categories.contains(category) {
        return false;
    }
    repos
        .iter()
        .any(|repo| repo.location.join(category).join(package).is_dir())
}

/// Which visibility checks the candidate pool relaxes: one autounmask level
/// (`--autounmask*`), `(licence, keywords, masks)`. The default is the strict
/// pool of [`is_visible`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Relax {
    license: bool,
    keywords: bool,
    masks: bool,
}

/// What a pool build is told besides the request: the autounmask level and the
/// binaries a previous solve found stale (their ebuilds stay offered instead).
#[derive(Clone, Default)]
struct PoolOpts {
    relax: Relax,
    masked_binaries: HashSet<String>,
    /// Installed cpvs a holder pass schedules as rebuilds so they follow
    /// an upgrade.
    extra_rebuild: HashSet<String>,
    /// Extra root atoms of the same pass: `=cat/pkg-ver` to move a holder to the
    /// version that follows the upgrade, or the provider's installed version to
    /// withhold the upgrade a holder cannot follow.
    extra_atoms: Vec<String>,
}

impl Relax {
    fn any(self) -> bool {
        self.license || self.keywords || self.masks
    }
}

/// Repo facts loaded on demand per `cat/pkg` and memoized, over a reachability
/// closure BFS-seeded from the target + installed CPNs.
///
/// The closure follows both conditional branches USE-unevaluated, so it is a
/// superset of whatever the solver can reach; `effective_use_flags` runs only
/// for versions the solver actually queries.
#[derive(Clone)]
struct LazyRepo {
    repos: Vec<RepoConfig>,
    config: portage_profile::Config,
    root: std::path::PathBuf,
    dynamic_deps: bool,
    ignore_built_slot_operator_deps: bool,
    /// Portage's `settings.categories` for this resolve, shared with the
    /// default walk when the request carries the run's set (built once in
    /// [`LazyRepo::build_relaxed`]): every ebuild lookup below gates on it, like
    /// the default walk's [`CategoryGate`](crate::CategoryGate).
    categories: std::rc::Rc<super::Categories>,
    /// The config root the unlisted-category `!!!` line's path renders from.
    config_root: std::path::PathBuf,
    /// The closure: every CPN the solver may see (`all_packages`).
    closure: HashSet<String>,
    /// The expanded cone inside it: seeds plus everything reached by expanding
    /// dep trees (shallow installed loads excluded). What Portage could have
    /// traversed to (USE-unevaluated superset); read by the G7 blocker
    /// parent test, never by either engine.
    expanded: HashSet<String>,
    loaded: RefCell<HashMap<String, Vec<LoadedVersion>>>,
    uses: RefCell<HashMap<String, HashSet<String>>>,
    /// Per-run memo for the installed-deps reader below.
    installed_dep_memo: RefCell<crate::MetaMemo>,
    /// The autounmask level the pool is relaxed to (strict unless a retry set it).
    relax: Relax,
    /// The binary pool, when `--usepkg`/`--usepkgonly` asks for one.
    bin: Option<BinPool>,
    /// Whether ebuilds are offered: false under `--usepkgonly` or the explicit
    /// `=n` spelling that drops the ebuild db.
    ebuilds: bool,
}

impl LazyRepo {
    /// Build the closure from `seeds` (target CPNs, fully expanded) and `shallow`
    /// (installed CPNs: loaded but not expanded): BFS over parsed dep trees,
    /// over the pool relaxed to `opts.relax` (the closure follows the relaxed
    /// versions' deps too, so it is rebuilt per level).
    ///
    /// The expanding seeds queue above the shallow installed entries, so
    /// `Vec::pop` drains the whole target cone before any installed CPN loads
    /// shallow.
    fn build_relaxed(
        req: &ResolveRequest,
        repos: Vec<RepoConfig>,
        (seeds, shallow): (&[String], &[String]),
        opts: &PoolOpts,
    ) -> Result<Self, super::Error> {
        let relax = opts.relax;
        let categories = req
            .categories
            .clone()
            .unwrap_or_else(|| std::rc::Rc::new(super::Categories::load(&repos, &req.config_root)));
        let mut repo = Self {
            repos,
            config: req.config.clone(),
            root: req.root.clone(),
            dynamic_deps: req.dynamic_deps,
            ignore_built_slot_operator_deps: req.ignore_built_slot_operator_deps,
            categories,
            config_root: req.config_root.clone(),
            closure: HashSet::new(),
            expanded: HashSet::new(),
            loaded: RefCell::new(HashMap::new()),
            uses: RefCell::new(HashMap::new()),
            installed_dep_memo: RefCell::new(HashMap::new()),
            relax,
            ebuilds: !req.usepkgonly,
            bin: (req.usepkg || req.usepkgonly).then(|| BinPool {
                index: build_local_binpkg_index(&req.config),
                usepkg: req.usepkg,
                usepkgonly: req.usepkgonly,
                getbinpkg: req.getbinpkg,
                respect_use: req.binpkg_respect_use,
                respect_user_patches: req.binpkg_respect_user_patches,
                newuse: req.newuse,
                changed_use: req.changed_use,
                with_bdeps: req.with_bdeps,
                exclude: req.usepkg_exclude.clone(),
                include: req.usepkg_include.clone(),
                masked: opts.masked_binaries.clone(),
            }),
        };
        // Under deep, an installed cpv's own vdb deps decide what it reaches
        // (#34 S3) -- including versions gone from the repo -- so installed
        // CPNs expand from the vdb here.
        let vdb_expand = !matches!(req.deep, Deep::NotRequested) || req.empty;
        // `(cp, expand)`: targets expand, installed only load. Seeds queue last,
        // so LIFO `pop` expands the target cone first: a CPN that is both a seed
        // and installed expands instead of loading shallow.
        let mut queue: Vec<(String, bool)> = shallow
            .iter()
            .map(|cp| (cp.clone(), false))
            .chain(seeds.iter().map(|cp| (cp.clone(), true)))
            .collect();
        while let Some((cp, expand)) = queue.pop() {
            if !repo.closure.insert(cp.clone()) {
                continue;
            }
            if expand {
                repo.expanded.insert(cp.clone());
            }
            pg_trace(
                &mut std::io::stderr(),
                format_args!(
                    "pg-closure {cp} {}",
                    if expand { "expanded" } else { "shallow" }
                ),
            );
            if !expand {
                repo.load_versions(&cp)?;
                if vdb_expand && let Some((category, package)) = cp.split_once('/') {
                    // The vdb (not the repo md5-cache) says what an installed
                    // cpv reaches under deep; referenced CPNs expand like
                    // seed-referenced ones so unslotted deps on them resolve.
                    for (version, _, _) in installed_candidates(&req.root, category, package) {
                        for text in &repo.installed_dep_strings(category, package, &version) {
                            let Ok(parsed) = portage_solver::DepEntry::parse(text) else {
                                continue;
                            };
                            let mut refs = Vec::new();
                            referenced_cpns(&parsed, &mut refs);
                            for dep_cp in refs {
                                if !repo.closure.contains(&dep_cp)
                                    && cp_exists(&repo.repos, &repo.categories.set, &dep_cp)
                                {
                                    queue.push((dep_cp, true));
                                }
                            }
                        }
                    }
                }
                continue;
            }
            let versions = repo.load_versions(&cp)?;
            let mut refs = Vec::new();
            for version in &versions {
                for class in &version.deps {
                    referenced_cpns(class, &mut refs);
                }
            }
            for dep_cp in refs {
                if !repo.closure.contains(&dep_cp)
                    && cp_exists(&repo.repos, &repo.categories.set, &dep_cp)
                {
                    queue.push((dep_cp, true));
                }
            }
        }
        Ok(repo)
    }

    /// Read + parse every version of one `cat/pkg` (no USE), memoized.
    fn gate(&self) -> CategoryGate<'_> {
        CategoryGate::new(&self.repos, &self.categories, &self.config_root)
    }

    /// Read + parse every version of one `cat/pkg` (no USE), memoized.
    fn load_versions(&self, cp: &str) -> Result<Vec<LoadedVersion>, super::Error> {
        if let Some(cached) = self.loaded.borrow().get(cp) {
            return Ok(cached.clone());
        }
        let mut versions = Vec::new();
        if let Some((category, package)) = cp.split_once('/') {
            // `--usepkgonly` (or an explicit `=n`) drops the ebuild db: only binaries
            // (below) and installed records are offered.
            // Portage: depgraph.py, dbs construction
            let candidates = if self.ebuilds {
                self.gate().repo_candidates(category, package)?
            } else {
                Default::default()
            };
            for candidate in candidates.iter() {
                // Same visibility-filtered pool as the walk: invisible versions are
                // never offered to either engine.
                if !is_visible(candidate, category, package, &self.config)
                    && !(self.relax.any()
                        && visible_with_relax(VisibleWithRelaxArgs {
                            candidate,
                            category,
                            package,
                            config: &self.config,
                            relax_license: self.relax.license,
                            relax_keywords: self.relax.keywords,
                            relax_masks: self.relax.masks,
                        }))
                {
                    continue;
                }
                let pf = format!("{package}-{}", candidate.version);
                let Ok(metadata) = repo_aux_metadata(&candidate.repo_location, category, &pf)
                else {
                    continue;
                };
                // Skip versions outside `portage_atom`'s version grammar.
                if portage_solver::Cpv::parse(&format!("{cp}-{}", candidate.version)).is_err() {
                    continue;
                }
                let mut deps: [Vec<portage_solver::DepEntry>; 5] = Default::default();
                let mut raw_deps: [String; 5] = Default::default();
                for (i, key) in ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"]
                    .iter()
                    .enumerate()
                {
                    if let Some(text) = metadata.get(*key) {
                        raw_deps[i] = text.clone();
                        if let Ok(parsed) = portage_solver::DepEntry::parse(text) {
                            deps[i] = parsed;
                        }
                    }
                }
                versions.push(LoadedVersion {
                    category: category.to_string(),
                    package: package.to_string(),
                    version: candidate.version.clone(),
                    slot: candidate.slot.clone(),
                    sub_slot: candidate.sub_slot.clone(),
                    repo_name: candidate.repo_name.clone(),
                    iuse: metadata.get("IUSE").cloned().unwrap_or_default(),
                    keywords: candidate.keywords.clone(),
                    required_use: metadata.get("REQUIRED_USE").cloned().unwrap_or_default(),
                    deps,
                    raw_deps,
                    binary: None,
                    src_uri: metadata.get("SRC_URI").cloned().unwrap_or_default(),
                    repo_location: candidate.repo_location.clone(),
                    restrict: candidate.restrict.clone(),
                    eapi: metadata.get("EAPI").cloned().unwrap_or_default(),
                    masked_use: metadata.get("MASKED_USE").cloned().unwrap_or_default(),
                });
            }
        }
        if let Some(pool) = &self.bin
            && let Some((category, package)) = cp.split_once('/')
        {
            self.add_binary_versions(pool, cp, (category, package), &mut versions)?;
        }
        self.loaded
            .borrow_mut()
            .insert(cp.to_string(), versions.clone());
        Ok(versions)
    }

    /// Offer the binaries the walk would (`collect_binary_candidates`: the same
    /// respect-USE, user-patches, changed-deps, ebuild-visibility, exclude/include
    /// filters), each replacing the ebuild record of its version: with `--usepkg`
    /// the binary wins the same-version tie.
    // Portage: depgraph.py, _iter_match_pkgs (binary before ebuild)
    fn add_binary_versions(
        &self,
        pool: &BinPool,
        cp: &str,
        (category, package): (&str, &str),
        versions: &mut Vec<LoadedVersion>,
    ) -> Result<(), super::Error> {
        let Some(atom) = parse_dep_atom(cp, "solver_bridge_binary_pool") else {
            return Ok(());
        };
        let mut candidates: Vec<crate::Candidate> = if self.ebuilds {
            self.gate().repo_candidates(category, package)?.to_vec()
        } else {
            Vec::new()
        };
        collect_binary_candidates(CollectBinaryCandidatesArgs {
            usepkg: pool.usepkg,
            usepkgonly: pool.usepkgonly,
            local_binpkg: &pool.index,
            atom: &atom,
            getbinpkg: pool.getbinpkg,
            config: &self.config,
            root: &self.root,
            binpkg_respect_use: pool.respect_use,
            binpkg_respect_user_patches: pool.respect_user_patches,
            newuse: pool.newuse,
            changed_use: pool.changed_use,
            candidates: &mut candidates,
            with_bdeps: pool.with_bdeps,
            atom_str: cp,
            extra_constraints: &[],
            usepkg_exclude: &pool.exclude,
            usepkg_include: &pool.include,
            gate: self.gate(),
        });
        for candidate in candidates
            .iter()
            .filter(|c| c.source == CandidateSource::Binary)
        {
            if !is_visible(candidate, category, package, &self.config)
                || portage_solver::Cpv::parse(&format!("{cp}-{}", candidate.version)).is_err()
                || pool.masked.contains(&format!("{cp}-{}", candidate.version))
            {
                continue;
            }
            let Some(metadata) =
                read_binary_metadata_any_instance(ReadBinaryMetadataAnyInstanceArgs {
                    config: &self.config,
                    root: &self.root,
                    local: &pool.index,
                    category,
                    package,
                    version: &candidate.version,
                    build: BinaryBuild::of(candidate),
                })
            else {
                continue;
            };
            let mut deps: [Vec<portage_solver::DepEntry>; 5] = Default::default();
            let mut raw_deps: [String; 5] = Default::default();
            for (i, key) in ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"]
                .iter()
                .enumerate()
            {
                if let Some(text) = metadata.get(*key) {
                    raw_deps[i] = text.clone();
                    if let Ok(parsed) = portage_solver::DepEntry::parse(text) {
                        deps[i] = parsed;
                    }
                }
            }
            // A built package's build-time deps are never traversed unless bdeps is
            // on (`--usepkg` turns the `auto` default off): its DEPEND/BDEPEND are
            // blanked before anything reads them, blockers and merge-order edges
            // included.
            // Portage: depgraph.py, _add_pkg_deps (built and not bdeps)
            if !pool.with_bdeps {
                for class in [0, 2] {
                    deps[class].clear();
                    raw_deps[class].clear();
                }
            }
            // The binary replaces the ebuild of the same version; two builds of one
            // version keep the first (the newest, as the walk's dedup orders them).
            if versions
                .iter()
                .any(|v| v.version == candidate.version && v.binary.is_some())
            {
                continue;
            }
            versions.retain(|v| v.version != candidate.version);
            versions.push(LoadedVersion {
                category: category.to_string(),
                package: package.to_string(),
                version: candidate.version.clone(),
                slot: candidate.slot.clone(),
                sub_slot: candidate.sub_slot.clone(),
                repo_name: candidate.repo_name.clone(),
                iuse: metadata.get("IUSE").cloned().unwrap_or_default(),
                keywords: candidate.keywords.clone(),
                required_use: metadata.get("REQUIRED_USE").cloned().unwrap_or_default(),
                deps,
                raw_deps,
                binary: Some(BinaryFacts {
                    use_set: candidate.binary_use.clone().unwrap_or_default(),
                    remote: candidate.remote,
                    build_id: candidate.build_id.clone(),
                    build_time: candidate.build_time,
                    size: metadata.get("SIZE").and_then(|s| s.parse().ok()),
                }),
                src_uri: String::new(),
                repo_location: PathBuf::new(),
                restrict: String::new(),
                eapi: metadata.get("EAPI").cloned().unwrap_or_default(),
                masked_use: metadata.get("MASKED_USE").cloned().unwrap_or_default(),
            });
        }
        Ok(())
    }

    /// One memoized record by `cat/pkg-version`.
    fn record(&self, cp: &str, version: &str) -> Option<LoadedVersion> {
        let versions = self.load_versions(cp).ok()?;
        versions.into_iter().find(|v| v.version == version)
    }

    /// One installed package's five dep strings through the default resolver's
    /// own dynamic-deps reader (live repo metadata for the recorded repo plus
    /// the vdb's own built `:=` atoms, moves applied), in
    /// DEPEND/RDEPEND/BDEPEND/PDEPEND/IDEPEND order.
    /// Portage: FakeVartree.py, _apply_dynamic_deps.
    fn installed_dep_strings(&self, category: &str, package: &str, version: &str) -> [String; 5] {
        let live = live_metadata_for_installed(&self.repos, &self.root, category, package, version);
        let mut memo = self.installed_dep_memo.borrow_mut();
        let mut one = |key: &str| {
            installed_dep_string(InstalledDepStringArgs {
                root: &self.root,
                dynamic_deps: self.dynamic_deps,
                ignore_built_slot_operator_deps: self.ignore_built_slot_operator_deps,
                category,
                package,
                version,
                live: live.as_deref(),
                key,
                layer: InstalledMetaLayer::Effective,
                memo: &mut memo,
            })
        };
        [
            one("DEPEND"),
            one("RDEPEND"),
            one("BDEPEND"),
            one("PDEPEND"),
            one("IDEPEND"),
        ]
    }

    /// The parsed form of [`LazyRepo::installed_dep_strings`]: unparsable
    /// classes stay empty, like the repo path in [`LazyRepo::load_versions`].
    fn installed_parsed_deps(
        &self,
        category: &str,
        package: &str,
        version: &str,
    ) -> [Vec<portage_solver::DepEntry>; 5] {
        let mut deps: [Vec<portage_solver::DepEntry>; 5] = Default::default();
        for (slot, text) in deps
            .iter_mut()
            .zip(self.installed_dep_strings(category, package, version))
        {
            if let Ok(parsed) = portage_solver::DepEntry::parse(&text) {
                *slot = parsed;
            }
        }
        deps
    }

    /// An installed version absent from the repo as a record with its vdb deps
    /// (moves applied), so the engine sees Portage's vdb expansion instead of
    /// the crate's empty-deps stub. `None` for a missing vdb entry or an
    /// unparsable version. The vdb carries no keywords; the slot splits the
    /// same way as every other installed-metadata reader.
    /// Portage: FakeVartree.py, _aux_get_wrapper; resolve/installed_meta.rs:126-130.
    fn installed_record(
        &self,
        category: &str,
        package: &str,
        version: &str,
    ) -> Option<LoadedVersion> {
        if read_vdb_string(&self.root, category, package, version, "CATEGORY").is_empty() {
            return None;
        }
        if portage_solver::Cpv::parse(&format!("{category}/{package}-{version}")).is_err() {
            return None;
        }
        let (slot, sub_slot) = split_slot(&read_vdb_string(
            &self.root, category, package, version, "SLOT",
        ));
        let raw_deps = self.installed_dep_strings(category, package, version);
        let mut deps: [Vec<portage_solver::DepEntry>; 5] = Default::default();
        for (slot, text) in deps.iter_mut().zip(raw_deps.iter()) {
            if let Ok(parsed) = portage_solver::DepEntry::parse(text) {
                *slot = parsed;
            }
        }
        Some(LoadedVersion {
            category: category.to_string(),
            package: package.to_string(),
            version: version.to_string(),
            slot,
            sub_slot,
            repo_name: read_vdb_string(&self.root, category, package, version, "repository"),
            iuse: read_vdb_string(&self.root, category, package, version, "IUSE"),
            required_use: read_vdb_string(&self.root, category, package, version, "REQUIRED_USE"),
            keywords: Vec::new(),
            deps,
            raw_deps,
            binary: None,
            src_uri: String::new(),
            repo_location: PathBuf::new(),
            restrict: String::new(),
            eapi: read_vdb_string(&self.root, category, package, version, "EAPI"),
            masked_use: String::new(),
        })
    }

    /// Resolved USE for one loaded version, memoized per cpv.
    fn use_of(&self, version: &LoadedVersion) -> HashSet<String> {
        // A binary keeps the USE it was built with.
        if let Some(binary) = &version.binary {
            return binary.use_set.clone();
        }
        let cpv = version.cpv();
        if let Some(cached) = self.uses.borrow().get(&cpv) {
            return cached.clone();
        }
        let candidate_str = format!("{cpv}::{}", version.repo_name);
        let use_set = effective_use_flags(EffectiveUseFlagsArgs {
            config: &self.config,
            iuse: &version.iuse,
            keywords: &version.keywords,
            candidate_str: &candidate_str,
            build_id: None,
            category: &version.category,
            package: &version.package,
            eapi: &version.eapi,
            masked_use: &version.masked_use,
        });
        // One clone per miss; the memo keeps its own copy.
        self.uses.borrow_mut().insert(cpv, use_set.as_ref().clone());
        use_set.as_ref().clone()
    }

    /// The closure as parsed CPNs (unparsable names dropped).
    fn closure_cpns(&self) -> Vec<portage_solver::Cpn> {
        let mut out: Vec<portage_solver::Cpn> = self
            .closure
            .iter()
            .filter_map(|cp| portage_solver::Cpn::parse(cp).ok())
            .collect();
        out.sort_by(|a, b| format!("{a}").cmp(&format!("{b}")));
        out
    }

    /// Whether `category/package` was reached by expanding dep trees (not a
    /// shallow installed load): the G7 blocker parent test's traversal model.
    fn expanded_contains(&self, category: &str, package: &str) -> bool {
        self.expanded.contains(&format!("{category}/{package}"))
    }
}

/// Target + installed CPN seeds: target atoms' CPNs expand fully (blockers
/// excluded: an unmerge action, not a merge target); installed CPNs load
/// shallowly for favored-version registration and upgrade comparison.
fn closure_seeds(req: &ResolveRequest) -> Result<(Vec<String>, Vec<String>), String> {
    let mut seeds = Vec::new();
    for atom in &req.atoms {
        let dep = portage_solver::Dep::parse(atom)
            .map_err(|e| format!("invalid atom {atom:?}: {e:?}"))?;
        if dep.blocker.is_none() {
            seeds.push(format!("{}", dep.cpn));
        }
    }
    let mut shallow = Vec::new();
    for inst in all_installed_packages(&req.root).iter() {
        shallow.push(format!("{}/{}", inst.category, inst.package));
    }
    seeds.sort();
    seeds.dedup();
    shallow.sort();
    shallow.dedup();
    Ok((seeds, shallow))
}

/// Intern a flag/slot/repo name in the bridges' shared interner.
fn interned(
    value: &str,
) -> portage_solver::interner::Interned<portage_solver::interner::DefaultInterner> {
    portage_solver::interner::Interned::intern(value)
}

/// Split an `IUSE` string into flag names, stripping `+`/`-` default markers.
fn parse_iuse(iuse: &str) -> Vec<String> {
    let mut out: Vec<String> = iuse
        .split_whitespace()
        .map(|token| {
            token
                .strip_prefix('+')
                .or_else(|| token.strip_prefix('-'))
                .unwrap_or(token)
                .to_string()
        })
        .filter(|flag| !flag.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// One `(Cpv, PackageVersions)` row for a record whose dep classes are already
/// chosen (repo md5-cache or the vdb reader): slot/sub-slot, repo, IUSE with
/// defaults, and the five classes in DEPEND/RDEPEND/BDEPEND/PDEPEND/IDEPEND
/// order. `None` for an unparsable cpv.
fn version_row(
    record: &LoadedVersion,
    deps: [Vec<portage_solver::DepEntry>; 5],
) -> Option<(portage_solver::Cpv, portage_atom_pubgrub::PackageVersions)> {
    use portage_atom_pubgrub::{IUseDefault, PackageDeps, PackageVersions};
    let cpv = portage_solver::Cpv::parse(&record.cpv()).ok()?;
    let slot = if record.slot.is_empty() {
        None
    } else {
        Some(interned(&record.slot))
    };
    let subslot = if record.sub_slot.is_empty() || record.sub_slot == record.slot {
        None
    } else {
        Some(interned(&record.sub_slot))
    };
    let iuse: Vec<_> = parse_iuse(&record.iuse)
        .into_iter()
        .map(|flag| interned(&flag))
        .collect();
    let mut iuse_defaults = HashMap::new();
    for token in record.iuse.split_whitespace() {
        if let Some(flag) = token.strip_prefix('+') {
            iuse_defaults.insert(interned(flag), IUseDefault::Enabled);
        } else if let Some(flag) = token.strip_prefix('-') {
            iuse_defaults.insert(interned(flag), IUseDefault::Disabled);
        }
    }
    let [d0, d1, d2, d3, d4] = deps;
    Some((
        cpv,
        PackageVersions {
            slot,
            subslot,
            repo: Some(interned(&record.repo_name)),
            iuse,
            iuse_defaults,
            deps: PackageDeps::new(d0, d1, d2, d3, d4),
            required_use: None,
            // PMS table 8.6: an `||` / `^^` emptied by USE stripping still
            // matches under EAPI 0-6 and does not from EAPI 7. This bridge
            // does not carry the record's EAPI, so it keeps the vacuous-true
            // shape the 0.8 crate had.
            empty_any_of_matches: true,
            // The bridge only ever offers candidates that already passed the
            // caller's keyword/mask/licence filters, so no row is a widened
            // (`--autounmask`) supply and none is a live ebuild.
            needs_unmask: false,
            live: false,
        },
    ))
}
/// `versions_for`'s work, from the run's point of view: one `dep` per
/// dependency entry in the five classes of a row it hands the engine.
fn count_version_deps(
    progress: Option<&portage_util::ProgressCounters>,
    versions: &portage_atom_pubgrub::PackageVersions,
) {
    let Some(progress) = progress else {
        return;
    };
    let deps = &versions.deps;
    let entries = deps.depend.len()
        + deps.rdepend.len()
        + deps.bdepend.len()
        + deps.pdepend.len()
        + deps.idepend.len();
    for _ in 0..entries {
        progress.bump_deps();
    }
}

/// `(category, package, slot) -> installed versions`, plus the
/// `(category, package)` occupancy check behind `new_slot`.
struct InstalledView {
    by_slot: HashMap<(String, String, String), Vec<String>>,
    occupied: HashSet<(String, String)>,
}

impl InstalledView {
    fn of(req: &ResolveRequest) -> Self {
        let mut by_slot: HashMap<(String, String, String), Vec<String>> = HashMap::new();
        let mut occupied = HashSet::new();
        for inst in all_installed_packages(&req.root).iter() {
            by_slot
                .entry((
                    inst.category.clone(),
                    inst.package.clone(),
                    inst.slot.clone(),
                ))
                .or_default()
                .push(inst.version.clone());
            occupied.insert((inst.category.clone(), inst.package.clone()));
        }
        Self { by_slot, occupied }
    }
}

/// Newest installed version in a slot by `vercmp` ordering.
fn newest_installed(versions: &[String]) -> &str {
    let mut best = &versions[0];
    for candidate in &versions[1..] {
        match portage_versions::vercmp(candidate, best) {
            Some(ordering) if ordering > 0 => best = candidate,
            // Uncomparable versions keep the first (stable, deterministic).
            _ => {}
        }
    }
    best
}

/// Shared `Plan -> GraphResult` mapping: ordered selections plus parent edges
/// become entries with walk-derived `deps`, re-sorted through the walk's own
/// merge order.
///
/// `kept` is the pubgrub bridge's kept/rebuild set: a same-slot same-version pick
/// in `kept.rebuild` is a `Reinstall` (Portage's bare, reasonless `[ebuild R]`);
/// `None` skips the reinstall scan and the output does not move.
// Six inputs ride an explicit allow instead of a one-use args struct.
#[allow(clippy::too_many_arguments)]
fn graph_result_from_order(
    req: &ResolveRequest,
    repos: &[RepoConfig],
    repo: &LazyRepo,
    order: &[(String, String)],
    parents: &HashMap<String, Vec<(String, String)>>,
    kept: Option<&KeptInstalled>,
) -> GraphResult {
    let installed = InstalledView::of(req);
    let mut entries = Vec::new();
    let mut pending_blockers: Vec<super::PendingBlocker> = Vec::new();
    let mut seen_blockers: HashSet<(String, String, String)> = HashSet::new();
    for (cp, version) in order {
        let Some(entry) = bridge_entry_for(
            cp,
            version,
            repo,
            &installed,
            kept,
            req,
            parents,
            &mut pending_blockers,
            &mut seen_blockers,
        ) else {
            continue;
        };
        entries.push(entry);
    }
    let orphan_blockers =
        file_bridge_blocker_conflicts(req, repo, &mut entries, kept, &pending_blockers);
    let super::SlotOperatorRebuilds {
        entries: slot_op_rebuilds,
        abi_rebuilds,
        refused: stale_pin_refusals,
    } = bridge_slot_operator_rebuilds(req, &entries, repo, parents);
    entries.extend(slot_op_rebuilds);
    // The rebuild rows the slot-operator pass adds have no solver record: read
    // the same dependency data for them, so `--json` is whole for every
    // merge-bound row.
    for entry in entries.iter_mut().filter(|e| e.dep_input.is_none()) {
        let Some(version) = super::merge_bound_version(&entry.outcome) else {
            continue;
        };
        let cp = format!("{}/{}", entry.category, entry.package);
        if let Some(record) = repo.record(&cp, version) {
            entry.dep_input = Some(bridge_dep_input(&record, &repo.use_of(&record)));
        }
    }
    // Same merge-order sort the walk applies: engine order only seeds positions.
    let (entries, _) = super::topological_merge_order(super::TopologicalMergeOrderArgs {
        entries,
        top_level_atoms: &req.atoms,
        config: &req.config,
        root: &req.root,
        implicit_system_deps: req.implicit_system_deps,
        repos,
        dynamic_deps: req.dynamic_deps,
        // No backtrack restart runs here, so no cycle map to demote by.
        circular: &HashMap::new(),
    });
    let mut entries = entries;
    complete_required_by(&mut entries, &req.root);
    let (circular_deps, large_cycle_count, report_cycles, cycle_display) =
        bridge_circular_display(req, &entries);

    GraphResult {
        entries,
        // No `Backtracker` loop: no restarts, and `--backtrack` is not consumed.
        backtrack_restarts: 0,
        backtrack_max: req.backtrack_max,
        // No restart runs, so no cycle map is ever recorded.
        circular_dependency: HashMap::new(),
        // Always `Complete`: an engine plan cannot abort the way the walk can.
        outcome: super::ResolveOutcome::Complete,
        slot_conflicts: Vec::new(),
        slot_conflict_solutions: super::SlotConflictSolutions::default(),
        skipped_updates: Vec::new(),
        // No backtrack loop: no trial masks, nothing for either notice.
        skipped_missing_deps: Vec::new(),
        skipped_missing_dep_full: Vec::new(),
        held_back_use: Vec::new(),
        held_back_no_route: Vec::new(),
        pin_holds: Vec::new(),
        blocked_orphans: Vec::new(),
        removal_owners: Vec::new(),
        stale_pin_refusals,
        orphan_blockers,
        changed_deps_report: Vec::new(),
        installed_masked: Vec::new(),
        ignored_runtime_deps: Vec::new(),
        backtrack_restart_causes: None,
        circular_dependency_skips: Vec::new(),
        ignored_user_patch_binaries: Vec::new(),
        buildpkgonly_deps_unsatisfied: false,
        prune_unresolved: false,
        pprovided_atoms: Vec::new(),
        // Never drops a set member (tests resolve explicit atoms).
        missing_args: Vec::new(),
        autounmask_keyword_changes: Vec::new(),
        autounmask_use_changes: Vec::new(),
        autounmask_license_changes: Vec::new(),
        autounmask_mask_changes: Vec::new(),
        // No relaxation loop ran, so no early-termination gate can hinge on flips.
        autounmask_no_clean_tail: false,
        settled_with_backtracking: false,
        slot_conflict_backtracking: false,
        settled_masks: crate::SettledMasks::default(),
        abi_rebuilds,
        // No restart runs, so no rebuild-if reinstall is ever recorded.
        rebuild_if_reinstalls: Vec::new(),
        slot_operator_replaced: Vec::new(),
        circular_deps,
        large_cycle_count,
        report_cycles,
        cycle_display,
        // A solved plan admits no divergence and ran no relaxation loop.
        masked_deps: Vec::new(),
        // No BFS walk: no `[use]`-unsatisfied disclosure.
        use_unsat_deps: Vec::new(),
        // No BFS walk: no plain-miss disclosure.
        plain_miss_deps: Vec::new(),
        fail_fast_unreached: Vec::new(),
        // No probe walk runs here, and the outcome is always `Complete`.
        virtual_cycle: Vec::new(),
        cycle_break_hints: Vec::new(),
        autounmask_cycle_break_hints: Vec::new(),
    }
}

/// `(flag, enabled)` USE flips.
type UseFlips = Vec<(String, bool)>;

/// An installed cpv a planned parent reinstalls: the changed flags and the
/// `--autounmask-use` flips it is planned with.
type ParentUseReinstall = (String, Vec<String>, UseFlips);

/// A dependency a parent flip rescued: `(child cp, owner, atom, suggestion)`.
type RescuedDep = (
    (String, String),
    (String, String),
    String,
    super::ParentUseSuggestion,
);

/// `(flag, enabled)` flips applied to a USE set.
fn apply_use_flips(use_set: &mut HashSet<String>, flips: &[(String, bool)]) {
    for (flag, enabled) in flips {
        if *enabled {
            use_set.insert(flag.clone());
        } else {
            use_set.remove(flag);
        }
    }
}

/// Adds every real dependent to `required_by`: the solver names one requirer per
/// package, while `--tree` nests a row under any entry whose dependencies resolve
/// to it. Both read the same edges (`resolved_dep_targets`), so the list and the
/// tree cannot disagree.
fn complete_required_by(entries: &mut [GraphEntry], root: &Path) {
    let targets = super::resolved_dep_targets(entries, root, &HashMap::new());
    let mut owners: Vec<(usize, (String, String))> = Vec::new();
    for (parent, children) in targets.iter().enumerate() {
        for &child in children.iter().flatten() {
            owners.push((
                child,
                (
                    entries[parent].category.clone(),
                    entries[parent].package.clone(),
                ),
            ));
        }
    }
    for (child, owner) in owners {
        if !entries[child].required_by.contains(&owner) {
            entries[child].required_by.push(owner);
            entries[child].required_by.sort();
        }
    }
}

/// An installed instance as the `[oldver]` bracket shows it: the sub-slot and
/// repo come from the vdb, not from the candidate that replaces it, so the
/// bracket renders `[1.0:1::testrepo]`.
// Portage: output.py, convert_myoldbest
fn vdb_installed_ref(
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
    slot: &str,
) -> InstalledRef {
    InstalledRef {
        version: version.to_string(),
        slot: slot.to_string(),
        sub_slot: read_vdb_slot(root, category, package, version).1,
        repo: installed_pkg_repo(root, category, package, version),
    }
}

/// One planned pick against the installed db: `Reinstall` for a rebuild
/// member, `Upgrade`/`Downgrade` across slots, else `New` or `AlreadyInstalled`.
#[allow(clippy::too_many_arguments)]
fn bridge_outcome_for(
    cp: &str,
    record: &LoadedVersion,
    version: &str,
    installed: &InstalledView,
    kept: Option<&KeptInstalled>,
    root: &Path,
) -> (PretendOutcome, Vec<InstalledRef>, bool) {
    let slot_versions = installed.by_slot.get(&(
        record.category.clone(),
        record.package.clone(),
        record.slot.clone(),
    ));
    match slot_versions {
        Some(versions) if versions.iter().any(|v| v == version) => {
            // #34 S2: a same-version pick the bridge asked to rebuild is a
            // bare, reasonless `Reinstall` (precedent `resolve/pretend.rs:170-179`).
            // #34 S4: a USE-drift rebuild carries its changed flags.
            let cpv = format!("{cp}-{version}");
            let outcome = match kept {
                Some(kept) if kept.rebuild.contains(&cpv) => PretendOutcome::Reinstall {
                    version: version.to_string(),
                    changed_flags: kept.use_drift.get(&cpv).cloned().unwrap_or_default(),
                    deps_changed: false,
                    slot_changed: false,
                    rebuilt_binary: false,
                    new_repo: false,
                    slot_operator_rebuild: false,
                },
                _ => PretendOutcome::AlreadyInstalled {
                    version: version.to_string(),
                },
            };
            (outcome, Vec::new(), false)
        }
        Some(versions) => {
            let from = newest_installed(versions).to_string();
            let outcome = match portage_versions::vercmp(version, &from) {
                Some(ordering) if ordering > 0 => PretendOutcome::Upgrade {
                    from: from.clone(),
                    to: version.to_string(),
                },
                _ => PretendOutcome::Downgrade {
                    from: from.clone(),
                    to: version.to_string(),
                },
            };
            (
                outcome,
                vec![vdb_installed_ref(
                    root,
                    &record.category,
                    &record.package,
                    &from,
                    &record.slot,
                )],
                false,
            )
        }
        None => {
            let occupied = installed
                .occupied
                .contains(&(record.category.clone(), record.package.clone()));
            let mut oldbest: Vec<InstalledRef> = installed
                .by_slot
                .iter()
                .filter(|((cat, pkg, _), _)| cat == &record.category && pkg == &record.package)
                .flat_map(|((_, _, slot), versions)| {
                    versions.iter().map(|v| {
                        vdb_installed_ref(root, &record.category, &record.package, v, slot)
                    })
                })
                .collect();
            oldbest.sort_by(|a, b| (&a.slot, &a.version).cmp(&(&b.slot, &b.version)));
            (
                PretendOutcome::New {
                    version: version.to_string(),
                },
                oldbest,
                occupied,
            )
        }
    }
}

/// USE-display columns for one bridge entry: the flag table plus the
/// `-pv` and `-p` expand forms.
type BridgeUseColumns = (
    Vec<(String, bool)>,
    Vec<(String, String)>,
    Vec<(String, String)>,
);

#[allow(clippy::too_many_arguments)]
fn bridge_use_columns(
    req: &ResolveRequest,
    cp: &str,
    record: &LoadedVersion,
    version: &str,
    use_set: &HashSet<String>,
    outcome: &PretendOutcome,
) -> BridgeUseColumns {
    let use_flags_display: Vec<(String, bool)> = parse_iuse(&record.iuse)
        .into_iter()
        .map(|flag| {
            let on = use_set.contains(&flag);
            (flag, on)
        })
        .collect();
    // Forced/masked-flag `( )` markers via the walk's own helper, with the same
    // candidate spelling the walk resolves under.
    let candidate_str = format!(
        // match-str-ok: solver record (cp + record fields), not a Candidate
        "{cp}-{version}:{}/{sub}::{repo}",
        record.slot,
        sub = record.sub_slot,
        repo = record.repo_name,
    );
    let forced = super::forced_or_masked_flags(super::ForcedOrMaskedFlagsArgs {
        iuse: &record.iuse,
        keywords: &record.keywords,
        candidate_str: &candidate_str,
        build_id: None,
        category: &record.category,
        package: &record.package,
        config: &req.config,
    });
    // Same `all_flags` split `pretend.rs` uses for `-pv` vs `-p`.
    // #34 S4: an `R` row diffs against the vdb USE like the walk's own
    // display (`InstalledUseState`, `USE` intersected with `IUSE`), so a
    // drifted flag renders `x*`; anything else keeps no markers. Gated
    // on the outcome, so a solution with no `Reinstall` and
    // every non-`R` row do not move.
    let installed_state =
        super::use_display::display_versions(outcome, &req.root, &record.category, &record.package)
            .and_then(|(_, installed)| installed)
            .map(|old| {
                let old_iuse =
                    read_vdb_flag_set(&req.root, &record.category, &record.package, &old, "IUSE");
                let mut old_use =
                    read_vdb_flag_set(&req.root, &record.category, &record.package, &old, "USE");
                old_use.retain(|flag| old_iuse.contains(flag));
                InstalledUseState { old_use, old_iuse }
            });
    let reinst_flags: HashSet<String> = match outcome {
        PretendOutcome::Reinstall { changed_flags, .. } => changed_flags.iter().cloned().collect(),
        _ => HashSet::new(),
    };
    let use_expand_display = super::build_use_expand_display(super::BuildUseExpandDisplayArgs {
        use_flags_display: &use_flags_display,
        config: &req.config,
        installed: installed_state.as_ref(),
        forced: &forced,
        all_flags: true,
        reinst_flags: &reinst_flags,
    });
    let use_expand_display_p = super::build_use_expand_display(super::BuildUseExpandDisplayArgs {
        use_flags_display: &use_flags_display,
        config: &req.config,
        installed: installed_state.as_ref(),
        forced: &forced,
        all_flags: false,
        reinst_flags: &reinst_flags,
    });
    (use_flags_display, use_expand_display, use_expand_display_p)
}

/// Entry `deps` from the raw dep strings plus resolved USE, exactly the
/// walk's own call for a source candidate.
fn bridge_entry_deps(record: &LoadedVersion, use_set: &HashSet<String>) -> Vec<super::DepEdge> {
    let dep_metadata: HashMap<String, String> = [
        ("DEPEND", record.raw_deps[0].as_str()),
        ("RDEPEND", record.raw_deps[1].as_str()),
        ("BDEPEND", record.raw_deps[2].as_str()),
        ("PDEPEND", record.raw_deps[3].as_str()),
        ("IDEPEND", record.raw_deps[4].as_str()),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    super::merge_order::dep_edges_from_metadata(
        &dep_metadata,
        use_set,
        &["RDEPEND", "IDEPEND", "PDEPEND", "DEPEND", "BDEPEND"],
        false,
    )
}

/// Blocker atoms in one record's raw strings, flattened with USE applied
/// and recorded per owner (deduped); the key index recovers buildtime
/// provenance. Portage: `_add_pkg_dep_string` diverts blockers the same way.
fn collect_bridge_blockers(
    record: &LoadedVersion,
    use_set: &HashSet<String>,
    version: &str,
    pending_blockers: &mut Vec<super::PendingBlocker>,
    seen_blockers: &mut HashSet<(String, String, String)>,
) {
    for (key_idx, raw) in record.raw_deps.iter().enumerate() {
        let toks: Vec<String> = raw.split_whitespace().map(str::to_string).collect();
        let Ok(flat) = portage_use_reduce::use_reduce_flat(
            &toks,
            use_set,
            portage_use_reduce::MatchMode::Normal,
        ) else {
            continue;
        };
        for tok in flat {
            let evaluated = portage_dep::evaluate_atom_conditionals(&tok, use_set)
                .unwrap_or_else(|| tok.clone());
            let Some(dep_atom) = parse_dep_atom(&evaluated, "solver_bridge_flat_tokens") else {
                continue;
            };
            if dep_atom.blocker == portage_dep::Blocker::None {
                continue;
            }
            if seen_blockers.insert((
                record.category.clone(),
                record.package.clone(),
                evaluated.clone(),
            )) {
                pending_blockers.push(super::PendingBlocker {
                    atom_str: evaluated,
                    strong: dep_atom.blocker == portage_dep::Blocker::Strong,
                    // Key-ordered `raw_deps`, so the index is the buildtime provenance.
                    buildtime: key_idx == 0 || key_idx == 2,
                    target_category: dep_atom.category,
                    target_package: dep_atom.package,
                    owner_key: (record.category.clone(), record.package.clone()),
                    owner_version: version.to_string(),
                    owner_merging: true,
                    owner_installed: false,
                });
            }
        }
    }
}

/// One ordered `(cp, version)` pick mapped to its `GraphEntry`: `None`
/// when the pick has no record (an unoffered version the engines never
/// emit, or an installed-only pick outside the deep bridge).
#[allow(clippy::too_many_arguments)]
fn bridge_entry_for(
    cp: &str,
    version: &str,
    repo: &LazyRepo,
    installed: &InstalledView,
    kept: Option<&KeptInstalled>,
    req: &ResolveRequest,
    parents: &HashMap<String, Vec<(String, String)>>,
    pending_blockers: &mut Vec<super::PendingBlocker>,
    seen_blockers: &mut HashSet<(String, String, String)>,
) -> Option<GraphEntry> {
    // #34 S3: an installed-only pick has no repo record; map it from the
    // vdb instead of dropping it (its entry renders `AlreadyInstalled`,
    // hidden like any other kept package). Gated on the deep bridge: the
    // stub path never offers these versions without deep, and a bridge
    // without a kept set (`kept: None`) keeps its skip.
    let record = repo.record(cp, version).or_else(|| {
        if kept.is_some_and(|kept| kept.deep) {
            let (category, package) = cp.split_once('/')?;
            repo.installed_record(category, package, version)
        } else {
            None
        }
    });
    let record = record?;
    let mut use_set = repo.use_of(&record);
    if let Some(flips) = kept.and_then(|k| k.autounmask_use.get(&format!("{cp}-{version}"))) {
        apply_use_flips(&mut use_set, flips);
    }
    let (outcome, oldbest, new_slot) =
        bridge_outcome_for(cp, &record, version, installed, kept, &req.root);
    let (use_flags_display, use_expand_display, use_expand_display_p) =
        bridge_use_columns(req, cp, &record, version, &use_set, &outcome);
    let cpv = format!("{cp}-{version}");
    let mut required_by: Vec<(String, String)> = parents.get(&cpv).cloned().unwrap_or_default();
    required_by.sort();
    required_by.dedup();
    // A kept installed package that is not expanded (no `--deep`) is a leaf:
    // its dependencies are not part of the plan, so the entry has no edges.
    let mut deps = if kept.is_some_and(|kept| !kept.expands(&cpv)) {
        Vec::new()
    } else {
        bridge_entry_deps(&record, &use_set)
    };
    super::mark_cross_edges(&mut deps, bridge_cross_root(req).is_some(), false);
    collect_bridge_blockers(&record, &use_set, version, pending_blockers, seen_blockers);
    let (fetch_restrict, fetch_restrict_satisfied) =
        bridge_fetch_restriction(&record, &use_set, &req.distdir);
    Some(GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: Some(bridge_dep_input(&record, &use_set)),
        category: record.category.clone(),
        package: record.package.clone(),
        outcome,
        blockers: Vec::new(),
        slot: Some(record.slot.clone()),
        sub_slot: Some(record.sub_slot.clone()),
        repo_name: Some(record.repo_name.clone()),
        oldbest,
        use_flags_display,
        use_expand_display,
        use_expand_display_p,
        keyword_mask: None,
        new_slot,
        interactive: false,
        fetch_restrict,
        fetch_restrict_satisfied,
        download_files: bridge_download_files(&record, cp, version, &use_set, &req.distdir),
        required_by,
        source: if record.binary.is_some() {
            super::CandidateSource::Binary
        } else {
            super::CandidateSource::Ebuild
        },
        provenance: super::VisibilityProvenance::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: record.binary.as_ref().is_some_and(|b| b.remote),
        build_id: record.binary.as_ref().and_then(|b| b.build_id.clone()),
        build_time: record.binary.as_ref().and_then(|b| b.build_time),
        deps,
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    })
}

/// What `--json` reports of one pick so a plan can be checked on its own: the
/// raw dependency strings, `IUSE` and `REQUIRED_USE` the solver read, and the
/// USE they were evaluated against.
fn bridge_dep_input(
    record: &LoadedVersion,
    use_set: &HashSet<String>,
) -> std::sync::Arc<super::DepInput> {
    let mut metadata: HashMap<String, String> =
        ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"]
            .into_iter()
            .zip(record.raw_deps.iter())
            .map(|(key, text)| (key.to_string(), text.clone()))
            .collect();
    metadata.insert("IUSE".to_string(), record.iuse.clone());
    metadata.insert("REQUIRED_USE".to_string(), record.required_use.clone());
    std::sync::Arc::new(super::DepInput {
        metadata: std::sync::Arc::new(metadata),
        use_flags: use_set.clone(),
    })
}

/// Whether the pick is `RESTRICT=fetch` (evaluated against its USE) and, if so,
/// whether every distfile is already in `distdir`: the `F`/`f` marker and the
/// `Fetch Restriction:` line. A binary is never re-fetched.
// Portage: output.py, getfetchsizes (only_restricted)
fn bridge_fetch_restriction(
    record: &LoadedVersion,
    use_set: &HashSet<String>,
    distdir: &Path,
) -> (bool, bool) {
    let tokens: Vec<String> = record
        .restrict
        .split_whitespace()
        .map(String::from)
        .collect();
    let restricted = record.binary.is_none()
        && portage_use_reduce::use_reduce_flat(
            &tokens,
            use_set,
            portage_use_reduce::MatchMode::Normal,
        )
        .is_ok_and(|flat| flat.iter().any(|t| t == "fetch"));
    let satisfied = restricted
        && super::fetch_restrict_files_all_present(super::FetchRestrictFilesAllPresentArgs {
            src_uri: &record.src_uri,
            use_flags: use_set,
            repo_location: &record.repo_location,
            category: &record.category,
            package: &record.package,
            distdir,
        });
    (restricted, satisfied)
}

/// The bytes still to fetch for one pick, per distfile: the missing `SRC_URI`
/// files of an ebuild, the `SIZE` of a remote binary, nothing for a local one.
// Portage: output.py, _calc_size (getfetchsizes)
fn bridge_download_files(
    record: &LoadedVersion,
    cp: &str,
    version: &str,
    use_set: &HashSet<String>,
    distdir: &Path,
) -> Vec<(String, u64)> {
    match &record.binary {
        Some(binary) => binary
            .remote
            .then_some(binary.size)
            .flatten()
            .map(|size| vec![(format!("{cp}-{version}"), size)])
            .unwrap_or_default(),
        None => super::fetch_bytes_to_download(super::FetchBytesToDownloadArgs {
            src_uri: &record.src_uri,
            use_flags: use_set,
            repo_location: &record.repo_location,
            category: &record.category,
            package: &record.package,
            distdir,
        }),
    }
}

/// Blocker reporting via the shared walk-path helper, filed on owner entries.
fn file_bridge_blocker_conflicts(
    req: &ResolveRequest,
    repo: &LazyRepo,
    entries: &mut Vec<GraphEntry>,
    kept: Option<&KeptInstalled>,
    pending_blockers: &[super::PendingBlocker],
) -> Vec<super::OrphanBlocker> {
    // #34 S5 G7: the pubgrub path passes the walk-identical required-set
    // closure (blocker_retry_seed_atoms + request atoms + system, over
    // installed deps) instead of an empty set, so a blocked installed
    // package the world/system cone still needs stays unresolved like
    // Portage's. A bridge without a kept set (`kept: None`) keeps the empty
    // set: its output must not move. A satisfied uninstall with an installed parent in the
    // expanded cone flips to unresolved next (Portage's digraph-parents
    // veto, which the solution-member-only entries cannot see).
    let mut seeds = req.config.blocker_retry_seed_atoms.clone();
    seeds.extend(req.atoms.iter().cloned());
    seeds.sort();
    seeds.dedup();
    let blocker_retry_closure: std::collections::HashSet<(String, String)> = if kept.is_some() {
        super::required_set_reachable_cps(&req.root, &seeds, &req.config.system_packages)
    } else {
        // The bridge has no required-set closure of its own.
        std::collections::HashSet::new()
    };
    let roots = super::ClosureRoots {
        seeds: seeds.clone(),
        system: req.config.system_packages.clone(),
        with_bdeps: req.with_bdeps,
    };
    let mut pending: Vec<super::PendingBlocker> = pending_blockers.to_vec();
    let requested: HashSet<(String, String)> = req
        .atoms
        .iter()
        .filter(|_| req.onlydeps)
        .filter_map(|a| super::parse_dep_atom(a, "onlydeps blockers"))
        .map(|a| (a.category, a.package))
        .collect();
    let left_out = super::LeftOut::hide(entries, &mut pending, &requested);
    let set_seed_atoms = left_out.holding(&req.config.blocker_retry_seed_atoms, &req.atoms);
    if kept.is_some() {
        // The blockers an installed package outside the solve records count too.
        super::collect_unwalked_installed_blockers(super::CollectUnwalkedInstalledBlockersArgs {
            root: &req.root,
            config: &req.config,
            dynamic_deps: req.dynamic_deps,
            ignore_built_slot_operator_deps: req.ignore_built_slot_operator_deps,
            disj_constraints: &HashMap::new(),
            root_deps_running_root: req.root_deps_running_root.as_deref(),
            entries,
            left_out: &left_out.cps,
            pending_blockers: &mut pending,
            installed_meta_memo: &mut HashMap::new(),
            gate: super::CategoryGate::new(&repo.repos, &repo.categories, &repo.config_root),
        });
    }
    let mut conflicts = super::resolve_blockers_with_seeds(super::ResolveBlockersWithSeedsArgs {
        root: &req.root,
        pending: &pending,
        entries,
        blocker_retry_closure: &blocker_retry_closure,
        // Never runs under `--buildpkgonly`, so the gate is inert here.
        buildpkgonly: false,
        set_seed_atoms: if kept.is_some() { &set_seed_atoms } else { &[] },
        roots: kept.is_some().then_some(&roots),
    });
    if kept.is_some() {
        // Parents must survive the run: an installed package this run
        // replaces, and whatever only it pulled in, leaves the graph.
        let merge_bound: std::collections::HashSet<(String, String)> = entries
            .iter()
            .filter(|e| super::merge_bound_version(&e.outcome).is_some())
            .map(|e| (e.category.clone(), e.package.clone()))
            .collect();
        // Kept leaves are solution members the run reaches through the new
        // deps of merged entries, which the vdb cannot show.
        let mut live_seeds = seeds.clone();
        live_seeds.extend(
            entries
                .iter()
                .filter(|e| !merge_bound.contains(&(e.category.clone(), e.package.clone())))
                .map(|e| format!("{}/{}", e.category, e.package)),
        );
        let installed = super::InstalledReachability::new(&req.root);
        let live = if req.with_bdeps {
            installed
        } else {
            installed.runtime_edges_only()
        }
        .reachable_without(&live_seeds, &req.config.system_packages, &merge_bound);
        unsolvable_with_installed_parent(
            &InstalledParentScope {
                root: &req.root,
                repo,
                entries,
                live: &live,
                with_bdeps: req.with_bdeps,
            },
            &mut conflicts,
        );
    }
    let mut orphan_blockers = Vec::new();
    super::file_blocker_conflicts(
        entries,
        &req.root,
        conflicts,
        // Orphans ride the same field rather than being dropped.
        &mut orphan_blockers,
    );
    left_out.restore(entries);
    super::fill_uninstall_displays(entries, &req.root, &req.config);
    orphan_blockers
}

/// The installed packages the solve walked below a package the plan merges:
/// every `AlreadyInstalled` entry reachable from a merge-bound entry along the
/// solution's dependency edges, installed-to-installed edges included.
fn bridge_walked_installed(
    entries: &[GraphEntry],
    parents: &HashMap<String, Vec<(String, String)>>,
) -> HashSet<(String, String)> {
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    for (parent, child) in solution_taken_edges(parents) {
        children.entry(parent).or_default().push(child);
    }
    let kept: HashSet<String> = entries
        .iter()
        .filter(|e| matches!(e.outcome, PretendOutcome::AlreadyInstalled { .. }))
        .map(|e| format!("{}/{}", e.category, e.package))
        .collect();
    let mut stack: Vec<String> = entries
        .iter()
        .filter(|e| super::merge_bound_version(&e.outcome).is_some())
        .map(|e| format!("{}/{}", e.category, e.package))
        .collect();
    let mut seen: HashSet<String> = stack.iter().cloned().collect();
    let mut walked = HashSet::new();
    while let Some(cp) = stack.pop() {
        for child in children.get(&cp).into_iter().flatten() {
            if !seen.insert(child.clone()) {
                continue;
            }
            if kept.contains(child)
                && let Some((category, package)) = child.split_once('/')
            {
                walked.insert((category.to_string(), package.to_string()));
            }
            stack.push(child.clone());
        }
    }
    walked
}

/// ABI rebuilds via the walk's own fixpoint, extended before the merge-order
/// sort so rebuilds land dependency-first. The stale pins the scan refuses to repair come back with them.
fn bridge_slot_operator_rebuilds(
    req: &ResolveRequest,
    entries: &[GraphEntry],
    lazy: &LazyRepo,
    parents: &HashMap<String, Vec<(String, String)>>,
) -> super::SlotOperatorRebuilds {
    let slot_op_reachable: HashSet<(String, String)> = if req.config.complete_seed_atoms.is_empty()
    {
        HashSet::new()
    } else {
        super::required_set_reachable_cps(&req.root, &req.config.complete_seed_atoms, &[])
    };
    if req.ignore_built_slot_operator_deps || !req.rebuild_if_new_slot {
        super::SlotOperatorRebuilds {
            entries: Vec::new(),
            abi_rebuilds: Vec::new(),
            refused: Vec::new(),
        }
    } else {
        // Same `update` flag and top-level atoms the default path resolves
        // under, so the bridge fixpoint runs the new-slot arm too.
        let top_level_cps: HashSet<(String, String)> = req
            .atoms
            .iter()
            .filter_map(|a| parse_dep_atom(a, "solver_bridge_request_cps"))
            .map(|atom| (atom.category, atom.package))
            .collect();
        // The raw request atoms, for the greedy-eligibility half of the gate.
        let top_level_atoms: HashSet<String> = req.atoms.iter().cloned().collect();
        // Only a deep walk recurses into installed packages.
        let walked_installed = if req.deep == super::Deep::NotRequested {
            HashSet::new()
        } else {
            bridge_walked_installed(entries, parents)
        };
        super::slot_operator_rebuild_entries(super::SlotOperatorRebuildEntriesArgs {
            root: &req.root,
            entries,
            reachable: &slot_op_reachable,
            with_bdeps: req.with_bdeps,
            excluded: &req.excluded,
            update: req.update,
            top_level_cps: &top_level_cps,
            top_level_atoms: &top_level_atoms,
            walked_installed: &walked_installed,
            config: &req.config,
            gate: lazy.gate(),
            empty: req.empty,
            usepkg: req.usepkg,
        })
    }
}

/// What [`bridge_circular_display`] returns: the hard cycles, the large-cycle
/// flag, the report cycles and the reduced display order.
type BridgeCircularDisplay = (Vec<Vec<String>>, bool, Vec<Vec<String>>, Vec<String>);

/// The running root of a cross-root request, as `ResolveCtx::cross_root`.
fn bridge_cross_root(req: &ResolveRequest) -> Option<&std::path::Path> {
    req.root_deps_running_root
        .as_deref()
        .filter(|r| r.as_os_str() != req.root.as_os_str())
}

/// Circular-dep notice: rebuild the walk's hard/soft edge-kind map over the
/// entry `deps` edges and report via `find_hard_cycles`, like the walk.
fn bridge_circular_display(req: &ResolveRequest, entries: &[GraphEntry]) -> BridgeCircularDisplay {
    let mut edge_kinds: super::EdgeKindMap = HashMap::new();
    for e in entries {
        let owner = (
            e.targets_running_root,
            e.category.clone(),
            e.package.clone(),
        );
        for dep in &e.deps {
            let kinds = edge_kinds
                .entry((
                    (
                        super::dep_child_root(e.targets_running_root, dep.key),
                        dep.category.clone(),
                        dep.package.clone(),
                    ),
                    owner.clone(),
                ))
                .or_insert((false, false));
            if dep.priority.buildtime
                && super::best_installed_for_atom(&req.root, &dep.atom, &dep.category, &dep.package)
                    .is_none()
            {
                kinds.0 = true;
            } else {
                kinds.1 = true;
            }
        }
    }
    let circular_deps = super::find_hard_cycles(super::FindHardCyclesArgs {
        entries,
        edge_kind_map: &edge_kinds,
        root: &req.root,
        running_root: None,
        circular: &HashMap::new(),
        top_level_atoms: &req.atoms,
        onlydeps: req.onlydeps,
    });
    // Cycle report only when a hard cycle was reported.
    let (large_cycle_count, report_cycles, cycle_display) = if circular_deps.is_empty() {
        (false, Vec::new(), Vec::new())
    } else {
        let (cycles, display) = super::merge_order::cycle_report(
            entries,
            &req.atoms,
            &req.root,
            &HashMap::new(),
            req.onlydeps,
        );
        let display = display
            .into_iter()
            .filter_map(|i| super::merge_bound_cpv(&entries[i]))
            .collect();
        let report_cycles = super::cpv_cycles(entries, &cycles);
        (cycles.len() > 3, report_cycles, display)
    };
    (
        circular_deps,
        large_cycle_count,
        report_cycles,
        cycle_display,
    )
}

/// Named slot from a target atom's `:slot` part, if it names one
/// (`SlotDep`'s fields are private, so this reads its `Display`).
fn target_slot(dep: &portage_solver::Dep) -> Option<String> {
    let text = dep.slot_dep.as_ref().map(|slot| format!("{slot}"))?;
    if text.starts_with('=') || text.starts_with('*') {
        return None;
    }
    let named = text.split('/').next().unwrap_or("");
    let named = named.strip_suffix('=').unwrap_or(named);
    if named.is_empty() {
        None
    } else {
        Some(named.to_string())
    }
}

/// Slots a bare target atom selects, like Portage's `_greedy_slots`: the slot
/// of the best visible version matching `versions`, plus, under `update`, each
/// installed slot whose own best match is lower. Empty when nothing matches.
// Portage: depgraph.py, _greedy_slots
fn target_slots(
    lazy: &LazyRepo,
    cp: &str,
    versions: &portage_atom_pubgrub::PortageVersionSet,
    installed_slots: &[String],
    update: bool,
) -> Vec<String> {
    let Ok(loaded) = lazy.load_versions(cp) else {
        return Vec::new();
    };
    let mut best: HashMap<&str, portage_solver::Version> = HashMap::new();
    for v in &loaded {
        let Ok(version) = portage_solver::Version::parse(&v.version) else {
            continue;
        };
        if !versions.contains(&version) {
            continue;
        }
        let slot = best
            .entry(v.slot.as_str())
            .or_insert_with(|| version.clone());
        if version > *slot {
            *slot = version;
        }
    }
    let Some((top_slot, top)) = best.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))) else {
        return Vec::new();
    };
    let (top_slot, top) = (top_slot.to_string(), top.clone());
    let pairs: Vec<(&str, &portage_solver::Version)> = best.iter().map(|(s, v)| (*s, v)).collect();
    // The slot filter is shared with the default solver's greedy expansion.
    let mut slots = super::greedy_slots_below_best(
        super::GreedySlotsBelowBestArgs {
            top_slot: &top_slot,
            top: &top,
            per_slot_best: &pairs,
            installed_slots,
            update,
        },
        |a, b| a < b,
    );
    if slots.len() > 1 {
        slots = greedy_blocker_lookahead(lazy, cp, versions, &loaded, slots);
    }
    slots
}

/// The second `_greedy_slots` pass: drop an added slot whose best package and
/// the overall best block each other, then the lower of mutually blocking
/// added slots. `slots` is the top slot first; the shared default-solver
/// revision runs over each slot's best loaded candidate.
// Portage: depgraph.py, _greedy_slots (blocker_lookahead=True)
fn greedy_blocker_lookahead(
    lazy: &LazyRepo,
    cp: &str,
    versions: &portage_atom_pubgrub::PortageVersionSet,
    loaded: &[LoadedVersion],
    slots: Vec<String>,
) -> Vec<String> {
    let Some((category, package)) = cp.split_once('/') else {
        return slots;
    };
    let Ok(candidates) = lazy.gate().repo_candidates(category, package) else {
        return slots;
    };
    let visible: HashSet<(&str, &str)> = loaded
        .iter()
        .map(|v| (v.slot.as_str(), v.version.as_str()))
        .collect();
    let best_in = |slot: &str| -> Option<&Candidate> {
        candidates
            .iter()
            .filter(|c| c.slot == slot && visible.contains(&(c.slot.as_str(), c.version.as_str())))
            .filter(|c| {
                portage_solver::Version::parse(&c.version)
                    .is_ok_and(|version| versions.contains(&version))
            })
            .max_by(|a, b| super::vercmp_ordering(&a.version, &b.version))
    };
    let Some(top) = best_in(&slots[0]) else {
        return slots;
    };
    let per_slot_best: Vec<(String, &Candidate)> = slots[1..]
        .iter()
        .filter_map(|slot| best_in(slot).map(|c| (slot.clone(), c)))
        .collect();
    let key = (category.to_string(), package.to_string());
    let kept =
        super::greedy_lookahead(&lazy.config, &key, top, slots[1..].to_vec(), &per_slot_best);
    std::iter::once(slots[0].clone()).chain(kept).collect()
}

/// Root-target slots for one request atom: a named `:slot` pins one, else S1's
/// Portage `_greedy_slots` choice. Shared by the target list and `KeptInstalled`
/// so the rebuild set follows the exact slot decision the solve runs under.
// Portage: depgraph.py, _greedy_slots
fn root_target_slots(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    (atom, dep): (&str, &portage_solver::Dep),
    versions: &portage_atom_pubgrub::PortageVersionSet,
) -> Vec<String> {
    match target_slot(dep) {
        Some(slot) => vec![slot],
        None => {
            let cp = format!("{}", dep.cpn);
            let installed_slots: Vec<String> = installed
                .iter()
                .filter(|i| format!("{}/{}", i.category, i.package) == cp)
                .map(|i| i.slot.clone())
                .collect();
            // A set member never expands to lower slots.
            // Portage: depgraph.py, select_files (`isinstance(arg, AtomArg)`)
            let update = req.update && !req.set_args.contains(atom);
            target_slots(lazy, &cp, versions, &installed_slots, update)
        }
    }
}

/// The version range one atom allows.
fn atom_versions(dep: &portage_solver::Dep) -> portage_atom_pubgrub::PortageVersionSet {
    match (&dep.op, &dep.version) {
        (Some(op), Some(version)) => {
            portage_atom_pubgrub::PortageVersionSet::from_operator(*op, dep.glob, version.clone())
        }
        _ => portage_atom_pubgrub::PortageVersionSet::any(),
    }
}

/// Atoms of one package written side by side (`>=x-1` and `<x-2`) are pinned
/// to a slot when every version satisfying all of them is in that slot. The
/// engine solves each atom alone and would add another slot for one of them.
fn join_same_package_atoms(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    classes: [Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    classes.map(|entries| join_in_group(lazy, installed, entries))
}

/// [`join_same_package_atoms`] over one group and the groups inside it. `||`
/// and its relatives are left alone: their members are alternatives.
fn join_in_group(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    mut entries: Vec<portage_solver::DepEntry>,
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    let mut atoms: HashMap<String, Vec<portage_solver::Dep>> = HashMap::new();
    for entry in &entries {
        if let DepEntry::Atom(dep) = entry
            && dep.blocker.is_none()
            && !names_a_slot(dep)
        {
            atoms
                .entry(format!("{}", dep.cpn))
                .or_default()
                .push(dep.clone());
        }
    }
    let joint: HashMap<String, String> = atoms
        .into_iter()
        .filter(|(_, atoms)| atoms.len() > 1)
        .filter_map(|(cp, atoms)| {
            let slot = only_joint_slot(lazy, installed, &cp, &atoms)?;
            Some((cp, slot))
        })
        .collect();
    for entry in &mut entries {
        match entry {
            DepEntry::Atom(dep) if dep.blocker.is_none() && !names_a_slot(dep) => {
                if let Some(slot) = joint.get(&format!("{}", dep.cpn)) {
                    pin_slot(dep, slot);
                }
            }
            DepEntry::AllOf(children) | DepEntry::UseConditional { children, .. } => {
                *children = join_in_group(lazy, installed, std::mem::take(children));
            }
            _ => {}
        }
    }
    entries
}

fn names_a_slot(dep: &portage_solver::Dep) -> bool {
    target_slot(dep).is_some()
}

/// The one slot holding every version of `cp` that all `atoms` allow. `None`
/// when no version does, or when they are spread over several slots.
fn only_joint_slot(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    cp: &str,
    atoms: &[portage_solver::Dep],
) -> Option<String> {
    let ranges: Vec<_> = atoms.iter().map(atom_versions).collect();
    let loaded = lazy.load_versions(cp).ok()?;
    let known = loaded
        .iter()
        .map(|v| (v.version.as_str(), v.slot.as_str()))
        .chain(
            installed
                .iter()
                .filter(|i| format!("{}/{}", i.category, i.package) == cp)
                .map(|i| (i.version.as_str(), i.slot.as_str())),
        );
    let mut joint = None;
    for (version, slot) in known {
        let Ok(version) = portage_solver::Version::parse(version) else {
            continue;
        };
        if !ranges.iter().all(|range| range.contains(&version)) {
            continue;
        }
        if joint.is_some_and(|other| other != slot) {
            return None;
        }
        joint = Some(slot);
    }
    joint.map(str::to_string)
}

/// Adds `:slot` to an atom that names none, keeping a `:=` operator.
fn pin_slot(dep: &mut portage_solver::Dep, slot: &str) {
    use portage_atom::{Slot, SlotDep};
    let Ok(slot) = Slot::parse(slot) else {
        return;
    };
    let op = match dep.slot_dep {
        Some(SlotDep::Operator(op)) => Some(op),
        _ => None,
    };
    dep.slot_dep = Some(SlotDep::Slot {
        slot: Some(slot),
        op,
    });
}

/// One dep class with direct self-cycle `||` alternatives removed: a `||`
/// branch naming the candidate's own cp-slot is dropped unless an installed
/// instance satisfies it (Portage then builds against the installed self, no
/// cycle). A self atom outside `||`, in `^^`/`??`, or alone in its group
/// stays, as does anything a bare `=`/`*` slot operator pins.
// Portage: depgraph.py:778-793 (graph-added packages preferred, with the
// gwydion-dylan self-or-bin precedent), dep_check circular handling
fn without_self_alternatives(
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
    classes: &[Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    std::array::from_fn(|i| strip_self_from_entries(cp, slot, installed, &classes[i]))
}

/// The [`without_self_alternatives`] rule over one entry tree.
fn strip_self_from_entries(
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
    entries: &[portage_solver::DepEntry],
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    entries
        .iter()
        .map(|entry| match entry {
            DepEntry::AnyOf(children) => {
                let survivors: Vec<DepEntry> = children
                    .iter()
                    .filter(|child| !is_droppable_self(child, cp, slot, installed))
                    .map(|child| strip_self_from_entry(cp, slot, installed, child))
                    .collect();
                if survivors.is_empty() {
                    entry.clone()
                } else {
                    DepEntry::AnyOf(survivors)
                }
            }
            DepEntry::AllOf(children) => {
                DepEntry::AllOf(strip_self_from_entries(cp, slot, installed, children))
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => DepEntry::UseConditional {
                flag: *flag,
                negate: *negate,
                children: strip_self_from_entries(cp, slot, installed, children),
            },
            _ => entry.clone(),
        })
        .collect()
}

/// The [`without_self_alternatives`] rule over one entry (for `||` children
/// that are groups themselves, e.g. behind a USE conditional).
fn strip_self_from_entry(
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
    entry: &portage_solver::DepEntry,
) -> portage_solver::DepEntry {
    strip_self_from_entries(cp, slot, installed, std::slice::from_ref(entry))
        .into_iter()
        .next()
        .expect("a one-entry strip keeps one entry")
}

/// Drops the `||` arms no package can satisfy: an arm naming a cp with no
/// visible version (none in the closure, or all masked) and no installed instance. The
/// pubgrub crate drops a dependency on an unknown package, so such an arm
/// would count as satisfied with empty dependencies. A group with no
/// satisfiable arm is kept whole, so the miss is still reported.
fn without_absent_alternatives(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    classes: &[Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    let absent = |cp: &str| {
        !installed
            .iter()
            .any(|inst| format!("{}/{}", inst.category, inst.package) == cp)
            && (!lazy.closure.contains(cp)
                || lazy
                    .load_versions(cp)
                    .is_ok_and(|versions| versions.is_empty()))
    };
    std::array::from_fn(|i| strip_absent_from_entries(&absent, &classes[i]))
}

/// Whether an `||` arm can never be satisfied: an atom of an absent cp, a
/// group of which one member is, an `||` whose arms all are.
fn arm_is_absent(entry: &portage_solver::DepEntry, absent: &dyn Fn(&str) -> bool) -> bool {
    use portage_solver::DepEntry;
    match entry {
        DepEntry::Atom(dep) => dep.blocker.is_none() && absent(&format!("{}", dep.cpn)),
        DepEntry::AllOf(children) => children.iter().any(|c| arm_is_absent(c, absent)),
        DepEntry::AnyOf(children) => children.iter().all(|c| arm_is_absent(c, absent)),
        _ => false,
    }
}

/// The [`without_absent_alternatives`] rule over one entry tree.
fn strip_absent_from_entries(
    absent: &dyn Fn(&str) -> bool,
    entries: &[portage_solver::DepEntry],
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    entries
        .iter()
        .map(|entry| match entry {
            DepEntry::AnyOf(children) => {
                let survivors: Vec<DepEntry> = children
                    .iter()
                    .filter(|child| !arm_is_absent(child, absent))
                    .flat_map(|child| {
                        strip_absent_from_entries(absent, std::slice::from_ref(child))
                    })
                    .collect();
                if survivors.is_empty() {
                    entry.clone()
                } else {
                    DepEntry::AnyOf(survivors)
                }
            }
            DepEntry::AllOf(children) => {
                DepEntry::AllOf(strip_absent_from_entries(absent, children))
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => DepEntry::UseConditional {
                flag: *flag,
                negate: *negate,
                children: strip_absent_from_entries(absent, children),
            },
            _ => entry.clone(),
        })
        .collect()
}

/// Whether one `||` branch is the candidate's own cp-slot with no installed
/// instance satisfying it: selecting it would build the candidate from
/// itself. Blockers are not build edges and never count.
fn is_droppable_self(
    entry: &portage_solver::DepEntry,
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
) -> bool {
    let portage_solver::DepEntry::Atom(dep) = entry else {
        return false;
    };
    if dep.blocker.is_some() || format!("{}", dep.cpn) != cp {
        return false;
    }
    if !names_own_slot(dep, slot) {
        return false;
    }
    !installed_satisfies_self(dep, cp, installed)
}

/// Whether the atom's `:slot` part names `slot`: unpinned always does; a bare
/// `=`/`*` operator never does (kept conservatively); a named pin must equal
/// it. Same reading as [`target_slot`], applied to a candidate slot.
fn names_own_slot(dep: &portage_solver::Dep, slot: &str) -> bool {
    if dep.slot_dep.is_none() {
        return true;
    }
    target_slot(dep).is_some_and(|pin| pin == slot)
}

/// Whether some installed instance of `cp` satisfies the self atom, so
/// Portage could build against it without a cycle: same slot reading as the
/// drop rule, plus the version floor when the atom carries one. An
/// unparsable installed version counts as satisfying (keeps old behaviour).
fn installed_satisfies_self(
    dep: &portage_solver::Dep,
    cp: &str,
    installed: &[super::InstalledPackage],
) -> bool {
    installed.iter().any(|inst| {
        if format!("{}/{}", inst.category, inst.package) != cp {
            return false;
        }
        if dep.slot_dep.is_some() && target_slot(dep).is_some_and(|pin| pin != inst.slot) {
            return false;
        }
        match (&dep.op, &dep.version) {
            (Some(op), Some(version)) => {
                let Ok(installed_version) = portage_solver::Version::parse(&inst.version) else {
                    return true;
                };
                portage_atom_pubgrub::PortageVersionSet::from_operator(
                    *op,
                    dep.glob,
                    version.clone(),
                )
                .contains(&installed_version)
            }
            _ => true,
        }
    })
}

/// What [`unsolvable_with_installed_parent`] reads besides the conflicts.
#[derive(Clone, Copy)]
struct InstalledParentScope<'a> {
    root: &'a std::path::Path,
    repo: &'a LazyRepo,
    entries: &'a [super::GraphEntry],
    /// Installed cps still in the graph after the run (replaced ones excluded).
    live: &'a HashSet<(String, String)>,
    with_bdeps: bool,
}

/// A satisfied-by-uninstall conflict the bridge must report unresolved instead:
/// the removal target is installed, nothing this run merges in its cp, and an
/// installed package the request expansion reached still depends on it. Portage's
/// `_validate_blockers` never unmerges a blocked package pulled into the
/// graph with parents; the bridge's entries only hold solution members, so an
/// installed parent past the kept leaves (installed systemd behind kept
/// util-linux) is invisible to `graph_has_parent`. The edge is read from the
/// vdb with the built USE, like [`super::required_set_reachable_cps`].
// Portage: depgraph.py, _validate_blockers (the digraph-contains-and-parents
// veto on the uninstall scheduling)
fn unsolvable_with_installed_parent(
    scope: &InstalledParentScope<'_>,
    conflicts: &mut [super::FiledBlocker],
) {
    use super::{BlockerSatisfiedBy, merge_bound_version};
    let InstalledParentScope { entries, .. } = *scope;
    for conflict in conflicts.iter_mut() {
        let Some(BlockerSatisfiedBy::Uninstall { cpv, .. }) = &conflict.conflict.satisfied_by
        else {
            continue;
        };
        let Some((category, package, version)) = super::split_cpv(cpv) else {
            continue;
        };
        // A merge-bound entry for the same cp replaces rather than removes;
        // that Replacement row already stands.
        if entries.iter().any(|e| {
            e.category == category
                && e.package == package
                && merge_bound_version(&e.outcome).is_some()
        }) {
            continue;
        }
        if !has_installed_parent(scope, &category, &package, &version) {
            continue;
        }
        conflict.conflict.unsolvable = true;
        conflict.conflict.satisfied_by = None;
    }
}

/// Whether an installed package other than `category/package` itself, reached
/// by the request expansion, has a USE-evaluated vdb dep edge onto the
/// `category/package-version` instance. Blocker atoms are not parents.
fn has_installed_parent(
    scope: &InstalledParentScope<'_>,
    category: &str,
    package: &str,
    version: &str,
) -> bool {
    let root = scope.root;
    // Portage ignores an installed package's DEPEND/BDEPEND edges without --with-bdeps.
    let dep_keys: &[&str] = if scope.with_bdeps {
        &["RDEPEND", "PDEPEND", "DEPEND", "BDEPEND"]
    } else {
        &["RDEPEND", "PDEPEND"]
    };
    let (slot, sub_slot) = super::read_vdb_slot(root, category, package, version);
    // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
    let candidate = format!("{category}/{package}-{version}:{slot}/{sub_slot}");
    super::all_installed_packages(root)
        .iter()
        .filter(|inst| {
            (inst.category.as_str(), inst.package.as_str()) != (category, package)
                && scope.repo.expanded_contains(&inst.category, &inst.package)
                && scope
                    .live
                    .contains(&(inst.category.clone(), inst.package.clone()))
        })
        .any(|inst| {
            let use_flags =
                super::read_vdb_flag_set(root, &inst.category, &inst.package, &inst.version, "USE");
            dep_keys.iter().any(|key| {
                let depstr =
                    super::read_vdb_string(root, &inst.category, &inst.package, &inst.version, key);
                let Some(atoms) = super::flat_dep_atoms(&depstr, &use_flags) else {
                    return false;
                };
                atoms.iter().any(|atom_str| {
                    let Some(atom) = parse_dep_atom(atom_str, "solver_bridge_dep_atoms") else {
                        return false;
                    };
                    if atom.blocker != portage_dep::Blocker::None
                        || atom.category != category
                        || atom.package != package
                    {
                        return false;
                    }
                    portage_dep::match_from_list(atom_str, &[candidate.as_str()])
                        .is_some_and(|matched| !matched.is_empty())
                })
            })
        })
}

/// Referenced CPNs of parsed dep entries under a USE set: conditional
/// branches the flags switch off contribute nothing (the engine evaluates
/// the same way), every choice-group branch is followed (the closure's
/// over-approximation: branch choice needs the solved plan), and blockers
/// are skipped (queued separately, never expanded).
fn refs_under_use(
    entries: &[portage_solver::DepEntry],
    use_set: &HashSet<String>,
    out: &mut Vec<String>,
) {
    for entry in entries {
        match entry {
            portage_solver::DepEntry::Atom(dep) => {
                if dep.blocker.is_none() {
                    out.push(format!("{}", dep.cpn));
                }
            }
            portage_solver::DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                if use_set.contains(flag.as_str()) != *negate {
                    refs_under_use(children, use_set, out);
                }
            }
            portage_solver::DepEntry::AllOf(children)
            | portage_solver::DepEntry::AnyOf(children)
            | portage_solver::DepEntry::ExactlyOneOf(children)
            | portage_solver::DepEntry::AtMostOneOf(children) => {
                refs_under_use(children, use_set, out);
            }
        }
    }
}

/// Bounded-`--deep` expansion depths: min dep depth per `cat/pkg` from the
/// top atoms (depth 0). Installed CPNs contribute their vdb deps under the
/// vdb USE, repo-visible CPNs their repo deps under the config USE (the two
/// USE sources [`BridgeRepo::desired_use`] answers the engine with);
/// DEPEND/BDEPEND ride only with `with_bdeps`, like the walk. Returns
/// `(bound, depths)`; `None` unless `Deep::Bounded(n)` without
/// `--emptytree` (which re-resolves everything, unbounded).
///
/// The PubGrub engine cannot carry depth, so this pre-solve BFS is the
/// kept-expansion filter: [`KeptInstalled::deep_expands`] admits an
/// installed cpv only below the bound. Approximations: choice-group
/// branches all count (branch choice needs the solve), and a cp that is
/// both installed and repo-visible contributes both readers' strings (an
/// in-bound upgrade re-merges fresh).
// Portage: depgraph.py:7359-7375 (`_too_deep`)
fn deep_bounded_depths(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
) -> Option<(u32, HashMap<String, u32>)> {
    let Deep::Bounded(n) = req.deep else {
        return None;
    };
    if req.empty {
        return None;
    }
    let mut installed_cps: HashSet<String> = HashSet::new();
    for inst in installed {
        installed_cps.insert(format!("{}/{}", inst.category, inst.package));
    }
    let mut depths: HashMap<String, u32> = HashMap::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    for atom in &req.atoms {
        let Ok(dep) = portage_solver::Dep::parse(atom) else {
            continue;
        };
        if dep.blocker.is_some() {
            continue;
        }
        let cp = format!("{}", dep.cpn);
        if depths.insert(cp.clone(), 0).is_none() {
            queue.push_back(cp);
        }
    }
    while let Some(cp) = queue.pop_front() {
        let depth = depths[&cp];
        if depth >= n {
            continue;
        }
        let mut refs = Vec::new();
        if let Some((category, package)) = cp.split_once('/')
            && installed_cps.contains(&cp)
        {
            for inst in installed
                .iter()
                .filter(|inst| inst.category == category && inst.package == package)
            {
                let (_, use_set) = installed_pkg_iuse_and_use(
                    &req.root,
                    &inst.category,
                    &inst.package,
                    &inst.version,
                );
                for (class, texts) in lazy
                    .installed_parsed_deps(&inst.category, &inst.package, &inst.version)
                    .iter()
                    .enumerate()
                {
                    // DEPEND/BDEPEND (classes 0/2) ride only with bdeps, like
                    // the walk's installed-deps enqueue.
                    if (class == 0 || class == 2) && !req.with_bdeps {
                        continue;
                    }
                    refs_under_use(texts, &use_set, &mut refs);
                }
            }
        }
        if let Ok(loaded) = lazy.load_versions(&cp) {
            for record in &loaded {
                let use_set = lazy.use_of(record);
                for (class, texts) in record.deps.iter().enumerate() {
                    if (class == 0 || class == 2) && !req.with_bdeps {
                        continue;
                    }
                    refs_under_use(texts, &use_set, &mut refs);
                }
            }
        }
        for dep_cp in refs {
            if depths.contains_key(&dep_cp) {
                continue;
            }
            if portage_solver::Cpn::parse(&dep_cp).is_err()
                || !cp_exists(&lazy.repos, &lazy.categories.set, &dep_cp)
            {
                continue;
            }
            depths.insert(dep_cp.clone(), depth + 1);
            if depth + 1 < n {
                queue.push_back(dep_cp);
            }
        }
    }
    Some((n, depths))
}

/// Installed cpvs the bridge describes to the engine, computed before the provider
/// exists (deps are converted inside `new_for_targets`, provider/mod.rs:443-560).
#[derive(Clone)]
struct KeptInstalled {
    /// Every installed `category/package-version`.
    installed: HashSet<String>,
    /// Installed cpvs registered `InstalledPolicy::Rebuild`, rendered `R`.
    rebuild: HashSet<String>,
    /// Installed cpvs the engine must not keep: no visible same-slot version
    /// is `>=` the installed one, so Portage re-selects the best visible
    /// version (`UD`) instead of keeping the installed instance.
    downgrade: HashSet<String>,
    /// Changed USE flags per rebuilt cpv (`--newuse`/`--changed-use` drift),
    /// carried into the `R` row's `Reinstall.changed_flags`.
    use_drift: HashMap<String, Vec<String>>,
    /// `--autounmask-use` flips a rebuilt cpv is planned with (`(flag, enabled)`):
    /// Portage shows the package with the flipped USE and expands its deps
    /// with it, while the change itself stays a suggestion.
    autounmask_use: HashMap<String, Vec<(String, bool)>>,
    /// Deep expansion requested (`--deep` or `--emptytree`): no leaf rule.
    deep: bool,
    /// `--deep=N` expansion allowlist: installed cpvs whose min dep depth
    /// from the top atoms is `< N` (Portage `_too_deep`). `None` for
    /// unlimited deep/emptytree (every installed cpv expands) and without
    /// deep (none does); see [`deep_bounded_depths`].
    deep_allowed: Option<HashSet<String>>,
    /// Build-time deps are traversed (`--with-bdeps`, on unless `--usepkg`
    /// or `--with-bdeps=n`): gates the kept-buildtime fold below.
    with_bdeps: bool,
}

/// The installed cpvs that are the best accepted version of a root target,
/// after the slot choice of [`root_target_slots`].
fn installed_root_targets(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    all: &HashSet<String>,
) -> Vec<String> {
    let mut found = Vec::new();
    for atom in &req.atoms {
        let Ok(dep) = portage_solver::Dep::parse(atom) else {
            continue;
        };
        // Top-level blockers are an unmerge action, not a merge target.
        if dep.blocker.is_some() {
            continue;
        }
        let versions = match (&dep.op, &dep.version) {
            (Some(op), Some(version)) => portage_atom_pubgrub::PortageVersionSet::from_operator(
                *op,
                dep.glob,
                version.clone(),
            ),
            _ => portage_atom_pubgrub::PortageVersionSet::any(),
        };
        let cp = format!("{}", dep.cpn);
        let Ok(loaded) = lazy.load_versions(&cp) else {
            continue;
        };
        for slot in root_target_slots(req, lazy, installed, (atom, &dep), &versions) {
            let mut best: Option<portage_solver::Version> = None;
            for record in &loaded {
                if record.slot != slot {
                    continue;
                }
                let Ok(version) = portage_solver::Version::parse(&record.version) else {
                    continue;
                };
                if !versions.contains(&version) {
                    continue;
                }
                if best.as_ref().is_none_or(|top| version > *top) {
                    best = Some(version);
                }
            }
            if let Some(best) = best {
                let cpv = format!("{cp}-{best}");
                if all.contains(&cpv) {
                    found.push(cpv);
                }
            }
        }
    }
    found
}

impl KeptInstalled {
    /// Whether a kept (installed, non-rebuild) `cpv`'s deps reach the
    /// engine: unlimited/emptytree deep always expands, `--deep=N` only
    /// inside the bounded pre-solve BFS set. Fresh versions and rebuild
    /// members always expand ([`KeptInstalled::expands`]).
    // Portage: depgraph.py:7359-7375 (`_too_deep`)
    fn deep_expands(&self, cpv: &str) -> bool {
        if !self.deep {
            return false;
        }
        match &self.deep_allowed {
            None => true,
            Some(allowed) => allowed.contains(cpv),
        }
    }

    /// The full kept-leaf rule: fresh versions and rebuild members always
    /// expand; kept installed versions only when
    /// [`KeptInstalled::deep_expands`].
    // Portage: depgraph.py:3815-3824 (`_ignored_deps`), :7359-7375 (`_too_deep`)
    fn expands(&self, cpv: &str) -> bool {
        if !self.installed.contains(cpv) || self.rebuild.contains(cpv) {
            return true;
        }
        self.deep_expands(cpv)
    }
}

impl KeptInstalled {
    /// The kept/rebuild set for one request: every installed cpv when `empty`;
    /// else the installed cpv that is the best accepted version of a root target
    /// (after S1's slot choice) when the resolve is not selective. A kept named
    /// argument under `-pvu` is a leaf too: Portage sends the deps of an installed
    /// node selected at depth 0 without deep to `_ignored_deps`.
    // Portage: depgraph.py:3815-3824 (`_ignored_deps`), :7359-7375 (`_too_deep`)
    fn of(req: &ResolveRequest, lazy: &LazyRepo, installed: &[super::InstalledPackage]) -> Self {
        let mut all = HashSet::new();
        for inst in installed {
            all.insert(inst.cpv());
        }
        let deep = !matches!(req.deep, Deep::NotRequested) || req.empty;
        let mut rebuild = HashSet::new();
        if req.empty {
            rebuild.extend(all.iter().cloned());
        } else if !(req.selective && !req.empty) {
            rebuild.extend(installed_root_targets(req, lazy, installed, &all));
        }
        // #34 S4: USE-drift `Rebuild`. Under `--newuse`/`--changed-use` an
        // installed cpv whose effective USE drifted from the vdb rebuilds
        // (Portage's `R` with the changed flags), so it joins `rebuild`
        // before the provider is built. The adapter re-lists the repo
        // candidate for that cpv (`LoadedVersion` drops it); an installed
        // version gone from the repo has no candidate to compare, so it
        // stays out. `--changed-deps`, `--changed-slot` and `--newrepo`
        // triggers are out of scope (no corpus mode sets them).
        // Portage: depgraph.py, _reinstall_for_flags.
        let mut use_drift = HashMap::new();
        if req.newuse || req.changed_use {
            for inst in installed {
                let cpv = inst.cpv();
                if rebuild.contains(&cpv) {
                    continue;
                }
                let Ok(candidates) = lazy.gate().repo_candidates(&inst.category, &inst.package)
                else {
                    continue;
                };
                let Some(candidate) = candidates.iter().find(|c| c.version == inst.version) else {
                    continue;
                };
                if let Some(flags) =
                    reinstall_flags_for_use_change(ReinstallFlagsForUseChangeArgs {
                        root: &req.root,
                        category: &inst.category,
                        package: &inst.package,
                        candidate,
                        config: &req.config,
                        newuse: req.newuse,
                    })
                {
                    rebuild.insert(cpv.clone());
                    use_drift.insert(cpv, flags);
                }
            }
        }
        // `FEATURES=buildpkg-proactive`: under `--update` an installed root
        // target (every installed cpv under unlimited `--deep`) whose ebuild
        // is wanted as a binary package but has no usable one rebuilds.
        // Portage: depgraph.py, buildpkg-proactive
        if let Some(rule) = req
            .buildpkg_proactive
            .as_ref()
            .filter(|_| req.update && !req.empty)
        {
            let mut wanted: HashSet<String> = installed_root_targets(req, lazy, installed, &all)
                .into_iter()
                .collect();
            if matches!(req.deep, Deep::Unlimited) {
                wanted.extend(all.iter().cloned());
            }
            let local_binpkg = build_local_binpkg_index(&req.config);
            for inst in installed {
                let cpv = inst.cpv();
                if rebuild.contains(&cpv) || !wanted.contains(&cpv) {
                    continue;
                }
                if proactive_rebuild_wanted(ProactiveRebuildArgs {
                    rule,
                    root: &req.root,
                    config: &req.config,
                    gate: lazy.gate(),
                    local_binpkg: &local_binpkg,
                    category: &inst.category,
                    package: &inst.package,
                    version: &inst.version,
                    newuse: req.newuse,
                    changed_use: req.changed_use,
                    respect_use: req.binpkg_respect_use,
                    respect_user_patches: req.binpkg_respect_user_patches,
                    changed_deps_active: binpkg_changed_deps_active(req.usepkgonly),
                    with_bdeps: req.with_bdeps,
                    getbinpkg: req.getbinpkg,
                }) {
                    rebuild.insert(cpv);
                }
            }
        }
        // Bounded `--deep=N` expansion depths: the kept-expansion
        // allowlist (min depth `< N`) and the update-walk reach (min depth
        // `<= N`, Portage `want_update`). Empty without a bound.
        let bounded = deep_bounded_depths(req, lazy, installed);
        let deep_allowed: Option<HashSet<String>> = bounded.as_ref().map(|(n, depths)| {
            installed
                .iter()
                .filter(|inst| {
                    depths
                        .get(&format!("{}/{}", inst.category, inst.package))
                        .is_some_and(|depth| *depth < *n)
                })
                .map(|inst| inst.cpv())
                .collect()
        });
        let bounded_reached: HashSet<String> = bounded
            .as_ref()
            .map(|(n, depths)| {
                depths
                    .iter()
                    .filter(|(_, depth)| **depth <= *n)
                    .map(|(cp, _)| cp.clone())
                    .collect()
            })
            .unwrap_or_default();
        // #34 S5 G1: hoisted so the G2 pass below can skip children Portage
        // re-selects away from (their version changes; a USE atom against
        // the installed version no longer applies).
        let downgrade = Self::downgrade_set(req, lazy, installed, deep, &bounded_reached);
        Self {
            installed: all,
            rebuild,
            use_drift,
            autounmask_use: HashMap::new(),
            deep,
            deep_allowed,
            downgrade,
            with_bdeps: req.with_bdeps,
        }
    }

    /// #34 S5 G2 (round 2): parent-driven USE reinstall, applied
    /// post-solve by `resolve_pubgrub`'s fixpoint. A USE-dep atom in a
    /// dependency of a *solution member* whose deps expand (fresh members
    /// and rebuild members; under deep also kept installed members, whose
    /// vdb deps Portage expands) that the installed instance's USE does
    /// not satisfy, while the same-version repo ebuild reaches the
    /// required flags under the current config, makes that installed cpv
    /// a rebuild member (`InstalledPolicy::Rebuild`, an `R` row with the
    /// changed flags, its deps expanded). Only unions into
    /// `rebuild`/`use_drift` (never overwrites S4's); skipped under
    /// `--nodeps` (deps never expand, so no parent USE pressure exists).
    /// Portage: `_select_atoms`/`dep_check` re-evaluation, which only ever
    /// evaluates atoms of graph members (`depgraph.py:6030-6110` region),
    /// and `_ignored_deps` (`:3815-3824`).
    fn apply_parent_use_reinstalls(
        &mut self,
        req: &ResolveRequest,
        lazy: &LazyRepo,
        installed: &[super::InstalledPackage],
        plan: &SolvedPlan,
    ) {
        if req.nodeps {
            return;
        }
        for (cpv, flags, flips) in parent_use_reinstalls(req, lazy, installed, self, plan) {
            self.rebuild.insert(cpv.clone());
            if !flips.is_empty() {
                let applied = self.autounmask_use.entry(cpv.clone()).or_default();
                for flip in flips {
                    if !applied.contains(&flip) {
                        applied.push(flip);
                    }
                }
                applied.sort();
            }
            let entry = self.use_drift.entry(cpv).or_default();
            for flag in flags {
                if !entry.contains(&flag) {
                    entry.push(flag);
                }
            }
            entry.sort();
        }
    }

    /// Installed cpvs with no visible same-slot version `>=` the installed one
    /// that Portage would re-select away from: a named target (`arg_atoms`),
    /// under emptytree (complete mode re-resolves everything from the repo),
    /// or under `--update` with deep (the deep walk reaches the node with
    /// `want_update` true). Without update/deep Portage keeps the installed
    /// instance (`_want_update_pkg` false → the installed early return), so
    /// the set stays empty there and registration/offering are unchanged.
    /// Under `--deep=N` with update only the walk's reach (min depth `<= N`,
    /// [`deep_bounded_depths`]) probes; unlimited deep keeps the historical
    /// whole-installed-world probe.
    /// Portage: depgraph.py:2946-2957 (`_downgrade_probe`), :3805-3809
    /// (`want_update`), :7304-7333 (`_want_update_pkg`).
    fn downgrade_set(
        req: &ResolveRequest,
        lazy: &LazyRepo,
        installed: &[super::InstalledPackage],
        deep: bool,
        bounded_reached: &HashSet<String>,
    ) -> HashSet<String> {
        let mut named = HashSet::new();
        for atom in &req.atoms {
            let Ok(dep) = portage_solver::Dep::parse(atom) else {
                continue;
            };
            // Top-level blockers are an unmerge action, not a merge target.
            if dep.blocker.is_some() {
                continue;
            }
            named.insert(format!("{}", dep.cpn));
        }
        let update_walk = req.empty || (req.update && deep);
        let update_walk_all = update_walk && !matches!(req.deep, Deep::Bounded(_));
        let mut downgrade = HashSet::new();
        for inst in installed {
            let cp = format!("{}/{}", inst.category, inst.package);
            if !named.contains(&cp)
                && !update_walk_all
                && !(req.update && update_walk && bounded_reached.contains(&cp))
            {
                continue;
            }
            let Ok(installed_ver) = portage_solver::Version::parse(&inst.version) else {
                continue;
            };
            let Ok(loaded) = lazy.load_versions(&cp) else {
                continue;
            };
            let mut any_visible = false;
            let mut newer_or_equal = false;
            for record in &loaded {
                if record.slot != inst.slot {
                    continue;
                }
                let Ok(visible) = portage_solver::Version::parse(&record.version) else {
                    continue;
                };
                any_visible = true;
                if visible >= installed_ver {
                    newer_or_equal = true;
                    break;
                }
            }
            // With no visible version at all there is nothing to re-select
            // to, so the installed instance stays (like `_downgrade_probe`
            // returning false when nothing is available).
            if any_visible && !newer_or_equal {
                downgrade.insert(inst.cpv());
            }
        }
        downgrade
    }
}

/// #34 S5 G2 (round 2): installed `(cpv, changed flags)` pairs a planned
/// parent reinstalls through a USE-dep atom (`dev-libs/pg34-clib[f]`
/// required by `pg34-capp` while installed `clib-1` was built `USE=""`):
/// the installed instance's USE does not satisfy the atom, but the
/// same-version repo ebuild reaches the required flags under the current
/// config, so Portage re-selects the repo ebuild (`R` with the changed
/// flags) and expands its deps. When the repo ebuild cannot satisfy the
/// atom either (a default-off flag with no `package.use` line), Portage
/// stops at the autounmask gate instead (rc 1, triage G4a) and no pair is
/// reported.
///
/// `plan` is the solved plan: only atoms from solution members whose deps
/// expand are evaluated, because Portage only re-evaluates atoms of graph
/// members. A USE atom carried by a package the solve never selects (an
/// unselected version, a reachable-but-unmerged cp such as
/// `dev-qt/qtwebengine` for an `app-editors/vim` probe) must not force a
/// reinstall: round 1 evaluated every reachable cp's strings pre-solve and
/// rebuilt `libxml2`/`systemd`/`dbus`/`xmlto`/`curl` on dozens of unrelated
/// probes (bed delta +1208 extras in `-pv`). Fresh members contribute the
/// solved version's strings (the picked version is known post-solve);
/// installed members only when Portage would expand them -- rebuilt
/// members with the config USE (repo strings), kept ones only under deep
/// with the vdb strings/USE (`installed_parsed_deps`,
/// `installed_pkg_iuse_and_use`), skipped as kept leaves without deep
/// (`_ignored_deps`, `depgraph.py:3815-3824`) -- with the same USE source
/// `desired_use` answers them with. `AllOf` groups and satisfied `flag?`
/// conditionals are transparent; `||`/`^^`/`??` choice groups resolve to
/// the taken branch (alternatives the solve edged from the parent, e.g.
/// `virtual/minizip`'s `|| ( zlib[minizip] minizip-ng )` taking installed
/// `zlib`), so a USE atom on an untaken branch (triage G5) never forces a
/// reinstall while a taken one does. A downgraded parent's version changes
/// out from under its strings, so it is skipped.
/// Portage: `depgraph.py:6030-6110` region (`_select_atoms`/`dep_check`
/// re-evaluation), `:3815-3824` (`_ignored_deps`).
/// The solved plan's shape [`parent_use_reinstalls`] evaluates USE-dep
/// atoms against: which `(cp, version)` pairs the solve selected, and
/// which `(parent cp, child cp)` edges it recorded (choice-group branch
/// resolution: an alternative the solve edged from the parent is taken).
struct SolvedPlan {
    members: HashSet<(String, String)>,
    taken: HashSet<(String, String)>,
}

/// Invert one [`resolve_pubgrub`] round's `parents` map
/// (`child cpv -> [(requiring category, package)]`) into the
/// `(parent cp, child cp)` edge set [`SolvedPlan::taken`] records.
fn solution_taken_edges(
    parents: &HashMap<String, Vec<(String, String)>>,
) -> HashSet<(String, String)> {
    let mut taken = HashSet::new();
    for (child_cpv, froms) in parents {
        let Ok(child) = portage_solver::Cpv::parse(child_cpv) else {
            continue;
        };
        let child_cp = format!("{}", child.cpn);
        for (category, package) in froms {
            taken.insert((format!("{category}/{package}"), child_cp.clone()));
        }
    }
    taken
}

fn parent_use_reinstalls(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    kept: &KeptInstalled,
    plan: &SolvedPlan,
) -> Vec<ParentUseReinstall> {
    // Under emptytree every installed cpv already rebuilds; with nothing
    // installed there is no child to reinstall.
    if req.empty || installed.is_empty() {
        return Vec::new();
    }
    // Installed instances by cp (a cp may hold several installed slots).
    let mut by_cp: HashMap<String, Vec<&super::InstalledPackage>> = HashMap::new();
    for inst in installed {
        by_cp
            .entry(format!("{}/{}", inst.category, inst.package))
            .or_default()
            .push(inst);
    }
    // USE-dep atoms grouped by target cp, with the requiring parent's
    // effective USE (for the `?`/`=` kinds, which read the parent's flags).
    // `flippable`: the atom is a plain edge of a built parent (new or rebuilt),
    // not one alternative of a choice group and not a kept install's dep; the
    // walk leaves those unsatisfied, so no flip is planned for them.
    let mut wanted: HashMap<String, Vec<(portage_solver::Dep, HashSet<String>, bool)>> =
        HashMap::new();
    let mut push_entries = |entries: &[portage_solver::DepEntry],
                            parent_use: &HashSet<String>,
                            parent_cp: &str,
                            flippable: bool| {
        let mut stack: Vec<(&portage_solver::DepEntry, bool)> =
            entries.iter().map(|entry| (entry, false)).collect();
        while let Some((entry, in_choice)) = stack.pop() {
            match entry {
                portage_solver::DepEntry::Atom(dep) => {
                    if dep.blocker.is_none()
                        && dep.use_deps.as_ref().is_some_and(|uds| !uds.is_empty())
                    {
                        wanted.entry(format!("{}", dep.cpn)).or_default().push((
                            dep.clone(),
                            parent_use.clone(),
                            flippable && !in_choice,
                        ));
                    }
                }
                portage_solver::DepEntry::UseConditional {
                    flag,
                    negate,
                    children,
                } => {
                    if parent_use.contains(flag.as_str()) != *negate {
                        stack.extend(children.iter().map(|child| (child, in_choice)));
                    }
                }
                portage_solver::DepEntry::AllOf(children) => {
                    stack.extend(children.iter().map(|child| (child, in_choice)));
                }
                // Choice groups resolve to the taken branch: an
                // alternative the solve edged from this parent counts (a
                // USE atom there is really evaluated), an untaken one
                // stays out (triage G5). See the fn doc.
                portage_solver::DepEntry::AnyOf(children)
                | portage_solver::DepEntry::ExactlyOneOf(children)
                | portage_solver::DepEntry::AtMostOneOf(children) => {
                    for child in children {
                        let mut refs = Vec::new();
                        referenced_cpns(std::slice::from_ref(child), &mut refs);
                        if refs
                            .iter()
                            .any(|cp| plan.taken.contains(&(parent_cp.to_string(), cp.clone())))
                        {
                            stack.push((child, true));
                        }
                    }
                }
            }
        }
    };
    // Member-driven parent scan: only solution members whose deps
    // expand contribute USE-dep atoms. Sorted for a stable visit order
    // (`wanted`/`out` downstream are order-insensitive).
    let mut member_list: Vec<&(String, String)> = plan.members.iter().collect();
    member_list.sort();
    for (cp, version) in member_list {
        // Installed member: the version Portage expands -- vdb strings
        // under deep (like `versions_for`, including versions gone from
        // the repo), repo strings otherwise -- with the USE source
        // `desired_use` answers (config USE for rebuild members, vdb USE
        // for kept ones). A downgraded instance's version changes out
        // from under its strings, so it is skipped here (its solved
        // version scans through the fresh branch below); a kept leaf's
        // deps go to `_ignored_deps` without deep, so it contributes
        // nothing.
        if let Some(inst) = by_cp
            .get(cp)
            .and_then(|cands| cands.iter().find(|i| i.version == *version))
        {
            let cpv = inst.cpv();
            if kept.downgrade.contains(&cpv) {
                continue;
            }
            let is_rebuild = kept.rebuild.contains(&cpv);
            // A kept leaf's deps go to `_ignored_deps` without deep -- and
            // past the bound under `--deep=N` -- so it contributes nothing.
            if !is_rebuild && !kept.deep_expands(&cpv) {
                continue;
            }
            let Ok(loaded) = lazy.load_versions(cp) else {
                continue;
            };
            let repo_record = loaded
                .iter()
                .find(|r| r.version == inst.version && r.slot == inst.slot);
            if kept.deep {
                let parsed =
                    lazy.installed_parsed_deps(&inst.category, &inst.package, &inst.version);
                let vdb_use = installed_pkg_iuse_and_use(
                    &lazy.root,
                    &inst.category,
                    &inst.package,
                    &inst.version,
                )
                .1;
                let parent_use = if is_rebuild {
                    match repo_record {
                        Some(record) => lazy.use_of(record),
                        None => {
                            match lazy.installed_record(
                                &inst.category,
                                &inst.package,
                                &inst.version,
                            ) {
                                Some(record) => lazy.use_of(&record),
                                None => vdb_use.clone(),
                            }
                        }
                    }
                } else {
                    vdb_use
                };
                for classes in &parsed {
                    push_entries(
                        classes,
                        &parent_use,
                        &format!("{}/{}", inst.category, inst.package),
                        is_rebuild,
                    );
                }
            } else if let Some(record) = repo_record {
                let parent_use = lazy.use_of(record);
                for classes in &record.deps {
                    push_entries(
                        classes,
                        &parent_use,
                        &format!("{}/{}", inst.category, inst.package),
                        is_rebuild,
                    );
                }
            }
            continue;
        }
        // Fresh member (or a re-selected one, e.g. a G1 downgrade): the
        // solved version's repo strings with the config USE. A solved
        // version with no record cannot happen (offered versions come
        // from these records); skip rather than fall back to every
        // version's strings.
        let Ok(loaded) = lazy.load_versions(cp) else {
            continue;
        };
        let Some(record) = loaded.iter().find(|r| r.version == *version) else {
            continue;
        };
        // Defensive: a member version that is also installed expands from
        // the vdb above, never here.
        if by_cp
            .get(cp)
            .is_some_and(|cands| cands.iter().any(|i| i.cpv() == record.cpv()))
        {
            continue;
        }
        let parent_use = lazy.use_of(record);
        for classes in &record.deps {
            push_entries(classes, &parent_use, cp, true);
        }
    }
    // One load per target cp; union the changed flags across parents.
    let mut out: HashMap<String, (Vec<String>, UseFlips)> = HashMap::new();
    for (cp, atoms) in &wanted {
        let Some(cands) = by_cp.get(cp) else {
            continue;
        };
        let Ok(loaded) = lazy.load_versions(cp) else {
            continue;
        };
        for (atom, parent_use, flippable) in atoms {
            let flippable = *flippable;
            let Some(uds) = atom.use_deps.as_ref() else {
                continue;
            };
            for inst in cands {
                let child_cpv = inst.cpv();
                if kept.rebuild.contains(&child_cpv) || kept.downgrade.contains(&child_cpv) {
                    continue;
                }
                let Ok(cpv) = portage_solver::Cpv::parse(&child_cpv) else {
                    continue;
                };
                // Named-slot and version restrictions still bind: an atom
                // the installed version does not match is an upgrade
                // question, not a parent-USE reinstall.
                if !atom.matches_cpv(&cpv, portage_atom::Slot::parse(&inst.slot).ok().as_ref()) {
                    continue;
                }
                let (vdb_iuse, vdb_use) = installed_pkg_iuse_and_use(
                    &lazy.root,
                    &inst.category,
                    &inst.package,
                    &inst.version,
                );
                if use_deps_satisfied(uds, parent_use, &vdb_iuse, &vdb_use) {
                    continue;
                }
                // The same-version repo ebuild under the current config.
                let Some(record) = loaded
                    .iter()
                    .find(|r| r.version == inst.version && r.slot == inst.slot)
                else {
                    continue;
                };
                let mut effective = lazy.use_of(record);
                let repo_iuse: HashSet<String> = parse_iuse(&record.iuse).into_iter().collect();
                // `--autounmask-use`: when the config USE misses the
                // atom, the same flip Portage suggests (`need_config_change`)
                // plans the rebuild with the flipped flags; the validator
                // still checks the unflipped config USE, so the change is
                // reported too.
                let mut flips: Vec<(String, bool)> = Vec::new();
                if !use_deps_satisfied(uds, parent_use, &repo_iuse, &effective) {
                    if !req.autounmask_suggest_use || !flippable {
                        continue;
                    }
                    let plain = evaluated_plain_use_deps(uds, parent_use);
                    let Some(flip) = lazy
                        .gate()
                        .repo_candidates(&inst.category, &inst.package)
                        .ok()
                        .and_then(|candidates| {
                            candidates
                                .iter()
                                .find(|c| c.version == inst.version)
                                .and_then(|c| {
                                    suggested_use_flip(
                                        c,
                                        &inst.category,
                                        &inst.package,
                                        &plain,
                                        &req.config,
                                    )
                                })
                        })
                    else {
                        continue;
                    };
                    for (flag, enabled) in &flip {
                        if *enabled {
                            effective.insert(flag.clone());
                        } else {
                            effective.remove(flag);
                        }
                    }
                    if !use_deps_satisfied(uds, parent_use, &repo_iuse, &effective) {
                        continue;
                    }
                    flips = flip;
                }
                let flags = changed_use_dep_flags(uds, parent_use, &vdb_use, &effective);
                let entry = out.entry(child_cpv).or_default();
                for flag in flags {
                    if !entry.0.contains(&flag) {
                        entry.0.push(flag);
                    }
                }
                for flip in flips {
                    if !entry.1.contains(&flip) {
                        entry.1.push(flip);
                    }
                }
            }
        }
    }
    let mut out: Vec<ParentUseReinstall> = out
        .into_iter()
        .map(|(cpv, (flags, flips))| (cpv, flags, flips))
        .collect();
    for (_, flags, flips) in &mut out {
        flags.sort();
        flips.sort();
    }
    out
}

/// `uds` with the parent-relative forms (`flag?`, `flag=`, ...) evaluated
/// against `parent_use`, as plain `flag` / `-flag` requirements: the shape
/// `suggested_use_flip` consults. A form that asks nothing is dropped.
fn evaluated_plain_use_deps(
    uds: &[portage_atom::UseDep],
    parent_use: &HashSet<String>,
) -> Vec<portage_dep::UseDep> {
    use portage_atom::UseDepKind;
    let mut out = Vec::new();
    for ud in uds {
        let parent_on = parent_use.contains(ud.flag.as_str());
        let want = match ud.kind {
            UseDepKind::Enabled => Some(true),
            UseDepKind::Disabled => Some(false),
            UseDepKind::Conditional => parent_on.then_some(true),
            UseDepKind::ConditionalInverse => (!parent_on).then_some(false),
            UseDepKind::Equal => Some(parent_on),
            UseDepKind::EqualInverse => Some(!parent_on),
        };
        let Some(enabled) = want else {
            continue;
        };
        out.push(portage_dep::UseDep {
            flag: ud.flag.to_string(),
            op: if enabled {
                portage_dep::UseDepOp::Enabled
            } else {
                portage_dep::UseDepOp::Disabled
            },
            default: match ud.default {
                Some(portage_atom::UseDefault::Enabled) => {
                    Some(portage_dep::UseDepDefault::Enabled)
                }
                Some(portage_atom::UseDefault::Disabled) => {
                    Some(portage_dep::UseDepDefault::Disabled)
                }
                None => None,
            },
        });
    }
    out
}

/// Whether a USE-dep list holds for `child_use` (with `child_iuse` for the
/// `(+/-)` fallback when the flag is undefined), given the requiring
/// parent's effective USE. Mirrors the engine's own check
/// (`portage-atom-pubgrub-0.8.0/src/validate.rs`, `resolve_flag_state`
/// plus the per-kind match), including its PMS 8.2.6.4 `[!flag?]`
/// reading (parent off ⇒ the target's flag must be *disabled*).
fn use_deps_satisfied(
    uds: &[portage_atom::UseDep],
    parent_use: &HashSet<String>,
    child_iuse: &HashSet<String>,
    child_use: &HashSet<String>,
) -> bool {
    use portage_atom::UseDepKind;
    uds.iter().all(|ud| {
        let flag = ud.flag.as_str();
        // Portage: `vardb.match` falls back to the `(+/-)` default only
        // when the flag is not in IUSE (`installed_pkg_iuse_and_use` doc).
        let target_on = if child_iuse.contains(flag) {
            child_use.contains(flag)
        } else {
            ud.default == Some(portage_atom::UseDefault::Enabled)
        };
        let parent_on = parent_use.contains(flag);
        match ud.kind {
            UseDepKind::Enabled => target_on,
            UseDepKind::Disabled => !target_on,
            UseDepKind::Conditional => {
                if parent_on {
                    target_on
                } else {
                    true
                }
            }
            UseDepKind::ConditionalInverse => {
                if parent_on {
                    true
                } else {
                    !target_on
                }
            }
            UseDepKind::Equal => target_on == parent_on,
            UseDepKind::EqualInverse => target_on != parent_on,
        }
    })
}

/// The required flags that flip between the installed USE and the repo
/// ebuild's effective USE, for the `R` row's `*` paint (same
/// `use_drift` channel S4 fills).
fn changed_use_dep_flags(
    uds: &[portage_atom::UseDep],
    parent_use: &HashSet<String>,
    vdb_use: &HashSet<String>,
    effective_use: &HashSet<String>,
) -> Vec<String> {
    use portage_atom::UseDepKind;
    let mut flags = Vec::new();
    for ud in uds {
        let flag = ud.flag.as_str();
        let vdb_on = vdb_use.contains(flag);
        let eff_on = effective_use.contains(flag);
        let parent_on = parent_use.contains(flag);
        let flipped = match ud.kind {
            UseDepKind::Enabled => !vdb_on && eff_on,
            UseDepKind::Disabled => vdb_on && !eff_on,
            UseDepKind::Conditional => parent_on && !vdb_on && eff_on,
            UseDepKind::ConditionalInverse => !parent_on && vdb_on && !eff_on,
            UseDepKind::Equal => vdb_on != eff_on && eff_on == parent_on,
            UseDepKind::EqualInverse => vdb_on != eff_on && eff_on != parent_on,
        };
        if flipped {
            flags.push(flag.to_string());
        }
    }
    flags
}

// --- `||` in-graph preference (post-solve reorder fixpoint) ------------------

/// One `||` group's address: the member version whose dep strings hold it,
/// the dep class index (DEPEND/RDEPEND/BDEPEND/PDEPEND/IDEPEND = 0-4, the
/// same order [`version_row`] consumes), and the group's pre-order index
/// among the class's `||` nodes. The index is structural: reordering or
/// dropping branches inside the node itself never moves it, so an override
/// computed from one solve still addresses the same group on the next
/// pass. The one shape that does move it (a nested `||` inside a dropped
/// branch) is caught by the stored content fingerprint instead.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct OrGroupKey {
    cpv: String,
    class: usize,
    index: usize,
}

/// The desired branch order for one [`OrGroupKey`]: `order` is the full
/// branch-key sequence the engine should see (a branch missing from it is
/// dropped from the facts), `fingerprint` the sorted branch keys the order
/// was computed from. An entry whose group content changed addresses a
/// different group and is skipped on apply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct OrGroupOrder {
    fingerprint: Vec<String>,
    order: Vec<String>,
}

/// Per-solve `||` overrides for the pubgrub facts: which `||` groups read
/// in a different branch order (or without a branch) than the ebuild lists
/// them. Pubgrub-only: [`BridgeRepo::versions_for`] applies them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct OrChoiceOverrides {
    groups: HashMap<OrGroupKey, OrGroupOrder>,
}

impl OrChoiceOverrides {
    fn new() -> Self {
        Self::default()
    }

    /// Deterministic rendering for the fixpoint's oscillation history
    /// (fingerprint and order both: two passes can agree on the surviving
    /// branch while disagreeing on what was dropped).
    fn signature(&self) -> String {
        let mut parts: Vec<String> = self
            .groups
            .iter()
            .map(|(key, order)| {
                format!(
                    "{}|{}|{}={}|{}",
                    key.cpv,
                    key.class,
                    key.index,
                    order.fingerprint.join(","),
                    order.order.join(",")
                )
            })
            .collect();
        parts.sort();
        parts.join(";")
    }
}

/// Structural key for one direct `||` branch: the atom's identity (cp,
/// slot pin, version floor, USE deps) for [`portage_solver::DepEntry::Atom`]
/// branches, the nested content for group branches. Two branches naming the
/// same cp in different slots (`|| ( foo:1 foo:2 )`) key differently.
fn or_branch_key(entry: &portage_solver::DepEntry) -> String {
    match entry {
        portage_solver::DepEntry::Atom(dep) => {
            let version_part = match (&dep.op, &dep.version) {
                (Some(op), Some(version)) => {
                    format!("{op:?}{version:?}{}", if dep.glob { "*" } else { "" })
                }
                _ => String::new(),
            };
            let use_part = match &dep.use_deps {
                None => String::new(),
                Some(uds) => {
                    let mut parts: Vec<String> =
                        uds.iter().map(|item| format!("{item:?}")).collect();
                    parts.sort();
                    parts.join(",")
                }
            };
            format!(
                "atom:{}|{:?}|{}|{}",
                dep.cpn, dep.slot_dep, version_part, use_part
            )
        }
        portage_solver::DepEntry::AllOf(children) => format!(
            "all({})",
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
        portage_solver::DepEntry::UseConditional {
            flag,
            negate,
            children,
        } => format!(
            "use({}{}:{})",
            if *negate { "!" } else { "" },
            flag.as_str(),
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
        portage_solver::DepEntry::AnyOf(children) => format!(
            "any({})",
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
        portage_solver::DepEntry::ExactlyOneOf(children) => format!(
            "one({})",
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
        portage_solver::DepEntry::AtMostOneOf(children) => format!(
            "maybe({})",
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

/// Whether any atom in `entries` (nested groups included) is a blocker:
/// groups carrying blockers are never reordered or trimmed (the task's
/// "must not alter blockers" rule).
fn or_subtree_has_blocker(entries: &[portage_solver::DepEntry]) -> bool {
    entries.iter().any(|entry| match entry {
        portage_solver::DepEntry::Atom(dep) => dep.blocker.is_some(),
        portage_solver::DepEntry::UseConditional { children, .. } => {
            or_subtree_has_blocker(children)
        }
        portage_solver::DepEntry::AllOf(children)
        | portage_solver::DepEntry::AnyOf(children)
        | portage_solver::DepEntry::ExactlyOneOf(children)
        | portage_solver::DepEntry::AtMostOneOf(children) => or_subtree_has_blocker(children),
    })
}

/// Apply `overrides` to one dep class: every `||` node is visited in
/// pre-order (the same traversal [`compute_or_overrides`] numbers groups
/// with, so `index` lines up), then the stored order is enforced --
/// branches missing from it are dropped, unknown stored keys ignored. The
/// raw md5-cache strings (`raw_deps`, the merge-order/display source) are
/// untouched: only the parsed facts the engine converts change.
fn apply_or_overrides_to_entries(
    entries: &[portage_solver::DepEntry],
    key_prefix: (&str, usize),
    overrides: &OrChoiceOverrides,
    next_index: &mut usize,
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    entries
        .iter()
        .map(|entry| match entry {
            DepEntry::AnyOf(children) => {
                let index = *next_index;
                *next_index += 1;
                let reordered: Vec<DepEntry> = match overrides.groups.get(&OrGroupKey {
                    cpv: key_prefix.0.to_string(),
                    class: key_prefix.1,
                    index,
                }) {
                    Some(want) => {
                        let live: Vec<String> = children.iter().map(or_branch_key).collect();
                        // A group whose content does not contain the stored
                        // content is a different node (a nested `||` inside
                        // a dropped branch moved the index onto it) and is
                        // left alone. Otherwise the stored order is
                        // enforced for the branches it names; live branches
                        // missing from it were dropped on the analysis pass
                        // and stay dropped, unknown stored keys are ignored.
                        // (`live` is the base record content, which never
                        // changes within a resolve, so a stored entry always
                        // still addresses its own group here.)
                        if !want.fingerprint.iter().all(|key| live.contains(key)) {
                            children.clone()
                        } else {
                            let mut unused: Vec<&DepEntry> = children.iter().collect();
                            let mut out = Vec::new();
                            for key in &want.order {
                                if let Some(pos) =
                                    unused.iter().position(|c| &or_branch_key(c) == key)
                                {
                                    out.push(unused.remove(pos).clone());
                                }
                            }
                            out
                        }
                    }
                    None => children.clone(),
                };
                DepEntry::AnyOf(
                    reordered
                        .into_iter()
                        .map(|child| {
                            apply_or_overrides_to_entry(&child, key_prefix, overrides, next_index)
                        })
                        .collect(),
                )
            }
            DepEntry::AllOf(children) => DepEntry::AllOf(
                children
                    .iter()
                    .map(|child| {
                        apply_or_overrides_to_entry(child, key_prefix, overrides, next_index)
                    })
                    .collect(),
            ),
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => DepEntry::UseConditional {
                flag: *flag,
                negate: *negate,
                children: children
                    .iter()
                    .map(|child| {
                        apply_or_overrides_to_entry(child, key_prefix, overrides, next_index)
                    })
                    .collect(),
            },
            // `^^`/`??` groups are never reordered (task rule), but a
            // nested `||` inside one still takes its own override.
            DepEntry::ExactlyOneOf(children) | DepEntry::AtMostOneOf(children) => {
                let reworked: Vec<DepEntry> = children
                    .iter()
                    .map(|child| {
                        apply_or_overrides_to_entry(child, key_prefix, overrides, next_index)
                    })
                    .collect();
                match entry {
                    DepEntry::ExactlyOneOf(_) => DepEntry::ExactlyOneOf(reworked),
                    _ => DepEntry::AtMostOneOf(reworked),
                }
            }
            _ => entry.clone(),
        })
        .collect()
}

/// Whether a kept installed version's build-time classes reach the engine:
/// expanded under deep, bdeps on, and not rebuilding (a rebuild member
/// already expands every class). Portage's `_add_pkg_deps` traverses
/// DEPEND/BDEPEND for a built package when `bdeps` is `y`/`auto`, blanking
/// them only with `--with-bdeps=n`.
// Portage: _emerge/depgraph.py, _add_pkg_deps (built-package bdeps branch)
fn keeps_buildtime(kept: &KeptInstalled, cpv: &str) -> bool {
    kept.deep_expands(cpv)
        && kept.with_bdeps
        && kept.installed.contains(cpv)
        && !kept.rebuild.contains(cpv)
}

/// Fold DEPEND/BDEPEND into RDEPEND for [`keeps_buildtime`] versions: the
/// engine answers a kept installed version with its runtime classes only, so
/// its build-time edges would never solve. Display still reads the raw split.
fn fold_buildtime_for_kept(
    classes: [Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    let [depend, rdepend, bdepend, pdepend, idepend] = classes;
    let mut runtime = rdepend;
    runtime.extend(depend);
    runtime.extend(bdepend);
    [Vec::new(), runtime, Vec::new(), pdepend, idepend]
}

/// Apply `overrides` to all five dep classes: the traversal both
/// [`BridgeRepo::versions_for`] (engine facts) and [`or_member_view`]
/// (post-solve analysis) share, so a group index computed from one solve
/// addresses the same group on the next pass. The `||` counter restarts
/// per class (the class rides in the key); `^^`/`??` nodes are traversed
/// but never reordered.
fn apply_or_overrides_to_classes(
    classes: &[Vec<portage_solver::DepEntry>; 5],
    cpv: &str,
    overrides: &OrChoiceOverrides,
) -> [Vec<portage_solver::DepEntry>; 5] {
    std::array::from_fn(|class| {
        let mut next_index = 0;
        apply_or_overrides_to_entries(&classes[class], (cpv, class), overrides, &mut next_index)
    })
}

/// The [`apply_or_overrides_to_entries`] rule over one entry (for `||`
/// children that are groups themselves).
fn apply_or_overrides_to_entry(
    entry: &portage_solver::DepEntry,
    key_prefix: (&str, usize),
    overrides: &OrChoiceOverrides,
    next_index: &mut usize,
) -> portage_solver::DepEntry {
    apply_or_overrides_to_entries(
        std::slice::from_ref(entry),
        key_prefix,
        overrides,
        next_index,
    )
    .into_iter()
    .next()
    .expect("a one-entry override keeps one entry")
}

/// The engine's view of one solution member's dep classes: the same source
/// [`BridgeRepo::versions_for`] hands the engine (repo md5-cache, or the
/// vdb reader for a deep installed member), with the G3 self-cycle rule
/// and the current `||` overrides applied, plus the member's effective USE
/// (the same source [`BridgeRepo::desired_use`] answers). `None` for a
/// kept leaf (the engine sees empty deps) or a member with no record.
#[allow(clippy::too_many_arguments)]
fn or_member_view(
    lazy: &LazyRepo,
    kept: &KeptInstalled,
    installed: &[super::InstalledPackage],
    cp: &str,
    version: &str,
    overrides: &OrChoiceOverrides,
) -> Option<([Vec<portage_solver::DepEntry>; 5], HashSet<String>)> {
    let cpv = format!("{cp}-{version}");
    // Same leaf rule as `versions_for`: a kept non-rebuild member past the
    // `--deep=N` bound contributes no edges, so none of its `||` groups is
    // evaluated.
    if !kept.expands(&cpv) {
        return None;
    }
    let loaded = lazy.load_versions(cp).ok()?;
    let repo_record = loaded.iter().find(|record| record.version == version);
    // Classes: the vdb reader for an expanding installed member (like
    // `versions_for`, including versions gone from the repo), otherwise
    // the repo record.
    let (classes, slot) = match (
        kept.installed.contains(&cpv)
            && (kept.deep_expands(&cpv) || (kept.deep && kept.rebuild.contains(&cpv))),
        cp.split_once('/'),
    ) {
        (true, Some((category, package))) => {
            let classes = lazy.installed_parsed_deps(category, package, version);
            let slot = repo_record.map_or_else(
                || {
                    lazy.installed_record(category, package, version)
                        .map(|record| record.slot)
                        .unwrap_or_default()
                },
                |record| record.slot.clone(),
            );
            (classes, slot)
        }
        _ => {
            let record = repo_record?;
            (record.deps.clone(), record.slot.clone())
        }
    };
    // Same fold as `versions_for`, so the `||` override indices and the walk
    // simulation see the classes the engine solves under.
    let classes = if keeps_buildtime(kept, &cpv) {
        fold_buildtime_for_kept(classes)
    } else {
        classes
    };
    // USE: the vdb flags for an expanding kept member, else the config USE of
    // the repo record (like `desired_use`; an installed-only version with
    // no repo record answers empty there too).
    let use_set =
        if kept.deep_expands(&cpv) && kept.installed.contains(&cpv) && !kept.rebuild.contains(&cpv)
        {
            match cp.split_once('/') {
                Some((category, package)) => {
                    installed_pkg_iuse_and_use(&lazy.root, category, package, version).1
                }
                None => HashSet::new(),
            }
        } else if let Some(record) = repo_record {
            lazy.use_of(record)
        } else {
            HashSet::new()
        };
    // What the engine converts: the G3 self-cycle strip, then the current
    // `||` overrides (the shared traversal, so group indices line up with
    // the facts `versions_for` hands the engine).
    let stripped = join_same_package_atoms(
        lazy,
        installed,
        without_absent_alternatives(
            lazy,
            installed,
            &without_self_alternatives(cp, &slot, installed, &classes),
        ),
    );
    Some((
        apply_or_overrides_to_classes(&stripped, &cpv, overrides),
        use_set,
    ))
}

/// Every atom under one `||` branch (direct or nested in a plain group).
fn or_branch_atoms<'a>(
    branch: &'a portage_solver::DepEntry,
    out: &mut Vec<&'a portage_solver::Dep>,
) {
    match branch {
        portage_solver::DepEntry::Atom(dep) => out.push(dep),
        portage_solver::DepEntry::AllOf(children) => {
            for child in children {
                or_branch_atoms(child, out);
            }
        }
        // A conditional or nested choice as a direct `||` branch: its atoms
        // still name the packages the branch would merge.
        portage_solver::DepEntry::UseConditional { children, .. } => {
            for child in children {
                or_branch_atoms(child, out);
            }
        }
        portage_solver::DepEntry::AnyOf(children)
        | portage_solver::DepEntry::ExactlyOneOf(children)
        | portage_solver::DepEntry::AtMostOneOf(children) => {
            for child in children {
                or_branch_atoms(child, out);
            }
        }
    }
}

/// Whether one `||` branch is the branch Portage would take: every package
/// it names is selected independently of this group (in the plan *and*
/// required from another parent or as a root target) *before* this group
/// resolves in Portage's walk (a package added later, like util-linux
/// behind the pager root, never won the group), its atoms match the
/// planned versions (slot pins still bind), and its USE deps hold under
/// the member's effective USE. `installed_blocking` names a direct atom
/// branch an installed instance satisfies while it is not the desired one:
/// the engine's installed-preference takes it regardless of branch order
/// (`provider/solve.rs`), so reordering alone cannot fix the group and the
/// branch is dropped from the facts instead.
struct OrBranchStanding {
    qualifies: bool,
    installed_blocking: bool,
}

#[allow(clippy::too_many_arguments)]
fn or_branch_standing(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    branch: &portage_solver::DepEntry,
    member_cp: &str,
    member_cpv: &str,
    class: usize,
    index: usize,
    walk: &WalkOrder,
    member_use: &HashSet<String>,
    plan_ver: &HashMap<String, String>,
    taken: &HashSet<(String, String)>,
    root_cps: &HashSet<String>,
) -> OrBranchStanding {
    let not_qualifying = OrBranchStanding {
        qualifies: false,
        installed_blocking: false,
    };
    let mut atoms = Vec::new();
    or_branch_atoms(branch, &mut atoms);
    if atoms.is_empty() {
        return not_qualifying;
    }
    let direct_atom = match branch {
        portage_solver::DepEntry::Atom(dep) => Some(dep),
        _ => None,
    };
    // Group branches (`( a b )`, conditionals) reorder only: dropping one
    // of several packages is never faithful.
    let mut installed_blocking = false;
    if let Some(dep) = direct_atom {
        let cp = format!("{}", dep.cpn);
        if installed_satisfies_self(dep, &cp, installed) {
            installed_blocking = true;
        }
    }
    for atom in atoms {
        let cp = format!("{}", atom.cpn);
        // Independently selected: in the plan, and required from somewhere
        // other than this group (another parent's edge, or the probe's own
        // target). A package the solve merged only through this group
        // (gnome-keyring via the virtual) is not.
        let Some(plan_version) = plan_ver.get(&cp) else {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        };
        if !root_cps.contains(&cp)
            && !taken
                .iter()
                .any(|(parent, child)| child == &cp && parent != member_cp)
        {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        }
        // Walk-ordered: in Portage's walk the group resolves against the
        // graph as it stands then, so an alternative added only later (or
        // never — a complete-mode latecomer the walk never reaches) cannot
        // have won it. A member the walk never reaches keeps the old
        // order-blind answer: there is no walk information to refine it.
        let early = match (
            walk.added.get(&cp),
            walk.resolved.get(&(member_cpv.to_string(), class, index)),
        ) {
            (Some(added), Some(resolved)) => added < resolved,
            _ => !walk.added.contains_key(member_cp),
        };
        if !early {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        }
        // The atom must match the planned version: a slot pin naming
        // another slot (or a version floor the plan does not satisfy) is a
        // different choice, not this branch winning.
        let plan_cpv = format!("{cp}-{plan_version}");
        let Ok(cpv) = portage_solver::Cpv::parse(&plan_cpv) else {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        };
        let slot = lazy
            .load_versions(&cp)
            .ok()
            .and_then(|versions| {
                versions
                    .into_iter()
                    .find(|record| record.version == *plan_version)
            })
            .map(|record| record.slot);
        let Some(slot) = slot else {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        };
        if !atom.matches_cpv(&cpv, portage_atom::Slot::parse(&slot).ok().as_ref()) {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        }
        // USE deps still bind: a branch Portage would reject (or
        // autounmask-gate) is not the faithful pick.
        if let Some(uds) = atom.use_deps.as_ref()
            && !uds.is_empty()
        {
            let record = lazy
                .load_versions(&cp)
                .ok()
                .and_then(|versions| versions.into_iter().find(|r| r.version == *plan_version));
            let Some(record) = record else {
                return OrBranchStanding {
                    qualifies: false,
                    installed_blocking,
                };
            };
            let repo_iuse: HashSet<String> = parse_iuse(&record.iuse).into_iter().collect();
            if !use_deps_satisfied(uds, member_use, &repo_iuse, &lazy.use_of(&record)) {
                return OrBranchStanding {
                    qualifies: false,
                    installed_blocking,
                };
            }
        }
    }
    OrBranchStanding {
        qualifies: true,
        installed_blocking,
    }
}

/// Visit every `||` node in one dep class in pre-order (the same traversal
/// [`apply_or_overrides_to_entries`] numbers groups with): collected as
/// `(index, children snapshot, active under the member USE)`. `^^`/`??`
/// nodes are traversed but never collected.
fn visit_or_groups(
    entries: &[portage_solver::DepEntry],
    member_use: &HashSet<String>,
    active: bool,
    next_index: &mut usize,
    out: &mut Vec<(usize, Vec<portage_solver::DepEntry>, bool)>,
) {
    use portage_solver::DepEntry;
    for entry in entries {
        match entry {
            DepEntry::AnyOf(children) => {
                let index = *next_index;
                *next_index += 1;
                out.push((index, children.clone(), active));
                for child in children {
                    visit_or_groups(
                        std::slice::from_ref(child),
                        member_use,
                        active,
                        next_index,
                        out,
                    );
                }
            }
            DepEntry::AllOf(children) => {
                visit_or_groups(children, member_use, active, next_index, out);
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                let child_active = active && (member_use.contains(flag.as_str()) != *negate);
                visit_or_groups(children, member_use, child_active, next_index, out);
            }
            DepEntry::ExactlyOneOf(children) | DepEntry::AtMostOneOf(children) => {
                visit_or_groups(children, member_use, active, next_index, out);
            }
            _ => {}
        }
    }
}

/// Portage's graph-fill order simulated over one solved plan: which
/// packages are already in the digraph when each `||` group resolves.
/// `added` maps `cp` to its `_add_pkg` step; `resolved` maps
/// `(member cpv, dep class, group index)` to its disjunction-pop step.
/// A member or alternative the walk never reaches (complete-mode
/// latecomers) has no entry and counts as added last.
/// // Portage: `_emerge/depgraph.py`, `_create_graph`.
struct WalkOrder {
    added: HashMap<String, usize>,
    resolved: HashMap<(String, usize, usize), usize>,
}

/// Active plain (non-`||`) atoms of one dep class in written order: what
/// `_queue_disjunctive_deps` yields for immediate `_add_dep` (`^^`/`??`
/// groups are transparent there, as in `dep_zapdeps`; `||` branches are
/// not collected — they enter at resolution time).
fn walk_plain_children(
    entries: &[portage_solver::DepEntry],
    member_use: &HashSet<String>,
    active: bool,
    out: &mut Vec<String>,
) {
    use portage_solver::DepEntry;
    for entry in entries {
        match entry {
            DepEntry::Atom(dep) => {
                if active && dep.blocker.is_none() {
                    out.push(format!("{}", dep.cpn));
                }
            }
            DepEntry::AllOf(children) => {
                walk_plain_children(children, member_use, active, out);
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                walk_plain_children(
                    children,
                    member_use,
                    active && (member_use.contains(flag.as_str()) != *negate),
                    out,
                );
            }
            // A `||` branch's atoms enter only when the group resolves.
            DepEntry::AnyOf(_) => {}
            DepEntry::ExactlyOneOf(children) | DepEntry::AtMostOneOf(children) => {
                walk_plain_children(children, member_use, active, out);
            }
        }
    }
}

/// Dep classes in the order `_add_pkg_deps` processes them (build-time
/// classes queue their disjunctions last, so those pop first).
const WALK_CLASS_ORDER: [usize; 5] = [1, 4, 3, 0, 2];

/// One queued disjunction frame: a member's `||` groups of one dep class
/// in written order (frames pop LIFO across members and classes).
struct WalkFrame {
    member_cp: String,
    member_cpv: String,
    class: usize,
    groups: Vec<(usize, Vec<portage_solver::DepEntry>)>,
}

/// Append-only walk add: first add wins (`previously_added` is never
/// re-pushed), and only plan members enter the graph.
fn walk_add(
    walk: &mut WalkOrder,
    step: &mut usize,
    stack: &mut Vec<(String, String)>,
    plan_ver: &HashMap<&str, &str>,
    cp: &str,
) {
    if plan_ver.contains_key(cp) && !walk.added.contains_key(cp) {
        walk.added.insert(cp.to_string(), *step);
        *step += 1;
        stack.push((cp.to_string(), plan_ver[cp].to_string()));
    }
}

/// Simulate `_create_graph` over the solved plan: roots first (in
/// request-atom order), then a LIFO package stack for plain deps plus a
/// LIFO disjunction stack for `||` groups (drained only when the package
/// stack empties). Taken children of a group resolve after every group
/// of their frame (`_select_atoms` finishes before `_minimize_children`
/// adds anything), so they never count as in-graph for their own frame.
fn simulate_walk_order(
    order: &[(String, String)],
    parents: &HashMap<String, Vec<(String, String)>>,
    root_order: &[String],
    views: &HashMap<String, ([Vec<portage_solver::DepEntry>; 5], HashSet<String>)>,
) -> WalkOrder {
    let plan_ver: HashMap<&str, &str> = order
        .iter()
        .map(|(cp, version)| (cp.as_str(), version.as_str()))
        .collect();
    let taken = solution_taken_edges(parents);
    let mut walk = WalkOrder {
        added: HashMap::new(),
        resolved: HashMap::new(),
    };
    let mut step: usize = 0;
    let mut stack: Vec<(String, String)> = Vec::new();
    for cp in root_order {
        walk_add(&mut walk, &mut step, &mut stack, &plan_ver, cp);
    }
    // One frame per (member, class): its groups in written order.
    let mut disj: Vec<WalkFrame> = Vec::new();
    while !stack.is_empty() || !disj.is_empty() {
        while let Some((cp, version)) = stack.pop() {
            let cpv = format!("{cp}-{version}");
            let Some((classes, use_set)) = views.get(&cpv) else {
                continue;
            };
            for class in WALK_CLASS_ORDER {
                let mut plain = Vec::new();
                walk_plain_children(&classes[class], use_set, true, &mut plain);
                for child in &plain {
                    walk_add(&mut walk, &mut step, &mut stack, &plan_ver, child);
                }
                let mut found = Vec::new();
                let mut next_index = 0;
                visit_or_groups(&classes[class], use_set, true, &mut next_index, &mut found);
                let frame: Vec<(usize, Vec<portage_solver::DepEntry>)> = found
                    .into_iter()
                    .filter(|(_, children, active)| *active && !children.is_empty())
                    .map(|(index, children, _)| (index, children))
                    .collect();
                if !frame.is_empty() {
                    disj.push(WalkFrame {
                        member_cp: cp.clone(),
                        member_cpv: cpv.clone(),
                        class,
                        groups: frame,
                    });
                }
            }
        }
        if let Some(frame) = disj.pop() {
            for (index, _) in &frame.groups {
                walk.resolved
                    .insert((frame.member_cpv.clone(), frame.class, *index), step);
                step += 1;
            }
            for (_, children) in &frame.groups {
                for branch in children {
                    let mut atoms = Vec::new();
                    or_branch_atoms(branch, &mut atoms);
                    for atom in atoms {
                        let child = format!("{}", atom.cpn);
                        if taken.contains(&(frame.member_cp.clone(), child.clone())) {
                            walk_add(&mut walk, &mut step, &mut stack, &plan_ver, &child);
                        }
                    }
                }
            }
        }
    }
    walk
}

/// The desired `||` facts for the next solve, from the solved plan: for
/// every `||` group in the deps of a selected member (as the engine saw
/// them, G3 strip and current overrides included), the first-listed
/// independently-selected branch moves first (the engine's final fallback
/// is the first-listed alternative), and an installed-satisfying direct
/// branch that is not that pick is dropped (the engine's
/// installed-preference ignores order, so keeping it would keep the wrong
/// pick). Portage: atoms for already-in-graph packages preferred
/// (`depgraph.py:778-793`), with the in-bin in-graph promotion over an
/// installed-only alternative (`dep_check.py` `dep_zapdeps`). Groups with
/// no independently-selected branch, with blockers, or behind an
/// unsatisfied USE conditional keep their facts: the engine and Portage
/// already agree there (first-listed fallback on both sides).
#[allow(clippy::too_many_arguments)]
fn compute_or_overrides(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    kept: &KeptInstalled,
    installed: &[super::InstalledPackage],
    order: &[(String, String)],
    parents: &HashMap<String, Vec<(String, String)>>,
    root_cps: &HashSet<String>,
    current: &OrChoiceOverrides,
) -> OrChoiceOverrides {
    if req.nodeps {
        return current.clone();
    }
    let taken = solution_taken_edges(parents);
    let plan_ver: HashMap<String, String> = order
        .iter()
        .map(|(cp, version)| (cp.clone(), version.clone()))
        .collect();
    // Request-atom order: the walk appends arguments in order (popped
    // reversed), so every root is in the graph before any group resolves.
    let mut root_order = Vec::new();
    for atom in &req.atoms {
        let Ok(dep) = portage_solver::Dep::parse(atom) else {
            continue;
        };
        if dep.blocker.is_some() {
            continue;
        }
        let cp = format!("{}", dep.cpn);
        if !root_order.contains(&cp) {
            root_order.push(cp);
        }
    }
    let mut member_list: Vec<&(String, String)> = order.iter().collect();
    member_list.sort();
    // One engine-view per member, shared by the walk simulation and the
    // group analysis so both see the same classes and USE.
    let mut views: HashMap<String, ([Vec<portage_solver::DepEntry>; 5], HashSet<String>)> =
        HashMap::new();
    for (cp, version) in member_list.clone() {
        if let Some(view) = or_member_view(lazy, kept, installed, cp, version, current) {
            views.insert(format!("{cp}-{version}"), view);
        }
    }
    let walk = simulate_walk_order(order, parents, &root_order, &views);
    let mut groups = OrChoiceOverrides::new();
    for (cp, version) in member_list {
        let Some((classes, member_use)) = views.get(&format!("{cp}-{version}")) else {
            continue;
        };
        let member_cpv = format!("{cp}-{version}");
        for (class, entries) in classes.iter().enumerate() {
            let mut found = Vec::new();
            let mut next_index = 0;
            visit_or_groups(entries, member_use, true, &mut next_index, &mut found);
            for (index, children, active) in found {
                if !active || children.is_empty() {
                    continue;
                }
                if or_subtree_has_blocker(&children) {
                    continue;
                }
                let keys: Vec<String> = children.iter().map(or_branch_key).collect();
                let mut fingerprint = keys.clone();
                fingerprint.sort();
                let standings: Vec<OrBranchStanding> = children
                    .iter()
                    .map(|branch| {
                        or_branch_standing(
                            lazy,
                            installed,
                            branch,
                            cp,
                            &member_cpv,
                            class,
                            index,
                            &walk,
                            member_use,
                            &plan_ver,
                            &taken,
                            root_cps,
                        )
                    })
                    .collect();
                let desired = standings.iter().position(|standing| standing.qualifies);
                let mut ordered = Vec::new();
                if let Some(first) = desired {
                    ordered.push(keys[first].clone());
                }
                for (pos, key) in keys.iter().enumerate() {
                    if Some(pos) == desired {
                        continue;
                    }
                    // An installed-satisfying branch the faithful pick does
                    // not need: the engine would take it over any order, so
                    // it leaves the facts (like the G3 self-cycle drop; the
                    // branch stays merged when another parent needs it).
                    // Only when a desired pick exists: without one the
                    // engine and Portage already agree on the installed
                    // branch (the xapp/zlib shape), and dropping it would
                    // force the untaken alternative instead.
                    if desired.is_some() && standings[pos].installed_blocking {
                        pg_trace(
                            &mut std::io::stderr(),
                            format_args!("pg-or-drop {cp}-{version} [{class}:{index}] {key}"),
                        );
                        continue;
                    }
                    ordered.push(key.clone());
                }
                if ordered.len() != children.len() || ordered.iter().ne(keys.iter()) {
                    pg_trace(
                        &mut std::io::stderr(),
                        format_args!(
                            "pg-or-group {cp}-{version} [{class}:{index}] -> {}",
                            ordered.join(" | ")
                        ),
                    );
                }
                groups.groups.insert(
                    OrGroupKey {
                        cpv: format!("{cp}-{version}"),
                        class,
                        index,
                    },
                    OrGroupOrder {
                        fingerprint,
                        order: ordered,
                    },
                );
            }
        }
    }
    groups
}

// --- PubGrub backend -------------------------------------------------------

/// Whether the pubgrub-bridge trace is active (`PORTUALE_PG_TRACE=1`).
fn pg_trace_enabled() -> bool {
    std::env::var("PORTUALE_PG_TRACE").is_ok_and(|value| value == "1")
}

/// Write one trace `line`; no-op unless [`pg_trace_enabled`].
fn pg_trace(out: &mut dyn Write, line: fmt::Arguments) {
    if pg_trace_enabled() {
        let _ = writeln!(out, "{line}");
    }
}

/// One `pg-installed` line for an installed package.
fn pg_installed_line(
    inst: &super::InstalledPackage,
    policy: portage_atom_pubgrub::InstalledPolicy,
) -> String {
    format!(
        "pg-installed {} slot={} policy={policy:?}",
        inst.cpv(),
        inst.slot
    )
}

/// `portage-atom-pubgrub` over portuale's facts: the [`super::Resolver`]
/// behind [`super::SolverKind::PubGrub`].
pub struct PubGrubResolver;

impl PortualeResolver for PubGrubResolver {
    fn resolve(&self, req: &ResolveRequest) -> Result<GraphResult, super::Error> {
        let result = match resolve_pubgrub(req) {
            Ok(result) if !reports_failure(&result) => return Ok(result),
            Ok(result) => result,
            // The engine found no solution: the walk's report replaces the
            // engine-native text when the walk fails too.
            Err(detail) => {
                return match super::backtracking_resolve(req) {
                    Ok(walk) if !reports_failure(&walk) => Err(super::Error::Detail(detail)),
                    walk => walk,
                };
            }
        };
        // Both solvers fail: Portage prints every package it walked before the
        // failure, which the solver's single failing branch cannot reproduce, so
        // the walk's own report (rows, notices, exit) stands in for it. A failure
        // only the solver reaches keeps the solver's report.
        // Portage: depgraph.py, _create_graph (partial merge list on failure)
        match super::backtracking_resolve(req) {
            Ok(walk) if !reports_failure(&walk) => Ok(result),
            walk => walk,
        }
    }
}

/// Whether the settled result ends the run with a failure report (an abort, a
/// circular dependency, a disclosed miss, an autounmask gate or a slot conflict).
fn reports_failure(result: &GraphResult) -> bool {
    matches!(result.outcome, super::ResolveOutcome::Aborted { .. })
        || !result.circular_deps.is_empty()
        || !result.virtual_cycle.is_empty()
        || !result.masked_deps.is_empty()
        || !result.use_unsat_deps.is_empty()
        || !result.plain_miss_deps.is_empty()
        || !result.autounmask_use_changes.is_empty()
        || !result.slot_conflicts.is_empty()
}

/// Facts over a [`LazyRepo`]: answers from memoized per-CPN loads, so the
/// provider only ever pays for the closure.
struct BridgeRepo {
    lazy: LazyRepo,
    kept: KeptInstalled,
    /// Installed cpvs for the G3 self-cycle rule (an alternative an installed
    /// instance satisfies is kept). Pubgrub only: the backtracking walk
    /// never sees this.
    installed: Vec<super::InstalledPackage>,
    /// #34 S5 G5/G6: the current `||` reorder/drop pass. Pubgrub only, for
    /// the same reason as `installed`.
    or_overrides: OrChoiceOverrides,
    /// The run's progress counters, when `PORTUALE_EVENT_FD` named a sink.
    /// Only bumped here, never read: the engine cannot see them.
    progress: Option<std::sync::Arc<portage_util::ProgressCounters>>,
}

impl portage_atom_pubgrub::PackageRepository for BridgeRepo {
    fn all_packages(&self) -> Vec<portage_solver::Cpn> {
        self.lazy.closure_cpns()
    }

    fn versions_for(
        &self,
        cpn: &portage_solver::Cpn,
    ) -> Vec<(portage_solver::Cpv, portage_atom_pubgrub::PackageVersions)> {
        if let Some(progress) = &self.progress {
            progress.bump_nodes();
        }
        let cp = format!("{cpn}");
        let versions = self.lazy.load_versions(&cp).unwrap_or_default();
        let mut out = Vec::new();
        for record in &versions {
            // #34 S2: without deep, an installed package that is not being rebuilt
            // is a leaf: Portage sends its deps to `_ignored_deps` instead of
            // expanding them. under `--deep=N` only installed cpvs
            // inside the bounded pre-solve BFS set expand. The trace then
            // shows no edges for it, like the engine.
            // Portage: depgraph.py:3815-3824, :7359-7375
            let leaf = !self.kept.expands(&record.cpv());
            // #34 S3: under deep, an installed cpv's deps come from the vdb
            // (the default resolver's dynamic-deps reader), not the repo
            // md5-cache: Portage expands the installed node with the flags it
            // was built with. Portage: FakeVartree.py, _apply_dynamic_deps.
            let vdb_classes;
            let cpv = record.cpv();
            let classes: &[Vec<portage_solver::DepEntry>; 5] = match (
                self.kept.installed.contains(&cpv)
                    && (self.kept.deep_expands(&cpv)
                        || (self.kept.deep && self.kept.rebuild.contains(&cpv))),
                cp.split_once('/'),
            ) {
                (true, Some((category, package))) => {
                    vdb_classes =
                        self.lazy
                            .installed_parsed_deps(category, package, &record.version);
                    &vdb_classes
                }
                _ => &record.deps,
            };
            // One line per referenced CPN per dep class, for the S0 chain walk.
            if pg_trace_enabled() && !leaf {
                const CLASSES: [&str; 5] = ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"];
                let parent = record.cpv();
                for (class, deps) in CLASSES.iter().zip(classes.iter()) {
                    let mut refs = Vec::new();
                    referenced_cpns(deps, &mut refs);
                    for child in refs {
                        pg_trace(
                            &mut std::io::stderr(),
                            format_args!("pg-edge {parent} -> {child} ({class})"),
                        );
                    }
                }
            }
            let empty: [Vec<portage_solver::DepEntry>; 5] = Default::default();
            // #34 S5 G3: drop a `||` alternative naming this candidate's own
            // cp-slot (a direct self-cycle Portage avoids at selection), so
            // the engine takes the sibling (go picks go-bootstrap).
            // #34 S5 G5/G6: then the `||` reorder/drop pass (an
            // already-in-graph alternative first, an installed wrong pick
            // dropped), so the engine takes the in-graph branch Portage
            // prefers (`depgraph.py:778-793`).
            let deps = if leaf {
                empty
            } else {
                // A kept installed version expanded under deep with bdeps
                // on folds its build-time classes into the runtime view the
                // engine reads for it.
                let folded;
                let classes: &[Vec<portage_solver::DepEntry>; 5] =
                    if keeps_buildtime(&self.kept, &record.cpv()) {
                        folded = fold_buildtime_for_kept(classes.clone());
                        &folded
                    } else {
                        classes
                    };
                let stripped = join_same_package_atoms(
                    &self.lazy,
                    &self.installed,
                    without_absent_alternatives(
                        &self.lazy,
                        &self.installed,
                        &without_self_alternatives(&cp, &record.slot, &self.installed, classes),
                    ),
                );
                apply_or_overrides_to_classes(&stripped, &record.cpv(), &self.or_overrides)
            };
            if let Some(row) = version_row(record, deps) {
                count_version_deps(self.progress.as_deref(), &row.1);
                out.push(row);
            }
        }
        // #34 S3: installed versions absent from the repo are offered with
        // their vdb deps, so the crate's empty-deps stub
        // (`provider/mod.rs:742-753`) never stands in for them. Portage
        // expands them from the vdb with moves applied
        // (resolve/installed_meta.rs:126-130).
        if self.kept.deep
            && let Some((category, package)) = cp.split_once('/')
        {
            for (version, _, _) in installed_candidates(&self.lazy.root, category, package) {
                if versions.iter().any(|v| v.version == version) {
                    continue;
                }
                // #34 S5 G1: never offer a masked installed-only version
                // Portage downgrades away from: the crate's `max()` would
                // keep it, where Portage re-selects the best visible
                // version (`UD`) and expands that version's deps.
                if self.kept.downgrade.contains(&format!("{cp}-{version}")) {
                    continue;
                }
                let Some(record) = self.lazy.installed_record(category, package, &version) else {
                    continue;
                };
                if pg_trace_enabled() {
                    const CLASSES: [&str; 5] =
                        ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"];
                    let parent = record.cpv();
                    for (class, deps) in CLASSES.iter().zip(record.deps.iter()) {
                        let mut refs = Vec::new();
                        referenced_cpns(deps, &mut refs);
                        for child in refs {
                            pg_trace(
                                &mut std::io::stderr(),
                                format_args!("pg-edge {parent} -> {child} ({class})"),
                            );
                        }
                    }
                }
                // Same kept-buildtime fold as the repo path above.
                // Past the `--deep=N` bound the offer is a leaf (empty
                // deps), like the repo path above.
                let leaf = !self.kept.expands(&record.cpv());
                let kept_folded;
                let source: &[Vec<portage_solver::DepEntry>; 5] =
                    if keeps_buildtime(&self.kept, &record.cpv()) {
                        kept_folded = fold_buildtime_for_kept(record.deps.clone());
                        &kept_folded
                    } else {
                        &record.deps
                    };
                let empty: [Vec<portage_solver::DepEntry>; 5] = Default::default();
                if let Some(row) = version_row(
                    &record,
                    if leaf {
                        empty
                    } else {
                        // #34 S5 G3: same self-cycle rule as the repo path above.
                        // #34 S5 G5/G6: same `||` reorder/drop pass.
                        apply_or_overrides_to_classes(
                            &join_same_package_atoms(
                                &self.lazy,
                                &self.installed,
                                without_absent_alternatives(
                                    &self.lazy,
                                    &self.installed,
                                    &without_self_alternatives(
                                        &cp,
                                        &record.slot,
                                        &self.installed,
                                        source,
                                    ),
                                ),
                            ),
                            &record.cpv(),
                            &self.or_overrides,
                        )
                    },
                ) {
                    count_version_deps(self.progress.as_deref(), &row.1);
                    out.push(row);
                }
            }
        }
        out
    }

    fn desired_use(&self, cpv: &portage_solver::Cpv) -> portage_atom_pubgrub::UseConfig {
        use portage_atom_pubgrub::UseConfig;
        let cp_text = format!("{}", cpv.cpn);
        let version_text = format!("{}", cpv.version);
        let cpv_str = format!("{cp_text}-{version_text}");
        // #34 S3: under deep, an installed cpv keeps the USE it was built
        // with (the vdb), whether or not its version is still in the repo:
        // Portage expands the installed node with `_pkg_use_enabled`, while
        // the config USE (`package.use` included) would wrongly switch its
        // conditional deps on or off. Portage: depgraph.py, _pkg_use_enabled.
        // #34 S4: except a rebuild member, which Portage rebuilds with the
        // current config USE (its `x?` deps switch on for the rebuild, e.g.
        // `R pg34-ulib` pulling `N pg34-uextra`). past the `--deep=N`
        // bound the kept leaf's deps never reach the engine, so the config
        // USE answers there too.
        if self.kept.deep_expands(&cpv_str)
            && self.kept.installed.contains(&cpv_str)
            && !self.kept.rebuild.contains(&cpv_str)
            && let Some((category, package)) = cp_text.split_once('/')
        {
            let (_iuse, use_set) =
                installed_pkg_iuse_and_use(&self.lazy.root, category, package, &version_text);
            let mut use_config = UseConfig::new();
            for flag in &use_set {
                use_config.enable(interned(flag));
            }
            if pg_trace_enabled() {
                let mut flags: Vec<&str> = use_set.iter().map(String::as_str).collect();
                flags.sort();
                pg_trace(
                    &mut std::io::stderr(),
                    format_args!("pg-use {cpv_str} source=vdb {}", flags.join(" ")),
                );
            }
            return use_config;
        }
        let Some(record) = self.lazy.record(&cp_text, &version_text) else {
            return UseConfig::new();
        };
        let mut use_config = UseConfig::new();
        let mut use_set = self.lazy.use_of(&record);
        if let Some(flips) = self.kept.autounmask_use.get(&cpv_str) {
            apply_use_flips(&mut use_set, flips);
        }
        for flag in &use_set {
            use_config.enable(interned(flag));
        }
        if pg_trace_enabled() {
            let mut flags: Vec<&str> = use_set.iter().map(String::as_str).collect();
            flags.sort();
            pg_trace(
                &mut std::io::stderr(),
                format_args!(
                    "pg-use {cp_text}-{version_text} source=config {}",
                    flags.join(" ")
                ),
            );
        }
        use_config
    }
}

/// The pubgrub provider over [`KeptInstalled`]: installed cpvs in
/// `kept.rebuild` register `InstalledPolicy::Rebuild` instead of `Favor` -- without
/// it the `R` row shows but the reinstalled package's DEPEND/BDEPEND never expand.
#[allow(clippy::too_many_arguments)]
fn pubgrub_provider(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    kept: &KeptInstalled,
    installed: &[super::InstalledPackage],
    seed_cpns: &[portage_solver::Cpn],
    overrides: &OrChoiceOverrides,
) -> portage_atom_pubgrub::PortageDependencyProvider {
    use portage_atom_pubgrub::{
        InstalledPackage as BridgeInstalled, InstalledPolicy, PortageDependencyProvider,
        PortagePackage,
    };
    // Reachable conversion, not whole-tree; the provider takes a clone while the
    // mapping keeps the original (memoized maps make the copy cheap).
    let mut provider = PortageDependencyProvider::new_for_targets(
        BridgeRepo {
            lazy: lazy.clone(),
            kept: kept.clone(),
            installed: installed.to_vec(),
            or_overrides: overrides.clone(),
            progress: req.progress.clone(),
        },
        seed_cpns.to_vec(),
    );
    // #34 S2 (moved here from S4): without it `-pve` keeps old installed versions
    // where Portage shows `U`.
    provider.set_rebuild_tree(req.empty);
    // Ported from portage-cli src/query/depgraph/round.rs (MIT, Luca Barbato)
    let deep = !matches!(req.deep, Deep::NotRequested);
    // The walk clears selective for `-e` (resolve/pretend.rs:407-408).
    let selective = req.selective && !req.empty;
    provider.set_nodeps(req.nodeps);
    provider.set_prefer_newest_slot((deep && req.update) || req.empty);
    provider.set_prefer_update(req.update && deep && !req.empty);
    provider.set_selective_no_update(selective && !req.update);
    for inst in installed.iter().cloned() {
        // #34 S5 G1: a masked installed version Portage downgrades is not
        // registered at all: Favor (or the crate's empty-deps installed
        // stub, provider/mod.rs:742-753) would keep it even for a named
        // target, where Portage re-selects the best visible version (`UD`).
        if kept.downgrade.contains(&inst.cpv()) {
            continue;
        }
        let cpn = match portage_solver::Cpn::parse(&format!("{}/{}", inst.category, inst.package)) {
            Ok(cpn) => cpn,
            Err(_) => continue,
        };
        let version = match portage_solver::Version::parse(&inst.version) {
            Ok(version) => version,
            Err(_) => continue,
        };
        let package = if inst.slot.is_empty() {
            PortagePackage::unslotted(cpn)
        } else {
            PortagePackage::slotted(cpn, interned(&inst.slot))
        };
        let (iuse_set, use_set) =
            installed_pkg_iuse_and_use(&req.root, &inst.category, &inst.package, &inst.version);
        let policy = if kept.rebuild.contains(&inst.cpv()) {
            InstalledPolicy::Rebuild
        } else {
            InstalledPolicy::Favor
        };
        provider.add_installed(BridgeInstalled {
            package,
            version,
            policy,
            active_use: use_set.into_iter().map(|f| interned(&f)).collect(),
            iuse: iuse_set.into_iter().map(|f| interned(&f)).collect(),
        });
        pg_trace(
            &mut std::io::stderr(),
            format_args!("{}", pg_installed_line(&inst, policy)),
        );
    }
    provider
}

/// Root solve targets for one [`resolve_pubgrub`] round: a named `:slot`
/// pins one slotted node, otherwise every slotted node (falling back to
/// the whole slotted-node fan-out, D-target-all-slots, when the slot
/// decision finds nothing).
fn pubgrub_targets(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    provider: &portage_atom_pubgrub::PortageDependencyProvider,
) -> Result<
    Vec<(
        portage_atom_pubgrub::PortagePackage,
        portage_atom_pubgrub::PortageVersionSet,
    )>,
    String,
> {
    use portage_atom_pubgrub::{PortagePackage, PortageVersionSet};
    let mut targets = Vec::new();
    for atom in &req.atoms {
        let dep = portage_solver::Dep::parse(atom)
            .map_err(|e| format!("invalid atom {atom:?}: {e:?}"))?;
        // Top-level blockers are an unmerge action, not a merge target.
        if dep.blocker.is_some() {
            continue;
        }
        let versions = match (&dep.op, &dep.version) {
            (Some(op), Some(version)) => {
                PortageVersionSet::from_operator(*op, dep.glob, version.clone())
            }
            _ => PortageVersionSet::any(),
        };
        // A named `:slot` pins one slotted node, otherwise every slotted node.
        match target_slot(&dep) {
            Some(slot) => {
                pg_trace(
                    &mut std::io::stderr(),
                    format_args!("pg-target {} slot={slot}", dep.cpn),
                );
                targets.push((PortagePackage::slotted(dep.cpn, interned(&slot)), versions))
            }
            None => {
                let nodes = provider.packages_for_cpn(&dep.cpn);
                let slots = root_target_slots(req, lazy, installed, (atom, &dep), &versions);
                let picked: Vec<PortagePackage> = slots
                    .iter()
                    .map(|slot| PortagePackage::slotted(dep.cpn, interned(slot)))
                    .filter(|node| nodes.contains(node))
                    .collect();
                if !picked.is_empty() {
                    pg_trace(
                        &mut std::io::stderr(),
                        format_args!("pg-target {} slot={}", dep.cpn, slots.join(",")),
                    );
                    targets.extend(picked.into_iter().map(|n| (n, versions.clone())));
                } else if nodes.is_empty() {
                    pg_trace(
                        &mut std::io::stderr(),
                        format_args!("pg-target {} slot=-", dep.cpn),
                    );
                    targets.push((PortagePackage::unslotted(dep.cpn), versions));
                } else {
                    // `*`: the whole slotted-node fan-out (D-target-all-slots).
                    pg_trace(
                        &mut std::io::stderr(),
                        format_args!("pg-target {} slot=*", dep.cpn),
                    );
                    targets.extend(nodes.into_iter().map(|n| (n, versions.clone())));
                }
            }
        }
    }
    Ok(targets)
}

/// One [`resolve_pubgrub`] round's solved plan in bridge terms: ordered
/// `(cp, version)` members plus the child-cpv to requirers edge map.
type SolvedRound = (
    Vec<(String, String)>,
    HashMap<String, Vec<(String, String)>>,
);

/// Bound on the `||` reorder/drop passes of one [`resolve_pubgrub`] run
/// (the G2 parent-USE growth stays monotonic and unbounded, as before):
/// real plans converge in one or two passes; past this the loop falls
/// back to the previous plan instead of oscillating.
const OR_FIXPOINT_MAX_PASSES: usize = 8;

/// Absolute bound on the combined solve loop below (G2 growth plus `||`
/// passes); a pathological flap falls back to the previous plan rather
/// than solving forever.
const PUBGRUB_FIXPOINT_MAX_ROUNDS: usize = 32;

// --- S9 post-solve abort validator -------------------------------------------

/// S9: what the read-only post-solve validator fills in:
/// the abort channels `graph_result_from_order` leaves empty when the
/// engine solved a plan Portage would have refused.
struct BridgeAbortValidation {
    autounmask_use_changes: Vec<AutounmaskChange>,
    masked_deps: Vec<MaskedDepReport>,
    use_unsat_deps: Vec<UseUnsatDepReport>,
    plain_miss_deps: Vec<PlainMissDepReport>,
    nvc_entries: Vec<GraphEntry>,
    nvc_dep_atoms: HashMap<(String, String), String>,
    /// Parent USE flips Portage records instead of a miss: the parent's
    /// flipped USE columns, applied to its entry post-validation.
    parent_flips: Vec<BridgeParentFlip>,
    /// The `package.use` flips of the recorded changes, per `cat/pkg`: Portage
    /// shows the package with the flipped USE (`USE="-eqflag"`).
    use_flips: HashMap<String, HashMap<String, bool>>,
}

/// One recorded parent flip: the parent whose own USE Portage suggests changing
/// so a conditional USE-dep of its dependency holds.
struct BridgeParentFlip {
    parent: (String, String),
    candidate: Candidate,
    new_use: HashSet<String>,
}

/// S9: replay the default path's three abort predicates
/// over a solved pubgrub plan -- REQUIRED_USE (`entry_use_display`), miss
/// disclosure (`record_miss_disclosure`) and the USE-change gate
/// (`entry_use_flags`) -- reusing their helpers. Read-only: `order` and
/// `parents` are untouched, and `None` (no notices) leaves the result
/// exactly as `graph_result_from_order` built it. `Err` is a REQUIRED_USE
/// refusal, the same `Error::Detail` text the walk returns.
// Portage: depgraph.py need_config_change:11708, _show_unsatisfied_dep, _add_pkg
fn bridge_validate_aborts(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    parents: &HashMap<String, Vec<(String, String)>>,
    entries: &[GraphEntry],
) -> Result<Option<BridgeAbortValidation>, String> {
    // `--nodeps` never expands deps, so nothing can miss or flip.
    if req.nodeps {
        return Ok(None);
    }
    // Merge-bound members plus installed-kept solution members: the
    // engine's plan treats a kept install as the selected version, so its
    // dependents' atoms match against it (the pg34-nlib shape: the child
    // is `AlreadyInstalled` while the parent still needs the flip). Only
    // merge-bound members get the REQUIRED_USE check and edge expansion,
    // like the walk (installed outcomes skip both).
    struct Member<'a> {
        cp: String,
        version: String,
        merge_bound: bool,
        record: LoadedVersion,
        use_set: HashSet<String>,
        entry: &'a GraphEntry,
    }
    let mut members: Vec<Member<'_>> = Vec::new();
    for entry in entries {
        let (version, merge_bound) = match &entry.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                (Some(version.clone()), true)
            }
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => {
                (Some(to.clone()), true)
            }
            PretendOutcome::AlreadyInstalled { version } => (Some(version.clone()), false),
            _ => (None, false),
        };
        let Some(version) = version else { continue };
        let cp = format!("{}/{}", entry.category, entry.package);
        // An installed-only pick has no repo record: read its vdb deps like
        // the entry builder does, so its dependents' atoms still match
        // against it instead of misclassifying as a miss.
        // Portage: resolve/pretend.rs:787-824 (installed-only AlreadyInstalled).
        let record = lazy.record(&cp, &version).or_else(|| {
            let (category, package) = cp.split_once('/')?;
            lazy.installed_record(category, package, &version)
        });
        let Some(record) = record else {
            continue;
        };
        let use_set = lazy.use_of(&record);
        members.push(Member {
            cp,
            version,
            merge_bound,
            record,
            use_set,
            entry,
        });
    }
    let top_level = TopLevel {
        atoms: req.atoms.iter().map(String::as_str).collect(),
        sets: &req.argument_sets,
    };
    // (c) REQUIRED_USE first: like `assemble_pass_result`, a violation fails
    // the whole call, so edge misses never report alongside one.
    let mut violations: Vec<((bool, usize), String)> = Vec::new();
    for member in &members {
        if !member.merge_bound {
            continue;
        }
        let required_use = member.record.required_use.trim();
        if required_use.is_empty() {
            continue;
        }
        let (category, package) = (
            member.entry.category.as_str(),
            member.entry.package.as_str(),
        );
        let iuse_set = implicit_iuse_set(&member.record.iuse, &req.config);
        match portage_required_use::check_required_use(required_use, &member.use_set, &iuse_set) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => return Err(e.to_string()),
        }
        let normalized = required_use
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let reduced = match portage_required_use::unsatisfied_reduced(
            required_use,
            &member.use_set,
            &iuse_set,
        ) {
            Ok(Some(reduced)) => portage_required_use::human_readable(&reduced),
            _ => portage_required_use::human_readable(&normalized),
        };
        let full = portage_required_use::human_readable(&normalized);
        let use_display =
            pkg_use_display_for(lazy.gate(), &req.config, category, package, &member.version);
        let cpv_repo = if member.record.repo_name.is_empty() {
            format!("{}/{package}-{}", category, member.version)
        } else {
            format!(
                "{}/{package}-{}::{}",
                category, member.version, member.record.repo_name
            )
        };
        let owner = parents
            .get(&format!("{}-{}", member.cp, member.version))
            .and_then(|requirers| requirers.first().cloned());
        let dep_chain = required_use_dep_chain(&owner, (category, package), &top_level, entries);
        let xinfo = req
            .atoms
            .iter()
            .find(|atom| {
                parse_dep_atom(atom, "solver_bridge_request_match").is_some_and(|parsed| {
                    format!("{}/{}", parsed.category, parsed.package) == member.cp
                })
            })
            .cloned()
            .or_else(|| {
                entries
                    .iter()
                    .flat_map(|entry| entry.deps.iter())
                    .find(|dep| dep.category == category && dep.package == package)
                    .map(|dep| dep.evaluated.clone())
            })
            .unwrap_or_else(|| member.cp.clone());
        // Walk (last-declared-first) order for top-level violations; a
        // dependency-only violation keeps plan order.
        let key = match req.atoms.iter().rposition(|atom| {
            parse_dep_atom(atom, "solver_bridge_request_key").is_some_and(|parsed| {
                format!("{}/{}", parsed.category, parsed.package) == member.cp
            })
        }) {
            Some(position) => (false, usize::MAX - position),
            None => (true, 0),
        };
        violations.push((
            key,
            render_required_use_block(RenderRequiredUseBlockArgs {
                xinfo: &xinfo,
                cpv_repo: &cpv_repo,
                use_display: &use_display,
                reduced_human: &reduced,
                full_human: &full,
                dep_chain: &dep_chain,
            }),
        ));
    }
    if !violations.is_empty() {
        violations.sort_by_key(|(key, _)| *key);
        return Err(violations.into_iter().map(|(_, block)| block).collect());
    }
    // (a)/(b) edge pass over entry deps (already USE-reduced under the
    // member's config USE, like the walk's queued atoms): each dep either
    // resolves to a plan member whose USE satisfies it, needs a
    // `package.use` flip, or is a miss the disclosure helpers classify.
    let member_strings: Vec<String> = members
        .iter()
        .map(|member| {
            let entry = member.entry;
            format!(
                // match-str-ok: solver graph entry (Option fields), not a Candidate
                "{}-{}:{}/{}::{}",
                member.cp,
                member.version,
                entry.slot.clone().unwrap_or_default(),
                entry.sub_slot.clone().unwrap_or_default(),
                entry.repo_name.clone().unwrap_or_default(),
            )
        })
        .collect();
    let member_refs: Vec<&str> = member_strings.iter().map(String::as_str).collect();
    let mut flips: HashMap<String, HashMap<String, bool>> = HashMap::new();
    let mut changes: Vec<AutounmaskChange> = Vec::new();
    struct Miss {
        category: String,
        package: String,
        display: String,
        evaluated: String,
        owners: Vec<(String, String)>,
    }
    let mut misses: Vec<Miss> = Vec::new();
    // Dependencies a parent flip rescued: `(child cp, owner, atom, suggestion)`.
    let mut rescued: Vec<RescuedDep> = Vec::new();
    let mut parent_flips: Vec<BridgeParentFlip> = Vec::new();
    for member in &members {
        // A kept install's own deps never expand under the engine's leaf
        // rule, so only merge-bound members contribute edges (they still
        // serve as match targets above).
        if !member.merge_bound {
            continue;
        }
        let owner = (member.entry.category.clone(), member.entry.package.clone());
        for dep in &member.entry.deps {
            // Choice groups resolve to the taken branch inside the engine;
            // attributing a USE atom to one branch needs the `||` walk the
            // fixpoint already ran, so deferred edges stay out.
            if dep.disjunctive {
                continue;
            }
            // Build-time keys travel for every merge-bound ebuild: the default
            // walk drops them only for a *binary* candidate without
            // `--with-bdeps` (`enqueue_deps.rs`), and the bridge offers none.
            let Some(parsed) = parse_dep_atom(&dep.evaluated, "solver_bridge_build_deps") else {
                continue;
            };
            if parsed.blocker != portage_dep::Blocker::None {
                continue;
            }
            let member_matched = portage_dep::match_from_list(&dep.evaluated, &member_refs)
                .is_some_and(|hits| !hits.is_empty());
            // The walk settles `AlreadyInstalled` before any miss disclosure:
            // an installed instance satisfying the atom (USE-aware, like the
            // installed-only fallback) counts as satisfied even when no plan
            // member names it. Version-only helpers are repo-candidate-only,
            // so they must not decide this test.
            // Portage: resolve/pretend.rs:787-824.
            let installed_satisfies =
                super::best_installed_matching(&req.root, &dep.evaluated, &req.config).is_some();
            let matched = member_matched || installed_satisfies;
            let use_deps: Vec<portage_dep::UseDep> = parsed
                .use_deps
                .clone()
                .filter(|deps| !deps.is_empty())
                .unwrap_or_default();
            if matched {
                if use_deps.is_empty() {
                    continue;
                }
                // Installed-only satisfaction with no plan member: the vdb USE
                // already held (`best_installed_matching` above), so the edge
                // is satisfied like the walk's `AlreadyInstalled`.
                let Some(child) = members.iter().find(|candidate| {
                    format!("{}/{}", candidate.entry.category, candidate.entry.package)
                        == format!("{}/{}", parsed.category, parsed.package)
                }) else {
                    continue;
                };
                let mut child_use = child.use_set.clone();
                if let Some(applied) =
                    flips.get(&format!("{}/{}", child.entry.category, child.entry.package))
                {
                    for (flag, enabled) in applied {
                        if *enabled {
                            child_use.insert(flag.clone());
                        } else {
                            child_use.remove(flag);
                        }
                    }
                }
                let iuse_declared: HashSet<String> = child
                    .record
                    .iuse
                    .split_whitespace()
                    .map(|token| token.trim_start_matches(['+', '-']).to_string())
                    .collect();
                if portage_dep::use_deps_satisfied_union(
                    &use_deps,
                    &iuse_declared,
                    &[&req.config.iuse_effective],
                    &child_use,
                ) {
                    continue;
                }
                // The `entry_use_flags` predicate verbatim: an unsatisfied
                // plain USE-dep with a settable flip becomes a `package.use`
                // change (the need_config_change gate); otherwise a miss.
                let flip = lazy
                    .gate()
                    .repo_candidates(&parsed.category, &parsed.package)
                    .ok()
                    .and_then(|candidates| {
                        candidates
                            .iter()
                            .find(|candidate| candidate.version == child.version)
                            .and_then(|candidate| {
                                suggested_use_flip(
                                    candidate,
                                    &parsed.category,
                                    &parsed.package,
                                    &use_deps,
                                    &req.config,
                                )
                                .map(|flip| (candidate.clone(), flip))
                            })
                    });
                if let Some((candidate, flip)) = flip
                    && req.autounmask_suggest_use
                {
                    let token = flip
                        .iter()
                        .map(|(flag, enabled)| {
                            if *enabled {
                                flag.clone()
                            } else {
                                format!("-{flag}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    let candidates = lazy
                        .gate()
                        .repo_candidates(&parsed.category, &parsed.package)
                        .map(|arc| arc.as_ref().clone())
                        .unwrap_or_default();
                    changes.push(AutounmaskChange {
                        atom: autounmask_use_atom_form(
                            &candidate,
                            &candidates,
                            &parsed.category,
                            &parsed.package,
                            &req.config,
                        ),
                        token,
                        dep_chain: Vec::new(),
                        trigger: Some(owner.clone()),
                        mask_entry: None,
                    });
                    flips
                        .entry(format!("{}/{}", parsed.category, parsed.package))
                        .or_default()
                        .extend(flip);
                    continue;
                }
                // The parent's own flip (`_apply_parent_use_changes`): with
                // `--autounmask-backtrack` off the change is recorded and the run
                // fails on the dependency, no merge rows. `--autounmask-backtrack=y`
                // does the same: `_apply_parent_use_changes` only turns the failed
                // dependency's suggestions into changes, it never restarts.
                if req.autounmask_suggest_use
                    && let Some(flip) = parent_flip_rescue(ParentFlipRescueArgs {
                        req,
                        lazy,
                        entries,
                        owner: &owner,
                        unevaluated: &dep.atom,
                        child_iuse: &iuse_declared,
                        child_use: &child_use,
                    })
                {
                    changes.push(flip.change);
                    rescued.push((
                        (parsed.category.clone(), parsed.package.clone()),
                        owner.clone(),
                        dep.atom.clone(),
                        flip.suggestion,
                    ));
                    parent_flips.push(flip.parent_flip);
                    continue;
                }
            }
            match misses
                .iter_mut()
                .find(|miss| miss.category == parsed.category && miss.package == parsed.package)
            {
                Some(miss) => {
                    if !miss.owners.contains(&owner) {
                        miss.owners.push(owner.clone());
                    }
                }
                None => misses.push(Miss {
                    category: parsed.category.clone(),
                    package: parsed.package.clone(),
                    display: dep.atom.clone(),
                    evaluated: dep.evaluated.clone(),
                    owners: vec![owner.clone()],
                }),
            }
        }
    }
    if changes.is_empty() && misses.is_empty() && rescued.is_empty() {
        return Ok(None);
    }
    // (b) miss disclosure, one report per `cat/pkg` exactly like
    // `record_miss_disclosure` (masked first, then `[use]`, then plain).
    let mut validation = BridgeAbortValidation {
        autounmask_use_changes: changes,
        masked_deps: Vec::new(),
        use_unsat_deps: Vec::new(),
        plain_miss_deps: Vec::new(),
        nvc_entries: Vec::new(),
        nvc_dep_atoms: HashMap::new(),
        parent_flips,
        use_flips: flips,
    };
    for ((category, package), owner, atom, suggestion) in rescued {
        let mut entry = GraphEntry {
            bootstrap: None,
            discovery: 0,
            dep_input: None,
            category: category.clone(),
            package: package.clone(),
            outcome: PretendOutcome::NoVisibleCandidate,
            blockers: Vec::new(),
            slot: None,
            sub_slot: None,
            repo_name: None,
            oldbest: Vec::new(),
            use_flags_display: Vec::new(),
            use_expand_display: Vec::new(),
            use_expand_display_p: Vec::new(),
            keyword_mask: None,
            new_slot: false,
            interactive: false,
            fetch_restrict: false,
            fetch_restrict_satisfied: false,
            download_files: Vec::new(),
            required_by: vec![owner],
            source: super::CandidateSource::Ebuild,
            provenance: super::VisibilityProvenance::default(),
            keyword_suggestion: None,
            use_suggestion: None,
            parent_use_suggestion: None,
            targets_running_root: false,
            remote_binary: false,
            build_id: None,
            build_time: None,
            deps: Vec::new(),
            cycle_use_changes: None,
            cycle_targets: Vec::new(),
        };
        entry.parent_use_suggestion = Some(suggestion);
        validation.nvc_entries.push(entry);
        validation.nvc_dep_atoms.insert((category, package), atom);
    }
    for miss in &misses {
        if let Some(masked) = masked_candidates_for_atom(lazy.gate(), &miss.display, &req.config) {
            let gate = lazy.gate();
            let pool = gate
                .repo_candidates(&miss.category, &miss.package)
                .unwrap_or_default();
            let notes = crate::masked_row_notes(&pool, gate.repos, &masked, &req.config);
            validation.masked_deps.push(MaskedDepReport {
                category: miss.category.clone(),
                package: miss.package.clone(),
                atom: miss.display.clone(),
                masked,
                chain: Vec::new(),
                notes,
            });
        } else if let Some(rows) = use_unsat_candidates_for_atom(UseUnsatCandidatesForAtomArgs {
            root: &req.root,
            entries,
            display_atom: &miss.display,
            evaluated_atom: &miss.evaluated,
            owner: miss.owners.first(),
            config: &req.config,
            gate: lazy.gate(),
        }) {
            validation.use_unsat_deps.push(UseUnsatDepReport {
                category: miss.category.clone(),
                package: miss.package.clone(),
                atom: miss.display.clone(),
                rows,
                chain: Vec::new(),
            });
        } else {
            validation.plain_miss_deps.push(PlainMissDepReport {
                category: miss.category.clone(),
                package: miss.package.clone(),
                atom: miss.display.clone(),
                chain: Vec::new(),
                binary_only: req.usepkgonly,
            });
        }
        let mut owners = miss.owners.clone();
        owners.sort();
        owners.dedup();
        validation.nvc_entries.push(GraphEntry {
            bootstrap: None,
            discovery: 0,
            dep_input: None,
            category: miss.category.clone(),
            package: miss.package.clone(),
            outcome: PretendOutcome::NoVisibleCandidate,
            blockers: Vec::new(),
            slot: None,
            sub_slot: None,
            repo_name: None,
            oldbest: Vec::new(),
            use_flags_display: Vec::new(),
            use_expand_display: Vec::new(),
            use_expand_display_p: Vec::new(),
            keyword_mask: None,
            new_slot: false,
            interactive: false,
            fetch_restrict: false,
            fetch_restrict_satisfied: false,
            download_files: Vec::new(),
            required_by: owners,
            source: super::CandidateSource::Ebuild,
            provenance: super::VisibilityProvenance::default(),
            keyword_suggestion: None,
            use_suggestion: None,
            parent_use_suggestion: None,
            targets_running_root: false,
            remote_binary: false,
            build_id: None,
            build_time: None,
            deps: Vec::new(),
            cycle_use_changes: None,
            cycle_targets: Vec::new(),
        });
        validation.nvc_dep_atoms.insert(
            (miss.category.clone(), miss.package.clone()),
            miss.display.clone(),
        );
    }
    Ok(Some(validation))
}

/// What [`parent_flip_rescue`] reads.
struct ParentFlipRescueArgs<'a> {
    req: &'a ResolveRequest,
    lazy: &'a LazyRepo,
    entries: &'a [GraphEntry],
    /// The requiring parent `(category, package)`.
    owner: &'a (String, String),
    /// The dependency token as written (conditionals unevaluated).
    unevaluated: &'a str,
    /// The unsatisfied dependency's IUSE and effective USE.
    child_iuse: &'a HashSet<String>,
    child_use: &'a HashSet<String>,
}

/// A parent flip that makes the dependency hold.
struct ParentFlipRescue {
    change: AutounmaskChange,
    suggestion: super::ParentUseSuggestion,
    parent_flip: BridgeParentFlip,
}

/// The parent-side USE change Portage records when a USE-dep holds only after the
/// *parent's* own flag moves (`aup0b`: `aup0d[foo(-)?]` with a child that has no
/// `foo`): the same `suggested_parent_use_candidate` the default walk uses, kept
/// only when the re-evaluated dependency is satisfied by the planned child.
// Portage: depgraph.py, _apply_parent_use_changes
fn parent_flip_rescue(args: ParentFlipRescueArgs<'_>) -> Option<ParentFlipRescue> {
    let ParentFlipRescueArgs {
        req,
        lazy,
        entries,
        owner,
        unevaluated,
        child_iuse,
        child_use,
    } = args;
    let suggestion =
        suggested_parent_use_candidate(lazy.gate(), entries, unevaluated, owner, &req.config)?;
    let (pc, pp, _pv, target_use) = suggestion.clone();
    let (parent_cand, _iuse, parent_use, _required_use) =
        super::parent_use_state(lazy.gate(), entries, owner, &req.config)?;
    let mut new_use = parent_use.as_ref().clone();
    for (flag, want) in &target_use {
        if *want {
            new_use.insert(flag.clone());
        } else {
            new_use.remove(flag);
        }
    }
    let re_atom = portage_dep::evaluate_atom_conditionals(unevaluated, &new_use)?;
    let re_parsed = parse_dep_atom(&re_atom, "solver_bridge_re_atom")?;
    let re_use_deps = re_parsed.use_deps.clone().unwrap_or_default();
    if !portage_dep::use_deps_satisfied_union(
        &re_use_deps,
        child_iuse,
        &[&req.config.iuse_effective],
        child_use,
    ) {
        return None;
    }
    let parent_all = lazy
        .gate()
        .repo_candidates(&pc, &pp)
        .map(|arc| arc.as_ref().clone())
        .unwrap_or_default();
    let token = target_use
        .iter()
        .map(|(flag, enabled)| {
            if *enabled {
                flag.clone()
            } else {
                format!("-{flag}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    // A top-level parent's chain is pre-filled (Portage never prints the start node).
    let top_level = TopLevel {
        atoms: req.atoms.iter().map(String::as_str).collect(),
        sets: &req.argument_sets,
    };
    let dep_chain = req
        .atoms
        .iter()
        .find(|atom| {
            parse_dep_atom(atom, "solver_bridge_dep_chain").is_some_and(|a| {
                a.category == pc && a.package == pp && a.blocker == portage_dep::Blocker::None
            })
        })
        .map(|atom| top_level.required_by(atom))
        .unwrap_or_default();
    Some(ParentFlipRescue {
        change: AutounmaskChange {
            atom: autounmask_use_atom_form(&parent_cand, &parent_all, &pc, &pp, &req.config),
            token,
            trigger: None,
            mask_entry: None,
            dep_chain,
        },
        suggestion,
        parent_flip: BridgeParentFlip {
            parent: (pc, pp),
            candidate: parent_cand,
            new_use,
        },
    })
}

/// S9: file a [`BridgeAbortValidation`] into a
/// `graph_result_from_order` result: NVC entries join the graph, report
/// and change chains walk out of the final entries, and the outcome
/// re-derives through `abort_outcome` exactly like the settled walk.
fn bridge_apply_validation(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    result: &mut GraphResult,
    validation: BridgeAbortValidation,
) {
    // A dependency that cannot be satisfied is a single unresolved node, not
    // the solved member the engine also picked for it.
    let nvc_keys: HashSet<(String, String)> = validation
        .nvc_entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    result
        .entries
        .retain(|e| !nvc_keys.contains(&(e.category.clone(), e.package.clone())));
    result.entries.extend(validation.nvc_entries);
    // Each package a recorded change flips is shown with the flipped USE.
    for (cp, applied) in &validation.use_flips {
        let Some(entry) = result
            .entries
            .iter_mut()
            .find(|e| format!("{}/{}", e.category, e.package) == *cp)
        else {
            continue;
        };
        let version = match &entry.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                version.clone()
            }
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to.clone(),
            _ => continue,
        };
        let Some(record) = lazy.record(cp, &version) else {
            continue;
        };
        let mut use_set = lazy.use_of(&record);
        let flipped: Vec<(String, bool)> = applied.iter().map(|(f, on)| (f.clone(), *on)).collect();
        apply_use_flips(&mut use_set, &flipped);
        let (disp, pv_disp, p_disp) =
            bridge_use_columns(req, cp, &record, &version, &use_set, &entry.outcome);
        entry.use_flags_display = disp;
        entry.use_expand_display = pv_disp;
        entry.use_expand_display_p = p_disp;
    }
    // The parent keeps the flipped USE the recorded change shows.
    for flip in &validation.parent_flips {
        let (disp, pv_disp, p_disp) = super::flipped_parent_display(
            &flip.candidate,
            &flip.parent.0,
            &flip.parent.1,
            &flip.new_use,
            &req.config,
        );
        if let Some(parent) = result
            .entries
            .iter_mut()
            .find(|e| e.category == flip.parent.0 && e.package == flip.parent.1)
        {
            parent.use_flags_display = disp;
            parent.use_expand_display = pv_disp;
            parent.use_expand_display_p = p_disp;
        }
    }
    if !validation.parent_flips.is_empty() {
        // A parent-flip rescue pre-empts the `_success_without_autounmask` tail.
        result.autounmask_no_clean_tail = true;
    }
    result.masked_deps = validation.masked_deps;
    result.use_unsat_deps = validation.use_unsat_deps;
    result.plain_miss_deps = validation.plain_miss_deps;
    let top_level = TopLevel {
        atoms: req.atoms.iter().map(String::as_str).collect(),
        sets: &req.argument_sets,
    };
    for report in &mut result.masked_deps {
        let atom = report.atom.clone();
        report.chain = masked_dep_chain(MaskedDepChainArgs {
            repos: &lazy.repos,
            config: &req.config,
            entries: &result.entries,
            category: &report.category,
            package: &report.package,
            atoms: &req.atoms,
            argument_sets: &req.argument_sets,
            root: &req.root,
            atom: &atom,
        });
    }
    for report in &mut result.use_unsat_deps {
        let atom = report.atom.clone();
        report.chain = masked_dep_chain(MaskedDepChainArgs {
            repos: &lazy.repos,
            config: &req.config,
            entries: &result.entries,
            category: &report.category,
            package: &report.package,
            atoms: &req.atoms,
            argument_sets: &req.argument_sets,
            root: &req.root,
            atom: &atom,
        });
    }
    for report in &mut result.plain_miss_deps {
        let atom = report.atom.clone();
        report.chain = masked_dep_chain(MaskedDepChainArgs {
            repos: &lazy.repos,
            config: &req.config,
            entries: &result.entries,
            category: &report.category,
            package: &report.package,
            atoms: &req.atoms,
            argument_sets: &req.argument_sets,
            root: &req.root,
            atom: &atom,
        });
    }
    result.autounmask_use_changes = validation.autounmask_use_changes;
    fill_use_change_chains(
        &result.entries,
        &mut result.autounmask_use_changes,
        &top_level,
        &req.root,
    );
    // A bare USE-change gate keeps `Complete` (Portage fails it later in
    // `_display_autounmask`); a disclosed miss aborts like the walk.
    if !validation.nvc_dep_atoms.is_empty() {
        result.outcome = abort_outcome(AbortOutcomeArgs {
            entries: &result.entries,
            masked_deps: &result.masked_deps,
            circular_deps: &result.circular_deps,
            cycle_display: &result.cycle_display,
            cycle_display_idx: &[],
            nvc_dep_atoms: &validation.nvc_dep_atoms,
            virtual_cycle: &[],
        });
    }
}

/// The strict solve first; when it fails and an autounmask kind is allowed,
/// re-solve over a pool relaxed one level at a time (least invasive first) and
/// return the first plan that stands, carrying the changes it needs. Strict
/// first so an accepted-as-is solution is never replaced by a relaxed one.
// Portage: depgraph.py, _autounmask_levels (per-level retry)
fn resolve_pubgrub(req: &ResolveRequest) -> Result<GraphResult, String> {
    let strict = resolve_pubgrub_unstale(req, Relax::default());
    if matches!(&strict, Ok(r) if !reports_failure(r)) {
        return strict;
    }
    for (license, keywords, masks) in super::autounmask_levels((
        req.autounmask_suggest_license,
        req.autounmask_suggest_keywords,
        req.autounmask_suggest_masks,
    )) {
        let relaxed = resolve_pubgrub_unstale(
            req,
            Relax {
                license,
                keywords,
                masks,
            },
        );
        if matches!(&relaxed, Ok(r) if !reports_failure(r)) {
            return relaxed;
        }
    }
    strict
}

/// Most re-solves one request spends masking stale binaries.
const STALE_BINARY_MAX_ROUNDS: usize = 8;

/// Solve; when a planned binary's built `:S/SS=` dep no longer matches how the
/// plan leaves that slot, mask that binary (its ebuild stays offered) and solve
/// again, until nothing is stale.
// Portage: depgraph.py, _slot_change_backtrack (slot_operator_mask_built)
fn resolve_pubgrub_unstale(req: &ResolveRequest, relax: Relax) -> Result<GraphResult, String> {
    let repos = find_repos(&req.config_root).map_err(|e| format!("finding repos: {e}"))?;
    let mut result = resolve_pubgrub_rounds(req, relax)?;
    settle_removal_orphans(req, &repos, &mut result)?;
    // A blocker that a kept installed package forbids: its owner's next older
    // version may not block, and then the plan needs no refusal.
    if let Some(older) = super::older_owner_request(req, &result)
        && let Ok(plan) = resolve_pubgrub_unstale(&older, relax)
        && super::older_owner_plan_ok(&plan, &result, req)
    {
        return Ok(plan);
    }
    if let Some(alt) = super::alternative_owner_request(req, &result)
        && let Ok(plan) = resolve_pubgrub_unstale(&alt, relax)
        && super::alternative_owner_plan_ok(&plan, &result, req)
    {
        return Ok(plan);
    }
    Ok(result)
}

/// The end of a plan must be consistent: an installed package that a blocker
/// removal leaves without a runtime dependency is unmerged in the same run when
/// a `--depclean` would remove it, else the plan is refused.
fn settle_removal_orphans(
    req: &ResolveRequest,
    repos: &[RepoConfig],
    result: &mut GraphResult,
) -> Result<(), String> {
    let mut seeds = req.config.complete_seed_atoms.clone();
    seeds.extend(req.config.blocker_retry_seed_atoms.iter().cloned());
    seeds.sort();
    seeds.dedup();
    // Without a world nobody is protected.
    if seeds.is_empty() {
        return Ok(());
    }
    let orphans = super::removal_orphans(super::RemovalOrphansArgs {
        root: &req.root,
        config: &req.config,
        repos,
        dynamic_deps: req.dynamic_deps,
        ignore_built_slot_operator_deps: req.ignore_built_slot_operator_deps,
        seeds: &seeds,
        entries: &result.entries,
    });
    if let Some(message) = super::orphans_refusal(&result.entries, &orphans) {
        return Err(message);
    }
    super::insert_orphan_removals(&req.root, &mut result.entries, &orphans.removable);
    result.removal_owners = super::removal_owners(&result.entries, &orphans);
    result.blocked_orphans = super::blocked_orphans(
        &req.root,
        &req.config,
        repos,
        req.dynamic_deps,
        req.ignore_built_slot_operator_deps,
        &seeds,
        &result.entries,
        &result.orphan_blockers,
    );
    Ok(())
}

/// The solve rounds of [`resolve_pubgrub_unstale`].
fn resolve_pubgrub_rounds(req: &ResolveRequest, relax: Relax) -> Result<GraphResult, String> {
    let mut opts = PoolOpts {
        relax,
        masked_binaries: HashSet::new(),
        ..PoolOpts::default()
    };
    // A withheld provider is pinned to its installed version in the next round,
    // so the round that found its route-less holder is the one that knows them.
    // Every round's notes, display pairs and request causes, gathered.
    let mut seen = HolderFix::default();
    // The last round that solved: a later round that asks for more and fails (an arm the
    // engine cannot merge) keeps its plan instead of aborting the run.
    let mut last: Option<(GraphResult, Vec<String>)> = None;
    for _ in 0..STALE_BINARY_MAX_ROUNDS {
        let (mut result, stale, mut fix) = match resolve_pubgrub_at(req, &opts) {
            Ok(round) => round,
            Err(e) if last.is_some() && !seen.no_route.is_empty() => {
                // A hold is in force and the plan cannot honour it: refuse, never
                // fall back to the plan that leaves a consumer unmet.
                let (result, _) = last.take().expect("checked");
                return Err(hold_failure(req, &result, &seen.no_route).unwrap_or(e));
            }
            Err(_) if last.is_some() => {
                let (mut result, atoms) = last.take().expect("checked");
                result.held_back_no_route = seen.no_route;
                name_holder_parents(&mut result, &seen.parents, &seen.rebuilt);
                drop_unrequired_pins(&mut result, &req.atoms, &atoms);
                return Ok(result);
            }
            Err(e) => return Err(e),
        };
        seen.no_route.extend(std::mem::take(&mut fix.no_route));
        seen.parents.extend(std::mem::take(&mut fix.parents));
        seen.rebuilt.extend(std::mem::take(&mut fix.rebuilt));
        seen.causes.extend(std::mem::take(&mut fix.causes));
        seen.withheld.extend(fix.withheld.iter().cloned());
        withdraw_held_requests(&mut seen, &mut fix, &mut opts);
        let fresh_rebuild: Vec<String> = fix
            .rebuild
            .into_iter()
            .filter(|cpv| !opts.extra_rebuild.contains(cpv))
            .collect();
        let fresh_atoms: Vec<String> = fix
            .atoms
            .into_iter()
            .filter(|atom| !opts.extra_atoms.contains(atom))
            .collect();
        if stale.is_empty() && fresh_rebuild.is_empty() && fresh_atoms.is_empty() {
            result.held_back_no_route = seen.no_route;
            name_holder_parents(&mut result, &seen.parents, &seen.rebuilt);
            drop_unrequired_pins(&mut result, &req.atoms, &opts.extra_atoms);
            return Ok(result);
        }
        last = Some((result, opts.extra_atoms.clone()));
        opts.masked_binaries.extend(stale);
        opts.extra_rebuild.extend(fresh_rebuild);
        opts.extra_atoms.extend(fresh_atoms);
    }
    resolve_pubgrub_at(req, &opts).map(|(mut result, _, _)| {
        result.held_back_no_route = seen.no_route;
        name_holder_parents(&mut result, &seen.parents, &seen.rebuilt);
        drop_unrequired_pins(&mut result, &req.atoms, &opts.extra_atoms);
        result
    })
}

/// The refusal for a held provider the plan cannot keep: the world or requested
/// packages the held-free plan would newly merge have no version that works
/// with the consumer that holds it. `None` when the plan names no such package.
fn hold_failure(
    req: &ResolveRequest,
    plan: &GraphResult,
    held: &[super::HeldBackNoRoute],
) -> Option<String> {
    let wanted = |cat: &str, pkg: &str| {
        req.atoms
            .iter()
            .chain(&req.config.complete_seed_atoms)
            .filter_map(|a| portage_solver::Dep::parse(a).ok())
            .any(|d| d.cpn.to_string() == format!("{cat}/{pkg}"))
    };
    let h = held.first()?;
    // The packages the plan merges only to pull the provider along.
    let parents: Vec<&(String, String)> = plan
        .entries
        .iter()
        .filter(|e| (&e.category, &e.package) == (&h.category, &h.package))
        .flat_map(|e| &e.required_by)
        .collect();
    let dropped: Vec<String> = plan
        .entries
        .iter()
        .filter(|e| {
            matches!(e.outcome, PretendOutcome::New { .. })
                && wanted(&e.category, &e.package)
                && parents.contains(&&(e.category.clone(), e.package.clone()))
        })
        .map(|e| format!("{}/{}", e.category, e.package))
        .collect();
    let (cp, version, _) = h.holders.first()?;
    // Else the user's own atom for the provider is what cannot be met.
    let dropped = if dropped.is_empty() {
        req.atoms
            .iter()
            .filter(|a| {
                portage_solver::Dep::parse(a)
                    .is_ok_and(|d| d.cpn.to_string() == format!("{}/{}", h.category, h.package))
            })
            .cloned()
            .collect()
    } else {
        dropped
    };
    (!dropped.is_empty()).then(|| {
        super::hold_message(
            &dropped.join(", "),
            &format!("{cp}-{version}"),
            &format!("{}/{}", h.category, h.package),
        )
    })
}

/// Drop every request made so far for the move of a provider that is now
/// withheld: the rebuilds and atoms that let its holders follow, the `||`
/// arms that let a consumer accept it, and their display pairs. The
/// provider stays where it is, so none of them is needed. A request that
/// also serves a provider still moving is kept.
/// `seen` holds every round's notes, pairs and causes; `fix` is this round's
/// requests, `opts` the requests of the rounds before.
fn withdraw_held_requests(seen: &mut HolderFix, fix: &mut HolderFix, opts: &mut PoolOpts) {
    let HolderFix {
        no_route: held,
        parents,
        rebuilt,
        causes,
        withheld,
        ..
    } = seen;
    let is_held = |p: &(String, String)| {
        withheld.contains(p)
            || held
                .iter()
                .any(|h| (&h.category, &h.package) == (&p.0, &p.1))
    };
    let moot = |request: &String| {
        let mut served = causes.iter().filter(|(r, _)| r == request).peekable();
        served.peek().is_some() && served.all(|(_, p)| is_held(p))
    };
    fix.rebuild.retain(|r| !moot(r));
    fix.atoms.retain(|a| !moot(a));
    opts.extra_rebuild.retain(|r| !moot(r));
    opts.extra_atoms.retain(|a| !moot(a));
    parents.retain(|(_, p)| !is_held(p));
    rebuilt.retain(|(provider, _)| {
        !held.iter().any(|h| {
            provider
                .strip_prefix(&format!("{}/{}-", h.category, h.package))
                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
        })
    });
}

/// The holder pass withholds a provider by also asking for its installed version.
/// When nothing in the plan depends on that provider and the user did not name
/// it, the pin has done its work and its entry would be an unparented
/// `already_installed` row; the default solver has none.
fn drop_unrequired_pins(result: &mut GraphResult, asked: &[String], pins: &[String]) {
    let cpn = |atom: &String| {
        portage_solver::Dep::parse(atom)
            .ok()
            .map(|d| d.cpn.to_string())
    };
    let asked: HashSet<String> = asked.iter().filter_map(cpn).collect();
    let pinned: HashSet<String> = pins.iter().filter_map(cpn).collect();
    result.entries.retain(|e| {
        let kept_only = matches!(e.outcome, PretendOutcome::AlreadyInstalled { .. })
            && e.required_by.is_empty();
        let cp = format!("{}/{}", e.category, e.package);
        !(kept_only && pinned.contains(&cp) && !asked.contains(&cp))
    });
}

/// A holder that joins the plan only because its provider moves names that
/// provider as its parent, so the plan says why it is there (, as does
/// for the default solver). A holder the plan rebuilds also files the
/// `(provider, holder)` display pair, so its row is tagged `r` and the provider's
/// "causes rebuilds for" block lists it, as for a rebuild the slot-operator pass finds
/// A pair is kept only while both rows are in the final plan.
fn name_holder_parents(
    result: &mut GraphResult,
    parents: &[super::Followers],
    rebuilt: &[(String, String)],
) {
    for entry in &mut result.entries {
        for (holder, provider) in parents {
            if (&entry.category, &entry.package) == (&holder.0, &holder.1)
                && !entry.required_by.contains(provider)
            {
                entry.required_by.push(provider.clone());
                entry.required_by.sort();
            }
        }
    }
    let planned = |cpv: &str, reinstall: bool| {
        result.entries.iter().any(|e| {
            let name = format!("{}/{}", e.category, e.package);
            match &e.outcome {
                PretendOutcome::Reinstall { version, .. } if reinstall => {
                    format!("{name}-{version}") == cpv
                }
                PretendOutcome::Upgrade { to, .. } if !reinstall => format!("{name}-{to}") == cpv,
                _ => false,
            }
        })
    };
    let pairs: Vec<_> = rebuilt
        .iter()
        .filter(|(provider, holder)| planned(provider, false) && planned(holder, true))
        .cloned()
        .collect();
    result.abi_rebuilds.extend(pairs);
    result.abi_rebuilds.sort();
    result.abi_rebuilds.dedup();
}

/// The planned binaries (`cat/pkg-ver`) whose recorded built slot-operator
/// atom names a sub-slot the plan leaves differently: the provider is in the
/// plan (its entry's sub-slot) or kept installed (the vdb's). A `||` group's
/// alternatives all count, so this may mask a binary Portage would keep; the
/// ebuild stays offered, so the plan is still sound. Not applied under
/// `--usepkgonly`, which has no ebuild to fall back to.
fn stale_built_binaries(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    entries: &[GraphEntry],
) -> Vec<String> {
    if lazy.bin.is_none() || req.usepkgonly {
        return Vec::new();
    }
    let mut stale = Vec::new();
    for entry in entries
        .iter()
        .filter(|e| e.source == super::CandidateSource::Binary)
    {
        let cp = format!("{}/{}", entry.category, entry.package);
        let version = match &entry.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => version,
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to,
            _ => continue,
        };
        let Some(record) = lazy.record(&cp, version) else {
            continue;
        };
        let use_set = lazy.use_of(&record);
        let mismatched = record.raw_deps.iter().any(|raw| {
            let toks: Vec<String> = raw.split_whitespace().map(str::to_string).collect();
            let Ok(flat) = portage_use_reduce::use_reduce_flat(
                &toks,
                &use_set,
                portage_use_reduce::MatchMode::Normal,
            ) else {
                return false;
            };
            flat.iter().any(|tok| {
                let Some(atom) = parse_dep_atom(tok, "solver_bridge_stale_built") else {
                    return false;
                };
                if !super::is_built_slot_op(&atom) || atom.blocker != portage_dep::Blocker::None {
                    return false;
                }
                let planned = entries
                    .iter()
                    .find(|e| {
                        e.category == atom.category
                            && e.package == atom.package
                            && e.slot.as_deref() == atom.slot.as_deref()
                    })
                    .and_then(|e| e.sub_slot.clone())
                    .or_else(|| {
                        installed_refs(&req.root, &atom.category, &atom.package)
                            .into_iter()
                            .find(|r| Some(r.slot.as_str()) == atom.slot.as_deref())
                            .map(|r| r.sub_slot)
                    });
                planned.is_some_and(|sub| Some(sub.as_str()) != atom.sub_slot.as_deref())
            })
        });
        if mismatched {
            stale.push(format!("{cp}-{version}"));
        }
    }
    stale
}

fn resolve_pubgrub_at(
    req: &ResolveRequest,
    opts: &PoolOpts,
) -> Result<(GraphResult, Vec<String>, HolderFix), String> {
    let relax = opts.relax;
    let with_extra_atoms;
    let asked: &[String] = &req.atoms;
    let req = if opts.extra_atoms.is_empty() {
        req
    } else {
        let mut grown = req.clone();
        grown.atoms.extend(opts.extra_atoms.iter().cloned());
        with_extra_atoms = grown;
        &with_extra_atoms
    };
    let repos = find_repos(&req.config_root).map_err(|e| format!("finding repos: {e}"))?;
    let (seeds, shallow) = closure_seeds(req)?;
    let seed_cpns: Vec<portage_solver::Cpn> = seeds
        .iter()
        .chain(shallow.iter())
        .filter_map(|cp| portage_solver::Cpn::parse(cp).ok())
        .collect();
    if let Some(progress) = &req.progress {
        progress.set_phase(portage_util::Phase::Index);
    }
    let lazy = LazyRepo::build_relaxed(req, repos, (&seeds, &shallow), opts)
        .map_err(|e| format!("reading repo facts: {e}"))?;
    // The kept/rebuild set is computed before the provider exists (deps are
    // converted inside `new_for_targets`).
    let installed = all_installed_packages(&req.root);
    let mut kept = KeptInstalled::of(req, &lazy, &installed);
    // An atom the holder pass added only pins a version; it is not a request to
    // reinstall it, so it prints no `R` row.
    for atom in opts.extra_atoms.iter().filter(|a| !asked.contains(a)) {
        if let Some(cpv) = atom.strip_prefix('=') {
            kept.rebuild.remove(cpv);
        }
    }
    kept.rebuild.extend(opts.extra_rebuild.iter().cloned());
    // Root-target cps for the `||` pass: an alternative naming the probe
    // target itself is in-graph trivially (the texinfo/emacs shape).
    let mut root_cps = HashSet::new();
    for atom in &req.atoms {
        let Ok(dep) = portage_solver::Dep::parse(atom) else {
            continue;
        };
        if dep.blocker.is_some() {
            continue;
        }
        root_cps.insert(format!("{}", dep.cpn));
    }
    // #34 S5 G2 (round 2) fixpoint: the parent-USE reinstall pass needs
    // the solved plan -- only solution members whose deps expand exert
    // USE pressure on an installed child -- and each new rebuild
    // member's expanded deps can pull further parents in.
    // `apply_parent_use_reinstalls` only grows `rebuild`, so that half of
    // the loop terminates when a pass adds nothing.
    // #34 S5 G5/G6: the `||` reorder/drop pass rides the same loop -- a
    // solve whose `||` groups resolve away from the already-in-graph
    // branch re-solves with that branch first (or the installed wrong
    // pick dropped) until the override set stops changing. Overrides are
    // not monotonic, so an override signature repeating means the loop
    // oscillates and the previous plan wins.
    let mut overrides = OrChoiceOverrides::new();
    let mut seen_override_sigs: HashSet<String> = HashSet::new();
    let mut previous: Option<SolvedRound> = None;
    let mut rounds = 0;
    if let Some(progress) = &req.progress {
        progress.set_phase(portage_util::Phase::Resolve);
    }
    let (order, parents) = loop {
        rounds += 1;
        let mut provider = pubgrub_provider(req, &lazy, &kept, &installed, &seed_cpns, &overrides);
        let targets = pubgrub_targets(req, &lazy, &installed, &provider)?;
        let solution = match provider.resolve_targets(targets) {
            Ok(solution) => solution,
            Err(engine_error) => {
                // An override pass that breaks the solve falls back to the
                // previous plan (the dropped branch was load-bearing); the
                // first pass has no previous plan and reports the error.
                if let Some((order, parents)) = previous {
                    break (order, parents);
                }
                return Err(portage_atom_pubgrub::format_solve_error(engine_error));
            }
        };
        let mut order = Vec::new();
        if let Some(progress) = &req.progress {
            progress.set_phase(portage_util::Phase::Order);
        }
        for (pkg, ver) in provider.install_order(&solution) {
            if let portage_atom_pubgrub::PortagePackage::Real { cpn, .. } = &pkg {
                pg_trace(&mut std::io::stderr(), format_args!("pg-plan {cpn}-{ver}"));
                order.push((format!("{cpn}"), format!("{ver}")));
            }
        }
        let mut parents: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for edge in provider.dependency_graph(&solution) {
            let portage_atom_pubgrub::PortagePackage::Real { cpn: from_cpn, .. } = &edge.from.0
            else {
                continue;
            };
            let (portage_atom_pubgrub::PortagePackage::Real { cpn: to_cpn, .. }, to_ver) = &edge.to
            else {
                continue;
            };
            let (from_cat, from_pkg) = match format!("{from_cpn}").split_once('/') {
                Some(pair) => (pair.0.to_string(), pair.1.to_string()),
                None => continue,
            };
            parents
                .entry(format!("{to_cpn}-{to_ver}"))
                .or_default()
                .push((from_cat, from_pkg));
        }
        let before = kept.rebuild.len();
        let plan = SolvedPlan {
            members: order.iter().cloned().collect(),
            taken: solution_taken_edges(&parents),
        };
        kept.apply_parent_use_reinstalls(req, &lazy, &installed, &plan);
        let grew = kept.rebuild.len() != before;
        let fresh = compute_or_overrides(
            req, &lazy, &kept, &installed, &order, &parents, &root_cps, &overrides,
        );
        if !grew && fresh == overrides {
            break (order, parents);
        }
        if fresh != overrides {
            let signature = fresh.signature();
            if !seen_override_sigs.insert(signature)
                || seen_override_sigs.len() > OR_FIXPOINT_MAX_PASSES
            {
                pg_trace(
                    &mut std::io::stderr(),
                    format_args!("pg-or-oscillate fallback"),
                );
                if let Some((order, parents)) = previous {
                    break (order, parents);
                }
                break (order, parents);
            }
            overrides = fresh;
        }
        if rounds >= PUBGRUB_FIXPOINT_MAX_ROUNDS {
            pg_trace(
                &mut std::io::stderr(),
                format_args!("pg-or-round-cap fallback"),
            );
            if let Some((order, parents)) = previous {
                break (order, parents);
            }
            break (order, parents);
        }
        previous = Some((order, parents));
    };
    let mut result =
        graph_result_from_order(req, &lazy.repos, &lazy, &order, &parents, Some(&kept));
    // S9: the engine never sees REQUIRED_USE, masked
    // disclosure or the autounmask gate, so replay them read-only over the
    // solved plan; passing probes validate clean and keep their output.
    if let Some(validation) = bridge_validate_aborts(req, &lazy, &parents, &result.entries)? {
        bridge_apply_validation(req, &lazy, &mut result, validation);
    }
    if relax.any() {
        record_relaxed_changes(req, &lazy, &order, &mut result);
    }
    let stale = stale_built_binaries(req, &lazy, &result.entries);
    let mut fix = holder_fix(req, asked, &lazy, &installed, &result.entries);
    let plan = PlanView {
        req,
        lazy: &lazy,
        installed: &installed,
        entries: &result.entries,
        keys: dep_keys(req),
    };
    tree_refusal_fix(&plan, &result.stale_pin_refusals, &mut fix);
    if matches!(req.deep, Deep::Bounded(_)) {
        solve_scanned_rebuilds(&result.entries, &result.abi_rebuilds, &mut fix);
    }
    Ok((result, stale, fix))
}

/// What the holder pass asks of the next solve (see [`holder_fix`]).
#[derive(Default)]
struct HolderFix {
    rebuild: Vec<String>,
    atoms: Vec<String>,
    /// Withheld moves with a route-less holder, for the note.
    no_route: Vec<super::HeldBackNoRoute>,
    /// `(holder, provider)` as `(category, package)`: why a holder joins the plan.
    parents: Vec<super::Followers>,
    /// `(provider_cpv, holder_cpv)` of each holder the plan rebuilds because its provider
    /// moves: the display pair the slot-operator pass files for a walked consumer.
    rebuilt: Vec<(String, String)>,
    /// `(request, provider)`: the provider whose move a `rebuild` or `atoms`
    /// entry serves, so the request goes when that move is withheld.
    causes: Vec<(String, (String, String))>,
    /// Providers this round keeps at their installed version, with or without a note.
    withheld: Vec<(String, String)>,
}

/// Installed packages whose recorded dependency on a package the plan moves no
/// longer holds (charter property 1): each either follows the move (a rebuild,
/// or the version whose tree dependencies accept it, see
/// [`super::holder_has_route`]) or, when one of them cannot, the move is
/// withheld by also asking for the provider's installed version.
/// Read-only over the solved plan; the caller re-solves with the answer.
fn holder_fix(
    req: &ResolveRequest,
    asked: &[String],
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    entries: &[GraphEntry],
) -> HolderFix {
    use super::{provider_atoms, provider_atoms_accept};
    let bound = |e: &GraphEntry| super::merge_bound_version(&e.outcome).cloned();
    let keys = dep_keys(req);
    let mut fix = HolderFix::default();
    // Only holders the plan or the world reaches matter, like the default
    // solver's reverse scan. The plan's own dependencies always seed it: a
    // world atom that is not installed yet reaches nothing installed.
    let mut seeds = req.config.complete_seed_atoms.clone();
    if !seeds.is_empty() {
        seeds.extend(req.atoms.iter().cloned());
    }
    seeds.extend(super::merge_bound_dep_atoms(entries));
    seeds.sort();
    seeds.dedup();
    let reachable = crate::slot_operator::InstalledReachability::for_run(&req.root, req.with_bdeps)
        .reachable(&seeds, &[]);
    for e in entries {
        let Some(new_ver) = bound(e) else { continue };
        let provider = (e.category.clone(), e.package.clone());
        let slot = e.slot.as_deref().unwrap_or("0");
        let new = format!(
            // match-str-ok: merge-list entry (Option slot/sub-slot), not a Candidate
            "{}/{}-{new_ver}:{slot}/{}",
            e.category,
            e.package,
            e.sub_slot.as_deref().unwrap_or(slot)
        );
        let Some(old) = installed
            .iter()
            .find(|i| i.category == e.category && i.package == e.package && i.slot == slot)
        else {
            continue;
        };
        let old_str = old.match_str(&req.root);
        let mut broken: Vec<((String, String, String), String)> = Vec::new();
        for holder in installed {
            if !reachable.contains(&(holder.category.clone(), holder.package.clone()))
                || (holder.category == e.category && holder.package == e.package)
            {
                continue;
            }
            // A holder the plan moves is judged by the version it moves to
            // (its tree dependencies), a kept one by what the vdb recorded.
            // A rebuild the bridge synthesised for the new sub-slot is at the installed
            // version only because nothing chose another: it counts as kept, so its
            // recorded pin is judged and the holder may move to a newer version.
            let planned = entries.iter().find_map(|h| {
                (h.category == holder.category
                    && h.package == holder.package
                    && !matches!(
                        h.outcome,
                        PretendOutcome::Reinstall {
                            slot_operator_rebuild: true,
                            ..
                        }
                    ))
                .then(|| bound(h))
                .flatten()
            });
            let deps: [String; 5] = match &planned {
                Some(ver) => {
                    let Some(rec) = lazy
                        .load_versions(&format!("{}/{}", holder.category, holder.package))
                        .ok()
                        .and_then(|vs| vs.into_iter().find(|v| &v.version == ver))
                    else {
                        continue;
                    };
                    rec.raw_deps.clone()
                }
                None => {
                    lazy.installed_dep_strings(&holder.category, &holder.package, &holder.version)
                }
            };
            let texts: Vec<&str> = keys.iter().map(|k| deps[*k].as_str()).collect();
            let use_flags = super::read_vdb_flag_set(
                &req.root,
                &holder.category,
                &holder.package,
                &holder.version,
                "USE",
            );
            let atoms = provider_atoms(&texts, &use_flags, &provider);
            if !atoms.is_empty()
                && provider_atoms_accept(&atoms, &old_str)
                && !provider_atoms_accept(&atoms, &new)
            {
                let pin = atoms
                    .iter()
                    .find(|a| !provider_atoms_accept(std::slice::from_ref(*a), &new));
                broken.push((
                    (
                        holder.category.clone(),
                        holder.package.clone(),
                        holder.version.clone(),
                    ),
                    pin.or(atoms.first()).cloned().unwrap_or_default(),
                ));
            }
        }
        if broken.is_empty() {
            continue;
        }
        let (routes, note) = super::holder_routes(super::WithheldProvider {
            gate: lazy.gate(),
            config: &req.config,
            root: &req.root,
            with_bdeps: req.with_bdeps,
            provider: &provider,
            new: &new,
            slot,
            installed_version: &old.version,
            skipped_version: &new_ver,
            holders: &broken,
        });
        let plan = PlanView {
            req,
            lazy,
            installed,
            entries,
            keys,
        };
        let required = || plan_requires_move(&plan, &provider, &old_str);
        if note.is_some()
            || !(super::request_updates(asked, req.update, &req.deep, &provider) || required())
        {
            // A holder cannot follow, or nothing asks for or requires the provider's
            // move: the provider stays where it is.
            fix.no_route.extend(note);
            fix.withheld.push(provider.clone());
            fix.atoms
                .push(format!("={}/{}-{}", e.category, e.package, old.version));
        } else {
            for (((c, p, v), _), route) in broken.iter().zip(routes) {
                fix.parents.push(((c.clone(), p.clone()), provider.clone()));
                let route = route.expect("every holder has a route");
                fix.atoms.extend(route.asks);
                let target = route.version;
                let request = if target == *v {
                    fix.rebuilt.push((
                        format!("{}/{}-{new_ver}", e.category, e.package),
                        format!("{c}/{p}-{v}"),
                    ));
                    let cpv = format!("{c}/{p}-{v}");
                    fix.rebuild.push(cpv.clone());
                    cpv
                } else {
                    let atom = format!("={c}/{p}-{target}");
                    fix.atoms.push(atom.clone());
                    atom
                };
                fix.causes.push((request, provider.clone()));
            }
        }
    }
    fix
}

/// A rebuild the slot-operator scan added after the solve has no dependencies in the
/// plan: past a `--deep=N` bound its package was a kept leaf, so what the rebuilt
/// package needs (a `||` arm that only the new provider selects) was never solved.
/// Ask for it as a rebuild member, so the next round expands its dependencies,
/// and carry its `(provider, consumer)` display pair, which only the scan files.
fn solve_scanned_rebuilds(
    entries: &[GraphEntry],
    abi_rebuilds: &[(String, String)],
    fix: &mut HolderFix,
) {
    for e in entries {
        if let PretendOutcome::Reinstall {
            version,
            slot_operator_rebuild: true,
            ..
        } = &e.outcome
        {
            let cpv = format!("{}/{}-{version}", e.category, e.package);
            for pair in abi_rebuilds.iter().filter(|(_, c)| *c == cpv) {
                fix.rebuilt.push(pair.clone());
                // The rebuild serves the provider's move: it goes when that move is held.
                if let Some((category, package, _)) = super::split_cpv(&pair.0) {
                    fix.causes.push((cpv.clone(), (category, package)));
                }
            }
            fix.rebuild.push(cpv);
        }
    }
}

/// The dependency-string indexes the holder pass reads: build-time ones only with `--with-bdeps`.
fn dep_keys(req: &ResolveRequest) -> &'static [usize] {
    if req.with_bdeps {
        &[0, 1, 2, 3, 4]
    } else {
        &[1, 3, 4]
    }
}

/// The solved plan and what it was solved against, as the holder pass reads it.
struct PlanView<'a> {
    req: &'a ResolveRequest,
    lazy: &'a LazyRepo,
    installed: &'a [super::InstalledPackage],
    entries: &'a [GraphEntry],
    /// The dependency-string indexes that count (see [`holder_fix`]).
    keys: &'a [usize],
}

/// Whether a package the plan merges has a tree dependency on `provider` that
/// rejects its installed version `old_str`.
fn plan_requires_move(plan: &PlanView<'_>, provider: &(String, String), old_str: &str) -> bool {
    let PlanView {
        req,
        lazy,
        installed,
        entries,
        keys,
    } = *plan;
    entries.iter().any(|m| {
        let Some(ver) = super::merge_bound_version(&m.outcome) else {
            return false;
        };
        let Some(rec) = lazy
            .load_versions(&format!("{}/{}", m.category, m.package))
            .ok()
            .and_then(|vs| vs.into_iter().find(|v| &v.version == ver))
        else {
            return false;
        };
        let texts: Vec<&str> = keys.iter().map(|k| rec.raw_deps[*k].as_str()).collect();
        // The USE of the installed instance, when there is one (a new package has none).
        let use_flags = installed
            .iter()
            .find(|i| i.category == m.category && i.package == m.package)
            .map(|i| {
                super::read_vdb_flag_set(&req.root, &i.category, &i.package, &i.version, "USE")
            })
            .unwrap_or_default();
        let atoms = super::tree_route_atoms(&texts, &use_flags, provider);
        !atoms.is_empty() && !super::provider_atoms_accept(&atoms, old_str)
    })
}

/// What the tree-pin refusals of the solved plan ask of the next solve.
/// A consumer outside the walk whose own tree ebuild rejects the new
/// provider (whether the refusal came from its tree or from its recorded pin)
/// either has a `||` arm that accepts it (the arm's packages are asked
/// for, so the plan merges them and the consumer is rebuilt), or is pinned: the
/// move is then withheld, as for a holder with no route. Nothing lifts the hold:
/// not a planned package that needs the move, not a request for a version.
/// A recorded pin is withheld only when no visible version of the consumer
/// accepts the new provider, and never asks for an arm: the record would
/// refuse the rebuild again.
fn tree_refusal_fix(plan: &PlanView<'_>, refusals: &[super::StalePinRefusal], fix: &mut HolderFix) {
    let PlanView {
        req,
        lazy,
        installed,
        entries,
        keys,
    } = *plan;
    // Per withheld provider: the note under construction.
    let mut withheld: Vec<super::HeldBackNoRoute> = Vec::new();
    for r in refusals.iter().filter(|r| !r.no_ebuild) {
        let Some(e) = entries.iter().find(|e| {
            super::merge_bound_version(&e.outcome)
                .is_some_and(|v| r.provider == format!("{}/{}-{v}", e.category, e.package))
        }) else {
            continue;
        };
        let Some(consumer) = installed.iter().find(|i| i.cpv() == r.consumer) else {
            continue;
        };
        let provider = (e.category.clone(), e.package.clone());
        let slot = e.slot.as_deref().unwrap_or("0");
        let new_ver = super::merge_bound_version(&e.outcome)
            .cloned()
            .unwrap_or_default();
        let new = format!(
            // match-str-ok: merge-list entry (Option slot/sub-slot), not a Candidate
            "{}/{}-{new_ver}:{slot}/{}",
            e.category,
            e.package,
            e.sub_slot.as_deref().unwrap_or(slot)
        );
        let Some(old) = installed
            .iter()
            .find(|i| i.category == e.category && i.package == e.package && i.slot == slot)
        else {
            continue;
        };
        let deps =
            lazy.installed_dep_strings(&consumer.category, &consumer.package, &consumer.version);
        let tree = lazy
            .load_versions(&format!("{}/{}", consumer.category, consumer.package))
            .ok()
            .and_then(|vs| vs.into_iter().find(|v| v.version == consumer.version))
            .map_or(deps, |rec| rec.raw_deps);
        let texts: Vec<&str> = keys.iter().map(|k| tree[*k].as_str()).collect();
        let use_flags = super::read_vdb_flag_set(
            &req.root,
            &consumer.category,
            &consumer.package,
            &consumer.version,
            "USE",
        );
        // An arm naming a package with no version in the tree cannot be merged: the
        // consumer is then as pinned as if the group had no other arm.
        let mergeable = |atom: &String| {
            portage_solver::Dep::parse(atom).is_ok_and(|d| {
                lazy.load_versions(&format!("{}", d.cpn))
                    .is_ok_and(|vs| !vs.is_empty())
            })
        };
        if !r.tree_pin && recorded_refusal_is_moot(plan, fix, consumer, &provider, &new) {
            continue;
        }
        if let Some(arm) = super::tree_follow_atoms(&texts, &use_flags, &provider, &new)
            .filter(|arm| arm.iter().all(mergeable))
        {
            // A recorded pin refuses the rebuild whatever the arm: ask for nothing.
            if r.tree_pin {
                fix.causes
                    .extend(arm.iter().map(|a| (a.clone(), provider.clone())));
                fix.parents.push((
                    (consumer.category.clone(), consumer.package.clone()),
                    provider.clone(),
                ));
                fix.atoms.extend(arm);
            }
            continue;
        }
        let holder = (
            format!("{}/{}", consumer.category, consumer.package),
            consumer.version.clone(),
            r.atom.clone(),
        );
        match withheld
            .iter_mut()
            .find(|h| h.category == provider.0 && h.package == provider.1)
        {
            Some(h) => h.holders.push(holder),
            None => withheld.push(super::HeldBackNoRoute {
                category: provider.0.clone(),
                package: provider.1.clone(),
                slot: slot.to_string(),
                installed_version: old.version.clone(),
                skipped_version: new_ver,
                holders: vec![holder],
            }),
        }
    }
    for h in &mut withheld {
        fix.withheld.push((h.category.clone(), h.package.clone()));
        h.holders.sort();
        fix.atoms.push(format!(
            "={}/{}-{}",
            h.category, h.package, h.installed_version
        ));
    }
    fix.no_route.extend(withheld);
}

/// Whether a refusal from the consumer's recorded pin needs no hold here:
/// the holder pass already holds the provider for this consumer, or some
/// visible version of the consumer (a rebuild of the installed one
/// included) accepts the new provider, so the consumer is not stuck.
fn recorded_refusal_is_moot(
    plan: &PlanView<'_>,
    fix: &HolderFix,
    consumer: &super::InstalledPackage,
    provider: &(String, String),
    new: &str,
) -> bool {
    let cp = format!("{}/{}", consumer.category, consumer.package);
    let judged = fix.no_route.iter().any(|h| {
        (&h.category, &h.package) == (&provider.0, &provider.1)
            && h.holders
                .iter()
                .any(|(c, v, _)| *c == cp && *v == consumer.version)
    });
    judged
        || super::holder_has_route(super::HolderRouteArgs {
            gate: plan.lazy.gate(),
            config: &plan.req.config,
            root: &plan.req.root,
            holder: &(
                consumer.category.clone(),
                consumer.package.clone(),
                consumer.version.clone(),
            ),
            provider,
            new_provider: &[new.to_string()],
            with_bdeps: plan.req.with_bdeps,
        })
        .is_some()
}

/// Name the keyword, licence and mask changes the relaxed plan's members need
/// (the walk's own [`visibility_changes`]), mark their rows, and fill the
/// `#required by` chains from the settled entries.
fn record_relaxed_changes(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    order: &[(String, String)],
    result: &mut GraphResult,
) {
    for (cp, version) in order {
        let Some(record) = lazy.record(cp, version) else {
            continue;
        };
        let Ok(candidates) = lazy
            .gate()
            .repo_candidates(&record.category, &record.package)
        else {
            continue;
        };
        let Some(resolved) = candidates
            .iter()
            .filter(|c| c.version == record.version && c.repo_name == record.repo_name)
            .max_by_key(|c| c.repo_priority)
        else {
            continue;
        };
        let provenance =
            super::visibility_provenance(resolved, &record.category, &record.package, &req.config);
        let cpv_str = resolved.match_str(&record.category, &record.package);
        let changes = visibility_changes(VisibilityChangesArgs {
            resolved,
            category: &record.category,
            package: &record.package,
            version: &record.version,
            cpv_str: &cpv_str,
            config: &req.config,
            mask_entry: &provenance,
            suggest_keywords: req.autounmask_suggest_keywords,
            suggest_license: req.autounmask_suggest_license,
            suggest_masks: req.autounmask_suggest_masks,
            all_candidates: &|| candidates.clone(),
        });
        result.autounmask_keyword_changes.extend(changes.keyword);
        result.autounmask_license_changes.extend(changes.license);
        result.autounmask_mask_changes.extend(changes.mask);
        if let Some(entry) = result
            .entries
            .iter_mut()
            .find(|e| e.category == record.category && e.package == record.package)
        {
            entry.keyword_mask = super::keyword_mask_marker(
                resolved,
                &record.category,
                &record.package,
                &req.config,
                &provenance.mask_entry,
            );
            entry.provenance = provenance;
        }
    }
    let top_level = TopLevel {
        atoms: req.atoms.iter().map(String::as_str).collect(),
        sets: &req.argument_sets,
    };
    for changes in [
        &mut result.autounmask_keyword_changes,
        &mut result.autounmask_license_changes,
        &mut result.autounmask_mask_changes,
    ] {
        fill_non_use_change_chains(&result.entries, changes, &top_level, &req.root);
    }
}

#[cfg(test)]
mod tests;
