//! `--cycle-break`: build a package twice, first with a reduced USE
//! configuration, to break a circular dependency.
//!
//! The resolver records the package and USE change to use, restarts, then
//! rewrites the settled graph with a transient instance ahead of the other
//! cycle members. The final build stays in the plan with the requested USE.
// Portage: _emerge/depgraph.py, _schedule_cycle_break / _apply_cycle_break

use crate::*;
use portage_profile::Config;
use std::collections::{BTreeMap, BTreeSet};

/// One transient instance's forced USE changes: `(flag, enabled)`, sorted.
pub(crate) type CycleUseChanges = Vec<(String, bool)>;

/// The scheduled cycle-break builds, in scheduling order (Portage's
/// `_dynamic_config._cycle_break` dict insertion order), keyed by package
/// CPV. Equality ignores order, like a Python dict.
// Portage: backtracking.py, BacktrackParameter.cycle_break
#[derive(Debug, Clone, Default)]
pub(crate) struct CycleBreakSchedule {
    entries: Vec<(String, CycleUseChanges)>,
}

impl PartialEq for CycleBreakSchedule {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len()
            && self
                .entries
                .iter()
                .all(|(cpv, solution)| other.get(cpv) == Some(solution))
    }
}

impl Eq for CycleBreakSchedule {}

impl CycleBreakSchedule {
    pub(crate) fn get(&self, cpv: &str) -> Option<&CycleUseChanges> {
        self.entries
            .iter()
            .find(|(key, _)| key == cpv)
            .map(|(_, solution)| solution)
    }

    pub(crate) fn contains_key(&self, cpv: &str) -> bool {
        self.get(cpv).is_some()
    }

