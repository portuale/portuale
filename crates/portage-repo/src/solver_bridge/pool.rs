//! Lazy repo, vdb and binary fact loading, candidate pool options and the LazyRepo reachability closure.

use crate::solver_bridge::*;
use crate::{
    BinaryChangedDepsGate, BinaryGate, IgnoredBinariesArgs, IgnoredBinary, ignored_binaries,
};
use std::rc::Rc;

// --- Lazy fact loading -----------------------------------------------------

/// One repo version with everything a bridge needs except resolved USE
/// (computed on demand by [`LazyRepo::use_of`]).
#[derive(Clone)]
pub(crate) struct LoadedVersion {
    pub(crate) category: String,
    pub(crate) package: String,
    pub(crate) version: String,
    pub(crate) slot: String,
    pub(crate) sub_slot: String,
    pub(crate) repo_name: String,
    pub(crate) iuse: String,
    pub(crate) keywords: Vec<String>,
    /// Raw `REQUIRED_USE` for the post-solve abort validator (the engine
    /// never sees it: `version_row` keeps passing `None`).
    pub(crate) required_use: String,
    /// DEPEND, RDEPEND, BDEPEND, PDEPEND, IDEPEND in that order.
    pub(crate) deps: [Vec<portage_solver::DepEntry>; 5],
    /// The raw md5-cache strings the trees parsed from, for merge-order edge
    /// building over the exact walk-path helper.
    pub(crate) raw_deps: [String; 5],
    /// `Some` for a binary package (`--usepkg`): the build-time facts that
    /// replace what an ebuild computes. `None` for an ebuild or an installed-only record.
    pub(crate) binary: Option<BinaryFacts>,
    /// Raw `SRC_URI` and the repo directory it was read from, for the row's
    /// download size (empty for a binary or an installed-only record).
    pub(crate) src_uri: String,
    pub(crate) repo_location: PathBuf,
    /// Raw `RESTRICT` (empty for a binary or an installed-only record).
    pub(crate) restrict: String,
    /// Raw `PROPERTIES` (empty for a binary or an installed-only record).
    pub(crate) properties: String,
    /// Raw `EAPI` (gates `MASKED_USE`).
    pub(crate) eapi: String,
    /// Raw `MASKED_USE` metadata (empty for installed-only records).
    pub(crate) masked_use: String,
}

/// What a binary candidate carries that an ebuild computes: the USE it was
/// built with (not recomputed), where it lives, and which build it is.
#[derive(Clone)]
pub(crate) struct BinaryFacts {
    pub(crate) use_set: Rc<HashSet<String>>,
    pub(crate) remote: bool,
    pub(crate) build_id: Option<String>,
    pub(crate) build_time: Option<i64>,
    /// `SIZE` from the `Packages` index (the download size of a remote binary).
    pub(crate) size: Option<u64>,
    /// The index record's `PATH` and `MTIME` (`_mtime_` accepted), for the
    /// already-downloaded check.
    pub(crate) path: Option<String>,
    pub(crate) mtime: Option<i64>,
}

/// The `--usepkg` request options the binary pool needs, with the local index.
#[derive(Clone)]
pub(crate) struct BinPool {
    pub(crate) index: std::sync::Arc<BinaryIndex>,
    pub(crate) usepkg: bool,
    pub(crate) usepkgonly: bool,
    pub(crate) getbinpkg: bool,
    pub(crate) respect_use: bool,
    pub(crate) respect_user_patches: bool,
    pub(crate) newuse: bool,
    pub(crate) changed_use: bool,
    pub(crate) with_bdeps: bool,
    pub(crate) exclude: Vec<String>,
    pub(crate) include: Vec<String>,
    /// `cat/pkg-ver` of binaries a solve found stale: not offered, so the
    /// ebuild of that version is.
    pub(crate) masked: HashSet<String>,
    pub(crate) changed_slot: bool,
    pub(crate) newrepo: bool,
    /// See [`PoolOpts::asked_use`].
    pub(crate) asked_use: HashMap<(String, String), Vec<String>>,
}

impl LoadedVersion {
    /// `category/package-version` spelling (the plan/map join key).
    pub(crate) fn cpv(&self) -> String {
        format!("{}/{}-{}", self.category, self.package, self.version)
    }
}

