//! Value-taking dependency-tree passes for pubgrub facts.

use crate::solver_bridge::*;
use portage_solver::{Dep, DepEntry, Version};

/// Rebuild every entry tree node, applying `map_any_of` to each `AnyOf`'s
/// children. Choice groups are traversed only when `descend_choices` is set;
/// `pre_order` runs the closure before rebuilding the returned children, else
/// after rebuilding them.
fn rewrite_tree(
    entries: Vec<DepEntry>,
    map_any_of: &mut dyn FnMut(Vec<DepEntry>) -> (Vec<DepEntry>, bool),
    descend_choices: bool,
    pre_order: bool,
) -> Vec<DepEntry> {
    entries
        .into_iter()
        .map(|entry| match entry {
            DepEntry::AnyOf(children) => {
                if pre_order {
                    let (mapped, descend) = map_any_of(children);
                    let children = if descend {
                        rewrite_tree(mapped, map_any_of, descend_choices, pre_order)
                    } else {
                        mapped
                    };
                    DepEntry::AnyOf(children)
                } else {
                    let rebuilt = rewrite_tree(children, map_any_of, descend_choices, pre_order);
                    DepEntry::AnyOf(map_any_of(rebuilt).0)
                }
            }
            DepEntry::AllOf(children) => DepEntry::AllOf(rewrite_tree(
                children,
                map_any_of,
                descend_choices,
                pre_order,
            )),
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => DepEntry::UseConditional {
                flag,
                negate,
                children: rewrite_tree(children, map_any_of, descend_choices, pre_order),
            },
            DepEntry::ExactlyOneOf(children) if descend_choices => DepEntry::ExactlyOneOf(
                rewrite_tree(children, map_any_of, descend_choices, pre_order),
            ),
            DepEntry::AtMostOneOf(children) if descend_choices => DepEntry::AtMostOneOf(
                rewrite_tree(children, map_any_of, descend_choices, pre_order),
            ),
            other => other,
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum KeepMode {
    /// Filter atoms under plain and conditional groups; keep every group.
    KeepGroups,
    /// Filter every group and drop the ones left empty.
    DropEmpty,
    /// Drop a `||` group when any non-conditional arm is filtered out.
    Provided,
}

/// Keep only the entries `keep_atom` allows, rebuilding groups under `mode`.
fn filter_tree(
    entries: Vec<DepEntry>,
    keep_atom: &mut dyn FnMut(&Dep) -> bool,
    mode: KeepMode,
    descend_choices: bool,
) -> Vec<DepEntry> {
    entries
        .into_iter()
        .filter_map(|entry| match entry {
            DepEntry::Atom(dep) => keep_atom(&dep).then_some(DepEntry::Atom(dep)),
            DepEntry::AllOf(children) => Some(DepEntry::AllOf(filter_group(
                children,
                keep_atom,
                mode,
                descend_choices,
            )?)),
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => Some(DepEntry::UseConditional {
                flag,
                negate,
                children: filter_group(children, keep_atom, mode, descend_choices)?,
            }),
            DepEntry::AnyOf(children) => match mode {
                KeepMode::KeepGroups => Some(DepEntry::AnyOf(children)),
                KeepMode::DropEmpty => Some(DepEntry::AnyOf(filter_group(
                    children,
                    keep_atom,
                    mode,
                    descend_choices,
                )?)),
                KeepMode::Provided => {
                    let mut left = Vec::new();
                    for child in children {
                        let conditional = match &child {
                            DepEntry::UseConditional { flag, negate, .. } => Some((*flag, *negate)),
                            _ => None,
                        };
                        match filter_tree(vec![child], keep_atom, mode, descend_choices).pop() {
                            Some(rest) => left.push(rest),
                            None => match conditional {
                                Some((flag, negate)) => left.push(DepEntry::UseConditional {
                                    flag,
                                    negate,
                                    children: Vec::new(),
                                }),
                                None => return None,
                            },
                        }
                    }
                    Some(DepEntry::AnyOf(left))
                }
            },
            DepEntry::ExactlyOneOf(children) if descend_choices => Some(DepEntry::ExactlyOneOf(
                filter_group(children, keep_atom, mode, descend_choices)?,
            )),
            DepEntry::AtMostOneOf(children) if descend_choices => Some(DepEntry::AtMostOneOf(
                filter_group(children, keep_atom, mode, descend_choices)?,
            )),
            other => Some(other),
        })
        .collect()
}

fn filter_group(
    entries: Vec<DepEntry>,
    keep_atom: &mut dyn FnMut(&Dep) -> bool,
    mode: KeepMode,
    descend_choices: bool,
) -> Option<Vec<DepEntry>> {
    let kept = filter_tree(entries, keep_atom, mode, descend_choices);
    (mode == KeepMode::KeepGroups || !kept.is_empty()).then_some(kept)
}

/// Keep a group's non-droppable children, or the dropped originals when none survives.
fn keep_arms(
    children: Vec<DepEntry>,
    drop: &mut dyn FnMut(&DepEntry) -> bool,
) -> (Vec<DepEntry>, bool) {
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    for child in children {
        if drop(&child) {
            dropped.push(child);
        } else {
            kept.push(child);
        }
    }
    if kept.is_empty() {
        (dropped, false)
    } else {
        (kept, true)
    }
}

/// Dep atoms active under `use_set`, in written order, passed to `visit`. A
/// `||` group yields every arm unless `first_or_arm` picks the chosen first.
pub(crate) fn walk_active_dep_atoms<'a>(
    entries: &'a [DepEntry],
    use_set: &HashSet<String>,
    first_or_arm: bool,
    visit: &mut dyn FnMut(&'a Dep),
) {
    for entry in entries {
        match entry {
            DepEntry::Atom(dep) => visit(dep),
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                if use_set.contains(flag.as_str()) != *negate {
                    walk_active_dep_atoms(children, use_set, first_or_arm, visit);
                }
            }
            DepEntry::AllOf(children) => {
                walk_active_dep_atoms(children, use_set, first_or_arm, visit);
            }
            DepEntry::AnyOf(children) if first_or_arm => {
                if let Some(first) = children.first() {
                    walk_active_dep_atoms(
                        std::slice::from_ref(first),
                        use_set,
                        first_or_arm,
                        visit,
                    );
                }
            }
            DepEntry::AnyOf(children)
            | DepEntry::ExactlyOneOf(children)
            | DepEntry::AtMostOneOf(children) => {
                walk_active_dep_atoms(children, use_set, first_or_arm, visit);
            }
        }
    }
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
    installed: &[InstalledPackage],
    classes: [Vec<DepEntry>; 5],
) -> [Vec<DepEntry>; 5] {
    let rule = SelfAltRule {
        cp,
        version: None,
        slot,
        installed,
        allow_older_self: false,
    };
    classes.map(|entries| rule.strip_entries(entries))
}

/// `--onlydeps` keeps an older-self `||` arm: the requested node does not
/// occupy the slot, so another version of the same cp may satisfy it.
pub(crate) struct SelfAltView<'a> {
    pub(crate) lazy: &'a LazyRepo,
    pub(crate) cp: &'a str,
    pub(crate) version: &'a str,
    pub(crate) slot: &'a str,
    pub(crate) installed: &'a [InstalledPackage],
}

/// The self-cycle rule over the fact classes, reading `--onlydeps` from the
/// view's run request.
pub(crate) fn without_self_alternatives_for(
    view: SelfAltView<'_>,
    classes: [Vec<DepEntry>; 5],
) -> [Vec<DepEntry>; 5] {
    if !view.lazy.req.onlydeps {
        return without_self_alternatives(view.cp, view.slot, view.installed, classes);
    }
    let rule = SelfAltRule {
        cp: view.cp,
        version: Some(view.version),
        slot: view.slot,
        installed: view.installed,
        allow_older_self: true,
    };
    classes.map(|entries| rule.strip_entries(entries))
}

struct SelfAltRule<'a> {
    cp: &'a str,
    version: Option<&'a str>,
    slot: &'a str,
    installed: &'a [InstalledPackage],
    allow_older_self: bool,
}

