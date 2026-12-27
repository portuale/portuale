//! The slot-conflict ABI probe.

use crate::resolve::{DepTree, reduced_dep_tree};
use crate::*;

/// What the dynamic-deps overlay of an installed parent needs: the repos its
/// live ebuild comes from and the two run flags.
// Portage: FakeVartree.py, _apply_dynamic_deps
#[derive(Clone, Copy)]
pub(crate) struct EffectiveDeps<'a> {
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
}

/// One installed parent's atom on a provider, for the update-probe refusal:
/// the parent's identity plus the effective atom text to match the fresh
/// candidate against.
#[derive(Debug, Clone)]
pub(crate) struct ProbeParent {
    /// The installed parent `(category, package)`.
    pub(crate) parent: (String, String),
    /// Effective atom: [`relax_built_slot_operator_atom`] for built
    /// slot-operator atoms, verbatim otherwise.
    pub(crate) atom: String,
    /// The parent's dependency metadata has a `||` group with this atom in
    /// some but not all alternatives, so another arm can satisfy it.
    pub(crate) any_of_alternative: bool,
}

/// Arguments of [`collect_probe_parents`].
pub(crate) struct CollectProbeParentsArgs<'a> {
    /// Portage's dynamic-deps view of an installed parent (`None`: the vdb
    /// record verbatim).
    pub(crate) effective: Option<EffectiveDeps<'a>>,
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) reachable: &'a HashSet<(String, String)>,
    pub(crate) walked: &'a HashSet<(String, String)>,
    pub(crate) in_graph: &'a HashSet<(String, String)>,
    pub(crate) already: &'a BTreeSet<(String, String)>,
    pub(crate) with_bdeps: bool,
    pub(crate) excluded: &'a [String],
}

/// Per provider cp, every installed package whose recorded deps name that cp.
/// `probe_refused` then refuses a fresh provider candidate that fails any
/// surviving parent atom (skipping the consumer itself, whose rebuild replaces
/// it). The `:2622` replacement-parent gate is vacuous here: the scheduled
/// rebuild reinstalls the same version.
// Portage: _emerge/depgraph.py, _slot_operator_check_reverse_dependencies
pub(crate) fn collect_probe_parents(
    args: CollectProbeParentsArgs<'_>,
) -> HashMap<(String, String), Vec<ProbeParent>> {
    let CollectProbeParentsArgs {
        effective,
        root,
        entries,
        reachable,
        walked,
        in_graph,
        already,
        with_bdeps,
        excluded,
    } = args;
    let mut being_removed: HashSet<(String, String)> = HashSet::new();
    for e in entries {
        if matches!(e.outcome, PretendOutcome::Uninstall { .. }) {
            being_removed.insert((e.category.clone(), e.package.clone()));
        }
    }
    let mut parents: HashMap<(String, String), Vec<ProbeParent>> = HashMap::new();
    let mut memo: crate::MetaMemo = HashMap::new();
    for pkg in all_installed_packages(root).iter() {
        let qcp = (pkg.category.clone(), pkg.package.clone());
        if !reachable.contains(&qcp) && !walked.contains(&qcp) {
            continue;
        }
        // Merge-bound this pass, already scheduled, being removed, or
        // excluded: the pin is stale.
        if in_graph.contains(&qcp) || already.contains(&qcp) {
            continue;
        }
        if being_removed.contains(&qcp) {
            continue;
        }
        let q_str = format!("{}/{}-{}", pkg.category, pkg.package, pkg.version);
        if excluded
            .iter()
            .any(|ex| matches_cli_option_atom(ex, &q_str))
        {
            continue;
        }
        // A built package's DEPEND/BDEPEND only count when bdeps is on and
        // the parent was walked.
        let dep_keys: &[&str] = match with_bdeps && walked.contains(&qcp) {
            true => &["RDEPEND", "PDEPEND", "DEPEND", "BDEPEND", "IDEPEND"],
            false => &["RDEPEND", "PDEPEND", "IDEPEND"],
        };
        let live = effective.as_ref().and_then(|e| {
            live_metadata_for_installed(
                e.gate.repos,
                root,
                &pkg.category,
                &pkg.package,
                &pkg.version,
            )
        });
        let use_flags = read_vdb_flag_set(root, &pkg.category, &pkg.package, &pkg.version, "USE");
        // `_atom_has_any_of_alternative` searches every dep key of the parent,
        // not only the keys this scan walks.
        let all_keys = ["BDEPEND", "DEPEND", "IDEPEND", "PDEPEND", "RDEPEND"];
        let mut recorded_by_key: HashMap<&str, String> = HashMap::new();
        for key in all_keys {
            let recorded = match &effective {
                Some(e) => installed_dep_string(InstalledDepStringArgs {
                    root,
                    dynamic_deps: e.dynamic_deps,
                    ignore_built_slot_operator_deps: e.ignore_built_slot_operator_deps,
                    category: &pkg.category,
                    package: &pkg.package,
                    version: &pkg.version,
                    live: live.as_deref(),
                    key,
                    layer: InstalledMetaLayer::Effective,
                    memo: &mut memo,
                }),
                None => read_vdb_string(root, &pkg.category, &pkg.package, &pkg.version, key),
            };
            recorded_by_key.insert(key, recorded);
        }
        let all_dep_strings: Vec<String> = recorded_by_key.values().cloned().collect();
        for key in dep_keys {
            let recorded = recorded_by_key.get(key).map(String::as_str).unwrap_or("");
            for token in selected_parent_atoms(recorded, root, entries, &use_flags) {
                let Some(atom) = parse_dep_atom(&token, "abi_probe_vdb_deps") else {
                    continue;
                };
                if atom.blocker != portage_dep::Blocker::None {
                    continue;
                }
                let provider_cp = (atom.category.clone(), atom.package.clone());
                let effective = relax_built_slot_operator_atom(&token);
                let any_of_alternative =
                    atom_has_any_of_alternative(&all_dep_strings, &use_flags, &effective);
                parents.entry(provider_cp).or_default().push(ProbeParent {
                    parent: qcp.clone(),
                    atom: effective,
                    any_of_alternative,
                });
            }
        }
    }
    parents
}

