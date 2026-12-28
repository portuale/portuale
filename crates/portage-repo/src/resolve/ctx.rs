//! The per-run resolver context: the BFS request plus the derived seed sets.

use crate::*;
use std::collections::BTreeMap;

/// The top-level atom texts, plus the set argument each came from.
pub(crate) struct TopLevel<'a> {
    pub(crate) atoms: HashSet<&'a str>,
    pub(crate) sets: &'a HashMap<String, String>,
}

impl<'a> std::ops::Deref for TopLevel<'a> {
    type Target = HashSet<&'a str>;
    fn deref(&self) -> &Self::Target {
        &self.atoms
    }
}

static NO_SETS: std::sync::LazyLock<HashMap<String, String>> =
    std::sync::LazyLock::new(HashMap::new);

/// Plain atoms with no set argument behind them.
impl<'a> FromIterator<&'a str> for TopLevel<'a> {
    fn from_iter<I: IntoIterator<Item = &'a str>>(iter: I) -> Self {
        Self {
            atoms: iter.into_iter().collect(),
            sets: &NO_SETS,
        }
    }
}

impl TopLevel<'_> {
    /// The `required by …` comment lines naming this argument.
    pub(crate) fn required_by(&self, atom: &str) -> Vec<String> {
        argument_required_by(self.sets, atom)
    }

    /// The dependency-chain rows naming this argument.
    pub(crate) fn chain_rows(&self, atom: &str) -> Vec<(String, String)> {
        argument_chain_rows(self.sets, atom)
    }
}

/// `@set` for a set member (the set given on the command line), else the
/// atom as given. A set path is stored outermost first, space-separated
/// (`@world @selected`, see `ResolveRequest::argument_sets`).
pub(crate) fn argument_label<'b>(sets: &'b HashMap<String, String>, atom: &'b str) -> &'b str {
    sets.get(atom)
        .and_then(|p| p.split(' ').next())
        .unwrap_or(atom)
}

/// The set nested in the argument set that holds `atom` (`@selected` for a
/// world-file atom under `@world`), if any.
pub(crate) fn argument_nested_set<'b>(
    sets: &'b HashMap<String, String>,
    atom: &str,
) -> Option<&'b str> {
    sets.get(atom)?.split(' ').nth(1)
}

/// The `(node, type)` chain rows for the argument `atom`: the nested set as
/// `set`, then the argument.
// Portage: depgraph.py, _get_dep_chain (SetArg parents of a SetArg)
pub(crate) fn argument_chain_rows(
    sets: &HashMap<String, String>,
    atom: &str,
) -> Vec<(String, String)> {
    let mut rows: Vec<(String, String)> = argument_nested_set(sets, atom)
        .map(|n| (n.to_string(), "set".to_string()))
        .into_iter()
        .collect();
    rows.push((
        argument_label(sets, atom).to_string(),
        "argument".to_string(),
    ));
    rows
}

/// The autounmask `# required by …` lines for the argument `atom`: the
/// nested set bare, then `<label> (argument)`.
// Portage: depgraph.py, _get_dep_chain_as_comment
pub(crate) fn argument_required_by(sets: &HashMap<String, String>, atom: &str) -> Vec<String> {
    argument_chain_rows(sets, atom)
        .into_iter()
        .map(|(n, ty)| {
            if ty == "argument" {
                format!("required by {n} (argument)")
            } else {
                format!("required by {n}")
            }
        })
        .collect()
}

/// Per-walk memo of [`merge_order::tree_solved_replacements`] verdicts.
///
/// The key is the pass entries, the circular-dependency map and the other
/// inputs of the simulation ([`TreeSimScope`]); the memo may be shared by
/// the several `ResolveCtx` of one run. Compared by value (`==`), newest
/// last, bounded.
#[derive(Default)]
pub struct TreeSimMemo {
    rows: std::cell::RefCell<Vec<TreeSimRow>>,
}