/// Every CPN referenced by parsed dep trees (both conditional branches): the
/// over-approximating closure edge.
pub(crate) fn referenced_cpns(entries: &[portage_solver::DepEntry], out: &mut Vec<String>) {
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
pub(crate) fn cp_exists(repos: &[RepoConfig], categories: &BTreeSet<String>, cp: &str) -> bool {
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

/// Whether a dependency name has repo files or a binary record under `--usepkg`.
fn cp_resolvable(repo: &LazyRepo, cp: &str) -> bool {
    cp_exists(&repo.repos, &repo.categories.set, cp)
        || repo
            .load_versions(cp)
            .is_ok_and(|versions| !versions.is_empty())
}

/// Which visibility checks the candidate pool relaxes: one autounmask level
/// (`--autounmask*`), `(licence, keywords, masks)`. The default is the strict
/// pool of [`is_visible`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Relax {
    pub(crate) license: bool,
    pub(crate) keywords: bool,
    pub(crate) masks: bool,
}

/// What a pool build is told besides the request: the autounmask level and the
/// binaries a previous solve found stale (their ebuilds stay offered instead).
#[derive(Clone, Default)]
pub(crate) struct PoolOpts {
    pub(crate) relax: Relax,
    pub(crate) masked_binaries: HashSet<String>,
    /// The USE values the last plan's dependencies ask of a package beyond its
    /// configuration: a binary built with them is offered.
    pub(crate) asked_use: HashMap<(String, String), Vec<String>>,
    /// Installed cpvs a holder pass schedules as rebuilds so they follow
    /// an upgrade.
    pub(crate) extra_rebuild: HashSet<String>,
    /// Extra root atoms of the same pass: `=cat/pkg-ver` to move a holder to the
    /// version that follows the upgrade, or the provider's installed version to
    /// withhold the upgrade a holder cannot follow.
    pub(crate) extra_atoms: Vec<String>,
}

impl Relax {
    pub(crate) fn any(self) -> bool {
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
pub(crate) struct LazyRepo {
    pub(crate) repos: Vec<RepoConfig>,
    pub(crate) config: portage_profile::Config,
    pub(crate) root: std::path::PathBuf,
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    /// Portage's `settings.categories` for this resolve, shared with the
    /// default walk when the request carries the run's set (built once in
    /// [`LazyRepo::build_relaxed`]): every ebuild lookup below gates on it, like
    /// the default walk's [`CategoryGate`](crate::CategoryGate).
    pub(crate) categories: std::rc::Rc<super::Categories>,
    /// The config root the unlisted-category `!!!` line's path renders from.
    pub(crate) config_root: std::path::PathBuf,
    /// The closure: every CPN the solver may see (`all_packages`).
    pub(crate) closure: HashSet<String>,
    /// The expanded cone inside it: seeds plus everything reached by expanding
    /// dep trees (shallow installed loads excluded). What Portage could have
    /// traversed to (USE-unevaluated superset); read by the G7 blocker
    /// parent test, never by either engine.
    pub(crate) expanded: HashSet<String>,
    pub(crate) loaded: RefCell<HashMap<String, Rc<Vec<LoadedVersion>>>>,
    pub(crate) uses: RefCell<HashMap<String, Rc<HashSet<String>>>>,
    /// Per-run memo for the installed-deps reader below.
    pub(crate) installed_dep_memo: RefCell<crate::MetaMemo>,
    /// The autounmask level the pool is relaxed to (strict unless a retry set it).
    pub(crate) relax: Relax,
    /// The binary pool, when `--usepkg`/`--usepkgonly` asks for one.
    pub(crate) bin: Option<BinPool>,
    /// Whether ebuilds are offered: false under `--usepkgonly` or the explicit
    /// `=n` spelling that drops the ebuild db.
    pub(crate) ebuilds: bool,
    /// `--update`, for the plain virtual slot ranking.
    pub(crate) update: bool,
    /// The request, for the walk's `||`-aware blocker lookahead.
    pub(crate) req: ResolveRequest,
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
    pub(crate) fn build_relaxed(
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
            update: req.update,
            req: req.clone(),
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
                changed_slot: req.changed_slot,
                newrepo: req.newrepo,
                asked_use: opts.asked_use.clone(),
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
                            let parsed = parse_deps(text, &repo.config);
                            let mut refs = Vec::new();
                            referenced_cpns(&parsed, &mut refs);
                            for dep_cp in refs {
                                if !repo.closure.contains(&dep_cp) && cp_resolvable(&repo, &dep_cp)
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
            for version in versions.iter() {
                for class in &version.deps {
                    referenced_cpns(class, &mut refs);
                }
            }
            for dep_cp in refs {
                if !repo.closure.contains(&dep_cp) && cp_resolvable(&repo, &dep_cp) {
                    queue.push((dep_cp, true));
                }
            }
        }
        Ok(repo)
    }

    /// The listed categories every ebuild lookup is gated on.
    pub(crate) fn gate(&self) -> CategoryGate<'_> {
        CategoryGate::new(&self.repos, &self.categories, &self.config_root)
    }

    /// The binaries of what `entries` builds from source, see
    /// [`ignored_binaries`].
    pub(crate) fn ignored_binaries(&self, entries: &[GraphEntry]) -> Vec<IgnoredBinary> {
        let Some(pool) = &self.bin else {
            return Vec::new();
        };
        let gate = self.gate();
        ignored_binaries(IgnoredBinariesArgs {
            entries,
            index: &pool.index,
            getbinpkg: pool.getbinpkg,
            root: &self.root,
            config: &self.config,
            checks: BinaryGate {
                respect_use: pool.respect_use,
                newuse: pool.newuse,
                changed_use: pool.changed_use,
                user_patches: pool.respect_user_patches,
                ebuilds: &[],
                changed_deps: binpkg_changed_deps_active(pool.usepkgonly).then_some(
                    BinaryChangedDepsGate {
                        root: &self.root,
                        with_bdeps: pool.with_bdeps,
                        gate,
                    },
                ),
                ebuild_required: None,
            },
            gate,
            filters: (&pool.exclude, &pool.include),
        })
    }

    /// Parse one repo record's dependency string after expanding its virtual
    /// atoms and arms the way the walk does before enqueueing them.
    // Portage: dep_check.py, _expand_new_virtuals
    pub(crate) fn parse_record_deps(
        &self,
        text: &str,
        category: &str,
        package: &str,
    ) -> Vec<portage_solver::DepEntry> {
        let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
        let expanded = crate::resolve::expand_consumer_virtual_arms(
            crate::resolve::ExpandConsumerVirtualArmsArgs {
                tokens: &tokens,
                consumer: &(category.to_string(), package.to_string()),
                config: &self.config,
                root: &self.root,
                gate: self.gate(),
                update: self.update,
            },
        );
        parse_deps(&expanded.join(" "), &self.config)
    }

    /// Read + parse every version of one `cat/pkg` (no USE), memoized and
    /// shared: the answer is asked for once per atom.
    pub(crate) fn load_versions(&self, cp: &str) -> Result<Rc<Vec<LoadedVersion>>, super::Error> {
        if let Some(cached) = self.loaded.borrow().get(cp) {
            return Ok(Rc::clone(cached));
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
                        deps[i] = self.parse_record_deps(text, category, package);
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
                    properties: metadata.get("PROPERTIES").cloned().unwrap_or_default(),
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
        let versions = Rc::new(versions);
        self.loaded
            .borrow_mut()
            .insert(cp.to_string(), Rc::clone(&versions));
        Ok(versions)
    }

    /// Offer the binaries the walk would (`collect_binary_candidates`: the same
    /// respect-USE, user-patches, changed-deps, ebuild-visibility, exclude/include
    /// filters), each replacing the ebuild record of its version: with `--usepkg`
    /// the binary wins the same-version tie.
    // Portage: depgraph.py, _iter_match_pkgs (binary before ebuild)
    pub(crate) fn add_binary_versions(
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
            changed_slot: pool.changed_slot,
            newrepo: pool.newrepo,
            asked_use: (pool.asked_use)
                .get(&(category.to_string(), package.to_string()))
                .map_or(&[], Vec::as_slice),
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
                    deps[i] = self.parse_record_deps(text, category, package);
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
                    use_set: Rc::new(candidate.binary_use.clone().unwrap_or_default()),
                    remote: candidate.remote,
                    build_id: candidate.build_id.clone(),
                    build_time: candidate.build_time,
                    size: metadata.get("SIZE").and_then(|s| s.parse().ok()),
                    path: metadata.get("PATH").filter(|s| !s.is_empty()).cloned(),
                    mtime: metadata
                        .get("MTIME")
                        .or_else(|| metadata.get("_mtime_"))
                        .and_then(|s| s.trim().parse::<i64>().ok()),
                }),
                src_uri: String::new(),
                repo_location: PathBuf::new(),
                restrict: String::new(),
                properties: String::new(),
                eapi: metadata.get("EAPI").cloned().unwrap_or_default(),
                masked_use: metadata.get("MASKED_USE").cloned().unwrap_or_default(),
            });
        }
        Ok(())
    }

    /// One memoized record by `cat/pkg-version`.
    pub(crate) fn record(&self, cp: &str, version: &str) -> Option<LoadedVersion> {
        let versions = self.load_versions(cp).ok()?;
        versions.iter().find(|v| v.version == version).cloned()
    }

    /// One installed package's five dep strings through the default resolver's
    /// own dynamic-deps reader (live repo metadata for the recorded repo plus
    /// the vdb's own built `:=` atoms, moves applied), in
    /// DEPEND/RDEPEND/BDEPEND/PDEPEND/IDEPEND order.
    /// Portage: FakeVartree.py, _apply_dynamic_deps.
    pub(crate) fn installed_dep_strings(
        &self,
        category: &str,
        package: &str,
        version: &str,
    ) -> [String; 5] {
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

    /// The parsed form of [`LazyRepo::installed_dep_strings`]: see
    /// [`parse_deps`].
    pub(crate) fn installed_parsed_deps(
        &self,
        category: &str,
        package: &str,
        version: &str,
    ) -> [Vec<portage_solver::DepEntry>; 5] {
        self.installed_dep_strings(category, package, version)
            .map(|text| parse_deps(&text, &self.config))
    }

    /// An installed version absent from the repo as a record with its vdb deps
    /// (moves applied), so the engine sees Portage's vdb expansion instead of
    /// the crate's empty-deps stub. `None` for a missing vdb entry or an
    /// unparsable version. The vdb carries no keywords; the slot splits the
    /// same way as every other installed-metadata reader.
    /// Portage: FakeVartree.py, _aux_get_wrapper; resolve/installed_meta.rs:126-130.
    pub(crate) fn installed_record(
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
        let deps = raw_deps
            .each_ref()
            .map(|text| parse_deps(text, &self.config));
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
            properties: read_vdb_string(&self.root, category, package, version, "PROPERTIES"),
            eapi: read_vdb_string(&self.root, category, package, version, "EAPI"),
            masked_use: String::new(),
        })
    }

    /// Resolved USE for one loaded version, memoized per cpv.
    pub(crate) fn use_of(&self, version: &LoadedVersion) -> Rc<HashSet<String>> {
        // A binary keeps the USE it was built with.
        if let Some(binary) = &version.binary {
            return Rc::clone(&binary.use_set);
        }
        let cpv = version.cpv();
        if let Some(cached) = self.uses.borrow().get(&cpv) {
            return Rc::clone(cached);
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
            restrict: &version.restrict,
            properties: &version.properties,
        });
        self.uses.borrow_mut().insert(cpv, Rc::clone(&use_set));
        use_set
    }

    /// USE flags of one repo/offered version, answering empty when the
    /// version is unknown, without cloning its record.
    pub(crate) fn use_of_cp(&self, cp: &str, version: &str) -> Option<Rc<HashSet<String>>> {
        let loaded = self.load_versions(cp).ok()?;
        let record = loaded.iter().find(|record| record.version == version)?;
        Some(self.use_of(record))
    }

    /// The closure as parsed CPNs (unparsable names dropped).
    pub(crate) fn closure_cpns(&self) -> Vec<portage_solver::Cpn> {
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
    pub(crate) fn expanded_contains(&self, category: &str, package: &str) -> bool {
        self.expanded.contains(&format!("{category}/{package}"))
    }
}

/// Target + installed CPN seeds: target atoms' CPNs expand fully (blockers
/// excluded: an unmerge action, not a merge target); installed CPNs load
/// shallowly for favored-version registration and upgrade comparison.
pub(crate) fn closure_seeds(req: &ResolveRequest) -> Result<(Vec<String>, Vec<String>), String> {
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
pub(crate) fn interned(
    value: &str,
) -> portage_solver::interner::Interned<portage_solver::interner::DefaultInterner> {
    portage_solver::interner::Interned::intern(value)
}

/// Split an `IUSE` string into flag names, stripping `+`/`-` default markers.
pub(crate) fn parse_iuse(iuse: &str) -> Vec<String> {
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
pub(crate) fn version_row(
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
pub(crate) fn count_version_deps(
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
pub(crate) struct InstalledView {
    pub(crate) by_slot: HashMap<(String, String, String), Vec<String>>,
    pub(crate) occupied: HashSet<(String, String)>,
}

impl InstalledView {
    pub(crate) fn of(req: &ResolveRequest) -> Self {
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
pub(crate) fn newest_installed(versions: &[String]) -> &str {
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