impl SelfAltRule<'_> {
    fn strip_entries(&self, entries: Vec<DepEntry>) -> Vec<DepEntry> {
        let mut hook =
            |children: Vec<DepEntry>| keep_arms(children, &mut |child| self.is_droppable(child));
        rewrite_tree(entries, &mut hook, false, true)
    }

    fn is_droppable(&self, entry: &DepEntry) -> bool {
        let DepEntry::Atom(dep) = entry else {
            return false;
        };
        if dep.blocker.is_some() || format!("{}", dep.cpn) != self.cp {
            return false;
        }
        if !names_own_slot(dep, self.slot) {
            return false;
        }
        if installed_satisfies_self(dep, self.cp, self.installed) {
            return false;
        }
        if self.allow_older_self
            && let Some(current) = self.version
            && let Ok(cpv) = portage_solver::Cpv::parse(&format!("{}-{current}", self.cp))
        {
            let probe = format!("{cpv}");
            let matches_current = portage_dep::match_from_list(&dep.to_string(), &[probe.as_str()])
                .is_some_and(|m| !m.is_empty());
            if !matches_current {
                return false;
            }
        }
        true
    }
}

/// Whether the atom's `:slot` part names `slot`: unpinned always does; a bare
/// `=`/`*` operator never does (kept conservatively); a named pin must equal
/// it. Same reading as [`target_slot`], applied to a candidate slot.
pub(crate) fn names_own_slot(dep: &Dep, slot: &str) -> bool {
    dep.slot_dep.is_none() || target_slot(dep).is_some_and(|pin| pin == slot)
}