/// Whether `atom` appears in some but not all arms of a `||` group in any of
/// `dep_strings` reduced against `use_flags`: the parent can satisfy that
/// group by another arm. Portage: _emerge/depgraph.py,
/// _atom_has_any_of_alternative.
pub(crate) fn atom_has_any_of_alternative(
    dep_strings: &[String],
    use_flags: &HashSet<String>,
    atom: &str,
) -> bool {
    fn arm_contains(node: &DepTree, atom: &str) -> bool {
        match node {
            DepTree::Atom(text) => text == atom,
            DepTree::AllOf(children) | DepTree::AnyOf(children) => {
                children.iter().any(|child| arm_contains(child, atom))
            }
        }
    }
    fn search(nodes: &[DepTree], atom: &str) -> bool {
        for node in nodes {
            match node {
                DepTree::Atom(_) => {}
                DepTree::AllOf(children) => {
                    if search(children, atom) {
                        return true;
                    }
                }
                DepTree::AnyOf(arms) => {
                    let hits: Vec<bool> = arms.iter().map(|arm| arm_contains(arm, atom)).collect();
                    if hits.iter().any(|hit| *hit) && !hits.iter().all(|hit| *hit) {
                        return true;
                    }
                    if search(arms, atom) {
                        return true;
                    }
                }
            }
        }
        false
    }
    for dep_str in dep_strings {
        if !dep_str.contains("||") {
            continue;
        }
        let tokens: Vec<String> = dep_str.split_whitespace().map(String::from).collect();
        let Some(tree) = reduced_dep_tree(&tokens, use_flags) else {
            continue;
        };
        if search(&tree, atom) {
            return true;
        }
    }
    false
}

/// The atom texts of one recorded dependency key (reduced against
/// `use_flags`) that are parent atoms of the installed package: every atom
/// outside a `||` group, plus the atoms of **one** arm per `||` group, nested
/// groups likewise. The arm is the first one a package this pass merges
/// satisfies, else the first one an installed instance satisfies, else the
/// group contributes nothing. A key that does not reduce contributes nothing.
// Portage: dep_check.py, dep_zapdeps
pub(crate) fn selected_parent_atoms(
    depstr: &str,
    root: &Path,
    entries: &[GraphEntry],
    use_flags: &HashSet<String>,
) -> Vec<String> {
    selected_parent_atoms_by_choice(depstr, root, entries, use_flags)
        .into_iter()
        .map(|(atom, _)| atom)
        .collect()
}

/// [`selected_parent_atoms`], each atom paired with whether it comes from a
/// `||` arm chosen only because an installed instance satisfies it (no
/// package this pass merges does).
pub(crate) fn selected_parent_atoms_by_choice(
    depstr: &str,
    root: &Path,
    entries: &[GraphEntry],
    use_flags: &HashSet<String>,
) -> Vec<(String, bool)> {
    let tokens: Vec<String> = depstr.split_whitespace().map(String::from).collect();
    let Some(tree) = reduced_dep_tree(&tokens, use_flags) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    push_selected_atoms(&tree, root, entries, false, &mut out);
    out
}

/// Appends the selected atom texts of `nodes`: conjunctions are transparent,
/// each `||` group contributes the atoms of its chosen arm. `by_installed`
/// marks atoms under an arm chosen through an installed instance.
fn push_selected_atoms(
    nodes: &[DepTree],
    root: &Path,
    entries: &[GraphEntry],
    by_installed: bool,
    out: &mut Vec<(String, bool)>,
) {
    for node in nodes {
        match node {
            DepTree::Atom(text) => out.push((text.clone(), by_installed)),
            DepTree::AllOf(children) => {
                push_selected_atoms(children, root, entries, by_installed, out);
            }
            DepTree::AnyOf(arms) => {
                let chosen = match arms
                    .iter()
                    .find(|arm| or_member_matches_graph(arm, entries))
                {
                    Some(arm) => Some((arm, by_installed)),
                    None => arms
                        .iter()
                        .find(|arm| or_member_matches_installed(arm, root))
                        .map(|arm| (arm, true)),
                };
                if let Some((arm, by_installed)) = chosen {
                    push_selected_atoms(
                        std::slice::from_ref(arm),
                        root,
                        entries,
                        by_installed,
                        out,
                    );
                }
            }
        }
    }
}

