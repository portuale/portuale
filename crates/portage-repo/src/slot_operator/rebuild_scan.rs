//! Rebuilds triggered by slot-operator dependencies.

use crate::*;
use std::collections::BTreeMap;

/// [`slot_operator_rebuild_scan`]'s result: the consumer `(cat, pkg)`
/// replace set, the `(provider_cpv, consumer_cpv)` display pairs, the
/// stale-binary `(category, package, version)` triples, and the stale-pin
/// bindings the scan refused.
pub(crate) struct SlotOpRebuildScan {
    pub(crate) scheduled: BTreeSet<(String, String)>,
    /// For a consumer the scan scheduled, the installed slots whose recorded
    /// bindings need the rebuild. An empty set means any slot: the cp joined
    /// without a consumer slot (a provider joining its child, a slot move).
    pub(crate) slots: BTreeMap<(String, String), BTreeSet<String>>,
    pub(crate) abi_rebuilds: Vec<(String, String)>,
    pub(crate) masked: BTreeSet<BinaryMask>,
    pub(crate) refused: Vec<StalePinRefusal>,
}

/// Arguments of [`slot_operator_rebuild_scan`].
pub(crate) struct SlotOperatorRebuildScanArgs<'a> {
    /// Dynamic-deps view of the installed parents that veto a candidate.
    pub(crate) effective: Option<EffectiveDeps<'a>>,
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) reachable: &'a HashSet<(String, String)>,
    /// Narrower consumer scope (`ResolveCtx::scan_reachable`); `None` is `reachable`.
    /// Veto parents keep the full `reachable` closure.
    pub(crate) scope: Option<&'a HashSet<(String, String)>>,
    /// Installed consumers this request's own walk recursed into (`--deep`);
    /// the same-slot arm schedules them outside `scope` too.
    pub(crate) walked_installed: &'a HashSet<(String, String)>,
    pub(crate) already: &'a BTreeSet<(String, String)>,
    pub(crate) undone: &'a BTreeSet<(String, String)>,
    pub(crate) with_bdeps: bool,
    /// Whether binary packages are eligible: with binaries instead of
    /// builds, stale build-time bindings cannot mis-bind anything.
    pub(crate) usepkg: bool,
    pub(crate) update: bool,
    pub(crate) top_level_cps: &'a HashSet<(String, String)>,
    pub(crate) top_level_atoms: &'a HashSet<String>,
    pub(crate) excluded: &'a [String],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: CategoryGate<'a>,
    /// `--emptytree`: Portage files no slot-operator rebuild, so no installed consumer is scanned.
    pub(crate) empty: bool,
    /// Refuse a stale-pin rebuild whose tree ebuild rejects the provider
    /// version the run leaves behind. Set by a caller that cannot walk the
    /// rebuild again.
    pub(crate) tree_pin_refuses: bool,
    /// Installed consumers the required sets reached before this pass but only
    /// through a package the pass replaces (`ResolveCtx::dropped_slot_op_consumers`):
    /// no graph node needs them, so the stale-pin arm leaves them alone.
    pub(crate) dropped: &'a HashSet<(String, String)>,
}

/// Whether an installed package's runtime dependency records `cp:slot/sub_slot=`.
fn binds_sub_slot(
    root: &Path,
    installed: &[InstalledPackage],
    cp: &(String, String),
    slot: &str,
    sub_slot: &str,
) -> bool {
    installed.iter().any(|p| {
        ["RDEPEND", "PDEPEND", "IDEPEND"].iter().any(|key| {
            read_vdb_string(root, &p.category, &p.package, &p.version, key)
                .split_whitespace()
                .filter_map(|tok| parse_dep_atom(tok, "rebuild_scan_binds_sub_slot"))
                .any(|a| {
                    a.slot_operator == Some(portage_dep::SlotOperator::Equals)
                        && (a.category.as_str(), a.package.as_str()) == (&cp.0, &cp.1)
                        && a.slot.as_deref() == Some(slot)
                        && a.sub_slot.as_deref() == Some(sub_slot)
                })
        })
    })
}

