//! The PubGrub solve driver: autounmask relaxation, stale-binary masking, holder/tree-pin holds and fixpoint rounds.

use crate::solver_bridge::*;

/// The strict solve first; when it fails and an autounmask kind is allowed,
/// re-solve over a pool relaxed one level at a time (least invasive first) and
/// return the first plan that stands, carrying the changes it needs. Strict
/// first so an accepted-as-is solution is never replaced by a relaxed one, and
/// a plan the default search finds comes before a relaxed one or a refusal.
/// Requested atoms that `package.provided` satisfies are left out and reported.
// Portage: depgraph.py, _autounmask_levels (per-level retry)
pub(crate) fn resolve_pubgrub(req: &ResolveRequest) -> Result<GraphResult, String> {
    let (provided, atoms): (Vec<String>, Vec<String>) = req
        .atoms
        .iter()
        .cloned()
        .partition(|atom| crate::pprovided_matches(atom, &req.config.package_provided));
    if !provided.is_empty() {
        let mut wanted = req.clone();
        wanted.atoms = atoms;
        return resolve_pubgrub(&wanted).map(|mut result| {
            result.pprovided_atoms = provided;
            result
        });
    }
    let strict = resolve_pubgrub_unstale(req, Relax::default());
    if matches!(&strict, Ok(r) if !reports_failure(r)) {
        return strict;
    }
    if let Ok(walk) = super::backtracking_resolve(req)
        && !reports_failure(&walk)
    {
        return Ok(walk);
    }
    for (license, keywords, masks) in super::autounmask_levels((
        req.autounmask_suggest_license,
        req.autounmask_suggest_keywords,
        req.autounmask_suggest_masks,
    )) {
        let relaxed = resolve_pubgrub_unstale(
            req,
            Relax {
                license,
                keywords,
                masks,
            },
        );
        if matches!(&relaxed, Ok(r) if !reports_failure(r)) {
            return relaxed;
        }
    }
    strict
}

/// Most re-solves one request spends masking stale binaries.
pub(crate) const STALE_BINARY_MAX_ROUNDS: usize = 8;

/// Solve; when a planned binary's built `:S/SS=` dep no longer matches how the
/// plan leaves that slot, mask that binary (its ebuild stays offered) and solve
/// again, until nothing is stale.
// Portage: depgraph.py, _slot_change_backtrack (slot_operator_mask_built)
pub(crate) fn resolve_pubgrub_unstale(
    req: &ResolveRequest,
    relax: Relax,
) -> Result<GraphResult, String> {
    let repos = find_repos(&req.config_root).map_err(|e| format!("finding repos: {e}"))?;
    let mut result = resolve_pubgrub_rounds(req, relax)?;
    settle_removal_orphans(req, &repos, &mut result)?;
    // A blocker that a kept installed package forbids: its owner's next older
    // version may not block, and then the plan needs no refusal.
    let result = if let Some(older) = super::older_owner_request(req, &result)
        && let Ok(plan) = resolve_pubgrub_unstale(&older, relax)
        && super::older_owner_plan_ok(&plan, &result, req)
    {
        plan
    } else if let Some(alt) = super::alternative_owner_request(req, &result)
        && let Ok(plan) = resolve_pubgrub_unstale(&alt, relax)
        && super::alternative_owner_plan_ok(&plan, &result, req)
    {
        plan
    } else {
        result
    };
    crate::sound_or_default(req, result).map_err(|e| e.to_string())
}

/// Whether a depclean keeps `cpv` once the target root's rows are merged. `kept`
/// caches the walk, done for the first broken package only. Without a world
/// everything counts as kept.
fn kept_after_contains(
    kept: &std::cell::OnceCell<HashSet<String>>,
    req: &ResolveRequest,
    repos: &[RepoConfig],
    entries: &[GraphEntry],
    cpv: &str,
) -> bool {
    let mut seeds = req.config.complete_seed_atoms.clone();
    seeds.extend(req.config.blocker_retry_seed_atoms.iter().cloned());
    if seeds.is_empty() {
        return true;
    }
    kept.get_or_init(|| {
        seeds.extend(req.atoms.iter().cloned());
        let target: Vec<GraphEntry> = entries
            .iter()
            .filter(|e| !e.targets_running_root)
            .cloned()
            .collect();
        super::kept_at_end(super::RemovalOrphansArgs {
            root: &req.root,
            config: &req.config,
            repos,
            dynamic_deps: req.dynamic_deps,
            ignore_built_slot_operator_deps: req.ignore_built_slot_operator_deps,
            seeds: &seeds,
            entries: &target,
        })
    })
    .contains(cpv)
}

/// The end of a plan must be consistent: an installed package that a blocker
/// removal leaves without a runtime dependency is unmerged in the same run when
/// a `--depclean` would remove it, else the plan is refused.
pub(crate) fn settle_removal_orphans(
    req: &ResolveRequest,
    repos: &[RepoConfig],
    result: &mut GraphResult,
) -> Result<(), String> {
    let mut seeds = req.config.complete_seed_atoms.clone();
    seeds.extend(req.config.blocker_retry_seed_atoms.iter().cloned());
    seeds.sort();
    seeds.dedup();
    // Without a world nobody is protected.
    if seeds.is_empty() {
        return Ok(());
    }
    let orphans = super::removal_orphans(super::RemovalOrphansArgs {
        root: &req.root,
        config: &req.config,
        repos,
        dynamic_deps: req.dynamic_deps,
        ignore_built_slot_operator_deps: req.ignore_built_slot_operator_deps,
        seeds: &seeds,
        entries: &result.entries,
    });
    if let Some(message) = super::orphans_refusal(&result.entries, &orphans) {
        return Err(message);
    }
    super::insert_orphan_removals(&req.root, &mut result.entries, &orphans.removable);
    result.removal_owners = super::removal_owners(&result.entries, &orphans);
    result.blocked_orphans = super::blocked_orphans(
        &req.root,
        &req.config,
        repos,
        req.dynamic_deps,
        req.ignore_built_slot_operator_deps,
        &seeds,
        &result.entries,
        &result.orphan_blockers,
    );
    Ok(())
}

/// Installed consumers whose recorded built slot-operator dep the solved plan
/// leaves stale and whose offered binary record accepts the provider: request
/// a rebuild so the next round takes that build.
fn stale_installed_consumer_rebuilds(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    entries: &[GraphEntry],
) -> Vec<String> {
    if lazy.bin.is_none() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for inst in all_installed_packages(&req.root).iter() {
        let cp = format!("{}/{}", inst.category, inst.package);
        let cpv = format!("{cp}-{}", inst.version);
        let Some(record) = lazy.record(&cp, &inst.version) else {
            continue;
        };
        if record.binary.is_none() {
            continue;
        }
        let Some((provider, cand)) = stale_provider_for_consumer(req, lazy, entries, inst) else {
            continue;
        };
        if binary_record_accepts_provider(BinaryRecordAcceptsArgs {
            req,
            lazy,
            entries,
            record: &record,
            provider: &provider,
            cand: &cand,
        }) {
            out.push(cpv);
        }
    }
    out
}

