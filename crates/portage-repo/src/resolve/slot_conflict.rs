//! Slot conflicts: records, merging and rendering.

use crate::*;
use portage_dep::{UseDep, UseDepOp};
use portage_profile::Config;
use std::ops::ControlFlow;

/// A genuine slot conflict: two different atoms landing on the same
/// category/package/slot whose independently-resolved best versions are
/// incompatible. Purely informational ("report, don't enforce"): unlike
/// Portage's fatal depgraph error, portuale reports it and keeps the
/// first-resolved version. Different slots coexisting is not a conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotConflict {
    pub category: String,
    pub package: String,
    pub slot: String,
    /// The version already resolved (and recursed into), by whichever atom
    /// reached this slot first.
    pub resolved_version: String,
    /// The atom text that does NOT accept `resolved_version`.
    pub conflicting_atom: String,
    /// Every distinct version pulled into the graph (>= 2) with its parents;
    /// `instances[0]` is always `resolved_version`.
    pub instances: Vec<SlotConflictInstance>,
}

/// One version of a slot-conflicted `category/package:slot`, plus its pullers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotConflictInstance {
    pub version: String,
    pub sub_slot: String,
    pub repo_name: String,
    /// The `USE="…"` pairs for this instance's header line (empty renders
    /// `USE=""`); vdb-based for an installed instance.
    pub use_display: Vec<(String, String)>,
    pub parents: Vec<SlotConflictParent>,
    /// Portage's installed nomerge node: kept by a residual consumer pin,
    /// rendered `(… installed in '<root>')`. Always false for merge-vs-merge.
    pub installed: bool,
}

/// One parent that pulled a `SlotConflictInstance` into the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotConflictParent {
    /// `cat/pkg-ver:slot/sub_slot::repo`, or empty for a top-level atom.
    pub parent_cpv: String,
    pub atom: String,
    /// The parent's own resolved `USE="…"` for its `required by` line; empty
    /// for a top-level `(Argument)` parent, vdb-based for an installed one.
    pub use_display: Vec<(String, String)>,
    /// An installed parent whose recorded atom the merge breaks.
    pub installed: bool,
}

/// `(sub_slot, repo_name, slot)` for `cat/pkg`'s `version`: the highest-priority
/// candidate with that version; all-empty when versionless.
pub(crate) fn slot_conflict_meta(
    gate: CategoryGate<'_>,
    category: &str,
    package: &str,
    version: &str,
) -> (String, String, String) {
    match gate.repo_candidates(category, package).ok().and_then(|cs| {
        cs.iter()
            .filter(|c| c.version == version)
            .max_by_key(|c| c.repo_priority)
            .cloned()
    }) {
        Some(c) => (c.sub_slot, c.repo_name, c.slot),
        None => (String::new(), String::new(), String::new()),
    }
}

/// `(sub_slot, repo_name, slot)` of a merge-bound `version` of `cat/pkg`: the
/// graph entry's own values when `entries` holds one, else (and for each value
/// the entry leaves empty) the ebuild's ([`slot_conflict_meta`]). A version
/// that only a binary provides has no ebuild, so only its entry knows its
/// sub-slot.
pub(crate) fn merge_instance_meta(
    entries: &[GraphEntry],
    gate: CategoryGate<'_>,
    category: &str,
    package: &str,
    version: &str,
) -> (String, String, String) {
    let (tree_sub, tree_repo, tree_slot) = slot_conflict_meta(gate, category, package, version);
    let Some(e) = entries.iter().find(|e| {
        e.category == category
            && e.package == package
            && merge_bound_version(&e.outcome).is_some_and(|v| v == version)
    }) else {
        return (tree_sub, tree_repo, tree_slot);
    };
    // A binary without `REPO` reads `__unknown__`; the tree knows better.
    let pick = |own: &Option<String>, tree: String| {
        own.clone()
            .filter(|v| !v.is_empty() && v != "__unknown__")
            .unwrap_or(tree)
    };
    (
        pick(&e.sub_slot, tree_sub),
        pick(&e.repo_name, tree_repo),
        pick(&e.slot, tree_slot),
    )
}

/// The sub-slot of the merge-bound `entry`: its own when recorded, else the
/// ebuild's for that version.
pub(crate) fn entry_sub_slot(
    entry: &GraphEntry,
    gate: CategoryGate<'_>,
    category: &str,
    package: &str,
    version: &str,
) -> String {
    entry
        .sub_slot
        .clone()
        .filter(|sub| !sub.is_empty())
        .unwrap_or_else(|| slot_conflict_meta(gate, category, package, version).0)
}

/// A merge-bound parent's merge-row kind: the settled entry's own source
/// for the puller `(category, package, version)` tuple, `Ebuild` when no
/// settled entry answers (a top-level `(Argument)` parent, or a parent the
/// finish passes dropped). Single-root match: the tuples carry no
/// resolving root, and no corpus or fixture shape settles one
/// `(category, package, version)` in both roots (see the code note).
// Portage: resolver/slot_collision.py, _prepare_conflict_msg_and_check_for_specificity
pub fn parent_source_for(entries: &[GraphEntry], pc: &str, pp: &str, pv: &str) -> CandidateSource {
    if pc.is_empty() {
        return CandidateSource::Ebuild;
    }
    entries
        .iter()
        .find(|e| {
            e.category == pc
                && e.package == pp
                && merge_bound_version(&e.outcome).is_some_and(|v| v == pv)
        })
        .map(|e| e.source)
        .unwrap_or(CandidateSource::Ebuild)
}

