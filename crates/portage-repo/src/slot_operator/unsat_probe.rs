//! The unsatisfied slot-operator dependency probe.

use crate::*;
use std::collections::BTreeMap;

/// Arguments of [`slot_operator_unsatisfied_probe`].
#[cfg(test)]
pub(crate) struct SlotOperatorUnsatisfiedProbeArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) slot_want: &'a HashMap<(String, String), Vec<String>>,
    pub(crate) pullers: &'a SlotPullers,
    pub(crate) masked: &'a HashMap<(String, String), Vec<MaskEntry>>,
    pub(crate) with_bdeps: bool,
    pub(crate) excluded: &'a [String],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: CategoryGate<'a>,
}

/// Post-pass trigger for an unsatisfied built slot-operator dep: each
/// `NoVisibleCandidate` entry whose targeting atoms include one seeds its
/// installed owner into the replace set, and the driver restarts.
/// Backtrack-gated at the call site.
// Portage: _emerge/depgraph.py, _slot_operator_unsatisfied_probe
#[cfg(test)]
pub(crate) fn slot_operator_unsatisfied_probe(
    args: SlotOperatorUnsatisfiedProbeArgs<'_>,
) -> BTreeSet<(String, String)> {
    let SlotOperatorUnsatisfiedProbeArgs {
        root,
        entries,
        slot_want,
        pullers,
        masked,
        with_bdeps,
        excluded,
        config,
        gate,
    } = args;
    slot_operator_unsatisfied_probe_full(SlotOperatorUnsatisfiedProbeFullArgs {
        root,
        entries,
        slot_want,
        pullers,
        masked,
        with_bdeps,
        excluded,
        config,
        gate,
        local_binpkg: None,
        usepkgonly: false,
    })
    .0
}

/// [`slot_operator_unsatisfied_probe_full`]'s result: the installed
/// parents to reinstall, the `(category, package, version)` binary
/// parents to mask, and the installed slot of each parent to reinstall.
pub(crate) type SlotOpUnsatProbe = (
    BTreeSet<(String, String)>,
    BTreeSet<BinaryMask>,
    BTreeMap<(String, String), BTreeSet<String>>,
);

/// Arguments of [`slot_operator_unsatisfied_probe_full`].
pub(crate) struct SlotOperatorUnsatisfiedProbeFullArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) slot_want: &'a HashMap<(String, String), Vec<String>>,
    pub(crate) pullers: &'a SlotPullers,
    pub(crate) masked: &'a HashMap<(String, String), Vec<MaskEntry>>,
    pub(crate) with_bdeps: bool,
    pub(crate) excluded: &'a [String],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: CategoryGate<'a>,
    /// The local binary index when binaries are part of the pool.
    pub(crate) local_binpkg: Option<&'a BinaryIndex>,
    /// `--usepkgonly`: tree ebuilds are not candidates for the child atom.
    pub(crate) usepkgonly: bool,
}

