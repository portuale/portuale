//! Target slot selection, atom slot pinning, dep-tree arm filtering and bounded-deep reachability.

use crate::solver_bridge::*;
use portage_solver::{Dep, DepEntry, Version};

/// Named slot from a target atom's `:slot` part, if it names one
/// (`SlotDep`'s fields are private, so this reads its `Display`).
pub(crate) fn target_slot(dep: &Dep) -> Option<String> {
    let text = dep.slot_dep.as_ref().map(|slot| format!("{slot}"))?;
    if text.starts_with('=') || text.starts_with('*') {
        return None;
    }
    let named = text.split('/').next().unwrap_or("");
    let named = named.strip_suffix('=').unwrap_or(named);
    if named.is_empty() {
        None
    } else {
        Some(named.to_string())
    }
}

/// Slots a bare target atom selects, like Portage's `_greedy_slots`: the slot
/// of the best visible version matching `versions`, plus, under `update`, each
/// installed slot whose own best match is lower. Empty when nothing matches.
// Portage: depgraph.py, _greedy_slots
pub(crate) fn target_slots(
    lazy: &LazyRepo,
    cp: &str,
    versions: &portage_atom_pubgrub::PortageVersionSet,
    installed_slots: &[String],
    update: bool,
) -> Vec<String> {
    let Ok(loaded) = lazy.load_versions(cp) else {
        return Vec::new();
    };
    let mut best: HashMap<&str, Version> = HashMap::new();
    for v in loaded.iter() {
        let Ok(version) = Version::parse(&v.version) else {
            continue;
        };
        if !versions.contains(&version) {
            continue;
        }
        let slot = best
            .entry(v.slot.as_str())
            .or_insert_with(|| version.clone());
        if version > *slot {
            *slot = version;
        }
    }
    let Some((top_slot, top)) = best.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))) else {
        return Vec::new();
    };
    let (top_slot, top) = (top_slot.to_string(), top.clone());
    let pairs: Vec<(&str, &Version)> = best.iter().map(|(s, v)| (*s, v)).collect();
    // The slot filter is shared with the default solver's greedy expansion.
    let mut slots = super::greedy_slots_below_best(
        super::GreedySlotsBelowBestArgs {
            top_slot: &top_slot,
            top: &top,
            per_slot_best: &pairs,
            installed_slots,
            update,
        },
        |a, b| a < b,
    );
    if slots.len() > 1 {
        slots = greedy_blocker_lookahead(lazy, cp, versions, &loaded, slots);
    }
    slots
}

/// The second `_greedy_slots` pass: drop an added slot whose best package and
/// the overall best block each other, then the lower of mutually blocking
/// added slots. `slots` is the top slot first; the shared default-solver
/// revision runs over each slot's best loaded candidate.
// Portage: depgraph.py, _greedy_slots (blocker_lookahead=True)
pub(crate) fn greedy_blocker_lookahead(
    lazy: &LazyRepo,
    cp: &str,
    versions: &portage_atom_pubgrub::PortageVersionSet,
    loaded: &[LoadedVersion],
    slots: Vec<String>,
) -> Vec<String> {
    let Some((category, package)) = cp.split_once('/') else {
        return slots;
    };
    let Ok(candidates) = lazy.gate().repo_candidates(category, package) else {
        return slots;
    };
    let visible: HashSet<(&str, &str)> = loaded
        .iter()
        .map(|v| (v.slot.as_str(), v.version.as_str()))
        .collect();
    let best_in = |slot: &str| -> Option<&Candidate> {
        candidates
            .iter()
            .filter(|c| c.slot == slot && visible.contains(&(c.slot.as_str(), c.version.as_str())))
            .filter(|c| Version::parse(&c.version).is_ok_and(|version| versions.contains(&version)))
            .max_by(|a, b| super::vercmp_ordering(&a.version, &b.version))
    };
    let Some(top) = best_in(&slots[0]) else {
        return slots;
    };
    let per_slot_best: Vec<(String, &Candidate)> = slots[1..]
        .iter()
        .filter_map(|slot| best_in(slot).map(|c| (slot.clone(), c)))
        .collect();
    let key = (category.to_string(), package.to_string());
    let kept = greedy_lookahead_for(lazy, &key, top, slots[1..].to_vec(), &per_slot_best);
    std::iter::once(slots[0].clone()).chain(kept).collect()
}