/// Which conflict party is installed rather than merge-bound: `Existing` is
/// instance A (already in the graph), `Current` instance B.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstalledSide {
    Existing,
    Current,
}

/// Where the USE of a conflict's parents is read.
#[derive(Clone, Copy)]
pub(crate) struct ParentUse<'a> {
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
}

impl ParentUse<'_> {
    /// The USE deps of `atom`, with `flag?` and `flag=` read with the USE of
    /// the parent that asks for it.
    pub(crate) fn use_deps(&self, parent: (&str, &str, &str), atom: &str) -> Vec<UseDep> {
        let deps = parse_dep_atom(atom, "slot_conflict")
            .and_then(|a| a.use_deps)
            .unwrap_or_default();
        let fixed = |d: &UseDep| matches!(d.op, UseDepOp::Enabled | UseDepOp::Disabled);
        let (category, package, version) = parent;
        if category.is_empty() || deps.iter().all(fixed) {
            return deps;
        }
        let merged = self.entries.iter().any(|e| {
            e.category == category
                && e.package == package
                && merge_bound_version(&e.outcome).is_some_and(|v| v == version)
        });
        let kept = !merged
            && installed_refs(self.root, category, package)
                .iter()
                .any(|r| r.version == version);
        let (_, enabled) = if kept {
            installed_pkg_iuse_and_use(self.root, category, package, version)
        } else {
            slot_conflict_flag_sets(self.gate, self.config, category, package, version)
        };
        portage_dep::evaluate_use_dep_conditionals(&deps, &enabled)
    }
}

/// Arguments of [`build_slot_conflict`].
pub(crate) struct BuildSlotConflictArgs<'a> {
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) slot: &'a str,
    pub(crate) existing_version: &'a str,
    pub(crate) current_atom: &'a str,
    pub(crate) current_version: &'a str,
    pub(crate) slot_pullers: &'a SlotPullers,
    pub(crate) installed_side: Option<InstalledSide>,
    pub(crate) gate: CategoryGate<'a>,
    /// The graph so far: a merge-bound instance's slot data comes from its entry.
    pub(crate) entries: &'a [GraphEntry],
    /// The candidate behind `current_version` when it is not in `entries` yet.
    pub(crate) current: Option<&'a Candidate>,
}

