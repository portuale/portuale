//! Restart: a built parent's build-time dep merged this run.

use crate::resolve::feedback::*;
use std::collections::BTreeSet;

/// The built parents one `--rebuild-if-*` pass names: walked parents behind
/// a merged build-time dep, plus the required-set closure parents the walk
/// did not record as entries.
fn rebuild_if_fresh_parents(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    already: &BTreeSet<(String, String)>,
) -> BTreeSet<(String, String)> {
    let running_root = ctx.root_deps_running_root.unwrap_or(ctx.root);
    let mut fresh = rebuild_if_restart_parents(RebuildIfRestartParentsArgs {
        root: ctx.root,
        running_root,
        entries: &pass.entries,
        already,
        unbuilt: ctx.rebuild_if_unbuilt,
        new_rev: ctx.rebuild_if_new_rev,
        new_ver: ctx.rebuild_if_new_ver,
        rebuild_exclude: ctx.rebuild_exclude,
        rebuild_ignore: ctx.rebuild_ignore,
    });
    let reachable = ctx.live_slot_op_reachable(&pass.entries);
    fresh.extend(rebuild_if_closure_parents(RebuildIfClosureParentsArgs {
        root: ctx.root,
        running_root,
        entries: &pass.entries,
        reachable: &reachable,
        already,
        unbuilt: ctx.rebuild_if_unbuilt,
        new_rev: ctx.rebuild_if_new_rev,
        new_ver: ctx.rebuild_if_new_ver,
        rebuild_exclude: ctx.rebuild_exclude,
        rebuild_ignore: ctx.rebuild_ignore,
    }));
    fresh
}

/// Restart: a built parent's build-time dep merged this run.
pub(crate) fn step_rebuild_if_restart(
    has_nvc: bool,
    ctx: &ResolveCtx<'_>,
    pass: &mut PassResult,
    grown: &mut BacktrackParams,
) -> Option<PassDecision> {
    // Portage: depgraph.py, _rebuild_config.trigger_rebuilds + the
    // `_need_restart` outer loop. A pass that merged a build-time dep of a
    // reached built parent restarts with that parent seeded as a forced
    // source rebuild instead of settling, so the parent's own deps re-resolve.
    // The seed set only ever grows, and seeded parents never re-fire, so the
    // search terminates. With `--backtrack=0` no restart is allowed, so the
    // needed rebuild is refused with a message. Fires only on an
    // otherwise-clean pass: conflicts and misses take their own feedback
    // arms first, exactly as Portage returns before `trigger_rebuilds`.
    if !has_nvc
        && pass.slot_conflicts.is_empty()
        && !ctx.nodeps
        && (ctx.rebuild_if_unbuilt || ctx.rebuild_if_new_rev || ctx.rebuild_if_new_ver)
    {
        let fresh = rebuild_if_fresh_parents(ctx, pass, &grown.rebuild_if_replace_installed);
        let new_parents: Vec<(String, String)> = fresh
            .into_iter()
            .filter(|cp| !grown.rebuild_if_replace_installed.contains(cp))
            .collect();
        if !new_parents.is_empty() {
            if ctx.backtrack_max == 0 {
                let names: Vec<String> = new_parents
                    .iter()
                    .map(|(cat, pkg)| format!("{cat}/{pkg}"))
                    .collect();
                pass.rebuild_if_refusal = Some(format!(
                    "\n!!! --rebuild-if-* needs a restart to rebuild {}, but --backtrack=0 allows none.\n!!! Remove --backtrack=0 or add --rebuild-exclude for that package to continue.\n",
                    names.join(", ")
                ));
                return None;
            }
            grown.rebuild_if_replace_installed.extend(new_parents);
            return Some(PassDecision::Feedback(BacktrackFeedback::Config {
                params: Box::new(std::mem::take(grown)),
            }));
        }
    }
    None
}