/// Post-walk scan for consumers needing a slot-operator rebuild: the same-slot
/// arm (bound sub-slot moved under a replacing provider), the new-slot arm
/// (bound slot abandoned for a fresh one), and the stale-pin arm (a kept
/// consumer whose recorded `:slot/sub-slot=` no longer matches the final
/// provider version, whether or not this run moves the provider). Returns the
/// replace set, the display pairs, the stale-binary triples, and the refused
/// stale-pin bindings.
// Portage: _emerge/depgraph.py, _slot_operator_trigger_reinstalls
pub(crate) fn slot_operator_rebuild_scan(
    args: SlotOperatorRebuildScanArgs<'_>,
) -> SlotOpRebuildScan {
    let SlotOperatorRebuildScanArgs {
        effective,
        root,
        entries,
        reachable,
        scope,
        walked_installed,
        already,
        undone,
        with_bdeps,
        usepkg,
        update,
        top_level_cps,
        top_level_atoms,
        excluded,
        config,
        gate,
        empty,
        tree_pin_refuses,
        dropped,
    } = args;
    let SlotEntryMoves {
        new_slot,
        real_move,
        new_slot_fresh,
        moved,
        kept,
        in_graph,
        installed,
    } = collect_entry_moves(root, entries, update, top_level_cps);
    // cp -> every installed (version, main slot).
    let mut installed_by_cp: HashMap<(String, String), Vec<(String, String)>> = HashMap::new();
    for p in installed.iter() {
        installed_by_cp
            .entry((p.category.clone(), p.package.clone()))
            .or_default()
            .push((p.version.clone(), p.slot.clone()));
    }
    // cp -> the version a genuine version move installs this run (the first
    // entry wins, like `merge_bound_index`). A same-version `Reinstall` is the
    // rebuild the scan itself schedules, not a replacement: Portage's
    // `_eliminate_rebuilds` drops the `--changed-slot` shape's edge entirely.
    let merge_bound = collect_merge_bound(entries);
    let mut scheduled: BTreeSet<(String, String)> = already.clone();
    let mut slots: RebuildSlots = RebuildSlots::default();
    let mut abi_rebuilds: Vec<(String, String)> = Vec::new();
    let mut refused: Vec<StalePinRefusal> = Vec::new();
    // Every cp this pass actually walked (any outcome). Only consumers
    // the walk reached can fire through build-time keys; `RDEPEND` /
    // `PDEPEND` / `IDEPEND` keep the wider `reachable` gate.
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    // The post-walk vdb scan stays behind the `reachable` gate for the
    // same-slot arm; the new-slot arm additionally accepts walked
    // consumers, and the `_slot_change_probe` half below is never gated.
    let mut probe_parents = collect_probe_parents(CollectProbeParentsArgs {
        effective,
        root,
        entries,
        reachable,
        walked: &walked,
        in_graph: &in_graph,
        already,
        with_bdeps,
        excluded,
    });
    // Arguments also veto a provider candidate they do not match.
    add_argument_probe_parents(&mut probe_parents, top_level_atoms);
    // The requested cps the `--update` greedy expansion actually pins.
    let greedy_cps: HashSet<(String, String)> = if update {
        greedy_pinned_cps(gate, top_level_atoms, &installed_by_cp)
    } else {
        HashSet::new()
    };
    // Per-(provider, bound-slot) memo for the revision check below.
    let mut revision_memo: HashMap<((String, String), String), bool> = HashMap::new();
    // The new-slot arm reads available candidates too, so it can fire with
    // both maps empty; pre-check `want_update` here so plain resolves skip
    // the vdb loop as before.
    let want_probe = update || !top_level_cps.is_empty();
    let scan_ctx = ConsumerScanCtx {
        root,
        entries,
        reachable,
        scope,
        walked_installed,
        walked: &walked,
        already,
        undone,
        dropped,
        with_bdeps,
        update,
        top_level_atoms,
        top_level_cps,
        config,
        gate,
        new_slot: &new_slot,
        real_move: &real_move,
        kept: &kept,
        new_slot_fresh: &new_slot_fresh,
        greedy_cps: &greedy_cps,
        installed_by_cp: &installed_by_cp,
        probe_parents: &probe_parents,
        merge_bound: &merge_bound,
        in_graph: &in_graph,
    };
    let stale_ctx = StalePinCtx {
        root,
        entries,
        reachable,
        scope,
        walked_installed,
        walked: &walked,
        update,
        with_bdeps,
        usepkg,
        tree_pin_refuses,
        config,
        gate,
        new_slot: &new_slot,
        new_slot_fresh: &new_slot_fresh,
        moved: &moved,
        installed_by_cp: &installed_by_cp,
        probe_parents: &probe_parents,
        installed: &installed,
        provided: std::cell::OnceCell::new(),
    };
    // Under `--emptytree` no installed consumer is scanned.
    // Portage: depgraph.py, _slot_operator_update_probe
    if !empty && (!new_slot.is_empty() || !new_slot_fresh.is_empty() || want_probe) {
        for pkg in installed.iter() {
            scan_consumer(ConsumerScanArgs {
                ctx: &scan_ctx,
                pkg,
                stale_ctx: &stale_ctx,
                revision_memo: &mut revision_memo,
                scheduled: &mut scheduled,
                slots: &mut slots,
                abi_rebuilds: &mut abi_rebuilds,
                refused: &mut refused,
            });
        }
    }

    // The slot-move-without-revbump arm below runs even when the vdb scan
    // above is gated off; see the helper's doc comment.
    let mut masked: BTreeSet<BinaryMask> = BTreeSet::new();
    let before_probe = scheduled.clone();
    slot_operator_slot_change_probe(SlotOperatorSlotChangeProbeArgs {
        root,
        entries,
        undone,
        scheduled: &mut scheduled,
        excluded,
        masked: &mut masked,
        config,
        gate,
    });

    for cp in scheduled.difference(&before_probe) {
        slots.any_slot(cp);
    }
    abi_rebuilds.sort();
    abi_rebuilds.dedup();
    SlotOpRebuildScan {
        slots: slots.into_map(),
        scheduled,
        abi_rebuilds,
        masked,
        refused,
    }
}

/// The pass's provider moves and kept providers.
struct SlotEntryMoves {
    new_slot: HashMap<(String, String), ProviderMove>,
    real_move: HashMap<(String, String), ProviderMove>,
    new_slot_fresh: HashMap<(String, String), ProviderMove>,
    moved: HashSet<(String, String)>,
    kept: HashSet<(String, String)>,
    in_graph: HashSet<(String, String)>,
    installed: std::sync::Arc<Vec<InstalledPackage>>,
}

/// Collect the provider moves recorded by the graph entries.
fn collect_entry_moves(
    root: &Path,
    entries: &[GraphEntry],
    update: bool,
    top_level_cps: &HashSet<(String, String)>,
) -> SlotEntryMoves {
    // cp -> (new version, new slot, new sub-slot) for every entry that
    // replaces an installed version in that slot.
    let mut new_slot: HashMap<(String, String), ProviderMove> = HashMap::new();
    // cp -> the genuine move of a provider whose `new_slot` entry models a
    // missed update instead.
    let mut real_move: HashMap<(String, String), ProviderMove> = HashMap::new();
    // cp -> (new version, new slot, new sub-slot) for every entry merged
    // into a fresh slot (no installed instance there).
    let mut new_slot_fresh: HashMap<(String, String), ProviderMove> = HashMap::new();
    // Every provider this run moves to another version: an upgrade or a
    // downgrade entry, or a fresh slot. A same-version reinstall keeps the
    // sub-slot, so it moves nothing (the unsatisfied-oneshot oracle: a
    // re-merged provider alone rebuilds no consumer).
    let mut moved: HashSet<(String, String)> = HashSet::new();
    // Providers rebuilt with the slot and sub-slot they are installed with.
    let mut kept: HashSet<(String, String)> = HashSet::new();
    let mut in_graph: HashSet<(String, String)> = HashSet::new();
    let installed = all_installed_packages(root);
    for e in entries {
        // A removal installs nothing, so it is not "in graph".
        if !matches!(
            e.outcome,
            PretendOutcome::AlreadyInstalled { .. }
                | PretendOutcome::NoVisibleCandidate
                | PretendOutcome::Uninstall { .. }
        ) {
            in_graph.insert((e.category.clone(), e.package.clone()));
        }
        let version = match &e.outcome {
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => Some(to),
            PretendOutcome::Reinstall { version, .. } => Some(version),
            _ => None,
        };
        if let (Some(version), Some(slot), Some(sub_slot)) =
            (version, e.slot.clone(), e.sub_slot.clone())
        {
            let cp = (e.category.clone(), e.package.clone());
            // Under `--update`, a downgraded non-requested provider held
            // back by an installed consumer's built `:=` pin to the new
            // sub-slot is a missed update: model it from the replaced
            // version's slot so the arm below fires. Without such a consumer
            // the downgrade is real, and the consumers of the old sub-slot
            // are stale against it.
            let missed = match &e.outcome {
                PretendOutcome::Downgrade { from, .. }
                    if update && !top_level_cps.contains(&cp) =>
                {
                    let (from_slot, from_sub) = read_vdb_slot(root, &cp.0, &cp.1, from);
                    (!from_slot.is_empty()
                        && from_slot == slot
                        && from_sub != sub_slot
                        && binds_sub_slot(root, &installed, &cp, &slot, &sub_slot))
                    .then_some((from.clone(), from_slot, from_sub))
                }
                _ => None,
            };
            if matches!(e.outcome, PretendOutcome::Reinstall { .. })
                && read_vdb_slot(root, &cp.0, &cp.1, version) == (slot.clone(), sub_slot.clone())
            {
                kept.insert(cp.clone());
            } else {
                kept.remove(&cp);
            }
            let real = (version.clone(), slot, sub_slot);
            if missed.is_some() {
                real_move.insert(cp.clone(), real.clone());
            }
            new_slot.insert(cp, missed.unwrap_or(real));
        }
        if let PretendOutcome::New { version } = &e.outcome
            && let (Some(slot), Some(sub_slot)) = (e.slot.clone(), e.sub_slot.clone())
        {
            let cp = (e.category.clone(), e.package.clone());
            moved.insert(cp.clone());
            new_slot_fresh.insert(cp, (version.clone(), slot, sub_slot));
        }
        if matches!(
            e.outcome,
            PretendOutcome::Upgrade { .. } | PretendOutcome::Downgrade { .. }
        ) {
            moved.insert((e.category.clone(), e.package.clone()));
        }
    }
    SlotEntryMoves {
        new_slot,
        real_move,
        new_slot_fresh,
        moved,
        kept,
        in_graph,
        installed,
    }
}