    pub(crate) fn insert(&mut self, cpv: String, solution: CycleUseChanges) {
        if let Some(slot) = self.entries.iter_mut().find(|(key, _)| *key == cpv) {
            slot.1 = solution;
        } else {
            self.entries.push((cpv, solution));
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &(String, CycleUseChanges)> {
        self.entries.iter()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Maximum number of packages `--cycle-break` may build twice in one run.
// Portage: depgraph.py, _max_cycle_breaks
pub(crate) const MAX_CYCLE_BREAKS: usize = 10;

/// How many longer cycles [`cycle_break_find`] follows, one inside another.
// Portage: depgraph.py, _max_cycle_break_depth
const MAX_CYCLE_BREAK_DEPTH: usize = 5;

/// The transient build's enabled USE flags: the entry's own USE with the
/// forced cycle changes applied.
// Portage: depgraph.py, _cycle_break_use
pub(crate) fn cycle_break_use(entry: &GraphEntry, solution: &[(String, bool)]) -> HashSet<String> {
    let mut use_flags = entry
        .dep_input
        .as_deref()
        .map(|input| input.use_flags.clone())
        .unwrap_or_else(|| {
            entry
                .use_flags_display
                .iter()
                .filter(|(_, on)| *on)
                .map(|(f, _)| f.clone())
                .collect()
        });
    for (flag, state) in solution {
        if *state {
            use_flags.insert(flag.clone());
        } else {
            use_flags.remove(flag);
        }
    }
    use_flags
}

/// The USE flags that `entry` would be built with (`dep_input` or display).
fn entry_current_use(entry: &GraphEntry) -> HashSet<String> {
    entry
        .dep_input
        .as_deref()
        .map(|input| input.use_flags.clone())
        .unwrap_or_else(|| {
            entry
                .use_flags_display
                .iter()
                .filter(|(_, on)| *on)
                .map(|(f, _)| f.clone())
                .collect()
        })
}

/// [`entry_current_use`] plus the cycle solution, sorted for the display.
pub(crate) fn cycle_break_display_use(
    entry: &GraphEntry,
    solution: &[(String, bool)],
) -> Vec<(String, bool)> {
    let use_flags = cycle_break_use(entry, solution);
    let mut display: Vec<(String, bool)> = entry
        .use_flags_display
        .iter()
        .map(|(flag, _)| (flag.clone(), use_flags.contains(flag)))
        .collect();
    for (flag, _) in solution {
        if !display.iter().any(|(f, _)| f == flag) {
            display.push((flag.clone(), use_flags.contains(flag)));
        }
    }
    display.sort_by_key(|p| alnum_sort_key(&p.0));
    display
}

/// The dependency keys `_flatten_atoms` evaluates.
const DEP_KEYS: [&str; 5] = ["DEPEND", "RDEPEND", "PDEPEND", "BDEPEND", "IDEPEND"];

/// Flattened dependency atoms of `entry` at `use_flags`, with conditional
/// USE dependencies evaluated (Portage's `use_reduce(..., token_class=Atom)`).
/// `Err(())` mirrors `InvalidDependString`.
// Portage: depgraph.py, _flatten_atoms
fn flatten_entry_atoms(
    entry: &GraphEntry,
    use_flags: &HashSet<String>,
) -> Result<BTreeSet<String>, ()> {
    let Some(input) = entry.dep_input.as_deref() else {
        return Ok(BTreeSet::new());
    };
    let mut atoms = BTreeSet::new();
    for key in DEP_KEYS {
        let Some(dep) = input.metadata.get(key) else {
            continue;
        };
        if dep.trim().is_empty() {
            continue;
        }
        let tokens: Vec<String> = dep.split_whitespace().map(String::from).collect();
        let Ok(flat) = portage_use_reduce::use_reduce_flat(
            &tokens,
            use_flags,
            portage_use_reduce::MatchMode::Normal,
        ) else {
            return Err(());
        };
        for token in flat {
            let Some(_atom) = parse_dep_atom(&token, "cycle_break") else {
                return Err(());
            };
            let evaluated =
                portage_dep::evaluate_atom_conditionals(&token, use_flags).unwrap_or(token);
            atoms.insert(evaluated);
        }
    }
    Ok(atoms)
}

/// Whether building `entry` with `new_use` needs a dependency, or a USE
/// dependency, that its current USE does not. An installed package satisfies
/// it, and so does the plan for a package that both builds depend on.
// Portage: depgraph.py, _adds_deps
pub(crate) fn cycle_break_adds_deps(
    entries: &[GraphEntry],
    entry: &GraphEntry,
    new_use: &HashSet<String>,
    roots: &[&Path],
    config: &Config,
) -> bool {
    let old_use = entry_current_use(entry);
    let (Ok(old_atoms), Ok(new_atoms)) = (
        flatten_entry_atoms(entry, &old_use),
        flatten_entry_atoms(entry, new_use),
    ) else {
        return true;
    };
    let installed = |atom: &str| {
        roots
            .iter()
            .all(|root| best_installed_matching(root, atom, config).is_some())
    };
    let planned = |atom: &str| {
        let same_package = |old: &String| split_use_deps(old).0 == split_use_deps(atom).0;
        old_atoms.iter().any(same_package) && entries.iter().any(|e| atom_matches_entry(atom, e))
    };
    new_atoms.iter().any(|new| {
        let known = old_atoms.iter().any(|old| atom_requires(old, new));
        !known && !installed(new) && !planned(new)
    })
}

/// Whether the requirement `old` already includes `new`: the same atom, with
/// no USE dependency that `old` lacks.
fn atom_requires(old: &str, new: &str) -> bool {
    let (old_base, old_use) = split_use_deps(old);
    let (new_base, mut new_use) = split_use_deps(new);
    old_base == new_base && new_use.all(|dep| old_use.clone().any(|o| o == dep))
}

/// An atom without its `[...]`, and the USE dependencies inside it.
fn split_use_deps(atom: &str) -> (&str, impl Iterator<Item = &str> + Clone) {
    let (base, deps) = atom.split_once('[').unwrap_or((atom, ""));
    let deps = deps.trim_end_matches(']').split(',');
    (base, deps.filter(|dep| !dep.is_empty()))
}

/// The `(declared, enabled)` USE sets of an entry.
fn entry_use_sets(entry: &GraphEntry) -> (HashSet<String>, HashSet<String>) {
    if let Some(input) = entry.dep_input.as_deref() {
        let declared = input
            .metadata
            .get("IUSE")
            .map(String::as_str)
            .unwrap_or("")
            .split_whitespace()
            .map(|t| t.trim_start_matches(['+', '-']).to_string())
            .collect();
        return (declared, input.use_flags.clone());
    }
    let declared = entry
        .use_flags_display
        .iter()
        .map(|(f, _)| f.clone())
        .collect();
    let enabled = entry
        .use_flags_display
        .iter()
        .filter(|(_, on)| *on)
        .map(|(f, _)| f.clone())
        .collect();
    (declared, enabled)
}

/// The candidate match string of a `GraphEntry`, with the entry's own
/// slot, sub-slot and repo.
fn entry_candidate_string(entry: &GraphEntry) -> Option<String> {
    let version = merge_bound_version(&entry.outcome).or(match &entry.outcome {
        PretendOutcome::AlreadyInstalled { version } => Some(version),
        PretendOutcome::Uninstall { version } => Some(version),
        _ => None,
    })?;
    let slot = entry.slot.as_deref().unwrap_or("0");
    let sub_slot = entry.sub_slot.as_deref().unwrap_or("0");
    let repo = entry.repo_name.as_deref().unwrap_or("gentoo");
    Some(format!(
        // match-str-ok: entry's own merge-bound slot/sub-slot/repo, not a Candidate
        "{}/{}-{version}:{slot}/{sub_slot}::{repo}",
        entry.category, entry.package
    ))
}

/// Whether `atom_text` (already conditionally evaluated) names and accepts
/// `child`, including its USE dependencies against the child's USE flags.
pub(crate) fn atom_matches_entry(atom_text: &str, child: &GraphEntry) -> bool {
    let Some(atom) = parse_dep_atom(atom_text, "cycle_break") else {
        return false;
    };
    if atom.blocker != portage_dep::Blocker::None {
        return false;
    }
    let Some(candidate) = entry_candidate_string(child) else {
        return false;
    };
    if !portage_dep::match_from_list(atom_text, &[candidate.as_str()])
        .is_some_and(|m| !m.is_empty())
    {
        return false;
    }
    match &atom.use_deps {
        Some(use_deps) if !use_deps.is_empty() => {
            let (declared, enabled) = entry_use_sets(child);
            portage_dep::use_deps_satisfied(use_deps, &declared, &enabled)
        }
        _ => true,
    }
}

/// Whether `child` is a merge-bound entry that `atom_text` matches.
fn entry_matches_any_remaining(remaining: &BTreeSet<String>, child: &GraphEntry) -> bool {
    remaining.iter().any(|atom| atom_matches_entry(atom, child))
}

/// The dependency children of `pkg_idx` that are no longer required when
/// the package is built with `new_use`.
// Portage: depgraph.py, _dropped_children
pub(crate) fn dropped_children(
    entries: &[GraphEntry],
    pkg_idx: usize,
    new_use: &HashSet<String>,
) -> HashSet<usize> {
    let pkg = &entries[pkg_idx];
    let Ok(remaining) = flatten_entry_atoms(pkg, new_use) else {
        return HashSet::new();
    };
    let mut dropped = HashSet::new();
    for edge in &pkg.deps {
        let Some(child_idx) = resolve_edge_target(entries, pkg_idx, edge) else {
            continue;
        };
        if child_idx == pkg_idx {
            // A self dependency still pulled by the reduced build stays.
            if !entry_matches_any_remaining(&remaining, &entries[child_idx]) {
                dropped.insert(child_idx);
            }
            continue;
        }
        let child = &entries[child_idx];
        if merge_bound_cpv(child).is_none() {
            continue;
        }
        if !entry_matches_any_remaining(&remaining, child) {
            dropped.insert(child_idx);
        }
    }
    dropped
}

/// Resolve one dependency edge to the entry it targets, honouring an
/// explicit `cycle_targets` redirect and leaving transient instances out
/// unless they are the named target.
fn resolve_edge_target(entries: &[GraphEntry], from_idx: usize, edge: &DepEdge) -> Option<usize> {
    let from = &entries[from_idx];
    let cp = (edge.category.clone(), edge.package.clone());
    let target = from
        .cycle_targets
        .iter()
        .find(|(c, p, _)| c == &cp.0 && p == &cp.1)
        .map(|(_, _, solution)| solution.clone());
    let matches_use = |child: &GraphEntry| atom_matches_entry_raw(&edge.atom, child);
    if let Some(target) = target {
        let exact = entries.iter().enumerate().find(|(_, e)| {
            e.category == edge.category
                && e.package == edge.package
                && e.cycle_use_changes.as_ref() == Some(&target)
                && matches_use(e)
        });
        if let Some((i, _)) = exact {
            return Some(i);
        }
    }
    let mut candidates: Vec<usize> = entries
        .iter()
        .enumerate()
        .filter(|(i, e)| {
            *i != from_idx
                && e.category == edge.category
                && e.package == edge.package
                && e.cycle_use_changes.is_none()
                && matches_use(e)
        })
        .map(|(i, _)| i)
        .collect();
    if candidates.is_empty() {
        // Self edges or entries whose candidate string could not be built.
        candidates = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.category == edge.category
                    && e.package == edge.package
                    && e.cycle_use_changes.is_none()
            })
            .map(|(i, _)| i)
            .collect();
    }
    if candidates.is_empty() {
        return None;
    }
    let merge_bound = |i: &usize| merge_bound_cpv(&entries[*i]).is_some();
    if let Some(&i) = candidates.iter().find(|i| merge_bound(i)) {
        return Some(i);
    }
    candidates.sort_unstable();
    candidates.first().copied()
}

/// [`atom_matches_entry`] on the unevaluated edge atom: conditionals inside
/// the atom are evaluated with the parent's USE first by the caller; here
/// evaluate them against an empty set only to parse/version-match.
fn atom_matches_entry_raw(atom_text: &str, child: &GraphEntry) -> bool {
    let Some(atom) = parse_dep_atom(atom_text, "cycle_break") else {
        return false;
    };
    if atom.blocker != portage_dep::Blocker::None {
        return false;
    }
    let Some(candidate) = entry_candidate_string(child) else {
        return false;
    };
    portage_dep::match_from_list(atom_text, &[candidate.as_str()]).is_some_and(|m| !m.is_empty())
}

/// The child indices of `node_idx` over merge-order-constraining edges
/// (`ignore_medium_post`: drop optional and runtime-post-only edges).
fn dep_children(entries: &[GraphEntry], node_idx: usize) -> Vec<usize> {
    let mut out = Vec::new();
    for edge in &entries[node_idx].deps {
        if edge.priority.optional || !(edge.priority.buildtime || edge.priority.runtime) {
            continue;
        }
        if let Some(i) = resolve_edge_target(entries, node_idx, edge)
            && !out.contains(&i)
        {
            out.push(i);
        }
    }
    out
}

/// The child index `pkg`'s transient build can use: `child`'s transient
/// instance when scheduled and matching all parent atoms from `pkg`, else
/// `child` unchanged.
// Portage: depgraph.py, _cycle_break_child
fn cycle_break_child(
    entries: &[GraphEntry],
    pkg_idx: usize,
    child_idx: usize,
    schedule: &CycleBreakSchedule,
) -> usize {
    let Some(child_cpv) = merge_bound_cpv(&entries[child_idx]) else {
        return child_idx;
    };
    let Some(solution) = schedule.get(&child_cpv) else {
        return child_idx;
    };
    let Some(transient_idx) = entries.iter().position(|e| {
        e.category == entries[child_idx].category
            && e.package == entries[child_idx].package
            && e.cycle_use_changes.as_ref() == Some(solution)
    }) else {
        return child_idx;
    };
    let mut atoms = Vec::new();
    for edge in &entries[pkg_idx].deps {
        if edge.category == entries[child_idx].category
            && edge.package == entries[child_idx].package
        {
            atoms.push(edge.atom.clone());
        }
    }
    if !atoms.is_empty()
        && atoms.iter().all(|atom| {
            parse_dep_atom(atom, "cycle_break")
                .is_some_and(|a| a.blocker != portage_dep::Blocker::None)
                || atom_matches_entry(atom, &entries[transient_idx])
        })
    {
        transient_idx
    } else {
        child_idx
    }
}

/// A path of dependencies by which building `pkg` with `new_use` still
/// needs one of `targets`, or `None`.
// Portage: depgraph.py, _cycle_break_path
pub(crate) fn cycle_break_path(
    entries: &[GraphEntry],
    pkg_idx: usize,
    new_use: &HashSet<String>,
    targets: &HashSet<String>,
    schedule: &CycleBreakSchedule,
) -> Option<Vec<String>> {
    let pkg_cpv = merge_bound_cpv(&entries[pkg_idx])?;
    if targets.is_empty() {
        return None;
    }
    let dropped = dropped_children(entries, pkg_idx, new_use);
    let mut paths: HashMap<usize, Vec<String>> = HashMap::new();
    let mut stack: Vec<usize> = Vec::new();
    for child_idx in dep_children(entries, pkg_idx) {
        if dropped.contains(&child_idx) {
            continue;
        }
        let child_idx = cycle_break_child(entries, pkg_idx, child_idx, schedule);
        let vacant = match paths.entry(child_idx) {
            std::collections::hash_map::Entry::Occupied(_) => continue,
            std::collections::hash_map::Entry::Vacant(vacant) => vacant,
        };
        let Some(cpv) = merge_bound_cpv(&entries[child_idx]) else {
            continue;
        };
        vacant.insert(vec![cpv]);
        stack.push(child_idx);
    }
    while let Some(node) = stack.pop() {
        let path = paths[&node].clone();
        if path
            .last()
            .is_some_and(|cpv| targets.contains(cpv.as_str()))
        {
            return Some(path);
        }
        for child_idx in dep_children(entries, node) {
            if child_idx == pkg_idx || paths.contains_key(&child_idx) {
                continue;
            }
            let Some(cpv) = merge_bound_cpv(&entries[child_idx]) else {
                continue;
            };
            if cpv == pkg_cpv {
                continue;
            }
            let mut child_path = path.clone();
            child_path.push(cpv);
            paths.insert(child_idx, child_path);
            stack.push(child_idx);
        }
    }
    None
}

/// The sorted `(flag, state)` union of `base` and `solution`, or `None`
/// when one flag is given both states.
fn combine_solution(
    base: &[(String, bool)],
    solution: &[(String, bool)],
) -> Option<CycleUseChanges> {
    let mut pairs: BTreeMap<&str, BTreeSet<bool>> = BTreeMap::new();
    for (flag, state) in base.iter().chain(solution.iter()) {
        pairs.entry(flag.as_str()).or_default().insert(*state);
    }
    if pairs.values().any(|states| states.len() != 1) {
        return None;
    }
    Some(
        pairs
            .into_iter()
            .map(|(flag, states)| {
                let state = *states.iter().next().expect("one state");
                (flag.to_string(), state)
            })
            .collect(),
    )
}

/// One `(package, solution)` candidate to build twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CycleBreakCandidate {
    pub(crate) cpv: String,
    pub(crate) entry_idx: usize,
    pub(crate) solution: CycleUseChanges,
}

/// Sort key for cycle-break candidates: smallest change, fewest enabled
/// flags, sorted flags, then CPV.
// Portage: depgraph.py, _cycle_solution_sort_key
pub(crate) fn cycle_solution_sort_key(
    a: &CycleBreakCandidate,
    b: &CycleBreakCandidate,
) -> std::cmp::Ordering {
    let key = |c: &CycleBreakCandidate| {
        (
            c.solution.len(),
            c.solution.iter().filter(|(_, state)| *state).count(),
            c.solution.clone(),
            c.cpv.clone(),
        )
    };
    key(a).cmp(&key(b))
}

/// Arguments of [`cycle_break_solutions_for_cycle`].
pub(crate) struct CycleBreakSolutionsArgs<'a> {
    pub(crate) cycle: &'a [String],
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) config: &'a Config,
    pub(crate) autounmask_use_changes: &'a [AutounmaskChange],
}

