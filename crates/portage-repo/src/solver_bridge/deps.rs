//! Target slot selection, atom slot pinning, dep-tree arm filtering and bounded-deep reachability.

use crate::solver_bridge::*;

/// Named slot from a target atom's `:slot` part, if it names one
/// (`SlotDep`'s fields are private, so this reads its `Display`).
pub(crate) fn target_slot(dep: &portage_solver::Dep) -> Option<String> {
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
    let mut best: HashMap<&str, portage_solver::Version> = HashMap::new();
    for v in loaded.iter() {
        let Ok(version) = portage_solver::Version::parse(&v.version) else {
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
    let pairs: Vec<(&str, &portage_solver::Version)> = best.iter().map(|(s, v)| (*s, v)).collect();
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
            .filter(|c| {
                portage_solver::Version::parse(&c.version)
                    .is_ok_and(|version| versions.contains(&version))
            })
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
    let kept =
        super::greedy_lookahead(&lazy.config, &key, top, slots[1..].to_vec(), &per_slot_best);
    std::iter::once(slots[0].clone()).chain(kept).collect()
}

/// Root-target slots for one request atom: a named `:slot` pins one, else S1's
/// Portage `_greedy_slots` choice. Shared by the target list and `KeptInstalled`
/// so the rebuild set follows the exact slot decision the solve runs under.
// Portage: depgraph.py, _greedy_slots
pub(crate) fn root_target_slots(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    (atom, dep): (&str, &portage_solver::Dep),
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
pub(crate) fn atom_versions(dep: &portage_solver::Dep) -> portage_atom_pubgrub::PortageVersionSet {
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
    classes: [Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    classes.map(|entries| join_in_group(lazy, installed, entries))
}

/// [`join_same_package_atoms`] over one group and the groups inside it. `||`
/// and its relatives are left alone: their members are alternatives.
pub(crate) fn join_in_group(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    mut entries: Vec<portage_solver::DepEntry>,
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    let mut atoms: HashMap<String, Vec<portage_solver::Dep>> = HashMap::new();
    for entry in &entries {
        if let DepEntry::Atom(dep) = entry
            && dep.blocker.is_none()
            && !names_a_slot(dep)
        {
            atoms
                .entry(format!("{}", dep.cpn))
                .or_default()
                .push(dep.clone());
        }
    }
    let joint: HashMap<String, String> = atoms
        .into_iter()
        .filter(|(_, atoms)| atoms.len() > 1)
        .filter_map(|(cp, atoms)| {
            let slot = only_joint_slot(lazy, installed, &cp, &atoms)?;
            Some((cp, slot))
        })
        .collect();
    for entry in &mut entries {
        match entry {
            DepEntry::Atom(dep) if dep.blocker.is_none() && !names_a_slot(dep) => {
                if let Some(slot) = joint.get(&format!("{}", dep.cpn)) {
                    pin_slot(dep, slot);
                }
            }
            DepEntry::AllOf(children) | DepEntry::UseConditional { children, .. } => {
                *children = join_in_group(lazy, installed, std::mem::take(children));
            }
            _ => {}
        }
    }
    entries
}

pub(crate) fn names_a_slot(dep: &portage_solver::Dep) -> bool {
    target_slot(dep).is_some()
}

/// The one slot holding every version of `cp` that all `atoms` allow. `None`
/// when no version does, or when they are spread over several slots.
pub(crate) fn only_joint_slot(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    cp: &str,
    atoms: &[portage_solver::Dep],
) -> Option<String> {
    let ranges: Vec<_> = atoms.iter().map(atom_versions).collect();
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
        let Ok(version) = portage_solver::Version::parse(version) else {
            continue;
        };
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
pub(crate) fn pin_slot(dep: &mut portage_solver::Dep, slot: &str) {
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

/// One dep class with direct self-cycle `||` alternatives removed: a `||`
/// branch naming the candidate's own cp-slot is dropped unless an installed
/// instance satisfies it (Portage then builds against the installed self, no
/// cycle). A self atom outside `||`, in `^^`/`??`, or alone in its group
/// stays, as does anything a bare `=`/`*` slot operator pins.
// Portage: depgraph.py:778-793 (graph-added packages preferred, with the
// gwydion-dylan self-or-bin precedent), dep_check circular handling
pub(crate) fn without_self_alternatives(
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
    classes: &[Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    std::array::from_fn(|i| strip_self_from_entries(cp, slot, installed, &classes[i]))
}

/// The [`without_self_alternatives`] rule over one entry tree.
pub(crate) fn strip_self_from_entries(
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
    entries: &[portage_solver::DepEntry],
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    entries
        .iter()
        .map(|entry| match entry {
            DepEntry::AnyOf(children) => {
                let survivors: Vec<DepEntry> = children
                    .iter()
                    .filter(|child| !is_droppable_self(child, cp, slot, installed))
                    .map(|child| strip_self_from_entry(cp, slot, installed, child))
                    .collect();
                if survivors.is_empty() {
                    entry.clone()
                } else {
                    DepEntry::AnyOf(survivors)
                }
            }
            DepEntry::AllOf(children) => {
                DepEntry::AllOf(strip_self_from_entries(cp, slot, installed, children))
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => DepEntry::UseConditional {
                flag: *flag,
                negate: *negate,
                children: strip_self_from_entries(cp, slot, installed, children),
            },
            _ => entry.clone(),
        })
        .collect()
}

/// The [`without_self_alternatives`] rule over one entry (for `||` children
/// that are groups themselves, e.g. behind a USE conditional).
pub(crate) fn strip_self_from_entry(
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
    entry: &portage_solver::DepEntry,
) -> portage_solver::DepEntry {
    strip_self_from_entries(cp, slot, installed, std::slice::from_ref(entry))
        .into_iter()
        .next()
        .expect("a one-entry strip keeps one entry")
}

/// Drop a plain build-time self atom the installed same-slot instance already
/// satisfies: the merge replaces that instance after the build.
// Portage: depgraph.py, _add_pkg (Replace Child)
pub(crate) fn without_replaced_build_self_deps(
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
    classes: &[Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    std::array::from_fn(|i| {
        if i == 0 || i == 2 {
            strip_replaced_build_self(cp, slot, installed, &classes[i])
        } else {
            classes[i].clone()
        }
    })
}

fn strip_replaced_build_self(
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
    entries: &[portage_solver::DepEntry],
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    entries
        .iter()
        .filter(|entry| !is_replaced_build_self(entry, cp, slot, installed))
        .map(|entry| match entry {
            DepEntry::AllOf(children) => {
                DepEntry::AllOf(strip_replaced_build_self(cp, slot, installed, children))
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => DepEntry::UseConditional {
                flag: *flag,
                negate: *negate,
                children: strip_replaced_build_self(cp, slot, installed, children),
            },
            _ => entry.clone(),
        })
        .collect()
}

fn is_replaced_build_self(
    entry: &portage_solver::DepEntry,
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
) -> bool {
    let portage_solver::DepEntry::Atom(dep) = entry else {
        return false;
    };
    if dep.blocker.is_some() || format!("{}", dep.cpn) != cp || !names_own_slot(dep, slot) {
        return false;
    }
    installed.iter().any(|inst| {
        inst.is_cp(cp)
            && inst.slot == slot
            && match (&dep.op, &dep.version) {
                (Some(op), Some(version)) => {
                    let Ok(installed_version) = portage_solver::Version::parse(&inst.version)
                    else {
                        return true;
                    };
                    portage_atom_pubgrub::PortageVersionSet::from_operator(
                        *op,
                        dep.glob,
                        version.clone(),
                    )
                    .contains(&installed_version)
                }
                _ => true,
            }
    })
}

/// A dependency string as the engine reads it, without the atoms
/// `package.provided` satisfies. One that does not parse is empty.
pub(crate) fn parse_deps(
    text: &str,
    config: &portage_profile::Config,
) -> Vec<portage_solver::DepEntry> {
    let entries = portage_solver::DepEntry::parse(text).unwrap_or_default();
    if config.package_provided.is_empty() {
        return entries;
    }
    let provided = |dep: &portage_solver::Dep| {
        crate::pprovided_matches(&dep.to_string(), &config.package_provided)
    };
    without_provided(entries, &provided)
}

/// `entries` without the atoms `provided` satisfies; a `||` group goes as a
/// whole when one of its alternatives does.
// Portage: dep_check.py, _expand_new_virtuals (pprovideddict)
fn without_provided(
    entries: Vec<portage_solver::DepEntry>,
    provided: &dyn Fn(&portage_solver::Dep) -> bool,
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    entries
        .into_iter()
        .filter_map(|entry| match entry {
            DepEntry::Atom(dep) => (!provided(&dep)).then_some(DepEntry::Atom(dep)),
            DepEntry::AllOf(children) => {
                let left = without_provided(children, provided);
                (!left.is_empty()).then_some(DepEntry::AllOf(left))
            }
            DepEntry::AnyOf(children) => {
                let mut left = Vec::new();
                for child in children {
                    match without_provided(vec![child.clone()], provided).pop() {
                        Some(rest) => left.push(rest),
                        // With its flag on it asks for nothing; off, it is no
                        // alternative.
                        None => match child {
                            DepEntry::UseConditional { flag, negate, .. } => {
                                left.push(DepEntry::UseConditional {
                                    flag,
                                    negate,
                                    children: Vec::new(),
                                });
                            }
                            _ => return None,
                        },
                    }
                }
                Some(DepEntry::AnyOf(left))
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                let left = without_provided(children, provided);
                (!left.is_empty()).then_some(DepEntry::UseConditional {
                    flag,
                    negate,
                    children: left,
                })
            }
            other => Some(other),
        })
        .collect()
}

/// Drops the `||` arms no package can satisfy: an arm naming a cp with no
/// visible version (none in the closure, or all masked) and no installed instance. The
/// pubgrub crate drops a dependency on an unknown package, so such an arm
/// would count as satisfied with empty dependencies. A group with no
/// satisfiable arm is kept whole, so the miss is still reported.
pub(crate) fn without_absent_alternatives(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    classes: &[Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    let absent = |cp: &str| {
        !installed.iter().any(|inst| inst.is_cp(cp))
            && (!lazy.closure.contains(cp)
                || lazy
                    .load_versions(cp)
                    .is_ok_and(|versions| versions.is_empty()))
    };
    std::array::from_fn(|i| strip_absent_from_entries(&absent, &classes[i]))
}

/// Whether an `||` arm can never be satisfied: an atom of an absent cp, a
/// group of which one member is, an `||` whose arms all are.
pub(crate) fn arm_is_absent(
    entry: &portage_solver::DepEntry,
    absent: &dyn Fn(&str) -> bool,
) -> bool {
    use portage_solver::DepEntry;
    match entry {
        DepEntry::Atom(dep) => dep.blocker.is_none() && absent(&format!("{}", dep.cpn)),
        DepEntry::AllOf(children) => children.iter().any(|c| arm_is_absent(c, absent)),
        DepEntry::AnyOf(children) => children.iter().all(|c| arm_is_absent(c, absent)),
        _ => false,
    }
}

/// The [`without_absent_alternatives`] rule over one entry tree.
pub(crate) fn strip_absent_from_entries(
    absent: &dyn Fn(&str) -> bool,
    entries: &[portage_solver::DepEntry],
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    entries
        .iter()
        .map(|entry| match entry {
            DepEntry::AnyOf(children) => {
                let survivors: Vec<DepEntry> = children
                    .iter()
                    .filter(|child| !arm_is_absent(child, absent))
                    .flat_map(|child| {
                        strip_absent_from_entries(absent, std::slice::from_ref(child))
                    })
                    .collect();
                if survivors.is_empty() {
                    entry.clone()
                } else {
                    DepEntry::AnyOf(survivors)
                }
            }
            DepEntry::AllOf(children) => {
                DepEntry::AllOf(strip_absent_from_entries(absent, children))
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => DepEntry::UseConditional {
                flag: *flag,
                negate: *negate,
                children: strip_absent_from_entries(absent, children),
            },
            _ => entry.clone(),
        })
        .collect()
}

/// Drops the `||` arms whose flag is off: they satisfy nothing (PMS 8.2.3),
/// while the engine reads them as an arm that needs nothing. A group with no
/// other arm is kept whole.
pub(crate) fn without_switched_off_arms(
    classes: &[Vec<portage_solver::DepEntry>; 5],
    use_set: &HashSet<String>,
) -> [Vec<portage_solver::DepEntry>; 5] {
    std::array::from_fn(|i| classes[i].iter().map(|e| on_arms(e, use_set)).collect())
}

/// The [`without_switched_off_arms`] rule over one entry tree.
fn on_arms(
    entry: &portage_solver::DepEntry,
    use_set: &HashSet<String>,
) -> portage_solver::DepEntry {
    use portage_solver::DepEntry;
    let each = |children: &[DepEntry]| children.iter().map(|c| on_arms(c, use_set)).collect();
    match entry {
        DepEntry::AnyOf(children) => {
            let is_off = |child: &DepEntry| match child {
                DepEntry::UseConditional { flag, negate, .. } => {
                    use_set.contains(flag.as_str()) == *negate
                }
                _ => false,
            };
            let mut arms = children.clone();
            arms.retain(|child| !is_off(child));
            DepEntry::AnyOf(each(if arms.is_empty() { children } else { &arms }))
        }
        DepEntry::AllOf(children) => DepEntry::AllOf(each(children)),
        DepEntry::UseConditional {
            flag,
            negate,
            children,
        } => DepEntry::UseConditional {
            flag: *flag,
            negate: *negate,
            children: each(children),
        },
        other => other.clone(),
    }
}

/// Whether an atom of a binary's optional build-time dependency has a visible
/// or installed candidate.
fn optional_dep_atom_satisfiable(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    dep: &portage_solver::Dep,
) -> bool {
    if dep.blocker.is_some() {
        return false;
    }
    let cp = format!("{}", dep.cpn);
    let versions = atom_versions(dep);
    let slot = target_slot(dep);
    let slot_ok = |candidate: &str| slot.as_deref().is_none_or(|wanted| wanted == candidate);
    let version_ok = |candidate: &str| {
        portage_solver::Version::parse(candidate)
            .map_or(true, |version| versions.contains(&version))
    };
    if installed
        .iter()
        .any(|inst| inst.is_cp(&cp) && slot_ok(&inst.slot) && version_ok(&inst.version))
    {
        return true;
    }
    lazy.load_versions(&cp).is_ok_and(|loaded| {
        loaded
            .iter()
            .any(|version| slot_ok(&version.slot) && version_ok(&version.version))
    })
}

/// Keep only the satisfiable parts of an optional dependency tree: an atom
/// with no visible or installed candidate, and every blocker, is dropped; a
/// group left with no children disappears.
fn keep_satisfiable_optional(
    entries: Vec<portage_solver::DepEntry>,
    satisfiable: &dyn Fn(&portage_solver::Dep) -> bool,
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    entries
        .into_iter()
        .filter_map(|entry| match entry {
            DepEntry::Atom(dep) => satisfiable(&dep).then_some(DepEntry::Atom(dep)),
            DepEntry::AllOf(children) => {
                let kept = keep_satisfiable_optional(children, satisfiable);
                (!kept.is_empty()).then_some(DepEntry::AllOf(kept))
            }
            DepEntry::AnyOf(children) => {
                let kept = keep_satisfiable_optional(children, satisfiable);
                (!kept.is_empty()).then_some(DepEntry::AnyOf(kept))
            }
            DepEntry::ExactlyOneOf(children) => {
                let kept = keep_satisfiable_optional(children, satisfiable);
                (!kept.is_empty()).then_some(DepEntry::ExactlyOneOf(kept))
            }
            DepEntry::AtMostOneOf(children) => {
                let kept = keep_satisfiable_optional(children, satisfiable);
                (!kept.is_empty()).then_some(DepEntry::AtMostOneOf(kept))
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                let kept = keep_satisfiable_optional(children, satisfiable);
                (!kept.is_empty()).then_some(DepEntry::UseConditional {
                    flag,
                    negate,
                    children: kept,
                })
            }
        })
        .collect()
}

/// Drop the build-time dependencies of a binary that no visible or installed
/// package satisfies: the engine treats every offered dependency as required,
/// while a binary's build-time keys are optional.
// Portage: depgraph.py, _add_pkg_deps (optional build-time deps of a built package)
pub(crate) fn without_unsatisfied_binary_build_deps(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    classes: &[Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    let satisfiable =
        |dep: &portage_solver::Dep| optional_dep_atom_satisfiable(lazy, installed, dep);
    std::array::from_fn(|i| {
        if i == 0 || i == 2 {
            keep_satisfiable_optional(classes[i].clone(), &satisfiable)
        } else {
            classes[i].clone()
        }
    })
}

/// Whether one `||` branch is the candidate's own cp-slot with no installed
/// instance satisfying it: selecting it would build the candidate from
/// itself. Blockers are not build edges and never count.
pub(crate) fn is_droppable_self(
    entry: &portage_solver::DepEntry,
    cp: &str,
    slot: &str,
    installed: &[super::InstalledPackage],
) -> bool {
    let portage_solver::DepEntry::Atom(dep) = entry else {
        return false;
    };
    if dep.blocker.is_some() || format!("{}", dep.cpn) != cp {
        return false;
    }
    if !names_own_slot(dep, slot) {
        return false;
    }
    !installed_satisfies_self(dep, cp, installed)
}

/// Whether the atom's `:slot` part names `slot`: unpinned always does; a bare
/// `=`/`*` operator never does (kept conservatively); a named pin must equal
/// it. Same reading as [`target_slot`], applied to a candidate slot.
pub(crate) fn names_own_slot(dep: &portage_solver::Dep, slot: &str) -> bool {
    if dep.slot_dep.is_none() {
        return true;
    }
    target_slot(dep).is_some_and(|pin| pin == slot)
}

/// Whether some installed instance of `cp` satisfies the self atom, so
/// Portage could build against it without a cycle: same slot reading as the
/// drop rule, plus the version floor when the atom carries one. An
/// unparsable installed version counts as satisfying (keeps old behaviour).
pub(crate) fn installed_satisfies_self(
    dep: &portage_solver::Dep,
    cp: &str,
    installed: &[super::InstalledPackage],
) -> bool {
    installed.iter().any(|inst| {
        if !inst.is_cp(cp) {
            return false;
        }
        if dep.slot_dep.is_some() && target_slot(dep).is_some_and(|pin| pin != inst.slot) {
            return false;
        }
        match (&dep.op, &dep.version) {
            (Some(op), Some(version)) => {
                let Ok(installed_version) = portage_solver::Version::parse(&inst.version) else {
                    return true;
                };
                portage_atom_pubgrub::PortageVersionSet::from_operator(
                    *op,
                    dep.glob,
                    version.clone(),
                )
                .contains(&installed_version)
            }
            _ => true,
        }
    })
}

/// Referenced CPNs of parsed dep entries under a USE set: conditional
/// branches the flags switch off contribute nothing (the engine evaluates
/// the same way), every choice-group branch is followed (the closure's
/// over-approximation: branch choice needs the solved plan), and blockers
/// are skipped (queued separately, never expanded).
pub(crate) fn refs_under_use(
    entries: &[portage_solver::DepEntry],
    use_set: &HashSet<String>,
    out: &mut Vec<String>,
) {
    for entry in entries {
        match entry {
            portage_solver::DepEntry::Atom(dep) => {
                if dep.blocker.is_none() {
                    out.push(format!("{}", dep.cpn));
                }
            }
            portage_solver::DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                if use_set.contains(flag.as_str()) != *negate {
                    refs_under_use(children, use_set, out);
                }
            }
            portage_solver::DepEntry::AllOf(children)
            | portage_solver::DepEntry::AnyOf(children)
            | portage_solver::DepEntry::ExactlyOneOf(children)
            | portage_solver::DepEntry::AtMostOneOf(children) => {
                refs_under_use(children, use_set, out);
            }
        }
    }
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
        let Ok(dep) = portage_solver::Dep::parse(atom) else {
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
