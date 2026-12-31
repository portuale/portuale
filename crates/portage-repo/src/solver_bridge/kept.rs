//! Installed keep and rebuild sets (KeptInstalled) and post-solve USE-dep parent reinstalls.

use crate::solver_bridge::*;

/// Installed cpvs the bridge describes to the engine, computed before the provider
/// exists (deps are converted inside `new_for_targets`, provider/mod.rs:443-560).
#[derive(Clone)]
pub(crate) struct KeptInstalled {
    /// Every installed `category/package-version`.
    pub(crate) installed: HashSet<String>,
    /// Installed cpvs registered `InstalledPolicy::Rebuild`, rendered `R`.
    pub(crate) rebuild: HashSet<String>,
    /// Installed cpvs the engine must not keep: no visible same-slot version
    /// is `>=` the installed one, so Portage re-selects the best visible
    /// version (`UD`) instead of keeping the installed instance.
    pub(crate) downgrade: HashSet<String>,
    /// Changed USE flags per rebuilt cpv (`--newuse`/`--changed-use` drift),
    /// carried into the `R` row's `Reinstall.changed_flags`.
    pub(crate) use_drift: HashMap<String, Vec<String>>,
    /// Why a cpv is rebuilt for `--changed-deps`, `--changed-slot` or
    /// `--newrepo`.
    pub(crate) tree_drift: HashMap<String, TreeDrift>,
    /// `--autounmask-use` flips a rebuilt cpv is planned with (`(flag, enabled)`):
    /// Portage shows the package with the flipped USE and expands its deps
    /// with it, while the change itself stays a suggestion.
    pub(crate) autounmask_use: HashMap<String, Vec<(String, bool)>>,
    /// Deep expansion requested (`--deep` or `--emptytree`): no leaf rule.
    pub(crate) deep: bool,
    /// An installed version without a usable ebuild may stay: the run walks
    /// installed packages, or the user did not ask to merge again.
    pub(crate) offers_installed_only: bool,
    /// `--deep=N` expansion allowlist: installed cpvs whose min dep depth
    /// from the top atoms is `< N` (Portage `_too_deep`). `None` for
    /// unlimited deep/emptytree (every installed cpv expands) and without
    /// deep (none does); see [`deep_bounded_depths`].
    pub(crate) deep_allowed: Option<HashSet<String>>,
    /// Under `--update --deep=N`, the cps within the update reach (min dep
    /// depth `<= N`): installed packages beyond it keep their version.
    pub(crate) update_allowed: Option<HashSet<String>>,
    /// Build-time deps are traversed (`--with-bdeps`, on unless `--usepkg`
    /// or `--with-bdeps=n`): gates the kept-buildtime fold below.
    pub(crate) with_bdeps: bool,
}

/// How an installed package differs from the ebuild of its version, for the
/// options that ask for a rebuild then.
#[derive(Clone, Copy, Default)]
pub(crate) struct TreeDrift {
    pub(crate) deps: bool,
    pub(crate) slot: bool,
    pub(crate) repo: bool,
}

