//! The initial outcome for one queued atom: complete-mode pin, sibling collapse, resolve.

use crate::resolve::pass::*;
use portage_profile::Config;

/// The values [`resolve_initial_outcome`] reads from its caller.
pub(crate) struct ResolveInitialOutcomeArgs<'a> {
    pub(crate) union_constraints: &'a HashMap<(String, String), Vec<String>>,
    pub(crate) key: &'a (String, String),
    pub(crate) ctx: &'a ResolveCtx<'a>,
    pub(crate) config: &'a Config,
    pub(crate) depth: u32,
    pub(crate) bp: &'a BacktrackParams,
    pub(crate) owner: &'a Option<(String, String)>,
    pub(crate) from_disjunction: bool,
    pub(crate) state: &'a mut PassState,
    pub(crate) current_atom: &'a str,
    pub(crate) buildtime_hard: bool,
    pub(crate) item_targets_running_root: bool,
    pub(crate) atom_root: &'a Path,
}

/// The initial outcome for one queued atom: complete-mode pin, sibling collapse, resolve.
///
/// Complete mode is checked before `resolve_pretend`, not after: resolving
/// every installed package fully is the work Portage's cheap check avoids.
pub(crate) fn resolve_initial_outcome(
    args: ResolveInitialOutcomeArgs<'_>,
) -> Result<ControlFlow<(), PretendOutcome>, Error> {
    let ResolveInitialOutcomeArgs {
        union_constraints,
        key,
        ctx,
        config,
        depth,
        bp,
        owner,
        from_disjunction,
        state,
        current_atom,
        buildtime_hard,
        item_targets_running_root,
        atom_root,
    } = args;
    // Complete mode: the deep re-walk may only pick a package already in the
    // graph or installed (installed match settles `AlreadyInstalled`; nothing
    // installed drops the node, unless a merge needs it). Before
    // `resolve_pretend`, not after: resolving every installed package fully
    // is the work Portage's cheap check avoids. No-op unless the CLI's
    // complete pass populated `complete_locked_merges`; top-level atoms
    // always resolve (their miss is fatal). Portage: depgraph.py,
    // _complete_graph (_select_pkg_from_graph).
    let complete_locked = ctx.complete
        && !ctx.complete_locked_merges.is_empty()
        && owner.is_some()
        && !ctx.complete_locked_merges.contains(key);
    let installed = |atom: &str| {
        let version = complete_locked
            .then(|| best_installed_for_atom(atom_root, atom, &key.0, &key.1))
            .flatten()?;
        Some(PretendOutcome::AlreadyInstalled { version })
    };
    // A package this walk merges needs all its dependencies, new ones too: only
    // the unmet dependency of a package that stays as it is may be dropped.
    let droppable = complete_locked
        && !state.entries.iter().any(|e| {
            owner.as_ref() == Some(&(e.category.clone(), e.package.clone()))
                && merge_bound_cpv(e).is_some()
        });
    // A locked merge keeps its first-walk node instead of re-resolving from
    // installed (which never wants an update and would demote it to kept).
    // The pick is verified against the pulling atom and the pass
    // constraints first; a masked or conflicting pick falls through to the
    // normal path below. Top-level atoms always resolve.
    // Portage: depgraph.py, _complete_graph (_select_pkg_from_graph).
    if ctx.complete
        && owner.is_some()
        && let Some(reused) = ctx.complete_reuse.get(key)
    {
        let reused_version = match reused {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                Some(version)
            }
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => Some(to),
            _ => None,
        };
        if let Some(version) = reused_version
            && let Ok(candidates) = ctx.repo_candidates(&key.0, &key.1)
            && let Some(candidate) = candidates.iter().find(|c| &c.version == version)
            && let Some(parsed) = parse_dep_atom(current_atom, "pass_initial_outcome")
        {
            let empty_constraints: Vec<String> = Vec::new();
            let extra = union_constraints.get(key).unwrap_or(&empty_constraints);
            let candidate_str = format!(
                // match-str-ok: partial form (no ::repo) built from a record's or tuple's version/slot fields; match_str would add the repo
                "{}/{}-{version}:{}/{}",
                key.0, key.1, candidate.slot, candidate.sub_slot
            );
            if portage_dep::match_from_list(current_atom, &[candidate_str.as_str()])
                .is_some_and(|m| !m.is_empty())
                && crate::satisfies_extra_constraints(candidate, &parsed, extra)
            {
                return Ok(ControlFlow::Continue(reused.clone()));
            }
        }
    }
    // Portage `_minimize_children`: per cp with two or more distinct picks,
    // re-point an atom whose pick another selection also satisfies at that
    // one (installed first, ascending). The collapse point: the owner's
    // contiguous same-cp siblings resolve as a group and pin every member,
    // plain and `||`-chosen alike but never mixed.
    // Portage: depgraph.py, _minimize_children
    if let Some(o) = owner.as_ref()
        && !state.minimize_pins.contains_key(&(
            o.clone(),
            current_atom.to_string(),
            item_targets_running_root,
        ))
    {
        let mut group: Vec<(String, bool, bool)> = vec![(
            current_atom.to_string(),
            buildtime_hard,
            item_targets_running_root,
        )];
        for it in state.queue.iter() {
            if it.owner.as_ref() != Some(o)
                || it.depth != depth
                || it.from_disjunction != from_disjunction
            {
                break;
            }
            // One group per resolving root: the roots have their own installed
            // packages, and a pick must not cross them.
            if it.targets_running_root != item_targets_running_root {
                continue;
            }
            if let Some(a) = parse_dep_atom(&it.atom, "pass_initial_outcome")
                && a.blocker == portage_dep::Blocker::None
                && a.category == key.0
                && a.package == key.1
                && !group.iter().any(|(g, _, _)| *g == it.atom)
            {
                group.push((it.atom.clone(), it.buildtime_hard, it.targets_running_root));
            }
        }
        if group.len() >= 2 {
            let mut picks: Vec<(String, PretendOutcome)> = Vec::new();
            for (a, bh, running) in &group {
                let mut out = if let Some(out) = installed(a) {
                    out
                } else if droppable {
                    continue;
                } else {
                    resolve_queue_atom(ResolveQueueAtomArgs {
                        ctx,
                        config,
                        bp,
                        depth,
                        union_constraints,
                        key,
                        atom_text: a,
                        running: *running,
                        buildtime_hard: *bh,
                    })?
                };
                // The installed fallback below, applied to the prediction too
                // (each sibling resolves against its own root): a slot atom
                // with an installed match, or no tree or binary candidate
                // at all with an installed satisfier.
                if matches!(out, PretendOutcome::NoVisibleCandidate)
                    && depth != 0
                    && !ctx.empty
                    && (parse_dep_atom(a, "pass_initial_outcome")
                        .is_some_and(|p| p.slot.is_some() || p.slot_operator.is_some())
                        || !cp_has_tree_or_binary_candidate(
                            ctx.gate(),
                            &ctx.local_binpkg,
                            &key.0,
                            &key.1,
                        ))
                    && !parse_dep_atom(a, "pass_initial_outcome").is_some_and(|p| {
                        super::outcome_fallbacks::installed_hidden_by_package_mask(
                            ctx, config, atom_root, &p, a,
                        )
                    })
                    && let Some(version) = best_installed_matching(
                        if *running {
                            ctx.cross_root()
                                .expect("running-root atom without a cross root")
                        } else {
                            ctx.root
                        },
                        a,
                        config,
                    )
                    .filter(|v| {
                        !installed_version_masked(&bp.masked_negatives_for(key), &key.0, &key.1, v)
                    })
                {
                    out = PretendOutcome::AlreadyInstalled { version };
                }
                picks.push((a.clone(), out));
            }
            // `minimize_children` reads installed slots out of the group's own
            // resolving root.
            for (a, out) in minimize_children(ctx.gate(), atom_root, config, key, picks) {
                state
                    .minimize_pins
                    .insert((o.clone(), a, item_targets_running_root), out);
            }
        }
    }
    let pinned = owner.as_ref().and_then(|o| {
        state.minimize_pins.remove(&(
            o.clone(),
            current_atom.to_string(),
            item_targets_running_root,
        ))
    });
    let outcome = if let Some(pinned) = pinned {
        pinned
    } else if let Some(out) = installed(current_atom) {
        out
    } else if droppable {
        return Ok(ControlFlow::Break(()));
    } else {
        resolve_queue_atom(ResolveQueueAtomArgs {
            ctx,
            config,
            bp,
            depth,
            union_constraints,
            key,
            atom_text: current_atom,
            running: item_targets_running_root,
            buildtime_hard,
        })?
    };
    Ok(ControlFlow::Continue(outcome))
}