/// [`slot_operator_unsatisfied_probe`] plus the binary arm: a merge-bound
/// binary parent is masked (`slot_operator_mask_built`) instead of seeded.
// Portage: _emerge/depgraph.py, _slot_operator_unsatisfied_backtrack
pub(crate) fn slot_operator_unsatisfied_probe_full(
    args: SlotOperatorUnsatisfiedProbeFullArgs<'_>,
) -> SlotOpUnsatProbe {
    let SlotOperatorUnsatisfiedProbeFullArgs {
        root,
        entries,
        slot_want,
        pullers,
        masked,
        with_bdeps,
        excluded,
        config,
        gate,
        local_binpkg,
        usepkgonly,
    } = args;
    const RUNTIME_KEYS: [&str; 3] = ["RDEPEND", "IDEPEND", "PDEPEND"];
    const BUILD_KEYS: [&str; 2] = ["DEPEND", "BDEPEND"];
    // A `!=cp-ver` negative screens only that version, and a
    // `[binary]`-marked negative only ever screens the binary instance.
    let masked_version = |cp: &(String, String), version: &str| -> bool {
        masked.get(cp).is_some_and(|bucket| {
            bucket.iter().any(|entry| {
                if is_binary_only_mask(&entry.neg) {
                    return false;
                }
                // An `[installed]`-marked negative screens the installed
                // instance itself, or the restart would loop.
                if slot_operator_installed_masked_version(&entry.neg, &cp.0, &cp.1)
                    .is_some_and(|v| v == version)
                {
                    return true;
                }
                entry
                    .neg
                    .strip_prefix("!=")
                    .and_then(split_cpv)
                    .is_some_and(|(c, p, v)| c == cp.0 && p == cp.1 && v == version)
            })
        })
    };
    let mut seeds: BTreeSet<(String, String)> = BTreeSet::new();
    let mut seed_slots: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    let mut binary_masks: BTreeSet<BinaryMask> = BTreeSet::new();
    for e in entries {
        if !matches!(e.outcome, PretendOutcome::NoVisibleCandidate) {
            continue;
        }
        let dep_cp = (e.category.clone(), e.package.clone());
        let Some(wants) = slot_want.get(&dep_cp) else {
            continue;
        };
        // With no built-form want on this cp there is no edge to probe.
        if !wants.iter().any(|atom_str| {
            portage_dep::parse_atom(atom_str).is_some_and(|atom| {
                atom.blocker == portage_dep::Blocker::None && is_built_slot_op(&atom)
            })
        }) {
            continue;
        }
        let dep_negs: Vec<String> = masked
            .get(&dep_cp)
            .map(|b| b.iter().map(|m| m.neg.clone()).collect())
            .unwrap_or_default();
        for owner in &e.required_by {
            // Seed only an owner whose own recorded want is the built atom,
            // never the cp-level cross product. The puller triples are
            // recorded after USE evaluation, so a conditional built want
            // that evaluates false is absent here.
            let paired_versions: Vec<&str> = pullers
                .get(&dep_cp)
                .into_iter()
                .flatten()
                .filter(|(pc, pp, _, atom_text)| {
                    pc == &owner.0
                        && pp == &owner.1
                        && portage_dep::parse_atom(atom_text).is_some_and(|atom| {
                            atom.blocker == portage_dep::Blocker::None
                                && is_built_slot_op(&atom)
                                // Portage reports a version-pinned `=cat/pkg-ver*:S/SS=`
                                // as `:S=` (`slot_operator_built` false): no probe.
                                && atom.operator != portage_dep::Operator::EqGlob
                                && atom.category == dep_cp.0
                                && atom.package == dep_cp.1
                        })
                })
                .map(|(_, _, pv, _)| pv.as_str())
                .collect();
            if paired_versions.is_empty() {
                continue;
            }
            // The parent is the instance the graph holds: a merge-bound binary
            // (masked), else the installed one (seeded). A binary the run
            // replaces is the parent even when an older build is installed.
            // Portage: depgraph.py, _slot_operator_unsatisfied_backtrack (`parent.installed`)
            let graph_binary = entries.iter().find_map(|x| {
                if x.category != owner.0
                    || x.package != owner.1
                    || x.source != CandidateSource::Binary
                {
                    return None;
                }
                let v = merge_bound_version(&x.outcome)?;
                Some((
                    v.clone(),
                    x.slot.clone().unwrap_or_else(|| "0".to_string()),
                    true,
                    binary_build_tag(BinaryBuild::of_entry(x)),
                ))
            });
            let installed: Vec<(String, String, bool, Option<String>)> = match graph_binary {
                Some(b) => vec![b],
                None => {
                    let all: Vec<(String, String, bool, Option<String>)> =
                        installed_candidates(root, &owner.0, &owner.1)
                            .into_iter()
                            .map(|(v, slot, _)| (v, slot, false, None))
                            .collect();
                    // Only the installed instance that records the atom is the
                    // parent; another slot of the same package is not.
                    let pulling: Vec<_> = all
                        .iter()
                        .filter(|(v, ..)| paired_versions.contains(&v.as_str()))
                        .cloned()
                        .collect();
                    if pulling.is_empty() { all } else { pulling }
                }
            };
            if installed.is_empty() {
                continue;
            }
            // An installed parent matching `--exclude` refuses the probe.
            let excluded_parent = installed.iter().any(|(v, _, _, _)| {
                let q_str = format!("{}/{}-{v}", owner.0, owner.1);
                excluded
                    .iter()
                    .any(|ex| matches_cli_option_atom(ex, &q_str))
            });
            if excluded_parent {
                continue;
            }
            for (installed_version, parent_slot, is_binary, tag) in &installed {
                // An instance already in `runtime_pkg_mask` would
                // restart-loop; for a binary parent, its own `[binary]`
                // mask is that instance.
                let binary_neg =
                    binary_mask_neg(&owner.0, &owner.1, installed_version, tag.as_deref());
                if (!is_binary && masked_version(owner, installed_version))
                    || (*is_binary
                        && masked
                            .get(owner)
                            .is_some_and(|b| b.iter().any(|m| m.neg == binary_neg)))
                {
                    continue;
                }
                let Ok(tree) = gate.repo_candidates(&owner.0, &owner.1) else {
                    continue;
                };
                let mut keys: Vec<&str> = RUNTIME_KEYS.to_vec();
                if with_bdeps {
                    keys.extend(BUILD_KEYS);
                }
                let mut hit = false;
                for cand in tree.iter().filter(|c| {
                    c.source == CandidateSource::Ebuild
                        && c.slot == *parent_slot
                        && is_visible(c, &owner.0, &owner.1, config)
                        && !masked_version(owner, &c.version)
                }) {
                    let cand_str = cand.match_str(&owner.0, &owner.1);
                    if excluded
                        .iter()
                        .any(|ex| matches_cli_option_atom(ex, &cand_str))
                    {
                        continue;
                    }
                    let pf = format!("{}-{}", owner.1, cand.version);
                    let Ok(meta) = repo_aux_metadata(&cand.repo_location, &owner.0, &pf) else {
                        continue;
                    };
                    if replacement_parent_resolves_child(ReplacementParentArgs {
                        keys: &keys,
                        metadata: &meta,
                        dep_cp: &dep_cp,
                        root,
                        config,
                        gate,
                        dep_negs: &dep_negs,
                        usepkgonly,
                    }) {
                        hit = true;
                        break;
                    }
                }
                if !hit && let Some(index) = local_binpkg {
                    for cand in list_binary_candidates(index, &owner.0, &owner.1) {
                        if cand.source != CandidateSource::Binary
                            || cand.slot != *parent_slot
                            || !is_visible(&cand, &owner.0, &owner.1, config)
                            || masked_version(owner, &cand.version)
                        {
                            continue;
                        }
                        let cand_str = cand.match_str(&owner.0, &owner.1);
                        if excluded
                            .iter()
                            .any(|ex| matches_cli_option_atom(ex, &cand_str))
                        {
                            continue;
                        }
                        if replacement_parent_resolves_child(ReplacementParentArgs {
                            keys: &keys,
                            metadata: &cand.binary_deps,
                            dep_cp: &dep_cp,
                            root,
                            config,
                            gate,
                            dep_negs: &dep_negs,
                            usepkgonly,
                        }) {
                            hit = true;
                            break;
                        }
                    }
                }
                if hit {
                    if *is_binary {
                        binary_masks.insert((
                            owner.0.clone(),
                            owner.1.clone(),
                            installed_version.clone(),
                            tag.clone(),
                        ));
                    } else {
                        // Portage's `_replace_installed_atom`: the exact cpv
                        // ebuild in any slot first, then the installed slot.
                        let replacement_slot = tree
                            .iter()
                            .find(|c| {
                                c.source == CandidateSource::Ebuild
                                    && c.version == *installed_version
                                    && is_visible(c, &owner.0, &owner.1, config)
                                    && !masked_version(owner, &c.version)
                                    && !excluded.iter().any(|ex| {
                                        matches_cli_option_atom(
                                            ex,
                                            &c.match_str(&owner.0, &owner.1),
                                        )
                                    })
                            })
                            .map_or_else(|| parent_slot.clone(), |c| c.slot.clone());
                        seeds.insert(owner.clone());
                        seed_slots
                            .entry(owner.clone())
                            .or_default()
                            .insert(replacement_slot);
                    }
                    break;
                }
            }
        }
    }
    (seeds, binary_masks, seed_slots)
}

