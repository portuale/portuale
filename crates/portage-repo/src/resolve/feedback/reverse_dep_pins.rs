//! Installed reverse dependencies an upgrade breaks: pin or drop them.

use crate::resolve::feedback::*;
use crate::resolve::{DepTree, reduced_dep_tree};

/// The atoms the merge-bound entries' walk-chosen dependencies name, leaving out the packages
/// the plan itself replaces: where the installed closure of a plan starts when no world does.
pub(crate) fn merge_bound_dep_atoms(entries: &[GraphEntry]) -> Vec<String> {
    let replaced: HashSet<(&str, &str)> = entries
        .iter()
        .filter(|e| merge_bound_cpv(e).is_some())
        .map(|e| (e.category.as_str(), e.package.as_str()))
        .collect();
    entries
        .iter()
        .filter(|e| merge_bound_cpv(e).is_some())
        .flat_map(|e| e.deps.iter())
        // A `||` arm the walk did not take is no graph edge.
        .filter(|d| d.is_followed())
        .filter(|d| !replaced.contains(&(d.category.as_str(), d.package.as_str())))
        .map(|d| d.atom.clone())
        .collect()
}

/// The installed consumers a pass's complete graph can contain: the required
/// sets' closure that does not run through a package the pass replaces, plus
/// the installed packages the pass's merge-bound entries depend on.
/// Only graph nodes pull their deps in, and a replaced installed package is
/// not one, so its installed deps are consumers only if something else
/// reaches them. A new or upgraded entry is one: its own deps name installed
/// packages (and, through them, their virtuals) the plan must not break.
// Portage: depgraph.py, _complete_graph
pub(crate) fn live_reachable_consumers(
    ctx: &ResolveCtx<'_>,
    entries: &[GraphEntry],
) -> HashSet<(String, String)> {
    let replaced: HashSet<(String, String)> = entries
        .iter()
        .filter(|e| merge_bound_cpv(e).is_some())
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    // With no complete seeds the closure starts from the merge-bound entries'
    // own dependencies only.
    let mut seeds = if ctx.slot_op_reachable.is_empty() {
        Vec::new()
    } else {
        ctx.slot_op_seeds.clone()
    };
    seeds.extend(merge_bound_dep_atoms(entries));
    seeds.sort();
    seeds.dedup();
    ctx.installed_graph
        .reachable_without(&seeds, &[], &replaced)
}

/// The installed packages the request's own atoms reach, not running through a
/// replaced package: the ones Portage's main walk gives digraph edges.
// Portage: depgraph.py, _slot_operator_check_reverse_dependencies (digraph.has_edge)
pub(crate) fn request_walk_consumers(
    ctx: &ResolveCtx<'_>,
    entries: &[GraphEntry],
) -> HashSet<(String, String)> {
    let replaced: HashSet<(String, String)> = entries
        .iter()
        .filter(|e| merge_bound_cpv(e).is_some())
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    ctx.installed_graph
        .reachable_without(ctx.atoms, &[], &replaced)
}

/// The installed-consumer pins one pass's reverse-dependency scan found.
pub(crate) struct ReverseScan {
    /// Pins the merge still satisfies: enforced on the next pass.
    pub(crate) enforced: Vec<RevDepPin>,
    /// Pins jointly unsatisfiable with the pass's hard requirements.
    pub(crate) dropped: Vec<RevDepPin>,
    /// Atoms Portage's missed-update tail records as parents of the skipped
    /// version without making them constraints: a consumer's built `:S/SS=`
    /// atom the kept instance still satisfies. Report-only, never a mask or a
    /// `slot_constraints` entry of their own.
    pub(crate) report: Vec<RevDepPin>,
    /// The enforced subset filed through the leg-(a) holder-open branch
    /// (bare demoter + tree-present requirers): applies before the seed
    /// feed, which would otherwise discard it.
    pub(crate) holder_open: Vec<RevDepPin>,
    /// Selected `||` arms the merge satisfies: parents of the merge-bound instance.
    pub(crate) merge_parents: Vec<RevDepPin>,
}