/// Collect the version each genuine version move installs this run.
fn collect_merge_bound(entries: &[GraphEntry]) -> HashMap<(String, String), String> {
    let mut merge_bound: HashMap<(String, String), String> = HashMap::new();
    for e in entries {
        if matches!(
            e.outcome,
            PretendOutcome::Upgrade { .. } | PretendOutcome::Downgrade { .. }
        ) && let Some(version) = merge_bound_version(&e.outcome)
        {
            merge_bound
                .entry((e.category.clone(), e.package.clone()))
                .or_insert_with(|| version.clone());
        }
    }
    merge_bound
}

/// Shared immutable inputs of one installed-consumer scan pass.
#[derive(Clone, Copy)]
struct ConsumerScanCtx<'a> {
    root: &'a Path,
    entries: &'a [GraphEntry],
    reachable: &'a HashSet<(String, String)>,
    scope: Option<&'a HashSet<(String, String)>>,
    walked_installed: &'a HashSet<(String, String)>,
    walked: &'a HashSet<(String, String)>,
    already: &'a BTreeSet<(String, String)>,
    undone: &'a BTreeSet<(String, String)>,
    dropped: &'a HashSet<(String, String)>,
    with_bdeps: bool,
    update: bool,
    top_level_atoms: &'a HashSet<String>,
    top_level_cps: &'a HashSet<(String, String)>,
    config: &'a portage_profile::Config,
    gate: CategoryGate<'a>,
    new_slot: &'a HashMap<(String, String), ProviderMove>,
    real_move: &'a HashMap<(String, String), ProviderMove>,
    kept: &'a HashSet<(String, String)>,
    new_slot_fresh: &'a HashMap<(String, String), ProviderMove>,
    greedy_cps: &'a HashSet<(String, String)>,
    installed_by_cp: &'a HashMap<(String, String), Vec<(String, String)>>,
    probe_parents: &'a HashMap<(String, String), Vec<ProbeParent>>,
    merge_bound: &'a HashMap<(String, String), String>,
    in_graph: &'a HashSet<(String, String)>,
}

/// Arguments of one installed-consumer scan step.
struct ConsumerScanArgs<'a, 'b> {
    ctx: &'a ConsumerScanCtx<'b>,
    pkg: &'a InstalledPackage,
    stale_ctx: &'a StalePinCtx<'b>,
    revision_memo: &'a mut HashMap<((String, String), String), bool>,
    scheduled: &'a mut BTreeSet<(String, String)>,
    slots: &'a mut RebuildSlots,
    abi_rebuilds: &'a mut Vec<(String, String)>,
    refused: &'a mut Vec<StalePinRefusal>,
}

/// What the scopes and dependency keys of one consumer are.
struct ConsumerPlan {
    cp: (String, String),
    merge_bound_consumer: bool,
    merging_consumer: bool,
    same_slot_scope: bool,
    new_slot_scope: bool,
    stale_scope: bool,
    consumer_cpv: String,
    dep_keys: &'static [&'static str],
}

/// Compute whether an installed consumer is in any scan arm and its keys.
fn consumer_scope_plan(ctx: &ConsumerScanCtx<'_>, pkg: &InstalledPackage) -> Option<ConsumerPlan> {
    let ConsumerScanCtx {
        entries,
        reachable,
        scope,
        walked_installed,
        walked,
        already,
        undone,
        dropped,
        with_bdeps,
        update,
        new_slot,
        merge_bound,
        in_graph,
        ..
    } = *ctx;
    let cp = (pkg.category.clone(), pkg.package.clone());
    if undone.contains(&cp) {
        return None;
    }
    // A consumer merge-bound for an upgrade in this same run is not
    // scheduled (its own walk re-binds the live atom). Its pair is
    // still listed, under the replacement; Portage lists it only if
    // the consumer is also in its force-reinstall set.
    // Portage: depgraph.py, _compute_abi_rebuild_info (`:931-1145`)
    let merge_bound_consumer = merge_bound.contains_key(&cp) && !already.contains(&cp);
    // Any other merge-bound consumer (its own reinstall: `--changed-slot`
    // and friends) keeps the old skip: its rebuild is its own row and
    // `_eliminate_rebuilds` drops the edge.
    if !merge_bound_consumer && in_graph.contains(&cp) && !already.contains(&cp) {
        return None;
    }
    // A consumer this pass already installs with a new build (its own
    // reinstall row) is merging, not left with a stale binding.
    let merging_consumer = entries.iter().any(|e| {
        e.category == cp.0
            && e.package == cp.1
            && merge_bound_version(&e.outcome).is_some()
            && e.slot.as_deref().is_none_or(|slot| slot == pkg.slot)
    });
    // Same-slot arm scope: reachability, an installed consumer the walk recursed
    // into, or a consumer this run upgrades (a graph node; it adds only the
    // display pair).
    // Portage: depgraph.py, _add_pkg (recurse under --deep)
    let same_slot_scope = !new_slot.is_empty()
        && (scope.unwrap_or(reachable).contains(&cp)
            || walked_installed.contains(&cp)
            || merge_bound_consumer);
    // New-slot arm scope: reachability or walked this pass.
    let new_slot_scope = scope.unwrap_or(reachable).contains(&cp) || walked.contains(&cp);
    // Stale-pin arm scope: under --update every installed consumer the run does
    // not merge, except one the pass already walked (its own entry governs) and
    // one only a replaced package reached (`dropped`: no graph node);
    // otherwise only one outside the walk.
    // Portage: depgraph.py, _slot_operator_trigger_reinstalls (graph nodes only)
    let in_scope = scope.unwrap_or(reachable).contains(&cp) || walked_installed.contains(&cp);
    let stale_scope = if update {
        in_scope || (!walked.contains(&cp) && !dropped.contains(&cp))
    } else {
        !in_scope
    };
    if !same_slot_scope && !new_slot_scope && !stale_scope {
        return None;
    }
    // The block names the merge-bound replacement, not the installed
    // version the recorded atom lives in -- also when that consumer is
    // already in the replace set (a merge-bound cp can be both; the
    // display still names the replacement).
    // Portage: depgraph.py, _compute_abi_rebuild_info (`:931-1145`)
    let consumer_cpv = merge_bound.get(&cp).map_or_else(
        || pkg.cpv(),
        |version| format!("{}/{}-{version}", pkg.category, pkg.package),
    );
    // A built package's DEPEND/BDEPEND only count when bdeps is on.
    let dep_keys: &'static [&'static str] = match with_bdeps && walked.contains(&cp) {
        true => &["RDEPEND", "PDEPEND", "DEPEND", "BDEPEND", "IDEPEND"],
        false => &["RDEPEND", "PDEPEND", "IDEPEND"],
    };
    Some(ConsumerPlan {
        cp,
        merge_bound_consumer,
        merging_consumer,
        same_slot_scope,
        new_slot_scope,
        stale_scope,
        consumer_cpv,
        dep_keys,
    })
}

