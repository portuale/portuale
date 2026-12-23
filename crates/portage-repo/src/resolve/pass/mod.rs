//! One resolver pass over the graph.

use crate::*;
use std::ops::ControlFlow;

mod assemble_pass;
mod candidate_pool;
mod changed_deps_report;
mod collect_pass_blockers;
mod enqueue_deps;
mod enqueue_graphed;
mod entry_fetch;
mod entry_use_display;
mod entry_use_flags;
mod existing_slot;
mod finish_required_by;
mod finish_slot_conflicts;
mod graph_entry;
mod graph_resolved;
mod initial_outcome;
mod outcome_fallbacks;
mod parent_record;
mod parent_use_flip;
mod pop_queue_item;
mod prepare_atom;
mod resolve_outcome;
mod resolved_version;
mod seed_queue;
mod slot_conflicts;
mod step_queue_item;
mod top_level_unsatisfied;
mod unresolved_dep;
pub(crate) use assemble_pass::*;
pub(crate) use candidate_pool::*;
pub(crate) use changed_deps_report::*;
pub(crate) use collect_pass_blockers::*;
pub(crate) use enqueue_deps::*;
pub(crate) use enqueue_graphed::*;
pub(crate) use entry_fetch::*;
pub(crate) use entry_use_display::*;
pub(crate) use entry_use_flags::*;
pub(crate) use existing_slot::*;
pub(crate) use finish_required_by::*;
pub(crate) use finish_slot_conflicts::*;
pub(crate) use graph_entry::*;
pub(crate) use graph_resolved::*;
pub(crate) use initial_outcome::*;
pub(crate) use outcome_fallbacks::*;
pub(crate) use parent_record::*;
pub(crate) use parent_use_flip::*;
pub(crate) use pop_queue_item::*;
pub(crate) use prepare_atom::*;
pub(crate) use resolve_outcome::*;
pub(crate) use resolved_version::*;
pub(crate) use seed_queue::*;
pub(crate) use slot_conflicts::*;
pub(crate) use step_queue_item::*;
pub(crate) use top_level_unsatisfied::*;
pub(crate) use unresolved_dep::*;