/// The plan provider a stale built slot-operator dep of `inst` names, with the
/// provider's plan match string: `None` when no recorded dep is stale.
fn stale_provider_for_consumer(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    entries: &[GraphEntry],
    inst: &InstalledPackage,
) -> Option<((String, String), String)> {
    let deps = lazy.installed_dep_strings(&inst.category, &inst.package, &inst.version);
    let keys: &[usize] = if req.with_bdeps {
        &[1, 4, 3, 0, 2]
    } else {
        &[1, 4, 3]
    };
    for &key in keys {
        for tok in deps[key].split_whitespace() {
            let Some(atom) = parse_dep_atom(tok, "bridge_stale_installed_dep") else {
                continue;
            };
            if atom.blocker != portage_dep::Blocker::None || !crate::is_built_slot_op(&atom) {
                continue;
            }
            if let Some(found) = planned_provider_for_atom(entries, &atom, tok) {
                return Some(found);
            }
        }
    }
    None
}

/// The plan's provider instance string when `atom` rejects it, paired with the
/// provider cp: only a built slot-operator atom reaching here.
fn planned_provider_for_atom(
    entries: &[GraphEntry],
    atom: &portage_dep::Atom,
    atom_text: &str,
) -> Option<((String, String), String)> {
    let provider = (atom.category.clone(), atom.package.clone());
    let planned: Vec<&GraphEntry> = entries
        .iter()
        .filter(|e| e.category == provider.0 && e.package == provider.1)
        .collect();
    if planned.is_empty() {
        return None;
    }
    let entry_string = |e: &GraphEntry| {
        let version = match &e.outcome {
            PretendOutcome::New { version }
            | PretendOutcome::Reinstall { version, .. }
            | PretendOutcome::AlreadyInstalled { version } => version.clone(),
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to.clone(),
            _ => String::new(),
        };
        format!(
            // match-str-ok: solver graph entry (Option fields), not a Candidate
            "{}/{}-{}:{}/{}::{}",
            e.category,
            e.package,
            version,
            e.slot.clone().unwrap_or_default(),
            e.sub_slot.clone().unwrap_or_default(),
            e.repo_name.clone().unwrap_or_default(),
        )
    };
    if planned.iter().any(|e| {
        let probe = entry_string(e);
        portage_dep::match_from_list(atom_text, &[probe.as_str()]).is_some_and(|m| !m.is_empty())
    }) {
        return None;
    }
    let entry = planned
        .iter()
        .copied()
        .find(|e| e.slot.as_deref() == atom.slot.as_deref())?;
    Some((provider, entry_string(entry)))
}

/// Arguments of [`binary_record_accepts_provider`].
struct BinaryRecordAcceptsArgs<'a> {
    req: &'a ResolveRequest,
    lazy: &'a LazyRepo,
    entries: &'a [GraphEntry],
    record: &'a LoadedVersion,
    provider: &'a (String, String),
    cand: &'a str,
}

/// Whether the binary record's recorded atoms accept the plan provider.
fn binary_record_accepts_provider(args: BinaryRecordAcceptsArgs<'_>) -> bool {
    let BinaryRecordAcceptsArgs {
        req,
        lazy,
        entries,
        record,
        provider,
        cand,
    } = args;
    let rec_use = lazy.use_of(record);
    let keys: &[usize] = if req.with_bdeps {
        &[1, 4, 3, 0, 2]
    } else {
        &[1, 4, 3]
    };
    let rec_depstrs: Vec<&str> = keys.iter().map(|&i| record.raw_deps[i].as_str()).collect();
    crate::live_units_accept(crate::LiveUnitsAcceptArgs {
        depstrs: Box::new(rec_depstrs.into_iter()),
        use_flags: &rec_use,
        provider: (&provider.0, &provider.1),
        cand,
        root: &req.root,
        entries,
        update: req.update,
    })
}

/// Note the USE values the plan needs beyond the configuration, so that the
/// next round offers binaries built with them. True when one is new.
fn note_asked_use(result: &GraphResult, opts: &mut PoolOpts) -> bool {
    let changes = (result.autounmask_use_changes.iter()).filter_map(|change| {
        let atom = portage_dep::parse_atom(&change.atom)?;
        let tokens = change.token.split_whitespace().map(str::to_string);
        Some((atom, tokens.collect()))
    });
    let unsatisfied = (result.use_unsat_deps.iter()).filter_map(|report| {
        let atom = portage_dep::parse_atom(&report.atom)?;
        let tokens = crate::asked_use_tokens(&atom);
        Some((atom, tokens))
    });
    let mut new = false;
    for (atom, tokens) in changes.chain(unsatisfied) {
        let asked = (opts.asked_use)
            .entry((atom.category, atom.package))
            .or_default();
        for token in tokens {
            if !asked.contains(&token) {
                asked.push(token);
                new = true;
            }
        }
    }
    new
}

/// The solve rounds of [`resolve_pubgrub_unstale`].
pub(crate) fn resolve_pubgrub_rounds(
    req: &ResolveRequest,
    relax: Relax,
) -> Result<GraphResult, String> {
    let mut opts = PoolOpts {
        relax,
        masked_binaries: HashSet::new(),
        ..PoolOpts::default()
    };
    // A withheld provider is pinned to its installed version in the next round,
    // so the round that found its route-less holder is the one that knows them.
    // Every round's notes, display pairs and request causes, gathered.
    let mut seen = HolderFix::default();
    // The last round that solved: a later round that asks for more and fails (an arm the
    // engine cannot merge) keeps its plan instead of aborting the run.
    let mut last: Option<(GraphResult, Vec<String>)> = None;
    for _ in 0..STALE_BINARY_MAX_ROUNDS {
        let (mut result, stale, mut fix) = match resolve_pubgrub_at(req, &opts) {
            Ok(round) => round,
            Err(e) if last.is_some() && !seen.no_route.is_empty() => {
                // A hold is in force and the plan cannot honour it: refuse, never
                // fall back to the plan that leaves a consumer unmet.
                let (result, _) = last.take().expect("checked");
                return Err(hold_failure(req, &result, &seen.no_route).unwrap_or(e));
            }
            Err(_) if last.is_some() => {
                let (mut result, atoms) = last.take().expect("checked");
                add_hold_notes(&mut result, seen.no_route);
                name_holder_parents(&mut result, &seen.parents, &seen.rebuilt);
                drop_unrequired_pins(&mut result, &req.atoms, &atoms);
                return Ok(result);
            }
            Err(e) => return Err(e),
        };
        seen.no_route.extend(std::mem::take(&mut fix.no_route));
        seen.parents.extend(std::mem::take(&mut fix.parents));
        seen.rebuilt.extend(std::mem::take(&mut fix.rebuilt));
        seen.causes.extend(std::mem::take(&mut fix.causes));
        seen.withheld.extend(fix.withheld.iter().cloned());
        withdraw_held_requests(&mut seen, &mut fix, &mut opts);
        let fresh_rebuild: Vec<String> = fix
            .rebuild
            .into_iter()
            .filter(|cpv| !opts.extra_rebuild.contains(cpv))
            .collect();
        let fresh_atoms: Vec<String> = fix
            .atoms
            .into_iter()
            .filter(|atom| !opts.extra_atoms.contains(atom))
            .collect();
        let asks_more_use = (req.usepkg || req.usepkgonly) && note_asked_use(&result, &mut opts);
        if stale.is_empty() && fresh_rebuild.is_empty() && fresh_atoms.is_empty() && !asks_more_use
        {
            add_hold_notes(&mut result, seen.no_route);
            name_holder_parents(&mut result, &seen.parents, &seen.rebuilt);
            drop_unrequired_pins(&mut result, &req.atoms, &opts.extra_atoms);
            return Ok(result);
        }
        last = Some((result, opts.extra_atoms.clone()));
        opts.masked_binaries.extend(stale);
        opts.extra_rebuild.extend(fresh_rebuild);
        opts.extra_atoms.extend(fresh_atoms);
    }
    resolve_pubgrub_at(req, &opts).map(|(mut result, _, _)| {
        add_hold_notes(&mut result, seen.no_route);
        name_holder_parents(&mut result, &seen.parents, &seen.rebuilt);
        drop_unrequired_pins(&mut result, &req.atoms, &opts.extra_atoms);
        result
    })
}