/// Collect the accepted slot-operator edges of one consumer.
fn collect_consumer_edges(
    ctx: &ConsumerScanCtx<'_>,
    pkg: &InstalledPackage,
    plan: &ConsumerPlan,
    scheduled: &BTreeSet<(String, String)>,
    revision_memo: &mut HashMap<((String, String), String), bool>,
) -> Vec<(String, (String, String), String, bool)> {
    let ConsumerScanCtx {
        root,
        new_slot,
        real_move,
        kept,
        new_slot_fresh,
        update,
        greedy_cps,
        installed_by_cp,
        config,
        top_level_atoms,
        top_level_cps,
        probe_parents,
        gate,
        ..
    } = *ctx;
    let cp = &plan.cp;
    let same_slot_scope = plan.same_slot_scope;
    let new_slot_scope = plan.new_slot_scope;
    let dep_keys = plan.dep_keys;
    // (display `provider_cpv`, provider cp, fresh candidate
    // `"cat/pkg-ver:slot/sub"`, and whether the edge came from the
    // same-slot arm).
    let edges: Vec<(String, (String, String), String, bool)> = dep_keys
        .iter()
        .flat_map(|key| {
            read_vdb_string(root, &pkg.category, &pkg.package, &pkg.version, key)
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>()
        })
        .filter_map(|tok| parse_dep_atom(&tok, "rebuild_scan_tokens"))
        .filter_map(|atom| {
            slot_op_edge_for_atom(
                atom,
                SlotOpEdgeCtx {
                    same_slot_scope,
                    new_slot_scope,
                    new_slot,
                    real_move,
                    kept,
                    new_slot_fresh,
                    update,
                    greedy_cps,
                    installed_by_cp,
                    revision_memo,
                    config,
                    root,
                    top_level_atoms,
                    top_level_cps,
                    pkg,
                    dep_keys,
                    probe_parents,
                    scheduled,
                    cp,
                    gate,
                },
            )
        })
        .collect();
    edges
}

/// Arguments for accepting one consumer's candidate edges.
struct AcceptEdgesArgs<'a, 'b> {
    ctx: &'a ConsumerScanCtx<'b>,
    pkg: &'a InstalledPackage,
    dep_keys: &'static [&'static str],
    cp: &'a (String, String),
    consumer_cpv: String,
    edges: Vec<(String, (String, String), String, bool)>,
    scheduled: &'a BTreeSet<(String, String)>,
    abi_rebuilds: &'a mut Vec<(String, String)>,
}

/// Filter a consumer's edges through the probe and replacement gates.
fn accept_consumer_edges(args: AcceptEdgesArgs<'_, '_>) -> (bool, Vec<(String, String)>) {
    let AcceptEdgesArgs {
        ctx,
        pkg,
        dep_keys,
        cp,
        consumer_cpv,
        edges,
        scheduled,
        abi_rebuilds,
    } = args;
    let ConsumerScanCtx {
        root,
        entries,
        config,
        gate,
        probe_parents,
        ..
    } = *ctx;
    // A fresh candidate that violates another parent's atom refuses
    // the whole replacement. The same-slot arm and the stale-pin arm
    // contribute `(provider, consumer)` display pairs; the consumer
    // itself is scheduled on all arms alike.
    let mut survived = false;
    let mut provider_joins: Vec<(String, String)> = Vec::new();
    for (display, provider_cp, cand, same_slot) in edges {
        if probe_refused(probe_parents, scheduled, &provider_cp, &cand, cp) {
            continue;
        }
        // The replacement consumer's own atoms must accept the
        // candidate, or the probe finds no new child for it.
        // Portage: depgraph.py, _slot_operator_update_probe (replacement_parent atoms)
        if !replacement_accepts(ReplacementAcceptsArgs {
            root,
            config,
            pkg,
            dep_keys,
            provider_cp: &provider_cp,
            cand: &cand,
            gate,
            entries,
        }) {
            continue;
        }
        survived = true;
        if same_slot {
            abi_rebuilds.push((display, consumer_cpv.clone()));
            provider_joins.push(provider_cp);
        }
    }
    (survived, provider_joins)
}

/// Scan one installed consumer for the three rebuild arms.
fn scan_consumer(args: ConsumerScanArgs<'_, '_>) {
    let ConsumerScanArgs {
        ctx,
        pkg,
        stale_ctx,
        revision_memo,
        scheduled,
        slots,
        abi_rebuilds,
        refused,
    } = args;
    let ConsumerScanCtx { gate, .. } = *ctx;
    let Some(plan) = consumer_scope_plan(ctx, pkg) else {
        return;
    };
    let mut edges = collect_consumer_edges(ctx, pkg, &plan, scheduled, revision_memo);
    edges.sort();
    edges.dedup();
    let ConsumerPlan {
        cp,
        merge_bound_consumer,
        merging_consumer,
        same_slot_scope: _,
        new_slot_scope: _,
        stale_scope,
        consumer_cpv,
        dep_keys,
    } = plan;
    let (survived, provider_joins) = accept_consumer_edges(AcceptEdgesArgs {
        ctx,
        pkg,
        dep_keys,
        cp: &cp,
        consumer_cpv,
        edges,
        scheduled,
        abi_rebuilds: &mut *abi_rebuilds,
    });
    // A merge-bound consumer is already merging, so it contributes the display
    // pair only. The pair is re-emitted every pass: only the settling pass's pair
    // names the parent, and scheduling stays scoped while naming does not.
    if !survived || merge_bound_consumer {
        if (stale_scope || scheduled.contains(&cp)) && !merge_bound_consumer {
            stale_pin_for_consumer(
                stale_ctx,
                pkg,
                &cp,
                merging_consumer,
                &mut StalePinOut {
                    scheduled: &mut *scheduled,
                    slots: &mut *slots,
                    abi_rebuilds: &mut *abi_rebuilds,
                    refused: &mut *refused,
                },
            );
        }
        return;
    }
    // The installed child joins the replace set with its parent.
    // Portage: depgraph.py, _slot_operator_update_backtrack (`child.installed`)
    for provider in &provider_joins {
        slots.any_slot(provider);
    }
    scheduled.extend(provider_joins);
    // A slot atom needs an ebuild in that slot; without one the bare
    // seed keeps the installed package.
    if has_ebuild_in_slot(gate, pkg) {
        slots.add(&cp, &pkg.slot);
    } else {
        slots.any_slot(&cp);
    }
    scheduled.insert(cp);
}

