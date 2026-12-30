//! The installed state of each root, read apart when the running root differs
//! from the target root.

use crate::resolve::feedback::*;
use portage_profile::Config;
use std::borrow::Cow;

/// The entries of one root. A single-root run has only target entries and
/// gets them back unchanged.
pub(crate) fn entries_of_root<'e>(
    ctx: &ResolveCtx<'_>,
    entries: &'e [GraphEntry],
    running: bool,
) -> Cow<'e, [GraphEntry]> {
    if ctx.cross_root().is_none() {
        return Cow::Borrowed(entries);
    }
    Cow::Owned(
        entries
            .iter()
            .filter(|e| e.targets_running_root == running)
            .cloned()
            .collect(),
    )
}

/// The entries the target root's installed packages may be compared with:
/// what `--onlydeps` leaves out is not going to be there.
pub(crate) fn target_entries<'e>(
    ctx: &ResolveCtx<'_>,
    entries: &'e [GraphEntry],
) -> Cow<'e, [GraphEntry]> {
    let entries = entries_of_root(ctx, entries, false);
    if !ctx.onlydeps {
        return entries;
    }
    let mut index = 0..entries.len();
    let mut merged = entries.clone().into_owned();
    merged.retain(|_| {
        !index
            .next()
            .is_some_and(|i| onlydeps_leaves_out(&entries, i, &ctx.top_level_cps))
    });
    Cow::Owned(merged)
}

/// The installed packages of the running root that the pass's running entries
/// and the running root's required sets reach.
fn running_consumers(
    ctx: &ResolveCtx<'_>,
    running_root: &Path,
    entries: &[GraphEntry],
) -> HashSet<(String, String)> {
    let mut seeds: Vec<String> = entries
        .iter()
        .map(|e| format!("{}/{}", e.category, e.package))
        .chain(ctx.config.running_seed_atoms.iter().cloned())
        .collect();
    seeds.sort();
    seeds.dedup();
    running_graph(ctx, running_root).reachable(&seeds, &[])
}

/// The running root's installed index, built on first use.
fn running_graph<'c>(ctx: &'c ResolveCtx<'_>, running_root: &Path) -> &'c InstalledReachability {
    ctx.running_installed_graph
        .get_or_init(|| InstalledReachability::for_run(running_root, ctx.with_bdeps))
}