/// Assembles a `SlotConflict`: instance A is `existing_version` (already in the
/// graph), instance B is `current_version`. Each puller files under whichever
/// instance its atom fully satisfies (version+slot+USE; under A when both).
/// `installed_side` names an installed-nomerge party, whose metadata comes
/// from the vdb instead of the repo; `None` for merge-vs-merge.
// Portage: depgraph.py, slot_collision_handler
pub(crate) fn build_slot_conflict(args: BuildSlotConflictArgs<'_>) -> SlotConflict {
    let BuildSlotConflictArgs {
        config,
        root,
        category,
        package,
        slot,
        existing_version,
        current_atom,
        current_version,
        slot_pullers,
        installed_side,
        gate,
        entries,
        current,
    } = args;
    let a_installed = installed_side == Some(InstalledSide::Existing);
    let b_installed = installed_side == Some(InstalledSide::Current);
    // An installed instance's vdb `(sub_slot, repo)` may differ from the tree's.
    let vdb_meta = |version: &str| -> (String, String) {
        installed_refs(root, category, package)
            .into_iter()
            .find(|r| r.version == version)
            .map(|r| (r.sub_slot, r.repo))
            .unwrap_or_default()
    };
    let (a_sub, a_repo) = if a_installed {
        vdb_meta(existing_version)
    } else {
        let (s, r, _) = merge_instance_meta(entries, gate, category, package, existing_version);
        (s, r)
    };
    let (b_sub, b_repo) = if b_installed {
        vdb_meta(current_version)
    } else {
        let (s, r, _) = merge_instance_meta(entries, gate, category, package, current_version);
        // A candidate not graphed yet fills what the tree does not know.
        match current.filter(|c| c.version == current_version) {
            Some(c) if s.is_empty() => {
                let known = |v: &str| !v.is_empty() && v != "__unknown__";
                let repo = if known(&r) || !known(&c.repo_name) {
                    r
                } else {
                    c.repo_name.clone()
                };
                (c.sub_slot.clone(), repo)
            }
            _ => (s, r),
        }
    };
    // Match strings carry the sub-slot, or built slot-operator pullers vanish.
    let with_sub = |v: &str, sub: &str| {
        if sub.is_empty() {
            // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
            format!("{category}/{package}-{v}:{slot}")
        } else {
            // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
            format!("{category}/{package}-{v}:{slot}/{sub}")
        }
    };
    let a_match = with_sub(existing_version, &a_sub);
    let b_match = with_sub(current_version, &b_sub);
    // A puller files under the instance its atom *fully* satisfies.
    let (a_iuse, a_use) = if a_installed {
        installed_pkg_iuse_and_use(root, category, package, existing_version)
    } else {
        slot_conflict_flag_sets(gate, config, category, package, existing_version)
    };
    let (b_iuse, b_use) = if b_installed {
        installed_pkg_iuse_and_use(root, category, package, current_version)
    } else {
        slot_conflict_flag_sets(gate, config, category, package, current_version)
    };
    let mut parents_a: Vec<SlotConflictParent> = Vec::new();
    let mut parents_b: Vec<SlotConflictParent> = Vec::new();
    let parent_use = ParentUse {
        gate,
        config,
        root,
        entries,
    };
    if let Some(pullers) = slot_pullers.get(&(category.to_string(), package.to_string())) {
        for (pc, pp, pv, atom) in pullers {
            let use_deps = parent_use.use_deps((pc, pp, pv), atom);
            let use_ok = |iuse: &HashSet<String>, use_: &HashSet<String>| {
                portage_dep::use_deps_satisfied(&use_deps, iuse, use_)
            };
            let hits_a = portage_dep::match_from_list(atom, &[a_match.as_str()])
                .is_some_and(|m| !m.is_empty())
                && use_ok(&a_iuse, &a_use);
            let hits_b = portage_dep::match_from_list(atom, &[b_match.as_str()])
                .is_some_and(|m| !m.is_empty())
                && use_ok(&b_iuse, &b_use);
            let entry = SlotConflictParent {
                parent_cpv: slot_conflict_puller_cpv(gate, pc, pp, pv),
                atom: atom.clone(),
                use_display: if pc.is_empty() {
                    Vec::new()
                } else {
                    pkg_use_display_for(gate, config, pc, pp, pv)
                },
                installed: false,
            };
            if hits_a {
                if !parents_a.contains(&entry) {
                    parents_a.push(entry);
                }
            } else if hits_b && !parents_b.contains(&entry) {
                parents_b.push(entry);
            }
        }
    }
    SlotConflict {
        category: category.to_string(),
        package: package.to_string(),
        slot: slot.to_string(),
        resolved_version: existing_version.to_string(),
        conflicting_atom: current_atom.to_string(),
        instances: vec![
            SlotConflictInstance {
                version: existing_version.to_string(),
                sub_slot: a_sub,
                repo_name: a_repo,
                use_display: if a_installed {
                    installed_use_display_for(root, config, category, package, existing_version)
                } else {
                    pkg_use_display_for(gate, config, category, package, existing_version)
                },
                parents: parents_a,
                installed: a_installed,
            },
            SlotConflictInstance {
                version: current_version.to_string(),
                sub_slot: b_sub,
                repo_name: b_repo,
                use_display: if b_installed {
                    installed_use_display_for(root, config, category, package, current_version)
                } else {
                    pkg_use_display_for(gate, config, category, package, current_version)
                },
                parents: parents_b,
                installed: b_installed,
            },
        ],
    }
}

/// `` `cat/pkg-ver:slot/sub_slot::repo` `` for a conflicting parent; empty for
/// a top-level parent. Shared by both conflict report builders.
pub(crate) fn slot_conflict_puller_cpv(
    gate: CategoryGate<'_>,
    pc: &str,
    pp: &str,
    pv: &str,
) -> String {
    if pc.is_empty() {
        return String::new();
    }
    let (psub, prepo, pslot) = slot_conflict_meta(gate, pc, pp, pv);
    // match-str-ok: slot_conflict_meta/installed ref fields, not a Candidate
    format!("{pc}/{pp}-{pv}:{pslot}/{psub}::{prepo}")
}

/// Adds each installed consumer's `||` arm the merge satisfies as a parent of the
/// merge-bound instance it matches.
// Portage: depgraph.py, _add_parent_atom
pub(crate) fn add_merge_parents(
    conflicts: &mut [SlotConflict],
    rows: &[RevDepPin],
    root: &Path,
    config: &portage_profile::Config,
    gate: CategoryGate<'_>,
) {
    for sc in conflicts.iter_mut() {
        for row in rows
            .iter()
            .filter(|r| r.cp.0 == sc.category && r.cp.1 == sc.package)
        {
            let (cc, cp, cv) = &row.consumer;
            for inst in sc.instances.iter_mut().filter(|i| !i.installed) {
                let sub = if inst.sub_slot.is_empty() {
                    slot_conflict_meta(gate, &sc.category, &sc.package, &inst.version).0
                } else {
                    inst.sub_slot.clone()
                };
                let inst_str = format!(
                    // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                    "{}/{}-{}:{}/{sub}",
                    sc.category, sc.package, inst.version, sc.slot
                );
                if portage_dep::match_from_list(&row.atom, &[inst_str.as_str()])
                    .is_none_or(|m| m.is_empty())
                {
                    continue;
                }
                let Some(r) = installed_refs(root, cc, cp)
                    .into_iter()
                    .find(|r| &r.version == cv)
                else {
                    continue;
                };
                let parent = SlotConflictParent {
                    // match-str-ok: installed ref fields, not a Candidate
                    parent_cpv: format!("{cc}/{cp}-{cv}:{}/{}::{}", r.slot, r.sub_slot, r.repo),
                    atom: row.atom.clone(),
                    use_display: installed_use_display_for(root, config, cc, cp, cv),
                    installed: true,
                };
                if !inst.parents.contains(&parent) {
                    inst.parents.push(parent);
                }
            }
        }
    }
}