/// Whether the repos carry an ebuild for `pkg` in its installed slot.
fn has_ebuild_in_slot(gate: CategoryGate<'_>, pkg: &InstalledPackage) -> bool {
    gate.repo_candidates(&pkg.category, &pkg.package)
        .is_ok_and(|cands| cands.iter().any(|c| c.slot == pkg.slot))
}

/// The installed slots each scheduled consumer is rebuilt in, while the
/// scan runs. A cp marked for any slot stays so.
#[derive(Default)]
struct RebuildSlots {
    slots: BTreeMap<(String, String), BTreeSet<String>>,
    any: BTreeSet<(String, String)>,
}

impl RebuildSlots {
    /// Records that `cp`'s installed instance in `slot` needs the rebuild.
    fn add(&mut self, cp: &(String, String), slot: &str) {
        self.slots
            .entry(cp.clone())
            .or_default()
            .insert(slot.to_string());
    }

    /// Records that `cp` is rebuilt in whatever slot the walk resolves.
    fn any_slot(&mut self, cp: &(String, String)) {
        self.any.insert(cp.clone());
    }

    /// The per-cp slots, an empty set for a cp rebuilt in any slot.
    fn into_map(self) -> BTreeMap<(String, String), BTreeSet<String>> {
        let mut map = self.slots;
        for cp in self.any {
            map.insert(cp, BTreeSet::new());
        }
        map
    }
}

/// A provider's `(version, slot, sub-slot)` after this run's move.
type ProviderMove = (String, String, String);

/// What one pass of the scan knows, shared by every stale-pin check.
struct StalePinCtx<'a> {
    root: &'a Path,
    entries: &'a [GraphEntry],
    reachable: &'a HashSet<(String, String)>,
    scope: Option<&'a HashSet<(String, String)>>,
    walked_installed: &'a HashSet<(String, String)>,
    walked: &'a HashSet<(String, String)>,
    update: bool,
    with_bdeps: bool,
    usepkg: bool,
    tree_pin_refuses: bool,
    config: &'a portage_profile::Config,
    gate: CategoryGate<'a>,
    new_slot: &'a HashMap<(String, String), ProviderMove>,
    new_slot_fresh: &'a HashMap<(String, String), ProviderMove>,
    moved: &'a HashSet<(String, String)>,
    installed_by_cp: &'a HashMap<(String, String), Vec<(String, String)>>,
    probe_parents: &'a HashMap<(String, String), Vec<ProbeParent>>,
    installed: &'a [InstalledPackage],
    /// `arch: soname` pairs the installed packages provide, read on first use.
    provided: std::cell::OnceCell<HashSet<String>>,
}

/// What the stale-pin arm files for the consumers it judges.
struct StalePinOut<'a> {
    scheduled: &'a mut BTreeSet<(String, String)>,
    slots: &'a mut RebuildSlots,
    abi_rebuilds: &'a mut Vec<(String, String)>,
    refused: &'a mut Vec<StalePinRefusal>,
}

/// One stale pin that can still be repaired: the provider, the fresh
/// candidate string, and the version and slot the run leaves behind.
struct StaleEdge {
    /// The recorded `:slot/sub=` token.
    atom: String,
    provider_cp: (String, String),
    cand: String,
    final_version: String,
    final_slot: String,
}