/// What [`merge_order::tree_solved_replacements`] reads besides the entries
/// and the circular map: the top-level atoms, the system set, the two
/// flags and the root. Nothing else of the config reaches the simulation.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct TreeSimScope {
    pub(crate) atoms: Vec<String>,
    pub(crate) system_packages: Vec<String>,
    pub(crate) implicit_system_deps: bool,
    pub(crate) dynamic_deps: bool,
    pub(crate) root: PathBuf,
}

type TreeSimRow = (
    TreeSimScope,
    Vec<GraphEntry>,
    HashMap<RootCp, Vec<CircularDepChild>>,
    Vec<(usize, usize)>,
);

impl std::fmt::Debug for TreeSimMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TreeSimMemo({} rows)", self.rows.borrow().len())
    }
}

impl TreeSimMemo {
    const CAP: usize = 64;

    /// The memoised verdicts for this exact input, else `compute()`'s.
    pub(crate) fn get_or_compute(
        &self,
        scope: &TreeSimScope,
        entries: &[GraphEntry],
        circular: &HashMap<RootCp, Vec<CircularDepChild>>,
        compute: impl FnOnce() -> Vec<(usize, usize)>,
    ) -> Vec<(usize, usize)> {
        if let Some(hit) = self
            .rows
            .borrow()
            .iter()
            .find(|(s, e, c, _)| s == scope && e.as_slice() == entries && c == circular)
        {
            return hit.3.clone();
        }
        let out = compute();
        let mut rows = self.rows.borrow_mut();
        if rows.len() >= Self::CAP {
            rows.remove(0);
        }
        rows.push((
            scope.clone(),
            entries.to_vec(),
            circular.clone(),
            out.clone(),
        ));
        out
    }
}