/// Whether the member is satisfied by a package this pass will merge: a plain
/// atom matching a merge-bound instance, a conjunction only when every leg is,
/// a nested `||` when any leg is. Mirrors [`or_member_matches_installed`] for
/// the in-graph half of `dep_zapdeps`' preference. Blockers and unparseable
/// text never match.
fn or_member_matches_graph(member: &DepTree, entries: &[GraphEntry]) -> bool {
    match member {
        DepTree::Atom(text) => {
            let probe = portage_dep::without_use(text).to_string();
            parse_dep_atom(text, "abi_probe_graph_select").is_some_and(|a| {
                a.blocker == portage_dep::Blocker::None
                    && entries.iter().any(|e| {
                        e.category == a.category
                            && e.package == a.package
                            && merge_bound_version(&e.outcome).is_some_and(|version| {
                                let (Some(slot), Some(sub_slot)) = (&e.slot, &e.sub_slot) else {
                                    return false;
                                };
                                let cand = format!(
                                    // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                                    "{}/{}-{version}:{slot}/{sub_slot}",
                                    a.category, a.package
                                );
                                let candidates = [cand.as_str()];
                                portage_dep::match_from_list(&probe, &candidates)
                                    .is_some_and(|m| !m.is_empty())
                            })
                    })
            })
        }
        DepTree::AllOf(members) => members.iter().all(|m| or_member_matches_graph(m, entries)),
        DepTree::AnyOf(members) => members.iter().any(|m| or_member_matches_graph(m, entries)),
    }
}

/// Argument parents of the update probe: each top-level atom is filed under
/// its own cp with an empty-cp pseudo parent, so it vetoes a provider
/// candidate it does not match. Only the rebuild scan files arguments.
pub(crate) fn add_argument_probe_parents(
    parents: &mut HashMap<(String, String), Vec<ProbeParent>>,
    top_level_atoms: &HashSet<String>,
) {
    for token in top_level_atoms {
        let Some(atom) = parse_dep_atom(token, "abi_probe_argument_atoms") else {
            continue;
        };
        if atom.blocker != portage_dep::Blocker::None {
            continue;
        }
        parents
            .entry((atom.category.clone(), atom.package.clone()))
            .or_default()
            .push(ProbeParent {
                parent: (String::new(), String::new()),
                atom: token.clone(),
                any_of_alternative: false,
            });
    }
}

/// Refusal half of the probe: does any surviving parent of `provider_cp`
/// (other than the consumer itself) reject `fresh_cand`? A parent scheduled
/// earlier in this same scan is already being rebuilt, so its pin is stale too.
pub(crate) fn probe_refused(
    parents: &HashMap<(String, String), Vec<ProbeParent>>,
    scheduled: &BTreeSet<(String, String)>,
    provider_cp: &(String, String),
    fresh_cand: &str,
    consumer_cp: &(String, String),
) -> bool {
    let Some(list) = parents.get(provider_cp) else {
        return false;
    };
    let refs = [fresh_cand];
    list.iter().any(|p| {
        if &p.parent == consumer_cp || scheduled.contains(&p.parent) {
            return false;
        }
        if p.any_of_alternative {
            return false;
        }
        portage_dep::match_from_list(&p.atom, &refs).is_none_or(|m| m.is_empty())
    })
}

/// `cat/pkg-ver` for a slot-conflict parent edge, stripped back from the
/// display form (empty for a top-level `(Argument)` parent).
pub(crate) fn parse_conflict_parent_cpv(parent_cpv: &str) -> Option<(String, String, String)> {
    let head = parent_cpv.split_once("::").map_or(parent_cpv, |(h, _)| h);
    let (cpv_part, _) = head.split_once(':')?;
    split_cpv(cpv_part)
}

/// Whether every dependency unit of a replacement parent that names `provider`
/// accepts `cand`. An atom outside a `||` group is a unit of its own; a `||`
/// group is one unit, but only its *selected* arms constrain the probe:
/// Portage intersects the candidate sets of the replacement parent's selected
/// atoms (`atom_not_selected`, `all_candidate_pkgs`, `depgraph.py:2747-2790`),
/// so a group whose selected arms all reject `cand` vetoes it even when an
/// unselected arm would tree-match, while a group with no selected arm at all
/// is neutral (its atoms never join the intersection). Selection reuses
/// [`selected_parent_atoms`] (the `dep_zapdeps` in-graph / installed
/// preference the recorded-parent side already models). USE conditionals are
/// reduced against `use_flags` first. False when no unit names the provider
/// at all; a key whose dep string does not reduce is skipped (the old
/// `flat_dep_atoms` `filter_map` skip), so one unparseable key cannot veto the
/// whole replacement parent.
///
/// A group arm the merge does not take may stay bound to a kept installed
/// instance instead of vetoing: Portage records only `:=`/soname atoms in
/// `_slot_operator_deps` (`depgraph.py:3818-3825`), so a menu pin like
/// `=prov-5.42*` never joins the probe's atom loop, and the probe files the
/// backtrack while the old pin stays satisfied by the installed instance it
/// already matched (the keep-both outcome). An arm therefore
/// also accepts when it matches an installed instance of the provider.
/// Portage: _emerge/depgraph.py, _slot_operator_update_probe
/// (`atom_not_selected`, `all_candidate_pkgs`; `:2747-2778`)
/// Arguments of [`live_units_accept`].
pub(crate) struct LiveUnitsAcceptArgs<'a> {
    pub(crate) depstrs: Box<dyn Iterator<Item = &'a str> + 'a>,
    pub(crate) use_flags: &'a HashSet<String>,
    pub(crate) provider: (&'a str, &'a str),
    pub(crate) cand: &'a str,
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) update: bool,
}

