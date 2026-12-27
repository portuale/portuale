//! Solves slot conflicts directly, without backtracking.

use crate::*;

/// Unconditional direct solve of solvable slot conflicts (no backtracking
/// gate: the capture says `backtrack: 0/0`, zero retries, yet reconciled).
// Portage: depgraph.py, _solve_non_slot_operator_slot_conflicts
pub(crate) struct DirectSolveInput<'a> {
    pub conflicts: &'a [SlotConflict],
    pub entries: &'a [GraphEntry],
    pub top_level: &'a HashSet<(String, String)>,
    pub excluded: &'a [String],
    pub selective: bool,
    pub replace_cps: &'a BTreeSet<(String, String)>,
    pub root: &'a Path,
    pub repos: &'a [RepoConfig],
    pub config: &'a portage_profile::Config,
    pub gate: CategoryGate<'a>,
}

pub(crate) struct DirectSolveOutput {
    /// Merge instances to drop, each with the surviving same-slot
    /// version that takes over its merge row (`(category, package,
    /// removed_version, kept_version)`). The row is repointed rather
    /// than deleted: Portage merges the kept instance (its row stays),
    /// while the removed one vanishes -- and portuale holds one row
    /// per cp anyway.
    pub removed: Vec<(String, String, String, String)>,
    pub skipped: Vec<SkippedUpdate>,
    /// Conflicts with >= 2 surviving instances (the rest dissolve with
    /// the removal -- their story is the skip notice, not a block).
    pub surviving: Vec<SlotConflict>,
}

/// A conflict-graph node: a package instance, the shared
/// non-conflict sink, or a multi-match `or_tuple`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum DirectSolveNode {
    NonConflict,
    Instance(usize, usize),
    Indirect(usize),
    OrTuple(usize),
}

/// Whether `atom_text` accepts conflict `c`'s instance `inst_idx`.
/// `for_skipped` selects Portage's plain-match form used for the
/// missed-update recording (no `is_arg_parent` gate there).
// Portage: depgraph.py, _solve_non_slot_operator_slot_conflicts (parent, atom matching)
pub(crate) fn direct_solve_atom_matches(
    input: &DirectSolveInput<'_>,
    c: &SlotConflict,
    inst_idx: usize,
    atom_text: &str,
    arg_mode: bool,
) -> bool {
    let inst = &c.instances[inst_idx];
    if arg_mode && inst.installed {
        return false;
    }
    let Some(atom) = parse_dep_atom(atom_text, "direct_solve") else {
        return false;
    };
    // A bare `cat/pkg:=` matches its own conflict's every instance: Portage
    // matches the raw atom structurally while the list matcher does not
    // implement the built operator. Slot and cp always agree on a
    // per-conflict edge; version/USE never discriminate a same-slot `:=` pull.
    let bare_equals = atom.slot_operator == Some(portage_dep::SlotOperator::Equals)
        && atom.slot.is_none()
        && atom.sub_slot.is_none()
        && atom.category == c.category
        && atom.package == c.package;
    if bare_equals && atom.version.is_none() {
        return true;
    }
    let mut probe_atom: String = if atom.use_deps.as_ref().is_some_and(|d| !d.is_empty()) {
        portage_dep::without_use(atom_text).to_string()
    } else {
        atom_text.to_string()
    };
    // A *versioned* bare `:=` atom still discriminates by version, so drop
    // the operator and match the rest.
    if bare_equals && let Some(stripped) = probe_atom.strip_suffix(":=") {
        probe_atom = stripped.to_string();
    }
    let (sub, repo, slot_of_ver) = if inst.installed {
        slot_conflict_meta(input.gate, &c.category, &c.package, &inst.version)
    } else {
        merge_instance_meta(
            input.entries,
            input.gate,
            &c.category,
            &c.package,
            &inst.version,
        )
    };
    let probe = format!(
        // match-str-ok: installed record plus slot_conflict_meta, not a Candidate
        "{}/{}-{}:{}/{}::{}",
        c.category, c.package, inst.version, slot_of_ver, sub, repo
    );
    if portage_dep::match_from_list(&probe_atom, &[probe.as_str()]).is_none_or(|m| m.is_empty()) {
        return false;
    }
    let use_deps = atom.use_deps.unwrap_or_default();
    if use_deps.is_empty() {
        return true;
    }
    let (enabled, declared) = direct_solve_instance_use(input, &c.category, &c.package, inst);
    portage_dep::use_deps_satisfied_union(
        &use_deps,
        &declared,
        &[&input.config.iuse_effective],
        &enabled,
    )
}

