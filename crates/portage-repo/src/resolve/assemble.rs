//! Assembling the final result.

use crate::*;
use portage_profile::Config;

pub(crate) fn assemble_result(
    ctx: &ResolveCtx<'_>,
    params: &BacktrackParams,
    mut pass: PassResult,
    config: &portage_profile::Config,
    // The search's restart count (Portage `_backtrack_depgraph`'s `backtracked`).
    backtrack_restarts: u64,
) -> GraphResult {
    // Slot-operator auto-rebuild: the consumers are walked nodes now, so
    // nothing is synthesised here -- only the `_forced_rebuilds` display
    // pairs are recomputed (the `get_best_run` re-pass needs the fallback).
    // Portage: depgraph.py.
    let bt = std::env::var("PORTUALE_BT_TRACE").is_ok_and(|value| value == "1");
    let taken = match &pass.abi_rebuilds {
        None => "none".to_string(),
        Some(pairs) => format!("Some({})", pairs.len()),
    };
    // Portage's `--emptytree` never selects an installed package
    // (`depgraph.py:7917-7925`), so `_slot_operator_update_probe` has no
    // installed parent or child to file: `_slot_operator_replace_installed`
    // stays empty, `_gen_reinstall_sets` (`:5473-5497`) yields no
    // slot-operator set arg, and `_compute_abi_rebuild_info` (`:931-950`)
    // seeds `_forced_rebuilds` from nothing. Both the display pair list and
    // the `r`-tagging replace set are therefore empty under `-e`; the
    // `--rebuild-if-*` args (`__auto_rebuild__`) are unaffected.
    // Portage: depgraph.py, _gen_reinstall_sets / _compute_abi_rebuild_info
    let slot_op_pairs = !ctx.empty;
    let mut stale_pin_refusals = std::mem::take(&mut pass.stale_pin_refusals);
    let mut abi_rebuilds = match pass.abi_rebuilds.take() {
        _ if !slot_op_pairs => Vec::new(),
        Some(pairs) => pairs,
        None if ctx.ignore_built_slot_operator_deps || !ctx.rebuild_if_new_slot => Vec::new(),
        None => {
            // Raw request atoms for the scan's top-level gate.
            let entries = crate::resolve::feedback::target_entries(ctx, &pass.entries);
            let top_atoms: HashSet<String> =
                ctx.top_level.iter().map(|s| (*s).to_string()).collect();
            let scan_scope = ctx.scan_reachable(&entries);
            let live_reachable = ctx.live_slot_op_reachable(&entries);
            let dropped = ctx.dropped_slot_op_consumers(&entries);
            // Portage files the walked-consumer rebuild only while it may backtrack.
            // Portage: depgraph.py, _slot_conflict_backtrack_abi (_allow_backtracking)
            let walked = match ctx.backtrack_max {
                0 => HashSet::new(),
                _ => installed_walked_cps(&pass.installed_walked),
            };
            let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
                effective: Some(ctx.effective_deps()),
                root: ctx.root,
                entries: &entries,
                reachable: &live_reachable,
                scope: Some(&scan_scope),
                walked_installed: &walked,
                already: &params.slot_operator_replace_installed,
                undone: &params.slot_operator_undone,
                with_bdeps: ctx.with_bdeps,
                update: ctx.update,
                top_level_cps: &ctx.top_level_cps,
                top_level_atoms: &top_atoms,
                excluded: ctx.excluded,
                config,
                gate: ctx.gate(),
                empty: ctx.empty,
                usepkg: ctx.usepkg,
                tree_pin_refuses: false,
                dropped: &dropped,
            });
            stale_pin_refusals = scan.refused;
            scan.abi_rebuilds
        }
    };
    // Continuity pairs for conflict-fired rebuilds (the firing pass
    // restarts, so the scan never sees the edge on the settling pass).
    // Unioned with the scan's pairs and deduped.
    let scanned = abi_rebuilds.len();
    if slot_op_pairs {
        abi_rebuilds.extend(slot_conflict_abi_display_pairs(
            ctx.root,
            &crate::resolve::feedback::target_entries(ctx, &pass.entries),
            &params.slot_operator_replace_installed,
            ctx.with_bdeps,
        ));
    }
    let extended = abi_rebuilds.len();
    // The display filter below drops a pair whose provider is a masked
    // installed instance, but the rebuilt consumer still needs that provider
    // named as its parent so the graph says why it is in the plan.
    let rebuild_parents = abi_rebuilds.clone();
    super::feedback::slot_conflict_backtrack::drop_masked_pairs(
        ctx.root,
        params,
        &mut abi_rebuilds,
    );
    if bt {
        // `PORTUALE_BT_TRACE=1` only: which `assemble_result` call reports
        // which pair list, and how much `drop_masked_pairs` removed.
        eprintln!(
            "BT-ASSEMBLE abi taken={taken} scanned={scanned} extended={extended} kept={} {abi_rebuilds:?}",
            abi_rebuilds.len()
        );
    }
    abi_rebuilds.sort();
    abi_rebuilds.dedup();

    // The `--rebuild-if-*` restart record: seeded parents that settled as
    // merges carry the red `r` (Portage's `__auto_rebuild__`
    // `force_reinstall`), the merged dep stays untagged.
    let mut rebuild_if_reinstalls: Vec<(String, String)> = params
        .rebuild_if_replace_installed
        .iter()
        .filter(|cp| {
            pass.entries.iter().any(|e| {
                e.category == cp.0
                    && e.package == cp.1
                    && matches!(
                        e.outcome,
                        PretendOutcome::New { .. }
                            | PretendOutcome::Upgrade { .. }
                            | PretendOutcome::Downgrade { .. }
                            | PretendOutcome::Reinstall { .. }
                    )
            })
        })
        .cloned()
        .collect();
    rebuild_if_reinstalls.sort();
    rebuild_if_reinstalls.dedup();

    // `emerge --pretend --debug` stages 2/4/6: the per-package resolution
    // narration, emitted here on the final entries (before the merge-order
    // sort / `digraph:` dump, matching Portage's order).
    resolver_trace::dump_resolution_walk(&pass.entries, ctx.root, &pass.parent_atoms, &ctx.repos);

    // A scheduled `--cycle-break` rewrites the graph with its transient
    // instances before the merge order is built. The rewrite is idempotent.
    // Portage: depgraph.py, _serialize_tasks (_apply_cycle_break)
    let cycle_break_applied =
        apply_cycle_break(&mut pass.entries, &params.cycle_break, config, ctx.root);
    // Portage's `mylist` is dependency-first; portuale's BFS builds `entries`
    // the other way. Re-sort into merge order now that every `required_by`
    // edge is known; the insertion rank travels alongside for the cycle
    // reporter below.
    if let Some(progress) = &ctx.progress {
        progress.set_phase(portage_util::Phase::Order);
    }
    let (sorted_entries, _) = topological_merge_order(TopologicalMergeOrderArgs {
        entries: pass.entries,
        top_level_atoms: ctx.atoms,
        config,
        root: ctx.root,
        implicit_system_deps: ctx.implicit_system_deps,
        repos: &ctx.repos,
        dynamic_deps: ctx.dynamic_deps,
        circular: &params.circular_dependency,
    });
    pass.entries = sorted_entries;

    let BuildCycleDisplayOut {
        buildpkgonly_deps_unsatisfied,
        mut circular_deps,
        mut large_cycle_count,
        mut report_cycles,
        mut cycle_display,
        mut cycle_display_idx,
    } = build_cycle_display(ctx, &pass, params, cycle_break_applied);
    // Charter 2a bootstrap: a single-flag USE reduction that breaks a reported
    // hard cycle gets a boot row after the sort; other cycles still fail.
    if !ctx.cycle_break
        && !ctx.cycle_break_explicit
        && super::bootstrap::maybe_bootstrap(ctx, config, &mut pass, &circular_deps)
    {
        let fresh = build_cycle_display(ctx, &pass, params, false);
        circular_deps = fresh.circular_deps;
        large_cycle_count = fresh.large_cycle_count;
        report_cycles = fresh.report_cycles;
        cycle_display = fresh.cycle_display;
        cycle_display_idx = fresh.cycle_display_idx;
    }

    // Nothing merges when a cycle has no solution.
    let ignored_runtime_deps = if circular_deps.is_empty() {
        find_ignored_runtime_deps(&pass.entries, ctx.root, &params.circular_dependency)
    } else {
        Vec::new()
    };

    collect_autounmask_and_conflicts(params, &mut pass, ctx, config);

    collect_withheld_updates(ctx, params, config, &mut pass);

    // Updates `-u` leaves alone for an installed consumer's `[use]` dependency.
    let held_back_use = held_back_use_updates(ctx, config, &pass.entries);

    finalize_dep_reports(&mut pass, ctx);

    // Classify the settled graph the way Portage's abandon sites would
    // have (see `abort_outcome`); the virtual-cycle probe runs on the same
    // settled graph, unconditionally but with a cheap gate.
    // Portage: _virt_deps_visible.
    let virtual_cycle = find_virtual_cycles(&pass.entries, ctx.root);
    let outcome = abort_outcome(AbortOutcomeArgs {
        entries: &pass.entries,
        masked_deps: &pass.masked_deps,
        circular_deps: &circular_deps,
        cycle_display: &cycle_display,
        cycle_display_idx: &cycle_display_idx,
        nvc_dep_atoms: &pass.nvc_dep_atoms,
        virtual_cycle: &virtual_cycle,
    });

    // Portage shows missed updates only with no unresolved conflicts: the
    // settled backtrack masks become skip records only on a clean `Complete`
    // graph. A mask-free search (including every `--backtrack=0` run)
    // derives nothing here. Portage: display_problems.
    let mut skipped_missing_deps: Vec<SkippedMissingDep> = Vec::new();
    let mut skipped_missing_dep_full: Vec<SkippedMissingDepFull> = Vec::new();
    if matches!(outcome, ResolveOutcome::Complete)
        && pass.slot_conflicts.is_empty()
        && pass.orphan_blockers.is_empty()
        && !pass
            .entries
            .iter()
            .any(|e| e.blockers.iter().any(|b| b.unsolvable))
    {
        let (mask_skipped, mask_missing, mask_full) =
            backtrack_missed_updates(BacktrackMissedUpdatesArgs {
                root: ctx.root,
                config,
                entries: &pass.entries,
                params,
                missing_args: &pass.missing_args,
                gate: ctx.gate(),
            });
        // Mask rows lead in first-seen order; both sources collapse per
        // `(root, slot_atom)` keeping the highest missed pkg. No re-sort:
        // alphabetical would scramble the mask insertion order Portage
        // renders in. Portage: depgraph.py.
        //
        // A slot the pass already holds is Portage's single
        // `_conflict_missed_update` entry at the solver's position, not a
        // leading `_runtime_pkg_mask` one: such a slot's rows move to where
        // its first pass row sits; slots only the mask knows keep leading.
        let slot_of = |s: &SkippedUpdate| (s.category.clone(), s.package.clone(), s.slot.clone());
        let mask_len = mask_skipped.len();
        let mut anchor: HashMap<(String, String, String), usize> = HashMap::new();
        for (i, s) in pass.skipped_updates.iter().enumerate() {
            anchor.entry(slot_of(s)).or_insert(mask_len + i);
        }
        let mut combined = mask_skipped;
        combined.append(&mut pass.skipped_updates);
        let mut keyed: Vec<(usize, SkippedUpdate)> = combined
            .into_iter()
            .enumerate()
            .map(|(i, s)| (anchor.get(&slot_of(&s)).copied().unwrap_or(i), s))
            .collect();
        keyed.sort_by_key(|(k, _)| *k);
        let combined: Vec<SkippedUpdate> = keyed.into_iter().map(|(_, s)| s).collect();
        pass.skipped_updates = collapse_skipped_updates(combined);
        skipped_missing_deps = mask_missing;
        skipped_missing_dep_full = mask_full;
        for row in &mut skipped_missing_dep_full {
            if let SkippedDepDisclosure::Plain(report) = &mut row.dep {
                report.binary_only = ctx.usepkgonly;
            }
        }
    }

    // The success-path ignored-user-patches rows: for every
    // merging cp, the filter-dropped binaries Portage accumulates in
    // `ignored_binaries["user_patches"]`, minus `_eliminate_ignored_binaries`.
    // Recomputed here from the settled merge list (Portage's displayed-list
    // filter) because selection's retains are pure and memoized.
    let mut merging: Vec<((String, String), Vec<SelectedPackage<'_>>)> = Vec::new();
    let mut merging_idx: HashMap<(String, String), usize> = HashMap::new();
    if ctx.binpkg_respect_user_patches {
        for e in &pass.entries {
            let version = match &e.outcome {
                PretendOutcome::New { version } => Some(version.as_str()),
                PretendOutcome::Upgrade { to, .. } => Some(to.as_str()),
                PretendOutcome::Downgrade { to, .. } => Some(to.as_str()),
                PretendOutcome::Reinstall { version, .. } => Some(version.as_str()),
                PretendOutcome::Uninstall { .. }
                | PretendOutcome::NoVisibleCandidate
                | PretendOutcome::AlreadyInstalled { .. } => None,
            };
            let Some(version) = version else {
                continue;
            };
            let key = (e.category.clone(), e.package.clone());
            let idx = *merging_idx.entry(key.clone()).or_insert_with(|| {
                merging.push((key, Vec::new()));
                merging.len() - 1
            });
            merging[idx].1.push(SelectedPackage {
                version,
                source: e.source,
                slot: e.slot.as_deref().unwrap_or("0"),
            });
        }
    }
    let ignored_user_patch_binaries =
        ignored_user_patches_for_merging(IgnoredUserPatchesForMergingArgs {
            usepkg: ctx.usepkg,
            usepkgonly: ctx.usepkgonly,
            getbinpkg: ctx.getbinpkg,
            respect: ctx.binpkg_respect_user_patches,
            local_binpkg: &ctx.local_binpkg,
            binrepos: &config.binrepos,
            root: ctx.root,
            config,
            merging: &merging,
        });
    // Installed packages kept although `package.mask` hides them in the tree.
    // Portage: depgraph.py, display_problems (_masked_installed).
    let mut installed_masked: Vec<InstalledMaskedEntry> = Vec::new();
    // The graph nodes: the installed rows, plus the installed closure a
    // complete-mode walk pulls in (a run that would enter complete mode reads
    // the blocker closure) minus what this plan has rows for.
    let mut kept: Vec<(String, String, String)> = pass
        .entries
        .iter()
        .filter_map(|e| match &e.outcome {
            PretendOutcome::AlreadyInstalled { version } => {
                Some((e.category.clone(), e.package.clone(), version.clone()))
            }
            _ => None,
        })
        .collect();
    // An autounmask USE change on a reinstalled package is a USE change of an
    // installed package: Portage's graph is complete then too.
    let use_change_reinstall = !pass.autounmask_use_changes.is_empty()
        && pass
            .entries
            .iter()
            .any(|e| matches!(e.outcome, PretendOutcome::Reinstall { .. }));
    let mut reached: Vec<(String, String)> =
        if ctx.portage_complete(&pass.entries) || use_change_reinstall {
            ctx.force_scan_reachable(&pass.entries)
        } else {
            HashSet::new()
        }
        .into_iter()
        .filter(|cp| {
            !pass
                .entries
                .iter()
                .any(|e| (&e.category, &e.package) == (&cp.0, &cp.1))
        })
        .collect();
    reached.sort();
    for (category, package) in reached {
        for version in crate::installed::installed_versions(ctx.root, &category, &package) {
            kept.push((category.clone(), package.clone(), version));
        }
    }
    for (category, package, version) in &kept {
        let (category, package) = (category.as_str(), package.as_str());
        if installed_masked
            .iter()
            .any(|m| m.category == category && m.package == package && &m.version == version)
        {
            continue;
        }
        // The installed version may have no ebuild left in the tree (the stage3
        // `glibc` the profile masks): Portage still tests its cpv, slot and repo.
        let from_tree = ctx
            .repo_candidates(category, package)
            .ok()
            .and_then(|cs| cs.iter().find(|c| &c.version == version).cloned());
        let Some(c) =
            from_tree.or_else(|| installed_masking_candidate(ctx.root, category, package, version))
        else {
            continue;
        };
        let c = &c;
        if !crate::masked_deps::candidate_masking_reasons(c, category, package, config)
            .iter()
            .any(|r| r == "package.mask")
        {
            continue;
        }
        installed_masked.push(InstalledMaskedEntry {
            category: category.to_string(),
            package: package.to_string(),
            version: version.clone(),
            repo_name: installed_pkg_repo(ctx.root, category, package, version),
            mask_entry: crate::provenance::visibility_provenance(c, category, package, config)
                .mask_entry,
        });
    }
    let slot_conflict_solutions = solve_slot_conflict_records(SolveRecordsArgs {
        conflicts: &pass.slot_conflicts,
        config,
        root: ctx.root,
        gate: ctx.gate(),
    });
    // A slot-operator rebuild joins the walk as a parentless root, so no edge says why it is in
    // the plan: name the provider whose new sub-slot caused it.
    for (provider_cpv, consumer_cpv) in &rebuild_parents {
        let provider = pass
            .entries
            .iter()
            .find(|e| merge_bound_cpv(e).as_deref() == Some(provider_cpv))
            .map(|e| (e.category.clone(), e.package.clone()));
        if let Some(provider) = provider {
            for entry in &mut pass.entries {
                if entry.required_by.is_empty()
                    && merge_bound_cpv(entry).as_deref() == Some(consumer_cpv)
                {
                    entry.required_by.push(provider.clone());
                }
            }
        }
    }
    // The result's own counts are what its caller prints; a later assemble of
    // the same search overwrites them with its newer value.
    if let Some(progress) = &ctx.progress {
        progress.set_restarts(backtrack_restarts);
        progress.set_max_restarts(u64::from(ctx.backtrack_max));
    }
    let circular_dependency_skips = circular_dependency_skips(&pass.entries, params);
    let cycle_break_hints = if !ctx.cycle_break
        && let Some(cycle) = circular_deps.first()
    {
        let mut changes: Vec<AutounmaskChange> = pass.autounmask_use_changes.clone();
        changes.extend(pass.use_change_overlay.iter().cloned());
        cycle_break_hints(
            &pass.entries,
            cycle,
            &ctx.repos,
            config,
            &changes,
            &params.cycle_break,
            &ctx.roots(),
        )
    } else {
        Vec::new()
    };
    let autounmask_cycle_break_hints = {
        let saved = ctx.cycle_break_autounmask_hints.borrow();
        let mut out = Vec::new();
        for (cpv, solution) in saved.iter() {
            let Some((cat, pkg, _)) = split_cpv(cpv) else {
                continue;
            };
            let matches = pass.autounmask_use_changes.iter().any(|change| {
                let Some(atom) = parse_dep_atom(&change.atom, "cycle_break_hint") else {
                    return false;
                };
                if atom.category != cat || atom.package != pkg {
                    return false;
                }
                let token_changes: HashMap<&str, bool> = change
                    .token
                    .split_whitespace()
                    .map(|tok| {
                        if let Some(flag) = tok.strip_prefix('-') {
                            (flag, false)
                        } else {
                            (tok.trim_start_matches('+'), true)
                        }
                    })
                    .collect();
                solution
                    .iter()
                    .all(|(flag, state)| token_changes.get(flag.as_str()) == Some(state))
            });
            if matches {
                out.push((cpv.clone(), solution.clone()));
            }
        }
        out
    };
    GraphResult {
        entries: pass.entries,
        backtrack_restarts,
        backtrack_max: ctx.backtrack_max,
        outcome,
        slot_conflicts: pass.slot_conflicts,
        slot_conflict_solutions,
        skipped_updates: pass.skipped_updates,
        skipped_missing_deps,
        skipped_missing_dep_full,
        held_back_use,
        held_back_no_route: Vec::new(),
        pin_holds: Vec::new(),
        blocked_orphans: Vec::new(),
        removal_owners: Vec::new(),
        stale_pin_refusals,
        installed_masked,
        ignored_runtime_deps,
        backtrack_restart_causes: None,
        circular_dependency_skips,
        orphan_blockers: pass.orphan_blockers,
        changed_deps_report: pass.changed_deps_report_entries,
        ignored_user_patch_binaries,
        buildpkgonly_deps_unsatisfied,
        prune_unresolved: false,
        pprovided_atoms: pass.pprovided_atoms,
        missing_args: pass.missing_args,
        autounmask_keyword_changes: pass.autounmask_keyword_changes,
        autounmask_use_changes: pass.autounmask_use_changes,
        autounmask_license_changes: pass.autounmask_license_changes,
        autounmask_mask_changes: pass.autounmask_mask_changes,
        // The settled accumulator may still hold a flip folded for an
        // already-graphed package (or a parent-flip rescue): either way the
        // clean tail was pre-empted, so report no clean tail.
        autounmask_no_clean_tail: !params.autounmask_use_config.is_empty()
            || pass.parent_flip_rescued,
        settled_with_backtracking: false,
        slot_conflict_backtracking: false,
        settled_masks: SettledMasks {
            runtime_pkg_mask: params.runtime_pkg_mask.clone(),
            mask_order: params.mask_order.clone(),
        },
        abi_rebuilds,
        rebuild_if_reinstalls,
        // `probe_replaced` is the display mirror of the same slot-operator
        // filing, so it is empty under `--emptytree` too (see above).
        slot_operator_replaced: if ctx.empty {
            Vec::new()
        } else {
            params.probe_replaced.iter().cloned().collect()
        },
        circular_deps,
        circular_dependency: params.circular_dependency.clone(),
        masked_deps: pass.masked_deps,
        use_unsat_deps: pass.use_unsat_deps,
        plain_miss_deps: pass.plain_miss_deps,
        fail_fast_unreached: Vec::new(),
        large_cycle_count,
        report_cycles,
        cycle_display,
        virtual_cycle,
        cycle_break_hints,
        autounmask_cycle_break_hints,
    }
}