pub(crate) fn live_units_accept(args: LiveUnitsAcceptArgs<'_>) -> bool {
    let LiveUnitsAcceptArgs {
        depstrs,
        use_flags,
        provider,
        cand,
        root,
        entries,
        update,
    } = args;
    let mut units = 0usize;
    let mut all = true;
    for depstr in depstrs {
        let tokens: Vec<String> = depstr.split_whitespace().map(String::from).collect();
        let Some(tree) = reduced_dep_tree(&tokens, use_flags) else {
            continue;
        };
        let mut flat: Vec<Vec<&str>> = Vec::new();
        collect_dep_units(&tree, &mut flat);
        // The replacement's selected atoms for this key, the portuale form of
        // Portage's `_select_atoms_probe` set: only these arms join the
        // candidate intersection.
        let selected: HashSet<String> = selected_parent_atoms(depstr, root, entries, use_flags)
            .into_iter()
            .collect();
        for unit in flat {
            let named: Vec<&str> = unit
                .iter()
                .copied()
                .filter(|tok| {
                    parse_dep_atom(tok, "abi_probe_live_deps").is_some_and(|la| {
                        la.blocker == portage_dep::Blocker::None
                            && la.category == provider.0
                            && la.package == provider.1
                    })
                })
                .collect();
            if named.is_empty() {
                continue;
            }
            // Unselected arms never joined Portage's intersection, so only
            // selected arms constrain the unit; a unit with no selected arm
            // is neutral.
            let selected_named: Vec<&&str> = named
                .iter()
                .filter(|tok| selected.contains(**tok))
                .collect();
            if selected_named.is_empty() {
                continue;
            }
            units += 1;
            let mut ok = selected_named.iter().any(|tok| {
                portage_dep::match_from_list(portage_dep::without_use(tok), &[cand])
                    .is_some_and(|mt| !mt.is_empty())
            });
            if !ok && update && unit.len() > 1 {
                // A menu arm the merge does not take stays bound to the kept
                // installed instance (see the fn docs): match arms against
                // the installed db too, the way `or_member_matches_installed`
                // does for disjunction ranking.
                ok = named.iter().any(|tok| {
                    parse_dep_atom(tok, "abi_probe_live_or_installed").is_some_and(|la| {
                        la.blocker == portage_dep::Blocker::None
                            && installed_refs(root, &la.category, &la.package)
                                .iter()
                                .any(|r| {
                                    let probe = format!(
                                        // match-str-ok: installed ref row (vdb slot/repo), not a Candidate
                                        "{}/{}-{}:{}/{}::{}",
                                        la.category,
                                        la.package,
                                        r.version,
                                        r.slot,
                                        r.sub_slot,
                                        r.repo
                                    );
                                    portage_dep::match_from_list(
                                        portage_dep::without_use(tok),
                                        &[probe.as_str()],
                                    )
                                    .is_some_and(|mt| !mt.is_empty())
                                })
                    })
                });
            }
            all &= ok;
        }
    }
    units > 0 && all
}

/// Flattens a reduced dep tree into acceptance units: a plain atom is its own
/// unit, a conjunction is transparent, and an `||` group is one unit holding
/// every atom of every arm.
fn collect_dep_units<'a>(nodes: &'a [DepTree], out: &mut Vec<Vec<&'a str>>) {
    for node in nodes {
        match node {
            DepTree::Atom(text) => out.push(vec![text.as_str()]),
            DepTree::AllOf(children) => collect_dep_units(children, out),
            DepTree::AnyOf(children) => {
                let mut arms: Vec<&str> = Vec::new();
                collect_unit_atoms(children, &mut arms);
                out.push(arms);
            }
        }
    }
}

/// Every atom text under one `||` arm (through nested groups).
fn collect_unit_atoms<'a>(nodes: &'a [DepTree], out: &mut Vec<&'a str>) {
    for node in nodes {
        match node {
            DepTree::Atom(text) => out.push(text.as_str()),
            DepTree::AllOf(children) | DepTree::AnyOf(children) => {
                collect_unit_atoms(children, out);
            }
        }
    }
}

/// Arguments of [`slot_conflict_abi_probe_full`].
pub(crate) struct SlotConflictAbiProbeArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) conflicts: &'a [SlotConflict],
    pub(crate) already: &'a BTreeSet<(String, String)>,
    pub(crate) undone: &'a BTreeSet<(String, String)>,
    pub(crate) with_bdeps: bool,
    pub(crate) walked: &'a HashSet<(String, String)>,
    pub(crate) excluded: &'a [String],
    pub(crate) probe_parents: &'a HashMap<(String, String), Vec<ProbeParent>>,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: CategoryGate<'a>,
    /// Whether the run wants updates: the installed-arm acceptance files a
    /// rebuild, which only `--update` schedules (without it the kept
    /// instance stays and the atom is report-only).
    pub(crate) update: bool,
}

/// [`slot_conflict_abi_probe_full`]'s filings: the installed parents Portage
/// reinstalls, the installed children they were built against, and the
/// merge-bound binary parents masked for a source rebuild. Parents and kept
/// children land in `slot_operator_replace_installed`; a child a merging
/// upgrade subsumes lands in `probe_replaced` only (seeding it would ghost a
/// reinstall node Portage never has, while the upgrade row still needs its `r`
/// tag).
pub(crate) struct SlotConflictAbiProbe {
    /// The parent cps `_replace_installed_atom(dep.parent)` files.
    pub(crate) parents: BTreeSet<(String, String)>,
    /// The conflict cps whose installed instance `dep.child` names
    /// (`new_child_slot is None and child.installed`), minus subsumed ones.
    pub(crate) children: BTreeSet<(String, String)>,
    /// Filed children a merge-bound upgrade subsumes in this pass: display
    /// mirror only, never the seed set.
    pub(crate) display_only: BTreeSet<(String, String)>,
    /// Merge-bound binary parents whose stale build must be masked so a source
    /// rebuild can replace it (`slot_operator_mask_built`).
    pub(crate) binary_masks: BTreeSet<BinaryMask>,
}

