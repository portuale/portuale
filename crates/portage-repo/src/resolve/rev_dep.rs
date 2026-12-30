//! Constraints that installed reverse dependencies put on an upgrade.

use crate::*;
use std::ops::ControlFlow;

/// Whether `atom` is a **built** slot-operator atom (`cat/pkg:S/SS=`).
/// Slot dropped textually (equivalent); `[use-dep]` dropped too (allow-only).
// Portage: depgraph.py, _slot_operator_check_reverse_dependencies
pub(crate) fn is_built_slot_op(atom: &portage_dep::Atom) -> bool {
    atom.slot_operator == Some(portage_dep::SlotOperator::Equals)
        && atom.slot.is_some()
        && atom.sub_slot.is_some()
}

/// Whether a new miss atom supersedes the disclosed one for the same `cat/pkg`:
/// a live slot-operator atom wins over a recorded built one. Scoped to that
/// pair; every other combination keeps first-wins.
pub(crate) fn live_miss_atom_supersedes(recorded: &str, candidate: &str) -> bool {
    let recorded_built = parse_dep_atom(recorded, "rev_dep").is_some_and(|a| is_built_slot_op(&a));
    if !recorded_built {
        return false;
    }
    if let Some(new) = parse_dep_atom(candidate, "rev_dep") {
        return new.slot_operator.is_some() && !is_built_slot_op(&new);
    }
    // The bare suffix form (`<cat/pkg-2:=`) never parses here but is always
    // live; strip a trailing `[use]` group first.
    let bare = match candidate.rfind('[') {
        Some(i) if candidate.ends_with(']') => &candidate[..i],
        _ => candidate,
    };
    bare.ends_with(":=")
}

pub(crate) fn reverse_dep_constraint_atom(atom_str: &str, atom: &portage_dep::Atom) -> String {
    let head = atom_str.split('[').next().unwrap_or(atom_str);
    if is_built_slot_op(atom) {
        head.split(':').next().unwrap_or(head).to_string()
    } else {
        head.to_string()
    }
}

/// Portage `Atom.with_slot("=")`: a built atom's `:S/SS=` binding relaxes to
/// bare `:=` (rebuild, never withhold). Non-built/unparseable returns verbatim.
// Portage: depgraph.py, _slot_operator_check_reverse_dependencies
pub(crate) fn relax_built_slot_operator_atom(atom_str: &str) -> String {
    // drop-ok: unparseable atom returned verbatim, not dropped
    let Some(atom) = portage_dep::parse_atom(atom_str) else {
        return atom_str.to_string();
    };
    if !is_built_slot_op(&atom) {
        return atom_str.to_string();
    }
    // Both slots are guaranteed present, so the needle occurs verbatim.
    let needle = format!(
        ":{}/{}=",
        atom.slot.as_deref().unwrap_or_default(),
        atom.sub_slot.as_deref().unwrap_or_default()
    );
    match atom_str.find(&needle) {
        Some(idx) => format!("{}:={}", &atom_str[..idx], &atom_str[idx + needle.len()..]),
        None => atom_str.to_string(),
    }
}

/// Whether an installed-settling edge's atom is a slot-operator rebuild trigger
/// (a built atom accepting the resolved merge once relaxed) rather than a slot
/// conflict. A version veto still records normally; unparseable never triggers.
// Portage: depgraph.py, _minimize_children (update probe)
pub(crate) fn built_slot_operator_rebuild_trigger(atom_str: &str, existing_str: &str) -> bool {
    let Some(atom) = parse_dep_atom(atom_str, "rev_dep") else {
        return false;
    };
    if !is_built_slot_op(&atom) {
        return false;
    }
    let relaxed = relax_built_slot_operator_atom(atom_str);
    portage_dep::match_from_list(&relaxed, &[existing_str]).is_some_and(|m| !m.is_empty())
}

/// One installed consumer's recorded atom broken by this pass's upgrade, with
/// the consumer attached (Portage's nomerge node, as a triple).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RevDepPin {
    /// The upgraded `category/package`.
    pub(crate) cp: (String, String),
    /// The consumer's recorded atom, normalised by
    /// `reverse_dep_constraint_atom`.
    pub(crate) atom: String,
    /// Verbatim text (with `[use]` deps), for notices only.
    pub(crate) raw_atom: String,
    /// Built `:S/SS=` atoms the consumer recorded against `cp`, verbatim.
    /// Never constrains (the stripped `atom` does that); only the
    /// skip-block printer renders them, one extra parent row each.
    pub(crate) built_render: Vec<String>,
    /// The installed consumer `(category, package, version)`.
    pub(crate) consumer: (String, String, String),
    /// Filed through the leg-(a) holder-open branch (bare demoter +
    /// installed, tree-present requirers carry the pin): applies before the
    /// seed feed, which would otherwise discard it.
    pub(crate) holder_open: bool,
}

/// Whether `pin.atom` was stripped from a built `:S/SS=` atom (its verbatim
/// form is then one of `pin.built_render`).
pub(crate) fn pin_from_built_atom(pin: &RevDepPin) -> bool {
    let head = pin.raw_atom.split('[').next().unwrap_or(&pin.raw_atom);
    parse_dep_atom(head, "rev_dep").is_some_and(|a| is_built_slot_op(&a))
        && pin.built_render.iter().any(|b| b == head)
}

/// Arguments of [`rev_dep_pin_holdable`].
pub(crate) struct RevDepPinHoldableArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) cp: &'a (String, String),
    pub(crate) pin: &'a str,
    pub(crate) pin_slot: Option<&'a str>,
    pub(crate) upgraded_slots: &'a std::collections::HashSet<String>,
    pub(crate) hard_atoms: &'a [String],
    pub(crate) gate: CategoryGate<'a>,
}

/// Whether `pin` on `cp` still holds alongside every hard requirement. A
/// jointly-unsatisfiable pin is DROPPED (Portage merges anyway). Per-slot;
/// unparseable or candidate-less falls back to enforcing.
// Portage: depgraph.py, _select_pkg_highest_available (whole atom set)
pub(crate) fn rev_dep_pin_holdable(args: RevDepPinHoldableArgs<'_>) -> bool {
    let RevDepPinHoldableArgs {
        root,
        cp,
        pin,
        pin_slot,
        upgraded_slots,
        hard_atoms,
        gate,
    } = args;
    // drop-ok: enforce
    if portage_dep::parse_atom(pin).is_none() {
        return true;
    }
    // An unparseable hard atom cannot constrain anything: enforce.
    let mut hard_parsed: Vec<(&str, portage_dep::Atom)> = Vec::new();
    for h in hard_atoms {
        // drop-ok: enforce
        match portage_dep::parse_atom(h) {
            Some(a) => hard_parsed.push((h.as_str(), a)),
            None => return true,
        }
    }
    let Ok(cands) = gate.repo_candidates(&cp.0, &cp.1) else {
        return true;
    };
    let constrained: Vec<&String> = upgraded_slots
        .iter()
        .filter(|s| pin_slot.is_none_or(|ps| ps == *s))
        .collect();
    if constrained.is_empty() {
        return true;
    }
    let matches = |atom: &str, cpv: &str| {
        portage_dep::match_from_list(atom, &[cpv]).is_some_and(|m| !m.is_empty())
    };
    constrained.iter().any(|slot| {
        let repo_cands: Vec<String> = cands
            .iter()
            .filter(|c| &c.slot == *slot)
            .map(|c| c.match_str(&cp.0, &cp.1))
            .collect();
        // Installed instances count too (withholding keeps them).
        let inst_cands: Vec<String> = all_installed_packages(root)
            .iter()
            .filter(|p| p.category == cp.0 && p.package == cp.1)
            .filter_map(|p| {
                let (inst_slot, inst_sub) =
                    read_vdb_slot(root, &p.category, &p.package, &p.version);
                (inst_slot == **slot).then(|| {
                    format!(
                        // match-str-ok: installed side (inst_slot/installed_pkg_repo), not a Candidate
                        "{}/{}-{}:{}/{}::{}",
                        p.category,
                        p.package,
                        p.version,
                        inst_slot,
                        inst_sub,
                        installed_pkg_repo(root, &p.category, &p.package, &p.version)
                    )
                })
            })
            .collect();
        // A hard atom that only another slot can meet asks nothing of this one.
        let asked: Vec<&str> = hard_parsed
            .iter()
            .filter(|(text, h)| match h.slot.as_deref() {
                Some(named) => named == slot.as_str(),
                None => {
                    repo_cands
                        .iter()
                        .chain(&inst_cands)
                        .any(|s| matches(text, s))
                        || !cands
                            .iter()
                            .any(|c| matches(text, &c.match_str(&cp.0, &cp.1)))
                }
            })
            .map(|(text, _)| *text)
            .collect();
        let holds_for = |cands: &[String]| {
            cands
                .iter()
                .any(|s| matches(pin, s) && asked.iter().all(|text| matches(text, s)))
        };
        holds_for(&repo_cands) || holds_for(&inst_cands)
    })
}

/// Whether a dep key is build-time: Portage empties those keys for built
/// packages, so only build-time pins are unconditionally ignorable.
pub(crate) fn is_build_time_dep_key(key: impl AsRef<str>) -> bool {
    matches!(key.as_ref(), "DEPEND" | "BDEPEND")
}

