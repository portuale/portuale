//! Portage's `_serialize_tasks` merge-order scheduler over a typed digraph.
//!
//! Portage's scheduler is not a topological sort: it is a repeated "pop every
//! currently-eligible leaf" loop over edges carrying a `DepPriority`, with a
//! priority-relaxation ladder, a `_merge_order_bias` pre-sort, and an
//! `asap_nodes` fast path for freshly-unblocked `PDEPEND` children.
//! Portage: _emerge/depgraph.py, _serialize_tasks
//!
//! The graph holds only the forward transitive closure of the merge-bound
//! packages, which reproduces Portage's merge list exactly (see notes).
//!
//! The selection loop runs over an incrementally-maintained leaf frontier
//! (`SerializeFrontier`, a port of `_serialize_frontier.py`); the frontier
//! is pure plumbing, identical with it on or off (pinned by unit tests).

use std::cmp::Reverse;

mod alt_edges;
mod build;
mod cycles;
mod debug;
mod digraph;
mod installed_closure;
mod prelude;
mod priority;
mod replay;
mod select_nodes;
mod tree_display;

#[cfg(test)]
mod tests;

pub use alt_edges::*;
pub(crate) use build::*;
pub(crate) use cycles::*;
pub(crate) use debug::*;
pub(crate) use digraph::*;
pub use installed_closure::*;
pub(crate) use prelude::*;
pub use priority::*;
pub(crate) use replay::*;
pub(crate) use select_nodes::*;
pub use tree_display::*;

use std::collections::{BinaryHeap, HashMap, HashSet};

use std::path::Path;

use crate::{
    BlockerSatisfiedBy, CircularDepChild, GraphEntry, PretendOutcome, RepoConfig, RootCp,
    all_installed_packages, read_vdb_flag_set, read_vdb_slot,
};

/// The version a `GraphEntry` resolves to, whatever its outcome.
pub(crate) fn entry_version(e: &GraphEntry) -> Option<&str> {
    match &e.outcome {
        PretendOutcome::New { version }
        | PretendOutcome::Reinstall { version, .. }
        | PretendOutcome::AlreadyInstalled { version }
        | PretendOutcome::Uninstall { version } => Some(version),
        PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => Some(to),
        PretendOutcome::NoVisibleCandidate => None,
    }
}

/// Total order on optional versions: a missing or unparseable version sorts
/// before every parseable one (two of those by text), the rest by `vercmp`.
pub(crate) fn version_order(a: Option<&str>, b: Option<&str>) -> std::cmp::Ordering {
    fn valid(v: Option<&str>) -> Option<&str> {
        v.filter(|v| portage_versions::ververify(v))
    }
    match (valid(a), valid(b)) {
        (Some(x), Some(y)) => portage_versions::vercmp(x, y).map_or(x.cmp(y), |o| o.cmp(&0)),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => a.unwrap_or("").cmp(b.unwrap_or("")),
    }
}

/// Arguments of [`serialize_merge_order`].
pub(crate) struct SerializeMergeOrderArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) top_level_atoms: &'a [String],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) implicit_system_deps: bool,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) dynamic_deps: bool,
    pub(crate) circular: &'a HashMap<RootCp, Vec<CircularDepChild>>,
}

/// Build the digraph, prune and bias it, schedule it, and weave portuale's own
/// non-merge-bound entries back in. Returns a permutation of `0..entries.len()`.
/// `implicit_system_deps` gates the bias re-sort only.
pub(crate) fn serialize_merge_order(args: SerializeMergeOrderArgs<'_>) -> (Vec<usize>, Vec<usize>) {
    let SerializeMergeOrderArgs {
        entries,
        top_level_atoms,
        config,
        root,
        implicit_system_deps,
        repos,
        dynamic_deps,
        circular,
    } = args;
    let (ext, mut g, real_n, discovery_rank) = schedule_graph(ScheduleGraphArgs {
        entries,
        top_level_atoms,
        config,
        root,
        implicit_system_deps,
        repos,
        dynamic_deps,
        circular,
    });
    let entries: &[GraphEntry] = &ext;

    debug_dump_graph(&g, entries, top_level_atoms, root);

    // Post-prune, biased insertion order: the stable-sort tie-break.
    if mo_sel_enabled() {
        let nodes: Vec<String> = g
            .order
            .iter()
            .map(|&i| mo_sel_cpv(&entries[i], g.installed[i]))
            .collect();
        eprintln!("MO_ORDER count={} {}", nodes.len(), nodes.join(" "));
    }

    let _span = portage_util::profile::span("serialize_merge_order select_nodes");
    let scheduled: Vec<usize> = select_nodes(&mut g, entries, root, None)
        .into_iter()
        .filter(|&i| i < real_n)
        .collect();

    // Nomerge nodes keep their scheduled position (portuale displays them);
    // only entries the scheduler never saw are woven back in, each on its own
    // unbiased discovery rank.
    let scheduled = weave_scheduled_leftovers(&scheduled, real_n, &discovery_rank);
    // Pre-bias insertion order over the caller's indices (synthetics filtered above).
    (scheduled, discovery_rank[..real_n].to_vec())
}