/// The cycle-break USE solutions for one cycle, keyed by changed package CPV.
pub(crate) fn cycle_break_solutions_for_cycle(
    args: CycleBreakSolutionsArgs<'_>,
) -> BTreeMap<String, Vec<CycleUseChanges>> {
    let (max_affecting_use, _) = circular_max_use_flags(args.config);
    circular_dep_search(CircularDepSearchArgs {
        cycle: args.cycle,
        repos: args.repos,
        config: args.config,
        autounmask_use_changes: args.autounmask_use_changes,
        entries: args.entries,
        max_affecting_use,
    })
    .cycle_break_solutions
}

/// Arguments of [`cycle_break_candidates`].
pub(crate) struct CycleBreakCandidatesArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) cycle: &'a [String],
    pub(crate) solutions: &'a BTreeMap<String, Vec<CycleUseChanges>>,
    pub(crate) schedule: &'a CycleBreakSchedule,
    pub(crate) bases: Option<&'a BTreeMap<String, CycleUseChanges>>,
    pub(crate) reaching: bool,
    /// Where a dependency of the transient build must be installed.
    pub(crate) roots: &'a [&'a Path],
    pub(crate) config: &'a Config,
}

/// The `(package, USE change)` pairs that could break `cycle`. With
/// `reaching=true`, only those whose transient build would still need the
/// rest of the cycle by another path.
// Portage: depgraph.py, _cycle_break_candidates
pub(crate) fn cycle_break_candidates(
    args: CycleBreakCandidatesArgs<'_>,
) -> Vec<CycleBreakCandidate> {
    let CycleBreakCandidatesArgs {
        entries,
        cycle,
        solutions,
        schedule,
        bases,
        reaching,
        roots,
        config,
    } = args;
    let cycle_set: HashSet<String> = cycle.iter().cloned().collect();
    let mut candidates = Vec::new();
    for (cpv, sols) in solutions {
        let Some(entry_idx) = entries.iter().position(|e| {
            e.cycle_use_changes.is_none() && merge_bound_cpv(e).as_deref() == Some(cpv.as_str())
        }) else {
            continue;
        };
        let entry = &entries[entry_idx];
        if entry.source == CandidateSource::Binary
            || merge_bound_cpv(entry).is_none()
            || entry.cycle_use_changes.is_some()
        {
            continue;
        }
        let base = bases
            .and_then(|b| b.get(cpv))
            .or_else(|| schedule.get(cpv))
            .cloned()
            .unwrap_or_default();
        for raw in sols {
            let Some(solution) = combine_solution(&base, raw) else {
                continue;
            };
            if solution == base {
                continue;
            }
            let new_use = cycle_break_use(entry, &solution);
            // The transient build only drops dependencies, so whichever way
            // a flag is turned, it must not need one that is still missing.
            if cycle_break_adds_deps(entries, entry, &new_use, roots, config) {
                continue;
            }
            let targets: HashSet<String> = cycle_set
                .iter()
                .filter(|c| c.as_str() != cpv.as_str())
                .cloned()
                .collect();
            let path = cycle_break_path(entries, entry_idx, &new_use, &targets, schedule);
            if path.is_some() != reaching {
                continue;
            }
            candidates.push(CycleBreakCandidate {
                cpv: cpv.clone(),
                entry_idx,
                solution,
            });
        }
    }
    candidates.sort_by(cycle_solution_sort_key);
    candidates.dedup();
    candidates
}