/// Put the notes of every round before the ones the final solve itself found,
/// naming each held provider once.
fn add_hold_notes(result: &mut GraphResult, mut notes: Vec<super::HeldBackNoRoute>) {
    notes.append(&mut result.held_back_no_route);
    let mut named = HashSet::new();
    notes.retain(|n| named.insert((n.category.clone(), n.package.clone(), n.slot.clone())));
    result.held_back_no_route = notes;
}

/// The refusal for a held provider the plan cannot keep: the world or requested
/// packages the held-free plan would newly merge have no version that works
/// with the consumer that holds it. `None` when the plan names no such package.
pub(crate) fn hold_failure(
    req: &ResolveRequest,
    plan: &GraphResult,
    held: &[super::HeldBackNoRoute],
) -> Option<String> {
    let wanted = |cat: &str, pkg: &str| {
        req.atoms
            .iter()
            .chain(&req.config.complete_seed_atoms)
            .filter_map(|a| portage_solver::Dep::parse(a).ok())
            .any(|d| d.cpn.to_string() == format!("{cat}/{pkg}"))
    };
    let h = held.first()?;
    // The packages the plan merges only to pull the provider along.
    let parents: Vec<&(String, String)> = plan
        .entries
        .iter()
        .filter(|e| (&e.category, &e.package) == (&h.category, &h.package))
        .flat_map(|e| &e.required_by)
        .collect();
    let dropped: Vec<String> = plan
        .entries
        .iter()
        .filter(|e| {
            matches!(e.outcome, PretendOutcome::New { .. })
                && wanted(&e.category, &e.package)
                && parents.contains(&&(e.category.clone(), e.package.clone()))
        })
        .map(|e| format!("{}/{}", e.category, e.package))
        .collect();
    let (cp, version, _) = h.holders.first()?;
    // Else the user's own atom for the provider is what cannot be met.
    let dropped = if dropped.is_empty() {
        req.atoms
            .iter()
            .filter(|a| {
                portage_solver::Dep::parse(a)
                    .is_ok_and(|d| d.cpn.to_string() == format!("{}/{}", h.category, h.package))
            })
            .cloned()
            .collect()
    } else {
        dropped
    };
    (!dropped.is_empty()).then(|| {
        super::hold_message(
            &dropped.join(", "),
            &format!("{cp}-{version}"),
            &format!("{}/{}", h.category, h.package),
        )
    })
}

/// Drop every request made so far for the move of a provider that is now
/// withheld: the rebuilds and atoms that let its holders follow, the `||`
/// arms that let a consumer accept it, and their display pairs. The
/// provider stays where it is, so none of them is needed. A request that
/// also serves a provider still moving is kept.
/// `seen` holds every round's notes, pairs and causes; `fix` is this round's
/// requests, `opts` the requests of the rounds before.
pub(crate) fn withdraw_held_requests(
    seen: &mut HolderFix,
    fix: &mut HolderFix,
    opts: &mut PoolOpts,
) {
    let HolderFix {
        no_route: held,
        parents,
        rebuilt,
        causes,
        withheld,
        ..
    } = seen;
    let is_held = |p: &(String, String)| {
        withheld.contains(p)
            || held
                .iter()
                .any(|h| (&h.category, &h.package) == (&p.0, &p.1))
    };
    let moot = |request: &String| {
        let mut served = causes.iter().filter(|(r, _)| r == request).peekable();
        served.peek().is_some() && served.all(|(_, p)| is_held(p))
    };
    fix.rebuild.retain(|r| !moot(r));
    fix.atoms.retain(|a| !moot(a));
    opts.extra_rebuild.retain(|r| !moot(r));
    opts.extra_atoms.retain(|a| !moot(a));
    parents.retain(|(_, p)| !is_held(p));
    rebuilt.retain(|(provider, _)| {
        !held.iter().any(|h| {
            provider
                .strip_prefix(&format!("{}/{}-", h.category, h.package))
                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
        })
    });
}

/// The holder pass withholds a provider by also asking for its installed version.
/// When nothing in the plan depends on that provider and the user did not name
/// it, the pin has done its work and its entry would be an unparented
/// `already_installed` row; the default solver has none.
pub(crate) fn drop_unrequired_pins(result: &mut GraphResult, asked: &[String], pins: &[String]) {
    let cpn = |atom: &String| {
        portage_solver::Dep::parse(atom)
            .ok()
            .map(|d| d.cpn.to_string())
    };
    let asked: HashSet<String> = asked.iter().filter_map(cpn).collect();
    let pinned: HashSet<String> = pins.iter().filter_map(cpn).collect();
    result.entries.retain(|e| {
        let kept_only = matches!(e.outcome, PretendOutcome::AlreadyInstalled { .. })
            && e.required_by.is_empty();
        let cp = format!("{}/{}", e.category, e.package);
        !(kept_only && pinned.contains(&cp) && !asked.contains(&cp))
    });
}

/// Installed cpvs the plan keeps although the user asked to merge them. This
/// happens when a consumer's pin keeps the package below its best version.
/// `--emptytree` asks for every package.
fn kept_requests(
    req: &ResolveRequest,
    asked: &[String],
    installed: &[super::InstalledPackage],
    entries: &[GraphEntry],
) -> Vec<String> {
    if req.selective && !req.empty {
        return Vec::new();
    }
    let asked: Vec<_> = asked
        .iter()
        .filter_map(|a| portage_solver::Dep::parse(a).ok())
        .filter(|d| d.blocker.is_none())
        .collect();
    let named = |inst: &super::InstalledPackage| {
        req.empty
            || asked.iter().any(|d| {
                inst.is_cp(&d.cpn.to_string())
                    && target_slot(d).is_none_or(|slot| slot == inst.slot)
            })
    };
    entries
        .iter()
        .filter_map(|e| {
            let PretendOutcome::AlreadyInstalled { version } = &e.outcome else {
                return None;
            };
            let cpv = format!("{}/{}-{version}", e.category, e.package);
            installed
                .iter()
                .any(|i| i.cpv() == cpv && named(i))
                .then_some(cpv)
        })
        .collect()
}

/// A holder that joins the plan only because its provider moves names that
/// provider as its parent, so the plan says why it is there (, as does
/// for the default solver). A holder the plan rebuilds also files the
/// `(provider, holder)` display pair, so its row is tagged `r` and the provider's
/// "causes rebuilds for" block lists it, as for a rebuild the slot-operator pass finds
/// A pair is kept only while both rows are in the final plan.
pub(crate) fn name_holder_parents(
    result: &mut GraphResult,
    parents: &[super::Followers],
    rebuilt: &[(String, String)],
) {
    for entry in &mut result.entries {
        for (holder, provider) in parents {
            if (&entry.category, &entry.package) == (&holder.0, &holder.1)
                && !entry.required_by.contains(provider)
            {
                entry.required_by.push(provider.clone());
                entry.required_by.sort();
            }
        }
    }
    let planned = |cpv: &str, reinstall: bool| {
        result.entries.iter().any(|e| {
            let name = format!("{}/{}", e.category, e.package);
            match &e.outcome {
                PretendOutcome::Reinstall { version, .. } if reinstall => {
                    format!("{name}-{version}") == cpv
                }
                PretendOutcome::Upgrade { to, .. } if !reinstall => format!("{name}-{to}") == cpv,
                _ => false,
            }
        })
    };
    let pairs: Vec<_> = rebuilt
        .iter()
        .filter(|(provider, holder)| planned(provider, false) && planned(holder, true))
        .cloned()
        .collect();
    result.abi_rebuilds.extend(pairs);
    result.abi_rebuilds.sort();
    result.abi_rebuilds.dedup();
}