/// Whether `dep`'s operator accepts `version`; unparsable or unbounded accepts.
fn dep_accepts_version(dep: &Dep, version: &str) -> bool {
    match (&dep.op, &dep.version) {
        (Some(op), Some(want)) => Version::parse(version).map_or(true, |version| {
            portage_atom_pubgrub::PortageVersionSet::from_operator(*op, dep.glob, want.clone())
                .contains(&version)
        }),
        _ => true,
    }
}

/// Whether some installed instance of `cp` satisfies the self atom, so
/// Portage could build against it without a cycle: same slot reading as the
/// drop rule, plus the version floor when the atom carries one. An
/// unparsable installed version counts as satisfying (keeps old behaviour).
pub(crate) fn installed_satisfies_self(
    dep: &Dep,
    cp: &str,
    installed: &[InstalledPackage],
) -> bool {
    installed.iter().any(|inst| {
        inst.is_cp(cp)
            && (!dep.slot_dep.is_some() || target_slot(dep).is_none_or(|pin| pin == inst.slot))
            && dep_accepts_version(dep, &inst.version)
    })
}

/// Drop a plain build-time self atom the installed same-slot instance already
/// satisfies: the merge replaces that instance after the build.
// Portage: depgraph.py, _add_pkg (Replace Child)
pub(crate) fn without_replaced_build_self_deps(
    cp: &str,
    slot: &str,
    installed: &[InstalledPackage],
    classes: [Vec<DepEntry>; 5],
) -> [Vec<DepEntry>; 5] {
    let [d, r, b, p, i] = classes;
    let mut keep = |dep: &Dep| !is_replaced_build_self(dep, cp, slot, installed);
    let strip = |entries: Vec<DepEntry>, keep: &mut dyn FnMut(&Dep) -> bool| {
        if !entries.iter().any(|entry| {
            matches!(entry, DepEntry::AllOf(_) | DepEntry::UseConditional { .. })
                || matches!(entry, DepEntry::Atom(dep) if !keep(dep))
        }) {
            return entries;
        }
        filter_tree(entries, keep, KeepMode::KeepGroups, false)
    };
    let d = strip(d, &mut keep);
    let b = strip(b, &mut keep);
    [d, r, b, p, i]
}

fn is_replaced_build_self(dep: &Dep, cp: &str, slot: &str, installed: &[InstalledPackage]) -> bool {
    dep.blocker.is_none()
        && format!("{}", dep.cpn) == cp
        && names_own_slot(dep, slot)
        && installed.iter().any(|inst| {
            inst.is_cp(cp) && inst.slot == slot && dep_accepts_version(dep, &inst.version)
        })
}

/// A dependency string as the engine reads it, without the atoms
/// `package.provided` satisfies. One that does not parse is empty.
// Portage: dep_check.py, _expand_new_virtuals (pprovideddict)
pub(crate) fn parse_deps(text: &str, config: &portage_profile::Config) -> Vec<DepEntry> {
    let entries = DepEntry::parse(text).unwrap_or_default();
    if config.package_provided.is_empty() {
        return entries;
    }
    filter_tree(
        entries,
        &mut |dep| !crate::pprovided_matches(&dep.to_string(), &config.package_provided),
        KeepMode::Provided,
        false,
    )
}