/// The newer versions masked with reason `circular dependency` that are still
/// missed updates against the settled graph (highest per slot, in first-mask
/// order).
// Portage: depgraph.py, _get_missed_updates; _show_missed_update_circular_dep
fn circular_dependency_skips(
    entries: &[GraphEntry],
    params: &BacktrackParams,
) -> Vec<CircularDependencySkip> {
    let mut out: Vec<CircularDependencySkip> = Vec::new();
    for ((cat, pkg), neg) in &params.mask_order {
        let Some(entry) = params
            .runtime_pkg_mask
            .get(&(cat.clone(), pkg.clone()))
            .and_then(|bucket| bucket.iter().find(|m| m.neg == *neg))
        else {
            continue;
        };
        let MaskReason::CircularDependency { package, members } = &entry.reason else {
            continue;
        };
        let slot = package.slot.clone().unwrap_or_else(|| "0".to_string());
        let mut any_selected = false;
        let mut missed = true;
        for e in entries {
            if e.category != package.category || e.package != package.package {
                continue;
            }
            let (chosen_version, chosen_installed, chosen_slot) = match &e.outcome {
                PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                    (version.as_str(), false, e.slot.as_deref())
                }
                PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => {
                    (to.as_str(), false, e.slot.as_deref())
                }
                PretendOutcome::AlreadyInstalled { version } => {
                    (version.as_str(), true, e.slot.as_deref())
                }
                PretendOutcome::NoVisibleCandidate | PretendOutcome::Uninstall { .. } => {
                    continue;
                }
            };
            if chosen_slot.is_some_and(|s| s != slot) {
                continue;
            }
            any_selected = true;
            if vercmp_ordering(chosen_version, &package.version) == Ordering::Greater
                || (!chosen_installed && chosen_version == package.version)
            {
                missed = false;
                break;
            }
        }
        if !any_selected || !missed {
            continue;
        }
        if let Some(existing) = out.iter_mut().find(|s| {
            s.package.category == package.category
                && s.package.package == package.package
                && s.package.slot == package.slot
        }) {
            if vercmp_ordering(&package.version, &existing.package.version) == Ordering::Greater {
                existing.package = package.clone();
                existing.members = members.clone();
            }
        } else {
            out.push(CircularDependencySkip {
                package: package.clone(),
                members: members.clone(),
            });
        }
    }
    out
}