/// Adds to the running root's replace set the running-root consumers whose
/// built `:=` binding this pass leaves stale. Returns whether it grew.
// Portage: depgraph.py, _slot_operator_trigger_reinstalls (keyed by root)
pub(crate) fn file_running_rebuilds(
    pass: &PassResult,
    ctx: &ResolveCtx<'_>,
    grown: &mut BacktrackParams,
    config: &Config,
) -> bool {
    let Some(running_root) = ctx.cross_root() else {
        return false;
    };
    let entries = entries_of_root(ctx, &pass.entries, true);
    if entries.is_empty() {
        return false;
    }
    let reachable = running_consumers(ctx, running_root, &entries);
    // An installed parent whose built dep a newer child in the tree re-binds:
    // the walk kept both installed, so only the update probe files them.
    let probed = if ctx.update {
        installed_parent_update_probe(InstalledParentUpdateProbeArgs {
            root: running_root,
            config,
            entries: &entries,
            with_bdeps: ctx.with_bdeps,
            excluded: ctx.excluded,
            masked: &grown.runtime_pkg_mask,
            installed: running_graph(ctx, running_root),
            live: &reachable,
            walked: &reachable,
            top_level_atoms: &HashSet::new(),
            update: ctx.update,
            gate: ctx.gate(),
        })
    } else {
        BTreeSet::new()
    };
    let mut grew = false;
    for cp in probed {
        if !grown.running_replace_installed.contains_key(&cp) {
            grown.probe_replaced.insert(cp.clone());
            grown.running_replace_installed.insert(cp, BTreeSet::new());
            grew = true;
        }
    }
    let already: BTreeSet<(String, String)> =
        grown.running_replace_installed.keys().cloned().collect();
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        effective: Some(ctx.effective_deps()),
        root: running_root,
        entries: &entries,
        reachable: &reachable,
        scope: Some(&reachable),
        walked_installed: &installed_walked_cps(&pass.installed_walked),
        already: &already,
        undone: &BTreeSet::new(),
        with_bdeps: ctx.with_bdeps,
        update: ctx.update,
        top_level_cps: &HashSet::new(),
        top_level_atoms: &HashSet::new(),
        excluded: ctx.excluded,
        config,
        gate: ctx.gate(),
        empty: ctx.empty,
        usepkg: ctx.usepkg,
        tree_pin_refuses: false,
        dropped: &HashSet::new(),
    });
    let mut scheduled = scan.scheduled;
    // The update probe's forcing half, for a child the walk left installed.
    let (force_consumers, forced) =
        slot_operator_update_force_scan(SlotOperatorUpdateForceScanArgs {
            effective: Some(ctx.effective_deps()),
            root: running_root,
            config,
            entries: &entries,
            reachable: &reachable,
            already: &scheduled,
            undone: &BTreeSet::new(),
            with_bdeps: ctx.with_bdeps,
            update: ctx.update,
            top_level_cps: &HashSet::new(),
            excluded: ctx.excluded,
            gate: ctx.gate(),
        });
    grown.probe_replaced.extend(force_consumers.iter().cloned());
    scheduled.extend(force_consumers);
    grew |= !forced.is_subset(&grown.running_forced_upgrade);
    grown.running_forced_upgrade.extend(forced);
    for cp in scheduled {
        let slots = scan.slots.get(&cp).cloned().unwrap_or_default();
        match grown.running_replace_installed.get_mut(&cp) {
            // An empty set already means any slot.
            Some(known) if known.is_empty() => {}
            Some(known) if slots.is_empty() => {
                known.clear();
                grew = true;
            }
            Some(known) => {
                let before = known.len();
                known.extend(slots);
                grew |= known.len() != before;
            }
            None => {
                grown.running_replace_installed.insert(cp, slots);
                grew = true;
            }
        }
    }
    grew
}

/// Pins the atoms the running root's installed consumers record against a
/// running-root upgrade, and restarts when there is a new one.
// Portage: depgraph.py, _slot_operator_check_reverse_dependencies (keyed by root)
pub(crate) fn step_running_reverse_pins(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    grown: &mut BacktrackParams,
) -> Option<PassDecision> {
    let running_root = ctx.cross_root()?;
    let entries = entries_of_root(ctx, &pass.entries, true);
    if entries.is_empty() {
        return None;
    }
    let reachable = running_consumers(ctx, running_root, &entries);
    let (enforced, ..) = reverse_dependency_scan(ReverseDependencyConstraintsArgs {
        root: running_root,
        entries: &entries,
        with_bdeps: ctx.with_bdeps,
        excluded: ctx.excluded,
        hard_want: &pass.slot_want,
        reachable: &reachable,
        dynamic_deps: ctx.dynamic_deps,
        ignore_built_slot_operator_deps: ctx.ignore_built_slot_operator_deps,
        top_level_cps: &HashSet::new(),
        world_reachable: &reachable,
        report_reachable: &HashSet::new(),
        config: ctx.config,
        complete: true,
        portage_complete: true,
        installed_walked: &pass.installed_walked,
        update: ctx.update,
        selective: ctx.selective && !ctx.empty,
        backtrack_allowed: ctx.backtrack_max > 0,
        arg_atoms: &[],
        root_deps_running_root: None,
        gate: ctx.gate(),
    });
    let mut grew = false;
    for pin in enforced
        .iter()
        .filter(|p| !pin_is_build_time_only(running_root, p))
    {
        grew |= grown
            .running_constraints
            .entry(pin.cp.clone())
            .or_default()
            .insert(slot_scoped_pin_atom(running_root, &entries, pin));
    }
    grew.then(|| {
        PassDecision::Feedback(BacktrackFeedback::RevDep {
            params: Box::new(std::mem::take(grown)),
        })
    })
}
