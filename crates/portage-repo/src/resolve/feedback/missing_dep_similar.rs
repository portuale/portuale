//! Other candidates for a slot whose dependencies fail on the same package.

use crate::resolve::cycle_report::{DepTree, reduced_dep_tree};
use crate::resolve::feedback::*;
use portage_profile::Config;

enum CandidateKind {
    Ebuild(Candidate),
    Binary(Candidate),
    Installed(String),
}

/// Arguments of [`missing_dep_similar_parents`].
pub(crate) struct MissingDepSimilarParentsArgs<'a> {
    pub(crate) ctx: &'a ResolveCtx<'a>,
    pub(crate) config: &'a Config,
    pub(crate) pass: &'a PassResult,
    pub(crate) grown: &'a BacktrackParams,
    pub(crate) owner: &'a (String, String),
    pub(crate) parent_neg: &'a str,
    pub(crate) dep_atom: &'a str,
}

/// Other packages for `owner`'s slot whose selected dependency atoms include
/// an unsatisfiable atom on the same `cat/pkg` as `dep_atom`, returned with
/// the `missing dependency` mask each should receive in the same step.
// Portage: depgraph.py, _missing_dep_similar_parents
pub(crate) fn missing_dep_similar_parents(
    args: MissingDepSimilarParentsArgs<'_>,
) -> Vec<((String, String), MaskEntry)> {
    let MissingDepSimilarParentsArgs {
        ctx,
        config,
        pass,
        grown,
        owner,
        parent_neg,
        dep_atom,
    } = args;
    let Some(dep) = parse_dep_atom(dep_atom, "missing_dep_similar") else {
        return Vec::new();
    };
    if dep.package.is_empty() {
        return Vec::new();
    }
    let parent_slot = parent_slot_for(ctx, pass, owner, parent_neg);
    let dep_keys: &[&str] = if ctx.with_bdeps {
        &["BDEPEND", "DEPEND", "IDEPEND", "PDEPEND", "RDEPEND"]
    } else {
        &["IDEPEND", "PDEPEND", "RDEPEND"]
    };
    let mut pool: Vec<CandidateKind> = Vec::new();
    if let Ok(ebuilds) = ctx.repo_candidates(&owner.0, &owner.1) {
        pool.extend(
            ebuilds
                .iter()
                .filter(|c| c.source == CandidateSource::Ebuild && c.slot == parent_slot)
                .cloned()
                .map(CandidateKind::Ebuild),
        );
    }
    if ctx.usepkg || ctx.usepkgonly || ctx.getbinpkg {
        let mut bins = list_binary_candidates(&ctx.local_binpkg, &owner.0, &owner.1);
        if ctx.getbinpkg {
            bins.extend(list_remote_binary_candidates(
                &config.binrepos,
                ctx.root,
                &ctx.local_binpkg,
                &owner.0,
                &owner.1,
            ));
        }
        pool.extend(
            bins.into_iter()
                .filter(|c| c.slot == parent_slot)
                .map(CandidateKind::Binary),
        );
    }
    pool.extend(
        installed_candidates(ctx.root, &owner.0, &owner.1)
            .into_iter()
            .filter(|(_, slot, _)| slot == &parent_slot)
            .map(|(version, _, _)| CandidateKind::Installed(version)),
    );
    let mut out: Vec<((String, String), MaskEntry)> = Vec::new();
    for candidate in pool {
        let version = match &candidate {
            CandidateKind::Ebuild(c) | CandidateKind::Binary(c) => c.version.clone(),
            CandidateKind::Installed(v) => v.clone(),
        };
        let is_installed = matches!(candidate, CandidateKind::Installed(_));
        let is_binary = matches!(candidate, CandidateKind::Binary(_));
        let neg = match &candidate {
            CandidateKind::Ebuild(_) => format!("!={}/{}-{version}", owner.0, owner.1),
            CandidateKind::Binary(c) => {
                binary_mask_neg(&owner.0, &owner.1, &version, c.build_id.as_deref())
            }
            CandidateKind::Installed(_) => {
                format!("!={}/{}-{version}[installed]", owner.0, owner.1)
            }
        };
        // The original parent itself (Portage's `pkg is parent`) is the trigger,
        // not a similar candidate.
        if neg == parent_neg {
            continue;
        }
        let already_masked = grown.runtime_pkg_mask.get(owner).is_some_and(|bucket| {
            let generic_binary = format!("!={}/{}-{version}[binary]", owner.0, owner.1);
            let plain = format!("!={}/{}-{version}", owner.0, owner.1);
            bucket.iter().any(|m| {
                m.neg == neg
                    || (is_binary && (m.neg == generic_binary || (!is_installed && m.neg == plain)))
            })
        });
        if already_masked {
            continue;
        }
        let (metadata, use_flags) = match &candidate {
            CandidateKind::Ebuild(c) => {
                let Ok(meta) = repo_aux_metadata(
                    &c.repo_location,
                    &owner.0,
                    &format!("{}-{}", owner.1, version),
                ) else {
                    continue;
                };
                let cand_str = c.match_str(&owner.0, &owner.1);
                let use_flags = effective_use_flags(EffectiveUseFlagsArgs {
                    config,
                    iuse: &c.iuse,
                    keywords: &c.keywords,
                    candidate_str: &cand_str,
                    build_id: c.build_id.as_deref(),
                    eapi: &c.eapi,
                    masked_use: &c.masked_use,
                    category: &owner.0,
                    package: &owner.1,
                    restrict: &c.restrict,
                    properties: &c.properties,
                });
                (meta.as_ref().clone(), use_flags.as_ref().clone())
            }
            CandidateKind::Binary(c) => {
                let meta: HashMap<String, String> = c
                    .binary_deps
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                (meta, c.binary_use.clone().unwrap_or_default())
            }
            CandidateKind::Installed(v) => {
                let meta = installed_walk_metadata(&ctx.repos, ctx.root, &owner.0, &owner.1, v);
                let use_flags = read_vdb_flag_set(ctx.root, &owner.0, &owner.1, v, "USE");
                (meta.as_ref().clone(), use_flags)
            }
        };
        let mut invalid = false;
        let mut fail_atom: Option<String> = None;
        'atoms: for key in dep_keys {
            let Some(text) = metadata.get(*key) else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
            let Some(tree) = reduced_dep_tree(&tokens, &use_flags) else {
                invalid = true;
                break;
            };
            let mut selected: Vec<String> = Vec::new();
            collect_selected_atoms(&tree, ctx, config, grown, &mut selected);
            for atom_text in selected {
                let Some(atom) = parse_dep_atom(&atom_text, "missing_dep_similar_atom") else {
                    invalid = true;
                    break;
                };
                if atom.package.is_empty()
                    || atom.blocker != portage_dep::Blocker::None
                    || atom.category != dep.category
                    || atom.package != dep.package
                {
                    continue;
                }
                let without_use = portage_dep::without_use(&atom_text).to_string();
                if !atom_satisfiable(ctx, config, grown, &without_use) {
                    fail_atom = Some(atom_text);
                    break 'atoms;
                }
            }
        }
        if invalid {
            continue;
        }
        if let Some(atom_text) = fail_atom {
            out.push((
                owner.clone(),
                MaskEntry {
                    neg,
                    reason: MaskReason::MissingDependency {
                        parent: owner.clone(),
                        atom: atom_text,
                    },
                },
            ));
        }
    }
    out
}

