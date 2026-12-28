//! PubGrub engine boundary: PubGrubResolver, the BridgeRepo package repository, targets and trace helpers.

use crate::solver_bridge::*;

// --- PubGrub backend -------------------------------------------------------

/// Whether the pubgrub-bridge trace is active (`PORTUALE_PG_TRACE=1`).
pub(crate) fn pg_trace_enabled() -> bool {
    std::env::var("PORTUALE_PG_TRACE").is_ok_and(|value| value == "1")
}

/// Write one trace `line`; no-op unless [`pg_trace_enabled`].
pub(crate) fn pg_trace(out: &mut dyn Write, line: fmt::Arguments) {
    if pg_trace_enabled() {
        let _ = writeln!(out, "{line}");
    }
}

/// One `pg-installed` line for an installed package.
pub(crate) fn pg_installed_line(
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
        // `--rebuild-if-*` needs the backtrack loop's restart with the parent
        // seeded; the engine solves one pass, so hand those runs to the walk.
        if req.rebuild_if_unbuilt || req.rebuild_if_new_rev || req.rebuild_if_new_ver {
            return super::backtracking_resolve(req);
        }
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
pub(crate) fn reports_failure(result: &GraphResult) -> bool {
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
pub(crate) struct BridgeRepo {
    pub(crate) lazy: LazyRepo,
    pub(crate) kept: KeptInstalled,
    /// Installed cpvs for the G3 self-cycle rule (an alternative an installed
    /// instance satisfies is kept). Pubgrub only: the backtracking walk
    /// never sees this.
    pub(crate) installed: Vec<super::InstalledPackage>,
    /// #34 S5 G5/G6: the current `||` reorder/drop pass. Pubgrub only, for
    /// the same reason as `installed`.
    pub(crate) or_overrides: OrChoiceOverrides,
    /// The run's progress counters, when `PORTUALE_EVENT_FD` named a sink.
    /// Only bumped here, never read: the engine cannot see them.
    pub(crate) progress: Option<std::sync::Arc<portage_util::ProgressCounters>>,
}

impl BridgeRepo {
    /// The flags the engine evaluates the conditional dependencies of
    /// `cp-version` with.
    fn use_for(&self, cp: &str, version: &str) -> HashSet<String> {
        let cpv = format!("{cp}-{version}");
        // An installed package that stays keeps the flags it was built with.
        // One that is rebuilt, or lies past `--deep=N`, takes the configured.
        // Portage: depgraph.py, _pkg_use_enabled
        let (source, use_set) = match cp.split_once('/') {
            Some((category, package))
                if self.kept.deep_expands(&cpv)
                    && self.kept.installed.contains(&cpv)
                    && !self.kept.rebuild.contains(&cpv) =>
            {
                let built = installed_pkg_iuse_and_use(&self.lazy.root, category, package, version);
                ("vdb", built.1)
            }
            _ => {
                let Some(record) = self.lazy.record(cp, version) else {
                    return HashSet::new();
                };
                let mut use_set = self.lazy.use_of(&record);
                if let Some(flips) = self.kept.autounmask_use.get(&cpv) {
                    apply_use_flips(&mut use_set, flips);
                }
                ("config", use_set)
            }
        };
        if pg_trace_enabled() {
            let mut flags: Vec<&str> = use_set.iter().map(String::as_str).collect();
            flags.sort();
            pg_trace(
                &mut std::io::stderr(),
                format_args!("pg-use {cpv} source={source} {}", flags.join(" ")),
            );
        }
        use_set
    }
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
        for record in versions.iter() {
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
                let binary_optional;
                let classes: &[Vec<portage_solver::DepEntry>; 5] = if record.binary.is_some() {
                    binary_optional =
                        without_unsatisfied_binary_build_deps(&self.lazy, &self.installed, classes);
                    &binary_optional
                } else {
                    classes
                };
                let use_set = self.use_for(&cp, &record.version);
                let dnf = apply_overlap_dnf(classes, &use_set);
                let stripped = join_same_package_atoms(
                    &self.lazy,
                    &self.installed,
                    without_absent_alternatives(
                        &self.lazy,
                        &self.installed,
                        &without_replaced_build_self_deps(
                            &cp,
                            &record.slot,
                            &self.installed,
                            &without_self_alternatives_for(
                                SelfAltView {
                                    lazy: &self.lazy,
                                    cp: &cp,
                                    version: &record.version,
                                    slot: &record.slot,
                                    installed: &self.installed,
                                },
                                &dnf,
                            ),
                        ),
                    ),
                );
                let active = without_switched_off_arms(&stripped, &use_set);
                let ranked = rank_or_alternatives(&self.lazy, &cp, &active, &use_set);
                let ordered =
                    apply_or_overrides_to_classes(&ranked, &record.cpv(), &self.or_overrides);
                let absent = |other: &str| unavailable_cp(&self.lazy, &self.installed, other);
                if ordered
                    .iter()
                    .any(|class| needs_absent_cp(class, &use_set, &absent))
                {
                    continue;
                }
                ordered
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
        if self.kept.offers_installed_only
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
                        let use_set = self.use_for(&cp, &version);
                        let dnf = apply_overlap_dnf(source, &use_set);
                        let ordered = apply_or_overrides_to_classes(
                            &join_same_package_atoms(
                                &self.lazy,
                                &self.installed,
                                without_absent_alternatives(
                                    &self.lazy,
                                    &self.installed,
                                    &without_replaced_build_self_deps(
                                        &cp,
                                        &record.slot,
                                        &self.installed,
                                        &without_self_alternatives_for(
                                            SelfAltView {
                                                lazy: &self.lazy,
                                                cp: &cp,
                                                version: &version,
                                                slot: &record.slot,
                                                installed: &self.installed,
                                            },
                                            &dnf,
                                        ),
                                    ),
                                ),
                            ),
                            &record.cpv(),
                            &self.or_overrides,
                        );
                        without_switched_off_arms(&ordered, &use_set)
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
        let mut use_config = portage_atom_pubgrub::UseConfig::new();
        for flag in self.use_for(&format!("{}", cpv.cpn), &format!("{}", cpv.version)) {
            use_config.enable(interned(&flag));
        }
        use_config
    }
}

/// The pubgrub provider over [`KeptInstalled`]: installed cpvs in
/// `kept.rebuild` register `InstalledPolicy::Rebuild` instead of `Favor` -- without
/// it the `R` row shows but the reinstalled package's DEPEND/BDEPEND never expand.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pubgrub_provider(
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
        let beyond_update = kept.update_allowed.as_ref().is_some_and(|allowed| {
            !allowed.contains(&format!("{}/{}", inst.category, inst.package))
        });
        let policy = if kept.rebuild.contains(&inst.cpv()) {
            InstalledPolicy::Rebuild
        } else if beyond_update {
            InstalledPolicy::Lock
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
pub(crate) fn pubgrub_targets(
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
    let engine_atoms = if req.onlydeps {
        onlydeps_target_atoms(req, lazy, installed)?
    } else {
        req.atoms.clone()
    };
    for atom in &engine_atoms {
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
pub(crate) type SolvedRound = (
    Vec<(String, String)>,
    HashMap<String, Vec<(String, String)>>,
);

/// Bound on the `||` reorder/drop passes of one [`resolve_pubgrub`] run
/// (the G2 parent-USE growth stays monotonic and unbounded, as before):
/// real plans converge in one or two passes; past this the loop falls
/// back to the previous plan instead of oscillating.
pub(crate) const OR_FIXPOINT_MAX_PASSES: usize = 8;

/// Absolute bound on the combined solve loop below (G2 growth plus `||`
/// passes); a pathological flap falls back to the previous plan rather
/// than solving forever.
pub(crate) const PUBGRUB_FIXPOINT_MAX_ROUNDS: usize = 32;