/// Arguments of [`cycle_break_find`].
pub(crate) struct CycleBreakFindArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) cycle: &'a [String],
    pub(crate) schedule: &'a CycleBreakSchedule,
    pub(crate) bases: Option<&'a BTreeMap<String, CycleUseChanges>>,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) config: &'a Config,
    pub(crate) roots: &'a [&'a Path],
    pub(crate) autounmask_use_changes: &'a [AutounmaskChange],
}

/// Candidates for `cycle`, or for a longer cycle that keeps them from
/// working, recurse up to the depth limit.
// Portage: depgraph.py, _cycle_break_find
pub(crate) fn cycle_break_find(
    args: &CycleBreakFindArgs<'_>,
    depth: usize,
) -> Vec<CycleBreakCandidate> {
    let solutions = cycle_break_solutions_for_cycle(CycleBreakSolutionsArgs {
        cycle: args.cycle,
        entries: args.entries,
        repos: args.repos,
        config: args.config,
        autounmask_use_changes: args.autounmask_use_changes,
    });
    let candidates = cycle_break_candidates(CycleBreakCandidatesArgs {
        entries: args.entries,
        cycle: args.cycle,
        solutions: &solutions,
        schedule: args.schedule,
        bases: args.bases,
        reaching: false,
        roots: args.roots,
        config: args.config,
    });
    if !candidates.is_empty() || depth >= MAX_CYCLE_BREAK_DEPTH {
        return candidates;
    }
    let mut out = Vec::new();
    let reaching = cycle_break_candidates(CycleBreakCandidatesArgs {
        entries: args.entries,
        cycle: args.cycle,
        solutions: &solutions,
        schedule: args.schedule,
        bases: args.bases,
        reaching: true,
        roots: args.roots,
        config: args.config,
    });
    let mut reaching = reaching;
    for cpv in args.cycle {
        let solution = args
            .bases
            .and_then(|b| b.get(cpv))
            .or_else(|| args.schedule.get(cpv))
            .cloned();
        if let Some(solution) = solution {
            // Already scheduled or base change for a cycle member.
            if let Some(entry_idx) = args.entries.iter().position(|e| {
                e.cycle_use_changes.is_none() && merge_bound_cpv(e).as_deref() == Some(cpv.as_str())
            }) {
                reaching.push(CycleBreakCandidate {
                    cpv: cpv.clone(),
                    entry_idx,
                    solution,
                });
            }
        }
    }
    let cycle_set: HashSet<String> = args.cycle.iter().cloned().collect();
    let mut seen: HashSet<(Vec<String>, CycleUseChanges)> = HashSet::new();
    for candidate in reaching {
        if !cycle_set.contains(&candidate.cpv) {
            continue;
        }
        let entry = &args.entries[candidate.entry_idx];
        let new_use = cycle_break_use(entry, &candidate.solution);
        let members: HashSet<String> = cycle_set
            .iter()
            .filter(|c| c.as_str() != candidate.cpv.as_str())
            .cloned()
            .collect();
        let Some(path) = cycle_break_path(
            args.entries,
            candidate.entry_idx,
            &new_use,
            &members,
            args.schedule,
        ) else {
            continue;
        };
        let Some(last) = path.last() else { continue };
        let Some(pos) = args.cycle.iter().position(|c| c == last) else {
            continue;
        };
        let mut longer = vec![candidate.cpv.clone()];
        longer.extend(path.clone());
        let mut p = pos;
        loop {
            p = (p + 1) % args.cycle.len();
            if args.cycle[p] == candidate.cpv {
                break;
            }
            longer.push(args.cycle[p].clone());
        }
        let unique: HashSet<&String> = longer.iter().collect();
        if unique.len() != longer.len()
            || !seen.insert((longer.clone(), candidate.solution.clone()))
        {
            continue;
        }
        let mut longer_bases = args.bases.cloned().unwrap_or_default();
        longer_bases.insert(candidate.cpv.clone(), candidate.solution.clone());
        out.extend(cycle_break_find(
            &CycleBreakFindArgs {
                entries: args.entries,
                cycle: &longer,
                schedule: args.schedule,
                bases: Some(&longer_bases),
                repos: args.repos,
                config: args.config,
                roots: args.roots,
                autounmask_use_changes: args.autounmask_use_changes,
            },
            depth + 1,
        ));
    }
    out
}