/// Packages the merge order puts before a runtime dependency they still need:
/// an edge between two merge-bound entries whose child is merged later and
/// whose priority is runtime and not satisfied by an installed package.
// Portage: depgraph.py, _find_ignored_runtime_deps
fn find_ignored_runtime_deps(
    entries: &[GraphEntry],
    root: &Path,
    circular: &HashMap<RootCp, Vec<CircularDepChild>>,
) -> Vec<IgnoredRuntimeDep> {
    let targets = merge_order::resolved_dep_targets(entries, root, circular);
    let cpv = |entry: &GraphEntry| -> Option<String> {
        let version = match &entry.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => version,
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to,
            PretendOutcome::AlreadyInstalled { .. }
            | PretendOutcome::NoVisibleCandidate
            | PretendOutcome::Uninstall { .. } => return None,
        };
        Some(format!("{}/{}-{version}", entry.category, entry.package))
    };
    let mut ignored: std::collections::BTreeMap<String, std::collections::BTreeSet<String>> =
        std::collections::BTreeMap::new();
    for (index, node) in entries.iter().enumerate() {
        let Some(node_cpv) = cpv(node) else {
            continue;
        };
        for (ei, target) in targets[index].iter().enumerate() {
            let Some(child_index) = *target else {
                continue;
            };
            if child_index <= index {
                continue;
            }
            let child = &entries[child_index];
            let Some(child_cpv) = cpv(child) else {
                continue;
            };
            let edge = &node.deps[ei];
            if !edge.priority.runtime || edge.priority.satisfied {
                continue;
            }
            if crate::dep_edge_satisfied_by_installed(root, edge, Some(child)) {
                continue;
            }
            ignored
                .entry(node_cpv.clone())
                .or_default()
                .insert(child_cpv);
        }
    }
    ignored
        .into_iter()
        .map(|(package, children)| IgnoredRuntimeDep {
            package,
            requires: children.into_iter().collect(),
        })
        .collect()
}