/// Resolved USE (enabled) plus declared IUSE for a conflict instance: merge
/// entries read their display flags, shadowed merges the tree candidate,
/// installed instances the vdb record.
pub(crate) fn direct_solve_instance_use(
    input: &DirectSolveInput<'_>,
    category: &str,
    package: &str,
    inst: &SlotConflictInstance,
) -> (HashSet<String>, HashSet<String>) {
    if inst.installed {
        let enabled = read_vdb_flag_set(input.root, category, package, &inst.version, "USE");
        let declared = list_candidates(input.repos, category, package)
            .ok()
            .and_then(|cs| {
                cs.iter().find(|c| c.version == inst.version).map(|c| {
                    c.iuse
                        .split_whitespace()
                        .map(|t| t.trim_start_matches(['+', '-']).to_string())
                        .collect()
                })
            })
            .unwrap_or_else(|| enabled.clone());
        return (enabled, declared);
    }
    if let Some(entry) = input.entries.iter().find(|e| {
        e.category.as_str() == category
            && e.package.as_str() == package
            && merge_bound_version(&e.outcome) == Some(&inst.version)
    }) {
        let enabled: HashSet<String> = entry
            .use_flags_display
            .iter()
            .filter(|(_, on)| *on)
            .map(|(f, _)| f.clone())
            .collect();
        let declared: HashSet<String> = entry
            .use_flags_display
            .iter()
            .map(|(f, _)| f.clone())
            .collect();
        return (enabled, declared);
    }
    let (declared, enabled) =
        slot_conflict_flag_sets(input.gate, input.config, category, package, &inst.version);
    (enabled, declared)
}

/// Whether the installed instance is excluded from every parent's match
/// list: the cp was explicitly requested, without `--exclude` and outside
/// selective mode.
// Portage: depgraph.py, _want_installed_pkg
pub(crate) fn direct_solve_arg_mode(input: &DirectSolveInput<'_>, c: &SlotConflict) -> bool {
    if !c.instances.iter().any(|i| i.installed) || input.selective {
        return false;
    }
    if !input
        .top_level
        .contains(&(c.category.clone(), c.package.clone()))
    {
        return false;
    }
    let inst_ver = c
        .instances
        .iter()
        .find(|i| i.installed)
        .map(|i| i.version.clone())
        .unwrap_or_default();
    let probe = format!("{}/{}-{inst_ver}", c.category, c.package);
    !input
        .excluded
        .iter()
        .any(|ex| matches_cli_option_atom(ex, &probe))
}

pub(crate) fn direct_solve_slot_conflicts(input: DirectSolveInput<'_>) -> DirectSolveOutput {
    // Insertion order for `or_tuple` first-pulled: merge instances in walk
    // order, installed ones after.
    let mut order: HashMap<(usize, usize), usize> = HashMap::new();
    for (ci, c) in input.conflicts.iter().enumerate() {
        let mut rank = 0;
        for e in input.entries.iter() {
            for (ii, inst) in c.instances.iter().enumerate() {
                if !inst.installed
                    && e.category == c.category
                    && e.package == c.package
                    && merge_bound_version(&e.outcome) == Some(&inst.version)
                {
                    order.entry((ci, ii)).or_insert_with(|| {
                        rank += 1;
                        rank
                    });
                }
            }
        }
        for (ii, inst) in c.instances.iter().enumerate() {
            if inst.installed {
                order.entry((ci, ii)).or_insert_with(|| {
                    rank += 1;
                    rank
                });
            }
        }
    }
    let indirect_indices = indirect_entries(&input);
    let indirect_pos: HashMap<usize, usize> = indirect_indices
        .iter()
        .enumerate()
        .map(|(id, &idx)| (idx, id))
        .collect();
    let graph = build_conflict_graph(BuildConflictGraphArgs {
        input: &input,
        indirect_indices: &indirect_indices,
        indirect_pos: &indirect_pos,
        order: &order,
    });
    let mut removed: Vec<(String, String, String, String)> = Vec::new();
    let mut skipped: Vec<SkippedUpdate> = Vec::new();
    let mut surviving: Vec<SlotConflict> = Vec::new();
    for (ci, c) in input.conflicts.iter().enumerate() {
        if graph.skipped_conflicts[ci] {
            surviving.push(c.clone());
            continue;
        }
        finish_conflict(FinishConflictArgs {
            c,
            input: &input,
            forced: &graph.forced,
            ci,
            surviving: &mut surviving,
            removed: &mut removed,
            skipped: &mut skipped,
        });
    }
    for (id, &entry_idx) in indirect_indices.iter().enumerate() {
        if graph.forced.contains(&DirectSolveNode::Indirect(id)) {
            continue;
        }
        let e = &input.entries[entry_idx];
        if let Some(version) = merge_bound_version(&e.outcome) {
            removed.push((
                e.category.clone(),
                e.package.clone(),
                version.clone(),
                String::new(),
            ));
        }
    }
    // Blocks in first-recorded order; parents inside one block are sorted
    // for a deterministic render.
    let mut first_seen: Vec<(String, String, String)> = Vec::new();
    for s in &skipped {
        let k = (
            s.category.clone(),
            s.package.clone(),
            s.skipped_version.clone(),
        );
        if !first_seen.contains(&k) {
            first_seen.push(k);
        }
    }
    let block_rank = |s: &SkippedUpdate| -> usize {
        first_seen
            .iter()
            .position(|k| k.0 == s.category && k.1 == s.package && k.2 == s.skipped_version)
            .unwrap_or(usize::MAX)
    };
    skipped.sort_by(|a, b| {
        (block_rank(a), &a.atom, &a.consumer_cpv).cmp(&(block_rank(b), &b.atom, &b.consumer_cpv))
    });
    skipped.dedup();
    DirectSolveOutput {
        removed,
        skipped,
        surviving,
    }
}