/// The pass's one reverse-dependency scan.
// Portage: depgraph.py, _complete_graph reaching _slot_operator_check_reverse_dependencies.
pub(crate) fn scan_reverse_dependencies(ctx: &ResolveCtx<'_>, pass: &PassResult) -> ReverseScan {
    let entries = target_entries(ctx, &pass.entries);
    let live_reachable = live_reachable_consumers(ctx, &entries);
    let portage_complete = ctx.portage_complete(&entries);
    let mut scan =
        scan_reverse_dependencies_inner(ctx, pass, &entries, &live_reachable, portage_complete);
    // A built package's build-time binding neither holds the provider back
    // nor files a conflict: the package keeps working without it.
    scan.enforced
        .retain(|p| !pin_is_build_time_only(ctx.root, p));
    scan.holder_open
        .retain(|p| !pin_is_build_time_only(ctx.root, p));
    scan.dropped
        .retain(|p| !pin_is_build_time_only(ctx.root, p));
    drop_abandoned_pins(ctx, &entries, &mut scan);
    // Without a search nothing chooses between two conflict packages: the
    // merge version stays and the conflict is reported, like a dropped pin.
    if ctx.backtrack_max == 0 {
        let (split, kept): (Vec<RevDepPin>, Vec<RevDepPin>) = std::mem::take(&mut scan.enforced)
            .into_iter()
            .partition(|p| {
                !p.holder_open
                    && !holds_back_a_rebuild(ctx.root, pass, p)
                    && pin_splits_the_slot(ctx, pass, p)
            });
        scan.enforced = kept;
        scan.dropped.extend(split);
    }
    scan
}

/// Drops the pins of consumers a depclean removes: they hold nothing. The closure
/// the scan reads follows every `||` arm, so it names such consumers too.
fn drop_abandoned_pins(ctx: &ResolveCtx<'_>, entries: &[GraphEntry], scan: &mut ReverseScan) {
    let mut sets = ctx.config.complete_seed_atoms.clone();
    sets.extend(ctx.config.blocker_retry_seed_atoms.iter().cloned());
    // Whether the pin rejects a version the pass merges.
    let holds = |pin: &RevDepPin| {
        entries.iter().any(|e| {
            (&e.category, &e.package) == (&pin.cp.0, &pin.cp.1)
                && merge_bound_version(&e.outcome).is_some_and(|version| {
                    let slot = e.slot.as_deref().unwrap_or("0");
                    let sub = e.sub_slot.as_deref().unwrap_or(slot);
                    let (cat, pkg) = &pin.cp;
                    // match-str-ok: merge-list entry (Option slot/sub-slot), not a Candidate
                    let new = format!("{cat}/{pkg}-{version}:{slot}/{sub}");
                    !provider_atoms_accept(std::slice::from_ref(&pin.atom), &new)
                })
        })
    };
    let mut pins = scan
        .enforced
        .iter()
        .chain(&scan.holder_open)
        .chain(&scan.dropped);
    if sets.is_empty() || !pins.any(holds) {
        return;
    }
    sets.extend(ctx.atoms.iter().cloned());
    let kept = kept_at_end(RemovalOrphansArgs {
        root: ctx.root,
        config: ctx.config,
        repos: &ctx.repos,
        dynamic_deps: ctx.dynamic_deps,
        ignore_built_slot_operator_deps: ctx.ignore_built_slot_operator_deps,
        seeds: &sets,
        entries,
    });
    let stays = |pin: &RevDepPin| {
        let (cat, pkg, version) = &pin.consumer;
        kept.contains(&format!("{cat}/{pkg}-{version}")) || !holds(pin)
    };
    scan.enforced.retain(stays);
    scan.holder_open.retain(stays);
    scan.dropped.retain(stays);
}

fn scan_reverse_dependencies_inner(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    entries: &[GraphEntry],
    live_reachable: &HashSet<(String, String)>,
    portage_complete: bool,
) -> ReverseScan {
    let (enforced, dropped, report, merge_parents) =
        reverse_dependency_scan(ReverseDependencyConstraintsArgs {
            root: ctx.root,
            entries,
            with_bdeps: ctx.with_bdeps,
            excluded: ctx.excluded,
            hard_want: &pass.slot_want,
            reachable: live_reachable,
            dynamic_deps: ctx.dynamic_deps,
            ignore_built_slot_operator_deps: ctx.ignore_built_slot_operator_deps,
            top_level_cps: &ctx.top_level_cps,
            world_reachable: &ctx.world_reachable,
            report_reachable: &ctx.report_reachable,
            config: ctx.config,
            complete: ctx.complete || portage_complete,
            portage_complete,
            installed_walked: &pass.installed_walked,
            update: ctx.update,
            selective: ctx.selective && !ctx.empty,
            backtrack_allowed: ctx.backtrack_max > 0,
            arg_atoms: ctx.atoms,
            root_deps_running_root: ctx.root_deps_running_root,
            gate: ctx.gate(),
        });
    ReverseScan {
        holder_open: enforced.iter().filter(|p| p.holder_open).cloned().collect(),
        enforced,
        dropped,
        report,
        merge_parents,
    }
}