/// The dependency atoms an **installed** package records against a package this
/// run wants to upgrade, which that upgrade would break. The vdb is scanned
/// directly (no nomerge nodes); only `reachable` or in-graph consumers survive
/// as ordinary `slot_constraints`. Only upgrades/downgrades and slot-changing
/// reinstalls are checked; jointly-unsatisfiable pins return in `dropped`
/// for the residual report (see `rev_dep_pin_holdable`). Returns `(enforced,
/// dropped)`, sorted and deduped; empty when nothing is being upgraded.
// Portage: depgraph.py, _complete_graph / _slot_operator_check_reverse_dependencies
/// A same-version USE-change reinstall's decided merge state (candidate string,
/// effective USE, declared IUSE) for the USE-break check.
pub(crate) struct UseBreakSource {
    pub(crate) candidate: String,
    pub(crate) merge_use: HashSet<String>,
    pub(crate) merge_iuse: HashSet<String>,
    /// A same-version reinstall that the installed instance can stand in for
    /// (not asked for by name, or the run is selective): only
    /// dependencies pull it, and the installed instance meets those too, so holding
    /// the reinstall back resolves the break (Portage removes the merge instance).
    // Portage: depgraph.py, _solve_non_slot_operator_slot_conflicts
    pub(crate) reinstall: bool,
}

/// The decided merge USE/IUSE for `category/package-version`. `None` when no
/// readable candidate exists; callers fall back to ignoring USE.
pub(crate) fn merge_use_state(
    gate: CategoryGate<'_>,
    config: &portage_profile::Config,
    category: &str,
    package: &str,
    version: &str,
) -> Option<(HashSet<String>, HashSet<String>)> {
    let cands = gate.repo_candidates(category, package).ok()?;
    let cand = cands.iter().find(|c| c.version == version)?;
    let (iuse, use_flags) = candidate_iuse_and_use(cand, category, package, config)?;
    Some(((*use_flags).clone(), iuse))
}

/// Arguments of [`merge_use_changed_vs_installed`].
pub(crate) struct MergeUseChangedVsInstalledArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    /// The installed version whose vdb flags the merge is compared with.
    pub(crate) installed_version: &'a str,
    pub(crate) gate: CategoryGate<'a>,
}

/// Portage's USE-change trigger: merge IUSE or enabled-USE∩IUSE differs from
/// the installed instance's, independent of `--newuse`. `None` when unreadable.
// Portage: depgraph.py, _complete_graph (complete_if_new_use)
pub(crate) fn merge_use_changed_vs_installed(
    args: MergeUseChangedVsInstalledArgs<'_>,
) -> Option<bool> {
    let MergeUseChangedVsInstalledArgs {
        root,
        config,
        category,
        package,
        version,
        installed_version,
        gate,
    } = args;
    let (merge_use, merge_iuse) = merge_use_state(gate, config, category, package, version)?;
    let inst_use = read_vdb_flag_set(root, category, package, installed_version, "USE");
    let inst_iuse = read_vdb_flag_set(root, category, package, installed_version, "IUSE");
    if merge_iuse != inst_iuse {
        return Some(true);
    }
    let merge_enabled: HashSet<&String> = merge_use.intersection(&merge_iuse).collect();
    let inst_enabled: HashSet<&String> = inst_use.intersection(&inst_iuse).collect();
    Some(merge_enabled != inst_enabled)
}
/// Arguments of [`reverse_dependency_constraints`].
pub(crate) struct ReverseDependencyConstraintsArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) with_bdeps: bool,
    pub(crate) excluded: &'a [String],
    pub(crate) hard_want: &'a HashMap<(String, String), Vec<String>>,
    pub(crate) reachable: &'a HashSet<(String, String)>,
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) top_level_cps: &'a HashSet<(String, String)>,
    pub(crate) world_reachable: &'a HashSet<(String, String)>,
    /// The required sets' installed closure for the report-only parent rows;
    /// empty when the run has no seeds at all (unit tests, no CLI world).
    pub(crate) report_reachable: &'a HashSet<(String, String)>,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) complete: bool,
    /// Portage entered complete mode in this pass: the `||` of a consumer the walk did
    /// not recurse into is evaluated only then.
    pub(crate) portage_complete: bool,
    /// The installed packages the walk recursed into, with the atoms its `||` groups chose.
    pub(crate) installed_walked: &'a InstalledWalked,
    pub(crate) update: bool,
    /// `selective` as `_want_installed_pkg` reads it: `--emptytree` already removed.
    pub(crate) selective: bool,
    pub(crate) backtrack_allowed: bool,
    /// The argument atoms (command line), for `_want_installed_pkg`.
    pub(crate) arg_atoms: &'a [String],
    pub(crate) root_deps_running_root: Option<&'a Path>,
    pub(crate) gate: CategoryGate<'a>,
}

/// (constrained cp, pin atom, pinning consumer) already emitted this pass.
type SeenPin = ((String, String), String, (String, String, String));

/// (upgraded `cat/pkg`, pinning consumer) -> verbatim built `:S/SS=` atoms
/// that consumer recorded against it, seen while scanning this pass.
type BuiltSeenMap = HashMap<((String, String), (String, String, String)), Vec<String>>;

/// Per-scan answers of the `or_selected` gate. Every input but the key is
/// constant across one scan, so atoms sharing a key share the answer: the
/// holder lookup walks every installed package, and a kept virtual's arms
/// repeat the same pin text dozens of times.
#[derive(Default)]
pub(crate) struct OrSelectedMemo {
    /// [`holder_enforce_open`] by `(pin cp, pin text, raw text)`.
    holder_open: HashMap<((String, String), String, String), bool>,
    /// [`merge_version_forced`] by `(cp, merge version)`.
    forced: HashMap<((String, String), String), bool>,
}

/// (`cat/pkg`, slot) -> the candidate string this run would install, and whether it changes the slot.
type UpgradingMap = HashMap<((String, String), String), (String, bool)>;

/// The empty reverse-dependency want list shared by every consumer without one.
static EMPTY_WANT: Vec<String> = Vec::new();

#[cfg(test)]
pub(crate) fn reverse_dependency_constraints(
    args: ReverseDependencyConstraintsArgs<'_>,
) -> (Vec<RevDepPin>, Vec<RevDepPin>) {
    let (enforced, dropped, _report) = reverse_dependency_constraints_reported(args);
    (enforced, dropped)
}

/// [`reverse_dependency_constraints`] plus the report-only parent rows: atoms
/// Portage's missed-update tail records as parents of the skipped version
/// without making them constraints (`depgraph.py:2107-2121`).
#[cfg(test)]
pub(crate) fn reverse_dependency_constraints_reported(
    args: ReverseDependencyConstraintsArgs<'_>,
) -> (Vec<RevDepPin>, Vec<RevDepPin>, Vec<RevDepPin>) {
    let (enforced, dropped, report, _) = reverse_dependency_scan(args);
    (enforced, dropped, report)
}

/// [`reverse_dependency_constraints_reported`] plus the `||` arms in-scope installed
/// consumers select that the merge satisfies: parent atoms of the merge-bound
/// instance.
// Portage: depgraph.py, _add_parent_atom (via _add_dep)
pub(crate) fn reverse_dependency_scan(
    args: ReverseDependencyConstraintsArgs<'_>,
) -> (
    Vec<RevDepPin>,
    Vec<RevDepPin>,
    Vec<RevDepPin>,
    Vec<RevDepPin>,
) {
    let ReverseDependencyConstraintsArgs {
        root,
        entries,
        with_bdeps,
        excluded,
        hard_want,
        reachable,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        top_level_cps,
        world_reachable,
        report_reachable,
        config,
        complete,
        portage_complete,
        installed_walked,
        update,
        selective,
        backtrack_allowed,
        arg_atoms,
        root_deps_running_root,
        gate,
    } = args;
    let ReverseScanTargets {
        upgrading,
        being_replaced,
        already_installed_top_level,
        being_removed,
        graph_cps,
        use_breaks,
    } = collect_reverse_scan_targets(CollectReverseScanTargetsArgs {
        root,
        entries,
        complete,
        selective,
        top_level_cps,
        config,
        gate,
    });
    if upgrading.is_empty() && use_breaks.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    }

    // No `DEPEND`/`BDEPEND` parent atoms from built packages unless `--with-bdeps`.
    let dep_keys: &[&str] = if with_bdeps {
        &["RDEPEND", "IDEPEND", "PDEPEND", "DEPEND", "BDEPEND"]
    } else {
        &["RDEPEND", "IDEPEND", "PDEPEND"]
    };

    let mut enforced: Vec<RevDepPin> = Vec::new();
    let mut dropped: Vec<RevDepPin> = Vec::new();
    let mut report: Vec<RevDepPin> = Vec::new();
    let mut merge_parents: Vec<RevDepPin> = Vec::new();
    // Per-pass `Effective`-layer cache (one overlay per instance).
    let meta_memo: MetaMemo = HashMap::new();
    let or_scan = OrScan {
        portage_complete,
        installed_walked,
        update,
        selective,
        backtrack_allowed,
        excluded,
        arg_atoms,
        root_deps_running_root,
        post_merge: PostMergeSet::build(root, entries),
    };
    let scope = ConsumerScope {
        being_replaced: &being_replaced,
        being_removed: &being_removed,
        reachable,
        graph_cps: &graph_cps,
        already_installed_top_level: &already_installed_top_level,
        world_reachable,
        excluded,
    };
    let report_scope = ConsumerScope {
        being_replaced: &being_replaced,
        being_removed: &being_removed,
        reachable: report_reachable,
        graph_cps: &graph_cps,
        already_installed_top_level: &already_installed_top_level,
        world_reachable,
        excluded,
    };
    let with_report_rows = portage_complete && !report_reachable.is_empty();
    let virt_selected = collect_virt_selected(CollectVirtSelectedArgs {
        root,
        entries,
        scope: &scope,
        or_scan: &or_scan,
        config,
        gate,
        dep_keys,
        dynamic_deps,
        ignore_built_slot_operator_deps,
    });
    let parts = scan_installed_consumers(ScanInstalledConsumersArgs {
        root,
        scope: &scope,
        report_scope: &report_scope,
        with_report_rows,
        or_scan: &or_scan,
        entries,
        config,
        dep_keys,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        meta_memo: &meta_memo,
        upgrading: &upgrading,
        use_breaks: &use_breaks,
        portage_complete,
        hard_want,
        gate,
        virt_selected: &virt_selected,
    });
    let mut built_seen: BuiltSeenMap = HashMap::new();
    for part in parts {
        enforced.extend(part.enforced);
        dropped.extend(part.dropped);
        report.extend(part.report);
        merge_parents.extend(part.merge_parents);
        built_seen.extend(part.built_seen);
    }
    // The built atoms rode along untouched by every mask/restart decision
    // above; attach them to their consumer's pins for the printer only. The
    // consumer's atoms come out of a hash set, so sort first: the same pin
    // takes the atoms on every run.
    enforced.sort();
    dropped.sort();
    for pin in enforced.iter_mut().chain(dropped.iter_mut()) {
        if let Some(raws) = built_seen.remove(&(pin.cp.clone(), pin.consumer.clone())) {
            raws.into_iter().for_each(|raw| {
                if !pin.built_render.contains(&raw) {
                    pin.built_render.push(raw);
                }
            });
            pin.built_render.sort();
        }
    }
    enforced.sort();
    dropped.sort();
    report.sort();
    report.dedup();
    merge_parents.sort();
    merge_parents.dedup();
    (enforced, dropped, report, merge_parents)
}

