//! Per-run lookups shared by the digraph build.

use crate::merge_order::*;
use crate::parse_dep_atom;

/// Shared prelude of `build_digraph` and `kept_alt_branches`: the `cat/pkg`
/// index, installed flags, and per-entry candidate strings.
pub(crate) struct DigraphPrelude<'a> {
    pub(crate) cp_indices: HashMap<(&'a str, &'a str), Vec<usize>>,
    pub(crate) installed: Vec<bool>,
    pub(crate) entry_candidate: Vec<Option<String>>,
}

/// Arguments of [`DigraphPrelude::select_dep_target`].
pub(crate) struct SelectDepTargetArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) from: usize,
    pub(crate) from_deps: &'a [DepEdge],
    pub(crate) ei: usize,
    pub(crate) suppressed: &'a HashSet<usize>,
    pub(crate) merge_bound_only: bool,
}

impl DigraphPrelude<'_> {
    /// Narrow every edge to the entries its atom actually matches (version /
    /// slot / repo); keep the edge when the match cannot be decided.
    /// Portage: depgraph.py, _create_graph (_select_pkg_highest_available)
    pub(crate) fn edge_matches(&self, atom: &str, j: usize) -> bool {
        let Some(cand) = self.entry_candidate[j].as_deref() else {
            return true;
        };
        match portage_dep::match_from_list(atom, &[cand]) {
            Some(m) => !m.is_empty(),
            None => true,
        }
    }

    /// Resolve one dep atom to a single package: prefer a merge-bound entry,
    /// then the highest version by `vercmp`; first on ties.
    ///
    /// `merge_bound_only` is the one difference between the two callers:
    /// `false` for `build_digraph` (nomerge nodes are legitimate edges),
    /// `true` for tree display (installed entries render no line).
    /// Portage: depgraph.py, _create_graph (_select_pkg_highest_available,
    /// _minimize_children)
    pub(crate) fn select_dep_target(&self, args: SelectDepTargetArgs<'_>) -> Option<usize> {
        let SelectDepTargetArgs {
            entries,
            from,
            from_deps,
            ei,
            suppressed,
            merge_bound_only,
        } = args;
        let edge = &from_deps[ei];
        // Sibling edges selecting the same cp: the minimize universe.
        let cp = (edge.category.as_str(), edge.package.as_str());
        let sib_eis: Vec<usize> = from_deps
            .iter()
            .enumerate()
            .filter(|(si, se)| {
                (se.category.as_str(), se.package.as_str()) == cp && !suppressed.contains(si)
            })
            .map(|(si, _)| si)
            .collect();
        let sib_sets: Vec<Vec<usize>> = sib_eis
            .iter()
            .map(|&si| self.match_candidates(entries, from, &from_deps[si], merge_bound_only))
            .collect();
        let own = sib_eis
            .iter()
            .position(|&si| si == ei)
            .map(|pos| &sib_sets[pos]);
        let own = own?;
        if own.len() < 2 {
            return Self::rank_best(entries, &self.installed, own.iter().copied());
        }
        // A `NoVisibleCandidate` entry never eliminates and is never eliminated.
        let is_nvc = |j: &usize| matches!(entries[*j].outcome, PretendOutcome::NoVisibleCandidate);
        // Elimination order: installed first, then ascending version.
        let mut union: Vec<usize> = Vec::new();
        for set in &sib_sets {
            for &j in set {
                if !union.contains(&j) {
                    union.push(j);
                }
            }
        }
        union.sort_by(|&a, &b| {
            // Installed sorts before merge-bound so installed
            // candidates are eliminated first, like Portage's.
            match (self.installed[a], self.installed[b]) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => version_order(outcome_version(&entries[a]), outcome_version(&entries[b])),
            }
        });
        let mut alive: HashSet<usize> = union.iter().copied().collect();
        for &p in &union {
            if is_nvc(&p) || !alive.contains(&p) {
                continue;
            }
            let mut shared_by_all = false;
            for set in &sib_sets {
                if set.contains(&p) {
                    if set
                        .iter()
                        .filter(|q| alive.contains(q) && !is_nvc(q))
                        .count()
                        < 2
                    {
                        shared_by_all = false;
                        break;
                    }
                    shared_by_all = true;
                }
            }
            if shared_by_all {
                alive.remove(&p);
            }
        }
        Self::rank_best(
            entries,
            &self.installed,
            own.iter().copied().filter(|j| alive.contains(j)),
        )
    }

    /// The per-atom candidate entries: same-cp entries the atom matches, minus
    /// removals (and, under `merge_bound_only`, the parent and installed nodes).
    pub(crate) fn match_candidates(
        &self,
        entries: &[GraphEntry],
        from: usize,
        edge: &DepEdge,
        merge_bound_only: bool,
    ) -> Vec<usize> {
        let Some(idxs) = self
            .cp_indices
            .get(&(edge.category.as_str(), edge.package.as_str()))
        else {
            return Vec::new();
        };
        // Uninstall entries are skipped, so "merge-bound" is "not installed".
        let merge_bound = |j: usize| !self.installed[j];
        // A `--cycle-break` edge points at the exact transient instance when
        // redirected; otherwise transient instances never satisfy an edge on
        // their own (the final build does).
        let cycle_target = entries[from]
            .cycle_targets
            .iter()
            .find(|(c, p, _)| c == edge.category.as_str() && p == edge.package.as_str())
            .map(|(_, _, solution)| solution.clone())
            // The redirect is per package: an atom on another slot or version
            // than the transient's keeps its own target.
            .filter(|target| {
                idxs.iter().any(|&j| {
                    entries[j].cycle_use_changes.as_ref() == Some(target)
                        && self.edge_matches(&edge.atom, j)
                })
            });
        let cands: Vec<usize> = idxs
            .iter()
            .copied()
            .filter(|&j| {
                if !self.edge_matches(&edge.atom, j) {
                    return false;
                }
                if matches!(entries[j].outcome, PretendOutcome::Uninstall { .. }) {
                    return false;
                }
                if merge_bound_only && (j == from || !merge_bound(j)) {
                    return false;
                }
                match &cycle_target {
                    Some(target) => entries[j].cycle_use_changes.as_ref() == Some(target),
                    None => entries[j].cycle_use_changes.is_none(),
                }
            })
            .collect();
        // Edges land on the resolving-root instance, never a same-cp other-root sibling.
        let want = crate::dep_child_root(entries[from].targets_running_root, edge.key);
        let rooted: Vec<usize> = cands
            .iter()
            .copied()
            .filter(|&j| entries[j].targets_running_root == want)
            .collect();
        let cands = if rooted.is_empty() { cands } else { rooted };
        self.narrow_by_use(entries, &edge.atom, cands)
    }

    /// USE-aware narrowing of multi-instance matches: an atom with use-deps never
    /// edges to an instance that cannot satisfy them. Only ever removes a
    /// provably-wrong edge; anything undecidable keeps the unfiltered set.
    pub(crate) fn narrow_by_use(
        &self,
        entries: &[GraphEntry],
        atom: &str,
        cands: Vec<usize>,
    ) -> Vec<usize> {
        if cands.len() < 2 {
            return cands;
        }
        let Some(parsed) = parse_dep_atom(atom, "prelude_atom") else {
            return cands;
        };
        let use_deps = parsed.use_deps.unwrap_or_default();
        if use_deps.is_empty() {
            return cands;
        }
        let mut kept = Vec::new();
        let mut carriers = Vec::new();
        for &j in &cands {
            let display = &entries[j].use_flags_display;
            if display.is_empty() {
                return cands;
            }
            let declared: HashSet<String> = display.iter().map(|(flag, _)| flag.clone()).collect();
            let enabled: HashSet<String> = display
                .iter()
                .filter(|(_, on)| *on)
                .map(|(flag, _)| flag.clone())
                .collect();
            if portage_dep::use_deps_satisfied(&use_deps, &declared, &enabled) {
                kept.push(j);
            }
            // An instance declaring every named flag keeps the edge even when the
            // current USE mismatches (the walk may have landed the atom there).
            if use_deps
                .iter()
                .all(|d| d.default.is_some() || declared.contains(&d.flag))
            {
                carriers.push(j);
            }
        }
        if !kept.is_empty() {
            kept
        } else if !carriers.is_empty() {
            carriers
        } else {
            cands
        }
    }

    /// Ranking over a fixed candidate set: merge-bound first, then highest version.
    pub(crate) fn rank_best(
        entries: &[GraphEntry],
        installed: &[bool],
        cands: impl Iterator<Item = usize>,
    ) -> Option<usize> {
        let merge_bound = |j: usize| !installed[j];
        let mut best: Option<usize> = None;
        for j in cands {
            best = Some(match best {
                None => j,
                Some(b) => {
                    let better = match (merge_bound(j), merge_bound(b)) {
                        (true, false) => true,
                        (false, true) => false,
                        _ => {
                            let bv = outcome_version(&entries[b]).unwrap_or("");
                            let jv = outcome_version(&entries[j]).unwrap_or("");
                            portage_versions::vercmp(jv, bv).is_some_and(|o| o > 0)
                        }
                    };
                    if better { j } else { b }
                }
            });
        }
        best
    }
}