/// The parent half of [`slot_conflict_abi_probe_full`]: the cps to reinstall.
/// Test-facing only; the step needs both halves.
#[cfg(test)]
pub(crate) fn slot_conflict_abi_probe(
    args: SlotConflictAbiProbeArgs<'_>,
) -> BTreeSet<(String, String)> {
    slot_conflict_abi_probe_full(args).parents
}

/// Portage's slot-conflict-fired half of the update probe: for every recorded
/// conflict, for every parent edge whose atom is a built `:=` atom that rejects
/// another instance, schedule the installed parent reinstall or mask the
/// merge-bound binary parent when the same-version tree ebuild's live atoms
/// accept that instance and no other parent vetoes it. Runs over the direct
/// solve's surviving records, before the mask arms, and returns the
/// newly-scheduled parents, the installed children `_slot_operator_update_backtrack`
/// files alongside them, the subsumed children that ride the display mirror
/// only, and the binary parents to mask.
// Portage: _emerge/depgraph.py, _slot_conflict_backtrack_abi /
// _slot_operator_update_backtrack
pub(crate) fn slot_conflict_abi_probe_full(
    args: SlotConflictAbiProbeArgs<'_>,
) -> SlotConflictAbiProbe {
    let SlotConflictAbiProbeArgs {
        root,
        entries,
        conflicts,
        already,
        undone,
        with_bdeps,
        walked,
        excluded,
        probe_parents,
        config,
        gate,
        update,
    } = args;
    // cp -> () for every merge-bound entry: installed parents that are
    // themselves merging do not probe again.
    let merge_bound: HashSet<(String, String)> = entries
        .iter()
        .filter(|e| merge_bound_version(&e.outcome).is_some())
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    // Portage restarts the whole search per resolution; the growing set
    // below is the local equivalent.
    let mut scheduled: BTreeSet<(String, String)> = BTreeSet::new();
    let mut children: BTreeSet<(String, String)> = BTreeSet::new();
    let mut display_only: BTreeSet<(String, String)> = BTreeSet::new();
    let mut binary_masks: BTreeSet<BinaryMask> = BTreeSet::new();
    let mut refusals: BTreeSet<(String, String)> = already.clone();
    for sc in conflicts {
        let provider_cp = (sc.category.clone(), sc.package.clone());
        if sc.instances.len() < 2 {
            continue;
        }
        for (mi, m) in sc.instances.iter().enumerate() {
            for parent in &m.parents {
                let Some((pcat, ppkg, pver)) = parse_conflict_parent_cpv(&parent.parent_cpv) else {
                    continue;
                };
                let pcp = (pcat.clone(), ppkg.clone());
                let parent_installed = installed_candidates(root, &pcat, &ppkg)
                    .iter()
                    .any(|(v, _, _)| v == &pver);
                let binary_parent = if parent_installed {
                    None
                } else {
                    entries.iter().find(|e| {
                        e.source == CandidateSource::Binary
                            && e.category == pcat
                            && e.package == ppkg
                            && merge_bound_version(&e.outcome).map(String::as_str)
                                == Some(pver.as_str())
                    })
                };
                if !parent_installed && binary_parent.is_none() {
                    continue;
                }
                if parent_installed
                    && (merge_bound.contains(&pcp)
                        || already.contains(&pcp)
                        || scheduled.contains(&pcp)
                        || undone.contains(&pcp))
                {
                    continue;
                }
                let pq_str = format!("{pcat}/{ppkg}-{pver}");
                if excluded
                    .iter()
                    .any(|ex| matches_cli_option_atom(ex, &pq_str))
                {
                    continue;
                }
                let Some(atom) = parse_dep_atom(&parent.atom, "abi_probe_parent_atom") else {
                    continue;
                };
                if !is_built_slot_op(&atom) {
                    continue;
                }
                // Every other instance is a candidate child.
                for (ci, c) in sc.instances.iter().enumerate() {
                    if ci == mi {
                        continue;
                    }
                    if m.sub_slot.is_empty() || c.sub_slot.is_empty() || m.sub_slot == c.sub_slot {
                        continue;
                    }
                    if vercmp_ordering(&c.version, &m.version) == std::cmp::Ordering::Less {
                        continue;
                    }
                    let c_str = format!(
                        // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                        "{cat}/{pkg}-{cver}:{slot}/{csub}",
                        cat = sc.category,
                        pkg = sc.package,
                        cver = c.version,
                        slot = sc.slot,
                        csub = c.sub_slot,
                    );
                    // The edge is only conflicted when A rejects C.
                    if portage_dep::match_from_list(&parent.atom, &[c_str.as_str()])
                        .is_some_and(|mt| !mt.is_empty())
                    {
                        continue;
                    }
                    // The same-version reinstall Portage forces: its live
                    // atoms must accept C.
                    let Some(live) =
                        live_metadata_for_installed(gate.repos, root, &pcat, &ppkg, &pver)
                    else {
                        continue;
                    };
                    // The replacement's build-time keys follow the same rule
                    // as the scan.
                    let dep_keys: &[&str] = match with_bdeps && walked.contains(&pcp) {
                        true => &["RDEPEND", "PDEPEND", "DEPEND", "BDEPEND", "IDEPEND"],
                        false => &["RDEPEND", "PDEPEND", "IDEPEND"],
                    };
                    // The replacement's USE conditionals are evaluated against
                    // its effective USE: an atom under a disabled `flag?`
                    // group is never selected, so it cannot accept C.
                    let Some(rep_use) = gate.repo_candidates(&pcat, &ppkg).ok().and_then(|cs| {
                        let c = cs
                            .iter()
                            .filter(|c| c.version == pver && c.source == CandidateSource::Ebuild)
                            .max_by_key(|c| c.repo_priority)?;
                        let cand_str = c.match_str(&pcat, &ppkg);
                        Some(effective_use_flags_uncached(
                            EffectiveUseFlagsUncachedArgs {
                                config,
                                iuse: live.get("IUSE").map(String::as_str).unwrap_or_default(),
                                keywords: &c.keywords,
                                candidate_str: &cand_str,
                                build_id: c.build_id.as_deref(),
                                category: &pcat,
                                package: &ppkg,
                                eapi: live.get("EAPI").map(String::as_str).unwrap_or(""),
                                masked_use: live
                                    .get("MASKED_USE")
                                    .map(String::as_str)
                                    .unwrap_or(""),
                                restrict: live.get("RESTRICT").map(String::as_str).unwrap_or(""),
                                properties: live
                                    .get("PROPERTIES")
                                    .map(String::as_str)
                                    .unwrap_or(""),
                            },
                        ))
                    }) else {
                        continue;
                    };
                    // Every live unit on the provider must accept C: Portage
                    // intersects the candidate sets of the replacement
                    // parent's atoms (an exact pin on the old version leaves
                    // none) and skips an atom the replacement does not select
                    // (`atom_not_selected`). Portuale checks the selected arms
                    // of each `||` group; a group with no
                    // selected arm is neutral.
                    // Portage: depgraph.py, _slot_operator_update_probe
                    // (`atom_not_selected`, `all_candidate_pkgs`; `:2747-2778`)
                    let accepts = live_units_accept(LiveUnitsAcceptArgs {
                        depstrs: Box::new(
                            dep_keys
                                .iter()
                                .map(|k| live.get(*k).map(String::as_str).unwrap_or_default()),
                        ),
                        use_flags: &rep_use,
                        provider: (&sc.category, &sc.package),
                        cand: &c_str,
                        root,
                        entries,
                        update,
                    });
                    if !accepts {
                        continue;
                    }
                    if probe_refused(probe_parents, &refusals, &provider_cp, &c_str, &pcp) {
                        continue;
                    }
                    if let Some(bin_entry) = binary_parent {
                        binary_masks.insert((
                            pcat.clone(),
                            ppkg.clone(),
                            pver.clone(),
                            binary_build_tag(BinaryBuild::of_entry(bin_entry)),
                        ));
                        refusals.insert(pcp.clone());
                        continue;
                    }
                    scheduled.insert(pcp.clone());
                    refusals.insert(pcp.clone());
                    // Portage files the installed child too:
                    // `new_child_slot is None and child.installed`, where
                    // `child` is the instance the parent's built atom matches
                    // (`depgraph.py:2457-2460`). A child a merging upgrade
                    // subsumes in this pass is display-only: seeding it would
                    // ghost a same-version reinstall node beside the upgrade
                    // that Portage never has (its one set just tags the
                    // upgrade row), while the upgrade row still needs its
                    // `r` tag from the mirror.
                    if m.installed {
                        if upgrade_subsumes_child(
                            entries,
                            &sc.category,
                            &sc.package,
                            &sc.slot,
                            &m.version,
                        ) {
                            display_only.insert(provider_cp.clone());
                        } else {
                            children.insert(provider_cp.clone());
                        }
                    }
                }
            }
        }
    }
    SlotConflictAbiProbe {
        parents: scheduled,
        children,
        display_only,
        binary_masks,
    }
}