fn parent_slot_for(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    owner: &(String, String),
    parent_neg: &str,
) -> String {
    let parent_installed = parent_neg.ends_with("[installed]");
    let parent_binary = parent_neg.contains("[binary");
    let parent_version = split_cpv(
        parent_neg
            .strip_prefix("!=")
            .unwrap_or(parent_neg)
            .split('[')
            .next()
            .unwrap_or(""),
    )
    .map(|(_, _, v)| v)
    .unwrap_or_default();
    if let Some(slot) =
        pass.entries
            .iter()
            .find(|e| {
                e.category == owner.0
                    && e.package == owner.1
                    && match &e.outcome {
                        PretendOutcome::New { version: v }
                        | PretendOutcome::Reinstall { version: v, .. } => v == &parent_version,
                        PretendOutcome::Upgrade { to, .. }
                        | PretendOutcome::Downgrade { to, .. } => to == &parent_version,
                        PretendOutcome::AlreadyInstalled { version: v } => v == &parent_version,
                        _ => false,
                    }
                    && (parent_installed || parent_binary || e.source == CandidateSource::Ebuild)
            })
            .and_then(|e| e.slot.as_ref())
    {
        return slot.clone();
    }
    if let Some((_, slot, _)) = installed_candidates(ctx.root, &owner.0, &owner.1)
        .into_iter()
        .find(|(v, _, _)| v == &parent_version)
    {
        return slot;
    }
    if let Ok(cands) = ctx.repo_candidates(&owner.0, &owner.1)
        && let Some(c) = cands.iter().find(|c| c.version == parent_version)
    {
        return c.slot.clone();
    }
    "0".to_string()
}