/// Arguments of [`replacement_parent_resolves_child`].
struct ReplacementParentArgs<'a> {
    keys: &'a [&'a str],
    metadata: &'a HashMap<String, String>,
    dep_cp: &'a (String, String),
    root: &'a Path,
    config: &'a portage_profile::Config,
    gate: CategoryGate<'a>,
    dep_negs: &'a [String],
    usepkgonly: bool,
}

/// Whether one replacement parent's recorded atoms can pull the new child.
fn replacement_parent_resolves_child(args: ReplacementParentArgs<'_>) -> bool {
    let ReplacementParentArgs {
        keys,
        metadata,
        dep_cp,
        root,
        config,
        gate,
        dep_negs,
        usepkgonly,
    } = args;
    for key in keys {
        let toks: Vec<String> = metadata
            .get(*key)
            .map(String::as_str)
            .unwrap_or_default()
            .split_whitespace()
            .map(String::from)
            .collect();
        let Ok(tokens) = portage_use_reduce::use_reduce_flat(
            &toks,
            &HashSet::new(),
            portage_use_reduce::MatchMode::All,
        ) else {
            continue;
        };
        if tokens.iter().any(|token| {
            slot_op_atom_resolves_child(SlotOpResolvesArgs {
                token,
                dep_cp,
                root,
                config,
                gate,
                dep_negs,
                usepkgonly,
            })
        }) {
            return true;
        }
    }
    false
}