impl StalePinCtx<'_> {
    /// Whether the package records needed libraries and every one of them is
    /// provided by an installed package.
    fn libraries_still_provided(&self, pkg: &InstalledPackage) -> bool {
        let pairs = |p: &InstalledPackage, key: &str| -> Vec<String> {
            let text = read_vdb_string(self.root, &p.category, &p.package, &p.version, key);
            let mut out = Vec::new();
            let mut arch = "";
            for token in text.split_whitespace() {
                match token.strip_suffix(':') {
                    Some(name) => arch = name,
                    None => out.push(format!("{arch}: {token}")),
                }
            }
            out
        };
        let needed = pairs(pkg, "REQUIRES");
        if needed.is_empty() {
            return false;
        }
        let provided = self.provided.get_or_init(|| {
            self.installed
                .iter()
                .flat_map(|p| pairs(p, "PROVIDES"))
                .collect()
        });
        needed.iter().all(|n| provided.contains(n))
    }

    /// The move this run makes for `cp`, whether it replaces a slot or fills a fresh one.
    fn run_move(&self, cp: &(String, String)) -> Option<&ProviderMove> {
        self.new_slot
            .get(cp)
            .or_else(|| self.new_slot_fresh.get(cp))
    }

    /// The installed instance of `provider_cp` in `slot` as a move: what a
    /// stale pin binds against when the run makes none for it.
    fn installed_final(&self, provider_cp: &(String, String), slot: &str) -> Option<ProviderMove> {
        let old = self
            .installed_by_cp
            .get(provider_cp)?
            .iter()
            .find(|(_, s)| s == slot)?;
        let (_, sub) = read_vdb_slot(self.root, &provider_cp.0, &provider_cp.1, &old.0);
        Some((old.0.clone(), slot.to_string(), sub))
    }

    /// Every stale pin: a recorded `:slot/sub=` atom whose slot the final
    /// version keeps with another sub-slot, one edge per provider.
    fn stale_edges(&self, keyed: &[Vec<String>]) -> Vec<StaleEdge> {
        let mut edges: Vec<StaleEdge> = Vec::new();
        for tok in keyed.iter().flatten() {
            let Some(atom) = parse_dep_atom(tok, "rebuild_scan_stale") else {
                continue;
            };
            if atom.blocker != portage_dep::Blocker::None
                || atom.slot_operator != Some(portage_dep::SlotOperator::Equals)
            {
                continue;
            }
            let (Some(slot), Some(sub)) = (atom.slot.as_deref(), atom.sub_slot.as_deref()) else {
                continue;
            };
            if sub == "*" {
                continue;
            }
            let provider_cp = (atom.category.clone(), atom.package.clone());
            let Some((final_version, final_slot, final_sub)) = self
                .run_move(&provider_cp)
                .cloned()
                .or_else(|| self.installed_final(&provider_cp, slot))
            else {
                continue;
            };
            if final_slot != slot || final_sub == sub {
                continue;
            }
            // Without --update the provider must move this run.
            if !self.update && !self.moved.contains(&provider_cp) {
                continue;
            }
            if edges.iter().any(|e| e.provider_cp == provider_cp) {
                continue;
            }
            let cand = format!(
                // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                "{}/{}-{final_version}:{final_slot}/{final_sub}",
                atom.category, atom.package
            );
            edges.push(StaleEdge {
                atom: tok.clone(),
                provider_cp,
                cand,
                final_version,
                final_slot,
            });
        }
        edges
    }

    /// The first recorded non-`:=` atom naming a provider this run moves
    /// that the final version does not match, outside any `||` group that
    /// another package's arm can meet: a rebuild may not hold a package
    /// back. A `:=` atom is judged by the sub-slot compare alone.
    fn held_back(
        &self,
        pkg: &InstalledPackage,
        keyed: &[Vec<String>],
        texts: &[String],
        use_flags: &HashSet<String>,
    ) -> Option<StalePinRefusal> {
        let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
        for tok in keyed.iter().flatten() {
            let Some(atom) = parse_dep_atom(tok, "rebuild_scan_holdback") else {
                continue;
            };
            if atom.blocker != portage_dep::Blocker::None
                || atom.slot_operator == Some(portage_dep::SlotOperator::Equals)
            {
                continue;
            }
            let atom_cp = (atom.category.clone(), atom.package.clone());
            let Some((final_version, final_slot, final_sub)) = self.run_move(&atom_cp) else {
                continue;
            };
            // An `||` group with an arm off the provider can be met without it, so
            // its recorded arm holds nothing back; the tree decides the rebuild.
            if !tree_route_atoms(&texts, use_flags, &atom_cp).contains(tok) {
                continue;
            }
            let final_cand = format!(
                // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                "{}/{}-{final_version}:{final_slot}/{final_sub}",
                atom.category, atom.package
            );
            let stripped = portage_dep::without_use(tok).to_string();
            if portage_dep::match_from_list(&stripped, &[final_cand.as_str()])
                .is_none_or(|m| m.is_empty())
            {
                return Some(StalePinRefusal {
                    consumer: pkg.cpv(),
                    atom: tok.clone(),
                    provider: format!("{}/{}-{final_version}", atom.category, atom.package),
                    no_ebuild: false,
                    tree_pin: false,
                });
            }
        }
        None
    }

    /// The atom of the consumer's tree ebuild that rejects the provider
    /// version the run leaves behind on one of `edges`, as a refusal. Each
    /// `||` group counts through its chosen arm only.
    fn tree_held_back(
        &self,
        pkg: &InstalledPackage,
        stale_keys: &[&str],
        edges: &[StaleEdge],
    ) -> Option<StalePinRefusal> {
        let live = live_metadata_for_installed(
            self.gate.repos,
            self.root,
            &pkg.category,
            &pkg.package,
            &pkg.version,
        )?;
        let use_flags =
            read_vdb_flag_set(self.root, &pkg.category, &pkg.package, &pkg.version, "USE");
        let atoms: Vec<String> = stale_keys
            .iter()
            .flat_map(|key| {
                selected_parent_atoms(
                    live.get(*key).map(String::as_str).unwrap_or_default(),
                    self.root,
                    self.entries,
                    &use_flags,
                )
            })
            .collect();
        edges.iter().find_map(|edge| {
            atoms.iter().find_map(|tok| {
                let atom = parse_dep_atom(tok, "rebuild_scan_tree_pin")?;
                let on_provider = atom.blocker == portage_dep::Blocker::None
                    && (atom.category.clone(), atom.package.clone()) == edge.provider_cp;
                let rejects = on_provider
                    && portage_dep::match_from_list(
                        portage_dep::without_use(tok),
                        &[edge.cand.as_str()],
                    )
                    .is_none_or(|m| m.is_empty());
                rejects.then(|| StalePinRefusal {
                    consumer: pkg.cpv(),
                    atom: tok.clone(),
                    provider: format!(
                        "{}/{}-{}",
                        edge.provider_cp.0, edge.provider_cp.1, edge.final_version
                    ),
                    no_ebuild: false,
                    tree_pin: true,
                })
            })
        })
    }

    /// Whether the replacement's own atoms, some replacement parent, the
    /// tree and every veto parent all let the stale pin on `edge` be repaired.
    fn repairable(
        &self,
        pkg: &InstalledPackage,
        stale_keys: &[&str],
        edge: &StaleEdge,
        scheduled: &BTreeSet<(String, String)>,
    ) -> bool {
        let consumer = (&pkg.category[..], &pkg.package[..], &pkg.slot[..]);
        let cp = (pkg.category.clone(), pkg.package.clone());
        // A provider that replaces its installed slot cannot stay for the consumer, so a
        // consumer whose ebuild rejects the candidate is still scheduled: the next pass
        // meets its pin and holds the provider back. Only a fresh slot lets the
        // consumer's ebuild veto the rebuild.
        let replaces_installed_slot = self
            .installed_by_cp
            .get(&edge.provider_cp)
            .is_some_and(|insts| insts.iter().any(|(_, slot)| *slot == edge.final_slot));
        (replaces_installed_slot
            || replacement_accepts(ReplacementAcceptsArgs {
                root: self.root,
                config: self.config,
                pkg,
                dep_keys: stale_keys,
                provider_cp: &edge.provider_cp,
                cand: &edge.cand,
                gate: self.gate,
                entries: self.entries,
            }))
            && replacement_parent_accepts(ReplacementParentAcceptsArgs {
                config: self.config,
                consumer,
                dep_keys: stale_keys,
                provider: (&edge.provider_cp.0, &edge.provider_cp.1),
                candidate: &edge.cand,
                gate: self.gate,
            })
            && replacement_names_provider(ReplacementNamesProviderArgs {
                gate: self.gate,
                config: self.config,
                root: self.root,
                entries: self.entries,
                consumer,
                dep_keys: stale_keys,
                provider_cp: &edge.provider_cp,
            })
            && !probe_refused(
                self.probe_parents,
                scheduled,
                &edge.provider_cp,
                &edge.cand,
                &cp,
            )
    }

    /// Display pairs for the surviving pins that change version: the provider
    /// whose move caused the rebuild, against the consumer version the plan
    /// installs. An already-stale binding whose provider stays put gets none.
    fn file_pairs(
        &self,
        pkg: &InstalledPackage,
        cp: &(String, String),
        surviving: &[&StaleEdge],
        abi_rebuilds: &mut Vec<(String, String)>,
    ) {
        let consumer_cpv = self
            .entries
            .iter()
            .find(|e| {
                e.category == cp.0
                    && e.package == cp.1
                    && e.slot.as_deref() == Some(pkg.slot.as_str())
            })
            .and_then(|e| merge_bound_version(&e.outcome))
            .map_or_else(
                || pkg.cpv(),
                |version| format!("{}/{}-{version}", cp.0, cp.1),
            );
        for edge in surviving {
            let installed_version = self
                .installed_by_cp
                .get(&edge.provider_cp)
                .and_then(|insts| {
                    insts
                        .iter()
                        .find(|(_, s)| *s == edge.final_slot)
                        .map(|(v, _)| v)
                });
            if installed_version != Some(&edge.final_version) {
                let display = format!(
                    "{}/{}-{}",
                    edge.provider_cp.0, edge.provider_cp.1, edge.final_version
                );
                abi_rebuilds.push((display, consumer_cpv.clone()));
            }
        }
    }
}