/// Arguments of [`schedule_cycle_break`].
pub(crate) struct ScheduleCycleBreakArgs<'a> {
    pub(crate) ctx: &'a ResolveCtx<'a>,
    pub(crate) config: &'a Config,
    pub(crate) pass: &'a PassResult,
    pub(crate) grown: &'a mut BacktrackParams,
    /// The restart cycles as merge-bound CPV lists.
    pub(crate) cycles: &'a [Vec<String>],
}

/// Record one package to build twice, or return `false` when none applies.
// Portage: depgraph.py, _schedule_cycle_break
pub(crate) fn schedule_cycle_break(args: ScheduleCycleBreakArgs<'_>) -> bool {
    let ScheduleCycleBreakArgs {
        ctx,
        config,
        pass,
        grown,
        cycles,
    } = args;
    let autounmask_changes: Vec<AutounmaskChange> = pass
        .autounmask_use_changes
        .iter()
        .cloned()
        .chain(pass.use_change_overlay.iter().cloned())
        .collect();
    let Some(cycle) = cycles
        .iter()
        .filter(|c| !c.is_empty())
        .min_by_key(|c| c.len())
        .cloned()
    else {
        return false;
    };
    // The graph the cycle solvers read already carries the transients
    // scheduled by earlier restarts, as Portage's `_serialize_tasks` applies
    // them before its no-leaf handling.
    let mut working = pass.entries.clone();
    if !grown.cycle_break.is_empty() {
        apply_cycle_break(&mut working, &grown.cycle_break, config, ctx.root);
    }
    let find = |cycle: &[String]| {
        cycle_break_find(
            &CycleBreakFindArgs {
                entries: &working,
                cycle,
                schedule: &grown.cycle_break,
                bases: None,
                repos: &ctx.repos,
                config,
                roots: &ctx.roots(),
                autounmask_use_changes: &autounmask_changes,
            },
            0,
        )
    };
    let mut candidates = find(&cycle);
    if candidates.is_empty() {
        let hard_cycles = find_hard_cycles(FindHardCyclesArgs {
            entries: &pass.entries,
            edge_kind_map: &pass.edge_kind_map,
            root: ctx.root,
            running_root: ctx.cross_root(),
            circular: &grown.circular_dependency,
            top_level_atoms: ctx.atoms,
            onlydeps: ctx.onlydeps,
        });
        if let Some(hard) = hard_cycles.iter().min_by_key(|c| c.len())
            && hard.iter().collect::<HashSet<_>>() != cycle.iter().collect::<HashSet<_>>()
        {
            candidates = find(hard);
        }
    }
    if candidates.is_empty() {
        return false;
    }
    if grown.cycle_break.len() >= MAX_CYCLE_BREAKS {
        // Changing the USE of an already scheduled transient build does not
        // add another package built twice.
        candidates.retain(|c| grown.cycle_break.contains_key(&c.cpv));
        if candidates.is_empty() {
            if !ctx.cycle_break_limit_shown.get() {
                ctx.cycle_break_limit_shown.set(true);
                eprintln!(
                    "!!! Refusing to build more than {MAX_CYCLE_BREAKS} packages twice in order to break circular dependencies."
                );
            }
            return false;
        }
    }
    candidates.sort_by(cycle_solution_sort_key);
    let candidate = candidates.remove(0);
    grown.cycle_break.insert(candidate.cpv, candidate.solution);
    true
}