/// A merge-bound binary parent with a visible ebuild replacement in its slot:
/// the conflict must reach the slot-conflict ABI probe, not the direct solve.
fn binary_parent_has_ebuild(input: &DirectSolveInput<'_>, pc: &str, pp: &str, pv: &str) -> bool {
    let Some(entry) = input.entries.iter().find(|e| {
        e.source == CandidateSource::Binary
            && e.category == pc
            && e.package == pp
            && merge_bound_version(&e.outcome).map(String::as_str) == Some(pv)
    }) else {
        return false;
    };
    let Some(slot) = entry.slot.as_deref() else {
        return false;
    };
    input.gate.repo_candidates(pc, pp).ok().is_some_and(|cs| {
        cs.iter().any(|c| {
            c.source == CandidateSource::Ebuild
                && c.slot == slot
                && vercmp_ordering(&c.version, pv) != std::cmp::Ordering::Less
                && is_visible(c, pc, pp, input.config)
                && !input
                    .excluded
                    .iter()
                    .any(|ex| matches_cli_option_atom(ex, &format!("{pc}/{pp}-{}", c.version)))
        })
    })
}

/// Whether a conflict is held for the rebuild path instead of direct solve.
fn conflict_held_for_rebuild(c: &SlotConflict, input: &DirectSolveInput<'_>) -> bool {
    // Slot-operator rebuild conflicts and need-rebuild-trailer conflicts
    // never enter the direct solve; they survive as-is.
    let stuck_rebuild_parent = c.instances.iter().flat_map(|i| &i.parents).any(|p| {
        let Some(atom) = parse_dep_atom(&p.atom, "direct_solve") else {
            return false;
        };
        if !is_built_slot_op(&atom) {
            return false;
        }
        // Strip the slot/repo suffix first.
        let bare = p.parent_cpv.split(':').next().unwrap_or("");
        let Some((pc, pp, pv)) = split_cpv(bare) else {
            return false;
        };
        if !installed_candidates(input.root, &pc, &pp)
            .iter()
            .any(|(v, _, _)| v == &pv)
        {
            return binary_parent_has_ebuild(input, &pc, &pp, &pv);
        }
        let cpv = format!("{pc}/{pp}-{pv}");
        input
            .excluded
            .iter()
            .any(|ex| matches_cli_option_atom(ex, &cpv))
            || useoldpkg_atom_matches(&pc, &pp, &pv)
    });
    stuck_rebuild_parent
        || input
            .replace_cps
            .contains(&(c.category.clone(), c.package.clone()))
}

/// The graph node of one conflict parent: a conflict instance, an indirect
/// entry, or the shared non-conflict sink.
fn conflict_parent_node(
    p: &SlotConflictParent,
    input: &DirectSolveInput<'_>,
    indirect_indices: &[usize],
) -> DirectSolveNode {
    let Some((pc, pp, pv)) = parent_identity(&p.parent_cpv) else {
        // A top-level `(Argument)` pull: no package parent, so the shared sink.
        return DirectSolveNode::NonConflict;
    };
    if let Some((mci, mii)) = member_of(&(pc.clone(), pp.clone()), &pv, p.installed, input) {
        return DirectSolveNode::Instance(mci, mii);
    }
    if !p.installed
        && let Some(id) = indirect_indices.iter().position(|&idx| {
            let e = &input.entries[idx];
            e.category == pc
                && e.package == pp
                && merge_bound_version(&e.outcome).is_some_and(|v| *v == pv)
        })
    {
        return DirectSolveNode::Indirect(id);
    }
    DirectSolveNode::NonConflict
}