/// Whether a merge-bound upgrade of the child subsumes its reinstall filing:
/// some entry merges a strictly newer version of the same `(cp, slot)` this
/// pass, so the fresh merge already carries the new ABI and a same-version
/// reinstall node beside it would be a ghost Portage never builds (its
/// restart re-walks with one provider node). Display still tags the upgrade
/// row through the mirror.
fn upgrade_subsumes_child(
    entries: &[GraphEntry],
    category: &str,
    package: &str,
    slot: &str,
    installed_version: &str,
) -> bool {
    entries.iter().any(|e| {
        e.category == category
            && e.package == package
            && e.slot.as_deref() == Some(slot)
            && merge_bound_version(&e.outcome).is_some_and(|v| {
                vercmp_ordering(v, installed_version) == std::cmp::Ordering::Greater
            })
    })
}

/// Display continuity for conflict-fired rebuilds: recomputed here from the
/// settled state, since the firing pass restarts the search. For every
/// `slot_operator_rebuild` reinstall entry, each recorded built `:=` atom on
/// a provider cp merged in the same slot at a different sub-slot contributes
/// its `(provider-cpv, consumer-cpv)` pair.
// Portage: _emerge/depgraph.py, _compute_abi_rebuild_info (`:931-1145`)
pub(crate) fn slot_conflict_abi_display_pairs(
    root: &Path,
    entries: &[GraphEntry],
    replace_set: &BTreeSet<(String, String)>,
    with_bdeps: bool,
) -> Vec<(String, String)> {
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let mut pairs: Vec<(String, String)> = Vec::new();
    for e in entries {
        let PretendOutcome::Reinstall {
            version,
            slot_operator_rebuild: true,
            ..
        } = &e.outcome
        else {
            continue;
        };
        let ccp = (e.category.clone(), e.package.clone());
        if !replace_set.contains(&ccp) {
            continue;
        }
        let consumer_cpv = format!("{}/{}-{version}", e.category, e.package);
        let dep_keys: &[&str] = match with_bdeps && walked.contains(&ccp) {
            true => &["RDEPEND", "PDEPEND", "DEPEND", "BDEPEND", "IDEPEND"],
            false => &["RDEPEND", "PDEPEND", "IDEPEND"],
        };
        for key in dep_keys {
            let recorded = read_vdb_string(root, &e.category, &e.package, version, key);
            for tok in recorded.split_whitespace() {
                let Some(atom) = parse_dep_atom(tok, "abi_probe_recorded_deps") else {
                    continue;
                };
                if !is_built_slot_op(&atom) {
                    continue;
                }
                let Some(bound_slot) = atom.slot.clone() else {
                    continue;
                };
                let bound_sub = atom.sub_slot.clone().unwrap_or_default();
                // Only a provider that is a graph child of the replacement
                // consumer counts: a rebuild whose new build no longer pulls
                // the provider was not caused by it.
                for cand in entries.iter().filter(|o| {
                    o.category == atom.category
                        && o.package == atom.package
                        && merge_bound_version(&o.outcome).is_some()
                        && o.slot.as_deref() == Some(bound_slot.as_str())
                        && o.sub_slot.as_deref().is_some_and(|s| *s != bound_sub)
                        && o.required_by.contains(&ccp)
                }) {
                    let Some(pver) = merge_bound_version(&cand.outcome) else {
                        continue;
                    };
                    pairs.push((
                        format!("{}/{}-{pver}", atom.category, atom.package),
                        consumer_cpv.clone(),
                    ));
                }
            }
        }
    }
    pairs
}

