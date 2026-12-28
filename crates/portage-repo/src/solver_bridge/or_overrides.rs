//! Post-solve || branch reorder and drop overrides computed from the simulated Portage walk order.

use crate::solver_bridge::*;

// --- `||` in-graph preference (post-solve reorder fixpoint) ------------------

/// One `||` group's address: the member version whose dep strings hold it,
/// the dep class index (DEPEND/RDEPEND/BDEPEND/PDEPEND/IDEPEND = 0-4, the
/// same order [`version_row`] consumes), and the group's pre-order index
/// among the class's `||` nodes. The index is structural: reordering or
/// dropping branches inside the node itself never moves it, so an override
/// computed from one solve still addresses the same group on the next
/// pass. The one shape that does move it (a nested `||` inside a dropped
/// branch) is caught by the stored content fingerprint instead.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct OrGroupKey {
    pub(crate) cpv: String,
    pub(crate) class: usize,
    pub(crate) index: usize,
}

/// The desired branch order for one [`OrGroupKey`]: `order` is the full
/// branch-key sequence the engine should see (a branch missing from it is
/// dropped from the facts), `fingerprint` the sorted branch keys the order
/// was computed from. An entry whose group content changed addresses a
/// different group and is skipped on apply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct OrGroupOrder {
    pub(crate) fingerprint: Vec<String>,
    pub(crate) order: Vec<String>,
}

/// Per-solve `||` overrides for the pubgrub facts: which `||` groups read
/// in a different branch order (or without a branch) than the ebuild lists
/// them. Pubgrub-only: [`BridgeRepo::versions_for`] applies them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct OrChoiceOverrides {
    pub(crate) groups: HashMap<OrGroupKey, OrGroupOrder>,
}

impl OrChoiceOverrides {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Deterministic rendering for the fixpoint's oscillation history
    /// (fingerprint and order both: two passes can agree on the surviving
    /// branch while disagreeing on what was dropped).
    pub(crate) fn signature(&self) -> String {
        let mut parts: Vec<String> = self
            .groups
            .iter()
            .map(|(key, order)| {
                format!(
                    "{}|{}|{}={}|{}",
                    key.cpv,
                    key.class,
                    key.index,
                    order.fingerprint.join(","),
                    order.order.join(",")
                )
            })
            .collect();
        parts.sort();
        parts.join(";")
    }
}