/// Edges for one conflict: `parent -> matched instance` (or its `or_tuple`).
struct AddConflictEdgesArgs<'a> {
    ci: usize,
    edges: &'a [(DirectSolveNode, Vec<usize>)],
    children: &'a mut HashMap<DirectSolveNode, Vec<DirectSolveNode>>,
    tuples: &'a mut Vec<Vec<(usize, usize)>>,
}

fn add_conflict_edges(args: AddConflictEdgesArgs<'_>) {
    let AddConflictEdgesArgs {
        ci,
        edges,
        children,
        tuples,
    } = args;
    for (parent, matched) in edges {
        if matched.len() > 1 {
            let id = tuples.len();
            tuples.push(matched.iter().map(|jj| (ci, *jj)).collect());
            children
                .entry(parent.clone())
                .or_default()
                .push(DirectSolveNode::OrTuple(id));
        } else {
            children
                .entry(parent.clone())
                .or_default()
                .push(DirectSolveNode::Instance(ci, matched[0]));
        }
    }
}

/// The values [`add_indirect_edges`] reads from its caller.
struct AddIndirectEdgesArgs<'a> {
    input: &'a DirectSolveInput<'a>,
    indirect_indices: &'a [usize],
    indirect_pos: &'a HashMap<usize, usize>,
    children: &'a mut HashMap<DirectSolveNode, Vec<DirectSolveNode>>,
}

/// Edges from each indirect entry's parents to the entry.
fn add_indirect_edges(args: AddIndirectEdgesArgs<'_>) {
    let AddIndirectEdgesArgs {
        input,
        indirect_indices,
        indirect_pos,
        children,
    } = args;
    for (id, &entry_idx) in indirect_indices.iter().enumerate() {
        for parent_idx in parent_entries_of(input.entries, entry_idx) {
            let parent_node =
                match entry_conflict_instance(&input.entries[parent_idx], input.conflicts) {
                    Some((ci, ii)) => DirectSolveNode::Instance(ci, ii),
                    None => indirect_pos
                        .get(&parent_idx)
                        .map_or(DirectSolveNode::NonConflict, |&pid| {
                            DirectSolveNode::Indirect(pid)
                        }),
                };
            let child = DirectSolveNode::Indirect(id);
            let list = children.entry(parent_node).or_default();
            if !list.contains(&child) {
                list.push(child);
            }
        }
    }
    for (instance, needed) in instances_without_entry(input) {
        let needed_ids = indirect_indices
            .iter()
            .enumerate()
            .filter(|(_, idx)| {
                let e = &input.entries[**idx];
                needed.contains(&(e.category.clone(), e.package.clone()))
            })
            .map(|(id, _)| DirectSolveNode::Indirect(id));
        children.entry(instance).or_default().extend(needed_ids);
    }
}

/// The merge instances that have no plan entry of their own, each with the
/// packages its ebuild names: keeping one keeps what it needs.
fn instances_without_entry(
    input: &DirectSolveInput<'_>,
) -> Vec<(DirectSolveNode, HashSet<(String, String)>)> {
    let with_entry: HashSet<(usize, usize)> = input
        .entries
        .iter()
        .filter_map(|e| entry_conflict_instance(e, input.conflicts))
        .collect();
    let mut out = Vec::new();
    for (ci, c) in input.conflicts.iter().enumerate() {
        for (ii, inst) in c.instances.iter().enumerate() {
            if inst.installed || with_entry.contains(&(ci, ii)) {
                continue;
            }
            let pf = format!("{}-{}", c.package, inst.version);
            let metadata = input
                .gate
                .repo_candidates(&c.category, &c.package)
                .ok()
                .and_then(|cs| {
                    cs.iter()
                        .filter(|cand| {
                            cand.version == inst.version && cand.source == CandidateSource::Ebuild
                        })
                        .max_by_key(|cand| cand.repo_priority)
                        .and_then(|cand| {
                            repo_aux_metadata(&cand.repo_location, &c.category, &pf).ok()
                        })
                });
            let Some(metadata) = metadata else { continue };
            let (enabled, _) = direct_solve_instance_use(input, &c.category, &c.package, inst);
            let keys = ["RDEPEND", "IDEPEND", "PDEPEND", "DEPEND", "BDEPEND"];
            let needed = merge_order::dep_edges_from_metadata(&metadata, &enabled, &keys, false)
                .into_iter()
                .map(|d| (d.category, d.package))
                .collect();
            out.push((DirectSolveNode::Instance(ci, ii), needed));
        }
    }
    out
}

/// The values [`propagate_forced`] reads from its caller.
struct PropagateForcedArgs<'a> {
    children: &'a HashMap<DirectSolveNode, Vec<DirectSolveNode>>,
    tuples: &'a [Vec<(usize, usize)>],
    order: &'a HashMap<(usize, usize), usize>,
    seeds: Vec<DirectSolveNode>,
}