/// The planned binaries (`cat/pkg-ver`) whose recorded built slot-operator
/// atom names a sub-slot the plan leaves differently: the provider is in the
/// plan (its entry's sub-slot) or kept installed (the vdb's). A `||` group's
/// alternatives all count, so this may mask a binary Portage would keep; the
/// ebuild stays offered, so the plan is still sound. Not applied under
/// `--usepkgonly`, which has no ebuild to fall back to.
pub(crate) fn stale_built_binaries(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    entries: &[GraphEntry],
) -> Vec<String> {
    if lazy.bin.is_none() || req.usepkgonly {
        return Vec::new();
    }
    let mut stale = Vec::new();
    for entry in entries
        .iter()
        .filter(|e| e.source == super::CandidateSource::Binary)
    {
        let cp = format!("{}/{}", entry.category, entry.package);
        let version = match &entry.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => version,
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to,
            _ => continue,
        };
        let Some(record) = lazy.record(&cp, version) else {
            continue;
        };
        let use_set = lazy.use_of(&record);
        let mismatched = record.raw_deps.iter().any(|raw| {
            let toks: Vec<String> = raw.split_whitespace().map(str::to_string).collect();
            let Ok(flat) = portage_use_reduce::use_reduce_flat(
                &toks,
                &use_set,
                portage_use_reduce::MatchMode::Normal,
            ) else {
                return false;
            };
            flat.iter().any(|tok| {
                let Some(atom) = parse_dep_atom(tok, "solver_bridge_stale_built") else {
                    return false;
                };
                if !super::is_built_slot_op(&atom) || atom.blocker != portage_dep::Blocker::None {
                    return false;
                }
                let planned = entries
                    .iter()
                    .find(|e| {
                        e.category == atom.category
                            && e.package == atom.package
                            && e.slot.as_deref() == atom.slot.as_deref()
                    })
                    .and_then(|e| e.sub_slot.clone())
                    .or_else(|| {
                        installed_refs(&req.root, &atom.category, &atom.package)
                            .into_iter()
                            .find(|r| Some(r.slot.as_str()) == atom.slot.as_deref())
                            .map(|r| r.sub_slot)
                    });
                planned.is_some_and(|sub| Some(sub.as_str()) != atom.sub_slot.as_deref())
            })
        });
        if mismatched {
            stale.push(format!("{cp}-{version}"));
        }
    }
    stale
}

pub(crate) fn resolve_pubgrub_at(
    req: &ResolveRequest,
    opts: &PoolOpts,
) -> Result<(GraphResult, Vec<String>, HolderFix), String> {
    let relax = opts.relax;
    let with_extra_atoms;
    let asked: &[String] = &req.atoms;
    let req = if opts.extra_atoms.is_empty() {
        req
    } else {
        let mut grown = req.clone();
        grown.atoms.extend(opts.extra_atoms.iter().cloned());
        with_extra_atoms = grown;
        &with_extra_atoms
    };
    let repos = find_repos(&req.config_root).map_err(|e| format!("finding repos: {e}"))?;
    let (seeds, shallow) = closure_seeds(req)?;
    let seed_cpns: Vec<portage_solver::Cpn> = seeds
        .iter()
        .chain(shallow.iter())
        .filter_map(|cp| portage_solver::Cpn::parse(cp).ok())
        .collect();
    if let Some(progress) = &req.progress {
        progress.set_phase(portage_util::Phase::Index);
    }
    let lazy = LazyRepo::build_relaxed(req, repos, (&seeds, &shallow), opts)
        .map_err(|e| format!("reading repo facts: {e}"))?;
    // The kept/rebuild set is computed before the provider exists (deps are
    // converted inside `new_for_targets`).
    let installed = all_installed_packages(&req.root);
    // An atom the holder pass added only pins a version; it is not a request to
    // reinstall it, so by itself it prints no `R` row.
    let pinned: Vec<&str> = opts
        .extra_atoms
        .iter()
        .filter(|a| !asked.contains(a))
        .filter_map(|a| a.strip_prefix('='))
        .collect();
    let mut kept = KeptInstalled::of_pinned(req, &lazy, &installed, &pinned);
    kept.rebuild.extend(opts.extra_rebuild.iter().cloned());
    // Root-target cps for the `||` pass: an alternative naming the probe
    // target itself is in-graph trivially (the texinfo/emacs shape).
    let mut root_cps = HashSet::new();
    for atom in &req.atoms {
        let Ok(dep) = portage_solver::Dep::parse(atom) else {
            continue;
        };
        if dep.blocker.is_some() {
            continue;
        }
        root_cps.insert(format!("{}", dep.cpn));
    }
    // #34 S5 G2 (round 2) fixpoint: the parent-USE reinstall pass needs
    // the solved plan -- only solution members whose deps expand exert
    // USE pressure on an installed child -- and each new rebuild
    // member's expanded deps can pull further parents in.
    // `apply_parent_use_reinstalls` only grows `rebuild`, so that half of
    // the loop terminates when a pass adds nothing.
    // #34 S5 G5/G6: the `||` reorder/drop pass rides the same loop -- a
    // solve whose `||` groups resolve away from the already-in-graph
    // branch re-solves with that branch first (or the installed wrong
    // pick dropped) until the override set stops changing. Overrides are
    // not monotonic, so an override signature repeating means the loop
    // oscillates and the previous plan wins.
    let mut overrides = OrChoiceOverrides::new();
    let mut seen_override_sigs: HashSet<String> = HashSet::new();
    let mut previous: Option<SolvedRound> = None;
    let mut rounds = 0;
    if let Some(progress) = &req.progress {
        progress.set_phase(portage_util::Phase::Resolve);
    }
    let (order, parents) = loop {
        rounds += 1;
        let mut provider = pubgrub_provider(req, &lazy, &kept, &installed, &seed_cpns, &overrides);
        let targets = pubgrub_targets(req, &lazy, &installed, &provider)?;
        let solution = match provider.resolve_targets(targets) {
            Ok(solution) => solution,
            Err(engine_error) => {
                // An override pass that breaks the solve falls back to the
                // previous plan (the dropped branch was load-bearing); the
                // first pass has no previous plan and reports the error.
                if let Some((order, parents)) = previous.take() {
                    break (order, parents);
                }
                return Err(portage_atom_pubgrub::format_solve_error(engine_error));
            }
        };
        let mut order = Vec::new();
        if let Some(progress) = &req.progress {
            progress.set_phase(portage_util::Phase::Order);
        }
        for (pkg, ver) in provider.install_order(&solution) {
            if let portage_atom_pubgrub::PortagePackage::Real { cpn, .. } = &pkg {
                pg_trace(&mut std::io::stderr(), format_args!("pg-plan {cpn}-{ver}"));
                order.push((format!("{cpn}"), format!("{ver}")));
            }
        }
        let mut parents: HashMap<String, Vec<(String, String)>> = HashMap::new();
        for edge in provider.dependency_graph(&solution) {
            let portage_atom_pubgrub::PortagePackage::Real { cpn: from_cpn, .. } = &edge.from.0
            else {
                continue;
            };
            let (portage_atom_pubgrub::PortagePackage::Real { cpn: to_cpn, .. }, to_ver) = &edge.to
            else {
                continue;
            };
            let (from_cat, from_pkg) = match format!("{from_cpn}").split_once('/') {
                Some(pair) => (pair.0.to_string(), pair.1.to_string()),
                None => continue,
            };
            parents
                .entry(format!("{to_cpn}-{to_ver}"))
                .or_default()
                .push((from_cat, from_pkg));
        }
        let before = kept.rebuild.len();
        let plan = SolvedPlan {
            members: order.iter().cloned().collect(),
            taken: solution_taken_edges(&parents),
        };
        kept.apply_parent_use_reinstalls(req, &lazy, &installed, &plan);
        let grew = kept.rebuild.len() != before;
        let fresh = compute_or_overrides(
            req, &lazy, &kept, &installed, &order, &parents, &root_cps, &overrides,
        );
        if !grew && fresh == overrides {
            break (order, parents);
        }
        if fresh != overrides {
            let signature = fresh.signature();
            if !seen_override_sigs.insert(signature)
                || seen_override_sigs.len() > OR_FIXPOINT_MAX_PASSES
            {
                pg_trace(
                    &mut std::io::stderr(),
                    format_args!("pg-or-oscillate fallback"),
                );
                if let Some((order, parents)) = previous.take() {
                    break (order, parents);
                }
                break (order, parents);
            }
            overrides = fresh;
        }
        if rounds >= PUBGRUB_FIXPOINT_MAX_ROUNDS {
            pg_trace(
                &mut std::io::stderr(),
                format_args!("pg-or-round-cap fallback"),
            );
            if let Some((order, parents)) = previous.take() {
                break (order, parents);
            }
            break (order, parents);
        }
        previous = Some((order, parents));
    };
    let mut result =
        graph_result_from_order(req, &lazy.repos, &lazy, &order, &parents, Some(&kept));
    // A planned binary bound to an older sub-slot is masked before validation
    // rewrites the provider rows: validation replaces one with a miss.
    let stale = stale_built_binaries(req, &lazy, &result.entries);
    // S9: the engine never sees REQUIRED_USE, masked
    // disclosure or the autounmask gate, so replay them read-only over the
    // solved plan; passing probes validate clean and keep their output.
    if let Some(validation) = bridge_validate_aborts(req, &lazy, &parents, &result.entries)? {
        bridge_apply_validation(req, &lazy, &mut result, validation);
    }
    if relax.any() {
        record_relaxed_changes(req, &lazy, &order, &mut result);
    }
    let mut fix = holder_fix(req, asked, &lazy, &installed, &result.entries);
    for cpv in kept_requests(req, asked, &installed, &result.entries) {
        if !fix.rebuild.contains(&cpv) {
            fix.rebuild.push(cpv);
        }
    }
    for cpv in stale_installed_consumer_rebuilds(req, &lazy, &result.entries) {
        if !fix.rebuild.contains(&cpv) {
            fix.rebuild.push(cpv);
        }
    }
    let plan = PlanView {
        req,
        lazy: &lazy,
        installed: &installed,
        entries: &result.entries,
        keys: dep_keys(req),
    };
    tree_refusal_fix(&plan, &result.stale_pin_refusals, &mut fix);
    if matches!(req.deep, Deep::Bounded(_)) {
        solve_scanned_rebuilds(&result.entries, &result.abi_rebuilds, &mut fix);
    }
    result.held_back_no_route = std::mem::take(&mut fix.kept_notes);
    Ok((result, stale, fix))
}