/// The stale-pin arm for one installed consumer: a kept consumer whose
/// recorded `:slot/sub-slot=` no longer matches the provider version the run
/// leaves behind is scheduled for a rebuild, unless a recorded versioned pin
/// forbids that version (refused by name).
fn stale_pin_for_consumer(
    ctx: &StalePinCtx<'_>,
    pkg: &InstalledPackage,
    cp: &(String, String),
    merging: bool,
    out: &mut StalePinOut<'_>,
) {
    // Without --update only a consumer outside the walk fires; re-emitting
    // the pair for an already-scheduled consumer is scope-free.
    if !ctx.update
        && (ctx.walked_installed.contains(cp) || ctx.scope.unwrap_or(ctx.reachable).contains(cp))
        && !out.scheduled.contains(cp)
    {
        return;
    }
    let root = ctx.root;
    let use_flags = read_vdb_flag_set(root, &pkg.category, &pkg.package, &pkg.version, "USE");
    // Build-time keys count only for a walked consumer that can build from source.
    let mut stale_keys: Vec<&str> = vec!["RDEPEND", "PDEPEND", "IDEPEND"];
    if ctx.walked.contains(cp) && (ctx.with_bdeps || !ctx.usepkg) {
        stale_keys.extend(["DEPEND", "BDEPEND"]);
    }
    let texts: Vec<String> = stale_keys
        .iter()
        .map(|key| read_vdb_string(root, &pkg.category, &pkg.package, &pkg.version, key))
        .collect();
    let keyed: Vec<Vec<String>> = texts
        .iter()
        .map(|text| selected_parent_atoms(text, root, ctx.entries, &use_flags))
        .collect();
    let edges = ctx.stale_edges(&keyed);
    if edges.is_empty() {
        return;
    }
    // A consumer the run does not walk and whose every needed library is still
    // provided keeps working: the stale binding is not worth a rebuild.
    if ctx.libraries_still_provided(pkg) {
        return;
    }
    // A consumer with no visible ebuild in its slot cannot be rebuilt: it is named.
    if ctx
        .gate
        .repo_candidates(&pkg.category, &pkg.package)
        .ok()
        .is_none_or(|cands| {
            !cands.iter().any(|c| {
                c.slot == pkg.slot && is_visible(c, &pkg.category, &pkg.package, ctx.config)
            })
        })
    {
        let edge = &edges[0];
        if !merging {
            out.refused.push(StalePinRefusal {
                consumer: pkg.cpv(),
                atom: edge.atom.clone(),
                provider: format!(
                    "{}/{}-{}",
                    edge.provider_cp.0, edge.provider_cp.1, edge.final_version
                ),
                no_ebuild: true,
                tree_pin: false,
            });
        }
        return;
    }
    if let Some(refusal) = ctx.held_back(pkg, &keyed, &texts, &use_flags) {
        if !merging {
            out.refused.push(refusal);
        }
        return;
    }
    if ctx.tree_pin_refuses
        && let Some(refusal) = ctx.tree_held_back(pkg, &stale_keys, &edges)
    {
        if !merging {
            out.refused.push(refusal);
        }
        return;
    }
    let surviving: Vec<&StaleEdge> = edges
        .iter()
        .filter(|edge| ctx.repairable(pkg, &stale_keys, edge, out.scheduled))
        .collect();
    if surviving.is_empty() {
        return;
    }
    ctx.file_pairs(pkg, cp, &surviving, out.abi_rebuilds);
    out.slots.add(cp, &pkg.slot);
    out.scheduled.insert(cp.clone());
}

/// Whether any replacement ebuild for the consumer names the provider in an
/// atom its *current* effective USE selects. A rebuild re-records the live
/// dependencies, so a tree that no longer names the provider has nothing stale
/// to repair.
fn replacement_names_provider(args: ReplacementNamesProviderArgs<'_>) -> bool {
    let ReplacementNamesProviderArgs {
        gate,
        config,
        root,
        entries,
        consumer,
        dep_keys,
        provider_cp,
    } = args;
    let (category, package, slot) = consumer;
    let Ok(cands) = gate.repo_candidates(category, package) else {
        return false;
    };
    cands
        .iter()
        .filter(|c| c.source == CandidateSource::Ebuild && c.slot == slot)
        .any(|c| {
            let Ok(meta) = repo_aux_metadata(
                &c.repo_location,
                category,
                &format!("{package}-{}", c.version),
            ) else {
                return false;
            };
            let cand_str = c.match_str(category, package);
            let use_flags = effective_use_flags_uncached(EffectiveUseFlagsUncachedArgs {
                config,
                iuse: meta.get("IUSE").map(String::as_str).unwrap_or_default(),
                keywords: &c.keywords,
                candidate_str: &cand_str,
                build_id: c.build_id.as_deref(),
                category,
                package,
                eapi: meta.get("EAPI").map(String::as_str).unwrap_or(""),
                masked_use: meta.get("MASKED_USE").map(String::as_str).unwrap_or(""),
                restrict: meta.get("RESTRICT").map(String::as_str).unwrap_or(""),
                properties: meta.get("PROPERTIES").map(String::as_str).unwrap_or(""),
            });
            dep_keys
                .iter()
                .flat_map(|key| {
                    selected_parent_atoms(
                        meta.get(*key).map(String::as_str).unwrap_or(""),
                        root,
                        entries,
                        &use_flags,
                    )
                })
                .any(|tok| {
                    parse_dep_atom(&tok, "rebuild_scan_names").is_some_and(|a| {
                        a.blocker == portage_dep::Blocker::None
                            && a.category == provider_cp.0
                            && a.package == provider_cp.1
                    })
                })
        })
}

/// Arguments of [`replacement_names_provider`].
struct ReplacementNamesProviderArgs<'a> {
    gate: CategoryGate<'a>,
    config: &'a portage_profile::Config,
    root: &'a Path,
    entries: &'a [GraphEntry],
    consumer: (&'a str, &'a str, &'a str),
    dep_keys: &'a [&'a str],
    provider_cp: &'a (String, String),
}

/// Borrowed inputs of [`slot_op_edge_for_atom`].
struct SlotOpEdgeCtx<'a> {
    same_slot_scope: bool,
    new_slot_scope: bool,
    new_slot: &'a HashMap<(String, String), (String, String, String)>,
    real_move: &'a HashMap<(String, String), (String, String, String)>,
    kept: &'a HashSet<(String, String)>,
    new_slot_fresh: &'a HashMap<(String, String), (String, String, String)>,
    update: bool,
    greedy_cps: &'a HashSet<(String, String)>,
    installed_by_cp: &'a HashMap<(String, String), Vec<(String, String)>>,
    revision_memo: &'a mut HashMap<((String, String), String), bool>,
    config: &'a portage_profile::Config,
    root: &'a Path,
    top_level_atoms: &'a HashSet<String>,
    top_level_cps: &'a HashSet<(String, String)>,
    pkg: &'a InstalledPackage,
    dep_keys: &'a [&'a str],
    probe_parents: &'a HashMap<(String, String), Vec<ProbeParent>>,
    scheduled: &'a BTreeSet<(String, String)>,
    cp: &'a (String, String),
    gate: CategoryGate<'a>,
}