/// Arguments of [`slot_op_atom_resolves_child`].
struct SlotOpResolvesArgs<'a> {
    token: &'a str,
    dep_cp: &'a (String, String),
    root: &'a Path,
    config: &'a portage_profile::Config,
    gate: CategoryGate<'a>,
    dep_negs: &'a [String],
    usepkgonly: bool,
}

/// Whether `token` is a non-blocker `=`-operator atom on the dep cp that
/// selects a visible tree or installed child.
fn slot_op_atom_resolves_child(args: SlotOpResolvesArgs<'_>) -> bool {
    let SlotOpResolvesArgs {
        token,
        dep_cp,
        root,
        config,
        gate,
        dep_negs,
        usepkgonly,
    } = args;
    let Some(live) = portage_dep::parse_atom(token) else {
        return false;
    };
    if live.slot_operator != Some(portage_dep::SlotOperator::Equals)
        || live.blocker != portage_dep::Blocker::None
        || live.category != dep_cp.0
        || live.package != dep_cp.1
    {
        return false;
    }
    // USE discarded, then visible tree or installed.
    let stripped = portage_dep::without_use(token).to_string();
    // Portage: `_select_package` honours `runtime_pkg_mask`,
    // for the tree and the installed instance alike.
    best_installed_for_atom(root, &stripped, &dep_cp.0, &dep_cp.1)
        .is_some_and(|v| !installed_version_masked(dep_negs, &dep_cp.0, &dep_cp.1, &v))
        || (!usepkgonly && !visible_tree_matches(gate, &stripped, config, dep_negs).is_empty())
}