/// Rewrite `entries` with the scheduled transient `--cycle-break` builds.
/// Returns `true` when a transient instance was added or an edge redirected.
// Portage: depgraph.py, _apply_cycle_break
pub(crate) fn apply_cycle_break(
    entries: &mut Vec<GraphEntry>,
    schedule: &CycleBreakSchedule,
    config: &Config,
    root: &Path,
) -> bool {
    if schedule.is_empty() {
        return false;
    }
    let mut transients: Vec<(usize, usize)> = Vec::new(); // (final_idx, transient_idx)
    for (cpv, solution) in schedule.iter() {
        let Some(final_idx) = entries.iter().position(|e| {
            e.cycle_use_changes.is_none() && merge_bound_cpv(e).as_deref() == Some(cpv.as_str())
        }) else {
            continue;
        };
        let already = entries.iter().any(|e| {
            e.category == entries[final_idx].category
                && e.package == entries[final_idx].package
                && e.cycle_use_changes.as_ref() == Some(solution)
        });
        if already {
            continue;
        }
        let new_use = cycle_break_use(&entries[final_idx], solution);
        let dropped = dropped_children(entries, final_idx, &new_use);
        let mut transient = entries[final_idx].clone();
        transient.cycle_use_changes = Some(solution.clone());
        transient.bootstrap = None;
        transient.cycle_targets.clear();
        // Parentage is rewritten below; the final build's owners do not
        // require the transient instance.
        transient.required_by.clear();
        transient.use_flags_display = cycle_break_display_use(&entries[final_idx], solution);
        let (installed, forced) =
            crate::resolve::bootstrap::boot_display_inputs(&entries[final_idx], root, config);
        let reinst: HashSet<String> = match &entries[final_idx].outcome {
            PretendOutcome::Reinstall { changed_flags, .. } => {
                changed_flags.iter().cloned().collect()
            }
            _ => HashSet::new(),
        };
        transient.use_expand_display = build_use_expand_display(BuildUseExpandDisplayArgs {
            use_flags_display: &transient.use_flags_display,
            config,
            installed: installed.as_ref(),
            forced: &forced,
            all_flags: true,
            reinst_flags: &reinst,
        });
        transient.use_expand_display_p = build_use_expand_display(BuildUseExpandDisplayArgs {
            use_flags_display: &transient.use_flags_display,
            config,
            installed: installed.as_ref(),
            forced: &forced,
            all_flags: false,
            reinst_flags: &reinst,
        });
        // Keep only the dependencies the reduced USE still requires.
        transient.deps = entries[final_idx]
            .deps
            .iter()
            .filter(|edge| {
                resolve_edge_target(entries, final_idx, edge).is_none_or(|i| !dropped.contains(&i))
            })
            .cloned()
            .collect();
        if let Some(input) = transient.dep_input.as_ref() {
            transient.dep_input = Some(std::sync::Arc::new(DepInput {
                metadata: input.metadata.clone(),
                use_flags: new_use,
            }));
        }
        let transient_idx = entries.len();
        entries.push(transient);
        transients.push((final_idx, transient_idx));
    }
    if transients.is_empty() {
        return false;
    }
    // Build transient instances against each other where they can.
    for &(_, transient_idx) in &transients {
        let pkg_idx = transients
            .iter()
            .find(|(_, t)| *t == transient_idx)
            .map(|(p, _)| *p)
            .expect("transient is paired with its final package");
        let edges = entries[transient_idx].deps.clone();
        for edge in edges {
            let Some(child_idx) = resolve_edge_target(entries, transient_idx, &edge) else {
                continue;
            };
            let child_transient = cycle_break_child(entries, pkg_idx, child_idx, schedule);
            if child_transient == child_idx {
                continue;
            }
            if let Some(solution) = entries[child_transient].cycle_use_changes.clone() {
                set_cycle_target(
                    &mut entries[transient_idx],
                    edge.category.clone(),
                    edge.package.clone(),
                    solution,
                );
            }
        }
    }
    // Redirect cycle-closing edges, repeating until nothing changes.
    let mut changed = true;
    while changed {
        changed = false;
        for &(pkg_idx, transient_idx) in &transients {
            let Some(pkg_cpv) = merge_bound_cpv(&entries[pkg_idx]) else {
                continue;
            };
            let snapshot = entries.clone();
            let Some((pkg_cat, pkg_pkg, _)) = split_cpv(&pkg_cpv) else {
                continue;
            };
            let descendants = bfs_descendants(&snapshot, pkg_idx);
            let transient_descendants = transient_descendants(&snapshot, pkg_idx, transient_idx);
            for parent_idx in 0..snapshot.len() {
                if parent_idx == transient_idx {
                    continue;
                }
                if !snapshot[parent_idx].deps.iter().any(|edge| {
                    edge.category == pkg_cat
                        && edge.package == pkg_pkg
                        && resolve_edge_target(&snapshot, parent_idx, edge) == Some(pkg_idx)
                }) {
                    continue;
                }
                if !descendants.contains(&parent_idx) || transient_descendants.contains(&parent_idx)
                {
                    continue;
                }
                let Some(solution) = snapshot[transient_idx].cycle_use_changes.clone() else {
                    continue;
                };
                set_cycle_target(
                    &mut entries[parent_idx],
                    pkg_cat.clone(),
                    pkg_pkg.clone(),
                    solution,
                );
                changed = true;
            }
        }
    }
    // Drop transient instances nothing uses, including those only used by
    // another dropped transient.
    loop {
        let used: HashSet<usize> = {
            let mut used = HashSet::new();
            for (i, entry) in entries.iter().enumerate() {
                if transients.iter().any(|(_, t)| *t == i)
                    && !entries[i].cycle_use_changes.is_some()
                {
                    continue;
                }
                for edge in &entry.deps {
                    if let Some(j) = resolve_edge_target(entries, i, edge)
                        && transients.iter().any(|(_, t)| *t == j)
                    {
                        used.insert(j);
                    }
                }
            }
            used
        };
        let Some(&(_, remove_idx)) = transients.iter().find(|(_, t)| !used.contains(t)) else {
            break;
        };
        let solution = entries[remove_idx].cycle_use_changes.clone();
        let cat = entries[remove_idx].category.clone();
        let pkg = entries[remove_idx].package.clone();
        entries.remove(remove_idx);
        transients.retain(|(_, t)| *t != remove_idx);
        // Shift any indices above the removed one.
        let shift = |t: usize| if t > remove_idx { t - 1 } else { t };
        for (p, t) in &mut transients {
            *p = shift(*p);
            *t = shift(*t);
        }
        for entry in entries.iter_mut() {
            entry.cycle_targets.retain(|(c, p, target)| {
                !(c == &cat && p == &pkg && Some(target) == solution.as_ref())
            });
        }
    }
    // Rebuild `required_by` for cps holding a transient instance from the
    // rewritten edges, so the final build is no longer named as the owner of
    // a dependency that targets the transient (and the reverse).
    let transient_cps: HashSet<(String, String)> = entries
        .iter()
        .filter(|e| e.cycle_use_changes.is_some())
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    for entry in entries.iter_mut() {
        if transient_cps.contains(&(entry.category.clone(), entry.package.clone())) {
            entry.required_by.clear();
        }
    }
    let owners: Vec<(String, String, Vec<usize>)> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let targets: Vec<usize> = e
                .deps
                .iter()
                .filter_map(|edge| resolve_edge_target(entries, i, edge))
                .collect();
            (e.category.clone(), e.package.clone(), targets)
        })
        .collect();
    for (cat, pkg, targets) in owners {
        for target in targets {
            if !transient_cps.contains(&(
                entries[target].category.clone(),
                entries[target].package.clone(),
            )) {
                continue;
            }
            let owner = (cat.clone(), pkg.clone());
            if !entries[target].required_by.contains(&owner) {
                entries[target].required_by.push(owner);
            }
        }
    }
    true
}