/// Whether the pass met a masked, USE-unsatisfied or absent dependency.
/// Portage's walk stops there and processes no slot conflict (depgraph.py
/// `_create_graph`, `_resolve`); the `_complete_graph` re-walk does not stop.
pub(crate) fn pass_has_unsatisfied_dep(pass: &PassResult) -> bool {
    !pass.masked_deps.is_empty()
        || !pass.use_unsat_deps.is_empty()
        || !pass.plain_miss_deps.is_empty()
        || pass.missing_dep_trigger.is_some()
}

/// Whether this pass may feed a consumer-pin conflict back. Portage returns
/// before it processes slot conflicts when a dependency is missing, masked,
/// USE-unsatisfied or plainly absent (depgraph.py `_resolve`), and a fresh
/// autounmask change restarts the run first. A newly enforced pin is solved
/// before any backtracking over what is left.
fn consumer_pin_conflict_may_feed_back(
    pass: &PassResult,
    grown: &BacktrackParams,
    scan: &ReverseScan,
) -> bool {
    scan.enforced.iter().all(|p| {
        grown
            .reverse_dep_masked
            .contains(&(p.cp.clone(), p.atom.clone()))
    }) && pass.autounmask_use_changes.is_empty()
        && pass.use_overlay.is_empty()
        && !pass_has_unsatisfied_dep(pass)
        && !pass.autounmask_grew
        && !(grown.autounmask_use_broke && !grown.autounmask_disabled)
}

/// The slot conflicts newly enforced pins leave when the installed instance
/// misses an atom the merge version satisfies: Portage's slot then holds two
/// conflict packages and backtracks over both. When the installed instance
/// matches every merge-side atom only the merge version conflicts, and the
/// single mask of the pin step is Portage's one choice.
// Portage: depgraph.py, _process_slot_conflict, _slot_confict_backtrack
fn fresh_pin_conflicts(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    grown: &BacktrackParams,
    scan: &ReverseScan,
) -> Vec<SlotConflict> {
    if pass_has_unsatisfied_dep(pass) {
        return Vec::new();
    }
    let fresh: Vec<RevDepPin> = scan
        .enforced
        .iter()
        .filter(|p| {
            !p.holder_open
                && !grown
                    .reverse_dep_masked
                    .contains(&(p.cp.clone(), p.atom.clone()))
                && pin_splits_the_slot(ctx, pass, p)
        })
        .cloned()
        .collect();
    if fresh.is_empty() {
        return Vec::new();
    }
    pin_records(ctx, pass, &fresh)
}

/// Whether the installed consumer records every atom of `pin` in its
/// `DEPEND`/`BDEPEND` only. A built package does not need its build
/// dependencies to keep working, so such a pin constrains nothing.
// Portage: depgraph.py, _add_pkg_deps (optional=pkg.built for build-time deps)
pub(crate) fn pin_is_build_time_only(root: &Path, pin: &RevDepPin) -> bool {
    let (category, package, version) = &pin.consumer;
    let cpv = format!("{category}/{package}-{version}");
    let head = pin.raw_atom.split('[').next().unwrap_or(&pin.raw_atom);
    std::iter::once(head)
        .chain(pin.built_render.iter().map(String::as_str))
        .all(|atom| crate::installed_binding_is_build_time_only(root, &cpv, atom))
}

/// The consumer-pin conflict records of `pins` on this pass.
fn pin_records(ctx: &ResolveCtx<'_>, pass: &PassResult, pins: &[RevDepPin]) -> Vec<SlotConflict> {
    build_residual_slot_conflicts(BuildResidualSlotConflictsArgs {
        config: ctx.config,
        root: ctx.root,
        entries: &pass.entries,
        slot_pullers: &pass.slot_pullers,
        dropped: pins,
        gate: ctx.gate(),
    })
}