/// Drops the `||` arms no package can satisfy: an arm naming a cp with no
/// visible version (none in the closure, or all masked) and no installed instance. The
/// pubgrub crate drops a dependency on an unknown package, so such an arm
/// would count as satisfied with empty dependencies. A group with no
/// satisfiable arm is kept whole, so the miss is still reported.
pub(crate) fn without_absent_alternatives(
    lazy: &LazyRepo,
    installed: &[InstalledPackage],
    classes: [Vec<DepEntry>; 5],
) -> [Vec<DepEntry>; 5] {
    let absent = |cp: &str| absent_cp(lazy, installed, cp);
    classes.map(|entries| {
        if !entries.iter().any(|e| matches!(e, DepEntry::AnyOf(_))) {
            return entries;
        }
        let mut keep =
            |children: Vec<DepEntry>| keep_arms(children, &mut |c| arm_is_absent(c, &absent));
        rewrite_tree(entries, &mut keep, false, true)
    })
}

/// Whether active dependencies need a cp with no offered or installed version:
/// the engine would drop the atom and treat the version as satisfiable.
pub(crate) fn needs_absent_cp(
    entries: &[DepEntry],
    use_set: &HashSet<String>,
    absent: &dyn Fn(&str) -> bool,
) -> bool {
    let all = |children: &[DepEntry]| {
        !children.is_empty()
            && children
                .iter()
                .all(|child| needs_absent_cp(std::slice::from_ref(child), use_set, absent))
    };
    entries.iter().any(|entry| match entry {
        DepEntry::Atom(dep) => dep.blocker.is_none() && absent(&format!("{}", dep.cpn)),
        DepEntry::UseConditional {
            flag,
            negate,
            children,
        } => {
            use_set.contains(flag.as_str()) != *negate && needs_absent_cp(children, use_set, absent)
        }
        DepEntry::AllOf(children) => needs_absent_cp(children, use_set, absent),
        DepEntry::AnyOf(children) | DepEntry::ExactlyOneOf(children) => all(children),
        DepEntry::AtMostOneOf(_) => false,
    })
}

/// Whether an `||` arm can never be satisfied: an atom of an absent cp, a
/// group of which one member is, an `||` whose arms all are.
pub(crate) fn arm_is_absent(entry: &DepEntry, absent: &dyn Fn(&str) -> bool) -> bool {
    match entry {
        DepEntry::Atom(dep) => dep.blocker.is_none() && absent(&format!("{}", dep.cpn)),
        DepEntry::AllOf(children) => children.iter().any(|c| arm_is_absent(c, absent)),
        DepEntry::AnyOf(children) => children.iter().all(|c| arm_is_absent(c, absent)),
        _ => false,
    }
}

/// Drops the `||` arms whose flag is off: they satisfy nothing (PMS 8.2.3),
/// while the engine reads them as an arm that needs nothing. A group with no
/// other arm is kept whole.
pub(crate) fn without_switched_off_arms(
    classes: [Vec<DepEntry>; 5],
    use_set: &HashSet<String>,
) -> [Vec<DepEntry>; 5] {
    let mut hook = |children: Vec<DepEntry>| {
        let (arms, _) = keep_arms(children, &mut |child| {
            matches!(child, DepEntry::UseConditional { flag, negate, .. }
                if use_set.contains(flag.as_str()) == *negate)
        });
        (arms, true)
    };
    classes.map(|entries| rewrite_tree(entries, &mut hook, false, true))
}