/// Set the redirect target of `entry` for dependency `(category, package)`.
fn set_cycle_target(
    entry: &mut GraphEntry,
    category: String,
    package: String,
    solution: CycleUseChanges,
) {
    entry
        .cycle_targets
        .retain(|(c, p, _)| !(c == &category && p == &package));
    entry.cycle_targets.push((category, package, solution));
}

fn bfs_descendants(entries: &[GraphEntry], start: usize) -> HashSet<usize> {
    let mut seen = HashSet::from([start]);
    let mut stack = vec![start];
    while let Some(node) = stack.pop() {
        for child in dep_children(entries, node) {
            if seen.insert(child) {
                stack.push(child);
            }
        }
    }
    seen
}

fn transient_descendants(
    entries: &[GraphEntry],
    pkg_idx: usize,
    transient_idx: usize,
) -> HashSet<usize> {
    let mut seen = HashSet::new();
    let mut stack = vec![transient_idx];
    while let Some(node) = stack.pop() {
        for child in dep_children(entries, node) {
            if child == pkg_idx || !seen.insert(child) {
                continue;
            }
            stack.push(child);
        }
    }
    seen
}

/// The remaining dependency cycles after a transient rewrite, as merge-bound
/// CPV lists. Edges target the exact instance (`cycle_targets`); transient
/// instances are only reached when explicitly targeted.
// Portage: depgraph.py, _serialize_tasks (get_cycles after _apply_cycle_break)
pub(crate) fn remaining_cycles(entries: &[GraphEntry], root: &Path) -> Vec<Vec<String>> {
    let mut adj: Vec<Vec<(usize, bool)>> = vec![Vec::new(); entries.len()];
    for (i, entry) in entries.iter().enumerate() {
        if merge_bound_cpv(entry).is_none() {
            continue;
        }
        for edge in &entry.deps {
            if edge.priority.optional || !(edge.priority.buildtime || edge.priority.runtime) {
                continue;
            }
            let Some(j) = resolve_edge_target(entries, i, edge) else {
                continue;
            };
            if merge_bound_cpv(&entries[j]).is_none() {
                continue;
            }
            if i == j && !edge.priority.buildtime {
                continue;
            }
            if dep_edge_satisfied_by_installed(root, edge, Some(&entries[j])) {
                continue;
            }
            if let Some(slot) = adj[i].iter_mut().find(|(t, _)| *t == j) {
                slot.1 |= edge.priority.buildtime;
            } else {
                adj[i].push((j, edge.priority.buildtime));
            }
        }
    }
    let mut cycles: Vec<Vec<String>> = Vec::new();
    for u in 0..entries.len() {
        for &(v, hard) in &adj[u] {
            if !hard {
                continue;
            }
            let mut prev: HashMap<usize, usize> = HashMap::new();
            let mut seen: HashSet<usize> = HashSet::from([v]);
            let mut frontier = vec![v];
            let mut found = false;
            while !frontier.is_empty() && !found {
                let mut next = Vec::new();
                for &x in &frontier {
                    for &(w, _) in &adj[x] {
                        if w == u {
                            prev.insert(w, x);
                            found = true;
                            break;
                        }
                        if seen.insert(w) {
                            prev.insert(w, x);
                            next.push(w);
                        }
                    }
                    if found {
                        break;
                    }
                }
                frontier = next;
            }
            if !found {
                continue;
            }
            let mut rev = vec![u];
            let mut cur = u;
            while cur != v {
                cur = prev[&cur];
                rev.push(cur);
            }
            rev.reverse();
            rev.truncate(rev.len().saturating_sub(1));
            let mut cycle = vec![u];
            cycle.extend(rev);
            let cpvs: Vec<String> = cycle
                .iter()
                .filter_map(|&i| merge_bound_cpv(&entries[i]))
                .collect();
            if cpvs.len() == cycle.len() && !cycles.contains(&cpvs) {
                cycles.push(cpvs);
            }
        }
    }
    cycles
}