/// Whether `pin`'s conflict puts the installed instance in conflict too.
fn pin_splits_the_slot(ctx: &ResolveCtx<'_>, pass: &PassResult, pin: &RevDepPin) -> bool {
    pin_records(ctx, pass, std::slice::from_ref(pin))
        .iter()
        .any(installed_misses_a_merge_atom)
}

/// Whether all that `pin` rejects is a rebuild of the installed version, which
/// needs no search to drop.
// Portage: depgraph.py, _solve_non_slot_operator_slot_conflicts
fn holds_back_a_rebuild(root: &Path, pass: &PassResult, pin: &RevDepPin) -> bool {
    pass.entries
        .iter()
        .filter(|e| (&e.category, &e.package) == (&pin.cp.0, &pin.cp.1))
        .any(|e| masked_rebuild(root, e).is_some())
}

/// Whether the record's installed instance fails an atom of its merge instance.
fn installed_misses_a_merge_atom(record: &SlotConflict) -> bool {
    let Some(inst) = record.instances.iter().find(|i| i.installed) else {
        return false;
    };
    let inst_str = format!(
        // match-str-ok: partial form (no ::repo) built from a record's version/slot fields
        "{}/{}-{}:{}/{}",
        record.category, record.package, inst.version, record.slot, inst.sub_slot
    );
    record
        .instances
        .iter()
        .filter(|i| !i.installed)
        .flat_map(|i| &i.parents)
        .any(|p| {
            portage_dep::match_from_list(&p.atom, &[inst_str.as_str()])
                .is_some_and(|m| m.is_empty())
        })
}

/// Files the slot conflict a contradicted installed-consumer pin leaves
/// behind: the merge version and the installed instance in one slot, the
/// consumer's atoms as parents of the installed one. Dropped pins file once
/// the pass's enforced pins are settled; a newly enforced pin files when the
/// installed instance is a conflict package too (`fresh_pin_conflicts`).
/// Added after the walker's own conflicts, so the backtrack step, which
/// feeds back the first conflict only, still takes theirs first. Returns
/// whether a record was filed. Nothing is filed without a live search.
// Portage: depgraph.py, _process_slot_conflicts
pub(crate) fn file_consumer_pin_conflicts(
    ctx: &ResolveCtx<'_>,
    pass: &mut PassResult,
    grown: &mut BacktrackParams,
    scan: &ReverseScan,
) -> bool {
    if ctx.backtrack_max == 0 {
        return false;
    }
    let records = if consumer_pin_conflict_may_feed_back(pass, grown, scan) {
        for pin in &scan.dropped {
            if !grown.dropped_pins.contains(pin) {
                grown.dropped_pins.push(pin.clone());
            }
        }
        pin_records(ctx, pass, &grown.dropped_pins)
    } else {
        fresh_pin_conflicts(ctx, pass, grown, scan)
    };
    let mut filed = false;
    for record in records {
        filed |= file_after_walker_conflicts(&mut pass.slot_conflicts, record);
    }
    filed
}