/// The walk's blocker lookahead: with a `||` group it picks each arm the
/// shared `installed_consumer_or_selection` way; without one the flat helper
/// is identical and avoids building a resolver context.
fn greedy_lookahead_for(
    lazy: &LazyRepo,
    key: &(String, String),
    top: &Candidate,
    slots: Vec<String>,
    per_slot_best: &[(String, &Candidate)],
) -> Vec<String> {
    let has_or = lazy
        .record(&format!("{}/{}", key.0, key.1), &top.version)
        .is_some_and(|record| record.deps.iter().flatten().any(entry_has_choice_group));
    if has_or && let Ok(ctx) = crate::ResolveCtx::new(&lazy.req) {
        return super::greedy_lookahead_in(crate::GreedyLookaheadArgs {
            ctx: Some(&ctx),
            config: &lazy.config,
            key,
            top,
            slots,
            per_slot_best,
        });
    }
    super::greedy_lookahead(&lazy.config, key, top, slots, per_slot_best)
}

fn entry_has_choice_group(entry: &DepEntry) -> bool {
    match entry {
        DepEntry::AnyOf(children)
        | DepEntry::ExactlyOneOf(children)
        | DepEntry::AtMostOneOf(children) => !children.is_empty(),
        DepEntry::AllOf(children) => children.iter().any(entry_has_choice_group),
        DepEntry::UseConditional { children, .. } => children.iter().any(entry_has_choice_group),
        DepEntry::Atom(_) => false,
    }
}

/// The target `(cp, version)` picks `--onlydeps` arrives at before the engine
/// solve: the versions whose dependencies are pulled in, the target itself
/// staying out of the slot graph.
pub(crate) fn onlydeps_target_cvps(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for atom in &req.atoms {
        let Ok(dep) = Dep::parse(atom) else {
            continue;
        };
        if dep.blocker.is_some() {
            continue;
        }
        for (cp, version) in onlydeps_atom_cvps(req, lazy, installed, (atom, &dep)) {
            out.push((cp, version));
        }
    }
    out
}

fn onlydeps_atom_cvps(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    (atom, dep): (&str, &Dep),
) -> Vec<(String, String)> {
    let cp = format!("{}", dep.cpn);
    let versions = atom_versions(dep);
    let slots = root_target_slots(req, lazy, installed, (atom, dep), &versions);
    let Ok(loaded) = lazy.load_versions(&cp) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for slot in slots {
        let mut best: Option<Version> = None;
        for record in loaded.iter().filter(|record| record.slot == slot) {
            let Ok(version) = Version::parse(&record.version) else {
                continue;
            };
            if versions.contains(&version) && best.as_ref().is_none_or(|top| version > *top) {
                best = Some(version);
            }
        }
        if let Some(version) = best {
            out.push((cp.clone(), version.to_string()));
        }
    }
    out
}

/// Root atoms the engine solves under `--onlydeps`: each requested target's
/// dependencies (leaving the target out of its slot), or the original atom
/// when no target version could be picked.
pub(crate) fn onlydeps_target_atoms(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for atom in &req.atoms {
        let dep = Dep::parse(atom).map_err(|e| format!("invalid atom {atom:?}: {e:?}"))?;
        if dep.blocker.is_some() {
            continue;
        }
        let cvps = onlydeps_atom_cvps(req, lazy, installed, (atom, &dep));
        if cvps.is_empty() {
            out.push(atom.clone());
            continue;
        }
        for (cp, version) in cvps {
            out.extend(onlydeps_dep_atoms(req, lazy, &cp, &version));
        }
    }
    Ok(out)
}