fn collect_selected_atoms(
    nodes: &[DepTree],
    ctx: &ResolveCtx<'_>,
    config: &Config,
    grown: &BacktrackParams,
    out: &mut Vec<String>,
) {
    for node in nodes {
        match node {
            DepTree::Atom(text) => out.push(text.clone()),
            DepTree::AllOf(children) => {
                collect_selected_atoms(children, ctx, config, grown, out);
            }
            DepTree::AnyOf(choices) => {
                let mut chosen: Option<Vec<String>> = None;
                for choice in choices {
                    let mut atoms = Vec::new();
                    collect_selected_atoms(
                        std::slice::from_ref(choice),
                        ctx,
                        config,
                        grown,
                        &mut atoms,
                    );
                    // A conjunction arm counts only when every atom can be
                    // satisfied, like Portage's `_select_atoms` choice.
                    let all_available = !atoms.is_empty()
                        && atoms.iter().all(|a| {
                            let bare = portage_dep::without_use(a);
                            atom_satisfiable(ctx, config, grown, bare)
                        });
                    if all_available {
                        chosen = Some(atoms);
                        break;
                    }
                }
                if chosen.is_none() {
                    chosen = choices.first().map(|choice| {
                        let mut atoms = Vec::new();
                        collect_selected_atoms(
                            std::slice::from_ref(choice),
                            ctx,
                            config,
                            grown,
                            &mut atoms,
                        );
                        atoms
                    });
                }
                if let Some(atoms) = chosen {
                    out.extend(atoms);
                }
            }
        }
    }
}

/// Whether some package is still selectable for `atom_str` under the grown
/// backtracking masks (tree ebuilds, installed instances, binary packages).
fn atom_satisfiable(
    ctx: &ResolveCtx<'_>,
    config: &Config,
    grown: &BacktrackParams,
    atom_str: &str,
) -> bool {
    let Some(atom) = parse_dep_atom(atom_str, "missing_dep_similar_sat") else {
        return false;
    };
    if atom.blocker != portage_dep::Blocker::None {
        return true;
    }
    let cp = (atom.category.clone(), atom.package.clone());
    let masks = grown.masked_negatives_for(&cp);
    if atom_currently_satisfiable(ctx.gate(), atom_str, config, &masks) {
        return true;
    }
    let installed_ok = installed_candidates(ctx.root, &atom.category, &atom.package)
        .iter()
        .any(|(version, slot, sub_slot)| {
            let cand = format!(
                // match-str-ok: installed instance: `::__installed__` repo sentinel, not a Candidate
                "{}/{}-{version}:{slot}/{sub_slot}::__installed__",
                atom.category, atom.package
            );
            portage_dep::match_from_list(atom_str, &[cand.as_str()]).is_some_and(|m| !m.is_empty())
                && !installed_version_masked(&masks, &atom.category, &atom.package, version)
        });
    if installed_ok {
        return true;
    }
    if ctx.usepkg || ctx.usepkgonly || ctx.getbinpkg {
        let mut bins = list_binary_candidates(&ctx.local_binpkg, &atom.category, &atom.package);
        if ctx.getbinpkg {
            bins.extend(list_remote_binary_candidates(
                &config.binrepos,
                ctx.root,
                &ctx.local_binpkg,
                &atom.category,
                &atom.package,
            ));
        }
        if bins.iter().any(|c| {
            let m = c.match_str(&atom.category, &atom.package);
            portage_dep::match_from_list(atom_str, &[m.as_str()]).is_some_and(|r| !r.is_empty())
                && !masks
                    .iter()
                    .any(|neg| binary_mask_hides(neg, &atom.category, &atom.package, c))
                && masks.iter().all(|neg| extra_constraint_admits(neg, &m))
        }) {
            return true;
        }
    }
    false
}