/// The same-slot vdb scan (Portage's `_slot_operator_trigger_reinstalls`):
/// an installed consumer whose built `:S/SS=` atom no longer matches how this
/// run leaves that slot is rebuilt. Returns the consumer set plus display
/// pairs and builds no `GraphEntry`: the consumer becomes a walked node on the
/// next pass. Only a provider entry that replaces an installed version in a
/// slot counts, and only for a consumer bound to that slot at a different
/// sub-slot. The parameter gates (`reachable`, `already`, `undone`,
/// `with_bdeps`) are recorded in the notes.
// Portage: _emerge/depgraph.py, _slot_operator_trigger_reinstalls
/// Highest visible `(slot, version)` for a cp: the slot a `--update` request
/// keeps unpinned while every lower installed slot gains a `cat/pkg:S` pin.
pub(crate) fn highest_visible_slot(
    gate: CategoryGate<'_>,
    cp: &(String, String),
) -> Option<(String, String)> {
    gate.repo_candidates(&cp.0, &cp.1)
        .ok()?
        .iter()
        .max_by(|a, b| vercmp_ordering(&a.version, &b.version))
        .map(|c| (c.slot.clone(), c.version.clone()))
}

/// The requested cps Portage's `--update` greedy expansion actually pins:
/// each directly-requested atom expands into per-slot `cat/pkg:S` args, but
/// only when the atom spans slots (an explicit slot or exact-version request
/// pins nothing). Visibility/masking is unfiltered here.
// Portage: _emerge/depgraph.py, _greedy_slots
pub(crate) fn greedy_pinned_cps(
    gate: CategoryGate<'_>,
    atoms: &HashSet<String>,
    installed_by_cp: &HashMap<(String, String), Vec<(String, String)>>,
) -> HashSet<(String, String)> {
    let mut out = HashSet::new();
    for atom_str in atoms {
        let Some(atom) = parse_dep_atom(atom_str, "abi_probe_pinned_atoms") else {
            continue;
        };
        let cp = (atom.category.clone(), atom.package.clone());
        if out.contains(&cp) {
            continue;
        }
        let mut slots: HashSet<String> = HashSet::new();
        if let Some(insts) = installed_by_cp.get(&cp) {
            for (version, slot) in insts {
                // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                let r = format!("{}/{}-{version}:{slot}", atom.category, atom.package);
                if portage_dep::match_from_list(atom_str, &[r.as_str()])
                    .is_some_and(|m| !m.is_empty())
                {
                    slots.insert(slot.split('/').next().unwrap_or(slot).to_string());
                }
            }
        }
        if let Ok(tree) = gate.repo_candidates(&atom.category, &atom.package) {
            let best = tree
                .iter()
                .filter(|c| {
                    let r = format!(
                        // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                        "{}/{}-{}:{}/{}",
                        atom.category, atom.package, c.version, c.slot, c.sub_slot
                    );
                    portage_dep::match_from_list(atom_str, &[r.as_str()])
                        .is_some_and(|m| !m.is_empty())
                })
                .max_by(|a, b| vercmp_ordering(&a.version, &b.version));
            if let Some(h) = best {
                slots.insert(h.slot.clone());
            }
        }
        if slots.len() >= 2 {
            out.insert(cp);
        }
    }
    out
}