/// Arguments for collecting the reverse-dependency scan targets.
struct CollectReverseScanTargetsArgs<'a> {
    root: &'a Path,
    entries: &'a [GraphEntry],
    complete: bool,
    selective: bool,
    top_level_cps: &'a HashSet<(String, String)>,
    config: &'a portage_profile::Config,
    gate: CategoryGate<'a>,
}

/// The packages and USE breaks the reverse-dependency scan inspects.
struct ReverseScanTargets {
    upgrading: UpgradingMap,
    being_replaced: HashSet<(String, String)>,
    already_installed_top_level: HashSet<(String, String)>,
    being_removed: HashSet<(String, String)>,
    graph_cps: HashSet<(String, String)>,
    use_breaks: HashMap<((String, String), String), UseBreakSource>,
}

/// Collect the scan's upgrading packages and complete-mode USE breaks.
fn collect_reverse_scan_targets(args: CollectReverseScanTargetsArgs<'_>) -> ReverseScanTargets {
    let CollectReverseScanTargetsArgs {
        root,
        entries,
        complete,
        selective,
        top_level_cps,
        config,
        gate,
    } = args;
    // (`cat/pkg`, slot) -> candidate string this run would install.
    let mut upgrading: HashMap<((String, String), String), (String, bool)> = HashMap::new();
    let mut being_replaced: HashSet<(String, String)> = HashSet::new();
    // No-op top-level arguments (not digraph nodes).
    let mut already_installed_top_level: HashSet<(String, String)> = HashSet::new();
    // Removed consumers cannot veto their own blocker's upgrade.
    let mut being_removed: HashSet<(String, String)> = HashSet::new();
    // Every `cat/pkg` walked this pass (in-graph reachability).
    let mut graph_cps: HashSet<(String, String)> = HashSet::new();
    // (`cat/pkg`, slot) -> USE-reinstall merge state (complete mode only).
    let mut use_breaks: HashMap<((String, String), String), UseBreakSource> = HashMap::new();
    for e in entries {
        let cp = (e.category.clone(), e.package.clone());
        graph_cps.insert(cp.clone());
        if merge_bound_cpv(e).is_some() {
            being_replaced.insert(cp.clone());
        }
        if matches!(e.outcome, PretendOutcome::Uninstall { .. }) {
            being_removed.insert(cp.clone());
        }
        if matches!(e.outcome, PretendOutcome::AlreadyInstalled { .. })
            && top_level_cps.contains(&cp)
        {
            already_installed_top_level.insert(cp.clone());
        }
        record_entry_use_breaks(RecordEntryUseBreaksArgs {
            root,
            e,
            cp: &cp,
            complete,
            selective,
            top_level_cps,
            config,
            gate,
            use_breaks: &mut use_breaks,
        });
        let (to, reinstall_slot_change) = match &e.outcome {
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => {
                (to, false)
            }
            PretendOutcome::Reinstall {
                version,
                slot_changed: true,
                ..
            } => (version, true),
            _ => continue,
        };
        upgrading.insert(
            (cp, e.slot.clone().unwrap_or_else(|| "0".to_string())),
            (
                format!(
                    // match-str-ok: merge-list entry (Option slot/repo), not a Candidate
                    "{}/{}-{to}:{}/{}::{}",
                    e.category,
                    e.package,
                    e.slot.as_deref().unwrap_or("0"),
                    e.sub_slot.as_deref().unwrap_or("0"),
                    e.repo_name.as_deref().unwrap_or_default()
                ),
                reinstall_slot_change,
            ),
        );
    }
    ReverseScanTargets {
        upgrading,
        being_replaced,
        already_installed_top_level,
        being_removed,
        graph_cps,
        use_breaks,
    }
}

/// Arguments for recording one entry's complete-mode USE breaks.
struct RecordEntryUseBreaksArgs<'a, 'b> {
    root: &'a Path,
    e: &'a GraphEntry,
    cp: &'a (String, String),
    complete: bool,
    selective: bool,
    top_level_cps: &'a HashSet<(String, String)>,
    config: &'a portage_profile::Config,
    gate: CategoryGate<'b>,
    use_breaks: &'a mut HashMap<((String, String), String), UseBreakSource>,
}

/// Record the USE-break merge sources an entry contributes in complete mode.
fn record_entry_use_breaks(args: RecordEntryUseBreaksArgs<'_, '_>) {
    let RecordEntryUseBreaksArgs {
        root,
        e,
        cp,
        complete,
        selective,
        top_level_cps,
        config,
        gate,
        use_breaks,
    } = args;
    if complete
        && let PretendOutcome::Reinstall {
            version,
            slot_changed: false,
            ..
        } = &e.outcome
        && let Some((merge_use, merge_iuse)) =
            merge_use_state(gate, config, &e.category, &e.package, version)
        && merge_use_changed_vs_installed(MergeUseChangedVsInstalledArgs {
            root,
            config,
            category: &e.category,
            package: &e.package,
            version,
            installed_version: version,
            gate,
        })
        .unwrap_or(false)
    {
        let slot = e.slot.clone().unwrap_or_else(|| "0".to_string());
        use_breaks.insert(
            ((*cp).clone(), slot.clone()),
            UseBreakSource {
                reinstall: selective || !top_level_cps.contains(cp),
                candidate: format!(
                    // match-str-ok: merge-list entry (Option slot/repo), not a Candidate
                    "{}/{}-{version}:{slot}/{}::{}",
                    e.category,
                    e.package,
                    e.sub_slot.as_deref().unwrap_or("0"),
                    e.repo_name.as_deref().unwrap_or_default()
                ),
                merge_use,
                merge_iuse,
            },
        );
    }
    // An upgrade's own USE can break an installed consumer's `[use]` dep too:
    // the installed instance it still matches is pulled back in, a slot conflict.
    // Portage: depgraph.py, _complete_graph (8807-8834)
    if complete
        && let PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } =
            &e.outcome
        && let Some((merge_use, merge_iuse)) =
            merge_use_state(gate, config, &e.category, &e.package, to)
    {
        let slot = e.slot.clone().unwrap_or_else(|| "0".to_string());
        use_breaks
            .entry(((*cp).clone(), slot.clone()))
            .or_insert(UseBreakSource {
                reinstall: false,
                candidate: format!(
                    // match-str-ok: merge-list entry (Option slot/repo), not a Candidate
                    "{}/{}-{to}:{slot}/{}::{}",
                    e.category,
                    e.package,
                    e.sub_slot.as_deref().unwrap_or("0"),
                    e.repo_name.as_deref().unwrap_or_default()
                ),
                merge_use,
                merge_iuse,
            });
    }
}

/// Arguments for the kept-virtual `||` selection pre-pass.
struct CollectVirtSelectedArgs<'a, 'b> {
    root: &'a Path,
    entries: &'a [GraphEntry],
    scope: &'a ConsumerScope<'a>,
    or_scan: &'a OrScan<'b>,
    config: &'a portage_profile::Config,
    gate: CategoryGate<'a>,
    dep_keys: &'a [&'a str],
    dynamic_deps: bool,
    ignore_built_slot_operator_deps: bool,
}

