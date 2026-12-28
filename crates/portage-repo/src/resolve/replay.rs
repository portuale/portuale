//! Fail-fast replay of the best pass.

use crate::*;

/// Needed USE changes per `(category, package)`: flag -> wanted state.
pub(crate) type UseChanges = HashMap<(String, String), HashMap<String, bool>>;

/// `merge_order::replay_create_graph`'s USE model for one entry: the ebuild's
/// profile-valid `IUSE`, its configured USE with no autounmask change applied
/// (the replay layers the needed changes itself), and the forced/masked flags.
/// `None` for anything but a merge-bound ebuild.
pub(crate) fn replay_use_of(
    ctx: &ResolveCtx<'_>,
    e: &GraphEntry,
) -> Option<merge_order::ReplayUse> {
    if e.source != CandidateSource::Ebuild {
        return None;
    }
    let version = match &e.outcome {
        PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => version,
        PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to,
        _ => return None,
    };
    let cands = ctx.repo_candidates(&e.category, &e.package).ok()?;
    let cand = cands.iter().find(|c| {
        &c.version == version && e.repo_name.as_deref().is_none_or(|r| r == c.repo_name)
    })?;
    let declared: HashSet<String> = cand
        .iuse
        .split_whitespace()
        .map(|t| t.trim_start_matches(['+', '-']).to_string())
        .collect();
    let cpv = cand.match_str(&e.category, &e.package);
    Some(merge_order::ReplayUse {
        iuse: valid_iuse(&declared, ctx.config),
        enabled: effective_use_flags(EffectiveUseFlagsArgs {
            config: ctx.config,
            iuse: &cand.iuse,
            keywords: &cand.keywords,
            candidate_str: &cpv,
            build_id: cand.build_id.as_deref(),
            category: &e.category,
            package: &e.package,
            eapi: &cand.eapi,
            masked_use: &cand.masked_use,
            restrict: &cand.restrict,
            properties: &cand.properties,
        })
        .as_ref()
        .clone(),
        fixed: forced_or_masked_flags(ForcedOrMaskedFlagsArgs {
            iuse: &cand.iuse,
            keywords: &cand.keywords,
            candidate_str: &cpv,
            build_id: cand.build_id.as_deref(),
            category: &e.category,
            package: &e.package,
            config: ctx.config,
        }),
    })
}

/// Portage's `_create_graph` walk over `entries` (see
/// `merge_order::replay_create_graph`), with the USE model above.
// Portage: _emerge/depgraph.py, _create_graph
pub(crate) fn replay_walk(
    ctx: &ResolveCtx<'_>,
    entries: &[GraphEntry],
    allow_flips: bool,
    needed_init: &HashMap<(String, String), HashMap<String, bool>>,
) -> merge_order::WalkReplay {
    let use_of = |i: usize| replay_use_of(ctx, &entries[i]);
    merge_order::replay_create_graph(merge_order::ReplayCreateGraphArgs {
        entries,
        top_level_atoms: ctx.atoms,
        root: ctx.root,
        allow_flips,
        needed_init,
        use_of: &use_of,
    })
}

/// Whether a pass carries any autounmask USE change: the only passes the
/// autounmask-breakage replay has anything to decide on.
pub(crate) fn pass_has_use_changes(params: &BacktrackParams, pass: &PassResult) -> bool {
    !pass.autounmask_use_changes.is_empty()
        || !pass.use_overlay.is_empty()
        || !params.autounmask_use_config.is_empty()
}

/// The params of the one final clean pass: every autounmask change dropped
/// and suggestion fully off.
// Portage: depgraph.py, _autounmask_breakage
pub(crate) fn breakage_clean_params(params: &BacktrackParams) -> BacktrackParams {
    let mut grown = params.clone();
    grown.autounmask_disabled = true;
    grown.autounmask_suggest_keywords = false;
    grown.autounmask_suggest_use = false;
    grown.autounmask_suggest_license = false;
    grown.autounmask_suggest_masks = false;
    grown.autounmask_use_config.clear();
    grown.autounmask_use_change_records.clear();
    grown.backtrack_config = None;
    grown
}