/// What the holder pass asks of the next solve (see [`holder_fix`]).
#[derive(Default)]
pub(crate) struct HolderFix {
    pub(crate) rebuild: Vec<String>,
    pub(crate) atoms: Vec<String>,
    /// Withheld moves with a route-less holder, for the note.
    pub(crate) no_route: Vec<super::HeldBackNoRoute>,
    /// Notes for providers the solve itself kept for a route-less holder.
    pub(crate) kept_notes: Vec<super::HeldBackNoRoute>,
    /// `(holder, provider)` as `(category, package)`: why a holder joins the plan.
    pub(crate) parents: Vec<super::Followers>,
    /// `(provider_cpv, holder_cpv)` of each holder the plan rebuilds because its provider
    /// moves: the display pair the slot-operator pass files for a walked consumer.
    pub(crate) rebuilt: Vec<(String, String)>,
    /// `(request, provider)`: the provider whose move a `rebuild` or `atoms`
    /// entry serves, so the request goes when that move is withheld.
    pub(crate) causes: Vec<(String, (String, String))>,
    /// Providers this round keeps at their installed version, with or without a note.
    pub(crate) withheld: Vec<(String, String)>,
}

/// Installed packages whose recorded dependency on a package the plan moves no
/// longer holds (charter property 1): each either follows the move (a rebuild,
/// or the version whose tree dependencies accept it, see
/// [`super::holder_has_route`]) or, when one of them cannot, the move is
/// withheld by also asking for the provider's installed version.
/// Read-only over the solved plan; the caller re-solves with the answer.
pub(crate) fn holder_fix(
    req: &ResolveRequest,
    asked: &[String],
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    entries: &[GraphEntry],
) -> HolderFix {
    use super::provider_atoms_accept;
    let bound = |e: &GraphEntry| super::merge_bound_version(&e.outcome).cloned();
    let keys = dep_keys(req);
    let mut fix = HolderFix::default();
    // Only holders the plan or the world reaches matter, like the default
    // solver's reverse scan. The plan's own dependencies always seed it: a
    // world atom that is not installed yet reaches nothing installed.
    let mut seeds = req.config.complete_seed_atoms.clone();
    // An unbounded `--deep` reaches everything the request does, also before the
    // world is fed in as seeds.
    let deep_world = req.deep == Deep::Unlimited && !req.config.blocker_retry_seed_atoms.is_empty();
    if !seeds.is_empty() || deep_world {
        seeds.extend(req.atoms.iter().cloned());
    }
    seeds.extend(super::merge_bound_dep_atoms(entries));
    seeds.sort();
    seeds.dedup();
    let graph = crate::slot_operator::InstalledReachability::for_run(&req.root, req.with_bdeps);
    let reachable = graph.reachable(&seeds, &[]);
    // And only a holder a depclean keeps may withhold a move. Another one may
    // follow, unless the packages the plan replaces were all that reached it.
    let replaced = entries
        .iter()
        .filter(|e| bound(e).is_some())
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let live = std::cell::OnceCell::new();
    let is_live = |c: &str, p: &str| {
        live.get_or_init(|| graph.reachable_without(&seeds, &[], &replaced))
            .contains(&(c.to_string(), p.to_string()))
    };
    let kept = std::cell::OnceCell::new();
    let planned = entries.iter().filter_map(|e| {
        Some(ProviderStep {
            category: e.category.clone(),
            package: e.package.clone(),
            slot: e.slot.clone().unwrap_or_else(|| "0".to_string()),
            sub_slot: e.sub_slot.clone(),
            version: bound(e)?,
            planned: true,
        })
    });
    let solved = PlanView {
        req,
        lazy,
        installed,
        entries,
        keys,
    };
    let kept_back = kept_back_updates(&solved, asked, &reachable);
    for step in planned.chain(kept_back) {
        let ProviderStep {
            category,
            package,
            slot,
            sub_slot,
            version: new_ver,
            planned: in_plan,
        } = step;
        let provider = (category.clone(), package.clone());
        let slot = slot.as_str();
        let new = format!(
            // match-str-ok: merge-list entry (Option slot/sub-slot), not a Candidate
            "{category}/{package}-{new_ver}:{slot}/{}",
            sub_slot.as_deref().unwrap_or(slot)
        );
        let Some(old) = installed
            .iter()
            .find(|i| i.category == category && i.package == package && i.slot == slot)
        else {
            continue;
        };
        let old_str = old.match_str(&req.root);
        let BrokenHolders {
            mut broken,
            bound_by,
        } = broken_holders(&solved, &reachable, &provider, &old_str, &new);
        if broken.is_empty() {
            continue;
        }
        // Whether a holder the plan must keep working is among them.
        let mut needed = false;
        broken.retain(|(holder, _)| {
            let (c, p, v) = holder;
            let holds = entries
                .iter()
                .any(|h| (&h.category, &h.package) == (c, p) && bound(h).is_some())
                || kept_after_contains(&kept, req, &lazy.repos, entries, &format!("{c}/{p}-{v}"));
            needed |= holds;
            holds
                || (is_live(c, p)
                    && super::holder_has_route(super::HolderRouteArgs {
                        gate: lazy.gate(),
                        config: &req.config,
                        root: &req.root,
                        holder,
                        provider: &provider,
                        new_provider: std::slice::from_ref(&new),
                        with_bdeps: req.with_bdeps,
                    })
                    .is_some())
        });
        if broken.is_empty() {
            continue;
        }
        let (routes, note) = super::holder_routes(super::WithheldProvider {
            gate: lazy.gate(),
            config: &req.config,
            root: &req.root,
            with_bdeps: req.with_bdeps,
            provider: &provider,
            new: &new,
            slot,
            installed_version: &old.version,
            skipped_version: &new_ver,
            holders: &broken,
        });
        if !in_plan {
            // The solve already keeps it: nothing to ask for, only the holder to name.
            if needed {
                fix.kept_notes.extend(note);
            }
            continue;
        }
        let wanted = super::request_updates(asked, req.update, &req.deep, &provider)
            || plan_requires_move(&solved, &provider, &old_str);
        if note.is_some() || !wanted {
            // A holder cannot follow, or nothing asks for or requires the provider's
            // move: the provider stays where it is.
            if !needed {
                continue;
            }
            fix.no_route.extend(note);
            // A version between the two may suit every holder. The request is
            // an upper bound, so a later round can still ask for the installed one.
            let part_way = wanted
                .then(|| {
                    newest_between(lazy, &provider, (slot, &old.version, &new_ver), |m| {
                        broken
                            .iter()
                            .all(|(h, _)| provider_atoms_accept(&bound_by[h], m))
                    })
                })
                .flatten();
            fix.withheld.push(provider.clone());
            fix.atoms.push(match part_way {
                // match-str-ok: a request atom, not a candidate
                Some(best) => format!("<={category}/{package}-{best}:{slot}"),
                None => format!("={category}/{package}-{}", old.version),
            });
        } else {
            for (((c, p, v), _), route) in broken.iter().zip(routes) {
                fix.parents.push(((c.clone(), p.clone()), provider.clone()));
                let route = route.expect("every holder has a route");
                fix.atoms.extend(route.asks);
                let target = route.version;
                let request = if target == *v {
                    fix.rebuilt.push((
                        format!("{category}/{package}-{new_ver}"),
                        format!("{c}/{p}-{v}"),
                    ));
                    let cpv = format!("{c}/{p}-{v}");
                    fix.rebuild.push(cpv.clone());
                    cpv
                } else {
                    let atom = format!("={c}/{p}-{target}");
                    fix.atoms.push(atom.clone());
                    atom
                };
                fix.causes.push((request, provider.clone()));
            }
        }
    }
    fix
}