/// Collect the `||` arms selected by in-scope kept virtuals.
fn collect_virt_selected(args: CollectVirtSelectedArgs<'_, '_>) -> HashSet<String> {
    let CollectVirtSelectedArgs {
        root,
        entries,
        scope,
        or_scan,
        config,
        gate,
        dep_keys,
        dynamic_deps,
        ignore_built_slot_operator_deps,
    } = args;
    // The `||`-selected arms (never plain atoms) of every in-scope kept
    // virtual: the seed feed owns virtual fall-throughs, so a selected arm
    // constrains the merge only when the version it contradicts is forced.
    // Portage: depgraph.py, _slot_operator_check_reverse_dependencies.
    let mut virt_selected: HashSet<String> = HashSet::new();
    {
        let mut pre_memo: MetaMemo = HashMap::new();
        for consumer in all_installed_packages(root).iter() {
            if consumer.category != "virtual" || !consumer_in_scope(scope, consumer) {
                continue;
            }
            let deps = consumer_deps(
                DepSource {
                    root,
                    gate,
                    dep_keys,
                    dynamic_deps,
                    ignore_built_slot_operator_deps,
                },
                &mut pre_memo,
                &consumer.category,
                &consumer.package,
                &consumer.version,
            );
            for (_, depstr) in &deps.strings {
                if !depstr.contains("||") {
                    continue;
                }
                let Some(split) = split_or_groups(depstr, &deps.use_flags) else {
                    continue;
                };
                if split.is_flat() {
                    continue;
                }
                if let Some(sel) = consumer_or_arms(ConsumerOrArmsArgs {
                    scan: or_scan,
                    consumer,
                    split: &split,
                    use_flags: &deps.use_flags,
                    entries,
                    root,
                    config,
                    gate,
                }) {
                    virt_selected.extend(
                        split
                            .groups()
                            .iter()
                            .flat_map(|(_, atoms)| atoms.iter())
                            .filter(|a| sel.contains(*a) && !split.plain_atoms().contains(*a))
                            .cloned(),
                    );
                }
            }
        }
    }
    virt_selected
}

/// Arguments for scanning every installed consumer of the reverse-dependency set.
struct ScanInstalledConsumersArgs<'a, 'b> {
    root: &'a Path,
    scope: &'a ConsumerScope<'a>,
    report_scope: &'a ConsumerScope<'a>,
    with_report_rows: bool,
    or_scan: &'a OrScan<'b>,
    entries: &'a [GraphEntry],
    config: &'a portage_profile::Config,
    dep_keys: &'a [&'a str],
    dynamic_deps: bool,
    ignore_built_slot_operator_deps: bool,
    meta_memo: &'a MetaMemo,
    upgrading: &'a UpgradingMap,
    use_breaks: &'a HashMap<((String, String), String), UseBreakSource>,
    portage_complete: bool,
    hard_want: &'a HashMap<(String, String), Vec<String>>,
    gate: CategoryGate<'a>,
    virt_selected: &'a HashSet<String>,
}

/// Run the per-consumer reverse-dependency scan on all cores.
fn scan_installed_consumers(args: ScanInstalledConsumersArgs<'_, '_>) -> Vec<ScanLocal> {
    let ScanInstalledConsumersArgs {
        root,
        scope,
        report_scope,
        with_report_rows,
        or_scan,
        entries,
        config,
        dep_keys,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        meta_memo,
        upgrading,
        use_breaks,
        portage_complete,
        hard_want,
        gate,
        virt_selected,
    } = args;
    // Each consumer's pins depend on that consumer alone (every output key
    // carries it), so the consumers are scanned on all cores and the pieces
    // joined; the sorts and dedups below make the join order irrelevant.
    let everyone = all_installed_packages(root);
    let walked: Vec<&InstalledPackage> = everyone.iter().collect();
    let scan_one = |consumer: &InstalledPackage,
                    scope: &ConsumerScope<'_>,
                    report_only: bool,
                    local: &mut ScanLocal| {
        let _ = constraints_from_consumer(ConstraintsFromConsumerArgs {
            consumer,
            scope,
            or_scan,
            entries,
            config,
            root,
            dep_keys,
            dynamic_deps,
            ignore_built_slot_operator_deps,
            meta_memo: &mut local.meta_memo,
            upgrading,
            use_breaks,
            seen: &mut local.seen,
            built_seen: &mut local.built_seen,
            dropped: &mut local.dropped,
            report: &mut local.report,
            merge_parents: &mut local.merge_parents,
            portage_complete,
            report_only,
            hard_want,
            enforced: &mut local.enforced,
            gate,
            virt_selected,
            or_memo: &mut local.or_memo,
        });
    };
    let mut unwalked: Vec<&InstalledPackage> = Vec::new();
    // Portage's "Record missed updates" tail takes the parent atoms of every
    // consumer the *completed* graph contains, including consumers this pass never
    // walked into (depgraph.py:2107-2121). They are report-only: the analysis below
    // never feeds `enforced`/`dropped`, so no merge decision can move.

    if with_report_rows {
        unwalked = walked
            .iter()
            .copied()
            .filter(|c| !consumer_in_scope(scope, c) && consumer_in_scope(report_scope, c))
            .collect();
    }
    let jobs: Vec<(&InstalledPackage, bool)> = walked
        .iter()
        .map(|c| (*c, false))
        .chain(unwalked.iter().map(|c| (*c, true)))
        .collect();
    crate::resolve::par::for_each_job(
        &jobs,
        usize::MAX,
        || ScanLocal::warm(meta_memo),
        |&(consumer, report_only), local| {
            let which = if report_only { report_scope } else { scope };
            scan_one(consumer, which, report_only, local);
        },
    )
}

/// The values [`constraints_from_consumer`] reads from its caller.
pub(crate) struct ConstraintsFromConsumerArgs<'a> {
    pub(crate) consumer: &'a InstalledPackage,
    pub(crate) scope: &'a ConsumerScope<'a>,
    pub(crate) or_scan: &'a OrScan<'a>,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) dep_keys: &'a [&'a str],
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) meta_memo: &'a mut MetaMemo,
    pub(crate) upgrading: &'a UpgradingMap,
    pub(crate) use_breaks: &'a HashMap<((String, String), String), UseBreakSource>,
    pub(crate) seen: &'a mut HashSet<SeenPin>,
    pub(crate) built_seen: &'a mut BuiltSeenMap,
    pub(crate) dropped: &'a mut Vec<RevDepPin>,
    /// Report-only parent rows for Portage's missed-update tail.
    pub(crate) report: &'a mut Vec<RevDepPin>,
    /// Portage entered complete mode on this pass.
    pub(crate) portage_complete: bool,
    /// This consumer is outside the pass's walk; its atoms become missed-update
    /// parent rows only, never pins.
    pub(crate) report_only: bool,
    pub(crate) hard_want: &'a HashMap<(String, String), Vec<String>>,
    pub(crate) enforced: &'a mut Vec<RevDepPin>,
    pub(crate) gate: CategoryGate<'a>,
    /// The `||`-selected arms (never plain atoms) of every in-scope kept
    /// virtual this pass: the seed feed owns them, so they constrain the
    /// merge only when the contradicted version is forced (
    /// leg B).
    pub(crate) virt_selected: &'a HashSet<String>,
    pub(crate) or_memo: &'a mut OrSelectedMemo,
    /// Selected `||` arms the merge satisfies (see [`reverse_dependency_scan`]).
    pub(crate) merge_parents: &'a mut Vec<RevDepPin>,
}

/// The sets that say which installed consumers a pass's scan reads.
pub(crate) struct ConsumerScope<'a> {
    pub(crate) being_replaced: &'a HashSet<(String, String)>,
    pub(crate) being_removed: &'a HashSet<(String, String)>,
    pub(crate) reachable: &'a HashSet<(String, String)>,
    pub(crate) graph_cps: &'a HashSet<(String, String)>,
    pub(crate) already_installed_top_level: &'a HashSet<(String, String)>,
    pub(crate) world_reachable: &'a HashSet<(String, String)>,
    pub(crate) excluded: &'a [String],
}

/// Whether the consumer is a source of reverse-dependency pins at all.
pub(crate) fn consumer_in_scope(scope: &ConsumerScope<'_>, consumer: &InstalledPackage) -> bool {
    let consumer_cp = (consumer.category.clone(), consumer.package.clone());
    if scope.being_replaced.contains(&consumer_cp) || scope.being_removed.contains(&consumer_cp) {
        return false;
    }
    // Only required-set-reachable or in-graph consumers.
    if !scope.reachable.contains(&consumer_cp) && !scope.graph_cps.contains(&consumer_cp) {
        return false;
    }
    // A no-op top-level argument is never a source (unless required-set-reachable).
    if scope.already_installed_top_level.contains(&consumer_cp)
        && !scope.world_reachable.contains(&consumer_cp)
    {
        return false;
    }
    let consumer_str = format!(
        "{}/{}-{}",
        consumer.category, consumer.package, consumer.version
    );
    !scope
        .excluded
        .iter()
        .any(|ex| matches_cli_option_atom(ex, &consumer_str))
}

