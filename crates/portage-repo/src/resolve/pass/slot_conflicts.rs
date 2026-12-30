//! Solve the pass's slot conflicts directly where one instance can go, and drop the loser.

use crate::resolve::pass::*;
use portage_profile::Config;

/// Solve the pass's slot conflicts directly where one instance can go, and drop the loser.
pub(crate) fn solve_pass_slot_conflicts(
    state: &mut PassState,
    ctx: &ResolveCtx<'_>,
    bp: &BacktrackParams,
    config: &Config,
) {
    // Portage: depgraph.py, _resolve_conflicts (complete mode on a conflict)
    if !state.slot_conflicts.is_empty() && ctx.backtrack_max > 0 {
        ctx.slot_conflict_seen.set(true);
    }
    if !state.slot_conflicts.is_empty() {
        let solved = direct_solve_slot_conflicts(DirectSolveInput {
            conflicts: &state.slot_conflicts,
            entries: &state.entries,
            top_level: &ctx.top_level_cps,
            excluded: ctx.excluded,
            selective: ctx.selective,
            replace_cps: &bp.slot_operator_replace_installed,
            root: ctx.root,
            repos: &ctx.repos,
            config,
            gate: ctx.gate(),
        });
        if !solved.removed.is_empty() {
            // The kept instance takes over the removed row (one row per cp);
            // a removal with no keeper deletes it. Repointing keeps
            // `required_by`, merge order and USE wiring stable.
            for (c, p, r, k) in &solved.removed {
                let at = state.entries.iter().position(|e| {
                    e.category == *c
                        && e.package == *p
                        && merge_bound_version(&e.outcome) == Some(r)
                });
                let Some(idx) = at else {
                    continue;
                };
                if k.is_empty() {
                    state.entries.remove(idx);
                    continue;
                }
                repoint_entry(&mut state.entries[idx], ctx, config, k);
            }
            state.slot_conflicts = solved.surviving;
            state.skipped_updates.extend(solved.skipped);
        }
        // A repointed keeper was never walked, so what it needs may be missing
        // from the plan or refused by it.
        for (c, p, removed, keeper) in &solved.removed {
            if !keeper.is_empty()
                && keeper_lacks_something(state, ctx, config, (c, p, removed, keeper))
            {
                state
                    .keeper_needs_walk
                    .push((c.clone(), p.clone(), removed.clone()));
            }
        }
        // A repointed keeper was never walked, so its blockers are not pending:
        // flatten the keeper's ebuild dep strings for blocker tokens before
        // `resolve_blockers` runs. Only blockers (a merge dep would need a
        // second walk); installed keepers are exempt (vdb scan covers them).
        // Portage: depgraph.py, _validate_blockers
        for (c, p, _removed, k) in &solved.removed {
            if installed_candidates(ctx.root, c, p)
                .into_iter()
                .any(|(v, _, _)| v == *k)
            {
                continue;
            }
            let Some(keeper_cand) = ctx.repo_candidates(c, p).ok().and_then(|cs| {
                cs.iter()
                    .filter(|cand| cand.version == *k && cand.source == CandidateSource::Ebuild)
                    .max_by_key(|cand| cand.repo_priority)
                    .cloned()
            }) else {
                continue;
            };
            let pf = format!("{p}-{k}");
            let Ok(meta) = repo_aux_metadata(&keeper_cand.repo_location, c, &pf) else {
                continue;
            };
            let (_declared, enabled) = slot_conflict_flag_sets(ctx.gate(), config, c, p, k);
            // Repoint the kept version's own dependency edges; the removed
            // instance's deps are not the keeper's.
            refresh_repointed_keeper_deps(RefreshKeeperDepsArgs {
                state,
                ctx,
                category: c,
                package: p,
                version: k,
                meta: &meta,
                enabled: &enabled,
            });
            let owner_key = (c.clone(), p.clone());
            for dep_key in ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"] {
                let Some(dep_str) = meta.get(dep_key) else {
                    continue;
                };
                let running =
                    ctx.cross_root().is_some() && !matches!(dep_key, "RDEPEND" | "PDEPEND");
                let toks: Vec<String> = dep_str.split_whitespace().map(String::from).collect();
                let Ok(flat) = portage_use_reduce::use_reduce_flat(
                    &toks,
                    &enabled,
                    portage_use_reduce::MatchMode::Normal,
                ) else {
                    continue;
                };
                for tok in flat {
                    if tok == "||" {
                        continue;
                    }
                    if let Some(dep_atom) = parse_dep_atom(&tok, "pass_slot_conflicts")
                        && dep_atom.blocker != portage_dep::Blocker::None
                    {
                        let duplicate = state.pending_blockers.iter().any(|pb| {
                            pb.owner_key == owner_key
                                && pb.owner_version == *k
                                && pb.atom_str == tok
                                && pb.running == running
                        });
                        if !duplicate {
                            state.pending_blockers.push(PendingBlocker {
                                atom_str: tok,
                                strong: dep_atom.blocker == portage_dep::Blocker::Strong,
                                buildtime: dep_key == "DEPEND" || dep_key == "BDEPEND",
                                target_category: dep_atom.category,
                                target_package: dep_atom.package,
                                running,
                                owner_key: owner_key.clone(),
                                owner_version: k.clone(),
                                owner_merging: true,
                                owner_installed: false,
                            });
                        }
                    }
                }
            }
        }
    }
}

