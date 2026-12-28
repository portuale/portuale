//! Mapping solved picks into GraphResult entries, with USE columns, blockers, fetch metadata and rebuild notices.

use crate::solver_bridge::*;

/// Shared `Plan -> GraphResult` mapping: ordered selections plus parent edges
/// become entries with walk-derived `deps`, re-sorted through the walk's own
/// merge order.
///
/// `kept` is the pubgrub bridge's kept/rebuild set: a same-slot same-version pick
/// in `kept.rebuild` is a `Reinstall` (Portage's bare, reasonless `[ebuild R]`);
/// `None` skips the reinstall scan and the output does not move.
// Six inputs ride an explicit allow instead of a one-use args struct.
#[allow(clippy::too_many_arguments)]
pub(crate) fn graph_result_from_order(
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
    if req.onlydeps {
        // After the slot-operator scan: the target is not merged, so its new
        // sub-slot must not rebuild consumers.
        add_onlydeps_target_entries(req, repo, &installed, kept, &mut entries);
    }
    complete_required_by(&mut entries, &req.root);
    let (circular_deps, large_cycle_count, report_cycles, cycle_display) =
        bridge_circular_display(req, &entries);
    let buildpkgonly_deps_unsatisfied = req.buildpkgonly
        && crate::buildpkgonly_deps_unsatisfied(&entries, &req.root, &HashMap::new());
    let ignored_binaries = repo.ignored_binaries(&entries);
    let mask_notices =
        crate::MaskNotices::of_plan(&entries, Vec::new(), &req.root, repo.gate(), &req.config);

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
        breaks_installed: false,
        blocked_orphans: Vec::new(),
        removal_owners: Vec::new(),
        stale_pin_refusals,
        orphan_blockers,
        changed_deps_report: Vec::new(),
        mask_notices,
        ignored_runtime_deps: Vec::new(),
        backtrack_restart_causes: None,
        circular_dependency_skips: Vec::new(),
        ignored_binaries,
        buildpkgonly_deps_unsatisfied,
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
        // `--rebuild-if-*` requests are delegated to the walk; none reach here.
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

/// The `--onlydeps` target rows: they are not merged (the engine solved only
/// their dependencies), but the walk's node keeps their children out of
/// `onlydeps_leaves_out` and names their parent trail.
fn add_onlydeps_target_entries(
    req: &ResolveRequest,
    repo: &LazyRepo,
    installed: &InstalledView,
    kept: Option<&KeptInstalled>,
    entries: &mut Vec<GraphEntry>,
) {
    let packages = all_installed_packages(&req.root);
    let mut seen = vec![(String::new(), String::new())];
    for (cp, version) in onlydeps_target_cvps(req, repo, &packages) {
        if seen.contains(&(cp.clone(), version.clone())) {
            continue;
        }
        seen.push((cp.clone(), version.clone()));
        if entries.iter().any(|entry| {
            format!("{}/{}", entry.category, entry.package) == cp
                && entry_version(entry) == Some(version.as_str())
        }) {
            continue;
        }
        let mut blockers = Vec::new();
        let mut seen_blockers = HashSet::new();
        if let Some(mut entry) = bridge_entry_for(
            &cp,
            &version,
            repo,
            installed,
            kept,
            req,
            &HashMap::new(),
            &mut blockers,
            &mut seen_blockers,
        ) {
            // The target's dependency atoms are the walked edges for the
            // `--onlydeps` parent test.
            for dep in &mut entry.deps {
                if dep.alt.is_some() {
                    dep.walk_chosen = true;
                }
            }
            entries.push(entry);
        }
    }
}

fn entry_version(entry: &GraphEntry) -> Option<&str> {
    match &entry.outcome {
        PretendOutcome::New { version }
        | PretendOutcome::Reinstall { version, .. }
        | PretendOutcome::AlreadyInstalled { version } => Some(version.as_str()),
        PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => {
            Some(to.as_str())
        }
        _ => None,
    }
}

/// `(flag, enabled)` USE flips.
pub(crate) type UseFlips = Vec<(String, bool)>;

/// An installed cpv a planned parent reinstalls: the changed flags and the
/// `--autounmask-use` flips it is planned with.
pub(crate) type ParentUseReinstall = (String, Vec<String>, UseFlips);

/// `(flag, enabled)` flips applied to a USE set.
pub(crate) fn apply_use_flips(use_set: &mut HashSet<String>, flips: &[(String, bool)]) {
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
pub(crate) fn complete_required_by(entries: &mut [GraphEntry], root: &Path) {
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
pub(crate) fn vdb_installed_ref(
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
pub(crate) fn bridge_outcome_for(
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
pub(crate) type BridgeUseColumns = (
    Vec<(String, bool)>,
    Vec<(String, String)>,
    Vec<(String, String)>,
);

#[allow(clippy::too_many_arguments)]
pub(crate) fn bridge_use_columns(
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
pub(crate) fn bridge_entry_deps(
    record: &LoadedVersion,
    use_set: &HashSet<String>,
) -> Vec<super::DepEdge> {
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
        record.binary.is_some(),
    )
}

/// Evaluate one raw dependency string under `use_set` into atom tokens.
fn flat_evaluated_tokens(raw: &str, use_set: &HashSet<String>) -> Vec<String> {
    let toks: Vec<String> = raw.split_whitespace().map(str::to_string).collect();
    let Ok(flat) =
        portage_use_reduce::use_reduce_flat(&toks, use_set, portage_use_reduce::MatchMode::Normal)
    else {
        return Vec::new();
    };
    flat.into_iter()
        .map(|tok| portage_dep::evaluate_atom_conditionals(&tok, use_set).unwrap_or(tok))
        .collect()
}

/// Where [`collect_bridge_blockers_selected`] files its findings.
pub(crate) struct BlockerSink<'a> {
    pub(crate) version: &'a str,
    pub(crate) pending: &'a mut Vec<super::PendingBlocker>,
    pub(crate) seen: &'a mut HashSet<(String, String, String)>,
}

/// Blockers of the chosen `||` arms only, from the same ranked facts the
/// engine solves under: blockers in an unchosen arm do not apply.
// Portage: depgraph.py, _select_atoms; _add_pkg_dep_string
pub(crate) fn collect_bridge_blockers_selected(
    repo: &LazyRepo,
    cp: &str,
    record: &LoadedVersion,
    use_set: &HashSet<String>,
    mut sink: BlockerSink<'_>,
) {
    let dnf = apply_overlap_dnf(&record.deps, use_set);
    let ranked = rank_or_alternatives(repo, cp, &dnf, use_set);
    for (key_idx, entries) in ranked.iter().enumerate() {
        let mut atoms: Vec<&portage_solver::Dep> = Vec::new();
        selected_blocker_atoms(entries, use_set, &mut atoms);
        for dep in atoms {
            push_selected_blocker(record, key_idx, dep, use_set, &mut sink);
        }
    }
}

fn push_selected_blocker(
    record: &LoadedVersion,
    key_idx: usize,
    dep: &portage_solver::Dep,
    use_set: &HashSet<String>,
    sink: &mut BlockerSink<'_>,
) {
    let evaluated = dep.to_string();
    let Some(dep_atom) = parse_dep_atom(&evaluated, "solver_bridge_selected_blocker") else {
        return;
    };
    if dep_atom.blocker == portage_dep::Blocker::None {
        return;
    }
    if record.binary.is_some()
        && (key_idx == 0 || key_idx == 2)
        && !runtime_key_has_token(record, use_set, &evaluated)
    {
        return;
    }
    if !sink.seen.insert((
        record.category.clone(),
        record.package.clone(),
        evaluated.clone(),
    )) {
        return;
    }
    sink.pending.push(super::PendingBlocker {
        atom_str: evaluated,
        strong: dep_atom.blocker == portage_dep::Blocker::Strong,
        buildtime: key_idx == 0 || key_idx == 2,
        target_category: dep_atom.category,
        target_package: dep_atom.package,
        running: false,
        owner_key: (record.category.clone(), record.package.clone()),
        owner_version: sink.version.to_string(),
        owner_merging: true,
        owner_installed: false,
    });
}

/// Blockers on the active path: only the first (highest-ranked) arm of each
/// `||` group is chosen.
fn selected_blocker_atoms<'a>(
    entries: &'a [portage_solver::DepEntry],
    use_set: &HashSet<String>,
    out: &mut Vec<&'a portage_solver::Dep>,
) {
    use portage_solver::DepEntry;
    for entry in entries {
        match entry {
            DepEntry::Atom(dep) => {
                if dep.blocker.is_some() {
                    out.push(dep);
                }
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                if use_set.contains(flag.as_str()) != *negate {
                    selected_blocker_atoms(children, use_set, out);
                }
            }
            DepEntry::AllOf(children) => selected_blocker_atoms(children, use_set, out),
            DepEntry::AnyOf(children) => {
                if let Some(first) = children.first() {
                    selected_blocker_atoms(std::slice::from_ref(first), use_set, out);
                }
            }
            DepEntry::ExactlyOneOf(children) | DepEntry::AtMostOneOf(children) => {
                selected_blocker_atoms(children, use_set, out);
            }
        }
    }
}

#[cfg(test)]
/// Blocker atoms in one record's raw strings, flattened with USE applied
/// and recorded per owner (deduped); the key index recovers buildtime
/// provenance. Portage: `_add_pkg_dep_string` diverts blockers the same way.
pub(crate) fn collect_bridge_blockers(
    record: &LoadedVersion,
    use_set: &HashSet<String>,
    version: &str,
    pending_blockers: &mut Vec<super::PendingBlocker>,
    seen_blockers: &mut HashSet<(String, String, String)>,
) {
    for (key_idx, raw) in record.raw_deps.iter().enumerate() {
        for evaluated in flat_evaluated_tokens(raw, use_set) {
            let Some(dep_atom) = parse_dep_atom(&evaluated, "solver_bridge_flat_tokens") else {
                continue;
            };
            if dep_atom.blocker == portage_dep::Blocker::None {
                continue;
            }
            if record.binary.is_some()
                && (key_idx == 0 || key_idx == 2)
                && !runtime_key_has_token(record, use_set, &evaluated)
            {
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
                    running: false,
                    owner_key: (record.category.clone(), record.package.clone()),
                    owner_version: version.to_string(),
                    owner_merging: true,
                    owner_installed: false,
                });
            }
        }
    }
}

/// Whether one of the record's runtime dep keys flattens to `token`: a
/// blocker also recorded at runtime keeps applying to a binary.
fn runtime_key_has_token(record: &LoadedVersion, use_set: &HashSet<String>, token: &str) -> bool {
    [1usize, 3, 4].iter().any(|&key_idx| {
        flat_evaluated_tokens(&record.raw_deps[key_idx], use_set).contains(&token.to_string())
    })
}

/// One ordered `(cp, version)` pick mapped to its `GraphEntry`: `None`
/// when the pick has no record (an unoffered version the engines never
/// emit, or an installed-only pick outside the deep bridge).
#[allow(clippy::too_many_arguments)]
pub(crate) fn bridge_entry_for(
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
    let mut use_set = repo.use_of(&record).as_ref().clone();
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
    collect_bridge_blockers_selected(
        repo,
        cp,
        &record,
        &use_set,
        BlockerSink {
            version,
            pending: pending_blockers,
            seen: seen_blockers,
        },
    );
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
        download_files: bridge_download_files(BridgeDownloadFilesArgs {
            record: &record,
            cp,
            version,
            use_set: &use_set,
            distdir: &req.distdir,
            config: &repo.config,
            root: &repo.root,
        }),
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
pub(crate) fn bridge_dep_input(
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
pub(crate) fn bridge_fetch_restriction(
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

/// Arguments of [`bridge_download_files`].
pub(crate) struct BridgeDownloadFilesArgs<'a> {
    pub(crate) record: &'a LoadedVersion,
    pub(crate) cp: &'a str,
    pub(crate) version: &'a str,
    pub(crate) use_set: &'a HashSet<String>,
    pub(crate) distdir: &'a Path,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
}

/// The bytes still to fetch for one pick, per distfile: the missing `SRC_URI`
/// files of an ebuild, the `SIZE` of a remote binary not yet in the binrepo
/// download directory, nothing for a local or already-downloaded one.
// Portage: output.py, _calc_size (getfetchsizes)
pub(crate) fn bridge_download_files(args: BridgeDownloadFilesArgs<'_>) -> Vec<(String, u64)> {
    let BridgeDownloadFilesArgs {
        record,
        cp,
        version,
        use_set,
        distdir,
        config,
        root,
    } = args;
    match &record.binary {
        Some(binary) => {
            let need = binary.remote
                && crate::remote_binpkg_download_required(
                    crate::RemoteBinpkgDownloadRequiredArgs {
                        config,
                        root,
                        category: &record.category,
                        package: &record.package,
                        version,
                        build: crate::BinaryBuild {
                            id: binary.build_id.as_deref(),
                            time: binary.build_time,
                        },
                        size: binary.size,
                        mtime: binary.mtime,
                        path: binary.path.as_deref(),
                    },
                );
            need.then_some(binary.size)
                .flatten()
                .map(|size| vec![(format!("{cp}-{version}"), size)])
                .unwrap_or_default()
        }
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
pub(crate) fn file_bridge_blocker_conflicts(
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
        false,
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
pub(crate) fn bridge_walked_installed(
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
pub(crate) fn bridge_slot_operator_rebuilds(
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
pub(crate) type BridgeCircularDisplay = (Vec<Vec<String>>, bool, Vec<Vec<String>>, Vec<String>);

/// The running root of a cross-root request, as `ResolveCtx::cross_root`.
pub(crate) fn bridge_cross_root(req: &ResolveRequest) -> Option<&std::path::Path> {
    req.root_deps_running_root
        .as_deref()
        .filter(|r| r.as_os_str() != req.root.as_os_str())
}

/// Circular-dep notice: rebuild the walk's hard/soft edge-kind map over the
/// entry `deps` edges and report via `find_hard_cycles`, like the walk.
pub(crate) fn bridge_circular_display(
    req: &ResolveRequest,
    entries: &[GraphEntry],
) -> BridgeCircularDisplay {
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

/// What [`unsolvable_with_installed_parent`] reads besides the conflicts.
#[derive(Clone, Copy)]
pub(crate) struct InstalledParentScope<'a> {
    pub(crate) root: &'a std::path::Path,
    pub(crate) repo: &'a LazyRepo,
    pub(crate) entries: &'a [super::GraphEntry],
    /// Installed cps still in the graph after the run (replaced ones excluded).
    pub(crate) live: &'a HashSet<(String, String)>,
    pub(crate) with_bdeps: bool,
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
pub(crate) fn unsolvable_with_installed_parent(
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
pub(crate) fn has_installed_parent(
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