/// What [`build_cycle_display`] hands back to its caller.
pub(crate) struct BuildCycleDisplayOut {
    pub(crate) buildpkgonly_deps_unsatisfied: bool,
    pub(crate) circular_deps: Vec<Vec<String>>,
    pub(crate) large_cycle_count: bool,
    pub(crate) report_cycles: Vec<Vec<String>>,
    pub(crate) cycle_display: Vec<String>,
    pub(crate) cycle_display_idx: Vec<usize>,
}

/// Whether one merge-bound edge fails the `--buildpkgonly` all-zeros check.
fn buildpkgonly_edge_unsatisfied(root: &Path, edge: &DepEdge, child: &GraphEntry) -> bool {
    let satisfied =
        edge.priority.satisfied || crate::dep_edge_satisfied_by_installed(root, edge, Some(child));
    let ignored = (!edge.priority.runtime_slot_op
        || (satisfied && edge.priority.runtime_slot_op)
        || edge.priority.cross)
        && (satisfied || edge.priority.optional || !edge.priority.buildtime);
    !ignored
}

/// Whether `--buildpkgonly` sees a merge-bound dependency on another
/// merge-bound entry that no installed package satisfies.
fn buildpkgonly_merge_edge(
    entries: &[GraphEntry],
    root: &Path,
    circular: &HashMap<RootCp, Vec<CircularDepChild>>,
    needs_action: &HashSet<(String, String)>,
) -> bool {
    if entries.iter().all(|e| e.deps.is_empty()) {
        // Synthetic entries carry no edges, only `required_by`.
        return entries.iter().any(|e| {
            needs_action.contains(&(e.category.clone(), e.package.clone()))
                && e.required_by
                    .iter()
                    .any(|owner| needs_action.contains(owner))
        });
    }
    let targets = merge_order::resolved_dep_targets(entries, root, circular);
    entries.iter().enumerate().any(|(i, e)| {
        needs_action.contains(&(e.category.clone(), e.package.clone()))
            && targets.get(i).is_some_and(|row| {
                row.iter().enumerate().any(|(ei, target)| {
                    let Some(j) = *target else {
                        return false;
                    };
                    let child = &entries[j];
                    needs_action.contains(&(child.category.clone(), child.package.clone()))
                        && e.deps
                            .get(ei)
                            .is_some_and(|edge| buildpkgonly_edge_unsatisfied(root, edge, child))
                })
            })
    })
}

