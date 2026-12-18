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
            category: &cat,
            package: &pkg,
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