/// One full BFS walk over the current `bp` (Phase A3). Takes `&bp`, never
/// `&mut bp`: flips record into the pass-local overlay, which `collect_feedback`
/// and the driver fold into `bp` before deciding. The `REQUIRED_USE` early-`Err`
/// is the only failure mode.
pub(crate) fn run_pass(
    ctx: &ResolveCtx,
    bp: &BacktrackParams,
    first_pass: bool,
) -> Result<PassResult, Error> {
    // The effective config for this pass (cloned out of `bp`, so only `&bp`
    // is borrowed here).
    let config_owned: Option<portage_profile::Config> = bp.backtrack_config.clone();
    let config: &portage_profile::Config = config_owned.as_ref().unwrap_or(ctx.config);
    // A pass is resolution work, whatever the previous pass's assembly left.
    if let Some(progress) = &ctx.progress {
        progress.set_phase(portage_util::Phase::Resolve);
    }
    let _span = portage_util::profile::span(format!("run_pass first={first_pass}"));
    // Only the resolve's own config is fixed across passes; an autounmask
    // `backtrack_config` is a fresh clone, so those passes bypass the memo.
    let _pool_scope = bp.backtrack_config.is_none().then(|| {
        crate::resolve::pool_memo::enter(&ctx.pool_memo, ctx.config, &ctx.repos, &ctx.local_binpkg)
    });
    let mut state = PassState::default();
    // Walk-long installed-metadata overlay: the ctx map moves into the pass
    // state and back at every exit (normal and `?`), so all passes share one
    // memo with no signature churn. Restoring on `?` matters: a failed pass
    // retries on the same ctx.
    {
        let mut guard = ctx.installed_meta_memo.borrow_mut();
        std::mem::swap(&mut state.installed_meta_memo, &mut guard);
    }
    let restore_memo = |ctx: &ResolveCtx<'_>, state: &mut PassState| {
        let mut guard = ctx.installed_meta_memo.borrow_mut();
        std::mem::swap(&mut state.installed_meta_memo, &mut guard);
    };
    // Pass-constant: `bp` is never mutated mid-walk (only the overlay).
    // Stale pre-skip wants die here, so every `||` re-pops against the
    // post-skip graph instead of vetoing the retry.
    // Portage: depgraph.py, _backtrack_depgraph.
    let union_constraints =
        drop_stale_positives(bp.union_constraints(), ctx.gate(), ctx.root, config);
    // Running-root atoms read their own pins.
    let running_constraints = ctx.cross_root().map(|running| {
        drop_stale_positives(bp.running_union_constraints(), ctx.gate(), running, config)
    });
    if resolver_debug() && first_pass {
        for a in ctx.atoms {
            resolver_trace::tr!("\n      Arg: {a}\n     Atom: {a}\n");
        }
    }
    seed_queue(
        ctx,
        &mut state,
        bp,
        &greedy_slot_atoms(GreedySlotsArgs {
            ctx,
            config,
            union_constraints: &union_constraints,
        }),
    );
    state.seeds_left = state.queue.len();

    let pprovided_refs: Vec<&str> = config.package_provided.iter().map(String::as_str).collect();

    // Portage pops its `_dep_stack` LIFO, so the last argument's whole subtree
    // walks before the previous argument's deps are looked at; a FIFO queue
    // would interleave the subtrees. Children each seed enqueues drain as one
    // block, in seed order. Portage: depgraph.py, _create_graph
    loop {
        let ControlFlow::Continue(QueueItem {
            atom: current_atom,
            depth,
            owner,
            owner_version,
            owner_targets_running_root: item_owner_targets_running_root,
            unevaluated: unevaluated_atom,
            targets_running_root: item_targets_running_root,
            buildtime_hard,
            from_disjunction,
        }) = pop_queue_item(&mut state, ctx)
        else {
            // Plain queue and held seed blocks drained: resolve one deferred
            // `||` entry against the graph as it stands, like Portage popping
            // `_dep_disjunctive_stack` only when `_dep_stack` is empty. An
            // empty stack too means the walk is done.
            // Portage: depgraph.py, _create_graph
            state.expanding_owner_version = None;
            if !pop_disjunction(PopDisjunctionArgs {
                state: &mut state,
                ctx,
                config,
                bp,
                union_constraints: &union_constraints,
            }) {
                break;
            }
            continue;
        };
        state.expanding_owner_version = owner_version;
        match step_queue_item(StepQueueItemArgs {
            current_atom,
            owner: &owner,
            unevaluated_atom: &unevaluated_atom,
            depth,
            item_owner_targets_running_root,
            item_targets_running_root,
            buildtime_hard,
            from_disjunction,
            first_pass,
            ctx,
            config,
            bp,
            union_constraints: running_constraints
                .as_ref()
                .filter(|_| item_targets_running_root)
                .unwrap_or(&union_constraints),
            pprovided_refs: &pprovided_refs,
            state: &mut state,
        }) {
            Ok(cf) => {
                if cf.is_break() {
                    continue;
                }
            }
            Err(e) => {
                restore_memo(ctx, &mut state);
                return Err(e);
            }
        }
    }

    // `.get()`, not `.remove()`: several entries can share one `(category,
    // package)` (one per slot), and every one needs the same `required_by`.
    // A `.remove()` left all but the first with an empty list, which `--tree`
    // dropped to its flush-left net. Unkeyed entries keep their built
    // `required_by` (a `--root-deps` build entry names its requester itself).
    finish_required_by(&mut state, ctx);

    // The direct solve runs on the walked graph before the blocker phases
    // (Portage solves first, then validates). One joint record per slot, so
    // the solver keeps the jointly-satisfying version; removals ride
    // `skipped_updates` to the renderer.
    finish_slot_conflicts(&mut state, ctx, config, bp);

    // The all-installed-packages blocker collection runs after the graph is
    // complete and before classification; `--nodeps` is its only early exit.
    // Portage: depgraph.py.
    let blockers_span = portage_util::profile::span("collect_pass_blockers");
    // Which requested packages are left out depends on the chosen `||` edges.
    if ctx.onlydeps {
        mark_walk_or_choices(&mut state.entries, &state.walk_or_choices);
    }
    let orphan_blockers = collect_pass_blockers(ctx, config, &union_constraints, &mut state, bp);
    drop(blockers_span);

    restore_memo(ctx, &mut state);
    assemble_pass_result(ctx, state, orphan_blockers)
}