/// The clean pass after an autounmask breakage runs with backtracking off: one
/// pass, reported as it stands, then cut to what the fail-fast walk reached.
// Portage: depgraph.py, _autounmask_breakage
pub(crate) fn run_breakage_clean_pass(
    ctx: &ResolveCtx<'_>,
    initial: &BacktrackParams,
    restarts: u64,
) -> Result<GraphResult, Error> {
    // The clean depgraph carries none of the search's masks or config.
    let clean = breakage_clean_params(initial);
    let pass = run_pass(ctx, &clean, false)?;
    let mut result = assemble_result(ctx, &clean, pass, ctx.config, restarts);
    fail_fast_truncate(ctx, &mut result);
    Ok(result)
}

/// Portage's `_create_graph` returns at the first failing dependency, while
/// portuale's pass walks everything and classifies afterwards. Replay Portage's
/// walk over the result and keep only what that walk reached: the first failing
/// atom's report with its own dep chain, and the slot conflicts admitted before
/// it (in admission order). Leaves `result` untouched when the replay finds no
/// failure or the pass has no report for it.
// Portage: depgraph.py, _create_graph; _get_dep_chain
pub(crate) fn fail_fast_truncate(ctx: &ResolveCtx<'_>, result: &mut GraphResult) {
    if !matches!(result.outcome, ResolveOutcome::Aborted { .. }) {
        return;
    }
    let r = replay_walk(ctx, &result.entries, false, &HashMap::new());
    truncate_to_replay(ctx, result, &r);
}

/// [`fail_fast_truncate`] for a final result of the search (`--backtrack=0`,
/// a settled pass, the best-run re-pass, an autounmask stop): the walk folds
/// the pass's USE changes when `flips` is given. Left untouched in complete
/// mode (`_complete_graph` walks with `allow_unsatisfied`) and when the first
/// failure's parent is not merge-bound (the installed-parent escapes).
// Portage: depgraph.py, _create_graph; _add_dep; _complete_graph
pub(crate) fn fail_fast_truncate_final(
    ctx: &ResolveCtx<'_>,
    result: &mut GraphResult,
    flips: Option<&UseChanges>,
) {
    if !matches!(result.outcome, ResolveOutcome::Aborted { .. })
        || ctx.portage_complete(&result.entries)
    {
        return;
    }
    let empty = HashMap::new();
    let r = replay_walk(
        ctx,
        &result.entries,
        flips.is_some(),
        flips.unwrap_or(&empty),
    );
    let Some(f) = r.failure.as_ref() else {
        return;
    };
    // An installed parent escapes; a `||` edge is chosen by
    // `_pop_disjunction`, which the replay does not model.
    let parent = &result.entries[f.parent];
    if merge_bound_version(&parent.outcome).is_none() || parent.deps[f.edge].disjunctive {
        return;
    }
    truncate_to_replay(ctx, result, &r);
}