/// Whether `--buildpkgonly` sees a merge-bound dependency no installed package
/// satisfies, or a blocker-paired uninstall owned by a merge-bound entry.
// Portage: depgraph.py, _resolve (DepPrioritySatisfiedRange.ignore_medium)
pub(crate) fn buildpkgonly_deps_unsatisfied(
    entries: &[GraphEntry],
    root: &Path,
    circular: &HashMap<RootCp, Vec<CircularDepChild>>,
) -> bool {
    let needs_action: HashSet<(String, String)> = entries
        .iter()
        .filter(|e| {
            !matches!(
                e.outcome,
                PretendOutcome::AlreadyInstalled { .. }
                    | PretendOutcome::NoVisibleCandidate
                    | PretendOutcome::Uninstall { .. }
            )
        })
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let blocker_edge = entries.iter().any(|e| {
        matches!(e.outcome, PretendOutcome::Uninstall { .. })
            && e.required_by
                .iter()
                .any(|owner| needs_action.contains(owner))
    });
    buildpkgonly_merge_edge(entries, root, circular, &needs_action) || blocker_edge
}

/// Check the buildpkgonly dependencies and find the unbreakable cycles with their display order.
pub(crate) fn build_cycle_display(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    params: &BacktrackParams,
    cycle_break_applied: bool,
) -> BuildCycleDisplayOut {
    // See GraphResult::buildpkgonly_deps_unsatisfied's doc comment.
    let buildpkgonly_deps_unsatisfied = ctx.buildpkgonly
        && buildpkgonly_deps_unsatisfied(&pass.entries, ctx.root, &params.circular_dependency);

    // An unbreakable build-time cycle among the merge-bound packages, for
    // `pretend.rs` to render the fatal `* Error: circular dependencies:`
    // block. Portage: _serialize_tasks -> _show_circular_deps.
    let mut circular_deps = if pass.cycle_solved_by_use {
        Vec::new()
    } else if cycle_break_applied {
        // Judge the rewritten graph (transients and redirected edges),
        // whose cp level cannot be read from the walk's edge_kind_map.
        remaining_cycles(&pass.entries, ctx.root)
    } else {
        find_hard_cycles(FindHardCyclesArgs {
            entries: &pass.entries,
            edge_kind_map: &pass.edge_kind_map,
            root: ctx.root,
            running_root: ctx.cross_root(),
            circular: &params.circular_dependency,
            top_level_atoms: ctx.atoms,
            onlydeps: ctx.onlydeps,
        })
    };

    // A persisting restart cycle the hard reporter cannot see: backtracking
    // never ran (`--backtrack=0`) or a retry ran and the demotion did not
    // break it. Reported in the same `circular_deps` shape instead of
    // settling `Complete` over an unlinearizable graph -- gated to
    // otherwise-clean passes (an unsatisfiable dep, slot conflict or orphan
    // blocker is what Portage reports first) and to an empty hard report.
    // Portage: get_cycles over the `medium_soft` rung; `unsolved_cycle`.
    let pass_has_nvc = pass.suppressed_nvc
        || pass
            .entries
            .iter()
            .any(|e| matches!(e.outcome, PretendOutcome::NoVisibleCandidate));
    if !cycle_break_applied
        && !pass.cycle_solved_by_use
        && circular_deps.is_empty()
        && (ctx.backtrack_max == 0 || !params.circular_dependency.is_empty())
        && !pass_has_nvc
        && pass.slot_conflicts.is_empty()
        && pass.orphan_blockers.is_empty()
    {
        for cycle in find_restart_cycles(
            &pass.entries,
            &pass.edge_kind_map,
            ctx.root,
            ctx.cross_root(),
            &params.circular_dependency,
        ) {
            let mut cpvs: Vec<String> = cycle
                .iter()
                .filter_map(|&i| merge_bound_cpv(&pass.entries[i]))
                .collect();
            if cpvs.len() != cycle.len() {
                continue;
            }
            // Portage's `get_cycles` prints from the earliest-inserted node:
            // the ring starts at its successor and ends with it (the
            // shortest child-`>`node path for the earliest node). Rotate the
            // index cycle so the lowest-`discovery` node is last;
            // this dedupes repeats into one ring.
            let min_pos = cycle
                .iter()
                .enumerate()
                .min_by_key(|&(_, &i)| (pass.entries[i].discovery, i))
                .map(|(p, _)| p)
                .unwrap_or(0);
            let len = cpvs.len();
            cpvs.rotate_left((min_pos + 1) % len);
            if !circular_deps.contains(&cpvs) {
                circular_deps.push(cpvs);
            }
        }
    }

    // Cycle enumeration + reduced display order for the `large_cycle_count`
    // trailer and the cycle-only re-display. Built on demand: acyclic
    // resolves pay nothing. Portage: circular_dependency_handler.
    let (large_cycle_count, report_cycles, cycle_display, cycle_display_idx) =
        if circular_deps.is_empty() {
            (false, Vec::new(), Vec::new(), Vec::new())
        } else {
            let (cycles, display) = merge_order::cycle_report(
                &pass.entries,
                ctx.atoms,
                ctx.root,
                &params.circular_dependency,
                ctx.onlydeps,
            );
            let display_idx: Vec<usize> = display
                .into_iter()
                .filter(|&i| merge_bound_cpv(&pass.entries[i]).is_some())
                .collect();
            let display = display_idx
                .iter()
                .filter_map(|&i| merge_bound_cpv(&pass.entries[i]))
                .collect();
            let report_cycles = cpv_cycles(&pass.entries, &cycles);
            (cycles.len() > 3, report_cycles, display, display_idx)
        };
    BuildCycleDisplayOut {
        buildpkgonly_deps_unsatisfied,
        circular_deps,
        large_cycle_count,
        report_cycles,
        cycle_display,
        cycle_display_idx,
    }
}