/// Every graph node the forced seeds reach. An `or_tuple` waits until the
/// plain edges are exhausted, then forces one member unless one is already
/// forced: the one that leaves the fewest conflicts with two forced versions,
/// the first pulled among equals.
fn propagate_forced(args: PropagateForcedArgs<'_>) -> HashSet<DirectSolveNode> {
    let PropagateForcedArgs {
        children,
        tuples,
        order,
        seeds,
    } = args;
    let mut forced: HashSet<DirectSolveNode> = HashSet::new();
    let mut pending_tuples = force_reachable(children, &mut forced, seeds);
    while let Some(id) = pending_tuples.pop() {
        let node = |m: &(usize, usize)| DirectSolveNode::Instance(m.0, m.1);
        let members = &tuples[id];
        if members.iter().any(|m| forced.contains(&node(m))) {
            continue;
        }
        let chosen = members.iter().min_by_key(|m| {
            let mut trial = forced.clone();
            force_reachable(children, &mut trial, vec![node(m)]);
            let rank = order.get(m).copied().unwrap_or(usize::MAX);
            (doubly_forced_conflicts(&trial), rank)
        });
        let start = chosen.map(node).into_iter().collect();
        pending_tuples.extend(force_reachable(children, &mut forced, start));
    }
    forced
}

/// Forces `start` and all its plain edges reach; returns the `or_tuple`s met
/// for the first time.
fn force_reachable(
    children: &HashMap<DirectSolveNode, Vec<DirectSolveNode>>,
    forced: &mut HashSet<DirectSolveNode>,
    start: Vec<DirectSolveNode>,
) -> Vec<usize> {
    let mut unexplored = start;
    let mut tuples_met = Vec::new();
    while let Some(node) = unexplored.pop() {
        if !forced.insert(node.clone()) {
            continue;
        }
        if let DirectSolveNode::OrTuple(id) = node {
            tuples_met.push(id);
        } else {
            unexplored.extend(children.get(&node).into_iter().flatten().cloned());
        }
    }
    tuples_met
}

/// How many conflicts have two or more forced instances.
fn doubly_forced_conflicts(forced: &HashSet<DirectSolveNode>) -> usize {
    let mut per_conflict: HashMap<usize, usize> = HashMap::new();
    for node in forced {
        if let DirectSolveNode::Instance(ci, _) = node {
            *per_conflict.entry(*ci).or_default() += 1;
        }
    }
    per_conflict.values().filter(|n| **n > 1).count()
}

/// Parent edges for one conflict, plus whether any parent matched nothing
/// (which protects the whole conflict from removal).
fn collect_conflict_edges(
    c: &SlotConflict,
    input: &DirectSolveInput<'_>,
    indirect_indices: &[usize],
    arg_mode: bool,
) -> (Vec<(DirectSolveNode, Vec<usize>)>, bool) {
    let mut edges: Vec<(DirectSolveNode, Vec<usize>)> = Vec::new();
    let mut protect_all = false;
    for inst in &c.instances {
        for p in &inst.parents {
            let parent_node = conflict_parent_node(p, input, indirect_indices);
            let mut matched: Vec<usize> = Vec::new();
            for (jj, _) in c.instances.iter().enumerate() {
                if direct_solve_atom_matches(input, c, jj, &p.atom, arg_mode) {
                    matched.push(jj);
                }
            }
            if matched.is_empty() {
                // No instance matches: protect the whole conflict from
                // removal instead of solving it wrong.
                protect_all = true;
            } else {
                edges.push((parent_node, matched));
            }
        }
    }
    (edges, protect_all)
}

/// The values [`build_conflict_graph`] reads from its caller.
struct BuildConflictGraphArgs<'a> {
    input: &'a DirectSolveInput<'a>,
    indirect_indices: &'a [usize],
    indirect_pos: &'a HashMap<usize, usize>,
    order: &'a HashMap<(usize, usize), usize>,
}

/// The graph verdict: which conflicts are held for the rebuild path, and the
/// forced nodes after one shared propagation.
struct ConflictGraph {
    skipped_conflicts: Vec<bool>,
    forced: HashSet<DirectSolveNode>,
}