/// Breadth-first walk over `atoms` and their dependencies. One `GraphEntry`
/// per distinct category/package/slot, in discovery order; different slots
/// of one package are independent entries, never conflicts by themselves.
// Portage: depgraph.py (dependency walk, slot coexistence)
pub(crate) struct ResolveCtx<'a> {
    pub(crate) root: &'a Path,
    pub(crate) atoms: &'a [String],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) newuse: bool,
    pub(crate) changed_use: bool,
    pub(crate) nodeps: bool,
    /// `--fetchonly`/`-f`, `--fetch-all-uri`/`-F`: with backtracking off they
    /// are tolerable blocker conflicts (`_accept_blocker_conflicts`).
    // Portage: depgraph.py, _accept_blocker_conflicts
    pub(crate) fetchonly: bool,
    pub(crate) fetch_all_uri: bool,
    pub(crate) onlydeps: bool,
    pub(crate) onlydeps_with_rdeps: bool,
    pub(crate) onlydeps_with_ideps: bool,
    pub(crate) update: bool,
    pub(crate) deep: Deep,
    pub(crate) excluded: &'a [String],
    pub(crate) with_bdeps: bool,
    pub(crate) changed_deps: bool,
    pub(crate) changed_slot: bool,
    pub(crate) with_test_deps: bool,
    pub(crate) changed_deps_report: bool,
    pub(crate) verbose: bool,
    pub(crate) selective: bool,
    /// Only when on does the loop re-drive the walk after an autounmask
    /// change grows the accumulator.
    pub(crate) autounmask_backtrack_enabled: bool,
    pub(crate) usepkg: bool,
    pub(crate) usepkgonly: bool,
    pub(crate) binpkg_respect_use: bool,
    pub(crate) binpkg_respect_user_patches: bool,
    pub(crate) binpkg_respect_user_patches_explicit: bool,
    pub(crate) usepkg_exclude: &'a [String],
    pub(crate) usepkg_include: &'a [String],
    pub(crate) buildpkg_proactive: Option<&'a BuildpkgProactive>,
    pub(crate) rebuilt_binaries: bool,
    pub(crate) rebuilt_binaries_timestamp: Option<u64>,
    pub(crate) newrepo: bool,
    pub(crate) buildpkgonly: bool,
    pub(crate) root_deps_running_root: Option<&'a Path>,
    pub(crate) distdir: &'a Path,
    pub(crate) empty: bool,
    pub(crate) getbinpkg: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) backtrack_max: u32,
    pub(crate) reinstall_atoms: &'a [String],
    pub(crate) rebuild_if_new_slot: bool,
    pub(crate) complete_if_new_use: bool,
    pub(crate) complete_if_new_ver: bool,
    pub(crate) rebuild_if_unbuilt: bool,
    pub(crate) rebuild_if_new_rev: bool,
    pub(crate) rebuild_if_new_ver: bool,
    pub(crate) rebuild_exclude: &'a [String],
    pub(crate) rebuild_ignore: &'a [String],
    pub(crate) dynamic_deps: bool,
    pub(crate) implicit_system_deps: bool,
    pub(crate) complete: bool,
    /// The CLI's `@world`/`@selected`-expanded atoms; a member selecting no
    /// package lands in the missing-args report instead of failing the walk.
    pub(crate) set_args: HashSet<String>,
    pub(crate) repos: Vec<RepoConfig>,
    /// Installed `(cat, pkg)` closure reachable from the required sets in
    /// complete mode; empty means "not complete mode" and disables the
    /// slot-operator and reverse-dependency scans.
    pub(crate) slot_op_reachable: HashSet<(String, String)>,
    /// The seeds `slot_op_reachable` was closed from, and the installed index
    /// it came from: the reverse-dependency scan re-closes them per pass
    /// without the packages that pass replaces.
    pub(crate) slot_op_seeds: Vec<String>,
    pub(crate) installed_graph: InstalledReachability,
    /// The same index for the running root, built on first use.
    pub(crate) running_installed_graph: std::cell::OnceCell<InstalledReachability>,
    /// The progress counters of the run (`ResolveRequest::progress`), cloned
    /// so every pass and worker sees the same atomics. Read nowhere here.
    pub(crate) progress: Option<std::sync::Arc<portage_util::ProgressCounters>>,
    /// Like `slot_op_reachable` but without the requested atoms, so the
    /// reverse scan can tell a world-reached consumer from a merely
    /// requested one.
    pub(crate) world_reachable: HashSet<(String, String)>,
    /// Forward-installed closure of the required-set seeds plus args;
    /// computed on every pass, read by blocker classification.
    pub(crate) blocker_retry_closure: HashSet<(String, String)>,
    /// The required sets' installed closure for the complete-graph missed-update
    /// parents: the complete pass uses `complete_seed_atoms`, a plain pass
    /// only has the blocker seeds (the CLI fills those on every phase). Read by
    /// nothing but the report-only parent scan, so it cannot move a merge.
    pub(crate) report_reachable: HashSet<(String, String)>,
    /// Phase-1 merge set; in the complete pass only these cps may newly merge.
    pub(crate) complete_locked_merges: HashSet<(String, String)>,
    /// Phase-1 merge picks for the complete pass to reuse instead of
    /// re-resolving from installed (see `ResolveRequest::complete_reuse`).
    pub(crate) complete_reuse: HashMap<(String, String), PretendOutcome>,
    /// Top-level atom texts, to tell a top-level `NoVisibleCandidate`
    /// (fatal) from a dependency's (reported).
    pub(crate) top_level: TopLevel<'a>,
    /// `(cat, pkg)` of every directly-requested atom; the missing-dependency
    /// backtrack never masks one of these.
    pub(crate) top_level_cps: HashSet<(String, String)>,
    /// The local `$PKGDIR` binary index, built once for the whole walk.
    pub(crate) local_binpkg: std::sync::Arc<BinaryIndex>,
    /// Portage's `settings.categories`, shared with every other walk of the
    /// run when the request carries one (never re-read per lookup): every
    /// repo ebuild lookup below goes through [`ResolveCtx::repo_candidates`],
    /// which yields nothing outside it.
    pub(crate) categories: std::rc::Rc<Categories>,
    /// The config root the [`ResolveCtx::categories`] user file and the
    /// unlisted-category `!!!` line's path render from.
    pub(crate) config_root: PathBuf,
    /// Tree-mode blocker verdicts already computed this walk.
    pub(crate) tree_sim_memo: std::rc::Rc<TreeSimMemo>,
    /// Binary-candidate answers shared by the passes of this walk.
    pub(crate) pool_memo: std::rc::Rc<crate::resolve::pool_memo::PoolMemo>,
    /// `installed_dep_string`'s `Effective` layer, keyed `(category,
    /// package, version, key)`: Portage applies the overlay once per
    /// installed instance and keeps it for every pass
    /// (FakeVartree `dynamic_deps_applied`); every reader derives the
    /// layer from `dynamic_deps`, which is fixed for one ctx, so one map
    /// serves all passes. VDB reads are frozen for the walk and repo
    /// metadata never changes mid-walk, so nothing here can go stale.
    /// Set once a pass of this walk holds a slot conflict while backtracking is
    /// allowed (`GraphResult::slot_conflict_backtracking`).
    pub(crate) slot_conflict_seen: std::cell::Cell<bool>,
    pub(crate) installed_meta_memo: std::cell::RefCell<crate::MetaMemo>,
    /// `--cycle-break=y`: build a package twice, first with reduced USE,
    /// to break a circular dependency. Off by default.
    pub(crate) cycle_break: bool,
    pub(crate) cycle_break_explicit: bool,
    /// Whether the ten-package cycle-break refusal was already printed
    /// (once per run across backtracking passes).
    pub(crate) cycle_break_limit_shown: std::cell::Cell<bool>,
    /// USE changes autounmask applied to break a cycle, kept across
    /// backtracking passes so the final display can suggest `--cycle-break=y`.
    pub(crate) cycle_break_autounmask_hints:
        std::cell::RefCell<BTreeMap<String, Vec<(String, bool)>>>,
}