/// The elementary cycles (entry indices) as merge-bound CPV lists, in
/// enumeration order.
pub(crate) fn cpv_cycles(entries: &[GraphEntry], cycles: &[Vec<usize>]) -> Vec<Vec<String>> {
    cycles
        .iter()
        .map(|c| {
            c.iter()
                .filter_map(|&i| merge_bound_cpv(&entries[i]))
                .collect()
        })
        .collect()
}

/// Fold in the autounmask USE changes and the residual installed-instance slot conflicts.
pub(crate) fn collect_autounmask_and_conflicts(
    params: &BacktrackParams,
    pass: &mut PassResult,
    ctx: &ResolveCtx<'_>,
    config: &Config,
) {
    // `--autounmask-use` changes from the already-resolved-slot re-check:
    // the graph settled with those flips applied, so surface them in the
    // same block as the fresh-path ones. Deduped by `(atom, token)`.
    for rec in &params.autounmask_use_change_records {
        if !pass
            .autounmask_use_changes
            .iter()
            .any(|c| c.atom == rec.atom && c.token == rec.token)
        {
            pass.autounmask_use_changes.push(rec.clone());
        }
    }

    // Portage emits one line per package (joining every flipped flag of
    // that pkg); portuale accumulates one change per flip site, so coalesce
    // by `atom` in first-seen order.
    {
        let mut merged: Vec<AutounmaskChange> = Vec::new();
        for ch in pass.autounmask_use_changes.drain(..) {
            if let Some(existing) = merged.iter_mut().find(|m| m.atom == ch.atom) {
                let mut flags: Vec<String> = existing
                    .token
                    .split_whitespace()
                    .map(String::from)
                    .collect();
                for f in ch.token.split_whitespace() {
                    if !flags.iter().any(|g| g == f) {
                        flags.push(f.to_string());
                    }
                }
                existing.token = flags.join(" ");
            } else {
                merged.push(ch);
            }
        }
        pass.autounmask_use_changes = merged;
    }

    // With `--autounmask-backtrack` off the driver did NOT re-drive the walk
    // after the backward-cascade fold, so the affected entry still shows its
    // pre-flip USE: re-render just that USE line here (its `flag?`-gated
    // deps still do not appear).
    if !ctx.autounmask_backtrack_enabled && !params.autounmask_use_config.is_empty() {
        let tier = autounmask_use_tier(&params.autounmask_use_config);
        let mut tier_config = ctx.config.clone();
        tier_config.autounmask_use = tier;
        for cp in params.autounmask_use_config.keys() {
            refresh_entry_use_display(ctx.gate(), &mut pass.entries, ctx.root, cp, &tier_config);
        }
    }

    // Residual installed-instance slot conflicts for reverse-dep pins
    // dropped as jointly unsatisfiable: the merge proceeds with the
    // hard-required version, and the broken installed consumers are
    // reported against the installed instance. Appended after every
    // merge-vs-merge record, so those keep their order.
    //
    // Fed through `record_slot_conflict`, not appended blind, so a record
    // the walker's own check already produced for the same triple keeps the
    // union and the single block.
    //
    // Skipped when the walk stopped at an unsatisfied dependency: Portage's
    // stopped graph never reaches the installed instances, so only the
    // complete-graph re-walk may show them here.
    // Portage: depgraph.py, _resolve
    if ctx.complete || !super::feedback::pass_has_unsatisfied_dep(pass) {
        let residual = build_residual_slot_conflicts(BuildResidualSlotConflictsArgs {
            config,
            root: ctx.root,
            entries: &pass.entries,
            slot_pullers: &pass.slot_pullers,
            dropped: &params.dropped_pins,
            gate: ctx.gate(),
        });
        for sc in residual {
            record_slot_conflict(&mut pass.slot_conflicts, sc);
        }
        add_merge_parents(
            &mut pass.slot_conflicts,
            &params.merge_parents,
            ctx.root,
            config,
            ctx.gate(),
        );
    }
}