/// Cut `result` to what the replayed walk `r` reached (see
/// [`fail_fast_truncate`]).
fn truncate_to_replay(ctx: &ResolveCtx<'_>, result: &mut GraphResult, r: &merge_order::WalkReplay) {
    let Some(f) = r.failure.clone() else {
        return;
    };
    let entries = &result.entries;
    let edge = &entries[f.parent].deps[f.edge];
    let (fc, fp) = (edge.category.clone(), edge.package.clone());
    let same = |c: &str, p: &str, a: &str| c == fc && p == fp && a == edge.atom;
    let masked_report = result
        .masked_deps
        .iter()
        .any(|d| same(&d.category, &d.package, &d.atom));
    let has_report = masked_report
        || result
            .use_unsat_deps
            .iter()
            .any(|d| same(&d.category, &d.package, &d.atom))
        || result
            .plain_miss_deps
            .iter()
            .any(|d| same(&d.category, &d.package, &d.atom));
    if !has_report {
        return;
    }
    // The failing parent's own chain, innermost first.
    let mut chain: Vec<(String, String)> = Vec::new();
    let mut child = (fc.clone(), fp.clone());
    let mut cur = f.parent;
    let mut guard = 0usize;
    loop {
        let e = &entries[cur];
        let Some(line) = chain_node_line(e, ctx.root, &ctx.repos, ctx.config, &child) else {
            break;
        };
        chain.push(line);
        if let Some(ai) = r.admitted_arg[cur] {
            chain.extend(ctx.top_level.chain_rows(&ctx.atoms[ai]));
            break;
        }
        let Some((p, _)) = r.admitted_by[cur] else {
            break;
        };
        child = (e.category.clone(), e.package.clone());
        cur = p;
        guard += 1;
        if guard > entries.len() {
            break;
        }
    }
    result.fail_fast_unreached = entries
        .iter()
        .filter(|e| matches!(e.outcome, PretendOutcome::NoVisibleCandidate))
        .filter(|e| e.category != fc || e.package != fp)
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    result
        .use_unsat_deps
        .retain(|d| same(&d.category, &d.package, &d.atom));
    for d in &mut result.use_unsat_deps {
        d.chain = chain.clone();
    }
    result
        .plain_miss_deps
        .retain(|d| same(&d.category, &d.package, &d.atom));
    for d in &mut result.plain_miss_deps {
        d.chain = chain.clone();
    }
    result
        .masked_deps
        .retain(|d| same(&d.category, &d.package, &d.atom));
    for d in &mut result.masked_deps {
        d.chain = chain.clone();
    }
    // Slot conflicts: only admitted instances, in admission order.
    let rank: HashMap<(String, String, String), usize> = r
        .admitted
        .iter()
        .enumerate()
        .filter_map(|(pos, &i)| {
            let e = &entries[i];
            merge_bound_version(&e.outcome)
                .map(|v| ((e.category.clone(), e.package.clone(), v.clone()), pos))
        })
        .collect();
    let parent_rank = |cpv: &str| -> Option<usize> {
        let (c, p, v) = split_cpv(cpv.split(':').next().unwrap_or(cpv))?;
        rank.get(&(c, p, v)).copied()
    };
    for c in &mut result.slot_conflicts {
        c.instances.retain(|inst| {
            rank.contains_key(&(c.category.clone(), c.package.clone(), inst.version.clone()))
        });
        c.instances.sort_by_key(|inst| {
            rank[&(c.category.clone(), c.package.clone(), inst.version.clone())]
        });
        for inst in &mut c.instances {
            inst.parents
                .retain(|p| p.parent_cpv.is_empty() || parent_rank(&p.parent_cpv).is_some());
        }
    }
    result.slot_conflicts.retain(|c| c.instances.len() >= 2);
    if let ResolveOutcome::Aborted { reason, .. } = &mut result.outcome
        && let AbortReason::UnsatisfiedAtom { parent_cpv, .. }
        | AbortReason::MaskedDep { parent_cpv, .. } = reason
    {
        let pe = &entries[f.parent];
        let mut pcpv = std::mem::take(parent_cpv);
        if let Some(v) = merge_bound_version(&pe.outcome) {
            pcpv = format!("{}/{}-{v}", pe.category, pe.package);
        }
        *reason = if masked_report {
            AbortReason::MaskedDep {
                atom: edge.atom.clone(),
                parent_cpv: pcpv,
            }
        } else {
            AbortReason::UnsatisfiedAtom {
                atom: edge.atom.clone(),
                parent_cpv: pcpv,
            }
        };
    }
}

/// Portage's `pkg_use_display` for a walked entry the replay placed in a
/// slot-conflict block: the flip-applied state, grouped into `USE` +
/// `USE_EXPAND`. `None` when the candidate or its metadata is unreadable; the
/// caller then keeps the pre-replay display.
// Portage: UseFlagDisplay.pkg_use_display; _pkg_use_enabled
pub(crate) fn replay_conflict_use_display(
    ctx: &ResolveCtx<'_>,
    entry: &GraphEntry,
    version: &str,
) -> Option<Vec<(String, String)>> {
    let candidates = ctx.repo_candidates(&entry.category, &entry.package).ok()?;
    let cand = candidates
        .iter()
        .filter(|c| c.version == version)
        .filter(|c| entry.repo_name.as_deref().is_none_or(|r| r == c.repo_name))
        .max_by_key(|c| c.repo_priority)
        .cloned()?;
    let pf = format!("{}-{version}", entry.package);
    let metadata = repo_aux_metadata(&cand.repo_location, &entry.category, &pf).ok()?;
    let (_, base) = candidate_iuse_and_use(&cand, &entry.category, &entry.package, ctx.config)?;
    let mut modified: HashSet<String> = base.iter().cloned().collect();
    for (flag, on) in &entry.use_flags_display {
        if *on {
            modified.insert(flag.clone());
        } else {
            modified.remove(flag);
        }
    }
    Some(assemble_tree_pkg_use_display(
        AssembleTreePkgUseDisplayArgs {
            cand: &cand,
            metadata: &metadata,
            enabled: &modified,
            config: ctx.config,
            category: &entry.category,
            package: &entry.package,
        },
    ))
}

