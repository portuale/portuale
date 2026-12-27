//! Solving an unresolved dependency cycle without a backtracking mask.

use crate::*;
use portage_profile::Config;

/// Try to break an unresolved cycle by applying the smallest USE change that
/// removes one cycle edge, through the normal autounmask path. Returns whether
/// a change was recorded for a restart.
// Portage: depgraph.py, _solve_cycle_with_use_changes
pub(crate) fn solve_cycle_with_use_changes(
    ctx: &ResolveCtx<'_>,
    config: &Config,
    pass: &PassResult,
    grown: &mut BacktrackParams,
    cycles: &[Vec<usize>],
) -> bool {
    if !grown.autounmask_suggest_use {
        return false;
    }
    let Some(cycle) = cycle_cpvs(&pass.entries, cycles) else {
        return false;
    };
    let autounmask_changes: Vec<AutounmaskChange> = pass
        .autounmask_use_changes
        .iter()
        .cloned()
        .chain(pass.use_change_overlay.iter().cloned())
        .collect();
    let (max_affecting_use, _) = circular_max_use_flags(config);
    let suggestions = circular_dep_search(CircularDepSearchArgs {
        cycle: &cycle,
        repos: &ctx.repos,
        config,
        autounmask_use_changes: &autounmask_changes,
        entries: &pass.entries,
        max_affecting_use,
    })
    .suggestions;
    if suggestions.is_empty() {
        return false;
    }
    let mut eval_config = config.clone();
    eval_config.autounmask_use = autounmask_use_tier(&grown.autounmask_use_config);

    // The least disruptive solution first: fewest changed flags, then fewest
    // enabled, then sorted changes, then CPV.
    let mut candidates: Vec<CircularSuggestion> = suggestions
        .into_iter()
        .filter(|suggestion| {
            let Some((cat, pkg, ver)) = split_cpv(&suggestion.parent_cpv) else {
                return false;
            };
            let Some(cand) = repo_candidate(ctx, &cat, &pkg, &ver) else {
                return false;
            };
            let cand_str = cand.match_str(&cat, &pkg);
            let user = user_requested_use_flags(&eval_config, &cand_str, &cat, &pkg);
            !suggestion
                .changes
                .iter()
                .any(|(flag, _)| user.contains(flag))
        })
        .collect();
    candidates.sort_by(|a, b| {
        let key = |s: &CircularSuggestion| {
            let mut changes = s.changes.clone();
            changes.sort();
            (
                changes.len(),
                changes.iter().filter(|(_, state)| *state).count(),
                changes,
                s.parent_cpv.clone(),
            )
        };
        key(a).cmp(&key(b))
    });

    // Checked before any USE change is applied, since that changes the USE
    // the transient build is compared against.
    let cycle_break_candidates = if !ctx.cycle_break {
        let sols = cycle_break_solutions_for_cycle(CycleBreakSolutionsArgs {
            cycle: &cycle,
            entries: &pass.entries,
            repos: &ctx.repos,
            config,
            autounmask_use_changes: &autounmask_changes,
        });
        cycle_break_candidates(CycleBreakCandidatesArgs {
            entries: &pass.entries,
            cycle: &cycle,
            solutions: &sols,
            schedule: &grown.cycle_break,
            bases: None,
            reaching: false,
            roots: &ctx.roots(),
            config,
        })
    } else {
        Vec::new()
    };
    for suggestion in candidates {
        let Some((cat, pkg, ver)) = split_cpv(&suggestion.parent_cpv) else {
            continue;
        };
        let Some(cand) = repo_candidate(ctx, &cat, &pkg, &ver) else {
            continue;
        };
        if !pass.entries.iter().any(|entry| {
            entry.category == cat
                && entry.package == pkg
                && merge_bound_version(&entry.outcome) == Some(&ver)
        }) {
            continue;
        }
        let all_cands = ctx
            .repo_candidates(&cat, &pkg)
            .map(|c| c.as_ref().clone())
            .unwrap_or_default();
        let cand_str = cand.match_str(&cat, &pkg);
        let old_use = effective_use_flags(EffectiveUseFlagsArgs {
            config: &eval_config,
            iuse: &cand.iuse,
            keywords: &cand.keywords,
            candidate_str: &cand_str,
            build_id: cand.build_id.as_deref(),
            eapi: &cand.eapi,
            masked_use: &cand.masked_use,
            category: &cat,
            package: &pkg,
            restrict: &cand.restrict,
            properties: &cand.properties,
        });
        let mut new_use = old_use.as_ref().clone();
        let declared: HashSet<String> = cand
            .iuse
            .split_whitespace()
            .map(|t| t.trim_start_matches(['+', '-']).to_string())
            .collect();
        let existing_changes = grown.autounmask_use_config.get(&(cat.clone(), pkg.clone()));
        let mut changed: Vec<(String, bool)> = Vec::new();
        let mut conflict = false;
        for (flag, state) in &suggestion.changes {
            if !declared.contains(flag) {
                continue;
            }
            if let Some(existing) = existing_changes.and_then(|m| m.get(flag))
                && existing != state
            {
                conflict = true;
                break;
            }
            if *state {
                if !new_use.contains(flag) {
                    new_use.insert(flag.clone());
                    changed.push((flag.clone(), true));
                }
            } else if new_use.remove(flag) {
                changed.push((flag.clone(), false));
            }
        }
        if conflict || new_use == *old_use {
            continue;
        }
        let forced = forced_or_masked_flags(ForcedOrMaskedFlagsArgs {
            iuse: &cand.iuse,
            keywords: &cand.keywords,
            candidate_str: &cand_str,
            build_id: cand.build_id.as_deref(),
            category: &cat,
            package: &pkg,
            config: &eval_config,
        });
        if changed.iter().any(|(flag, _)| forced.contains(flag)) {
            continue;
        }
        let bucket = grown
            .autounmask_use_config
            .entry((cat.clone(), pkg.clone()))
            .or_default();
        for (flag, state) in &changed {
            bucket.insert(flag.clone(), *state);
        }
        let token = changed
            .iter()
            .map(|(flag, state)| {
                if *state {
                    flag.clone()
                } else {
                    format!("-{flag}")
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let atom = autounmask_use_atom_form(&cand, &all_cands, &cat, &pkg, &eval_config);
        if !grown
            .autounmask_use_change_records
            .iter()
            .any(|c| c.atom == atom && c.token == token)
        {
            grown.autounmask_use_change_records.push(AutounmaskChange {
                atom,
                token,
                dep_chain: Vec::new(),
                trigger: None,
                mask_entry: None,
            });
        }
        let mut sorted = suggestion.changes.clone();
        sorted.sort();
        if let Some(candidate) = cycle_break_candidates
            .iter()
            .find(|c| c.cpv == suggestion.parent_cpv && c.solution == sorted)
        {
            ctx.cycle_break_autounmask_hints
                .borrow_mut()
                .insert(candidate.cpv.clone(), candidate.solution.clone());
        }
        let mut c = ctx.config.clone();
        c.autounmask_use = autounmask_use_tier(&grown.autounmask_use_config);
        grown.backtrack_config = Some(c);
        return true;
    }
    false
}

/// The shortest cycle among the restart cycles, as CPV strings.
fn cycle_cpvs(entries: &[GraphEntry], cycles: &[Vec<usize>]) -> Option<Vec<String>> {
    cycles
        .iter()
        .filter_map(|cycle| {
            let cpvs: Vec<String> = cycle
                .iter()
                .map(|&i| merge_bound_cpv(&entries[i]))
                .collect::<Option<Vec<_>>>()?;
            (!cpvs.is_empty()).then_some(cpvs)
        })
        .min_by_key(Vec::len)
}

fn repo_candidate(
    ctx: &ResolveCtx<'_>,
    category: &str,
    package: &str,
    version: &str,
) -> Option<Candidate> {
    let candidates = ctx.repo_candidates(category, package).ok()?;
    candidates
        .iter()
        .filter(|c| c.source == CandidateSource::Ebuild && c.version == version)
        .max_by_key(|c| c.repo_priority)
        .cloned()
}

/// Try to break an unresolved cycle by masking a newer member so an older
/// version that does not depend on the next cycle member is selected.
/// Returns whether a mask was recorded for a restart.
// Portage: depgraph.py, _solve_cycle_with_older_version
pub(crate) fn solve_cycle_with_older_version(
    ctx: &ResolveCtx<'_>,
    config: &Config,
    pass: &PassResult,
    grown: &mut BacktrackParams,
    cycles: &[Vec<usize>],
) -> bool {
    let Some(cycle) = cycles
        .iter()
        .filter(|c| {
            !c.is_empty()
                && c.iter()
                    .all(|&i| merge_bound_cpv(&pass.entries[i]).is_some())
        })
        .min_by_key(|c| c.len())
    else {
        return false;
    };
    for (index, &pkg_index) in cycle.iter().enumerate() {
        let pkg = &pass.entries[pkg_index];
        let Some(pkg_ver) = merge_bound_version(&pkg.outcome).cloned() else {
            continue;
        };
        if matches!(pkg.outcome, PretendOutcome::AlreadyInstalled { .. }) {
            continue;
        }
        let pkg_slot = pkg.slot.clone().unwrap_or_else(|| "0".to_string());
        let pkg_ref = package_ref(pkg);
        if package_is_masked(&grown.runtime_pkg_mask, &pkg_ref) {
            continue;
        }
        let child_index = cycle[(index + 1) % cycle.len()];
        let child = &pass.entries[child_index];
        let Some(child_match) = entry_match_str(child) else {
            continue;
        };
        let installed_max = installed_candidates(ctx.root, &pkg.category, &pkg.package)
            .into_iter()
            .filter(|(_, slot, _)| slot == &pkg_slot)
            .map(|(version, _, _)| version)
            .max_by(|a, b| vercmp_ordering(a, b));
        let slot_atom = format!("{}/{}:{pkg_slot}", pkg.category, pkg.package);
        let parent_atoms = parent_atoms_for(ctx, pass, &pkg.category, &pkg.package);

        let mut candidates: Vec<(Candidate, bool)> = Vec::new();
        if let Ok(ebuilds) = ctx.repo_candidates(&pkg.category, &pkg.package) {
            candidates.extend(
                ebuilds
                    .iter()
                    .filter(|c| c.source == CandidateSource::Ebuild)
                    .cloned()
                    .map(|c| (c, false)),
            );
        }
        if ctx.usepkg || ctx.usepkgonly || ctx.getbinpkg {
            let mut bins = list_binary_candidates(&ctx.local_binpkg, &pkg.category, &pkg.package);
            if ctx.getbinpkg {
                bins.extend(list_remote_binary_candidates(
                    &config.binrepos,
                    ctx.root,
                    &ctx.local_binpkg,
                    &pkg.category,
                    &pkg.package,
                ));
            }
            candidates.extend(bins.into_iter().map(|c| (c, true)));
        }

        let mut usable = false;
        for (candidate, _binary) in &candidates {
            if candidate.slot != pkg_slot {
                continue;
            }
            let cand_str = candidate.match_str(&pkg.category, &pkg.package);
            if !portage_dep::match_from_list(&slot_atom, &[cand_str.as_str()])
                .is_some_and(|m| !m.is_empty())
            {
                continue;
            }
            if vercmp_ordering(&candidate.version, &pkg_ver) != std::cmp::Ordering::Less {
                continue;
            }
            if !is_visible(candidate, &pkg.category, &pkg.package, config) {
                continue;
            }
            if let Some(installed) = &installed_max
                && vercmp_ordering(&candidate.version, installed) == std::cmp::Ordering::Less
            {
                continue;
            }
            if candidate_depends_on(candidate, &pkg.category, &pkg.package, &child_match, config) {
                continue;
            }
            let use_flags = candidate_use_flags(candidate, &pkg.category, &pkg.package, config);
            let declared: HashSet<String> = candidate
                .iuse
                .split_whitespace()
                .map(|t| t.trim_start_matches(['+', '-']).to_string())
                .collect();
            if !parent_atoms.iter().all(|atom_text| {
                atom_matches_candidate(
                    atom_text,
                    (&pkg.category, &pkg.package),
                    &cand_str,
                    &declared,
                    &use_flags,
                )
            }) {
                continue;
            }
            usable = true;
            break;
        }
        if !usable {
            continue;
        }
        let members: Vec<CircularPackageRef> = cycle
            .iter()
            .filter(|&&i| i != pkg_index)
            .map(|&i| package_ref(&pass.entries[i]))
            .collect();
        let neg = if pkg.source == CandidateSource::Binary {
            binary_mask_neg(
                &pkg.category,
                &pkg.package,
                &pkg_ver,
                pkg.build_id.as_deref(),
            )
        } else {
            format!("!={}/{}-{pkg_ver}", pkg.category, pkg.package)
        };
        let bucket = grown
            .runtime_pkg_mask
            .entry((pkg.category.clone(), pkg.package.clone()))
            .or_default();
        if let Some(existing) = bucket.iter_mut().find(|m| m.neg == neg) {
            existing.reason = MaskReason::CircularDependency {
                package: pkg_ref,
                members,
            };
        } else {
            bucket.push(MaskEntry {
                neg: neg.clone(),
                reason: MaskReason::CircularDependency {
                    package: pkg_ref,
                    members,
                },
            });
            grown
                .mask_order
                .push(((pkg.category.clone(), pkg.package.clone()), neg));
        }
        return true;
    }
    false
}

fn package_ref(entry: &GraphEntry) -> CircularPackageRef {
    CircularPackageRef {
        category: entry.category.clone(),
        package: entry.package.clone(),
        version: merge_bound_version(&entry.outcome)
            .cloned()
            .unwrap_or_default(),
        slot: entry.slot.clone(),
        sub_slot: entry.sub_slot.clone(),
        repo_name: entry.repo_name.clone(),
        source: entry.source,
        build_id: entry.build_id.clone(),
    }
}

fn entry_match_str(entry: &GraphEntry) -> Option<String> {
    let version = merge_bound_version(&entry.outcome)?;
    let mut out = format!("{}/{}-{version}", entry.category, entry.package);
    if let Some(slot) = &entry.slot {
        out.push(':');
        out.push_str(slot);
        if let Some(sub) = &entry.sub_slot {
            out.push('/');
            out.push_str(sub);
        }
    }
    if let Some(repo) = &entry.repo_name {
        out.push_str("::");
        out.push_str(repo);
    }
    Some(out)
}

fn package_is_masked(
    masks: &HashMap<(String, String), Vec<MaskEntry>>,
    package: &CircularPackageRef,
) -> bool {
    let plain = format!(
        "!={}/{}-{}",
        package.category, package.package, package.version
    );
    let binary = binary_mask_neg(
        &package.category,
        &package.package,
        &package.version,
        package.build_id.as_deref(),
    );
    masks
        .get(&(package.category.clone(), package.package.clone()))
        .is_some_and(|bucket| {
            bucket.iter().any(|m| {
                m.neg == plain || (package.source == CandidateSource::Binary && m.neg == binary)
            })
        })
}

/// Every parent atom recorded for `category/package`: pullers from the walk
/// plus top-level argument atoms.
fn parent_atoms_for(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    category: &str,
    package: &str,
) -> Vec<String> {
    let mut atoms: Vec<String> = Vec::new();
    if let Some(triples) = pass
        .slot_pullers
        .get(&(category.to_string(), package.to_string()))
    {
        for (_, _, _, atom) in triples {
            if !atoms.contains(atom) {
                atoms.push(atom.clone());
            }
        }
    }
    for atom_text in ctx.atoms {
        if let Some(atom) = parse_dep_atom(atom_text, "cycle_older_parent_atoms")
            && atom.category == category
            && atom.package == package
            && atom.blocker == portage_dep::Blocker::None
            && !atom.package.is_empty()
            && !atoms.contains(atom_text)
        {
            atoms.push(atom_text.clone());
        }
    }
    atoms
}

fn candidate_use_flags(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &Config,
) -> HashSet<String> {
    if candidate.source == CandidateSource::Binary {
        return candidate.binary_use.clone().unwrap_or_default();
    }
    let candidate_str = candidate.match_str(category, package);
    effective_use_flags(EffectiveUseFlagsArgs {
        config,
        iuse: &candidate.iuse,
        keywords: &candidate.keywords,
        candidate_str: &candidate_str,
        build_id: candidate.build_id.as_deref(),
        eapi: &candidate.eapi,
        masked_use: &candidate.masked_use,
        category,
        package,
        restrict: &candidate.restrict,
        properties: &candidate.properties,
    })
    .as_ref()
    .clone()
}

fn atom_matches_candidate(
    atom_text: &str,
    cp: (&str, &str),
    candidate_str: &str,
    declared: &HashSet<String>,
    use_flags: &HashSet<String>,
) -> bool {
    let Some(atom) = parse_dep_atom(atom_text, "cycle_older_parent_atom") else {
        return false;
    };
    if atom.package.is_empty() || atom.blocker != portage_dep::Blocker::None {
        return true;
    }
    if atom.category != cp.0 || atom.package != cp.1 {
        return true;
    }
    if !portage_dep::match_from_list(atom_text, &[candidate_str]).is_some_and(|m| !m.is_empty()) {
        return false;
    }
    match &atom.use_deps {
        Some(use_deps) if !use_deps.is_empty() => {
            portage_dep::use_deps_satisfied(use_deps, declared, use_flags)
        }
        _ => true,
    }
}

/// Whether a merge-order-constraining dependency of `candidate` matches the
/// cycle child: IDEPEND/RDEPEND always, build-time keys only for an unbuilt
/// ebuild. PDEPEND does not constrain merge order and is ignored.
// Portage: depgraph.py, _depends_on
fn candidate_depends_on(
    candidate: &Candidate,
    category: &str,
    package: &str,
    child_match: &str,
    config: &Config,
) -> bool {
    let built = candidate.source == CandidateSource::Binary;
    let keys: &[&str] = if built {
        &["IDEPEND", "RDEPEND"]
    } else {
        &["BDEPEND", "DEPEND", "IDEPEND", "RDEPEND"]
    };
    let use_flags = candidate_use_flags(candidate, category, package, config);
    let metadata = if built {
        None
    } else {
        match repo_aux_metadata(
            &candidate.repo_location,
            category,
            &format!("{package}-{}", candidate.version),
        ) {
            Ok(metadata) => Some(metadata),
            Err(_) => return true,
        }
    };
    for key in keys {
        let text = if built {
            candidate.binary_deps.get(*key).map(String::as_str)
        } else {
            metadata
                .as_ref()
                .and_then(|m| m.get(*key))
                .map(String::as_str)
        };
        let Some(text) = text.filter(|text| !text.trim().is_empty()) else {
            continue;
        };
        let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
        let Ok(reduced) = portage_use_reduce::use_reduce_flat(
            &tokens,
            &use_flags,
            portage_use_reduce::MatchMode::Normal,
        ) else {
            return true;
        };
        for token in reduced {
            let Some(atom) = parse_dep_atom(&token, "cycle_older_depends_on") else {
                return true;
            };
            if atom.blocker != portage_dep::Blocker::None {
                continue;
            }
            if portage_dep::match_from_list(&token, &[child_match]).is_some_and(|m| !m.is_empty()) {
                return true;
            }
        }
    }
    false
}

/// USE flags explicitly requested by the user for one candidate: user
/// `package.use`, global `make.conf`/environment USE and `FEATURES=test`.
// Portage: depgraph.py, _user_requested_use_flags
pub(crate) fn user_requested_use_flags(
    config: &Config,
    candidate_str: &str,
    category: &str,
    package: &str,
) -> HashSet<String> {
    let mut flags = HashSet::new();
    let mut add = |tokens: &[String]| {
        for token in tokens {
            let flag = token.trim_start_matches(['-', '+']);
            if !flag.is_empty() {
                flags.insert(flag.to_string());
            }
        }
    };
    let puse = user_package_use_tokens(config, candidate_str, category, package);
    add(&puse);
    add(&config.conf_use_tokens);
    add(&config.env_use_tokens);
    add(&config.features_use);
    let matching_env: Vec<String> =
        config_entries_matching(&config.package_env_use, candidate_str, category, package)
            .into_iter()
            .flat_map(|(_, tokens)| tokens.iter().cloned())
            .collect();
    add(&matching_env);
    flags
}
