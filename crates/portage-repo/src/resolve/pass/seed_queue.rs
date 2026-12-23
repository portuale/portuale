//! Seed the walk queue with the top-level and auto-replace atoms.

use crate::resolve::pass::*;
use crate::resolve::rev_dep_or::seed_trace_enabled;

/// Seed the walk queue with the top-level and auto-replace atoms, plus the
/// greedy installed-slot atoms (`greedy`), which resolve after the arguments
/// that produced them.
pub(crate) fn seed_queue(
    ctx: &ResolveCtx<'_>,
    state: &mut PassState,
    bp: &BacktrackParams,
    greedy: &[String],
) {
    for a in ctx.atoms.iter().rev() {
        // A top-level atom has no parent to flip a flag on, so no unevaluated
        // form (Portage never suggests a parent-flag fix for one either).
        // Reversed declaration order: Portage feeds same-level atoms through a
        // stack, so the last declared resolves first; selection reuses an
        // already-graphed satisfier, making order visible.
        state.queue.push_back(QueueItem {
            atom: a.clone(),
            depth: 0,
            owner: None,
            owner_version: None,
            owner_targets_running_root: false,
            unevaluated: None,
            targets_running_root: false,
            buildtime_hard: false,
            from_disjunction: false,
        });
    }
    // The greedy installed-slot atoms ride as roots after the user args: one
    // `cp:slot` per installed slot below the best match, like Portage's
    // appended `AtomArg`s. `depth: 0` keeps them arguments (Portage's greedy
    // atoms reset depth through the same `DependencyArg`).
    // Portage: depgraph.py, select_files
    for g in greedy {
        state.queue.push_back(QueueItem {
            atom: g.clone(),
            depth: 0,
            owner: None,
            owner_version: None,
            owner_targets_running_root: false,
            unevaluated: None,
            targets_running_root: false,
            buildtime_hard: false,
            from_disjunction: false,
        });
    }
    // The slot-operator auto-replace set rides as root nodes after the user args
    // (which is why the rebuilt consumer's deps re-walk at all). `owner: None`
    // mirrors a set arg having no parent; `depth: 1` keeps them out of `--deep`
    // accounting and the `(Argument)` puller line.
    // Portage: depgraph.py, _gen_reinstall_sets; _eliminate_rebuilds rule 5
    for atom in bp.replace_seed_atoms() {
        state.queue.push_back(QueueItem {
            atom,
            depth: 1,
            owner: None,
            owner_version: None,
            owner_targets_running_root: false,
            unevaluated: None,
            targets_running_root: false,
            buildtime_hard: false,
            from_disjunction: false,
        });
    }
    // The running root's replace set, resolved in the running root.
    for atom in bp.running_seed_atoms() {
        state.queue.push_back(QueueItem {
            atom,
            depth: 1,
            owner: None,
            owner_version: None,
            owner_targets_running_root: false,
            unevaluated: None,
            targets_running_root: true,
            buildtime_hard: false,
            from_disjunction: false,
        });
    }
    // The `--rebuild-if-*` restart parents ride the same internal-arg shape:
    // no parent, out of `--deep` accounting, never an `(Argument)` puller.
    // Portage: depgraph.py, _gen_reinstall_sets (`__auto_rebuild__`,
    // `force_reinstall=True`, `reset_depth=False`).
    for (cat, pkg) in &bp.rebuild_if_replace_installed {
        state.queue.push_back(QueueItem {
            atom: format!("{cat}/{pkg}"),
            depth: 1,
            owner: None,
            owner_version: None,
            owner_targets_running_root: false,
            unevaluated: None,
            targets_running_root: false,
            buildtime_hard: false,
            from_disjunction: false,
        });
    }
    // The probe's upgraded child rides the same auto set, seeded at the exact
    // candidate the probe chose (Portage's `abi_reinstalls`).
    let target = bp.live_forced_upgrades().map(|cpv| (cpv, false));
    let running = bp.live_running_forced_upgrades().map(|cpv| (cpv, true));
    for ((cat, pkg, ver), targets_running_root) in target.chain(running) {
        state.queue.push_back(QueueItem {
            atom: format!("={cat}/{pkg}-{ver}"),
            depth: 1,
            owner: None,
            owner_version: None,
            owner_targets_running_root: false,
            unevaluated: None,
            targets_running_root,
            buildtime_hard: false,
            from_disjunction: false,
        });
    }
    // A new-style virtual's fall-through `||` arm rides as the virtual's own
    // dep (Portage's `_expand_new_virtuals` attributes expanded atoms to the
    // virtual), seeded at the arm the post-upgrade graph selects so the next
    // walk merges it. A seed whose guard-demotion input was
    // transient never rides: when every recorded demoter is masked in this
    // pass's backtrack state, the demotion input is gone and the installed
    // arm it held down survives Portage's post-skip re-resolution instead
    // (dep_check.py :636-655/:599-616) -- queueing the arm would merge where
    // Portage holds the binding. A seed with no demoters has no
    // transient input and always rides. The verdict comes from the existing
    // mask state, never a new walk.
    // Portage: dep_check.py, dep_zapdeps.
    for seed in &bp.virtual_expansion_seeds {
        if !seed.demoters.is_empty()
            && seed
                .demoters
                .iter()
                .all(|(cat, pkg, ver)| demoter_masked(bp, cat, pkg, ver))
        {
            if seed_trace_enabled() {
                eprintln!(
                    "SEED skip virtual={}/{} seed={} demoters={:?} masked",
                    seed.owner.0, seed.owner.1, seed.atom, seed.demoters
                );
            }
            continue;
        }
        state.queue.push_back(QueueItem {
            atom: seed.atom.clone(),
            depth: 1,
            owner: Some((seed.owner.0.clone(), seed.owner.1.clone())),
            owner_version: Some(seed.owner.2.clone()),
            owner_targets_running_root: false,
            unevaluated: None,
            targets_running_root: false,
            buildtime_hard: false,
            from_disjunction: false,
        });
    }
}

/// Whether the backtrack state masks `cat/pkg-ver`: the higher-in-slot node
/// is skipped, so a seed committed under its guard-demotion no longer has
/// a demotion input. Exact `!=cpv` hit only (the
/// `check_runtime_pkg_mask` precedent); a `[binary]`-marked negative masks a
/// binary candidate, never a demoter version.
fn demoter_masked(bp: &BacktrackParams, cat: &str, pkg: &str, ver: &str) -> bool {
    bp.runtime_pkg_mask
        .get(&(cat.to_string(), pkg.to_string()))
        .is_some_and(|bucket| {
            bucket
                .iter()
                .any(|m| m.neg == format!("!={cat}/{pkg}-{ver}"))
        })
}