/// A slot-conflict block as Portage's package tracker holds it after the
/// replayed walk: instances in admission order, each instance's parents every
/// edge that landed on it in walk order, each `USE="…"` the flip-applied
/// display. Conflicts the replay cannot place are left as they are.
// Portage: depgraph.py package tracker; UseFlagDisplay.pkg_use_display
pub(crate) fn replay_slot_conflicts(
    ctx: &ResolveCtx<'_>,
    entries: &[GraphEntry],
    r: &merge_order::WalkReplay,
    conflicts: &mut [SlotConflict],
) {
    let find = |c: &str, p: &str, v: &str| {
        entries.iter().position(|e| {
            e.category == c
                && e.package == p
                && merge_bound_version(&e.outcome).is_some_and(|x| x == v)
        })
    };
    let pos: HashMap<usize, usize> = r
        .admitted
        .iter()
        .enumerate()
        .map(|(k, &i)| (i, k))
        .collect();
    for c in conflicts.iter_mut() {
        let idx: Vec<Option<usize>> = c
            .instances
            .iter()
            .map(|inst| {
                find(&c.category, &c.package, &inst.version).filter(|i| pos.contains_key(i))
            })
            .collect();
        if idx.iter().any(Option::is_none) {
            continue;
        }
        for (inst, i) in c.instances.iter_mut().zip(idx.iter().flatten()) {
            let parents: Vec<SlotConflictParent> = r
                .edges
                .iter()
                .filter(|(_, _, t)| t == i)
                .filter_map(|&(p, ei, _)| {
                    let pe = &entries[p];
                    let v = merge_bound_version(&pe.outcome)?;
                    let (sub, repo, slot) =
                        slot_conflict_meta(ctx.gate(), &pe.category, &pe.package, v);
                    Some(SlotConflictParent {
                        parent_cpv: format!(
                            // match-str-ok: slot_conflict_meta tuple of an entry, not a Candidate
                            "{}/{}-{v}:{slot}/{sub}::{repo}",
                            pe.category, pe.package
                        ),
                        atom: pe.deps[ei].atom.clone(),
                        use_display: replay_conflict_use_display(ctx, pe, v)
                            .unwrap_or_else(|| pe.use_expand_display.clone()),
                        installed: false,
                    })
                })
                .collect();
            if !parents.is_empty() {
                inst.parents = parents;
            }
            let version = inst.version.clone();
            if let Some(disp) = replay_conflict_use_display(ctx, &entries[*i], &version) {
                inst.use_display = disp;
            }
        }
        let mut order: Vec<(usize, SlotConflictInstance)> = idx
            .iter()
            .flatten()
            .map(|i| pos[i])
            .zip(c.instances.drain(..))
            .collect();
        order.sort_by_key(|(k, _)| *k);
        c.instances = order.into_iter().map(|(_, inst)| inst).collect();
    }
}