/// Whether the bound-slot pin survives Portage's greedy revision with blocker
/// lookahead: a `!`/`!!` token on either side matching the other package
/// discards the pin, so the old slot is uninstalled instead of updated and the
/// probe fires. Unreadable tree metadata keeps the pin; an unreducible dep
/// string drops it.
// Portage: _emerge/depgraph.py, _greedy_slots
pub(crate) fn greedy_pin_survives_revision(
    gate: CategoryGate<'_>,
    config: &portage_profile::Config,
    provider_cp: &(String, String),
    bound_slot: &str,
) -> bool {
    let Ok(tree) = gate.repo_candidates(&provider_cp.0, &provider_cp.1) else {
        return true;
    };
    let ebuilds: Vec<&Candidate> = tree
        .iter()
        .filter(|c| c.source == CandidateSource::Ebuild)
        .collect();
    let highest = ebuilds
        .iter()
        .max_by(|a, b| vercmp_ordering(&a.version, &b.version));
    let bound = ebuilds
        .iter()
        .filter(|c| c.slot == bound_slot)
        .max_by(|a, b| vercmp_ordering(&a.version, &b.version));
    let (Some(h), Some(g)) = (highest, bound) else {
        return true;
    };
    if h.version == g.version {
        return true;
    }
    let blockers_of = |c: &Candidate| -> Option<HashSet<String>> {
        let pf = format!("{}-{}", provider_cp.1, c.version);
        let meta = repo_aux_metadata(&c.repo_location, &provider_cp.0, &pf).ok()?;
        let cand_str = c.match_str(&provider_cp.0, &provider_cp.1);
        let use_flags = effective_use_flags_uncached(EffectiveUseFlagsUncachedArgs {
            config,
            iuse: meta.get("IUSE").map(String::as_str).unwrap_or_default(),
            keywords: &c.keywords,
            candidate_str: &cand_str,
            build_id: c.build_id.as_deref(),
            category: &provider_cp.0,
            package: &provider_cp.1,
            eapi: meta.get("EAPI").map(String::as_str).unwrap_or(""),
            masked_use: meta.get("MASKED_USE").map(String::as_str).unwrap_or(""),
            restrict: meta.get("RESTRICT").map(String::as_str).unwrap_or(""),
            properties: meta.get("PROPERTIES").map(String::as_str).unwrap_or(""),
        });
        let mut out = HashSet::new();
        for key in ["BDEPEND", "DEPEND", "IDEPEND", "PDEPEND", "RDEPEND"] {
            let atoms =
                flat_dep_atoms(meta.get(key).map(String::as_str).unwrap_or(""), &use_flags)?;
            for tok in atoms {
                let Some(la) = parse_dep_atom(&tok, "abi_probe_meta_deps") else {
                    continue;
                };
                if la.blocker != portage_dep::Blocker::None {
                    out.insert(tok);
                }
            }
        }
        Some(out)
    };
    let (Some(h_blockers), Some(g_blockers)) = (blockers_of(h), blockers_of(g)) else {
        return false;
    };
    let g_ref = format!(
        // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
        "{}/{}-{}:{}/{}",
        provider_cp.0, provider_cp.1, g.version, g.slot, g.sub_slot
    );
    let h_ref = format!(
        // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
        "{}/{}-{}:{}/{}",
        provider_cp.0, provider_cp.1, h.version, h.slot, h.sub_slot
    );
    let hits = |tokens: &HashSet<String>, r: &str| {
        tokens.iter().any(|t| {
            portage_dep::match_from_list(portage_dep::without_use(t), &[r])
                .is_some_and(|m| !m.is_empty())
        })
    };
    !(hits(&h_blockers, &g_ref) || hits(&g_blockers, &h_ref))
}

/// Arguments of [`replacement_parent_accepts`].
pub(crate) struct ReplacementParentAcceptsArgs<'a> {
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) consumer: (&'a str, &'a str, &'a str),
    pub(crate) dep_keys: &'a [&'a str],
    pub(crate) provider: (&'a str, &'a str),
    pub(crate) candidate: &'a str,
    pub(crate) gate: CategoryGate<'a>,
}

/// Portage's update probe only reports a new-slot update when some replacement
/// parent (another available package in the consumer's slot) carries an atom
/// on the provider that accepts the candidate. The candidate is refused only
/// when some replacement ebuild names the provider and none of those atoms
/// accepts it; a replacement that names the provider nowhere stays accepted.
// Portage: _emerge/depgraph.py, _slot_operator_update_probe
pub(crate) fn replacement_parent_accepts(args: ReplacementParentAcceptsArgs<'_>) -> bool {
    let ReplacementParentAcceptsArgs {
        config,
        consumer,
        dep_keys,
        provider,
        candidate,
        gate,
    } = args;
    let (cat, pkg, slot) = consumer;
    let Ok(cands) = gate.repo_candidates(cat, pkg) else {
        return true;
    };
    let mut names_provider = false;
    for c in cands
        .iter()
        .filter(|c| c.source == CandidateSource::Ebuild && c.slot == slot)
    {
        let Ok(meta) = repo_aux_metadata(&c.repo_location, cat, &format!("{pkg}-{}", c.version))
        else {
            continue;
        };
        let cand_str = c.match_str(cat, pkg);
        let use_flags = effective_use_flags_uncached(EffectiveUseFlagsUncachedArgs {
            config,
            iuse: meta.get("IUSE").map(String::as_str).unwrap_or_default(),
            keywords: &c.keywords,
            candidate_str: &cand_str,
            build_id: c.build_id.as_deref(),
            category: cat,
            package: pkg,
            eapi: meta.get("EAPI").map(String::as_str).unwrap_or(""),
            masked_use: meta.get("MASKED_USE").map(String::as_str).unwrap_or(""),
            restrict: meta.get("RESTRICT").map(String::as_str).unwrap_or(""),
            properties: meta.get("PROPERTIES").map(String::as_str).unwrap_or(""),
        });
        for tok in dep_keys
            .iter()
            .filter_map(|k| {
                flat_dep_atoms(meta.get(*k).map(String::as_str).unwrap_or(""), &use_flags)
            })
            .flatten()
        {
            let Some(la) = parse_dep_atom(&tok, "abi_probe_meta_tokens") else {
                continue;
            };
            if la.blocker != portage_dep::Blocker::None
                || la.category != provider.0
                || la.package != provider.1
            {
                continue;
            }
            names_provider = true;
            if portage_dep::match_from_list(portage_dep::without_use(&tok), &[candidate])
                .is_some_and(|m| !m.is_empty())
            {
                return true;
            }
        }
    }
    !names_provider
}