/// Whether the installed consumer's recorded deps hold a `||` group with an
/// arm matching an installed instance of `provider`: the merge keeps that
/// instance alongside the upgrade (the keep-both outcome), so a built pin
/// the upgrade breaks is a real conflict, not a report-only row.
/// Without such an arm the merge supersedes the instance and the atom stays
/// report-only. Host-verified both ways: p569virt's
/// `=5.42*` menu arm keeps installed 5.42 while 5.44 merges (Portage
/// rebuilds both with `r`), while a plain built pin with no keeping menu
/// (slotbind's `:2/2=`, the kept-instance unit twin) merges with a plain
/// `U` and no rebuild. Mirrors the walk's own `||` choice the way
/// `dep_zapdeps` arm selection does, evaluated against the installed db.
fn or_menu_keeps_installed(
    root: &Path,
    consumer: &InstalledPackage,
    provider: &(String, String),
    use_flags: &HashSet<String>,
) -> bool {
    fn collect_groups<'a>(nodes: &'a [DepTree], out: &mut Vec<Vec<&'a str>>) {
        for node in nodes {
            match node {
                DepTree::Atom(text) => {
                    out.push(vec![text.as_str()]);
                }
                DepTree::AllOf(children) => collect_groups(children, out),
                DepTree::AnyOf(children) => {
                    let mut arms: Vec<&str> = Vec::new();
                    collect_arm_atoms(children, &mut arms);
                    out.push(arms);
                }
            }
        }
    }
    fn collect_arm_atoms<'a>(nodes: &'a [DepTree], out: &mut Vec<&'a str>) {
        for node in nodes {
            match node {
                DepTree::Atom(text) => out.push(text.as_str()),
                DepTree::AllOf(children) | DepTree::AnyOf(children) => {
                    collect_arm_atoms(children, out)
                }
            }
        }
    }
    const DEP_KEYS: [&str; 3] = ["RDEPEND", "PDEPEND", "IDEPEND"];
    for key in DEP_KEYS {
        let depstr = read_vdb_string(
            root,
            &consumer.category,
            &consumer.package,
            &consumer.version,
            key,
        );
        if depstr.trim().is_empty() {
            continue;
        }
        let tokens: Vec<String> = depstr.split_whitespace().map(str::to_string).collect();
        let Some(tree) = reduced_dep_tree(&tokens, use_flags) else {
            continue;
        };
        let mut units: Vec<Vec<&str>> = Vec::new();
        collect_groups(&tree, &mut units);
        for unit in units {
            if unit.len() < 2 {
                continue;
            }
            for tok in unit {
                let Some(atom) = parse_dep_atom(tok, "or_menu_kept") else {
                    continue;
                };
                if atom.blocker != portage_dep::Blocker::None
                    || atom.category != provider.0
                    || atom.package != provider.1
                {
                    continue;
                }
                if installed_refs(root, &atom.category, &atom.package)
                    .iter()
                    .any(|r| {
                        let probe = format!(
                            // match-str-ok: installed ref row (vdb slot/repo), not a Candidate
                            "{}/{}-{}:{}/{}::{}",
                            atom.category, atom.package, r.version, r.slot, r.sub_slot, r.repo
                        );
                        portage_dep::match_from_list(
                            portage_dep::without_use(tok),
                            &[probe.as_str()],
                        )
                        .is_some_and(|m| !m.is_empty())
                    })
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Collect the reverse-dependency pins one installed consumer places on the packages being upgraded.
pub(crate) fn constraints_from_consumer(args: ConstraintsFromConsumerArgs<'_>) -> ControlFlow<()> {
    let ConstraintsFromConsumerArgs {
        consumer,
        scope,
        or_scan,
        entries,
        config,
        root,
        dep_keys,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        meta_memo,
        upgrading,
        use_breaks,
        seen,
        built_seen,
        dropped,
        report,
        portage_complete,
        report_only,
        hard_want,
        enforced,
        gate,
        virt_selected,
        or_memo,
        merge_parents,
    } = args;
    if !consumer_in_scope(scope, consumer) {
        return ControlFlow::Break(());
    }
    let deps = consumer_deps(
        DepSource {
            root,
            gate,
            dep_keys,
            dynamic_deps,
            ignore_built_slot_operator_deps,
        },
        meta_memo,
        &consumer.category,
        &consumer.package,
        &consumer.version,
    );
    for (dep_key, depstr) in &deps.strings {
        let dep_key = &dep_key.as_str();
        let use_flags = &deps.use_flags;
        let Some(atoms) = flat_dep_atoms(depstr, use_flags) else {
            continue;
        };
        // A `||` arm `dep_zapdeps` does not select is no parent atom at all.
        // A report-only consumer was never walked, and Portage's `||` choice for it
        // keeps the installed arm (`dep_zapdeps`'s installed preference), which is
        // the view without the post-merge set.
        // The post-merge set is consulted for every in-scope consumer, walked
        // or not: a walked consumer's built `:S/SS=` atom can still be
        // unsatisfiable post-merge when the walk bound a newer sub-slot
        // while an installed instance the atom pins stays behind (backlog
        // `-uD dev-libs/p569pull` merges `p569prov-5.44` while
        // installed `p569virt-1`'s baked `p569prov:0/5.42=` still pins
        // installed 5.42 -- Portage reports the slot conflict and rebuilds
        // both with `r`). Unwalked consumers keep the complete-graph view;
        // walked ones get the same post-merge judgement Portage's reverse
        // check applies to the completed graph.
        let post_merge = (or_scan.portage_complete && !report_only).then_some(or_scan);
        // A report-only consumer was never walked, and Portage keeps the arm its
        // installed record selects (`dep_zapdeps`'s installed preference here, not
        // the post-merge view the walk uses): the same demotion applies.
        let demoted = if report_only {
            or_branch_vdb_deselected_set(root, depstr, use_flags)
        } else {
            consumer_or_demotions(ConsumerOrDemotionsArgs {
                scan: or_scan,
                consumer,
                depstr,
                use_flags,
                entries,
                root,
                config,
                gate,
            })
        };
        // The non-plain `||`-group arms of a kept virtual consumer that
        // some in-scope kept virtual selected this pass (its own selection
        // or a sibling's); the per-atom gate decides
        // whether they constrain (forced merge) or are tolerated
        // (walk-selected merge). Plain atoms beside a group keep the old
        // path (the mixed shape).
        let or_selected: HashSet<String> =
            if report_only || consumer.category != "virtual" || !depstr.contains("||") {
                HashSet::new()
            } else {
                match split_or_groups(depstr, use_flags) {
                    Some(split) if !split.is_flat() => split
                        .groups()
                        .iter()
                        .flat_map(|(_, atoms)| atoms.iter())
                        .filter(|a| !split.plain_atoms().contains(*a) && virt_selected.contains(*a))
                        .cloned()
                        .collect(),
                    _ => HashSet::new(),
                }
            };
        if !report_only {
            record_merge_parents(MergeParentsArgs {
                depstr,
                use_flags,
                demoted: &demoted,
                upgrading,
                consumer,
                out: merge_parents,
            });
        }
        // `atoms` is a hash set: sorted, so the pin filed first (and the
        // skip-block row it becomes) does not change between runs.
        let mut atoms: Vec<String> = atoms.into_iter().collect();
        atoms.sort();
        'atom: for atom_str in atoms {
            if constraints_from_atom(ConstraintsFromAtomArgs {
                atom_str: &atom_str,
                demoted: &demoted,
                // A kept virtual's non-plain `||`-group arm selected by some
                // in-scope kept virtual: skip only when the
                // contradicted merge is walk-selected.
                or_selected: or_selected.contains(&atom_str),
                post_merge,
                config,
                upgrading,
                dep_key,
                use_breaks,
                use_flags,
                consumer,
                seen,
                built_seen,
                dropped,
                report,
                portage_complete,
                report_only,
                hard_want,
                root,
                enforced,
                gate,
                entries,
                arg_atoms: or_scan.arg_atoms,
                dep_keys,
                dynamic_deps,
                ignore_built_slot_operator_deps,
                or_memo,
            })
            .is_break()
            {
                continue 'atom;
            }
        }
    }
    ControlFlow::Continue(())
}

/// What [`record_merge_parents`] reads.
struct MergeParentsArgs<'a> {
    depstr: &'a str,
    use_flags: &'a HashSet<String>,
    demoted: &'a HashSet<String>,
    upgrading: &'a UpgradingMap,
    consumer: &'a InstalledPackage,
    out: &'a mut Vec<RevDepPin>,
}

/// Every selected `||` arm of one dependency string that the merge-bound version of
/// its package satisfies: Portage adds it as a parent atom of that instance.
// Portage: depgraph.py, _add_dep (_add_parent_atom)
fn record_merge_parents(args: MergeParentsArgs<'_>) {
    let MergeParentsArgs {
        depstr,
        use_flags,
        demoted,
        upgrading,
        consumer,
        out,
    } = args;
    if !depstr.contains("||") {
        return;
    }
    let Some(split) = split_or_groups(depstr, use_flags) else {
        return;
    };
    for atom in split.groups().iter().flat_map(|(_, atoms)| atoms.iter()) {
        if split.plain_atoms().contains(atom) || demoted.contains(atom) {
            continue;
        }
        let Some(parsed) =
            parse_dep_atom(atom, "rev_dep").filter(|a| a.blocker == portage_dep::Blocker::None)
        else {
            continue;
        };
        let cp = (parsed.category.clone(), parsed.package.clone());
        let satisfied =
            upgrading
                .iter()
                .filter(|((ucp, _), _)| *ucp == cp)
                .any(|(_, (cand, _))| {
                    portage_dep::match_from_list(atom, &[cand.as_str()])
                        .is_some_and(|m| !m.is_empty())
                });
        if satisfied {
            out.push(RevDepPin {
                cp,
                atom: atom.clone(),
                raw_atom: atom.clone(),
                built_render: Vec::new(),
                consumer: (
                    consumer.category.clone(),
                    consumer.package.clone(),
                    consumer.version.clone(),
                ),
                holder_open: false,
            });
        }
    }
}

/// The values [`constraints_from_atom`] reads from its caller.
pub(crate) struct ConstraintsFromAtomArgs<'a> {
    pub(crate) atom_str: &'a str,
    /// `||`-arm texts `dep_zapdeps` does not select for this consumer
    /// (`consumer_or_demotions`): never parent atoms, never pins.
    pub(crate) demoted: &'a HashSet<String>,
    /// Whether the atom is a kept virtual consumer's non-plain `||`-group
    /// arm selected by some in-scope kept virtual this pass (own selection
    /// or a sibling's): the per-atom gate decides whether it
    /// constrains (forced contradicted merge) or is tolerated
    /// (walk-selected merge).
    pub(crate) or_selected: bool,
    /// The post-merge set when the consumer is a complete-graph one (not walked, no
    /// `--update`): a built slot-operator atom it cannot satisfy conflicts.
    pub(crate) post_merge: Option<&'a OrScan<'a>>,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) upgrading: &'a UpgradingMap,
    pub(crate) dep_key: &'a str,
    pub(crate) use_breaks: &'a HashMap<((String, String), String), UseBreakSource>,
    pub(crate) use_flags: &'a HashSet<String>,
    pub(crate) consumer: &'a InstalledPackage,
    pub(crate) seen: &'a mut HashSet<SeenPin>,
    pub(crate) built_seen: &'a mut BuiltSeenMap,
    pub(crate) dropped: &'a mut Vec<RevDepPin>,
    /// Report-only parent rows: atoms Portage records in the missed-update tail
    /// without making them constraints (see [`constraints_from_atom`]).
    pub(crate) report: &'a mut Vec<RevDepPin>,
    /// Portage entered complete mode on this pass (the missed-update tail's
    /// parents come from the completed graph; `depgraph.py:2107-2121`).
    pub(crate) portage_complete: bool,
    /// Report-only: every pin this atom would make becomes a `report` row.
    pub(crate) report_only: bool,
    pub(crate) hard_want: &'a HashMap<(String, String), Vec<String>>,
    pub(crate) root: &'a Path,
    pub(crate) enforced: &'a mut Vec<RevDepPin>,
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) arg_atoms: &'a [String],
    pub(crate) dep_keys: &'a [&'a str],
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) or_memo: &'a mut OrSelectedMemo,
}