/// Records a fresh `SlotConflict`, replacing the existing record for the same
/// `(category, package, slot, existing, current)` triple.
pub(crate) fn record_slot_conflict(slot_conflicts: &mut Vec<SlotConflict>, sc: SlotConflict) {
    if let Some(prev) = slot_conflicts.iter_mut().find(|p| {
        p.category == sc.category
            && p.package == sc.package
            && p.slot == sc.slot
            && p.resolved_version == sc.resolved_version
            && p.instances.get(1).map(|i| &i.version) == sc.instances.get(1).map(|i| &i.version)
    }) {
        *prev = sc;
    } else {
        slot_conflicts.push(sc);
    }
}

/// Arguments of [`merge_same_slot_conflicts`].
pub(crate) struct MergeSameSlotConflictsArgs<'a> {
    pub(crate) conflicts: &'a [SlotConflict],
    pub(crate) pullers: &'a SlotPullers,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) refile_singletons: bool,
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) entries: &'a [GraphEntry],
}

/// Merges records sharing one `(category, package, slot)` into a single joint
/// record before the direct solve, so the solver sees the whole contention at
/// once. Parents re-file from the live pullers under *every* instance the atom
/// fully satisfies. Singleton groups pass through untouched (unless
/// `refile_singletons`); a merged record inherits the first record's display
/// fields.
// Portage: depgraph.py, slot_collision_handler (per-slot handler)
pub(crate) fn merge_same_slot_conflicts(args: MergeSameSlotConflictsArgs<'_>) -> Vec<SlotConflict> {
    let MergeSameSlotConflictsArgs {
        conflicts,
        pullers,
        config,
        root,
        refile_singletons,
        gate,
        entries,
    } = args;
    let parent_use = ParentUse {
        gate,
        config,
        root,
        entries,
    };
    let mut order: Vec<(String, String, String)> = Vec::new();
    let mut groups: HashMap<(String, String, String), Vec<usize>> = HashMap::new();
    for (idx, c) in conflicts.iter().enumerate() {
        let key = (c.category.clone(), c.package.clone(), c.slot.clone());
        groups
            .entry(key.clone())
            .or_insert_with(|| {
                order.push(key.clone());
                Vec::new()
            })
            .push(idx);
    }
    let mut merged = Vec::with_capacity(conflicts.len());
    for key in order {
        let idxs = &groups[&key];
        if idxs.len() == 1 && !refile_singletons {
            // The common backtracking-on case keeps the mid-pass record
            // (and its first-hit filing, unlike the refile below, which
            // files under every satisfied instance).
            merged.push(conflicts[idxs[0]].clone());
            continue;
        }
        // Ordered instance union by (version, installed); the first
        // record's display payload wins per instance.
        let mut instances: Vec<SlotConflictInstance> = Vec::new();
        for &idx in idxs {
            for inst in &conflicts[idx].instances {
                if !instances
                    .iter()
                    .any(|e| e.version == inst.version && e.installed == inst.installed)
                {
                    instances.push(inst.clone());
                }
            }
        }
        let (category, package, slot) = (key.0.as_str(), key.1.as_str(), key.2.as_str());
        let mut parents_per_inst: Vec<Vec<SlotConflictParent>> = vec![Vec::new(); instances.len()];
        if let Some(cp_pullers) = pullers.get(&(key.0.clone(), key.1.clone())) {
            for (pc, pp, pv, atom) in cp_pullers {
                let use_deps = parent_use.use_deps((pc, pp, pv), atom);
                for (ii, inst) in instances.iter().enumerate() {
                    // Same probe as `direct_solve_atom_matches` (tree slot/sub-slot,
                    // USE against resolved flags); installed instances use vdb.
                    let sub = if inst.installed {
                        inst.sub_slot.clone()
                    } else {
                        slot_conflict_meta(gate, category, package, &inst.version).0
                    };
                    let match_str = if sub.is_empty() {
                        // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                        format!("{category}/{package}-{}:{slot}", inst.version)
                    } else {
                        // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                        format!("{category}/{package}-{}:{slot}/{sub}", inst.version)
                    };
                    let (iuse, use_) = if inst.installed {
                        installed_pkg_iuse_and_use(root, category, package, &inst.version)
                    } else {
                        slot_conflict_flag_sets(gate, config, category, package, &inst.version)
                    };
                    // A puller files under the instance its atom *fully* satisfies.
                    if !portage_dep::use_deps_satisfied(&use_deps, &iuse, &use_) {
                        continue;
                    }
                    if portage_dep::match_from_list(atom, &[match_str.as_str()])
                        .is_some_and(|m| !m.is_empty())
                    {
                        let entry = SlotConflictParent {
                            parent_cpv: slot_conflict_puller_cpv(gate, pc, pp, pv),
                            atom: atom.clone(),
                            use_display: if pc.is_empty() {
                                Vec::new()
                            } else {
                                pkg_use_display_for(gate, config, pc, pp, pv)
                            },
                            installed: false,
                        };
                        if !parents_per_inst[ii].contains(&entry) {
                            parents_per_inst[ii].push(entry);
                        }
                    }
                }
            }
        }
        for (ii, inst) in instances.iter_mut().enumerate() {
            inst.parents = std::mem::take(&mut parents_per_inst[ii]);
        }
        merged.push(SlotConflict {
            category: key.0.clone(),
            package: key.1.clone(),
            slot: key.2.clone(),
            resolved_version: conflicts[idxs[0]].resolved_version.clone(),
            conflicting_atom: conflicts[idxs[0]].conflicting_atom.clone(),
            instances,
        });
    }
    merged
}