fn build_conflict_graph(args: BuildConflictGraphArgs<'_>) -> ConflictGraph {
    let BuildConflictGraphArgs {
        input,
        indirect_indices,
        indirect_pos,
        order,
    } = args;
    let mut skipped_conflicts = vec![false; input.conflicts.len()];
    let mut protect_all_conflicts = vec![false; input.conflicts.len()];
    let mut children: HashMap<DirectSolveNode, Vec<DirectSolveNode>> = HashMap::new();
    let mut tuples: Vec<Vec<(usize, usize)>> = Vec::new();
    for (ci, c) in input.conflicts.iter().enumerate() {
        if conflict_held_for_rebuild(c, input) {
            skipped_conflicts[ci] = true;
            continue;
        }
        let arg_mode = direct_solve_arg_mode(input, c);
        let (edges, protect_all) = collect_conflict_edges(c, input, indirect_indices, arg_mode);
        if protect_all {
            protect_all_conflicts[ci] = true;
        }
        add_conflict_edges(AddConflictEdgesArgs {
            ci,
            edges: &edges,
            children: &mut children,
            tuples: &mut tuples,
        });
    }
    add_indirect_edges(AddIndirectEdgesArgs {
        input,
        indirect_indices,
        indirect_pos,
        children: &mut children,
    });
    let seeds = graph_seeds(input, &skipped_conflicts, &protect_all_conflicts);
    let forced = propagate_forced(PropagateForcedArgs {
        children: &children,
        tuples: &tuples,
        order,
        seeds,
    });
    ConflictGraph {
        skipped_conflicts,
        forced,
    }
}

/// Initial forced nodes: the non-conflict sink and every instance of a
/// skipped or protected conflict.
fn graph_seeds(
    input: &DirectSolveInput<'_>,
    skipped_conflicts: &[bool],
    protect_all_conflicts: &[bool],
) -> Vec<DirectSolveNode> {
    let mut seeds = vec![DirectSolveNode::NonConflict];
    for (ci, c) in input.conflicts.iter().enumerate() {
        if skipped_conflicts[ci] || protect_all_conflicts[ci] {
            for jj in 0..c.instances.len() {
                seeds.push(DirectSolveNode::Instance(ci, jj));
            }
        }
    }
    seeds
}

/// The values [`finish_conflict`] reads from its caller.
struct FinishConflictArgs<'a> {
    c: &'a SlotConflict,
    input: &'a DirectSolveInput<'a>,
    forced: &'a HashSet<DirectSolveNode>,
    ci: usize,
    surviving: &'a mut Vec<SlotConflict>,
    removed: &'a mut Vec<(String, String, String, String)>,
    skipped: &'a mut Vec<SkippedUpdate>,
}

/// Pair one conflict's instances against the forced set and keep any survivors.
fn finish_conflict(args: FinishConflictArgs<'_>) {
    let FinishConflictArgs {
        c,
        input,
        forced,
        ci,
        surviving,
        removed,
        skipped,
    } = args;
    let mut dropped_versions: Vec<String> = Vec::new();
    pair_instance_with_others(PairInstanceWithOthersArgs {
        c,
        forced,
        ci,
        dropped_versions: &mut dropped_versions,
        removed,
        input,
        skipped,
    });
    let kept: Vec<SlotConflictInstance> = c
        .instances
        .iter()
        .filter(|i| i.installed || !dropped_versions.iter().any(|v| v == &i.version))
        .cloned()
        .collect();
    if kept.len() >= 2 {
        let mut rest = c.clone();
        rest.instances = kept;
        rest.resolved_version = rest.instances[0].version.clone();
        surviving.push(rest);
    }
}

/// The version a graph entry's outcome names.
fn graph_entry_version(e: &GraphEntry) -> Option<&str> {
    match &e.outcome {
        PretendOutcome::New { version }
        | PretendOutcome::AlreadyInstalled { version }
        | PretendOutcome::Reinstall { version, .. }
        | PretendOutcome::Uninstall { version } => Some(version),
        PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => Some(to),
        PretendOutcome::NoVisibleCandidate => None,
    }
}

/// Which conflict instance a graph entry represents, if any.
fn entry_conflict_instance(e: &GraphEntry, conflicts: &[SlotConflict]) -> Option<(usize, usize)> {
    let installed = matches!(e.outcome, PretendOutcome::AlreadyInstalled { .. });
    let version = graph_entry_version(e)?;
    conflicts.iter().enumerate().find_map(|(ci, c)| {
        c.instances.iter().enumerate().find_map(|(ii, inst)| {
            (c.category == e.category
                && c.package == e.package
                && inst.version == version
                && inst.installed == installed)
                .then_some((ci, ii))
        })
    })
}