/// What [`holder_enforce_open`] reads from its caller.
pub(crate) struct HolderEnforceOpenArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) dep_keys: &'a [&'a str],
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) pin_cp: &'a (String, String),
    pub(crate) pin_text: &'a str,
    pub(crate) raw_text: &'a str,
    /// `(slot, sub_slot)` of each merge candidate that breaks the pin: a
    /// holder's built `:S/SS=` atom on the pin's package is contradicted by
    /// the same-slot candidate with another sub-slot.
    pub(crate) breaking_slots: &'a [(String, String)],
}

/// Whether a holder's dependency atom is a built slot-operator binding on the
/// pin's package that a breaking candidate (same slot, other sub-slot) leaves
/// unsatisfied: the real perl cell's 48 holders carry `dev-lang/perl:0/5.42=`,
/// never the virtuals' `=dev-lang/perl-5.42*` text.
fn holder_built_pin_broken(
    atom_str: &str,
    pin_cp: &(String, String),
    breaking_slots: &[(String, String)],
) -> bool {
    let Some(atom) = parse_dep_atom(atom_str, "rev_dep") else {
        return false;
    };
    if atom.blocker != portage_dep::Blocker::None
        || atom.category != pin_cp.0
        || atom.package != pin_cp.1
        || !is_built_slot_op(&atom)
    {
        return false;
    }
    breaking_slots.iter().any(|(slot, sub)| {
        atom.slot.as_deref() == Some(slot.as_str())
            && atom.sub_slot.as_deref().is_some_and(|s| s != sub.as_str())
    })
}

/// `(slot, sub_slot)` of the tree candidates at the given versions.
fn breaking_candidate_slots(
    gate: CategoryGate<'_>,
    cp: &(String, String),
    versions: &[String],
) -> Vec<(String, String)> {
    let Ok(candidates) = list_candidates(gate.repos, &cp.0, &cp.1) else {
        return Vec::new();
    };
    candidates
        .iter()
        .filter(|c| versions.contains(&c.version))
        .filter_map(|c| {
            repo_aux_metadata(&c.repo_location, &cp.0, &format!("{}-{}", cp.1, c.version)).ok()
        })
        .map(|meta| crate::reinstall::split_slot(meta.get("SLOT").map_or("", String::as_str)))
        .collect()
}

/// Whether an installed, tree-present, non-virtual requirer carries the
/// contradicted pin: leg (a) of files the kept virtual's `||`
/// conflict on this shape instead of tolerating it (the unconditional-open
/// half; the tree-presence bound is the N2 carve-in).
// Portage: depgraph.py, _slot_operator_check_reverse_dependencies
pub(crate) fn holder_enforce_open(args: HolderEnforceOpenArgs<'_>) -> bool {
    let HolderEnforceOpenArgs {
        root,
        gate,
        dep_keys,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        pin_cp,
        pin_text,
        raw_text,
        breaking_slots,
    } = args;
    let mut meta_memo: MetaMemo = HashMap::new();
    all_installed_packages(root).iter().any(|holder| {
        // The virtual consumers' arms never self-trigger: the judged arm is
        // theirs by construction, so counting them would open every tolerate.
        if holder.category == "virtual" {
            return false;
        }
        // A requirer is a reverse dependency by definition, never the pin's
        // own package.
        if holder.category == pin_cp.0 && holder.package == pin_cp.1 {
            return false;
        }
        // Tree-present: the installed version still has an ebuild in its
        // recorded repo. The treeless installed-only carrier (N2 `p651pin`)
        // reads `None` here and never counts.
        if live_metadata_for_installed(
            gate.repos,
            root,
            &holder.category,
            &holder.package,
            &holder.version,
        )
        .is_none()
        {
            return false;
        }
        let deps = consumer_deps(
            DepSource {
                root,
                gate,
                dep_keys,
                dynamic_deps,
                ignore_built_slot_operator_deps,
            },
            &mut meta_memo,
            &holder.category,
            &holder.package,
            &holder.version,
        );
        deps.strings.iter().any(|(_, depstr)| {
            flat_dep_atoms(depstr, &deps.use_flags).is_some_and(|atoms| {
                atoms.iter().any(|a| {
                    a == pin_text
                        || a == raw_text
                        || holder_built_pin_broken(a, pin_cp, breaking_slots)
                })
            })
        })
    })
}

/// Whether no installed package matches `atom_str` (USE conditionals
/// evaluated against the consumer's USE).
fn matches_no_installed(
    root: &Path,
    atom_str: &str,
    use_flags: &HashSet<String>,
    config: &portage_profile::Config,
) -> bool {
    let evaluated = portage_dep::evaluate_atom_conditionals(atom_str, use_flags)
        .unwrap_or_else(|| atom_str.to_string());
    best_installed_match(root, &evaluated, Some(atom_str), &|| {
        config.iuse_effective.clone()
    })
    .is_none()
}

/// Collect the reverse-dependency pins one dependency atom of a consumer places on the packages being upgraded.
pub(crate) fn constraints_from_atom(args: ConstraintsFromAtomArgs<'_>) -> ControlFlow<()> {
    let ConstraintsFromAtomArgs {
        atom_str,
        demoted,
        or_selected,
        post_merge,
        config,
        upgrading,
        dep_key,
        use_breaks,
        use_flags,
        consumer,
        seen,
        built_seen,
        dropped,
        report,
        portage_complete,
        report_only,
        hard_want,
        root,
        enforced,
        gate,
        entries,
        arg_atoms,
        dep_keys,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        or_memo,
    } = args;
    let ControlFlow::Continue(probe) = probe_rev_dep_atom(ProbeRevDepAtomArgs {
        atom_str,
        demoted,
        upgrading,
        built_seen,
        consumer,
        config,
        root,
        use_flags,
        post_merge,
    }) else {
        return ControlFlow::Break(());
    };
    let RevDepAtomProbe {
        atom,
        cp,
        built_slot_op,
        constraint,
        verbatim_head,
        built_conflict,
        failing,
    } = probe;
    if failing.is_empty() {
        file_no_failing_slots(FileNoFailingSlotsArgs {
            report_only,
            portage_complete,
            built_slot_op,
            upgrading,
            cp: &cp,
            verbatim_head,
            consumer,
            atom_str,
            atom: &atom,
            dep_key,
            use_breaks,
            constraint: &constraint,
            use_flags,
            seen,
            report,
            enforced,
            dropped,
        });
        return ControlFlow::Break(());
    }
    let ControlFlow::Continue(via_holder_open) = virtual_arm_pin_gate(VirtualArmPinGateArgs {
        or_selected,
        consumer,
        report_only,
        failing: &failing,
        upgrading,
        cp: &cp,
        or_memo,
        arg_atoms,
        entries,
        gate,
        config,
        root,
        constraint: &constraint,
        atom_str,
        dep_keys,
        dynamic_deps,
        ignore_built_slot_operator_deps,
    }) else {
        return ControlFlow::Break(());
    };
    enforce_rev_dep_pin(EnforceRevDepPinArgs {
        built_slot_op,
        built_conflict,
        failing: &failing,
        verbatim_head,
        constraint,
        cp: &cp,
        atom: &atom,
        atom_str,
        consumer,
        via_holder_open,
        seen,
        report,
        report_only,
        hard_want,
        root,
        gate,
        dep_key,
        enforced,
        dropped,
    })
}