/// Active dependency atoms of one `--onlydeps` target version, with the
/// target's dependency keys and `||` arms selected the shared way.
fn onlydeps_dep_atoms(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    cp: &str,
    version: &str,
) -> Vec<String> {
    let Some(record) = lazy.record(cp, version) else {
        return Vec::new();
    };
    let use_set = lazy.use_of(&record);
    let use_set = use_set.as_ref();
    let dnf = apply_overlap_dnf(record.deps.clone(), use_set);
    let ranked = rank_or_alternatives(lazy, cp, dnf, use_set);
    let blanks_runtime = !req.onlydeps_with_rdeps;
    let blanks_idepend = blanks_runtime && !req.onlydeps_with_ideps;
    const KEYS: [&str; 5] = ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"];
    let mut out = Vec::new();
    for (key_idx, entries) in ranked.iter().enumerate() {
        if !crate::onlydeps_walk_dep_key(crate::OnlydepsWalkDepKeyArgs {
            key: KEYS[key_idx],
            onlydeps_blanks_runtime: blanks_runtime,
            onlydeps_blanks_idepend: blanks_idepend,
        }) {
            continue;
        }
        let mut atoms = Vec::new();
        walk_active_dep_atoms(
            entries,
            use_set,
            true,
            &mut |dep| dep.blocker.is_none(),
            &mut atoms,
        );
        out.extend(atoms.into_iter().map(|dep| dep.to_string()));
    }
    out
}

/// Root-target slots for one request atom: a named `:slot` pins one, else S1's
/// Portage `_greedy_slots` choice. Shared by the target list and `KeptInstalled`
/// so the rebuild set follows the exact slot decision the solve runs under.
// Portage: depgraph.py, _greedy_slots
pub(crate) fn root_target_slots(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    (atom, dep): (&str, &Dep),
    versions: &portage_atom_pubgrub::PortageVersionSet,
) -> Vec<String> {
    match target_slot(dep) {
        Some(slot) => vec![slot],
        None => {
            let cp = format!("{}", dep.cpn);
            let installed_slots: Vec<String> = installed
                .iter()
                .filter(|i| i.is_cp(&cp))
                .map(|i| i.slot.clone())
                .collect();
            // A set member never expands to lower slots.
            // Portage: depgraph.py, select_files (`isinstance(arg, AtomArg)`)
            let update = req.update && !req.set_args.contains(atom);
            target_slots(lazy, &cp, versions, &installed_slots, update)
        }
    }
}

/// The version range one atom allows.
pub(crate) fn atom_versions(dep: &Dep) -> portage_atom_pubgrub::PortageVersionSet {
    match (&dep.op, &dep.version) {
        (Some(op), Some(version)) => {
            portage_atom_pubgrub::PortageVersionSet::from_operator(*op, dep.glob, version.clone())
        }
        _ => portage_atom_pubgrub::PortageVersionSet::any(),
    }
}

/// Atoms of one package written side by side (`>=x-1` and `<x-2`) are pinned
/// to a slot when every version satisfying all of them is in that slot. The
/// engine solves each atom alone and would add another slot for one of them.
pub(crate) fn join_same_package_atoms(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    classes: [Vec<DepEntry>; 5],
) -> [Vec<DepEntry>; 5] {
    classes.map(|entries| join_in_group(lazy, installed, entries))
}

/// [`join_same_package_atoms`] over one group and the groups inside it. `||`
/// and its relatives are left alone: their members are alternatives.
pub(crate) fn join_in_group(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    mut entries: Vec<DepEntry>,
) -> Vec<DepEntry> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for entry in &entries {
        if let DepEntry::Atom(dep) = entry
            && dep.blocker.is_none()
        {
            *counts.entry(format!("{}", dep.cpn)).or_default() += 1;
        }
    }
    let joint: HashMap<String, String> = if counts.values().any(|&n| n > 1) {
        let mut atoms: HashMap<String, Vec<Dep>> = HashMap::new();
        for entry in &entries {
            if let DepEntry::Atom(dep) = entry
                && dep.blocker.is_none()
                && counts.get(&format!("{}", dep.cpn)).copied().unwrap_or(0) > 1
            {
                atoms
                    .entry(format!("{}", dep.cpn))
                    .or_default()
                    .push(dep.clone());
            }
        }
        atoms
            .into_iter()
            .filter_map(|(cp, atoms)| {
                let slot = only_joint_slot(lazy, installed, &cp, &atoms)?;
                Some((cp, slot))
            })
            .collect()
    } else {
        HashMap::new()
    };
    for entry in &mut entries {
        match entry {
            DepEntry::Atom(dep) if dep.blocker.is_none() && !names_a_slot(dep) => {
                if let Some(slot) = joint.get(&format!("{}", dep.cpn)) {
                    pin_slot(dep, slot);
                }
            }
            DepEntry::AnyOf(children) => {
                *children = children
                    .iter()
                    .map(|child| {
                        join_in_group(lazy, installed, vec![child.clone()])
                            .into_iter()
                            .next()
                            .unwrap_or_else(|| child.clone())
                    })
                    .collect();
            }
            DepEntry::AllOf(children) | DepEntry::UseConditional { children, .. } => {
                *children = join_in_group(lazy, installed, std::mem::take(children));
            }
            _ => {}
        }
    }
    entries
}