/// The installed packages the run reaches (named, or walked by `--deep`) that
/// `--changed-deps`, `--changed-slot` or `--newrepo` asks to rebuild. `walked`
/// holds the cps within `--deep=N`; `pinned` the cpvs the holder pass named.
// Portage: depgraph.py, _changed_deps, _changed_slot, _equiv_ebuild
fn tree_drift_rebuilds(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    walked: &HashSet<String>,
    pinned: &[&str],
) -> HashMap<String, TreeDrift> {
    let mut found = HashMap::new();
    if req.empty || !(req.changed_deps || req.changed_slot || req.newrepo) {
        return found;
    }
    let named: Vec<_> = req
        .atoms
        .iter()
        .filter(|a| !a.strip_prefix('=').is_some_and(|c| pinned.contains(&c)))
        .filter_map(|a| portage_solver::Dep::parse(a).ok())
        .filter(|d| d.blocker.is_none())
        .collect();
    for inst in installed {
        let cp = format!("{}/{}", inst.category, inst.package);
        let reached = matches!(req.deep, Deep::Unlimited)
            || walked.contains(&cp)
            || named.iter().any(|d| {
                d.cpn.to_string() == cp && target_slot(d).is_none_or(|slot| slot == inst.slot)
            });
        if !reached {
            continue;
        }
        let (category, package) = (&inst.category, &inst.package);
        let Some(source_repo) = rebuild_source_repo(req, lazy, inst) else {
            continue;
        };
        let drift = TreeDrift {
            deps: req.changed_deps
                && crate::deps_changed(crate::DepsChangedArgs {
                    root: &req.root,
                    category,
                    package,
                    version: &inst.version,
                    with_bdeps: req.with_bdeps,
                    gate: lazy.gate(),
                }),
            slot: req.changed_slot
                && crate::slot_changed(lazy.gate(), &req.root, category, package, &inst.version),
            repo: req.newrepo
                && crate::new_repo_changed(
                    &req.root,
                    category,
                    package,
                    &inst.version,
                    &source_repo,
                ),
        };
        if drift.deps || drift.slot || drift.repo {
            found.insert(inst.cpv(), drift);
        }
    }
    found
}

/// The repository an installed version would be rebuilt from, `None` when there
/// is nothing to rebuild it from: a visible ebuild of that version, or under
/// `--usepkgonly` a usable binary of it.
fn rebuild_source_repo(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    inst: &super::InstalledPackage,
) -> Option<String> {
    let (category, package) = (&inst.category, &inst.package);
    if req.usepkgonly {
        let record = lazy.record(&format!("{category}/{package}"), &inst.version)?;
        return record.binary.is_some().then_some(record.repo_name);
    }
    lazy.gate()
        .repo_candidates(category, package)
        .ok()?
        .iter()
        .filter(|c| c.version == inst.version)
        .filter(|c| crate::visibility::is_visible(c, category, package, &req.config))
        .max_by_key(|c| c.repo_priority)
        .map(|c| c.repo_name.clone())
}