/// The slot-operator edge one dependency atom of an installed consumer gives:
/// (display `provider_cpv`, provider cp, fresh candidate, same-slot arm).
fn slot_op_edge_for_atom(
    atom: portage_dep::Atom,
    ctx: SlotOpEdgeCtx<'_>,
) -> Option<(String, (String, String), String, bool)> {
    let SlotOpEdgeCtx {
        same_slot_scope,
        new_slot_scope,
        new_slot,
        real_move,
        kept,
        new_slot_fresh,
        update,
        greedy_cps,
        installed_by_cp,
        revision_memo,
        config,
        root,
        top_level_atoms,
        top_level_cps,
        pkg,
        dep_keys,
        probe_parents,
        scheduled,
        cp,
        gate,
    } = ctx;
    if atom.slot_operator != Some(portage_dep::SlotOperator::Equals) {
        return None;
    }
    let (a_slot, a_sub) = (atom.slot.as_deref()?, atom.sub_slot.as_deref()?);
    let provider_cp = (atom.category.clone(), atom.package.clone());
    // A provider that keeps its sub-slot changes nothing: an older stale
    // binding is left to the stale-pin arm.
    if same_slot_scope && !kept.contains(&provider_cp) {
        let (n_ver, n_slot, n_sub) = new_slot.get(&provider_cp)?;
        // A missed-update entry covers only the holders of the new
        // sub-slot; a holder of the replaced one is stale against the
        // genuine move.
        let (n_ver, n_slot, n_sub) = match real_move.get(&provider_cp) {
            Some(real) if a_slot == real.1 && a_sub == n_sub && a_sub != real.2 => {
                (&real.0, &real.1, &real.2)
            }
            _ => (n_ver, n_slot, n_sub),
        };
        if a_slot == n_slot && a_sub != n_sub {
            let display = format!("{}/{}-{n_ver}", atom.category, atom.package);
            let cand = format!(
                // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                "{}/{}-{n_ver}:{n_slot}/{n_sub}",
                atom.category, atom.package
            );
            return Some((display, provider_cp, cand, true));
        }
    }
    // New-slot arm: an installed consumer whose built `:S/SS=`
    // dep is bound to a slot the provider no longer occupies
    // rebuilds against the fresh slot. First acceptable
    // candidate wins, gates and refusal per candidate.
    if new_slot_scope {
        // A greedy request-argument pin on the bound slot
        // refuses the whole edge; same-slot candidates match
        // `P:S` trivially. The pin needs a multi-slot request
        // atom and must survive the greedy revision with
        // blocker lookahead.
        if update
            && greedy_cps.contains(&provider_cp)
            && let Some((high_slot, high_ver)) = highest_visible_slot(gate, &provider_cp)
            && high_slot.as_str() != a_slot
            && installed_by_cp.get(&provider_cp).is_some_and(|insts| {
                insts
                    .iter()
                    .filter(|(_, s)| *s == a_slot)
                    .map(|(v, _)| v)
                    .max_by(|a, b| vercmp_ordering(a, b))
                    .is_some_and(|best| vercmp_ordering(&high_ver, best) == Ordering::Greater)
            })
            && *revision_memo
                .entry((provider_cp.clone(), a_slot.to_string()))
                .or_insert_with(|| greedy_pin_survives_revision(gate, config, &provider_cp, a_slot))
        {
            return None;
        }
        let mut cands: Vec<(&String, &String, &String)> = Vec::new();
        if let Some(fresh) = new_slot_fresh.get(&provider_cp) {
            cands.push((&fresh.0, &fresh.1, &fresh.2));
        }
        if let Some(other) = new_slot.get(&provider_cp) {
            cands.push((&other.0, &other.1, &other.2));
        }
        // An installed provider instance in another slot that an
        // argument names is a probe candidate the argument
        // itself accepts.
        let arg_installed: Vec<(String, String, String)> =
            installed_refs(root, &provider_cp.0, &provider_cp.1)
                .into_iter()
                .filter(|r| r.slot != a_slot)
                .filter(|r| {
                    let s = format!(
                        // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                        "{}/{}-{}:{}",
                        provider_cp.0, provider_cp.1, r.version, r.slot
                    );
                    top_level_atoms.iter().any(|t| {
                        portage_dep::match_from_list(t, &[s.as_str()])
                            .is_some_and(|m| !m.is_empty())
                    })
                })
                .map(|r| (r.version, r.slot, r.sub_slot))
                .collect();
        for (v, sl, sub) in &arg_installed {
            cands.push((v, sl, sub));
        }
        // The probe also ranges over every available package,
        // not just scheduled entries. Ebuilds only, visible
        // ones only, highest first; already-installed
        // versions are not updates.
        let tree = gate.repo_candidates(&provider_cp.0, &provider_cp.1).ok();
        if let Some(tree) = tree.as_deref() {
            let installed_versions: HashSet<&String> = installed_by_cp
                .get(&provider_cp)
                .map(|insts| insts.iter().map(|(v, _)| v).collect())
                .unwrap_or_default();
            let mut avail: Vec<(&String, &String, &String)> = tree
                .iter()
                .filter(|c| c.source == CandidateSource::Ebuild)
                .filter(|c| !installed_versions.contains(&c.version))
                .filter(|c| {
                    ebuild_visible_at(gate, &provider_cp.0, &provider_cp.1, &c.version, config)
                })
                .map(|c| (&c.version, &c.slot, &c.sub_slot))
                .collect();
            avail.sort_by(|a, b| vercmp_ordering(a.0, b.0).reverse());
            for a in avail {
                if !cands.contains(&a) {
                    cands.push(a);
                }
            }
        }
        for (c_ver, c_slot, c_sub) in cands {
            if *c_slot == a_slot {
                continue;
            }
            // An installed provider instance must sit in the
            // bound slot, else there is nothing to update
            // away from.
            let Some(old_ver) = installed_by_cp
                .get(&provider_cp)?
                .iter()
                .find_map(|(version, slot)| (*slot == a_slot).then(|| version.clone()))
            else {
                continue;
            };
            // Higher version only; equal versions (a slot move
            // without a revbump) probe.
            if vercmp_ordering(c_ver, &old_ver) == Ordering::Less {
                continue;
            }
            // `--update`, or the provider itself is directly
            // requested.
            if !update && !top_level_cps.contains(&provider_cp) {
                continue;
            }
            // With no visible tree candidate the forced reinstall
            // would dead-end.
            if gate
                .repo_candidates(&pkg.category, &pkg.package)
                .ok()
                .is_none_or(|cands| cands.is_empty())
            {
                continue;
            }
            let display = format!("{}/{}-{c_ver}", atom.category, atom.package);
            let cand = format!(
                // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                "{}/{}-{c_ver}:{c_slot}/{c_sub}",
                atom.category, atom.package
            );
            // A replacement parent whose own atom accepts the
            // new slot must exist.
            if !replacement_parent_accepts(ReplacementParentAcceptsArgs {
                gate,
                config,
                consumer: (&pkg.category, &pkg.package, &pkg.slot),
                dep_keys,
                provider: (&atom.category, &atom.package),
                candidate: &cand,
            }) {
                continue;
            }
            if probe_refused(probe_parents, scheduled, &provider_cp, &cand, cp) {
                continue;
            }
            return Some((display, provider_cp, cand, false));
        }
        return None;
    }
    None
}