impl<'a> ResolveCtx<'a> {
    /// The dynamic-deps view the update probes read an installed parent through.
    // Portage: FakeVartree.py, _apply_dynamic_deps
    pub(crate) fn effective_deps(&self) -> EffectiveDeps<'_> {
        EffectiveDeps {
            gate: self.gate(),
            dynamic_deps: self.dynamic_deps,
            ignore_built_slot_operator_deps: self.ignore_built_slot_operator_deps,
        }
    }

    /// The installed parents that veto a forced child update. Portage holds
    /// every installed parent its `_complete_graph` pulled in; a plain pass
    /// (no complete seeds) stands in with the blocker-retry closure.
    // Portage: depgraph.py, _slot_operator_check_reverse_dependencies
    pub(crate) fn force_scan_reachable(&self, entries: &[GraphEntry]) -> HashSet<(String, String)> {
        if self.slot_op_reachable.is_empty() {
            self.blocker_retry_closure.clone()
        } else {
            self.live_slot_op_reachable(entries)
        }
    }

    /// The consumers the slot-operator scans may rebuild. An unlimited `--deep`
    /// walk of a set target (`@world`) reaches every installed dependency
    /// itself, so only what the pass walked counts (Portage probes the graph,
    /// never an installed closure the new versions no longer pull in). Every
    /// other run (an atom target, which completes the graph from the world, or
    /// a set target without an unlimited `--deep`) counts the installed closure.
    // Portage: depgraph.py, _slot_operator_trigger_reinstalls
    pub(crate) fn scan_reachable(&self, entries: &[GraphEntry]) -> HashSet<(String, String)> {
        let deep = if self.set_args.is_empty() {
            Deep::NotRequested
        } else {
            self.deep
        };
        scan_scope(deep, &self.live_slot_op_reachable(entries), entries)
    }

    /// The installed consumers the required sets reach only through a package
    /// this pass replaces. A pass outside complete mode reads the closure the
    /// blocker classification uses, so a first walk does not rebuild them either.
    pub(crate) fn dropped_slot_op_consumers(
        &self,
        entries: &[GraphEntry],
    ) -> HashSet<(String, String)> {
        // The other root's rows replace nothing here.
        let entries = &*entries_of_root(self, entries, false);
        if !self.slot_op_reachable.is_empty() {
            let live = self.live_slot_op_reachable(entries);
            return self.slot_op_reachable.difference(&live).cloned().collect();
        }
        if self.config.blocker_retry_seed_atoms.is_empty() {
            return HashSet::new();
        }
        let replaced: HashSet<(String, String)> = entries
            .iter()
            .filter(|e| crate::resolve::merge_bound::merge_bound_cpv(e).is_some())
            .map(|e| (e.category.clone(), e.package.clone()))
            .collect();
        let mut seeds = self.config.blocker_retry_seed_atoms.clone();
        seeds.extend(self.atoms.iter().cloned());
        seeds.extend(crate::resolve::feedback::merge_bound_dep_atoms(entries));
        seeds.sort();
        seeds.dedup();
        let live =
            self.installed_graph
                .reachable_without(&seeds, &self.config.system_packages, &replaced);
        self.blocker_retry_closure
            .difference(&live)
            .cloned()
            .collect()
    }

    /// `slot_op_reachable` as this pass leaves it: the installed closure of the
    /// required sets, not running through a package the pass replaces. A
    /// consumer only a replaced version needed (its new version drops the
    /// dependency) is no graph node, so no slot-operator scan may rebuild it.
    /// Empty when the run is not in complete mode, like `slot_op_reachable`.
    // Portage: depgraph.py, _complete_graph (only graph nodes pull their deps in)
    pub(crate) fn live_slot_op_reachable(
        &self,
        entries: &[GraphEntry],
    ) -> HashSet<(String, String)> {
        if self.slot_op_reachable.is_empty() {
            return HashSet::new();
        }
        super::feedback::live_reachable_consumers(self, entries)
    }

    /// The target root, and the running root when it is another one.
    pub(crate) fn roots(&self) -> Vec<&'a Path> {
        std::iter::once(self.root)
            .chain(self.cross_root())
            .collect()
    }

    /// The running root this walk resolves build-time groups against, if it
    /// differs from the target root.
    pub(crate) fn cross_root(&self) -> Option<&'a Path> {
        self.root_deps_running_root
            .filter(|r| r.as_os_str() != self.root.as_os_str())
    }

    /// The root a graph node is merged into (Portage's `Package.root_config`).
    pub(crate) fn node_root(&self, targets_running_root: bool) -> &'a Path {
        self.cross_root()
            .filter(|_| targets_running_root)
            .unwrap_or(self.root)
    }

    /// Whether Portage is in complete mode on a pass with these `entries`: the
    /// explicit `--complete-graph`, or its auto-detection (a version, slot or USE
    /// change of an installed package, honoring the `--complete-graph-if-new-*` switches).
    // Portage: depgraph.py, _complete_graph (D:8635-8691)
    pub(crate) fn portage_complete(&self, entries: &[GraphEntry]) -> bool {
        !self.nodeps
            && (self.complete
                || complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
                    entries,
                    if_new_use: self.complete_if_new_use,
                    if_new_ver: self.complete_if_new_ver,
                    if_new_slot: self.rebuild_if_new_slot,
                    root: self.root,
                    config: self.config,
                    gate: self.gate(),
                }))
    }

    /// This walk's [`CategoryGate`]: the shared allow-list, the config root
    /// its `!!!` line renders from, and the run-shared once-per-cp record.
    pub(crate) fn gate(&self) -> CategoryGate<'_> {
        CategoryGate::new(&self.repos, &self.categories, &self.config_root)
    }

    /// The repo ebuilds for `category/package`, gated on the walk's
    /// allow-list (see [`CategoryGate::repo_candidates`]).
    /// Portage: portdbapi.cp_list, porttree.py:1156,1216-1225.
    pub(crate) fn repo_candidates(
        &self,
        category: &str,
        package: &str,
    ) -> Result<std::sync::Arc<Vec<Candidate>>, Error> {
        self.gate().repo_candidates(category, package)
    }

    /// The visible ebuilds of `category/package` and, as the options allow,
    /// its visible binary packages this run would use.
    pub(crate) fn usable_candidates(
        &self,
        category: &str,
        package: &str,
        config: &portage_profile::Config,
    ) -> Vec<Candidate> {
        let mut ebuilds: Vec<Candidate> = Vec::new();
        if !self.usepkgonly
            && let Ok(listed) = self.repo_candidates(category, package)
        {
            ebuilds.extend(listed.iter().cloned());
        }
        let mut binaries: Vec<Candidate> = Vec::new();
        if self.usepkg || self.usepkgonly || self.getbinpkg {
            binaries = list_binary_candidates(&self.local_binpkg, category, package);
        }
        if self.getbinpkg {
            binaries.extend(list_remote_binary_candidates(
                &config.binrepos,
                self.root,
                &self.local_binpkg,
                category,
                package,
            ));
        }
        let gate = BinaryGate::of_ctx(self, &ebuilds);
        binaries.retain(|b| {
            gate.rejection(b, (category, package), config, &[])
                .is_none()
        });
        ebuilds.extend(binaries);
        ebuilds.retain(|c| is_visible(c, category, package, config));
        ebuilds
    }

    pub(crate) fn new(req: &'a ResolveRequest) -> Result<Self, Error> {
        let _span = portage_util::profile::span("ResolveCtx::new");
        // Complete mode forces a deep walk only for `--changed-deps-report`;
        // forcing it always made large upgrades take minutes for a merge
        // list identical to the non-deep result.
        let deep = if req.empty
            || (req.complete && req.deep == Deep::NotRequested && req.changed_deps_report)
        {
            Deep::Unlimited
        } else {
            req.deep
        };
        // Requested atoms seed the required-set walk too; an empty seed set
        // still means "not complete mode".
        // One index and one set of parsed `*DEPEND` edges serve all three walks.
        let installed_graph = InstalledReachability::for_run(&req.root, req.with_bdeps);
        let mut slot_op_seeds = req.config.complete_seed_atoms.clone();
        slot_op_seeds.extend(req.atoms.iter().cloned());
        slot_op_seeds.sort();
        slot_op_seeds.dedup();
        let slot_op_reachable: HashSet<(String, String)> =
            if req.config.complete_seed_atoms.is_empty() {
                HashSet::new()
            } else {
                installed_graph.reachable(&slot_op_seeds, &[])
            };
        // Without the requested atoms, so the reverse scan can tell a
        // world-reached consumer from a merely requested one.
        let world_reachable: HashSet<(String, String)> =
            if req.config.complete_seed_atoms.is_empty() {
                HashSet::new()
            } else {
                installed_graph.reachable(&req.config.complete_seed_atoms, &[])
            };
        // Portage's complete walk starts from the required sets on every pass;
        // the missed-update parents outside the graph need that closure even when
        // this pass is not the complete one.
        let report_reachable: HashSet<(String, String)> =
            if req.config.complete_seed_atoms.is_empty() {
                if req.config.blocker_retry_seed_atoms.is_empty() {
                    HashSet::new()
                } else {
                    installed_graph.reachable(&req.config.blocker_retry_seed_atoms, &[])
                }
            } else {
                world_reachable.clone()
            };
        // The blocker classification reads this closure on every pass.
        let blocker_retry_closure: HashSet<(String, String)> = {
            let mut seeds = req.config.blocker_retry_seed_atoms.clone();
            seeds.extend(req.atoms.iter().cloned());
            seeds.sort();
            seeds.dedup();
            let system = req.config.system_packages.clone();
            installed_graph.reachable(&seeds, &system)
        };
        // The category allow-list, resolved once from the discovered repos
        // (Portage builds `settings.categories` once per config): every
        // repo ebuild lookup in the walk gates on it. A request carrying
        // the run-shared set reuses it (and its warning record) instead.
        let repos = find_repos(&req.config_root)?;
        let categories = req
            .categories
            .clone()
            .unwrap_or_else(|| std::rc::Rc::new(Categories::load(&repos, &req.config_root)));
        Ok(ResolveCtx {
            root: &req.root,
            atoms: &req.atoms,
            config: &req.config,
            newuse: req.newuse,
            changed_use: req.changed_use,
            nodeps: req.nodeps,
            fetchonly: req.fetchonly,
            fetch_all_uri: req.fetch_all_uri,
            onlydeps: req.onlydeps,
            onlydeps_with_rdeps: req.onlydeps_with_rdeps,
            onlydeps_with_ideps: req.onlydeps_with_ideps,
            update: req.update,
            deep,
            excluded: &req.excluded,
            with_bdeps: req.with_bdeps,
            changed_deps: req.changed_deps,
            changed_slot: req.changed_slot,
            with_test_deps: req.with_test_deps,
            changed_deps_report: req.changed_deps_report,
            verbose: req.verbose,
            selective: req.selective,
            autounmask_backtrack_enabled: req.config.autounmask_backtrack,
            usepkg: req.usepkg,
            usepkgonly: req.usepkgonly,
            binpkg_respect_use: req.binpkg_respect_use,
            binpkg_respect_user_patches: req.binpkg_respect_user_patches,
            binpkg_respect_user_patches_explicit: req.binpkg_respect_user_patches_explicit,
            usepkg_exclude: &req.usepkg_exclude,
            usepkg_include: &req.usepkg_include,
            buildpkg_proactive: req.buildpkg_proactive.as_ref(),
            rebuilt_binaries: req.rebuilt_binaries,
            rebuilt_binaries_timestamp: req.rebuilt_binaries_timestamp,
            newrepo: req.newrepo,
            buildpkgonly: req.buildpkgonly,
            root_deps_running_root: req.root_deps_running_root.as_deref(),
            distdir: &req.distdir,
            empty: req.empty,
            getbinpkg: req.getbinpkg,
            ignore_built_slot_operator_deps: req.ignore_built_slot_operator_deps,
            backtrack_max: req.backtrack_max,
            reinstall_atoms: &req.reinstall_atoms,
            rebuild_if_new_slot: req.rebuild_if_new_slot,
            complete_if_new_use: req.complete_if_new_use,
            complete_if_new_ver: req.complete_if_new_ver,
            rebuild_if_unbuilt: req.rebuild_if_unbuilt,
            rebuild_if_new_rev: req.rebuild_if_new_rev,
            rebuild_if_new_ver: req.rebuild_if_new_ver,
            rebuild_exclude: &req.rebuild_exclude,
            rebuild_ignore: &req.rebuild_ignore,
            dynamic_deps: req.dynamic_deps,
            implicit_system_deps: req.implicit_system_deps,
            complete: req.complete,
            set_args: req.set_args.clone(),
            repos,
            categories,
            config_root: req.config_root.clone(),
            slot_op_reachable,
            slot_op_seeds,
            installed_graph,
            running_installed_graph: std::cell::OnceCell::new(),
            progress: req.progress.clone(),
            world_reachable,
            report_reachable,
            blocker_retry_closure,
            complete_locked_merges: req
                .config
                .complete_locked_merges
                .iter()
                .filter_map(|s| {
                    s.split_once('/')
                        .map(|(c, p)| (c.to_string(), p.to_string()))
                })
                .collect(),
            complete_reuse: req.complete_reuse.clone(),
            top_level: TopLevel {
                atoms: req.atoms.iter().map(|s| s.as_str()).collect(),
                sets: &req.argument_sets,
            },
            top_level_cps: req
                .atoms
                .iter()
                .filter_map(|a| parse_dep_atom(a, "ctx"))
                .map(|a| (a.category, a.package))
                .collect(),
            local_binpkg: build_local_binpkg_index(&req.config),
            tree_sim_memo: req.tree_sim_memo.clone().unwrap_or_default(),
            pool_memo: std::rc::Rc::default(),
            slot_conflict_seen: std::cell::Cell::new(false),
            installed_meta_memo: std::cell::RefCell::default(),
            cycle_break: req.cycle_break,
            cycle_break_explicit: req.cycle_break_explicit,
            cycle_break_limit_shown: std::cell::Cell::new(false),
            cycle_break_autounmask_hints: std::cell::RefCell::new(BTreeMap::new()),
        })
    }
}

/// [`ResolveCtx::scan_reachable`]'s rule: under `--deep` the walked consumers
/// (narrowed by the installed closure when one is known), else the closure.
pub(crate) fn scan_scope(
    deep: Deep,
    closure: &HashSet<(String, String)>,
    entries: &[GraphEntry],
) -> HashSet<(String, String)> {
    if deep != Deep::Unlimited {
        return closure.clone();
    }
    entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .filter(|cp| closure.is_empty() || closure.contains(cp))
        .collect()
}