/// Merge-bound entries needed only by conflict packages or by other such
/// entries, in entry order. A requested package is never one of them.
fn indirect_entries(input: &DirectSolveInput<'_>) -> Vec<usize> {
    let mut parents: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (idx, e) in input.entries.iter().enumerate() {
        for cp in selected_dep_cps(e) {
            parents.entry(cp).or_default().push(idx);
        }
    }
    let mut losing: HashSet<usize> = HashSet::new();
    let mut open: Vec<(usize, &[usize])> = Vec::new();
    for (idx, e) in input.entries.iter().enumerate() {
        let cp = (e.category.clone(), e.package.clone());
        if entry_conflict_instance(e, input.conflicts).is_some() {
            losing.insert(idx);
        } else if merge_bound_version(&e.outcome).is_some()
            && !input.top_level.contains(&cp)
            && let Some(wanted_by) = parents.get(&cp)
        {
            open.push((idx, wanted_by));
        }
    }
    let mut out = Vec::new();
    // Repeat until nothing changes, so the visiting order does not matter.
    loop {
        let before = out.len();
        open.retain(|(idx, wanted_by)| {
            let mut others = wanted_by.iter().filter(|p| *p != idx).peekable();
            let only_losing = others.peek().is_some() && others.all(|p| losing.contains(p));
            if only_losing {
                losing.insert(*idx);
                out.push(*idx);
            }
            !only_losing
        });
        if out.len() == before {
            break;
        }
    }
    out.sort_unstable();
    out
}

/// The selected dependency categories/packages of an entry, in declaration order.
fn selected_dep_cps(e: &GraphEntry) -> Vec<(String, String)> {
    e.deps
        .iter()
        .filter(|d| d.alt.is_none() || d.walk_chosen)
        .map(|d| (d.category.clone(), d.package.clone()))
        .collect()
}

/// Entry indices whose selected dependency edges point at `child_idx`'s `cat/pkg`.
fn parent_entries_of(entries: &[GraphEntry], child_idx: usize) -> Vec<usize> {
    let child = &entries[child_idx];
    entries
        .iter()
        .enumerate()
        .filter(|(idx, e)| {
            *idx != child_idx
                && e.deps.iter().any(|d| {
                    (d.alt.is_none() || d.walk_chosen)
                        && d.category == child.category
                        && d.package == child.package
                })
        })
        .map(|(idx, _)| idx)
        .collect()
}

/// The values [`pair_instance_with_others`] reads from its caller.
pub(crate) struct PairInstanceWithOthersArgs<'a> {
    pub(crate) c: &'a SlotConflict,
    pub(crate) forced: &'a HashSet<DirectSolveNode>,
    pub(crate) ci: usize,
    pub(crate) dropped_versions: &'a mut Vec<String>,
    pub(crate) removed: &'a mut Vec<(String, String, String, String)>,
    pub(crate) input: &'a DirectSolveInput<'a>,
    pub(crate) skipped: &'a mut Vec<SkippedUpdate>,
}