/// Arguments for probing one reverse-dependency atom against the save set.
struct ProbeRevDepAtomArgs<'a> {
    atom_str: &'a str,
    demoted: &'a HashSet<String>,
    upgrading: &'a UpgradingMap,
    built_seen: &'a mut BuiltSeenMap,
    consumer: &'a InstalledPackage,
    config: &'a portage_profile::Config,
    root: &'a Path,
    use_flags: &'a HashSet<String>,
    post_merge: Option<&'a OrScan<'a>>,
}

/// What a reverse-dependency atom has to do to the save set.
struct RevDepAtomProbe<'a> {
    atom: portage_dep::Atom,
    cp: (String, String),
    built_slot_op: bool,
    constraint: String,
    verbatim_head: &'a str,
    built_conflict: bool,
    failing: Vec<(String, bool)>,
}

/// Parse one atom and collect the save set's failing slots.
fn probe_rev_dep_atom<'a>(args: ProbeRevDepAtomArgs<'a>) -> ControlFlow<(), RevDepAtomProbe<'a>> {
    let ProbeRevDepAtomArgs {
        atom_str,
        demoted,
        upgrading,
        built_seen,
        consumer,
        config,
        root,
        use_flags,
        post_merge,
    } = args;
    let Some(atom) = parse_dep_atom(atom_str, "rev_dep") else {
        return ControlFlow::Break(());
    };
    if atom.blocker != portage_dep::Blocker::None {
        return ControlFlow::Break(());
    }
    let cp = (atom.category.clone(), atom.package.clone());
    let built_slot_op = is_built_slot_op(&atom);
    let constraint = reverse_dep_constraint_atom(atom_str, &atom);
    // Demoted `||` branches are no parent atoms: neither constraint nor
    // rendering may see them.
    if demoted.contains(atom_str) || demoted.contains(constraint.as_str()) {
        return ControlFlow::Break(());
    }
    // A dependency of a consumer the walk never recursed into that matches no
    // installed package is initially unsatisfied in complete mode: no parent atom.
    // Portage: depgraph.py, _complete_graph (_initially_unsatisfied_deps)
    let unwalked = post_merge.is_some_and(|scan| {
        !scan.installed_walked.contains_key(&(
            consumer.category.clone(),
            consumer.package.clone(),
            consumer.version.clone(),
        ))
    });
    if unwalked && matches_no_installed(root, atom_str, use_flags, config) {
        return ControlFlow::Break(());
    }
    // The built atom rides to the printer verbatim; the stripped constraint
    // below still drives every mask/restart decision, exactly as before.
    if built_slot_op && upgrading.keys().any(|(ucp, _)| *ucp == cp) {
        built_seen
            .entry((
                cp.clone(),
                (
                    consumer.category.clone(),
                    consumer.package.clone(),
                    consumer.version.clone(),
                ),
            ))
            .or_default()
            .push(atom_str.split('[').next().unwrap_or(atom_str).to_string());
    }
    // Collect every slot whose upgrade breaks the pin. Slot-change
    // reinstalls probe the verbatim atom; Upgrade/Downgrade the
    // stripped constraint (built bindings are rebuild triggers).
    let verbatim_head = atom_str.split('[').next().unwrap_or(atom_str);
    // A built atom the merge leaves unsatisfied while an installed instance matches it:
    // Portage adds that instance to the graph, a slot conflict (D:8803-8834), unless the
    // rebuild probe applies (backtracking allowed, `_want_installed_pkg` false).
    // A stripped constraint that the merge already breaks keeps its old pin text.
    let stripped_breaks = upgrading.iter().any(|((ucp, _), (candidate, _))| {
        *ucp == cp
            && portage_dep::match_from_list(constraint.as_str(), &[candidate.as_str()])
                .is_none_or(|m| m.is_empty())
    });
    let built_conflict = built_slot_op
        && !stripped_breaks
        && post_merge.is_some_and(|scan| {
            !scan.post_merge.matches(atom_str)
                // A walked consumer's built pin needs a `||` menu keeping an
                // installed instance: without one the merge supersedes the
                // instance (plain-pin shapes stay report-only); unwalked
                // consumers keep the complete-graph view.
                && (!scan.installed_walked.contains_key(&(
                    consumer.category.clone(),
                    consumer.package.clone(),
                    consumer.version.clone(),
                )) || or_menu_keeps_installed(root, consumer, &cp, use_flags))
        })
        && best_installed_matching(root, atom_str, config).is_some_and(|version| {
            !(scan_rebuild_probe_applies(post_merge, root, &atom.category, &atom.package, &version))
        })
        // The upgrade must land in the pinned slot: a same-slot sub-slot
        // move breaks the pin (an ABI rebuild), while a cross-slot move
        // coexists with it (the kept instance still satisfies the pin, so
        // it stays report-only). Portage's whole slot-operator machinery
        // is same-slot (`depgraph.py:2700-2714`: `pkg.slot != dep.child.slot`
        // skips the child).
        && upgrading.keys().any(|(kcp, uslot)| {
            *kcp == cp && Some(uslot.as_str()) == atom.slot.as_deref()
        });
    let mut failing: Vec<(String, bool)> = Vec::new();
    for ((ucp, slot), (candidate, reinstall_slot_change)) in upgrading {
        if *ucp != cp {
            continue;
        }
        // An explicit-slot atom constrains only that slot's instance.
        if atom.slot.as_deref().is_some_and(|ps| ps != slot.as_str()) {
            continue;
        }
        let probe = if *reinstall_slot_change || built_conflict {
            verbatim_head
        } else {
            constraint.as_str()
        };
        let satisfied = portage_dep::match_from_list(probe, &[candidate.as_str()])
            .is_some_and(|m| !m.is_empty());
        if !satisfied {
            failing.push((slot.clone(), *reinstall_slot_change));
        }
    }
    ControlFlow::Continue(RevDepAtomProbe {
        atom,
        cp,
        built_slot_op,
        constraint,
        verbatim_head,
        built_conflict,
        failing,
    })
}

/// Arguments for filing the report and USE-break rows when no slot fails.
struct FileNoFailingSlotsArgs<'a> {
    report_only: bool,
    portage_complete: bool,
    built_slot_op: bool,
    upgrading: &'a UpgradingMap,
    cp: &'a (String, String),
    verbatim_head: &'a str,
    consumer: &'a InstalledPackage,
    atom_str: &'a str,
    atom: &'a portage_dep::Atom,
    dep_key: &'a str,
    use_breaks: &'a HashMap<((String, String), String), UseBreakSource>,
    constraint: &'a str,
    use_flags: &'a HashSet<String>,
    seen: &'a mut HashSet<SeenPin>,
    report: &'a mut Vec<RevDepPin>,
    enforced: &'a mut Vec<RevDepPin>,
    dropped: &'a mut Vec<RevDepPin>,
}

/// File report rows and dropped USE-break pins for a satisfied atom.
fn file_no_failing_slots(args: FileNoFailingSlotsArgs<'_>) {
    let FileNoFailingSlotsArgs {
        report_only,
        portage_complete,
        built_slot_op,
        upgrading,
        cp,
        verbatim_head,
        consumer,
        atom_str,
        atom,
        dep_key,
        use_breaks,
        constraint,
        use_flags,
        seen,
        report,
        enforced,
        dropped,
    } = args;
    // Portage's "Record missed updates" tail keeps every parent atom that
    // does not match the skipped package, including a built `:S/SS=` atom
    // the *kept* instance still satisfies (`depgraph.py:2107-2121`). The
    // completed graph is where those parents come from, so the row is
    // report-only: never a constraint, never a new mask.
    if (report_only || (portage_complete && built_slot_op))
        && upgrading.iter().any(|((ucp, _), (candidate, _))| {
            *ucp == *cp
                && portage_dep::match_from_list(verbatim_head, &[candidate.as_str()])
                    .is_none_or(|m| m.is_empty())
        })
    {
        let pin = RevDepPin {
            cp: cp.clone(),
            atom: verbatim_head.to_string(),
            raw_atom: atom_str.to_string(),
            built_render: Vec::new(),
            consumer: (
                consumer.category.clone(),
                consumer.package.clone(),
                consumer.version.clone(),
            ),
            holder_open: false,
        };
        if !report.contains(&pin) {
            report.push(pin);
        }
    }
    // A same-version USE-change reinstall can still break the `[use]`
    // bound: such a pin is dropped for the residual report, never
    // enforced. The stripped probe must still hold the merge;
    // built pins and build-time keys stay out.
    let use_deps = atom.use_deps.clone().unwrap_or_default();
    if !use_deps.is_empty() && !is_build_time_dep_key(dep_key) && !built_slot_op {
        let pin_slot = atom.slot.as_deref();
        let mut broken = false;
        let mut holds_back = false;
        for ((ucp, uslot), source) in use_breaks {
            if *ucp != *cp {
                continue;
            }
            if pin_slot.is_some_and(|ps| ps != uslot.as_str()) {
                continue;
            }
            if portage_dep::match_from_list(constraint, &[source.candidate.as_str()])
                .is_none_or(|m| m.is_empty())
            {
                continue;
            }
            if portage_dep::use_deps_violated(
                &use_deps,
                use_flags,
                &source.merge_use,
                &source.merge_iuse,
            ) {
                broken = true;
                holds_back = source.reinstall;
                break;
            }
        }
        if broken {
            // The pin carries parent-USE-evaluated text.
            let evaluated = portage_dep::evaluate_atom_conditionals(atom_str, use_flags)
                .unwrap_or_else(|| atom_str.to_string());
            let pin = RevDepPin {
                cp: cp.clone(),
                atom: evaluated,
                raw_atom: atom_str.to_string(),
                built_render: Vec::new(),
                consumer: (
                    consumer.category.clone(),
                    consumer.package.clone(),
                    consumer.version.clone(),
                ),
                holder_open: false,
            };
            if seen.insert((pin.cp.clone(), pin.atom.clone(), pin.consumer.clone())) {
                if report_only {
                    report.push(pin);
                } else if holds_back {
                    enforced.push(pin);
                } else {
                    dropped.push(pin);
                }
            }
        }
    }
}