pub(crate) fn names_a_slot(dep: &Dep) -> bool {
    target_slot(dep).is_some()
}

/// The one slot holding every version of `cp` that all `atoms` allow. `None`
/// when no version does, or when they are spread over several slots.
pub(crate) fn only_joint_slot(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    cp: &str,
    atoms: &[Dep],
) -> Option<String> {
    let ranges: Vec<_> = atoms.iter().map(atom_versions).collect();
    let pins: Vec<Option<String>> = atoms.iter().map(target_slot).collect();
    let loaded = lazy.load_versions(cp).ok()?;
    let known = loaded
        .iter()
        .map(|v| (v.version.as_str(), v.slot.as_str()))
        .chain(
            installed
                .iter()
                .filter(|i| i.is_cp(cp))
                .map(|i| (i.version.as_str(), i.slot.as_str())),
        );
    let mut joint = None;
    for (version, slot) in known {
        let Ok(version) = Version::parse(version) else {
            continue;
        };
        if pins.iter().flatten().any(|pin| pin != slot) {
            continue;
        }
        if !ranges.iter().all(|range| range.contains(&version)) {
            continue;
        }
        if joint.is_some_and(|other| other != slot) {
            return None;
        }
        joint = Some(slot);
    }
    joint.map(str::to_string)
}

/// Adds `:slot` to an atom that names none, keeping a `:=` operator.
pub(crate) fn pin_slot(dep: &mut Dep, slot: &str) {
    use portage_atom::{Slot, SlotDep};
    let Ok(slot) = Slot::parse(slot) else {
        return;
    };
    let op = match dep.slot_dep {
        Some(SlotDep::Operator(op)) => Some(op),
        _ => None,
    };
    dep.slot_dep = Some(SlotDep::Slot {
        slot: Some(slot),
        op,
    });
}

/// Drops the `||` arms no package can satisfy: an arm naming a cp with no
/// visible version (none in the closure, or all masked) and no installed instance. The
/// pubgrub crate drops a dependency on an unknown package, so such an arm
/// would count as satisfied with empty dependencies. A group with no
/// satisfiable arm is kept whole, so the miss is still reported.
pub(crate) fn absent_cp(lazy: &LazyRepo, installed: &[super::InstalledPackage], cp: &str) -> bool {
    !installed.iter().any(|inst| inst.is_cp(cp))
        && lazy
            .load_versions(cp)
            .map_or(true, |versions| versions.is_empty())
}

/// A cp with no repo directory, offered version or installed instance at all:
/// a masked cp still has a repo directory, so its dependents keep the walk's
/// mask/autounmask report instead of being silently skipped.
pub(crate) fn unavailable_cp(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    cp: &str,
) -> bool {
    absent_cp(lazy, installed, cp) && !cp_exists(&lazy.repos, &lazy.categories.set, cp)
}

/// Referenced CPNs of parsed dep entries under a USE set: conditional
/// branches the flags switch off contribute nothing (the engine evaluates
/// the same way), every choice-group branch is followed (the closure's
/// over-approximation: branch choice needs the solved plan), and blockers
/// are skipped (queued separately, never expanded).
pub(crate) fn refs_under_use(
    entries: &[DepEntry],
    use_set: &HashSet<String>,
    out: &mut Vec<String>,
) {
    let mut atoms = Vec::new();
    walk_active_dep_atoms(
        entries,
        use_set,
        false,
        &mut |d| d.blocker.is_none(),
        &mut atoms,
    );
    out.extend(atoms.into_iter().map(|dep| format!("{}", dep.cpn)));
}

