//! Restart when the merge-order walk found no leaf: record the cycle's edges.

use crate::resolve::feedback::*;
use portage_profile::Config;

/// Restart when the merge-order walk found no leaf: record the cycle's edges.
pub(crate) fn step_no_leaf_restart(
    ctx: &ResolveCtx<'_>,
    config: &Config,
    has_nvc: bool,
    pass: &mut PassResult,
    grown: &mut BacktrackParams,
) -> Option<PassDecision> {
    // Portage: depgraph.py, _serialize_tasks (no-leaf restart). A pass that settled
    // everywhere else but stranded the merge-order walk on a dependency cycle
    // records the cycle's edges and re-runs, on which `||` demotion breaks it.
    // Placed after every other feedback: Portage only serializes once graph
    // creation settled. Gated on a live search, no unsatisfiable dep, and no
    // surviving slot conflict or orphan blocker. An already-recorded cycle means
    // the demotion did not break it -- settle into the report instead of retrying.
    // Budget-free; every retry strictly grows the map, so the search terminates.
    if !(ctx.backtrack_max > 0
        && !has_nvc
        && pass.slot_conflicts.is_empty()
        && pass.orphan_blockers.is_empty())
    {
        return None;
    }
    let scheduled = !grown.cycle_break.is_empty();
    let cpv_cycles: Vec<Vec<String>> = if scheduled {
        // The pass after a scheduled cycle break: judge the graph with the
        // transient instances already applied, so a broken cycle is settled
        // instead of rescheduled.
        let mut rewritten = pass.entries.clone();
        apply_cycle_break(&mut rewritten, &grown.cycle_break, config, ctx.root);
        let remaining = remaining_cycles(&rewritten, ctx.root);
        if remaining.is_empty() {
            return None;
        }
        remaining
    } else {
        let cycles = find_restart_cycles(
            &pass.entries,
            &pass.edge_kind_map,
            ctx.root,
            ctx.cross_root(),
            &grown.circular_dependency,
        );
        if cycles.is_empty() {
            if !ctx.cycle_break {
                return None;
            }
            // A self-build dependency is not an adjacency pair in
            // `find_restart_cycles`; the hard-cycle finder sees it.
            let hard = find_hard_cycles(FindHardCyclesArgs {
                entries: &pass.entries,
                edge_kind_map: &pass.edge_kind_map,
                root: ctx.root,
                running_root: ctx.cross_root(),
                circular: &grown.circular_dependency,
                top_level_atoms: ctx.atoms,
                onlydeps: ctx.onlydeps,
            });
            if hard.is_empty() {
                return None;
            }
            hard
        } else {
            // Node-identity keys (Portage's package-object keying): a both-roots cp
            // reusing an already-recorded node in the *other* root is a new edge,
            // not an unsolved cycle.
            let unsolved = cycles.iter().flatten().any(|&idx| {
                grown.circular_dependency.contains_key(&(
                    pass.entries[idx].targets_running_root,
                    pass.entries[idx].category.clone(),
                    pass.entries[idx].package.clone(),
                ))
            });
            if !unsolved {
                for cycle in &cycles {
                    for (i, &idx) in cycle.iter().enumerate() {
                        // Portage's rotation: each node's in-cycle dependency is
                        // `cycle[-1]` for index 0, `cycle[index-1]` otherwise.
                        let child = &pass.entries[cycle[(i + cycle.len() - 1) % cycle.len()]];
                        let parent = &pass.entries[idx];
                        // Merge-bound by construction, so the version is never empty in
                        // practice; skip belt-and-braces (M1): an empty version would
                        // build a `cat/pkg-` candidate no atom matches.
                        let Some(child_version) = merge_bound_version(&child.outcome).cloned()
                        else {
                            continue;
                        };
                        if child_version.is_empty() {
                            continue;
                        }
                        let record = CircularDepChild {
                            category: child.category.clone(),
                            package: child.package.clone(),
                            version: child_version,
                            slot: child.slot.clone(),
                            sub_slot: child.sub_slot.clone(),
                        };
                        let bucket = grown
                            .circular_dependency
                            .entry((
                                parent.targets_running_root,
                                parent.category.clone(),
                                parent.package.clone(),
                            ))
                            .or_default();
                        if !bucket.contains(&record) {
                            bucket.push(record);
                        }
                    }
                }
                return Some(PassDecision::Feedback(BacktrackFeedback::Circular {
                    params: Box::new(std::mem::take(grown)),
                }));
            }
            cycles
                .iter()
                .filter_map(|cycle| {
                    cycle
                        .iter()
                        .map(|&i| merge_bound_cpv(&pass.entries[i]))
                        .collect::<Option<Vec<_>>>()
                })
                .filter(|c| !c.is_empty())
                .collect()
        }
    };
    if cpv_cycles.is_empty() {
        return None;
    }
    // `||` adjustment did not break the cycle: try the cycle solvers in
    // the order the options select.
    // Portage: depgraph.py, _serialize_tasks (attempt order)
    // Charter 2a: when the automatic bootstrap can break the cycle, leave it
    // for assemble_result's maybe_bootstrap instead of recording a permanent
    // autounmask USE change or an older-version mask. Keep both available
    // when the user explicitly chose --cycle-break (either value).
    if !ctx.cycle_break && !ctx.cycle_break_explicit {
        let hard = find_hard_cycles(FindHardCyclesArgs {
            entries: &pass.entries,
            edge_kind_map: &pass.edge_kind_map,
            root: ctx.root,
            running_root: ctx.cross_root(),
            circular: &grown.circular_dependency,
            top_level_atoms: ctx.atoms,
            onlydeps: ctx.onlydeps,
        });
        if !hard.is_empty() {
            let mut probe = pass.clone();
            if crate::resolve::bootstrap::maybe_bootstrap(ctx, config, &mut probe, &hard) {
                return None;
            }
        }
    }
    let attempt_order: &[u8] = if ctx.cycle_break {
        // Build twice rather than change USE for good.
        &[0, 1, 2]
    } else {
        &[2, 0]
    };
    let index_cycles: Vec<Vec<usize>> = cpv_cycles
        .iter()
        .map(|cpvs| {
            cpvs.iter()
                .filter_map(|cpv| {
                    pass.entries.iter().position(|e| {
                        e.cycle_use_changes.is_none()
                            && merge_bound_cpv(e).as_deref() == Some(cpv.as_str())
                    })
                })
                .collect::<Vec<_>>()
        })
        .filter(|c| !c.is_empty())
        .collect();
    let mut use_solved = false;
    let mut solved = false;
    for attempt in attempt_order {
        match attempt {
            0 => {
                if solve_cycle_with_older_version(ctx, config, pass, grown, &index_cycles) {
                    solved = true;
                    break;
                }
            }
            1 => {
                if schedule_cycle_break(ScheduleCycleBreakArgs {
                    ctx,
                    config,
                    pass,
                    grown,
                    cycles: &cpv_cycles,
                }) {
                    solved = true;
                    break;
                }
            }
            _ => {
                if solve_cycle_with_use_changes(ctx, config, pass, grown, &index_cycles) {
                    use_solved = true;
                    solved = true;
                    break;
                }
            }
        }
    }
    if solved {
        if use_solved && !ctx.autounmask_backtrack_enabled {
            pass.cycle_solved_by_use = true;
            return Some(PassDecision::Settle {
                params: Box::new(std::mem::take(grown)),
            });
        }
        return Some(PassDecision::Feedback(BacktrackFeedback::Config {
            params: Box::new(std::mem::take(grown)),
        }));
    }
    None
}