/// The values [`refresh_repointed_keeper_deps`] reads from its caller.
struct RefreshKeeperDepsArgs<'a> {
    state: &'a mut PassState,
    ctx: &'a ResolveCtx<'a>,
    category: &'a str,
    package: &'a str,
    version: &'a str,
    meta: &'a std::sync::Arc<HashMap<String, String>>,
    enabled: &'a HashSet<String>,
}

/// Replace a repointed merge entry's dependency edges with its own metadata's.
fn refresh_repointed_keeper_deps(args: RefreshKeeperDepsArgs<'_>) {
    let RefreshKeeperDepsArgs {
        state,
        ctx,
        category,
        package,
        version,
        meta,
        enabled,
    } = args;
    let Some(idx) = state.entries.iter().position(|e| {
        e.category == category
            && e.package == package
            && merge_bound_version(&e.outcome).map(String::as_str) == Some(version)
    }) else {
        return;
    };
    let order_keys: &[&str] = if state.entries[idx].targets_running_root {
        &["DEPEND", "BDEPEND", "RDEPEND", "IDEPEND", "PDEPEND"]
    } else {
        &["RDEPEND", "IDEPEND", "PDEPEND", "DEPEND", "BDEPEND"]
    };
    let deps = merge_order::dep_edges_from_metadata(meta, enabled, order_keys, false);
    state.entries[idx].deps = deps;
    let running = state.entries[idx].targets_running_root;
    crate::mark_cross_edges(
        &mut state.entries[idx].deps,
        ctx.cross_root().is_some(),
        running,
    );
    state.entries[idx].dep_input = Some(std::sync::Arc::new(DepInput {
        metadata: meta.clone(),
        use_flags: enabled.clone(),
    }));
}

/// Whether a merge keeper has a dependency that neither the plan nor an
/// installed package the plan leaves alone satisfies.
fn keeper_lacks_something(
    state: &PassState,
    ctx: &ResolveCtx<'_>,
    config: &Config,
    (category, package, removed, version): (&str, &str, &str, &str),
) -> bool {
    let kept_as_installed = installed_candidates(ctx.root, category, package)
        .iter()
        .any(|(v, _, _)| v == version)
        && (removed == version
            || keeper_use_changes(ctx, config, category, package, version).is_empty());
    if ctx.nodeps || kept_as_installed {
        return false;
    }
    let Some(candidate) = keeper_ebuild(ctx, category, package, version) else {
        return false;
    };
    let pf = format!("{package}-{version}");
    let Ok(meta) = repo_aux_metadata(&candidate.repo_location, category, &pf) else {
        return false;
    };
    let (_declared, enabled) =
        slot_conflict_flag_sets(ctx.gate(), config, category, package, version);
    // With two roots the build dependencies are not this root's.
    let keys: &[&str] = if ctx.cross_root().is_some() {
        &["RDEPEND", "PDEPEND"]
    } else {
        &["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"]
    };
    keys.iter()
        .filter_map(|key| meta.get(*key))
        .filter_map(|text| {
            let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
            crate::resolve::cycle_report::reduced_dep_tree(&tokens, &enabled)
        })
        .any(|tree| !tree.iter().all(|node| is_met(node, state, ctx, config)))
}

fn is_met(node: &DepTree, state: &PassState, ctx: &ResolveCtx<'_>, config: &Config) -> bool {
    match node {
        DepTree::Atom(text) => {
            let Some(atom) = parse_dep_atom(text, "keeper_walk") else {
                return true;
            };
            atom.blocker != portage_dep::Blocker::None
                || pprovided_matches(text, &config.package_provided)
                || atom_matches_graph(text, &state.entries, config, &HashSet::new())
                || left_installed_matches(text, &atom, state, ctx, config)
        }
        DepTree::AllOf(children) => children.iter().all(|n| is_met(n, state, ctx, config)),
        DepTree::AnyOf(children) => {
            children.is_empty() || children.iter().any(|n| is_met(n, state, ctx, config))
        }
    }
}