/// Arguments of [`synthesize_surviving_conflict_entries`].
pub(crate) struct SynthesizeSurvivingConflictEntriesArgs<'a> {
    pub(crate) entries: &'a mut Vec<GraphEntry>,
    pub(crate) conflicts: &'a mut [SlotConflict],
    pub(crate) required_by_map: &'a HashMap<(String, String), HashSet<(String, String)>>,
    pub(crate) root: &'a Path,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: CategoryGate<'a>,
}

/// Graphs the shadowed second instances of *surviving* slot conflicts beside
/// their records, so every conflicting instance gets a merge row like
/// Portage's. Runs after the direct solve over its survivors only, so solved
/// cells are untouched. A synthesized entry is display-complete but walk-light:
/// slot/sub-slot/repo/USE from the tree reads, `required_by` from the sibling
/// union, scheduler edges through the USE-narrowed match. Its own deps,
/// blockers and row decorations are deliberately not carried over. The installed
/// package itself is an instance too, but gets no row: nothing merges it.
pub(crate) fn synthesize_surviving_conflict_entries(
    args: SynthesizeSurvivingConflictEntriesArgs<'_>,
) {
    let SynthesizeSurvivingConflictEntriesArgs {
        entries,
        conflicts,
        required_by_map,
        root,
        config,
        gate,
    } = args;
    for sc in conflicts {
        let mut instances = std::mem::take(&mut sc.instances);
        for inst in instances.iter_mut().filter(|inst| !inst.installed) {
            let already = entries.iter().any(|e| {
                e.category == sc.category
                    && e.package == sc.package
                    && merge_bound_version(&e.outcome).is_some_and(|v| v == &inst.version)
            });
            if already {
                continue;
            }
            let owners: Vec<(String, String)> = required_by_map
                .get(&(sc.category.clone(), sc.package.clone()))
                .map(|set| {
                    let mut owners: Vec<(String, String)> = set.iter().cloned().collect();
                    owners.sort();
                    owners
                })
                .unwrap_or_default();
            let version = inst.version.clone();
            let outcome = match installed_in_slot(root, sc) {
                None => PretendOutcome::New { version },
                Some(from) => match vercmp_ordering(&from, &version) {
                    std::cmp::Ordering::Less => PretendOutcome::Upgrade { from, to: version },
                    std::cmp::Ordering::Greater => PretendOutcome::Downgrade { from, to: version },
                    std::cmp::Ordering::Equal => {
                        let changed =
                            merge_use_changed_vs_installed(MergeUseChangedVsInstalledArgs {
                                root,
                                config,
                                category: &sc.category,
                                package: &sc.package,
                                version: &version,
                                installed_version: &from,
                                gate,
                            });
                        if changed == Some(false) {
                            // The conflict is with the installed package itself.
                            inst.installed = true;
                            continue;
                        }
                        GraphEntry::installed_rebuild(
                            sc.category.clone(),
                            sc.package.clone(),
                            version,
                            sc.slot.clone(),
                        )
                        .outcome
                    }
                },
            };
            let mut entry = GraphEntry {
                new_slot: matches!(outcome, PretendOutcome::New { .. })
                    && !installed_candidates(root, &sc.category, &sc.package).is_empty(),
                outcome,
                // The instance's repo, so the row renders
                // `dev-libs/r592ds-1::testrepo`. Slot and sub-slot stay absent:
                // these rows render without a slot.
                repo_name: Some(inst.repo_name.clone()),
                required_by: owners,
                ..crate::merge_order::synthetic_installed_entry(
                    sc.category.clone(),
                    sc.package.clone(),
                    String::new(),
                    Vec::new(),
                )
            };
            refresh_entry_use_display(
                gate,
                std::slice::from_mut(&mut entry),
                root,
                &(sc.category.clone(), sc.package.clone()),
                config,
            );
            // File beside its siblings: conflicting instances print adjacently,
            // and discovery order settles scheduler ties.
            let at = entries
                .iter()
                .rposition(|e| {
                    e.category == sc.category
                        && e.package == sc.package
                        && merge_bound_version(&e.outcome).is_some()
                })
                .map(|i| i + 1)
                .unwrap_or(entries.len());
            entries.insert(at, entry);
        }
        sc.instances = instances;
    }
}