/// The holders of one provider that a move breaks.
struct BrokenHolders {
    /// `((category, package, version), atom)`: each holder and an atom the move breaks.
    broken: Vec<((String, String, String), String)>,
    /// Every atom each of those holders has on the provider.
    bound_by: HashMap<(String, String, String), Vec<String>>,
}

/// The reached installed holders that accept `old_str` of `provider` but not `new`.
fn broken_holders(
    plan: &PlanView<'_>,
    reachable: &HashSet<(String, String)>,
    provider: &(String, String),
    old_str: &str,
    new: &str,
) -> BrokenHolders {
    use super::{provider_atoms, provider_atoms_accept};
    let PlanView {
        req,
        lazy,
        installed,
        entries,
        keys,
    } = *plan;
    let bound = |e: &GraphEntry| super::merge_bound_version(&e.outcome).cloned();
    let mut broken: Vec<((String, String, String), String)> = Vec::new();
    let mut bound_by: HashMap<(String, String, String), Vec<String>> = HashMap::new();
    for holder in installed {
        if !reachable.contains(&(holder.category.clone(), holder.package.clone()))
            || (holder.category == provider.0 && holder.package == provider.1)
        {
            continue;
        }
        // A holder the plan moves is judged by the version it moves to
        // (its tree dependencies), a kept one by what the vdb recorded.
        // A rebuild the bridge synthesised for the new sub-slot is at the installed
        // version only because nothing chose another: it counts as kept, so its
        // recorded pin is judged and the holder may move to a newer version.
        let planned = entries.iter().find_map(|h| {
            (h.category == holder.category
                && h.package == holder.package
                && !matches!(
                    h.outcome,
                    PretendOutcome::Reinstall {
                        slot_operator_rebuild: true,
                        ..
                    }
                ))
            .then(|| bound(h))
            .flatten()
        });
        let deps: [String; 5] = match &planned {
            Some(ver) => {
                let Some(rec) = lazy
                    .load_versions(&format!("{}/{}", holder.category, holder.package))
                    .ok()
                    .and_then(|vs| vs.iter().find(|v| &v.version == ver).cloned())
                else {
                    continue;
                };
                rec.raw_deps.clone()
            }
            None => lazy.installed_dep_strings(&holder.category, &holder.package, &holder.version),
        };
        let texts: Vec<&str> = keys.iter().map(|k| deps[*k].as_str()).collect();
        let use_flags = super::read_vdb_flag_set(
            &req.root,
            &holder.category,
            &holder.package,
            &holder.version,
            "USE",
        );
        let atoms = provider_atoms(&texts, &use_flags, provider);
        if !atoms.is_empty()
            && provider_atoms_accept(&atoms, old_str)
            && !provider_atoms_accept(&atoms, new)
        {
            let pin = atoms
                .iter()
                .find(|a| !provider_atoms_accept(std::slice::from_ref(*a), new));
            let id = (
                holder.category.clone(),
                holder.package.clone(),
                holder.version.clone(),
            );
            broken.push((
                id.clone(),
                pin.or(atoms.first()).cloned().unwrap_or_default(),
            ));
            bound_by.insert(id, atoms);
        }
    }
    BrokenHolders { broken, bound_by }
}