/// Appends `record` after the existing conflicts. A conflict of the same
/// slot and instances is kept in place and takes the record's installed
/// parents. Returns whether the list changed.
fn file_after_walker_conflicts(conflicts: &mut Vec<SlotConflict>, record: SlotConflict) -> bool {
    let same = |c: &SlotConflict| {
        c.category == record.category
            && c.package == record.package
            && c.slot == record.slot
            && c.resolved_version == record.resolved_version
            && c.instances.get(1).map(|i| &i.version) == record.instances.get(1).map(|i| &i.version)
    };
    let Some(existing) = conflicts.iter_mut().find(|c| same(c)) else {
        conflicts.push(record);
        return true;
    };
    let mut changed = false;
    for added in record.instances.iter().filter(|i| i.installed) {
        if let Some(inst) = existing
            .instances
            .iter_mut()
            .find(|i| i.installed && i.version == added.version)
        {
            for parent in &added.parents {
                if !inst.parents.contains(parent) {
                    inst.parents.push(parent.clone());
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Every `AnyOf` group anywhere in the tree (through conjunctions).
fn collect_any_groups<'a>(items: &'a [DepTree], out: &mut Vec<&'a Vec<DepTree>>) {
    for item in items {
        match item {
            DepTree::AnyOf(members) => {
                out.push(members);
                collect_any_groups(members, out);
            }
            DepTree::AllOf(members) => collect_any_groups(members, out),
            DepTree::Atom(_) => {}
        }
    }
}

/// Whether the member is satisfied by what is installed right now: a plain
/// atom matching an installed instance of its own package, a conjunction
/// only when every leg is, a nested `||` when any leg is. Blockers and
/// unparseable text never match.
pub(crate) fn or_member_matches_installed(member: &DepTree, root: &Path) -> bool {
    match member {
        DepTree::Atom(text) => {
            let probe = portage_dep::without_use(text).to_string();
            parse_dep_atom(text, "dropped_pin_vdb_select").is_some_and(|a| {
                a.blocker == portage_dep::Blocker::None
                    && installed_refs(root, &a.category, &a.package)
                        .iter()
                        .any(|r| {
                            let cand = format!(
                                // match-str-ok: installed ref row (r.repo), not a Candidate
                                "{}/{}-{}:{}/{}::{}",
                                a.category, a.package, r.version, r.slot, r.sub_slot, r.repo
                            );
                            let candidates = [cand.as_str()];
                            portage_dep::match_from_list(&probe, &candidates)
                                .is_some_and(|m| !m.is_empty())
                        })
            })
        }
        DepTree::AllOf(members) => members.iter().all(|m| or_member_matches_installed(m, root)),
        DepTree::AnyOf(members) => members.iter().any(|m| or_member_matches_installed(m, root)),
    }
}

/// Every flat atom text inside the member (through conjunctions).
fn or_member_flat_atoms(member: &DepTree) -> Vec<&String> {
    match member {
        DepTree::Atom(text) => vec![text],
        DepTree::AllOf(members) | DepTree::AnyOf(members) => {
            members.iter().flat_map(or_member_flat_atoms).collect()
        }
    }
}

/// `||`-branch texts of `depstr` that do not match an installed instance while a
/// sibling branch does. An approximation of `dep_zapdeps` kept only for the
/// slot-operator probe of an installed parent; the pin scan chooses with
/// `consumer_or_demotions`. Verbatim plus constraint-normalised. Empty when
/// `depstr` holds no `||` group, fails to parse, or no branch matches.
// Portage: dep_check.py, dep_zapdeps (installed-preference bins)
pub(crate) fn or_branch_vdb_deselected_set(
    root: &Path,
    depstr: &str,
    use_flags: &HashSet<String>,
) -> HashSet<String> {
    let mut demoted = HashSet::new();
    if !depstr.contains("||") {
        return demoted;
    }
    let tokens: Vec<String> = depstr.split_whitespace().map(String::from).collect();
    let Some(items) = reduced_dep_tree(&tokens, use_flags) else {
        return demoted;
    };
    let mut groups: Vec<&Vec<DepTree>> = Vec::new();
    collect_any_groups(&items, &mut groups);
    for group in groups {
        if !group.iter().any(|m| or_member_matches_installed(m, root)) {
            continue;
        }
        for member in group {
            if or_member_matches_installed(member, root) {
                continue;
            }
            for text in or_member_flat_atoms(member) {
                demoted.insert(text.clone());
                if let Some(a) = parse_dep_atom(text, "dropped_pin_vdb_select") {
                    demoted.insert(reverse_dep_constraint_atom(text, &a));
                }
            }
        }
    }
    demoted
}

/// Whether a merge into `slot` can break `pin`. A pin that accepts an installed
/// instance holds that instance's slot and no other.
pub(crate) fn pin_concerns_slot(installed: &[InstalledRef], pin: &RevDepPin, slot: &str) -> bool {
    let mut held = installed
        .iter()
        .filter(|r| {
            let cpv = format!(
                // match-str-ok: partial form (no ::repo) built from the installed record
                "{}/{}-{}:{}/{}",
                pin.cp.0, pin.cp.1, r.version, r.slot, r.sub_slot
            );
            portage_dep::match_from_list(portage_dep::without_use(&pin.atom), &[cpv.as_str()])
                .is_some_and(|m| !m.is_empty())
        })
        .peekable();
    held.peek().is_none() || held.any(|r| r.slot == slot)
}

/// The `(neg, version)` masks this pass would create for the pin: every
/// merge-bound entry of its package in a slot the pin holds.
fn masked_versions(root: &Path, pass: &PassResult, pin: &RevDepPin) -> Vec<(String, String)> {
    let installed = installed_refs(root, &pin.cp.0, &pin.cp.1);
    pass.entries
        .iter()
        .filter(|e| e.category == pin.cp.0 && e.package == pin.cp.1)
        .filter(|e| {
            e.slot
                .as_deref()
                .is_none_or(|slot| pin_concerns_slot(&installed, pin, slot))
        })
        .filter_map(|e| {
            let version = merge_bound_version(&e.outcome)?.clone();
            Some((format!("!={}/{}-{version}", pin.cp.0, pin.cp.1), version))
        })
        .collect()
}

/// Whether the merge of `cp` at `version` has the USE the pin's `[use]` deps ask
/// for, read from the flags the entry displays (a binary's baked USE included).
/// A pin without `[use]` deps is met by its version match alone.
fn merge_use_meets_pin(pass: &PassResult, pin: &RevDepPin, version: &str) -> bool {
    let Some(deps) = parse_dep_atom(&pin.atom, "pin_merge_use")
        .and_then(|a| a.use_deps)
        .filter(|d| !d.is_empty())
    else {
        return true;
    };
    let Some(entry) = pass.entries.iter().find(|e| {
        e.category == pin.cp.0
            && e.package == pin.cp.1
            && merge_bound_version(&e.outcome).is_some_and(|v| v == version)
    }) else {
        return true;
    };
    let iuse: HashSet<String> = entry
        .use_flags_display
        .iter()
        .map(|(f, _)| f.clone())
        .collect();
    let on: HashSet<String> = entry
        .use_flags_display
        .iter()
        .filter(|(_, on)| *on)
        .map(|(f, _)| f.clone())
        .collect();
    portage_dep::use_deps_satisfied(&deps, &iuse, &on)
}

/// The candidate string this pass would merge for `cp` at `version`.
fn merge_candidate(entries: &[GraphEntry], cp: &(String, String), version: &str) -> Option<String> {
    entries
        .iter()
        .find(|e| {
            e.category == cp.0
                && e.package == cp.1
                && merge_bound_version(&e.outcome).is_some_and(|v| v == version)
        })
        .map(|e| {
            let slot = e.slot.as_deref().unwrap_or("0");
            let sub_slot = e.sub_slot.as_deref().unwrap_or("0");
            let repo = e.repo_name.as_deref().unwrap_or("");
            // match-str-ok: merge-list entry (Option slot/repo), not a Candidate
            format!("{}/{}-{version}:{slot}/{sub_slot}::{repo}", cp.0, cp.1)
        })
}

/// The pin's atom as a positive constraint: a slotless atom is filed under the
/// one slot whose merge entry it breaks, so the constraint leaves the other
/// slots of the package alone. Two broken slots (or none) keep it unscoped.
// Portage: depgraph.py, _slot_operator_check_reverse_dependencies (the slot node's parents)
pub(crate) fn slot_scoped_pin_atom(root: &Path, entries: &[GraphEntry], pin: &RevDepPin) -> String {
    if parse_dep_atom(&pin.atom, "pin_scope").is_none_or(|a| a.slot.is_some()) {
        return pin.atom.clone();
    }
    let installed = installed_refs(root, &pin.cp.0, &pin.cp.1);
    let broken_slots: HashSet<&str> = entries
        .iter()
        .filter(|e| e.category == pin.cp.0 && e.package == pin.cp.1)
        .filter(|e| {
            e.slot
                .as_deref()
                .is_none_or(|slot| pin_concerns_slot(&installed, pin, slot))
        })
        .filter_map(|e| {
            let version = merge_bound_version(&e.outcome)?;
            let candidate = merge_candidate(entries, &pin.cp, version)?;
            let holds = portage_dep::match_from_list(&pin.atom, &[candidate.as_str()])
                .is_some_and(|m| !m.is_empty());
            (!holds).then(|| e.slot.as_deref().unwrap_or("0"))
        })
        .collect();
    match broken_slots.into_iter().collect::<Vec<_>>()[..] {
        [slot] => with_slot(&pin.atom, slot),
        _ => pin.atom.clone(),
    }
}

/// `atom`, which names no slot, asking for `slot`: `<c/p-2:=[f]` gives
/// `<c/p-2:0[f]`.
fn with_slot(atom: &str, slot: &str) -> String {
    let name_end = atom.find("::").or_else(|| atom.find('['));
    let (name, rest) = atom.split_at(name_end.unwrap_or(atom.len()));
    let name = name.trim_end_matches(":=").trim_end_matches(":*");
    format!("{name}:{slot}{rest}")
}

#[cfg(test)]
#[test]
fn a_slot_goes_before_repository_and_use() {
    assert_eq!(with_slot("<c/p-2:=[f]", "0"), "<c/p-2:0[f]");
    assert_eq!(with_slot("c/p:*", "2"), "c/p:2");
    assert_eq!(with_slot("=c/p-1::r[f]", "1"), "=c/p-1:1::r[f]");
    assert_eq!(with_slot("c/p", "0"), "c/p:0");
}

/// Apply one enforced pin to the search state (positive constraint plus the
/// mask on the merge-bound version it breaks). Shared by the ordinary pin
/// step and the holder-open early apply (leg (a)): both latch
/// through `reverse_dep_masked`, so a pin applied early is a no-op later.
// Portage: depgraph.py, _slot_operator_check_reverse_dependencies.
pub(crate) fn apply_enforced_pin(
    root: &Path,
    grown: &mut BacktrackParams,
    pass: &PassResult,
    pin: &RevDepPin,
    backtrack_max: u32,
) -> bool {
    // Every enforced pin is retained (deduped) so the settle path can report the
    // upgrades they withhold -- no conflict ever forms on that path, so without
    // this the withhold would stay silent.
    if !grown.reverse_dep_pins.contains(pin) {
        grown.reverse_dep_pins.push(pin.clone());
    }
    // Two jobs share `reverse_dep_masked` here, and only the second one is
    // per consumer: the latch keeps `slot_constraints` from growing (once
    // per `(cp, atom)`), while the mask's parent rows belong to every
    // consumer recording that atom -- Portage records one
    // `(parent, atom)` pair per parent atom (`depgraph.py:2107-2121`).
    let fresh_atom = grown
        .reverse_dep_masked
        .insert((pin.cp.clone(), pin.atom.clone()));
    let fresh_parents = grown.reverse_dep_conflict_parents.insert((
        pin.cp.clone(),
        pin.atom.clone(),
        pin.consumer.clone(),
    ));
    // Without a search only a rebuild is dropped: the installed instance takes
    // its place.
    if (backtrack_max > 0 || holds_back_a_rebuild(root, pass, pin)) && (fresh_atom || fresh_parents)
    {
        // The built `:S/SS=` form renders first, like Portage's missed-update
        // parents; a second consumer's rows append after the first one's.
        let parents: Vec<((String, String, String), String)> = pin
            .built_render
            .iter()
            .map(|built| (pin.consumer.clone(), built.clone()))
            .chain(std::iter::once((pin.consumer.clone(), pin.atom.clone())))
            .collect();
        for (neg, ver) in masked_versions(root, pass, pin) {
            let candidate = merge_candidate(&pass.entries, &pin.cp, &ver);
            if candidate.as_deref().is_some_and(|candidate| {
                portage_dep::match_from_list(&pin.atom, &[candidate]).is_some_and(|m| !m.is_empty())
            }) && merge_use_meets_pin(pass, pin, &ver)
            {
                continue;
            }
            if let Some(rebuild) = pass
                .entries
                .iter()
                .filter(|e| (&e.category, &e.package) == (&pin.cp.0, &pin.cp.1))
                .filter(|e| merge_bound_version(&e.outcome) == Some(&ver))
                .find_map(|e| masked_rebuild(root, e))
            {
                let key = (pin.cp.clone(), pin.atom.clone(), pin.consumer.clone());
                grown.masked_rebuilds.insert(key, rebuild);
            }
            let bucket = grown.runtime_pkg_mask.entry(pin.cp.clone()).or_default();
            match bucket.iter_mut().find(|m| m.neg == neg) {
                Some(entry) => {
                    let MaskReason::SlotConflict { parents: known } = &mut entry.reason else {
                        continue;
                    };
                    for parent in &parents {
                        if !known.contains(parent) {
                            known.push(parent.clone());
                        }
                    }
                    // `MaskReason` is compared in tests; keep it canonical
                    // instead of following the scan's consumer order.
                    known.sort();
                    known.dedup();
                }
                None => {
                    bucket.push(MaskEntry {
                        neg: neg.clone(),
                        reason: MaskReason::SlotConflict {
                            parents: parents.clone(),
                        },
                    });
                    grown.target_pin_filed.insert((pin.cp.clone(), neg.clone()));
                    grown.mask_order.push((pin.cp.clone(), neg));
                }
            }
        }
    }
    if fresh_atom {
        // Enforced pins are positive enforcement atoms, not masks -- exactly like
        // the solvable-conflict wants above.
        let atom = slot_scoped_pin_atom(root, &pass.entries, pin);
        grown
            .target_pin_filed
            .insert((pin.cp.clone(), atom.clone()));
        grown
            .slot_constraints
            .entry(pin.cp.clone())
            .or_default()
            .push(atom);
        return true;
    }
    false
}

/// Installed reverse dependencies an upgrade breaks: pin or drop them.
pub(crate) fn step_reverse_dep_pins(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    grown: &mut BacktrackParams,
    scan: ReverseScan,
) -> ControlFlow<PassDecision> {
    // Portage: depgraph.py, _complete_graph reaching _slot_operator_check_reverse_dependencies.
    // An upgrade this pass picked breaks a dep an *installed* package records against
    // it. Portuale finds those atoms with a direct vdb reverse scan and feeds them back
    // here as positive enforcement atoms (they stay in the positives bucket, not masks);
    // the re-resolve then picks the highest candidate satisfying them -- normally the
    // installed version -- and drops whatever the rejected version had dragged in.
    // Latched, so a pass finding nothing new falls through and the loop terminates.
    //
    // A pin jointly unsatisfiable with this pass's hard requirements is dropped
    // instead of enforced: Portage merges the hard-required version anyway and reports
    // the broken consumer against the installed instance. Dropped pins accumulate for
    // that residual report; they never enter `slot_constraints`.
    let mut added = false;
    let ReverseScan {
        enforced,
        dropped,
        report,
        holder_open: _,
        merge_parents: _,
    } = scan;
    for pin in &enforced {
        // Holder-open pins applied before the seed feed re-arrive here; the
        // latch inside keeps the re-apply a no-op.
        added |= apply_enforced_pin(ctx.root, grown, pass, pin, ctx.backtrack_max);
    }
    // Portage's missed-update tail records every parent atom that does not match
    // the skipped package, including one the *kept* instance still satisfies
    // (`depgraph.py:2107-2121`). These rows attach to a mask the enforced pins
    // created: report-only, never a mask or a constraint of their own.
    for pin in report {
        if !grown.reverse_dep_conflict_parents.insert((
            pin.cp.clone(),
            pin.atom.clone(),
            pin.consumer.clone(),
        )) {
            continue;
        }
        for (neg, ver) in masked_versions(ctx.root, pass, &pin) {
            let candidate = merge_candidate(&pass.entries, &pin.cp, &ver);
            if candidate.as_deref().is_some_and(|candidate| {
                portage_dep::match_from_list(&pin.atom, &[candidate]).is_some_and(|m| !m.is_empty())
            }) {
                continue;
            }
            let Some(entry) = grown
                .runtime_pkg_mask
                .get_mut(&pin.cp)
                .and_then(|bucket| bucket.iter_mut().find(|m| m.neg == neg))
            else {
                continue;
            };
            let MaskReason::SlotConflict { parents } = &mut entry.reason else {
                continue;
            };
            let row = (pin.consumer.clone(), pin.atom.clone());
            if !parents.contains(&row) {
                parents.push(row);
                parents.sort();
            }
        }
    }
    for pin in dropped {
        if !grown.dropped_pins.contains(&pin) {
            grown.dropped_pins.push(pin);
        }
    }
    if added {
        // A distinct variant so the driver can feed these pins back in-pass under
        // `--backtrack=0`, where every other feedback kind still settles.
        return ControlFlow::Break(PassDecision::Feedback(BacktrackFeedback::RevDep {
            params: Box::new(std::mem::take(grown)),
        }));
    }
    ControlFlow::Continue(())
}