/// The version of the conflict's package installed in its slot.
fn installed_in_slot(root: &Path, conflict: &SlotConflict) -> Option<String> {
    installed_candidates(root, &conflict.category, &conflict.package)
        .into_iter()
        .find(|(_, slot, _)| *slot == conflict.slot)
        .map(|(version, ..)| version)
}

/// Arguments of [`build_residual_slot_conflicts`].
pub(crate) struct BuildResidualSlotConflictsArgs<'a> {
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) slot_pullers: &'a SlotPullers,
    pub(crate) dropped: &'a [RevDepPin],
    pub(crate) gate: CategoryGate<'a>,
}

/// Residual installed-instance slot conflicts for dropped reverse-dep pins:
/// for every dropped pin whose consumer still names an installed version the
/// final merge-bound version fails, one record pairing the merge instance
/// (parents: this pass's hard pullers) against the installed instance
/// (parents: hard pullers matching it, plus every dropped consumer pin for
/// it). A pin the final version satisfies after all, one matching no
/// installed version, or one in a different slot than the merge yields no
/// record. One record per `(package, merge version, installed version)`.
/// Sorted for determinism.
// Portage: depgraph.py, _complete_graph (end-of-walk unsatisfied-dep loop)
pub(crate) fn build_residual_slot_conflicts(
    args: BuildResidualSlotConflictsArgs<'_>,
) -> Vec<SlotConflict> {
    let BuildResidualSlotConflictsArgs {
        config,
        root,
        entries,
        slot_pullers,
        dropped,
        gate,
    } = args;
    let mut grouped: HashMap<(String, String, String, String, String), SlotConflict> =
        HashMap::new();
    let mut order: Vec<(String, String, String, String, String)> = Vec::new();
    // `dropped` accumulates across passes: skip pins whose consumer is
    // merge-bound in the final graph.
    let replaced: HashSet<(&str, &str)> = entries
        .iter()
        .filter(|e| merge_bound_cpv(e).is_some())
        .map(|e| (e.category.as_str(), e.package.as_str()))
        .collect();
    // Sorted, so a pin collected in a later pass cannot reorder the parents.
    let mut dropped: Vec<&RevDepPin> = dropped
        .iter()
        .filter(|p| !replaced.contains(&(p.consumer.0.as_str(), p.consumer.1.as_str())))
        .collect();
    dropped.sort();
    'pin: for pin in dropped.iter().copied() {
        if residual_conflict_for_pin(ResidualConflictForPinArgs {
            pin,
            entries,
            config,
            root,
            grouped: &mut grouped,
            slot_pullers,
            order: &mut order,
            gate,
        })
        .is_break()
        {
            continue 'pin;
        }
    }
    // Fold every dropped consumer pin into the installed instance's parents.
    for pin in dropped.iter().copied() {
        for key in order.iter() {
            if key.0 != pin.cp.0 || key.1 != pin.cp.1 {
                continue;
            }
            let Some(record) = grouped.get_mut(key) else {
                continue;
            };
            let Some(inst) = record.instances.iter().find(|i| i.installed) else {
                continue;
            };
            let inst_str = format!(
                // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                "{}/{}-{}:{}/{}",
                record.category, record.package, inst.version, record.slot, inst.sub_slot
            );
            if portage_dep::match_from_list(&pin.atom, &[inst_str.as_str()])
                .is_none_or(|m| m.is_empty())
            {
                continue;
            }
            let (cc, cp2, cv) = &pin.consumer;
            let consumer_ref = installed_refs(root, cc, cp2)
                .into_iter()
                .find(|r| &r.version == cv);
            let (cslot, csub, crepo) = match &consumer_ref {
                Some(r) => (r.slot.clone(), r.sub_slot.clone(), r.repo.clone()),
                None => ("0".to_string(), "0".to_string(), "__unknown__".to_string()),
            };
            // The consumer's built `:S/SS=` atoms are parents of the instance
            // too, verbatim. A pin stripped from a built atom renders only
            // the built form: Portage never sees the stripped text. Any other
            // pin renders with its `[use]`, which may be half of the reason.
            let built: Vec<&String> = pin
                .built_render
                .iter()
                .filter(|built| {
                    portage_dep::match_from_list(built, &[inst_str.as_str()])
                        .is_some_and(|m| !m.is_empty())
                })
                .collect();
            let stripped_from_built = !built.is_empty() && pin_from_built_atom(pin);
            let consumer_use = read_vdb_flag_set(root, cc, cp2, cv, "USE");
            let whole_atom = portage_dep::evaluate_atom_conditionals(&pin.raw_atom, &consumer_use)
                .unwrap_or_else(|| pin.raw_atom.clone());
            let atoms = (!stripped_from_built)
                .then_some(&whole_atom)
                .into_iter()
                .chain(built);
            for atom in atoms {
                let entry = SlotConflictParent {
                    // match-str-ok: slot_conflict_meta/installed ref fields, not a Candidate
                    parent_cpv: format!("{cc}/{cp2}-{cv}:{cslot}/{csub}::{crepo}"),
                    atom: atom.clone(),
                    use_display: installed_use_display_for(root, config, cc, cp2, cv),
                    installed: true,
                };
                if let Some(inst) = record.instances.iter_mut().find(|i| i.installed)
                    && !inst.parents.contains(&entry)
                {
                    inst.parents.push(entry);
                }
            }
        }
    }
    order.sort();
    order
        .into_iter()
        .filter_map(|k| grouped.remove(&k))
        .collect()
}