/// The newest version of `provider`'s slot above `old` and below `new` that `accepts`.
fn newest_between(
    lazy: &LazyRepo,
    (category, package): &(String, String),
    (slot, old, new): (&str, &str, &str),
    accepts: impl Fn(&str) -> bool,
) -> Option<String> {
    let parse = |v: &str| portage_solver::Version::parse(v).ok();
    let (old, new) = (parse(old)?, parse(new)?);
    let records = lazy.load_versions(&format!("{category}/{package}")).ok()?;
    records
        .iter()
        .filter(|r| r.slot == slot)
        .filter_map(|r| Some((parse(&r.version)?, r)))
        .filter(|(v, r)| {
            // match-str-ok: loaded record (separate slot fields), not a Candidate
            let m = format!("{category}/{package}-{}:{slot}/{}", r.version, r.sub_slot);
            *v > old && *v < new && accepts(&m)
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, r)| r.version.clone())
}

/// One provider the holder pass judges: a version the plan moves it to, or
/// the newest one the solve left behind.
struct ProviderStep {
    category: String,
    package: String,
    slot: String,
    sub_slot: Option<String>,
    version: String,
    planned: bool,
}

/// Installed packages the request wants updated that the solve left below the
/// newest visible version of their slot, each with that version. An installed
/// holder in the solve can keep a provider back before any move is proposed, or
/// let it move only part of the way.
fn kept_back_updates(
    plan: &PlanView<'_>,
    asked: &[String],
    reachable: &HashSet<(String, String)>,
) -> Vec<ProviderStep> {
    let PlanView {
        req,
        lazy,
        installed,
        entries,
        ..
    } = *plan;
    let mut out = Vec::new();
    for inst in installed {
        let provider = (inst.category.clone(), inst.package.clone());
        let removed = |e: &GraphEntry| {
            (&e.category, &e.package) == (&provider.0, &provider.1)
                && matches!(e.outcome, PretendOutcome::Uninstall { .. })
        };
        if !reachable.contains(&provider)
            || entries.iter().any(removed)
            || !super::request_updates(asked, req.update, &req.deep, &provider)
        {
            continue;
        }
        let Ok(records) = lazy.load_versions(&format!("{}/{}", provider.0, provider.1)) else {
            continue;
        };
        let parse = |v: &str| portage_solver::Version::parse(v).ok();
        let Some(installed_version) = parse(&inst.version) else {
            continue;
        };
        let newest = records
            .iter()
            .filter(|r| r.slot == inst.slot)
            .filter_map(|r| Some((parse(&r.version)?, r)))
            .filter(|(v, _)| *v > installed_version)
            .max_by(|a, b| a.0.cmp(&b.0));
        let reaches = |wanted: &portage_solver::Version| {
            entries.iter().any(|e| {
                (&e.category, &e.package) == (&provider.0, &provider.1)
                    && e.slot.as_deref().unwrap_or("0") == inst.slot
                    && super::merge_bound_version(&e.outcome)
                        .and_then(|v| parse(v))
                        .is_some_and(|v| v >= *wanted)
            })
        };
        if let Some((_, record)) = newest.filter(|(v, _)| !reaches(v)) {
            out.push(ProviderStep {
                category: provider.0,
                package: provider.1,
                slot: inst.slot.clone(),
                sub_slot: Some(record.sub_slot.clone()),
                version: record.version.clone(),
                planned: false,
            });
        }
    }
    out
}

/// A rebuild the slot-operator scan added after the solve has no dependencies in the
/// plan: past a `--deep=N` bound its package was a kept leaf, so what the rebuilt
/// package needs (a `||` arm that only the new provider selects) was never solved.
/// Ask for it as a rebuild member, so the next round expands its dependencies,
/// and carry its `(provider, consumer)` display pair, which only the scan files.
pub(crate) fn solve_scanned_rebuilds(
    entries: &[GraphEntry],
    abi_rebuilds: &[(String, String)],
    fix: &mut HolderFix,
) {
    for e in entries {
        if let PretendOutcome::Reinstall {
            version,
            slot_operator_rebuild: true,
            ..
        } = &e.outcome
        {
            let cpv = format!("{}/{}-{version}", e.category, e.package);
            for pair in abi_rebuilds.iter().filter(|(_, c)| *c == cpv) {
                fix.rebuilt.push(pair.clone());
                // The rebuild serves the provider's move: it goes when that move is held.
                if let Some((category, package, _)) = super::split_cpv(&pair.0) {
                    fix.causes.push((cpv.clone(), (category, package)));
                }
            }
            fix.rebuild.push(cpv);
        }
    }
}

/// The dependency-string indexes the holder pass reads: build-time ones only with `--with-bdeps`.
pub(crate) fn dep_keys(req: &ResolveRequest) -> &'static [usize] {
    if req.with_bdeps {
        &[0, 1, 2, 3, 4]
    } else {
        &[1, 3, 4]
    }
}

/// The solved plan and what it was solved against, as the holder pass reads it.
pub(crate) struct PlanView<'a> {
    pub(crate) req: &'a ResolveRequest,
    pub(crate) lazy: &'a LazyRepo,
    pub(crate) installed: &'a [super::InstalledPackage],
    pub(crate) entries: &'a [GraphEntry],
    /// The dependency-string indexes that count (see [`holder_fix`]).
    pub(crate) keys: &'a [usize],
}

/// Whether a package the plan merges has a tree dependency on `provider` that
/// rejects its installed version `old_str`.
pub(crate) fn plan_requires_move(
    plan: &PlanView<'_>,
    provider: &(String, String),
    old_str: &str,
) -> bool {
    let PlanView {
        req,
        lazy,
        installed,
        entries,
        keys,
    } = *plan;
    entries.iter().any(|m| {
        let Some(ver) = super::merge_bound_version(&m.outcome) else {
            return false;
        };
        let Some(rec) = lazy
            .load_versions(&format!("{}/{}", m.category, m.package))
            .ok()
            .and_then(|vs| vs.iter().find(|v| &v.version == ver).cloned())
        else {
            return false;
        };
        let texts: Vec<&str> = keys.iter().map(|k| rec.raw_deps[*k].as_str()).collect();
        // The USE of the installed instance, when there is one (a new package has none).
        let use_flags = installed
            .iter()
            .find(|i| i.category == m.category && i.package == m.package)
            .map(|i| {
                super::read_vdb_flag_set(&req.root, &i.category, &i.package, &i.version, "USE")
            })
            .unwrap_or_default();
        let atoms = super::tree_route_atoms(&texts, &use_flags, provider);
        !atoms.is_empty() && !super::provider_atoms_accept(&atoms, old_str)
    })
}