/// Structural key for one direct `||` branch: the atom's identity (cp,
/// slot pin, version floor, USE deps) for [`portage_solver::DepEntry::Atom`]
/// branches, the nested content for group branches. Two branches naming the
/// same cp in different slots (`|| ( foo:1 foo:2 )`) key differently.
pub(crate) fn or_branch_key(entry: &portage_solver::DepEntry) -> String {
    match entry {
        portage_solver::DepEntry::Atom(dep) => {
            let version_part = match (&dep.op, &dep.version) {
                (Some(op), Some(version)) => {
                    format!("{op:?}{version:?}{}", if dep.glob { "*" } else { "" })
                }
                _ => String::new(),
            };
            let use_part = match &dep.use_deps {
                None => String::new(),
                Some(uds) => {
                    let mut parts: Vec<String> =
                        uds.iter().map(|item| format!("{item:?}")).collect();
                    parts.sort();
                    parts.join(",")
                }
            };
            format!(
                "atom:{}|{:?}|{}|{}",
                dep.cpn, dep.slot_dep, version_part, use_part
            )
        }
        portage_solver::DepEntry::AllOf(children) => format!(
            "all({})",
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
        portage_solver::DepEntry::UseConditional {
            flag,
            negate,
            children,
        } => format!(
            "use({}{}:{})",
            if *negate { "!" } else { "" },
            flag.as_str(),
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
        portage_solver::DepEntry::AnyOf(children) => format!(
            "any({})",
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
        portage_solver::DepEntry::ExactlyOneOf(children) => format!(
            "one({})",
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
        portage_solver::DepEntry::AtMostOneOf(children) => format!(
            "maybe({})",
            children
                .iter()
                .map(or_branch_key)
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

/// Whether any atom in `entries` (nested groups included) is a blocker:
/// groups carrying blockers are never reordered or trimmed (the task's
/// "must not alter blockers" rule).
pub(crate) fn or_subtree_has_blocker(entries: &[portage_solver::DepEntry]) -> bool {
    entries.iter().any(|entry| match entry {
        portage_solver::DepEntry::Atom(dep) => dep.blocker.is_some(),
        portage_solver::DepEntry::UseConditional { children, .. } => {
            or_subtree_has_blocker(children)
        }
        portage_solver::DepEntry::AllOf(children)
        | portage_solver::DepEntry::AnyOf(children)
        | portage_solver::DepEntry::ExactlyOneOf(children)
        | portage_solver::DepEntry::AtMostOneOf(children) => or_subtree_has_blocker(children),
    })
}

/// Apply `overrides` to one dep class: every `||` node is visited in
/// pre-order (the same traversal [`compute_or_overrides`] numbers groups
/// with, so `index` lines up), then the stored order is enforced --
/// branches missing from it are dropped, unknown stored keys ignored. The
/// raw md5-cache strings (`raw_deps`, the merge-order/display source) are
/// untouched: only the parsed facts the engine converts change.
pub(crate) fn apply_or_overrides_to_entries(
    entries: &[portage_solver::DepEntry],
    key_prefix: (&str, usize),
    overrides: &OrChoiceOverrides,
    next_index: &mut usize,
) -> Vec<portage_solver::DepEntry> {
    use portage_solver::DepEntry;
    entries
        .iter()
        .map(|entry| match entry {
            DepEntry::AnyOf(children) => {
                let index = *next_index;
                *next_index += 1;
                let reordered: Vec<DepEntry> = match overrides.groups.get(&OrGroupKey {
                    cpv: key_prefix.0.to_string(),
                    class: key_prefix.1,
                    index,
                }) {
                    Some(want) => {
                        let live: Vec<String> = children.iter().map(or_branch_key).collect();
                        // A group whose content does not contain the stored
                        // content is a different node (a nested `||` inside
                        // a dropped branch moved the index onto it) and is
                        // left alone. Otherwise the stored order is
                        // enforced for the branches it names; live branches
                        // missing from it were dropped on the analysis pass
                        // and stay dropped, unknown stored keys are ignored.
                        // (`live` is the base record content, which never
                        // changes within a resolve, so a stored entry always
                        // still addresses its own group here.)
                        if !want.fingerprint.iter().all(|key| live.contains(key)) {
                            children.clone()
                        } else {
                            let mut unused: Vec<&DepEntry> = children.iter().collect();
                            let mut out = Vec::new();
                            for key in &want.order {
                                if let Some(pos) =
                                    unused.iter().position(|c| &or_branch_key(c) == key)
                                {
                                    out.push(unused.remove(pos).clone());
                                }
                            }
                            out
                        }
                    }
                    None => children.clone(),
                };
                DepEntry::AnyOf(
                    reordered
                        .into_iter()
                        .map(|child| {
                            apply_or_overrides_to_entry(&child, key_prefix, overrides, next_index)
                        })
                        .collect(),
                )
            }
            DepEntry::AllOf(children) => DepEntry::AllOf(
                children
                    .iter()
                    .map(|child| {
                        apply_or_overrides_to_entry(child, key_prefix, overrides, next_index)
                    })
                    .collect(),
            ),
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => DepEntry::UseConditional {
                flag: *flag,
                negate: *negate,
                children: children
                    .iter()
                    .map(|child| {
                        apply_or_overrides_to_entry(child, key_prefix, overrides, next_index)
                    })
                    .collect(),
            },
            // `^^`/`??` groups are never reordered (task rule), but a
            // nested `||` inside one still takes its own override.
            DepEntry::ExactlyOneOf(children) | DepEntry::AtMostOneOf(children) => {
                let reworked: Vec<DepEntry> = children
                    .iter()
                    .map(|child| {
                        apply_or_overrides_to_entry(child, key_prefix, overrides, next_index)
                    })
                    .collect();
                match entry {
                    DepEntry::ExactlyOneOf(_) => DepEntry::ExactlyOneOf(reworked),
                    _ => DepEntry::AtMostOneOf(reworked),
                }
            }
            _ => entry.clone(),
        })
        .collect()
}

/// Apply `overrides` to all five dep classes: the traversal both
/// [`BridgeRepo::versions_for`] (engine facts) and [`or_member_view`]
/// (post-solve analysis) share, so a group index computed from one solve
/// addresses the same group on the next pass. The `||` counter restarts
/// per class (the class rides in the key); `^^`/`??` nodes are traversed
/// but never reordered.
pub(crate) fn apply_or_overrides_to_classes(
    classes: &[Vec<portage_solver::DepEntry>; 5],
    cpv: &str,
    overrides: &OrChoiceOverrides,
) -> [Vec<portage_solver::DepEntry>; 5] {
    std::array::from_fn(|class| {
        let mut next_index = 0;
        apply_or_overrides_to_entries(&classes[class], (cpv, class), overrides, &mut next_index)
    })
}

/// Owned variant of [`apply_or_overrides_to_classes`]: skips the whole tree
/// when no override addresses this version.
pub(crate) fn apply_or_overrides_to_classes_owned(
    classes: [Vec<portage_solver::DepEntry>; 5],
    cpv: &str,
    overrides: &OrChoiceOverrides,
) -> [Vec<portage_solver::DepEntry>; 5] {
    if !overrides.groups.keys().any(|key| key.cpv == cpv) {
        return classes;
    }
    let mut slots: [Option<Vec<portage_solver::DepEntry>>; 5] = classes.map(Some);
    std::array::from_fn(|class| {
        let mut next_index = 0;
        apply_or_overrides_entries_owned(
            slots[class].take().unwrap_or_default(),
            (cpv, class),
            overrides,
            &mut next_index,
        )
    })
}

fn apply_or_overrides_entries_owned(
    entries: Vec<portage_solver::DepEntry>,
    key_prefix: (&str, usize),
    overrides: &OrChoiceOverrides,
    next_index: &mut usize,
) -> Vec<portage_solver::DepEntry> {
    entries
        .into_iter()
        .map(|entry| apply_or_overrides_entry_owned(entry, key_prefix, overrides, next_index))
        .collect()
}

fn apply_or_overrides_entry_owned(
    entry: portage_solver::DepEntry,
    key_prefix: (&str, usize),
    overrides: &OrChoiceOverrides,
    next_index: &mut usize,
) -> portage_solver::DepEntry {
    use portage_solver::DepEntry;
    match entry {
        DepEntry::AnyOf(children) => {
            let index = *next_index;
            *next_index += 1;
            let reordered = reorder_overridden_owned(children, key_prefix, overrides, index);
            DepEntry::AnyOf(apply_or_overrides_entries_owned(
                reordered, key_prefix, overrides, next_index,
            ))
        }
        DepEntry::AllOf(children) => DepEntry::AllOf(apply_or_overrides_entries_owned(
            children, key_prefix, overrides, next_index,
        )),
        DepEntry::UseConditional {
            flag,
            negate,
            children,
        } => DepEntry::UseConditional {
            flag,
            negate,
            children: apply_or_overrides_entries_owned(children, key_prefix, overrides, next_index),
        },
        DepEntry::ExactlyOneOf(children) => DepEntry::ExactlyOneOf(
            apply_or_overrides_entries_owned(children, key_prefix, overrides, next_index),
        ),
        DepEntry::AtMostOneOf(children) => DepEntry::AtMostOneOf(apply_or_overrides_entries_owned(
            children, key_prefix, overrides, next_index,
        )),
        other => other,
    }
}

fn reorder_overridden_owned(
    children: Vec<portage_solver::DepEntry>,
    key_prefix: (&str, usize),
    overrides: &OrChoiceOverrides,
    index: usize,
) -> Vec<portage_solver::DepEntry> {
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
    let mut unused: Vec<(String, portage_solver::DepEntry)> = children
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

/// Whether a kept installed version's build-time classes reach the engine:
/// expanded under deep, bdeps on, and not rebuilding (a rebuild member
/// already expands every class). Portage's `_add_pkg_deps` traverses
/// DEPEND/BDEPEND for a built package when `bdeps` is `y`/`auto`, blanking
/// them only with `--with-bdeps=n`.
// Portage: _emerge/depgraph.py, _add_pkg_deps (built-package bdeps branch)
pub(crate) fn keeps_buildtime(kept: &KeptInstalled, cpv: &str) -> bool {
    kept.deep_expands(cpv)
        && kept.with_bdeps
        && kept.installed.contains(cpv)
        && !kept.rebuild.contains(cpv)
}

/// Fold DEPEND/BDEPEND into RDEPEND for [`keeps_buildtime`] versions: the
/// engine answers a kept installed version with its runtime classes only, so
/// its build-time edges would never solve. Display still reads the raw split.
pub(crate) fn fold_buildtime_for_kept(
    classes: [Vec<portage_solver::DepEntry>; 5],
) -> [Vec<portage_solver::DepEntry>; 5] {
    let [depend, rdepend, bdepend, pdepend, idepend] = classes;
    let mut runtime = rdepend;
    runtime.extend(depend);
    runtime.extend(bdepend);
    [Vec::new(), runtime, Vec::new(), pdepend, idepend]
}

/// The [`apply_or_overrides_to_entries`] rule over one entry (for `||`
/// children that are groups themselves).
pub(crate) fn apply_or_overrides_to_entry(
    entry: &portage_solver::DepEntry,
    key_prefix: (&str, usize),
    overrides: &OrChoiceOverrides,
    next_index: &mut usize,
) -> portage_solver::DepEntry {
    apply_or_overrides_to_entries(
        std::slice::from_ref(entry),
        key_prefix,
        overrides,
        next_index,
    )
    .into_iter()
    .next()
    .expect("a one-entry override keeps one entry")
}

/// The engine's view of one solution member's dep classes: the same source
/// [`BridgeRepo::versions_for`] hands the engine (repo md5-cache, or the
/// vdb reader for a deep installed member), with the G3 self-cycle rule
/// and the current `||` overrides applied, plus the member's effective USE
/// (the same source [`BridgeRepo::desired_use`] answers). `None` for a
/// kept leaf (the engine sees empty deps) or a member with no record.
#[allow(clippy::too_many_arguments)]
pub(crate) fn or_member_view(
    lazy: &LazyRepo,
    kept: &KeptInstalled,
    installed: &[super::InstalledPackage],
    cp: &str,
    version: &str,
    overrides: &OrChoiceOverrides,
) -> Option<([Vec<portage_solver::DepEntry>; 5], HashSet<String>)> {
    let cpv = format!("{cp}-{version}");
    // Same leaf rule as `versions_for`: a kept non-rebuild member past the
    // `--deep=N` bound contributes no edges, so none of its `||` groups is
    // evaluated.
    if !kept.expands(&cpv) {
        return None;
    }
    let loaded = lazy.load_versions(cp).ok()?;
    let repo_record = loaded.iter().find(|record| record.version == version);
    // Classes: the vdb reader for an expanding installed member (like
    // `versions_for`, including versions gone from the repo), otherwise
    // the repo record.
    let (classes, slot) = match (
        kept.installed.contains(&cpv)
            && (kept.deep_expands(&cpv) || (kept.deep && kept.rebuild.contains(&cpv))),
        cp.split_once('/'),
    ) {
        (true, Some((category, package))) => {
            let classes = lazy.installed_parsed_deps(category, package, version);
            let slot = repo_record.map_or_else(
                || {
                    lazy.installed_record(category, package, version)
                        .map(|record| record.slot)
                        .unwrap_or_default()
                },
                |record| record.slot.clone(),
            );
            (classes, slot)
        }
        _ => {
            let record = repo_record?;
            (record.deps.clone(), record.slot.clone())
        }
    };
    // Same fold as `versions_for`, so the `||` override indices and the walk
    // simulation see the classes the engine solves under.
    let classes = if keeps_buildtime(kept, &cpv) {
        fold_buildtime_for_kept(classes)
    } else {
        classes
    };
    // USE: the vdb flags for an expanding kept member, else the config USE of
    // the repo record (like `desired_use`; an installed-only version with
    // no repo record answers empty there too).
    let use_set: std::rc::Rc<HashSet<String>> =
        if kept.deep_expands(&cpv) && kept.installed.contains(&cpv) && !kept.rebuild.contains(&cpv)
        {
            match cp.split_once('/') {
                Some((category, package)) => std::rc::Rc::new(
                    installed_pkg_iuse_and_use(&lazy.root, category, package, version).1,
                ),
                None => std::rc::Rc::new(HashSet::new()),
            }
        } else if let Some(record) = repo_record {
            lazy.use_of(record)
        } else {
            std::rc::Rc::new(HashSet::new())
        };
    let use_set = use_set.as_ref();
    // What the engine converts: overlap DNF, the G3 self-cycle strip, the
    // active arms, the shared arm ranking and the current `||` overrides, in
    // the same order `versions_for` applies them so group indices and arm
    // order line up.
    let dnf = apply_overlap_dnf(&classes, use_set);
    let stripped = join_same_package_atoms(
        lazy,
        installed,
        without_absent_alternatives(
            lazy,
            installed,
            &without_self_alternatives_for(
                SelfAltView {
                    lazy,
                    cp,
                    version,
                    slot: &slot,
                    installed,
                },
                &dnf,
            ),
        ),
    );
    let active = without_switched_off_arms(&stripped, use_set);
    let ranked = rank_or_alternatives(lazy, cp, &active, use_set);
    Some((
        apply_or_overrides_to_classes(&ranked, &cpv, overrides),
        (*use_set).clone(),
    ))
}

/// Every atom under one `||` branch (direct or nested in a plain group).
pub(crate) fn or_branch_atoms<'a>(
    branch: &'a portage_solver::DepEntry,
    out: &mut Vec<&'a portage_solver::Dep>,
) {
    match branch {
        portage_solver::DepEntry::Atom(dep) => out.push(dep),
        portage_solver::DepEntry::AllOf(children) => {
            for child in children {
                or_branch_atoms(child, out);
            }
        }
        // A conditional or nested choice as a direct `||` branch: its atoms
        // still name the packages the branch would merge.
        portage_solver::DepEntry::UseConditional { children, .. } => {
            for child in children {
                or_branch_atoms(child, out);
            }
        }
        portage_solver::DepEntry::AnyOf(children)
        | portage_solver::DepEntry::ExactlyOneOf(children)
        | portage_solver::DepEntry::AtMostOneOf(children) => {
            for child in children {
                or_branch_atoms(child, out);
            }
        }
    }
}

/// Whether one `||` branch is the branch Portage would take: every package
/// it names is selected independently of this group (in the plan *and*
/// required from another parent or as a root target) *before* this group
/// resolves in Portage's walk (a package added later, like util-linux
/// behind the pager root, never won the group), its atoms match the
/// planned versions (slot pins still bind), and its USE deps hold under
/// the member's effective USE. `installed_blocking` names a direct atom
/// branch an installed instance satisfies while it is not the desired one:
/// the engine's installed-preference takes it regardless of branch order
/// (`provider/solve.rs`), so reordering alone cannot fix the group and the
/// branch is dropped from the facts instead.
pub(crate) struct OrBranchStanding {
    pub(crate) qualifies: bool,
    pub(crate) installed_blocking: bool,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn or_branch_standing(
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    branch: &portage_solver::DepEntry,
    member_cp: &str,
    member_cpv: &str,
    class: usize,
    index: usize,
    walk: &WalkOrder,
    member_use: &HashSet<String>,
    plan_ver: &HashMap<String, String>,
    taken: &HashSet<(String, String)>,
    root_cps: &HashSet<String>,
) -> OrBranchStanding {
    let not_qualifying = OrBranchStanding {
        qualifies: false,
        installed_blocking: false,
    };
    let mut atoms = Vec::new();
    or_branch_atoms(branch, &mut atoms);
    if atoms.is_empty() {
        return not_qualifying;
    }
    let direct_atom = match branch {
        portage_solver::DepEntry::Atom(dep) => Some(dep),
        _ => None,
    };
    // Group branches (`( a b )`, conditionals) reorder only: dropping one
    // of several packages is never faithful.
    let mut installed_blocking = false;
    if let Some(dep) = direct_atom {
        let cp = format!("{}", dep.cpn);
        if installed_satisfies_self(dep, &cp, installed) {
            installed_blocking = true;
        }
    }
    for atom in atoms {
        let cp = format!("{}", atom.cpn);
        // Independently selected: in the plan, and required from somewhere
        // other than this group (another parent's edge, or the probe's own
        // target). A package the solve merged only through this group
        // (gnome-keyring via the virtual) is not.
        let Some(plan_version) = plan_ver.get(&cp) else {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        };
        if !root_cps.contains(&cp)
            && !taken
                .iter()
                .any(|(parent, child)| child == &cp && parent != member_cp)
        {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        }
        // Walk-ordered: in Portage's walk the group resolves against the
        // graph as it stands then, so an alternative added only later (or
        // never — a complete-mode latecomer the walk never reaches) cannot
        // have won it. A member the walk never reaches keeps the old
        // order-blind answer: there is no walk information to refine it.
        let early = match (
            walk.added.get(&cp),
            walk.resolved.get(&(member_cpv.to_string(), class, index)),
        ) {
            (Some(added), Some(resolved)) => added < resolved,
            _ => !walk.added.contains_key(member_cp),
        };
        if !early {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        }
        // The atom must match the planned version: a slot pin naming
        // another slot (or a version floor the plan does not satisfy) is a
        // different choice, not this branch winning.
        let plan_cpv = format!("{cp}-{plan_version}");
        let Ok(cpv) = portage_solver::Cpv::parse(&plan_cpv) else {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        };
        let slot = lazy.load_versions(&cp).ok().and_then(|versions| {
            versions
                .iter()
                .find(|record| record.version == *plan_version)
                .map(|record| record.slot.clone())
        });
        let Some(slot) = slot else {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        };
        if !atom.matches_cpv(&cpv, portage_atom::Slot::parse(&slot).ok().as_ref()) {
            return OrBranchStanding {
                qualifies: false,
                installed_blocking,
            };
        }
        // USE deps still bind: a branch Portage would reject (or
        // autounmask-gate) is not the faithful pick.
        if let Some(uds) = atom.use_deps.as_ref()
            && !uds.is_empty()
        {
            let record = lazy.load_versions(&cp).ok().and_then(|versions| {
                versions
                    .iter()
                    .find(|r| r.version == *plan_version)
                    .cloned()
            });
            let Some(record) = record else {
                return OrBranchStanding {
                    qualifies: false,
                    installed_blocking,
                };
            };
            let repo_iuse: HashSet<String> = parse_iuse(&record.iuse).into_iter().collect();
            if !use_deps_satisfied(uds, member_use, &repo_iuse, &lazy.use_of(&record)) {
                return OrBranchStanding {
                    qualifies: false,
                    installed_blocking,
                };
            }
        }
    }
    OrBranchStanding {
        qualifies: true,
        installed_blocking,
    }
}

/// Visit every `||` node in one dep class in pre-order (the same traversal
/// [`apply_or_overrides_to_entries`] numbers groups with): collected as
/// `(index, children snapshot, active under the member USE)`. `^^`/`??`
/// nodes are traversed but never collected.
pub(crate) fn visit_or_groups(
    entries: &[portage_solver::DepEntry],
    member_use: &HashSet<String>,
    active: bool,
    next_index: &mut usize,
    out: &mut Vec<(usize, Vec<portage_solver::DepEntry>, bool)>,
) {
    use portage_solver::DepEntry;
    for entry in entries {
        match entry {
            DepEntry::AnyOf(children) => {
                let index = *next_index;
                *next_index += 1;
                out.push((index, children.clone(), active));
                for child in children {
                    visit_or_groups(
                        std::slice::from_ref(child),
                        member_use,
                        active,
                        next_index,
                        out,
                    );
                }
            }
            DepEntry::AllOf(children) => {
                visit_or_groups(children, member_use, active, next_index, out);
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                let child_active = active && (member_use.contains(flag.as_str()) != *negate);
                visit_or_groups(children, member_use, child_active, next_index, out);
            }
            DepEntry::ExactlyOneOf(children) | DepEntry::AtMostOneOf(children) => {
                visit_or_groups(children, member_use, active, next_index, out);
            }
            _ => {}
        }
    }
}

/// Portage's graph-fill order simulated over one solved plan: which
/// packages are already in the digraph when each `||` group resolves.
/// `added` maps `cp` to its `_add_pkg` step; `resolved` maps
/// `(member cpv, dep class, group index)` to its disjunction-pop step.
/// A member or alternative the walk never reaches (complete-mode
/// latecomers) has no entry and counts as added last.
/// // Portage: `_emerge/depgraph.py`, `_create_graph`.
pub(crate) struct WalkOrder {
    pub(crate) added: HashMap<String, usize>,
    pub(crate) resolved: HashMap<(String, usize, usize), usize>,
}

/// Active plain (non-`||`) atoms of one dep class in written order: what
/// `_queue_disjunctive_deps` yields for immediate `_add_dep` (`^^`/`??`
/// groups are transparent there, as in `dep_zapdeps`; `||` branches are
/// not collected — they enter at resolution time).
pub(crate) fn walk_plain_children(
    entries: &[portage_solver::DepEntry],
    member_use: &HashSet<String>,
    active: bool,
    out: &mut Vec<String>,
) {
    use portage_solver::DepEntry;
    for entry in entries {
        match entry {
            DepEntry::Atom(dep) => {
                if active && dep.blocker.is_none() {
                    out.push(format!("{}", dep.cpn));
                }
            }
            DepEntry::AllOf(children) => {
                walk_plain_children(children, member_use, active, out);
            }
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                walk_plain_children(
                    children,
                    member_use,
                    active && (member_use.contains(flag.as_str()) != *negate),
                    out,
                );
            }
            // A `||` branch's atoms enter only when the group resolves.
            DepEntry::AnyOf(_) => {}
            DepEntry::ExactlyOneOf(children) | DepEntry::AtMostOneOf(children) => {
                walk_plain_children(children, member_use, active, out);
            }
        }
    }
}

/// Dep classes in the order `_add_pkg_deps` processes them (build-time
/// classes queue their disjunctions last, so those pop first).
pub(crate) const WALK_CLASS_ORDER: [usize; 5] = [1, 4, 3, 0, 2];

/// One queued disjunction frame: a member's `||` groups of one dep class
/// in written order (frames pop LIFO across members and classes).
pub(crate) struct WalkFrame {
    pub(crate) member_cp: String,
    pub(crate) member_cpv: String,
    pub(crate) class: usize,
    pub(crate) groups: Vec<(usize, Vec<portage_solver::DepEntry>)>,
}

/// Append-only walk add: first add wins (`previously_added` is never
/// re-pushed), and only plan members enter the graph.
pub(crate) fn walk_add(
    walk: &mut WalkOrder,
    step: &mut usize,
    stack: &mut Vec<(String, String)>,
    plan_ver: &HashMap<&str, &str>,
    cp: &str,
) {
    if plan_ver.contains_key(cp) && !walk.added.contains_key(cp) {
        walk.added.insert(cp.to_string(), *step);
        *step += 1;
        stack.push((cp.to_string(), plan_ver[cp].to_string()));
    }
}

/// Simulate `_create_graph` over the solved plan: roots first (in
/// request-atom order), then a LIFO package stack for plain deps plus a
/// LIFO disjunction stack for `||` groups (drained only when the package
/// stack empties). Taken children of a group resolve after every group
/// of their frame (`_select_atoms` finishes before `_minimize_children`
/// adds anything), so they never count as in-graph for their own frame.
pub(crate) fn simulate_walk_order(
    order: &[(String, String)],
    parents: &HashMap<String, Vec<(String, String)>>,
    root_order: &[String],
    views: &HashMap<String, ([Vec<portage_solver::DepEntry>; 5], HashSet<String>)>,
) -> WalkOrder {
    let plan_ver: HashMap<&str, &str> = order
        .iter()
        .map(|(cp, version)| (cp.as_str(), version.as_str()))
        .collect();
    let taken = solution_taken_edges(parents);
    let mut walk = WalkOrder {
        added: HashMap::new(),
        resolved: HashMap::new(),
    };
    let mut step: usize = 0;
    let mut stack: Vec<(String, String)> = Vec::new();
    for cp in root_order {
        walk_add(&mut walk, &mut step, &mut stack, &plan_ver, cp);
    }
    // One frame per (member, class): its groups in written order.
    let mut disj: Vec<WalkFrame> = Vec::new();
    while !stack.is_empty() || !disj.is_empty() {
        while let Some((cp, version)) = stack.pop() {
            let cpv = format!("{cp}-{version}");
            let Some((classes, use_set)) = views.get(&cpv) else {
                continue;
            };
            for class in WALK_CLASS_ORDER {
                let mut plain = Vec::new();
                walk_plain_children(&classes[class], use_set, true, &mut plain);
                for child in &plain {
                    walk_add(&mut walk, &mut step, &mut stack, &plan_ver, child);
                }
                let mut found = Vec::new();
                let mut next_index = 0;
                visit_or_groups(&classes[class], use_set, true, &mut next_index, &mut found);
                let frame: Vec<(usize, Vec<portage_solver::DepEntry>)> = found
                    .into_iter()
                    .filter(|(_, children, active)| *active && !children.is_empty())
                    .map(|(index, children, _)| (index, children))
                    .collect();
                if !frame.is_empty() {
                    disj.push(WalkFrame {
                        member_cp: cp.clone(),
                        member_cpv: cpv.clone(),
                        class,
                        groups: frame,
                    });
                }
            }
        }
        if let Some(frame) = disj.pop() {
            for (index, _) in &frame.groups {
                walk.resolved
                    .insert((frame.member_cpv.clone(), frame.class, *index), step);
                step += 1;
            }
            for (_, children) in &frame.groups {
                for branch in children {
                    let mut atoms = Vec::new();
                    or_branch_atoms(branch, &mut atoms);
                    for atom in atoms {
                        let child = format!("{}", atom.cpn);
                        if taken.contains(&(frame.member_cp.clone(), child.clone())) {
                            walk_add(&mut walk, &mut step, &mut stack, &plan_ver, &child);
                        }
                    }
                }
            }
        }
    }
    walk
}

/// The desired `||` facts for the next solve, from the solved plan: for
/// every `||` group in the deps of a selected member (as the engine saw
/// them, G3 strip and current overrides included), the first-listed
/// independently-selected branch moves first (the engine's final fallback
/// is the first-listed alternative), and an installed-satisfying direct
/// branch that is not that pick is dropped (the engine's
/// installed-preference ignores order, so keeping it would keep the wrong
/// pick). Portage: atoms for already-in-graph packages preferred
/// (`depgraph.py:778-793`), with the in-bin in-graph promotion over an
/// installed-only alternative (`dep_check.py` `dep_zapdeps`). Groups with
/// no independently-selected branch, with blockers, or behind an
/// unsatisfied USE conditional keep their facts: the engine and Portage
/// already agree there (first-listed fallback on both sides).
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_or_overrides(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    kept: &KeptInstalled,
    installed: &[super::InstalledPackage],
    order: &[(String, String)],
    parents: &HashMap<String, Vec<(String, String)>>,
    root_cps: &HashSet<String>,
    current: &OrChoiceOverrides,
) -> OrChoiceOverrides {
    if req.nodeps {
        return current.clone();
    }
    let taken = solution_taken_edges(parents);
    let plan_ver: HashMap<String, String> = order
        .iter()
        .map(|(cp, version)| (cp.clone(), version.clone()))
        .collect();
    // Request-atom order: the walk appends arguments in order (popped
    // reversed), so every root is in the graph before any group resolves.
    let mut root_order = Vec::new();
    for atom in &req.atoms {
        let Ok(dep) = portage_solver::Dep::parse(atom) else {
            continue;
        };
        if dep.blocker.is_some() {
            continue;
        }
        let cp = format!("{}", dep.cpn);
        if !root_order.contains(&cp) {
            root_order.push(cp);
        }
    }
    let mut member_list: Vec<&(String, String)> = order.iter().collect();
    member_list.sort();
    // One engine-view per member, shared by the walk simulation and the
    // group analysis so both see the same classes and USE.
    let mut views: HashMap<String, ([Vec<portage_solver::DepEntry>; 5], HashSet<String>)> =
        HashMap::new();
    for (cp, version) in member_list.clone() {
        if let Some(view) = or_member_view(lazy, kept, installed, cp, version, current) {
            views.insert(format!("{cp}-{version}"), view);
        }
    }
    let walk = simulate_walk_order(order, parents, &root_order, &views);
    let mut groups = OrChoiceOverrides::new();
    for (cp, version) in member_list {
        let Some((classes, member_use)) = views.get(&format!("{cp}-{version}")) else {
            continue;
        };
        let member_cpv = format!("{cp}-{version}");
        for (class, entries) in classes.iter().enumerate() {
            let mut found = Vec::new();
            let mut next_index = 0;
            visit_or_groups(entries, member_use, true, &mut next_index, &mut found);
            for (index, children, active) in found {
                if !active || children.is_empty() {
                    continue;
                }
                if or_subtree_has_blocker(&children) {
                    continue;
                }
                let keys: Vec<String> = children.iter().map(or_branch_key).collect();
                let mut fingerprint = keys.clone();
                fingerprint.sort();
                let standings: Vec<OrBranchStanding> = children
                    .iter()
                    .map(|branch| {
                        or_branch_standing(
                            lazy,
                            installed,
                            branch,
                            cp,
                            &member_cpv,
                            class,
                            index,
                            &walk,
                            member_use,
                            &plan_ver,
                            &taken,
                            root_cps,
                        )
                    })
                    .collect();
                let desired = standings.iter().position(|standing| standing.qualifies);
                let mut ordered = Vec::new();
                if let Some(first) = desired {
                    ordered.push(keys[first].clone());
                }
                for (pos, key) in keys.iter().enumerate() {
                    if Some(pos) == desired {
                        continue;
                    }
                    // An installed-satisfying branch the faithful pick does
                    // not need: the engine would take it over any order, so
                    // it leaves the facts (like the G3 self-cycle drop; the
                    // branch stays merged when another parent needs it).
                    // Only when a desired pick exists: without one the
                    // engine and Portage already agree on the installed
                    // branch (the xapp/zlib shape), and dropping it would
                    // force the untaken alternative instead.
                    if desired.is_some() && standings[pos].installed_blocking {
                        pg_trace(
                            &mut std::io::stderr(),
                            format_args!("pg-or-drop {cp}-{version} [{class}:{index}] {key}"),
                        );
                        continue;
                    }
                    ordered.push(key.clone());
                }
                if ordered.len() != children.len() || ordered.iter().ne(keys.iter()) {
                    pg_trace(
                        &mut std::io::stderr(),
                        format_args!(
                            "pg-or-group {cp}-{version} [{class}:{index}] -> {}",
                            ordered.join(" | ")
                        ),
                    );
                }
                groups.groups.insert(
                    OrGroupKey {
                        cpv: format!("{cp}-{version}"),
                        class,
                        index,
                    },
                    OrGroupOrder {
                        fingerprint,
                        order: ordered,
                    },
                );
            }
        }
    }
    groups
}