pub(crate) fn digraph_prelude<'a>(entries: &'a [GraphEntry], root: &Path) -> DigraphPrelude<'a> {
    let mut cp_indices: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cp_indices
            .entry((e.category.as_str(), e.package.as_str()))
            .or_default()
            .push(i);
    }
    let installed: Vec<bool> = entries
        .iter()
        .map(|e| {
            matches!(
                e.outcome,
                PretendOutcome::AlreadyInstalled { .. } | PretendOutcome::NoVisibleCandidate
            )
        })
        .collect();
    let entry_candidate: Vec<Option<String>> = entries
        .iter()
        .map(|e| {
            let ver = entry_version(e)?;
            let (slot, sub_slot) = match (e.slot.as_deref(), e.sub_slot.as_deref()) {
                (Some(s), Some(ss)) => (s.to_string(), ss.to_string()),
                _ => read_vdb_slot(root, &e.category, &e.package, ver),
            };
            let repo = e.repo_name.as_deref().unwrap_or("gentoo");
            Some(format!(
                // match-str-ok: merge-list entry (Option slot/repo, vdb fallback), not a Candidate
                "{}/{}-{ver}:{slot}/{sub_slot}::{repo}",
                e.category, e.package
            ))
        })
        .collect();
    DigraphPrelude {
        cp_indices,
        installed,
        entry_candidate,
    }
}