/// The installed cpvs that are the best accepted version of a root target,
/// after the slot choice of [`root_target_slots`].
pub(crate) fn installed_root_targets(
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
            for record in loaded.iter() {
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
    pub(crate) fn deep_expands(&self, cpv: &str) -> bool {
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
    pub(crate) fn expands(&self, cpv: &str) -> bool {
        if !self.installed.contains(cpv) || self.rebuild.contains(cpv) {
            return true;
        }
        self.deep_expands(cpv)
    }
}

impl KeptInstalled {
    /// [`Self::of_pinned`] with no pins.
    #[cfg(test)]
    pub(crate) fn of(
        req: &ResolveRequest,
        lazy: &LazyRepo,
        installed: &[super::InstalledPackage],
    ) -> Self {
        Self::of_pinned(req, lazy, installed, &[])
    }

    /// The kept/rebuild set for one request: every installed cpv when `empty`;
    /// else the installed cpv that is the best accepted version of a root target
    /// (after S1's slot choice) when the resolve is not selective. A kept named
    /// argument under `-pvu` is a leaf too: Portage sends the deps of an installed
    /// node selected at depth 0 without deep to `_ignored_deps`.
    // Portage: depgraph.py:3815-3824 (`_ignored_deps`), :7359-7375 (`_too_deep`)
    /// Atoms of the request that only pin the installed versions `pinned` rebuild
    /// nothing by themselves.
    pub(crate) fn of_pinned(
        req: &ResolveRequest,
        lazy: &LazyRepo,
        installed: &[super::InstalledPackage],
        pinned: &[&str],
    ) -> Self {
        let mut all = HashSet::new();
        for inst in installed {
            all.insert(inst.cpv());
        }
        let deep = !matches!(req.deep, Deep::NotRequested) || req.empty;
        let mut rebuild = HashSet::new();
        if req.empty {
            rebuild.extend(all.iter().cloned());
        } else if !(req.selective && !req.empty) {
            let targets = installed_root_targets(req, lazy, installed, &all);
            rebuild.extend(
                targets
                    .into_iter()
                    .filter(|cpv| !pinned.contains(&cpv.as_str())),
            );
        }
        // #34 S4: USE-drift `Rebuild`. Under `--newuse`/`--changed-use` an
        // installed cpv whose effective USE drifted from the vdb rebuilds
        // (Portage's `R` with the changed flags), so it joins `rebuild`
        // before the provider is built. The adapter re-lists the repo
        // candidate for that cpv (`LoadedVersion` drops it); an installed
        // version gone from the repo has no candidate to compare, so it
        // stays out.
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
        // `--rebuilt-binaries` (also auto under `--usepkgonly` + `--deep` +
        // `--update`): a selected binary build newer than the installed one
        // replaces it.
        if req.rebuilt_binaries && !req.empty && (req.usepkg || req.usepkgonly) {
            let index = build_local_binpkg_index(&req.config);
            for inst in installed {
                let cpv = inst.cpv();
                if rebuild.contains(&cpv) {
                    continue;
                }
                let cp = format!("{}/{}", inst.category, inst.package);
                if index
                    .instance(
                        &inst.category,
                        &inst.package,
                        &inst.version,
                        BinaryBuild::default(),
                    )
                    .is_none()
                {
                    continue;
                }
                let Some(record) = lazy.record(&cp, &inst.version) else {
                    continue;
                };
                let Some(time) = record.binary.as_ref().and_then(|b| b.build_time) else {
                    continue;
                };
                if crate::rebuilt_binary_changed(crate::RebuiltBinaryChangedArgs {
                    root: &req.root,
                    binary_build_time: Some(time),
                    category: &inst.category,
                    package: &inst.package,
                    version: &inst.version,
                    rebuilt_binaries_timestamp: req.rebuilt_binaries_timestamp,
                }) {
                    rebuild.insert(cpv);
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
                        .is_some_and(|depth| crate::child_depth(&inst.category, *depth) <= *n)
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
        let tree_drift = tree_drift_rebuilds(req, lazy, installed, &bounded_reached, pinned);
        rebuild.extend(tree_drift.keys().cloned());
        // #34 S5 G1: hoisted so the G2 pass below can skip children Portage
        // re-selects away from (their version changes; a USE atom against
        // the installed version no longer applies).
        let downgrade = Self::downgrade_set(req, lazy, installed, deep, &bounded_reached);
        let update_allowed = (req.update && !req.empty && matches!(req.deep, Deep::Bounded(_)))
            .then_some(bounded_reached);
        Self {
            installed: all,
            rebuild,
            use_drift,
            tree_drift,
            autounmask_use: HashMap::new(),
            deep,
            offers_installed_only: deep || (req.selective && !req.empty),
            deep_allowed,
            update_allowed,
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
    pub(crate) fn apply_parent_use_reinstalls(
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
    pub(crate) fn downgrade_set(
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
            for record in loaded.iter() {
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
pub(crate) struct SolvedPlan {
    pub(crate) members: HashSet<(String, String)>,
    pub(crate) taken: HashSet<(String, String)>,
}

/// Invert one [`resolve_pubgrub`] round's `parents` map
/// (`child cpv -> [(requiring category, package)]`) into the
/// `(parent cp, child cp)` edge set [`SolvedPlan::taken`] records.
pub(crate) fn solution_taken_edges(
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

pub(crate) fn parent_use_reinstalls(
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
    let wanted = collect_parent_use_wanted(lazy, kept, plan, &by_cp);
    let out = collect_parent_use_out(req, lazy, kept, &by_cp, &wanted);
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

/// USE-dep atoms grouped by target cp: dep, parent USE, and flippable flag.
type WantedUseDeps = HashMap<String, Vec<(portage_solver::Dep, HashSet<String>, bool)>>;

/// Arguments for walking one dependency entry list.
struct PushParentUseEntriesArgs<'a> {
    wanted: &'a mut WantedUseDeps,
    plan: &'a SolvedPlan,
    entries: &'a [portage_solver::DepEntry],
    parent_use: &'a HashSet<String>,
    parent_cp: &'a str,
    flippable: bool,
}

/// Push one dependency entry tree's USE-dep atoms into the wanted map.
fn push_parent_use_entries(args: PushParentUseEntriesArgs<'_>) {
    let PushParentUseEntriesArgs {
        wanted,
        plan,
        entries,
        parent_use,
        parent_cp,
        flippable,
    } = args;
    let mut stack: Vec<(&portage_solver::DepEntry, bool)> =
        entries.iter().map(|entry| (entry, false)).collect();
    while let Some((entry, in_choice)) = stack.pop() {
        match entry {
            portage_solver::DepEntry::Atom(dep) => {
                if dep.blocker.is_none() && dep.use_deps.as_ref().is_some_and(|uds| !uds.is_empty())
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
}

/// Collect USE-dep atoms from the solved plan's expanded members.
fn collect_parent_use_wanted(
    lazy: &LazyRepo,
    kept: &KeptInstalled,
    plan: &SolvedPlan,
    by_cp: &HashMap<String, Vec<&super::InstalledPackage>>,
) -> WantedUseDeps {
    // USE-dep atoms grouped by target cp, with the requiring parent's
    // effective USE (for the `?`/`=` kinds, which read the parent's flags).
    // `flippable`: the atom is a plain edge of a built parent (new or rebuilt),
    // not one alternative of a choice group and not a kept install's dep; the
    // walk leaves those unsatisfied, so no flip is planned for them.
    let mut wanted: HashMap<String, Vec<(portage_solver::Dep, HashSet<String>, bool)>> =
        HashMap::new();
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
                                None => std::rc::Rc::new(vdb_use.clone()),
                            }
                        }
                    }
                } else {
                    std::rc::Rc::new(vdb_use)
                };
                for classes in &parsed {
                    push_parent_use_entries(PushParentUseEntriesArgs {
                        wanted: &mut wanted,
                        plan,
                        entries: classes,
                        parent_use: &parent_use,
                        parent_cp: &format!("{}/{}", inst.category, inst.package),
                        flippable: is_rebuild,
                    });
                }
            } else if let Some(record) = repo_record {
                let parent_use = lazy.use_of(record);
                for classes in &record.deps {
                    push_parent_use_entries(PushParentUseEntriesArgs {
                        wanted: &mut wanted,
                        plan,
                        entries: classes,
                        parent_use: &parent_use,
                        parent_cp: &format!("{}/{}", inst.category, inst.package),
                        flippable: is_rebuild,
                    });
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
            push_parent_use_entries(PushParentUseEntriesArgs {
                wanted: &mut wanted,
                plan,
                entries: classes,
                parent_use: &parent_use,
                parent_cp: cp,
                flippable: true,
            });
        }
    }
    wanted
}

/// Check wanted USE-dep atoms against installed children and collect reinstalls.
fn collect_parent_use_out(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    kept: &KeptInstalled,
    by_cp: &HashMap<String, Vec<&super::InstalledPackage>>,
    wanted: &WantedUseDeps,
) -> HashMap<String, (Vec<String>, UseFlips)> {
    // One load per target cp; union the changed flags across parents.
    let mut out: HashMap<String, (Vec<String>, UseFlips)> = HashMap::new();
    for (cp, atoms) in wanted {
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
                let mut effective = lazy.use_of(record).as_ref().clone();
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
    out
}

/// `uds` with the parent-relative forms (`flag?`, `flag=`, ...) evaluated
/// against `parent_use`, as plain `flag` / `-flag` requirements: the shape
/// `suggested_use_flip` consults. A form that asks nothing is dropped.
pub(crate) fn evaluated_plain_use_deps(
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
pub(crate) fn use_deps_satisfied(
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
pub(crate) fn changed_use_dep_flags(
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