/// Whether an installed instance the plan does not replace satisfies `atom`
/// (`text` when parsed).
fn left_installed_matches(
    text: &str,
    atom: &portage_dep::Atom,
    state: &PassState,
    ctx: &ResolveCtx<'_>,
    config: &Config,
) -> bool {
    let (category, package) = (&atom.category, &atom.package);
    let use_deps = atom.use_deps.as_deref().unwrap_or_default();
    installed_candidates(ctx.root, category, package)
        .iter()
        .filter(|(_, slot, _)| {
            !state.entries.iter().any(|e| {
                (&e.category, &e.package) == (category, package)
                    && merge_bound_version(&e.outcome).is_some()
                    && e.slot.as_ref() == Some(slot)
            })
        })
        .any(|(version, slot, sub_slot)| {
            // match-str-ok: an installed instance, not a Candidate
            let found = format!("{category}/{package}-{version}:{slot}/{sub_slot}");
            portage_dep::match_from_list(portage_dep::without_use(text), &[found.as_str()])
                .is_some_and(|m| !m.is_empty())
                && installed_entry_satisfies_use(
                    ctx.root,
                    category,
                    package,
                    version,
                    use_deps,
                    &config.iuse_effective,
                )
        })
}

fn keeper_ebuild(
    ctx: &ResolveCtx<'_>,
    category: &str,
    package: &str,
    version: &str,
) -> Option<Candidate> {
    ctx.repo_candidates(category, package).ok().and_then(|cs| {
        cs.iter()
            .filter(|c| c.version == version && c.source == CandidateSource::Ebuild)
            .max_by_key(|c| c.repo_priority)
            .cloned()
    })
}

/// The flags for which `--newuse` or `--changed-use` rebuilds the installed
/// `version` a dropped instance gives way to; empty when it stays as it is.
fn keeper_use_changes(
    ctx: &ResolveCtx<'_>,
    config: &Config,
    category: &str,
    package: &str,
    version: &str,
) -> Vec<String> {
    if !(ctx.newuse || ctx.changed_use) {
        return Vec::new();
    }
    keeper_ebuild(ctx, category, package, version)
        .and_then(|candidate| {
            reinstall_flags_for_use_change(ReinstallFlagsForUseChangeArgs {
                root: ctx.root,
                category,
                package,
                candidate: &candidate,
                config,
                newuse: ctx.newuse,
            })
        })
        .unwrap_or_default()
}

/// Turns the row of a dropped instance into the row of its keeper `version`: no
/// merge when that is installed, else an update of what its slot holds or a new
/// package. Slot data comes from the vdb or the tree.
// Portage: depgraph.py, _get_installed_best (slot_atom match)
fn repoint_entry(entry: &mut GraphEntry, ctx: &ResolveCtx<'_>, config: &Config, version: &str) {
    let cp = (entry.category.clone(), entry.package.clone());
    let installed = installed_candidates(ctx.root, &cp.0, &cp.1);
    if let Some((_, slot, sub_slot)) = installed.iter().find(|(v, _, _)| v == version) {
        entry.repo_name = Some(installed_pkg_repo(ctx.root, &cp.0, &cp.1, version));
        entry.slot = Some(slot.clone());
        entry.sub_slot = Some(sub_slot.clone());
        let (iuse, enabled) = installed_pkg_iuse_and_use(ctx.root, &cp.0, &cp.1, version);
        entry.use_flags_display = iuse
            .into_iter()
            .map(|flag| (flag.clone(), enabled.contains(&flag)))
            .collect();
        // A dropped rebuild of this same version is not brought back.
        let changed_flags = if merge_bound_version(&entry.outcome).is_some_and(|v| v == version) {
            Vec::new()
        } else {
            keeper_use_changes(ctx, config, &cp.0, &cp.1, version)
        };
        if changed_flags.is_empty() {
            entry.outcome = PretendOutcome::AlreadyInstalled {
                version: version.to_string(),
            };
            return;
        }
        entry.outcome = PretendOutcome::Reinstall {
            version: version.to_string(),
            changed_flags,
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        };
        let row = std::slice::from_mut(entry);
        refresh_entry_use_display(ctx.gate(), row, ctx.root, &cp, config);
        return;
    }
    let (sub_slot, repo, slot) = slot_conflict_meta(ctx.gate(), &cp.0, &cp.1, version);
    let held = installed
        .into_iter()
        .filter(|(_, s, _)| *s == slot)
        .map(|(v, _, _)| v)
        .max_by(|a, b| vercmp_ordering(a, b));
    entry.slot = Some(slot);
    entry.sub_slot = Some(sub_slot);
    entry.repo_name = Some(repo);
    let to = version.to_string();
    entry.outcome = match held {
        Some(from) if vercmp_ordering(version, &from) == Ordering::Less => {
            PretendOutcome::Downgrade { from, to }
        }
        Some(from) => PretendOutcome::Upgrade { from, to },
        None => PretendOutcome::New { version: to },
    };
    let row = std::slice::from_mut(entry);
    refresh_entry_use_display(ctx.gate(), row, ctx.root, &cp, config);
}