/// The `package`/`use_changes` hint entries for a circular report, best
/// first; empty when there is no cycle-break candidate.
#[allow(clippy::too_many_arguments)]
pub(crate) fn cycle_break_hints(
    entries: &[GraphEntry],
    cycle: &[String],
    repos: &[RepoConfig],
    config: &Config,
    autounmask_use_changes: &[AutounmaskChange],
    schedule: &CycleBreakSchedule,
    roots: &[&Path],
) -> Vec<(String, CycleUseChanges)> {
    let solutions = cycle_break_solutions_for_cycle(CycleBreakSolutionsArgs {
        cycle,
        entries,
        repos,
        config,
        autounmask_use_changes,
    });
    let mut candidates = cycle_break_candidates(CycleBreakCandidatesArgs {
        entries,
        cycle,
        solutions: &solutions,
        schedule,
        bases: None,
        reaching: false,
        roots,
        config,
    });
    candidates.sort_by(cycle_solution_sort_key);
    let mut grouped: Vec<(String, CycleUseChanges)> = Vec::new();
    let mut seen: BTreeSet<(String, CycleUseChanges)> = BTreeSet::new();
    for candidate in candidates {
        if seen.insert((candidate.cpv.clone(), candidate.solution.clone())) {
            grouped.push((candidate.cpv, candidate.solution));
        }
    }
    grouped
}

/// The exact `--cycle-break=y` hint for one package and USE change.
// Portage: depgraph.py, _cycle_break_hint
pub fn cycle_break_hint(cpv: &str, solution: &[(String, bool)]) -> String {
    let mut flags = solution
        .iter()
        .map(|(flag, state)| {
            if *state {
                flag.clone()
            } else {
                format!("-{flag}")
            }
        })
        .collect::<Vec<_>>();
    // Sorted as rendered tokens, so `-a` comes before `b`.
    flags.sort();
    let flags = flags.join(" ");
    format!(
        "Alternatively, emerge --cycle-break=y might build {cpv} twice,\n\
         first with USE=\"{flags}\" and then as requested.\n"
    )
}