/// The values [`residual_conflict_for_pin`] reads from its caller.
pub(crate) struct ResidualConflictForPinArgs<'a> {
    pub(crate) pin: &'a RevDepPin,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
    pub(crate) grouped: &'a mut HashMap<(String, String, String, String, String), SlotConflict>,
    pub(crate) slot_pullers: &'a SlotPullers,
    pub(crate) order: &'a mut Vec<(String, String, String, String, String)>,
    pub(crate) gate: CategoryGate<'a>,
}

/// Record the residual installed-instance slot conflict one dropped reverse-dependency pin leaves.
pub(crate) fn residual_conflict_for_pin(args: ResidualConflictForPinArgs<'_>) -> ControlFlow<()> {
    let ResidualConflictForPinArgs {
        pin,
        entries,
        config,
        root,
        grouped,
        slot_pullers,
        order,
        gate,
    } = args;
    let ResidualPinMergeInstanceOut {
        category,
        package,
        merge_ver,
        slot,
        merge_sub,
        merge_repo,
    } = match residual_pin_merge_instance(pin, entries) {
        ControlFlow::Continue(out) => out,
        ControlFlow::Break(()) => return ControlFlow::Break(()),
    };
    // A `[use]`-carrying pin version-matches by construction, so the holds
    // check must also evaluate its use-deps against the merge's decided
    // USE (uncomputable USE falls back to the version-only check).
    // match-str-ok: slot_conflict_meta/installed ref fields, not a Candidate
    let merge_str = format!("{category}/{package}-{merge_ver}:{slot}/{merge_sub}::{merge_repo}");
    let use_still_broken = parse_dep_atom(&pin.atom, "slot_conflict")
        .and_then(|parsed| parsed.use_deps)
        .filter(|deps| !deps.is_empty())
        .is_some_and(|deps| {
            merge_use_state(gate, config, &category, &package, &merge_ver).is_some_and(
                |(merge_use, merge_iuse)| {
                    let parent_use = read_vdb_flag_set(
                        root,
                        &pin.consumer.0,
                        &pin.consumer.1,
                        &pin.consumer.2,
                        "USE",
                    );
                    portage_dep::use_deps_violated(&deps, &parent_use, &merge_use, &merge_iuse)
                },
            )
        });
    if !use_still_broken
        && portage_dep::match_from_list(&pin.atom, &[merge_str.as_str()])
            .is_some_and(|m| !m.is_empty())
    {
        return ControlFlow::Break(());
    }
    // The installed version the pin preserves: the highest installed one it
    // matches. None (already broken before this run) means no instance.
    let refs = installed_refs(root, &category, &package);
    let mut inst: Option<&InstalledRef> = None;
    for r in &refs {
        let s = format!(
            // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
            "{category}/{package}-{}:{}/{}",
            r.version, r.slot, r.sub_slot
        );
        if portage_dep::match_from_list(&pin.atom, &[s.as_str()]).is_some_and(|m| !m.is_empty())
            && inst.is_none_or(|best: &InstalledRef| {
                vercmp_ordering(&r.version, &best.version) == std::cmp::Ordering::Greater
            })
        {
            inst = Some(r);
        }
    }
    let Some(inst) = inst else {
        return ControlFlow::Break(());
    };
    // Different slots coexist -- the merge breaks nothing.
    if inst.slot != slot {
        return ControlFlow::Break(());
    }
    let key = (
        category.clone(),
        package.clone(),
        slot.clone(),
        merge_ver.clone(),
        inst.version.clone(),
    );
    if grouped.contains_key(&key) {
        return ControlFlow::Break(());
    }
    // Merge parents: hard pullers matching the merged version. Installed
    // parents: hard pullers matching the installed version, plus the
    // dropped consumer pins below.
    let (m_sub, _m_repo, _) = slot_conflict_meta(gate, &category, &package, &merge_ver);
    // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
    let merge_match = format!("{category}/{package}-{merge_ver}:{slot}/{m_sub}");
    let inst_match = format!(
        // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
        "{category}/{package}-{}:{}/{}",
        inst.version, inst.slot, inst.sub_slot
    );
    let (m_iuse, m_use) = slot_conflict_flag_sets(gate, config, &category, &package, &merge_ver);
    let (i_iuse, i_use) = installed_pkg_iuse_and_use(root, &category, &package, &inst.version);
    let parent_use = ParentUse {
        gate,
        config,
        root,
        entries,
    };
    let mut merge_parents: Vec<SlotConflictParent> = Vec::new();
    let mut inst_parents: Vec<SlotConflictParent> = Vec::new();
    if let Some(pullers) = slot_pullers.get(&(category.clone(), package.clone())) {
        for (pc, pp, pv, atom) in pullers {
            let use_deps = parent_use.use_deps((pc, pp, pv), atom);
            let hits_merge = portage_dep::match_from_list(atom, &[merge_match.as_str()])
                .is_some_and(|m| !m.is_empty())
                && portage_dep::use_deps_satisfied(&use_deps, &m_iuse, &m_use);
            let hits_inst = portage_dep::match_from_list(atom, &[inst_match.as_str()])
                .is_some_and(|m| !m.is_empty())
                && portage_dep::use_deps_satisfied(&use_deps, &i_iuse, &i_use);
            let entry = SlotConflictParent {
                parent_cpv: slot_conflict_puller_cpv(gate, pc, pp, pv),
                atom: atom.clone(),
                use_display: if pc.is_empty() {
                    Vec::new()
                } else {
                    pkg_use_display_for(gate, config, pc, pp, pv)
                },
                installed: false,
            };
            if hits_merge {
                if !merge_parents.contains(&entry) {
                    merge_parents.push(entry);
                }
            } else if hits_inst && !inst_parents.contains(&entry) {
                inst_parents.push(entry);
            }
        }
    }
    let record = residual_slot_conflict_record(ResidualSlotConflictRecordArgs {
        category: &category,
        package: &package,
        slot: &slot,
        merge_ver: &merge_ver,
        pin,
        merge_sub: &merge_sub,
        merge_repo: &merge_repo,
        config,
        merge_parents,
        inst,
        root,
        inst_parents,
        gate,
    });
    order.push(key.clone());
    grouped.insert(key, record);
    ControlFlow::Continue(())
}