/// Bounded-`--deep` expansion depths: min dep depth per `cat/pkg` from the
/// top atoms (depth 0). Installed CPNs contribute their vdb deps under the
/// vdb USE, repo-visible CPNs their repo deps under the config USE (the two
/// USE sources [`BridgeRepo::desired_use`] answers the engine with);
/// DEPEND/BDEPEND ride only with `with_bdeps`, like the walk. Returns
/// `(bound, depths)`; `None` unless `Deep::Bounded(n)` without
/// `--emptytree` (which re-resolves everything, unbounded).
///
/// The PubGrub engine cannot carry depth, so this pre-solve BFS is the
/// kept-expansion filter: [`KeptInstalled::deep_expands`] admits an
/// installed cpv only below the bound. Approximations: choice-group
/// branches all count (branch choice needs the solve), and a cp that is
/// both installed and repo-visible contributes both readers' strings (an
/// in-bound upgrade re-merges fresh).
// Portage: depgraph.py:7359-7375 (`_too_deep`)
pub(crate) fn deep_bounded_depths(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
) -> Option<(u32, HashMap<String, u32>)> {
    let Deep::Bounded(n) = req.deep else {
        return None;
    };
    if req.empty {
        return None;
    }
    let mut installed_cps: HashSet<String> = HashSet::new();
    for inst in installed {
        installed_cps.insert(format!("{}/{}", inst.category, inst.package));
    }
    let mut depths: HashMap<String, u32> = HashMap::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    for atom in &req.atoms {
        let Ok(dep) = Dep::parse(atom) else {
            continue;
        };
        if dep.blocker.is_some() {
            continue;
        }
        let cp = format!("{}", dep.cpn);
        if depths.insert(cp.clone(), 0).is_none() {
            queue.push_back(cp);
        }
    }
    while let Some(cp) = queue.pop_front() {
        let depth = depths[&cp];
        let below = crate::child_depth(cp.split('/').next().unwrap_or_default(), depth);
        if below > n {
            continue;
        }
        let mut refs = Vec::new();
        if let Some((category, package)) = cp.split_once('/')
            && installed_cps.contains(&cp)
        {
            for inst in installed
                .iter()
                .filter(|inst| inst.category == category && inst.package == package)
            {
                let (_, use_set) = installed_pkg_iuse_and_use(
                    &req.root,
                    &inst.category,
                    &inst.package,
                    &inst.version,
                );
                for (class, texts) in lazy
                    .installed_parsed_deps(&inst.category, &inst.package, &inst.version)
                    .iter()
                    .enumerate()
                {
                    // DEPEND/BDEPEND (classes 0/2) ride only with bdeps, like
                    // the walk's installed-deps enqueue.
                    if (class == 0 || class == 2) && !req.with_bdeps {
                        continue;
                    }
                    refs_under_use(texts, &use_set, &mut refs);
                }
            }
        }
        if let Ok(loaded) = lazy.load_versions(&cp) {
            for record in loaded.iter() {
                let use_set = lazy.use_of(record);
                for (class, texts) in record.deps.iter().enumerate() {
                    if (class == 0 || class == 2) && !req.with_bdeps {
                        continue;
                    }
                    refs_under_use(texts, &use_set, &mut refs);
                }
            }
        }
        for dep_cp in refs {
            if depths.get(&dep_cp).is_some_and(|&known| known <= below) {
                continue;
            }
            if portage_solver::Cpn::parse(&dep_cp).is_err()
                || !cp_exists(&lazy.repos, &lazy.categories.set, &dep_cp)
            {
                continue;
            }
            depths.insert(dep_cp.clone(), below);
            // The queue stays ordered by depth.
            if below == depth {
                queue.push_front(dep_cp);
            } else {
                queue.push_back(dep_cp);
            }
        }
    }
    Some((n, depths))
}