/// Arguments of [`schedule_graph`].
struct ScheduleGraphArgs<'a> {
    entries: &'a [GraphEntry],
    top_level_atoms: &'a [String],
    config: &'a portage_profile::Config,
    root: &'a Path,
    implicit_system_deps: bool,
    repos: &'a [RepoConfig],
    dynamic_deps: bool,
    circular: &'a HashMap<RootCp, Vec<CircularDepChild>>,
}

/// Installed-dependency closure, `build_digraph`, the nomerge-root prune and
/// `_merge_order_bias`. Diagnostics stay with the flat caller, not here.
fn schedule_graph(args: ScheduleGraphArgs<'_>) -> (Vec<GraphEntry>, Digraph, usize, Vec<usize>) {
    let ScheduleGraphArgs {
        entries,
        top_level_atoms,
        config,
        root,
        implicit_system_deps,
        repos,
        dynamic_deps,
        circular,
    } = args;
    let real_n = entries.len();
    // Complete mode (a merge changes an installed package): supply installed trees.
    // Synthetic nodes get indices `>= real_n` and are filtered out below.
    let complete = entries.iter().any(|e| {
        matches!(
            e.outcome,
            PretendOutcome::Reinstall { .. }
                | PretendOutcome::Upgrade { .. }
                | PretendOutcome::Downgrade { .. }
        ) || (matches!(e.outcome, PretendOutcome::New { .. }) && e.new_slot)
    });
    let mut ext = entries.to_vec();
    add_installed_dependency_closure(AddInstalledDependencyClosureArgs {
        entries: &mut ext,
        root,
        repos,
        system_atoms: &config.system_packages,
        virtuals_only: !complete,
        dynamic_deps,
    });
    let entries: &[GraphEntry] = &ext;
    let n = entries.len();

    let mut g = build_digraph(entries, top_level_atoms, root, circular);
    // Unbiased discovery rank, kept before the bias re-sort.
    let mut discovery_rank = vec![0usize; n];
    for (pos, &i) in g.order.iter().enumerate() {
        discovery_rank[i] = pos;
    }

    debug_dump_graph(&g, entries, top_level_atoms, root);

    prune_nomerge_roots(&mut g, real_n);
    merge_order_bias(&mut g, entries, config, implicit_system_deps);
    // After the bias, so the extra edges change no reference count.
    add_usability_edges(&mut g);
    (ext, g, real_n, discovery_rank)
}

/// Remove rootless *synthetic* installed nodes (indices `>= from`) to a
/// fixpoint, then drop them from `order`. Displayed resolver entries stay in
/// the graph; the bias counts around them with [`post_prune_parent_count`].
/// Portage: depgraph.py, _serialize_tasks
pub(crate) fn prune_nomerge_roots(g: &mut Digraph, from: usize) {
    loop {
        let mut removed = false;
        for i in from..g.n {
            if !g.alive[i] || !g.installed[i] {
                continue;
            }
            if g.parents[i].iter().any(|&p| g.alive[p]) {
                continue;
            }
            g.alive[i] = false;
            removed = true;
        }
        if !removed {
            break;
        }
    }
    g.order.retain(|&i| g.alive[i]);
}

/// Per-node parent count over the parents Portage's nomerge-root prune would
/// keep. Portage removes installed roots to a fixpoint before
/// `_merge_order_bias` (`depgraph.py:9540-9548`), so its bias key counts the
/// post-prune graph. Portuale keeps displayed installed entries in the graph,
/// so this simulates the prune on the alive flags and returns the surviving
/// counts instead of removing the nodes.
///
/// Models only the `installed` branch of Portage's condition
/// (`depgraph.py:9542`); Portage also prunes non-`Package` and `onlydeps`
/// roots, which portuale's graph has none of today.
/// Portage: depgraph.py, _serialize_tasks; _merge_order_bias
pub(crate) fn post_prune_parent_count(g: &Digraph) -> Vec<usize> {
    let mut alive = g.alive.clone();
    let mut count: Vec<usize> = (0..g.n)
        .map(|i| g.parents[i].iter().filter(|&&p| alive[p]).count())
        .collect();
    loop {
        let mut removed = false;
        for i in 0..g.n {
            if !alive[i] || !g.installed[i] || count[i] != 0 {
                continue;
            }
            alive[i] = false;
            removed = true;
            for (c, _) in &g.children[i] {
                if alive[*c] {
                    count[*c] = count[*c].saturating_sub(1);
                }
            }
        }
        if !removed {
            break;
        }
    }
    count
}