/// What [`residual_pin_merge_instance`] hands back to its caller.
pub(crate) struct ResidualPinMergeInstanceOut {
    pub(crate) category: String,
    pub(crate) package: String,
    pub(crate) merge_ver: String,
    pub(crate) slot: String,
    pub(crate) merge_sub: String,
    pub(crate) merge_repo: String,
}

/// Find the merge-bound instance of the pinned package; Break when the package is not merged.
pub(crate) fn residual_pin_merge_instance(
    pin: &RevDepPin,
    entries: &[GraphEntry],
) -> ControlFlow<(), ResidualPinMergeInstanceOut> {
    let (category, package) = (pin.cp.0.clone(), pin.cp.1.clone());
    let mut merge: Option<(String, String, String, String)> = None;
    for e in entries {
        if e.category != category || e.package != package {
            continue;
        }
        let version = match &e.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                Some(version.clone())
            }
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => {
                Some(to.clone())
            }
            _ => None,
        };
        if let Some(version) = version {
            merge = Some((
                version,
                e.slot.clone().unwrap_or_else(|| "0".to_string()),
                e.sub_slot.clone().unwrap_or_else(|| "0".to_string()),
                e.repo_name.clone().unwrap_or_default(),
            ));
        }
    }
    let Some((merge_ver, slot, merge_sub, merge_repo)) = merge else {
        return ControlFlow::Break(());
    };
    // The pin holds after all -- a later pass picked a compatible version.
    ControlFlow::Continue(ResidualPinMergeInstanceOut {
        category,
        package,
        merge_ver,
        slot,
        merge_sub,
        merge_repo,
    })
}

/// The values [`residual_slot_conflict_record`] reads from its caller.
pub(crate) struct ResidualSlotConflictRecordArgs<'a> {
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) slot: &'a str,
    pub(crate) merge_ver: &'a str,
    pub(crate) pin: &'a RevDepPin,
    pub(crate) merge_sub: &'a str,
    pub(crate) merge_repo: &'a str,
    pub(crate) config: &'a Config,
    pub(crate) merge_parents: Vec<SlotConflictParent>,
    pub(crate) inst: &'a InstalledRef,
    pub(crate) root: &'a Path,
    pub(crate) inst_parents: Vec<SlotConflictParent>,
    pub(crate) gate: CategoryGate<'a>,
}

/// Build the residual slot-conflict record for the installed instance and its merge-bound partner.
pub(crate) fn residual_slot_conflict_record(
    args: ResidualSlotConflictRecordArgs<'_>,
) -> SlotConflict {
    let ResidualSlotConflictRecordArgs {
        category,
        package,
        slot,
        merge_ver,
        pin,
        merge_sub,
        merge_repo,
        config,
        merge_parents,
        inst,
        root,
        inst_parents,
        gate,
    } = args;

    SlotConflict {
        category: category.to_string(),
        package: package.to_string(),
        slot: slot.to_string(),
        resolved_version: merge_ver.to_string(),
        conflicting_atom: pin.atom.clone(),
        instances: vec![
            SlotConflictInstance {
                version: merge_ver.to_string(),
                sub_slot: merge_sub.to_string(),
                repo_name: merge_repo.to_string(),
                use_display: pkg_use_display_for(gate, config, category, package, merge_ver),
                parents: merge_parents,
                installed: false,
            },
            SlotConflictInstance {
                version: inst.version.clone(),
                sub_slot: inst.sub_slot.clone(),
                repo_name: inst.repo.clone(),
                use_display: installed_use_display_for(
                    root,
                    config,
                    category,
                    package,
                    &inst.version,
                ),
                parents: inst_parents,
                installed: true,
            },
        ],
    }
}