/// Add the enforced pins that withhold an upgrade to the skipped updates, deduplicated.
pub(crate) fn collect_withheld_updates(
    ctx: &ResolveCtx<'_>,
    params: &BacktrackParams,
    config: &Config,
    pass: &mut PassResult,
) {
    // Enforced holdable pins that withhold an upgrade join the direct
    // solve's removal rows in the same skip block. Exact-dedupe covers the
    // pathological both-paths shape.
    //
    // Under `--backtrack=0` a slot-operator withhold stays silent, while a
    // plain-pin withhold still synthesizes its rows. `raw_atom` (verbatim
    // recorded text) is what classifies the path: the built `atom` is
    // normalised and strips the slot operator away.
    // Portage: _show_missed_update; the slot-conflict solver's "Record
    // missed updates" tail.
    let bt0_plain_pins: Vec<RevDepPin> = if ctx.backtrack_max == 0 {
        params
            .reverse_dep_pins
            .iter()
            .filter(|pin| {
                !parse_dep_atom(&pin.raw_atom, "assemble")
                    .is_some_and(|a| a.slot_operator.is_some())
            })
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    let enforced_pins: &[RevDepPin] = if ctx.backtrack_max == 0 {
        &bt0_plain_pins
    } else {
        &params.reverse_dep_pins
    };
    // The withhold rows keep alphabetical order; the direct solve's rows
    // ahead of them keep Portage's first-seen block order.
    let mut withheld = constraint_withheld_updates(
        ctx.gate(),
        ctx.root,
        config,
        &pass.entries,
        enforced_pins,
        &params.masked_rebuilds,
    );
    withheld.sort_by(|a, b| {
        (
            &a.category,
            &a.package,
            &a.skipped_version,
            &a.atom,
            &a.consumer_cpv,
        )
            .cmp(&(
                &b.category,
                &b.package,
                &b.skipped_version,
                &b.atom,
                &b.consumer_cpv,
            ))
    });
    pass.skipped_updates.extend(withheld);
    // First-seen order, like Portage's `_conflict_missed_update` dict --
    // exact duplicates collapse to their first row.
    let mut unique: Vec<SkippedUpdate> = Vec::with_capacity(pass.skipped_updates.len());
    for row in std::mem::take(&mut pass.skipped_updates) {
        if !unique.contains(&row) {
            unique.push(row);
        }
    }
    pass.skipped_updates = unique;
}

/// Fill in the dependency chains and per-entry details of the final dependency reports.
pub(crate) fn finalize_dep_reports(pass: &mut PassResult, ctx: &ResolveCtx<'_>) {
    // Masked-dependency chains are walked out of the final entries
    // (`required_by` is only complete post-pass).
    for rep in &mut pass.masked_deps {
        let atom = rep.atom.clone();
        rep.chain = masked_dep_chain(MaskedDepChainArgs {
            repos: &ctx.repos,
            config: ctx.config,
            entries: &pass.entries,
            category: &rep.category,
            package: &rep.package,
            atoms: ctx.atoms,
            argument_sets: ctx.top_level.sets,
            root: ctx.root,
            atom: &atom,
        });
        let pool = ctx
            .repo_candidates(&rep.category, &rep.package)
            .unwrap_or_default();
        rep.notes = masked_row_notes(&pool, &ctx.repos, &rep.masked, ctx.config);
    }
    // Same walk for the `[use]`-unsatisfied disclosures.
    // Portage: _get_dep_chain.
    for rep in &mut pass.use_unsat_deps {
        let atom = rep.atom.clone();
        rep.chain = masked_dep_chain(MaskedDepChainArgs {
            repos: &ctx.repos,
            config: ctx.config,
            entries: &pass.entries,
            category: &rep.category,
            package: &rep.package,
            atoms: ctx.atoms,
            argument_sets: ctx.top_level.sets,
            root: ctx.root,
            atom: &atom,
        });
    }
    // Plain-miss post-pass: every dependency `NoVisibleCandidate` entry
    // neither sibling block claimed gets a disclosure. Placed after the
    // walk so it also catches NVC entries created outside `run_pass`'s own
    // push (e.g. the binary-dep path).
    let mut extra_plain_miss: Vec<PlainMissDepReport> = Vec::new();
    for e in &pass.entries {
        if !matches!(e.outcome, PretendOutcome::NoVisibleCandidate) {
            continue;
        }
        // A dependency collected into a parent USE flip (record-and-fail)
        // is not a miss at all -- the sweep must not re-add it here.
        if e.parent_use_suggestion.is_some() {
            continue;
        }
        let cat = e.category.as_str();
        let pkg = e.package.as_str();
        if pass
            .masked_deps
            .iter()
            .any(|r| r.category == cat && r.package == pkg)
            || pass
                .use_unsat_deps
                .iter()
                .any(|r| r.category == cat && r.package == pkg)
            || pass
                .plain_miss_deps
                .iter()
                .any(|r| r.category == cat && r.package == pkg)
            || extra_plain_miss
                .iter()
                .any(|r| r.category == cat && r.package == pkg)
        {
            continue;
        }
        let key = (e.category.clone(), e.package.clone());
        let atom = pass
            .nvc_dep_atoms
            .get(&key)
            .cloned()
            .unwrap_or_else(|| format!("{}/{}", e.category, e.package));
        extra_plain_miss.push(PlainMissDepReport {
            category: e.category.clone(),
            package: e.package.clone(),
            atom,
            chain: Vec::new(),
            binary_only: false,
        });
    }
    pass.plain_miss_deps.extend(extra_plain_miss);
    for rep in &mut pass.plain_miss_deps {
        rep.binary_only = ctx.usepkgonly;
    }
    // The `#required by …` chains are walked out of the final entries;
    // the walk-time call sites record `Vec::new()`. A change on an
    // argument package yields just the `(argument)` line.
    fill_non_use_change_chains(
        &pass.entries,
        &mut pass.autounmask_keyword_changes,
        &ctx.top_level,
        ctx.root,
    );
    fill_non_use_change_chains(
        &pass.entries,
        &mut pass.autounmask_license_changes,
        &ctx.top_level,
        ctx.root,
    );
    fill_non_use_change_chains(
        &pass.entries,
        &mut pass.autounmask_mask_changes,
        &ctx.top_level,
        ctx.root,
    );
    fill_use_change_chains(
        &pass.entries,
        &mut pass.autounmask_use_changes,
        &ctx.top_level,
        ctx.root,
    );
    // Same walk for the plain-miss disclosures.
    for rep in &mut pass.plain_miss_deps {
        let atom = rep.atom.clone();
        rep.chain = masked_dep_chain(MaskedDepChainArgs {
            repos: &ctx.repos,
            config: ctx.config,
            entries: &pass.entries,
            category: &rep.category,
            package: &rep.package,
            atoms: ctx.atoms,
            argument_sets: ctx.top_level.sets,
            root: ctx.root,
            atom: &atom,
        });
    }
}

/// A stand-in candidate for an installed version with no ebuild, carrying
/// what `package.mask` atoms match on: version, slot, sub-slot and repository.
pub(crate) fn installed_masking_candidate(
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
) -> Option<Candidate> {
    let (_, slot, sub_slot) = crate::installed::installed_candidates(root, category, package)
        .into_iter()
        .find(|(v, _, _)| v == version)?;
    Some(Candidate {
        version: version.to_string(),
        keywords: Vec::new(),
        slot,
        sub_slot,
        repo_location: PathBuf::new(),
        repo_priority: 0,
        repo_name: installed_pkg_repo(root, category, package, version),
        license: String::new(),
        iuse: String::new(),
        properties: String::new(),
        restrict: String::new(),
        masked_use: String::new(),
        source: CandidateSource::Ebuild,
        binary_use: None,
        remote: false,
        build_id: None,
        build_time: None,
        eapi: "8".to_string(),
        binary_deps: HashMap::new(),
        user_patches: String::new(),
        chost: String::new(),
    })
}