/// What the tree-pin refusals of the solved plan ask of the next solve.
/// A consumer outside the walk whose own tree ebuild rejects the new
/// provider (whether the refusal came from its tree or from its recorded pin)
/// either has a `||` arm that accepts it (the arm's packages are asked
/// for, so the plan merges them and the consumer is rebuilt), or is pinned: the
/// move is then withheld, as for a holder with no route. Nothing lifts the hold:
/// not a planned package that needs the move, not a request for a version.
/// A recorded pin is withheld only when no visible version of the consumer
/// accepts the new provider, and never asks for an arm: the record would
/// refuse the rebuild again.
pub(crate) fn tree_refusal_fix(
    plan: &PlanView<'_>,
    refusals: &[super::StalePinRefusal],
    fix: &mut HolderFix,
) {
    let PlanView {
        req,
        lazy,
        installed,
        entries,
        keys,
    } = *plan;
    let kept = std::cell::OnceCell::new();
    // Per withheld provider: the note under construction.
    let mut withheld: Vec<super::HeldBackNoRoute> = Vec::new();
    for r in refusals.iter().filter(|r| !r.no_ebuild) {
        let Some(e) = entries.iter().find(|e| {
            super::merge_bound_version(&e.outcome)
                .is_some_and(|v| r.provider == format!("{}/{}-{v}", e.category, e.package))
        }) else {
            continue;
        };
        let Some(consumer) = installed.iter().find(|i| i.cpv() == r.consumer) else {
            continue;
        };
        let provider = (e.category.clone(), e.package.clone());
        let slot = e.slot.as_deref().unwrap_or("0");
        let new_ver = super::merge_bound_version(&e.outcome)
            .cloned()
            .unwrap_or_default();
        let new = format!(
            // match-str-ok: merge-list entry (Option slot/sub-slot), not a Candidate
            "{}/{}-{new_ver}:{slot}/{}",
            e.category,
            e.package,
            e.sub_slot.as_deref().unwrap_or(slot)
        );
        let Some(old) = installed
            .iter()
            .find(|i| i.category == e.category && i.package == e.package && i.slot == slot)
        else {
            continue;
        };
        let deps =
            lazy.installed_dep_strings(&consumer.category, &consumer.package, &consumer.version);
        let tree = lazy
            .load_versions(&format!("{}/{}", consumer.category, consumer.package))
            .ok()
            .and_then(|vs| vs.iter().find(|v| v.version == consumer.version).cloned())
            .map_or(deps, |rec| rec.raw_deps);
        let texts: Vec<&str> = keys.iter().map(|k| tree[*k].as_str()).collect();
        let use_flags = super::read_vdb_flag_set(
            &req.root,
            &consumer.category,
            &consumer.package,
            &consumer.version,
            "USE",
        );
        // An arm naming a package with no version in the tree cannot be merged: the
        // consumer is then as pinned as if the group had no other arm.
        let mergeable = |atom: &String| {
            portage_solver::Dep::parse(atom).is_ok_and(|d| {
                lazy.load_versions(&format!("{}", d.cpn))
                    .is_ok_and(|vs| !vs.is_empty())
            })
        };
        if !r.tree_pin && recorded_refusal_is_moot(plan, fix, consumer, &provider, &new) {
            continue;
        }
        if let Some(arm) = super::tree_follow_atoms(&texts, &use_flags, &provider, &new)
            .filter(|arm| arm.iter().all(mergeable))
        {
            // A recorded pin refuses the rebuild whatever the arm: ask for nothing.
            if r.tree_pin {
                fix.causes
                    .extend(arm.iter().map(|a| (a.clone(), provider.clone())));
                fix.parents.push((
                    (consumer.category.clone(), consumer.package.clone()),
                    provider.clone(),
                ));
                fix.atoms.extend(arm);
            }
            continue;
        }
        // A consumer a depclean removes is only named.
        if !kept_after_contains(&kept, req, &lazy.repos, entries, &r.consumer) {
            continue;
        }
        let holder = (
            format!("{}/{}", consumer.category, consumer.package),
            consumer.version.clone(),
            r.atom.clone(),
        );
        match withheld
            .iter_mut()
            .find(|h| h.category == provider.0 && h.package == provider.1)
        {
            Some(h) => h.holders.push(holder),
            None => withheld.push(super::HeldBackNoRoute {
                category: provider.0.clone(),
                package: provider.1.clone(),
                slot: slot.to_string(),
                installed_version: old.version.clone(),
                skipped_version: new_ver,
                holders: vec![holder],
            }),
        }
    }
    for h in &mut withheld {
        fix.withheld.push((h.category.clone(), h.package.clone()));
        h.holders.sort();
        fix.atoms.push(format!(
            "={}/{}-{}",
            h.category, h.package, h.installed_version
        ));
    }
    fix.no_route.extend(withheld);
}

/// Whether a refusal from the consumer's recorded pin needs no hold here:
/// the holder pass already holds the provider for this consumer, or some
/// visible version of the consumer (a rebuild of the installed one
/// included) accepts the new provider, so the consumer is not stuck.
pub(crate) fn recorded_refusal_is_moot(
    plan: &PlanView<'_>,
    fix: &HolderFix,
    consumer: &super::InstalledPackage,
    provider: &(String, String),
    new: &str,
) -> bool {
    let cp = format!("{}/{}", consumer.category, consumer.package);
    let judged = fix.no_route.iter().any(|h| {
        (&h.category, &h.package) == (&provider.0, &provider.1)
            && h.holders
                .iter()
                .any(|(c, v, _)| *c == cp && *v == consumer.version)
    });
    judged
        || super::holder_has_route(super::HolderRouteArgs {
            gate: plan.lazy.gate(),
            config: &plan.req.config,
            root: &plan.req.root,
            holder: &(
                consumer.category.clone(),
                consumer.package.clone(),
                consumer.version.clone(),
            ),
            provider,
            new_provider: &[new.to_string()],
            with_bdeps: plan.req.with_bdeps,
        })
        .is_some()
}

/// Name the keyword, licence and mask changes the relaxed plan's members need
/// (the walk's own [`visibility_changes`]), mark their rows, and fill the
/// `#required by` chains from the settled entries.
pub(crate) fn record_relaxed_changes(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    order: &[(String, String)],
    result: &mut GraphResult,
) {
    for (cp, version) in order {
        let Some(record) = lazy.record(cp, version) else {
            continue;
        };
        let Ok(candidates) = lazy
            .gate()
            .repo_candidates(&record.category, &record.package)
        else {
            continue;
        };
        let Some(resolved) = candidates
            .iter()
            .filter(|c| c.version == record.version && c.repo_name == record.repo_name)
            .max_by_key(|c| c.repo_priority)
        else {
            continue;
        };
        let provenance =
            super::visibility_provenance(resolved, &record.category, &record.package, &req.config);
        let cpv_str = resolved.match_str(&record.category, &record.package);
        let changes = visibility_changes(VisibilityChangesArgs {
            resolved,
            category: &record.category,
            package: &record.package,
            version: &record.version,
            cpv_str: &cpv_str,
            config: &req.config,
            mask_entry: &provenance,
            suggest_keywords: req.autounmask_suggest_keywords,
            suggest_license: req.autounmask_suggest_license,
            suggest_masks: req.autounmask_suggest_masks,
            all_candidates: &|| candidates.clone(),
        });
        result.autounmask_keyword_changes.extend(changes.keyword);
        result.autounmask_license_changes.extend(changes.license);
        result.autounmask_mask_changes.extend(changes.mask);
        if let Some(entry) = result
            .entries
            .iter_mut()
            .find(|e| e.category == record.category && e.package == record.package)
        {
            entry.keyword_mask = super::keyword_mask_marker(
                resolved,
                &record.category,
                &record.package,
                &req.config,
                &provenance.mask_entry,
            );
            entry.provenance = provenance;
        }
    }
    let top_level = TopLevel {
        atoms: req.atoms.iter().map(String::as_str).collect(),
        sets: &req.argument_sets,
    };
    for changes in [
        &mut result.autounmask_keyword_changes,
        &mut result.autounmask_license_changes,
        &mut result.autounmask_mask_changes,
    ] {
        fill_non_use_change_chains(&result.entries, changes, &top_level, &req.root);
    }
}