/// Rank one `||` arm with the default solver's preference probe.
fn or_arm_rank(
    lazy: &LazyRepo,
    consumer: &(String, String),
    atoms: &[String],
    binaries: crate::OrBinaries<'_>,
) -> portage_use_reduce::AltPreference {
    let gate = lazy.gate();
    let empty_entries: &[GraphEntry] = &[];
    let empty_constraints = HashMap::new();
    let empty_circular = HashMap::new();
    // `--onlydeps` leaves the target out of its slot, so a self-named arm is
    // an ordinary dependency, not a cycle. `disjunction_preference` takes a
    // concrete self cp; this sentinel names no package.
    let self_cp: crate::RootCp = if lazy.req.onlydeps {
        (
            false,
            "__onlydeps__".to_string(),
            "__onlydeps__".to_string(),
        )
    } else {
        (false, consumer.0.clone(), consumer.1.clone())
    };
    crate::disjunction_preference(crate::DisjunctionPreferenceArgs {
        config: &lazy.config,
        root: &lazy.root,
        entries: empty_entries,
        self_cp: &self_cp,
        constraints: &empty_constraints,
        circular_dependency: &empty_circular,
        root_deps_running_root: None,
        atoms,
        queued: &[],
        update: lazy.update,
        gate,
        gate_entries: empty_entries,
        gate_queued: &[],
        view: crate::OrView::Normal,
        binaries,
    })
}