/// The USE changes the replayed walk needed on this pass (beyond what `base`
/// already carried) applied to the entries they land on, and recorded in
/// `changes` when the pass itself did not record them, with the first
/// requester needing the change as the chain trigger.
// Portage: depgraph.py, _pkg_use_enabled
pub(crate) fn apply_replay_flips(
    ctx: &ResolveCtx<'_>,
    entries: &mut [GraphEntry],
    r: &merge_order::WalkReplay,
    base: &HashMap<(String, String), HashMap<String, bool>>,
    changes: &mut Vec<AutounmaskChange>,
) {
    let origin_cp: HashMap<(String, String), (String, String)> = r
        .flip_origin
        .iter()
        .map(|(cp, &(p, _))| {
            (
                cp.clone(),
                (entries[p].category.clone(), entries[p].package.clone()),
            )
        })
        .collect();
    let mut needed: Vec<&(String, String)> = r.needed.keys().collect();
    needed.sort();
    for cp in needed {
        let flags = &r.needed[cp];
        let mut new: Vec<(String, bool)> = flags
            .iter()
            .filter(|(f, v)| base.get(cp).and_then(|m| m.get(*f)) != Some(v))
            .map(|(f, v)| (f.clone(), *v))
            .collect();
        if new.is_empty() {
            continue;
        }
        new.sort();
        let Ok(cands) = ctx.repo_candidates(&cp.0, &cp.1) else {
            continue;
        };
        let of_package = |e: &GraphEntry| {
            e.category == cp.0 && e.package == cp.1 && e.source == CandidateSource::Ebuild
        };
        // Another version of the package needs no change. A change an earlier
        // walk found names no entry here.
        let named = r.flipped.iter().any(|&i| of_package(&entries[i]));
        for (_, e) in entries
            .iter_mut()
            .enumerate()
            .filter(|(i, e)| of_package(e) && (!named || r.flipped.contains(i)))
        {
            let Some(version) = merge_bound_version(&e.outcome).cloned() else {
                continue;
            };
            if !new
                .iter()
                .all(|(f, _)| e.use_flags_display.iter().any(|(g, _)| g == f))
            {
                continue;
            }
            let Some(cand) = cands.iter().find(|c| {
                c.version == version && e.repo_name.as_deref().is_none_or(|r| r == c.repo_name)
            }) else {
                continue;
            };
            // A flip the pass's own walk already folded keeps its display,
            // which compares against the installed instance.
            let folded = new
                .iter()
                .all(|(f, on)| e.use_flags_display.iter().any(|(g, v)| g == f && v == on));
            if !folded {
                rerender_flipped(ctx, e, cand, cp, &new);
            }
            let atom = autounmask_use_atom_form(cand, &cands, &cp.0, &cp.1, ctx.config);
            let token = new
                .iter()
                .map(|(f, on)| if *on { f.clone() } else { format!("-{f}") })
                .collect::<Vec<_>>()
                .join(" ");
            if !changes.iter().any(|c| c.atom == atom && c.token == token) {
                changes.push(AutounmaskChange {
                    atom,
                    token,
                    dep_chain: Vec::new(),
                    trigger: origin_cp.get(cp).cloned(),
                    mask_entry: None,
                });
            }
        }
    }
}

/// Applies `new` to `e`'s USE columns and re-renders them.
fn rerender_flipped(
    ctx: &ResolveCtx<'_>,
    e: &mut GraphEntry,
    cand: &Candidate,
    cp: &(String, String),
    new: &[(String, bool)],
) {
    for (f, on) in new {
        for (g, v) in e.use_flags_display.iter_mut() {
            if g == f {
                *v = *on;
            }
        }
    }
    let cpv = cand.match_str(&cp.0, &cp.1);
    let forced = forced_or_masked_flags(ForcedOrMaskedFlagsArgs {
        iuse: &cand.iuse,
        keywords: &cand.keywords,
        candidate_str: &cpv,
        build_id: cand.build_id.as_deref(),
        category: &cp.0,
        package: &cp.1,
        config: ctx.config,
    });
    let no_reinst = HashSet::new();
    e.use_expand_display = build_use_expand_display(BuildUseExpandDisplayArgs {
        use_flags_display: &e.use_flags_display,
        config: ctx.config,
        installed: None,
        forced: &forced,
        all_flags: true,
        reinst_flags: &no_reinst,
    });
    e.use_expand_display_p = build_use_expand_display(BuildUseExpandDisplayArgs {
        use_flags_display: &e.use_flags_display,
        config: ctx.config,
        installed: None,
        forced: &forced,
        all_flags: false,
        reinst_flags: &no_reinst,
    });
}