/// For each conflict instance, record the other instances' parents it blocks and the updates skipped.
pub(crate) fn pair_instance_with_others(args: PairInstanceWithOthersArgs<'_>) {
    let PairInstanceWithOthersArgs {
        c,
        forced,
        ci,
        dropped_versions,
        removed,
        input,
        skipped,
    } = args;
    for (jj, inst) in c.instances.iter().enumerate() {
        if inst.installed {
            continue;
        }
        if forced.contains(&DirectSolveNode::Instance(ci, jj)) {
            continue;
        }
        // The take-over version: the first surviving same-cp instance in
        // conflict order, never the removed instance itself.
        let kept = c.instances.iter().enumerate().find(|(kk, i)| {
            *kk != jj && (i.installed || forced.contains(&DirectSolveNode::Instance(ci, *kk)))
        });
        dropped_versions.push(inst.version.clone());
        if let Some((_, k)) = kept {
            removed.push((
                c.category.clone(),
                c.package.clone(),
                inst.version.clone(),
                k.version.clone(),
            ));
        } else {
            removed.push((
                c.category.clone(),
                c.package.clone(),
                inst.version.clone(),
                String::new(),
            ));
        }
        // The installed twin of a removed binary (same cpv, later build) is no
        // missed update: Portage's `chosen_pkg > pkg` compares `BUILD_TIME`.
        if kept.is_some_and(|(_, k)| k.installed && k.version == inst.version)
            && installed_twin_is_newer_build(input, c, &inst.version)
        {
            continue;
        }
        // Missed-update recording: for the removed instance, every parent
        // of every *other* instance whose atom does not accept it.
        for (kk, other) in c.instances.iter().enumerate() {
            if kk == jj {
                continue;
            }
            for p in &other.parents {
                if direct_solve_atom_matches(input, c, jj, &p.atom, false) {
                    continue;
                }
                // The skipped block renders the full display; the notice
                // keeps its own IUSE-only rendering.
                let skipped_use = skipped_update_use_display_for(
                    input.gate,
                    input.config,
                    &c.category,
                    &c.package,
                    &inst.version,
                );
                // A parent no merge entry replaces, whose installed instance
                // carries the atom, renders as an installed node (vdb
                // slot/repo). A merge-scheduled parent keeps the tree form.
                let parent_bare = p.parent_cpv.split(':').next().unwrap_or("");
                let (parent_cpv_disp, parent_installed) = if p.installed {
                    (p.parent_cpv.clone(), true)
                } else if let Some((pc, pp, pv)) = split_cpv(parent_bare)
                    && !input.entries.iter().any(|e| {
                        e.category == pc
                            && e.package == pp
                            && merge_bound_version(&e.outcome) == Some(&pv)
                    })
                    && let Some(r) = installed_refs(input.root, &pc, &pp)
                        .into_iter()
                        .find(|r| r.version == pv)
                {
                    (
                        // match-str-ok: installed ref row (r.repo), not a Candidate
                        format!("{pc}/{pp}-{pv}:{}/{}::{}", r.slot, r.sub_slot, r.repo),
                        true,
                    )
                } else {
                    (p.parent_cpv.clone(), false)
                };
                let consumer_use = skipped_consumer_use_display(
                    input.gate,
                    input.root,
                    input.config,
                    &parent_cpv_disp,
                    parent_installed,
                );
                // The missed instance rides the rejecting parent's edge; a
                // merge parent rides its entry.
                let (missed_running, consumer_running) = if parent_installed {
                    (false, false)
                } else {
                    let parent = p.parent_cpv.split(':').next().unwrap_or("");
                    match split_cpv(parent) {
                        Some((cc, cp2, cv)) => skipped_update_roots(
                            input.entries,
                            (&c.category, &c.package),
                            (&cc, &cp2, &cv),
                            &p.atom,
                        ),
                        None => (false, false),
                    }
                };
                skipped.push(SkippedUpdate {
                    category: c.category.clone(),
                    package: c.package.clone(),
                    slot: c.slot.clone(),
                    skipped_version: inst.version.clone(),
                    skipped_sub_slot: inst.sub_slot.clone(),
                    skipped_repo: inst.repo_name.clone(),
                    skipped_use,
                    skipped_build_id: input
                        .entries
                        .iter()
                        .find(|e| {
                            e.category == c.category
                                && e.package == c.package
                                && merge_bound_version(&e.outcome) == Some(&inst.version)
                                && e.source == CandidateSource::Binary
                        })
                        .and_then(|e| e.build_id.clone()),
                    atom: p.atom.clone(),
                    consumer_cpv: parent_cpv_disp,
                    consumer_installed: parent_installed,
                    consumer_build_id: if parent_installed {
                        None
                    } else {
                        split_cpv(p.parent_cpv.split(':').next().unwrap_or(""))
                            .and_then(|(cc, cp2, cv)| {
                                input.entries.iter().find(|e| {
                                    e.category == cc
                                        && e.package == cp2
                                        && merge_bound_version(&e.outcome) == Some(&cv)
                                        && e.source == CandidateSource::Binary
                                })
                            })
                            .and_then(|e| e.build_id.clone())
                    },
                    consumer_use,
                    missed_targets_running_root: missed_running,
                    consumer_targets_running_root: consumer_running,
                });
            }
        }
    }
}

/// Whether the installed instance of `version` was built after the scheduled
/// binary of the same version (both are built packages, so `Package.__gt__`
/// falls back to `build_time`).
// Portage: depgraph.py, _get_missed_updates; Package.py, __gt__
fn installed_twin_is_newer_build(
    input: &DirectSolveInput<'_>,
    c: &SlotConflict,
    version: &str,
) -> bool {
    let Some(entry) = input.entries.iter().find(|e| {
        e.category == c.category
            && e.package == c.package
            && merge_bound_version(&e.outcome).is_some_and(|v| v == version)
            && e.source == CandidateSource::Binary
    }) else {
        return false;
    };
    let Some(binary_time) = entry.build_time else {
        return false;
    };
    read_vdb_string(input.root, &c.category, &c.package, version, "BUILD_TIME")
        .trim()
        .parse::<i64>()
        .is_ok_and(|installed_time| installed_time > binary_time)
}

/// Finds the conflict instance of the given package, version and kind.
fn member_of(
    cp: &(String, String),
    ver: &str,
    installed: bool,
    input: &DirectSolveInput<'_>,
) -> Option<(usize, usize)> {
    for (ci, c) in input.conflicts.iter().enumerate() {
        if (c.category.clone(), c.package.clone()) != *cp {
            continue;
        }
        for (ii, inst) in c.instances.iter().enumerate() {
            if inst.version == ver && inst.installed == installed {
                return Some((ci, ii));
            }
        }
    }
    None
}

/// Splits a parent's `cpv:slot::repo` into category, package and version.
fn parent_identity(parent_cpv: &str) -> Option<(String, String, String)> {
    // Strip the slot/repo suffix `split_cpv` cannot read.
    split_cpv(parent_cpv.split(':').next().unwrap_or(""))
}