/// Reorder each `||` group's arms by the shared preference probe, keeping
/// alternatives for the later override pass.
pub(crate) fn rank_or_alternatives(
    lazy: &LazyRepo,
    cp: &str,
    classes: [Vec<DepEntry>; 5],
    use_set: &HashSet<String>,
) -> [Vec<DepEntry>; 5] {
    let Some((category, package)) = cp.split_once('/') else {
        return classes;
    };
    let consumer = (category.to_string(), package.to_string());
    let binaries = lazy
        .bin
        .as_ref()
        .map_or(crate::OrBinaries::default(), |pool| crate::OrBinaries {
            usepkg: pool.usepkg,
            usepkgonly: pool.usepkgonly,
            getbinpkg: pool.getbinpkg,
            local_binpkg: Some(&pool.index),
        });
    let mut rank = |children: Vec<DepEntry>| {
        if children.len() < 2 {
            return (children, false);
        }
        let mut ranked: Vec<(portage_use_reduce::AltPreference, usize, DepEntry)> = children
            .into_iter()
            .enumerate()
            .map(|(i, child)| {
                let mut atoms = Vec::new();
                walk_active_dep_atoms(std::slice::from_ref(&child), use_set, false, &mut |dep| {
                    if dep.blocker.is_none() {
                        atoms.push(dep.to_string());
                    }
                });
                (or_arm_rank(lazy, &consumer, &atoms, binaries), i, child)
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        (ranked.into_iter().map(|(_, _, c)| c).collect(), false)
    };
    classes.map(|entries| rewrite_tree(entries, &mut rank, false, false))
}

/// Apply the shared `_overlap_dnf` to top-level `||` groups of a version's
/// dep classes, splitting alternatives into conjunctions and keeping the
/// shared alternatives' order by distinct package count (Portage
/// `minimize_slots`'s preference for fewer new slots).
// Portage: dep_check.py, _overlap_dnf; _minimize_slots
pub(crate) fn apply_overlap_dnf(
    classes: [Vec<DepEntry>; 5],
    use_set: &HashSet<String>,
) -> [Vec<DepEntry>; 5] {
    classes.map(|entries| dnf_entries(entries, use_set))
}

fn dnf_entries(entries: Vec<DepEntry>, use_set: &HashSet<String>) -> Vec<DepEntry> {
    if !entries.iter().any(|e| matches!(e, DepEntry::AnyOf(_))) {
        return entries;
    }
    let expanded: Vec<DepEntry> = entries
        .into_iter()
        .flat_map(|entry| match entry {
            DepEntry::AnyOf(mut children) if children.len() == 1 => vec![children.remove(0)],
            other => vec![other],
        })
        .collect();
    if !dnf_eligible(&expanded) {
        return expanded;
    }
    let groups: Vec<Vec<String>> = expanded
        .iter()
        .map(|entry| {
            entry
                .to_string()
                .split_whitespace()
                .map(String::from)
                .collect()
        })
        .collect();
    let Some(specs) = crate::overlap_dnf_specs(crate::OverlapDnfSpecsArgs {
        groups: &groups,
        use_flags: use_set,
    }) else {
        return expanded;
    };
    specs_to_entries(&specs).unwrap_or(expanded)
}

fn dnf_eligible(entries: &[DepEntry]) -> bool {
    entries
        .iter()
        .all(|entry| matches!(entry, DepEntry::Atom(_) | DepEntry::AnyOf(_)))
        && entries
            .iter()
            .filter(|entry| matches!(entry, DepEntry::AnyOf(_)))
            .count()
            >= 2
}

fn specs_to_entries(specs: &[crate::NormalizedGroup]) -> Option<Vec<DepEntry>> {
    use crate::NormalizedGroup;
    let mut out = Vec::new();
    for spec in specs {
        match spec {
            NormalizedGroup::Plain(atoms) => {
                out.extend(DepEntry::parse(&atoms.join(" ")).ok()?);
            }
            NormalizedGroup::Or(alts) => {
                let mut cleaned: Vec<Vec<String>> = alts.iter().map(|a| unique_atoms(a)).collect();
                cleaned.sort_by_key(|alt| distinct_cp_count(alt));
                let branches: Vec<DepEntry> = cleaned
                    .into_iter()
                    .filter(|alt| !alt.is_empty())
                    .map(|alt| {
                        let deps = DepEntry::parse(&alt.join(" ")).ok()?;
                        Some(if deps.len() == 1 {
                            deps.into_iter().next()?
                        } else {
                            DepEntry::AllOf(deps)
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                if !branches.is_empty() {
                    out.push(DepEntry::AnyOf(branches));
                }
            }
        }
    }
    Some(out)
}

fn unique_atoms(atoms: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    atoms
        .iter()
        .filter(|atom| seen.insert(atom.as_str()))
        .cloned()
        .collect()
}

fn distinct_cp_count(atoms: &[String]) -> usize {
    let cps: HashSet<String> = atoms
        .iter()
        .filter_map(|atom| parse_dep_atom(atom, "overlap_dnf"))
        .filter(|atom| atom.blocker == portage_dep::Blocker::None)
        .map(|atom| format!("{}/{}", atom.category, atom.package))
        .collect();
    cps.len()
}

/// Inputs of [`prepare_version_deps`].
pub(crate) struct PrepareDeps<'a> {
    pub(crate) lazy: &'a LazyRepo,
    pub(crate) installed: &'a [InstalledPackage],
    pub(crate) cp: &'a str,
    pub(crate) version: &'a str,
    pub(crate) slot: &'a str,
    pub(crate) use_set: &'a HashSet<String>,
    pub(crate) overrides: &'a super::OrChoiceOverrides,
}

/// The whole engine-fact pipeline for one version, moving the trees through
/// each stage: overlap DNF, self-cycle strip, replaced build-self strip,
/// absent-arm strip, joint-slot joining, switched-off arms, arm ranking and
/// overrides. `None` when an active dep requires a cp with no candidate.
pub(crate) fn prepare_version_deps(
    args: PrepareDeps<'_>,
    classes: [Vec<DepEntry>; 5],
) -> Option<[Vec<DepEntry>; 5]> {
    let dnf = apply_overlap_dnf(classes, args.use_set);
    let self_stripped = without_self_alternatives_for(
        SelfAltView {
            lazy: args.lazy,
            cp: args.cp,
            version: args.version,
            slot: args.slot,
            installed: args.installed,
        },
        dnf,
    );
    let replaced =
        without_replaced_build_self_deps(args.cp, args.slot, args.installed, self_stripped);
    let absent = without_absent_alternatives(args.lazy, args.installed, replaced);
    let joined = join_same_package_atoms(args.lazy, args.installed, absent);
    let active = without_switched_off_arms(joined, args.use_set);
    let ranked = rank_or_alternatives(args.lazy, args.cp, active, args.use_set);
    let cpv = format!("{}-{}", args.cp, args.version);
    let ordered = apply_or_overrides_to_classes(ranked, &cpv, args.overrides);
    let unavailable = |other: &str| unavailable_cp(args.lazy, args.installed, other);
    if ordered
        .iter()
        .any(|class| needs_absent_cp(class, args.use_set, &unavailable))
    {
        return None;
    }
    Some(ordered)
}

/// Whether an atom of a binary's optional build-time dependency has a visible
/// or installed candidate.
fn optional_dep_atom_satisfiable(
    lazy: &LazyRepo,
    installed: &[InstalledPackage],
    dep: &Dep,
) -> bool {
    if dep.blocker.is_some() {
        return false;
    }
    let cp = format!("{}", dep.cpn);
    let versions = atom_versions(dep);
    let slot = target_slot(dep);
    let slot_ok = |candidate: &str| slot.as_deref().is_none_or(|wanted| wanted == candidate);
    let version_ok = |candidate: &str| {
        Version::parse(candidate).map_or(true, |version| versions.contains(&version))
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
    entries: Vec<DepEntry>,
    satisfiable: &dyn Fn(&Dep) -> bool,
) -> Vec<DepEntry> {
    filter_tree(
        entries,
        &mut |dep| satisfiable(dep),
        KeepMode::DropEmpty,
        true,
    )
}

/// Drop the build-time dependencies of a binary that no visible or installed
/// package satisfies: the engine treats every offered dependency as required,
/// while a binary's build-time keys are optional.
// Portage: depgraph.py, _add_pkg_deps (optional build-time deps of a built package)
pub(crate) fn without_unsatisfied_binary_build_deps(
    lazy: &LazyRepo,
    installed: &[InstalledPackage],
    classes: &[Vec<DepEntry>; 5],
) -> [Vec<DepEntry>; 5] {
    let satisfiable = |dep: &Dep| optional_dep_atom_satisfiable(lazy, installed, dep);
    std::array::from_fn(|i| {
        if i == 0 || i == 2 {
            keep_satisfiable_optional(classes[i].clone(), &satisfiable)
        } else {
            classes[i].clone()
        }
    })
}

/// Apply `overrides` to all five dep classes: the traversal both
/// [`BridgeRepo::versions_for`] (engine facts) and [`or_member_view`]
/// (post-solve analysis) share, so a group index computed from one solve
/// addresses the same group on the next pass. The `||` counter restarts
/// per class (the class rides in the key); `^^`/`??` nodes are traversed
/// but never reordered.
pub(crate) fn apply_or_overrides_to_classes(
    classes: [Vec<DepEntry>; 5],
    cpv: &str,
    overrides: &OrChoiceOverrides,
) -> [Vec<DepEntry>; 5] {
    if !overrides.groups.keys().any(|key| key.cpv == cpv) {
        return classes;
    }
    let mut class = 0;
    classes.map(|entries| {
        let index = class;
        class += 1;
        let mut next_index = 0;
        apply_or_overrides_to_entries(entries, (cpv, index), overrides, &mut next_index)
    })
}

/// Apply `overrides` to one dep class: every `||` node is visited in
/// pre-order (the same traversal [`compute_or_overrides`] numbers groups
/// with, so `index` lines up), then the stored order is enforced --
/// branches missing from it are dropped, unknown stored keys ignored. The
/// raw md5-cache strings (`raw_deps`, the merge-order/display source) are
/// untouched: only the parsed facts the engine converts change.
pub(crate) fn apply_or_overrides_to_entries(
    entries: Vec<DepEntry>,
    key_prefix: (&str, usize),
    overrides: &OrChoiceOverrides,
    next_index: &mut usize,
) -> Vec<DepEntry> {
    let mut rewrite = |children: Vec<DepEntry>| {
        let index = *next_index;
        *next_index += 1;
        (
            reorder_overridden(children, key_prefix, overrides, index),
            true,
        )
    };
    rewrite_tree(entries, &mut rewrite, true, true)
}

fn reorder_overridden(
    children: Vec<DepEntry>,
    key_prefix: (&str, usize),
    overrides: &OrChoiceOverrides,
    index: usize,
) -> Vec<DepEntry> {
    let key = OrGroupKey {
        cpv: key_prefix.0.to_string(),
        class: key_prefix.1,
        index,
    };
    let Some(want) = overrides.groups.get(&key) else {
        return children;
    };
    let live: Vec<String> = children.iter().map(or_branch_key).collect();
    if !want.fingerprint.iter().all(|key| live.contains(key)) {
        return children;
    }
    let mut unused: Vec<(String, DepEntry)> = children
        .into_iter()
        .map(|child| (or_branch_key(&child), child))
        .collect();
    let mut out = Vec::new();
    for key in &want.order {
        if let Some(pos) = unused.iter().position(|(k, _)| k == key) {
            out.push(unused.remove(pos).1);
        }
    }
    out
}