/// Arguments for the virtual-arm enforcement gate of one atom.
struct VirtualArmPinGateArgs<'a> {
    or_selected: bool,
    consumer: &'a InstalledPackage,
    report_only: bool,
    failing: &'a [(String, bool)],
    upgrading: &'a UpgradingMap,
    cp: &'a (String, String),
    or_memo: &'a mut OrSelectedMemo,
    arg_atoms: &'a [String],
    entries: &'a [GraphEntry],
    gate: CategoryGate<'a>,
    config: &'a portage_profile::Config,
    root: &'a Path,
    constraint: &'a str,
    atom_str: &'a str,
    dep_keys: &'a [&'a str],
    dynamic_deps: bool,
    ignore_built_slot_operator_deps: bool,
}

/// Decide whether a kept virtual's selected arm enforces or tolerates.
fn virtual_arm_pin_gate(args: VirtualArmPinGateArgs<'_>) -> ControlFlow<(), bool> {
    let VirtualArmPinGateArgs {
        or_selected,
        consumer,
        report_only,
        failing,
        upgrading,
        cp,
        or_memo,
        arg_atoms,
        entries,
        gate,
        config,
        root,
        constraint,
        atom_str,
        dep_keys,
        dynamic_deps,
        ignore_built_slot_operator_deps,
    } = args;
    // A kept virtual's `||`-selected arm constrains the
    // merge only when a version it contradicts is forced by a versioned
    // requirement: a top-level request atom or a merge-bound entry's dep
    // matching only that version (Q19: xpull-2's `=5.44*` forces the
    // transient the virtuals' arms block, so the skip stands). Otherwise
    // the seed feed owns the fall-through and the arm is tolerated instead
    // of masking the merge (leg B: TH's perl arm under the
    // walk-selected transient; Portage keeps TH and merges perl), unless
    // installed, tree-present requirers carry the pin (leg
    // (a): the bed cell's 48 holders; the treeless N2 pin stays tolerated).
    // Portage: depgraph.py, _slot_operator_check_reverse_dependencies.
    // Whether this atom files through the holder-open branch (leg (a)):
    // read by the pin site below, which marks the pin for the
    // seed-preempted early apply.
    let mut via_holder_open = false;
    if or_selected && consumer.category == "virtual" && !report_only {
        let breaking: Vec<String> = failing
            .iter()
            .filter_map(|(slot, _)| {
                upgrading
                    .get(&(cp.clone(), slot.clone()))
                    .and_then(|(candidate, _)| candidate_version(candidate, &cp.0, &cp.1))
            })
            .collect();
        let forced = breaking.iter().any(|version| {
            *or_memo
                .forced
                .entry((cp.clone(), version.clone()))
                .or_insert_with(|| {
                    merge_version_forced(MergeVersionForcedArgs {
                        arg_atoms,
                        entries,
                        gate,
                        config,
                        root,
                        category: &cp.0,
                        package: &cp.1,
                        version,
                    })
                })
        });
        // Leg (a) opens the conflict a bare (non-request-pinned) demoter
        // leaves tolerated: the holders' own pins never file (out-of-scope
        // background), so the virtuals' arms file on their behalf. Without
        // such holders the tolerate stands (M6b/M5/Q19/leg-B pinned shapes
        // never reach here forced-false; the N2 treeless pin reads
        // tree-absent and stays tolerated).
        let holder_open = !forced
            && *or_memo
                .holder_open
                .entry((cp.clone(), constraint.to_string(), atom_str.to_string()))
                .or_insert_with(|| {
                    holder_enforce_open(HolderEnforceOpenArgs {
                        root,
                        gate,
                        dep_keys,
                        dynamic_deps,
                        ignore_built_slot_operator_deps,
                        pin_cp: cp,
                        pin_text: constraint,
                        raw_text: atom_str,
                        breaking_slots: &breaking_candidate_slots(gate, cp, &breaking),
                    })
                });
        if seed_trace_enabled() {
            eprintln!(
                "SEED {} virtual={}/{} atom={atom_str} breaking={breaking:?}",
                if forced {
                    "forcing"
                } else if holder_open {
                    "enforce-open"
                } else {
                    "tolerate"
                },
                consumer.category,
                consumer.package
            );
        }
        if !forced && !holder_open {
            return ControlFlow::Break(());
        }
        via_holder_open = holder_open;
    }
    ControlFlow::Continue(via_holder_open)
}

/// Arguments for deciding whether a failing atom pin holds the merge.
struct EnforceRevDepPinArgs<'a> {
    built_slot_op: bool,
    built_conflict: bool,
    failing: &'a [(String, bool)],
    verbatim_head: &'a str,
    constraint: String,
    cp: &'a (String, String),
    atom: &'a portage_dep::Atom,
    atom_str: &'a str,
    consumer: &'a InstalledPackage,
    via_holder_open: bool,
    seen: &'a mut HashSet<SeenPin>,
    report: &'a mut Vec<RevDepPin>,
    report_only: bool,
    hard_want: &'a HashMap<(String, String), Vec<String>>,
    root: &'a Path,
    gate: CategoryGate<'a>,
    dep_key: &'a str,
    enforced: &'a mut Vec<RevDepPin>,
    dropped: &'a mut Vec<RevDepPin>,
}

/// Build the pin and file it as enforced or dropped.
fn enforce_rev_dep_pin(args: EnforceRevDepPinArgs<'_>) -> ControlFlow<()> {
    let EnforceRevDepPinArgs {
        built_slot_op,
        built_conflict,
        failing,
        verbatim_head,
        constraint,
        cp,
        atom,
        atom_str,
        consumer,
        via_holder_open,
        seen,
        report,
        report_only,
        hard_want,
        root,
        gate,
        dep_key,
        enforced,
        dropped,
    } = args;
    // Verbatim for built bindings via slot-change reinstalls, else stripped.
    let pin_atom = if built_slot_op
        && (built_conflict
            || failing
                .iter()
                .any(|(_, reinstall_slot_change)| *reinstall_slot_change))
    {
        verbatim_head.to_string()
    } else {
        constraint
    };
    let pin = RevDepPin {
        cp: cp.clone(),
        atom: pin_atom,
        raw_atom: atom_str.to_string(),
        built_render: Vec::new(),
        consumer: (
            consumer.category.clone(),
            consumer.package.clone(),
            consumer.version.clone(),
        ),
        holder_open: via_holder_open,
    };
    if !seen.insert((pin.cp.clone(), pin.atom.clone(), pin.consumer.clone())) {
        return ControlFlow::Break(());
    }
    if report_only {
        report.push(pin);
        return ControlFlow::Break(());
    }
    // A stripped pin constrains no slot; a plain pin stays scoped.
    let pin_slot = if built_slot_op {
        None
    } else {
        atom.slot.as_deref()
    };
    let hard = hard_want.get(cp).map_or(&EMPTY_WANT, |v| v);
    let holds = failing.iter().any(|(slot, _)| {
        let mut slots = std::collections::HashSet::new();
        slots.insert(slot.clone());
        rev_dep_pin_holdable(RevDepPinHoldableArgs {
            root,
            cp,
            pin: &pin.atom,
            pin_slot,
            upgraded_slots: &slots,
            hard_atoms: hard,
            gate,
        })
    });
    // A holdable plain pin from a build-time key is ignored (optional
    // edges, never withholding). A runtime-key pin IS a parent edge
    // once in-graph. Built and not-holdable pins still enforce/drop.
    if holds && !built_slot_op && is_build_time_dep_key(dep_key) {
        return ControlFlow::Break(());
    }
    if holds {
        enforced.push(pin);
    } else {
        dropped.push(pin);
    }
    ControlFlow::Continue(())
}

/// Whether Portage tries the slot-operator rebuild probe instead of adding the installed
/// instance: backtracking is allowed and the instance is not wanted (D:8816-8832).
fn scan_rebuild_probe_applies(
    scan: Option<&OrScan<'_>>,
    root: &Path,
    category: &str,
    package: &str,
    version: &str,
) -> bool {
    scan.is_some_and(|s| {
        s.backtrack_allowed && !s.want_installed_pkg(root, category, package, version)
    })
}

/// What one worker of the consumer scan collects: the outputs and the
/// per-scan memos of [`constraints_from_consumer`].
#[derive(Default)]
struct ScanLocal {
    enforced: Vec<RevDepPin>,
    dropped: Vec<RevDepPin>,
    report: Vec<RevDepPin>,
    merge_parents: Vec<RevDepPin>,
    seen: HashSet<SeenPin>,
    built_seen: BuiltSeenMap,
    meta_memo: MetaMemo,
    or_memo: OrSelectedMemo,
}

impl ScanLocal {
    /// An empty local whose `meta_memo` starts as a copy of `warm`.
    fn warm(warm: &MetaMemo) -> Self {
        Self {
            meta_memo: warm.clone(),
            ..Self::default()
        }
    }
}
