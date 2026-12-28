//! Post-solve abort validation over a solved plan (REQUIRED_USE, USE flips, miss disclosure) and its filing.

use crate::solver_bridge::*;

/// A dependency a parent flip rescued: `(child cp, owner, atom, suggestion)`.
pub(crate) type RescuedDep = (
    (String, String),
    (String, String),
    String,
    super::ParentUseSuggestion,
);

// --- S9 post-solve abort validator -------------------------------------------

/// S9: what the read-only post-solve validator fills in:
/// the abort channels `graph_result_from_order` leaves empty when the
/// engine solved a plan Portage would have refused.
pub(crate) struct BridgeAbortValidation {
    pub(crate) autounmask_use_changes: Vec<AutounmaskChange>,
    pub(crate) masked_deps: Vec<MaskedDepReport>,
    pub(crate) use_unsat_deps: Vec<UseUnsatDepReport>,
    pub(crate) plain_miss_deps: Vec<PlainMissDepReport>,
    pub(crate) nvc_entries: Vec<GraphEntry>,
    pub(crate) nvc_dep_atoms: HashMap<(String, String), String>,
    /// Parent USE flips Portage records instead of a miss: the parent's
    /// flipped USE columns, applied to its entry post-validation.
    pub(crate) parent_flips: Vec<BridgeParentFlip>,
    /// The `package.use` flips of the recorded changes, per `cat/pkg`: Portage
    /// shows the package with the flipped USE (`USE="-eqflag"`).
    pub(crate) use_flips: HashMap<String, HashMap<String, bool>>,
}

/// One recorded parent flip: the parent whose own USE Portage suggests changing
/// so a conditional USE-dep of its dependency holds.
pub(crate) struct BridgeParentFlip {
    pub(crate) parent: (String, String),
    pub(crate) candidate: Candidate,
    pub(crate) new_use: HashSet<String>,
}

/// S9: replay the default path's three abort predicates
/// over a solved pubgrub plan -- REQUIRED_USE (`entry_use_display`), miss
/// disclosure (`record_miss_disclosure`) and the USE-change gate
/// (`entry_use_flags`) -- reusing their helpers. Read-only: `order` and
/// `parents` are untouched, and `None` (no notices) leaves the result
/// exactly as `graph_result_from_order` built it. `Err` is a REQUIRED_USE
/// refusal, the same `Error::Detail` text the walk returns.
// Portage: depgraph.py need_config_change:11708, _show_unsatisfied_dep, _add_pkg
pub(crate) fn bridge_validate_aborts(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    parents: &HashMap<String, Vec<(String, String)>>,
    entries: &[GraphEntry],
) -> Result<Option<BridgeAbortValidation>, String> {
    // `--nodeps` never expands deps, so nothing can miss or flip.
    if req.nodeps {
        return Ok(None);
    }
    // Merge-bound members plus installed-kept solution members: the
    // engine's plan treats a kept install as the selected version, so its
    // dependents' atoms match against it (the pg34-nlib shape: the child
    // is `AlreadyInstalled` while the parent still needs the flip). Only
    // merge-bound members get the REQUIRED_USE check and edge expansion,
    // like the walk (installed outcomes skip both).
    struct Member<'a> {
        cp: String,
        version: String,
        merge_bound: bool,
        record: LoadedVersion,
        use_set: HashSet<String>,
        entry: &'a GraphEntry,
    }
    let mut members: Vec<Member<'_>> = Vec::new();
    for entry in entries {
        let (version, merge_bound) = match &entry.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                (Some(version.clone()), true)
            }
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => {
                (Some(to.clone()), true)
            }
            PretendOutcome::AlreadyInstalled { version } => (Some(version.clone()), false),
            _ => (None, false),
        };
        let Some(version) = version else { continue };
        let cp = format!("{}/{}", entry.category, entry.package);
        // An installed-only pick has no repo record: read its vdb deps like
        // the entry builder does, so its dependents' atoms still match
        // against it instead of misclassifying as a miss.
        // Portage: resolve/pretend.rs:787-824 (installed-only AlreadyInstalled).
        let record = lazy.record(&cp, &version).or_else(|| {
            let (category, package) = cp.split_once('/')?;
            lazy.installed_record(category, package, &version)
        });
        let Some(record) = record else {
            continue;
        };
        let use_set = lazy.use_of(&record);
        let use_set = use_set.as_ref().clone();
        members.push(Member {
            cp,
            version,
            merge_bound,
            record,
            use_set,
            entry,
        });
    }
    let top_level = TopLevel {
        atoms: req.atoms.iter().map(String::as_str).collect(),
        sets: &req.argument_sets,
    };
    // (c) REQUIRED_USE first: like `assemble_pass_result`, a violation fails
    // the whole call, so edge misses never report alongside one.
    let mut violations: Vec<((bool, usize), String)> = Vec::new();
    for member in &members {
        if !member.merge_bound {
            continue;
        }
        let required_use = member.record.required_use.trim();
        if required_use.is_empty() {
            continue;
        }
        let (category, package) = (
            member.entry.category.as_str(),
            member.entry.package.as_str(),
        );
        let iuse_set = implicit_iuse_set(&member.record.iuse, &req.config);
        match portage_required_use::check_required_use(required_use, &member.use_set, &iuse_set) {
            Ok(true) => continue,
            Ok(false) => {}
            Err(e) => return Err(e.to_string()),
        }
        let normalized = required_use
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let reduced = match portage_required_use::unsatisfied_reduced(
            required_use,
            &member.use_set,
            &iuse_set,
        ) {
            Ok(Some(reduced)) => portage_required_use::human_readable(&reduced),
            _ => portage_required_use::human_readable(&normalized),
        };
        let full = portage_required_use::human_readable(&normalized);
        let use_display =
            pkg_use_display_for(lazy.gate(), &req.config, category, package, &member.version);
        let cpv_repo = if member.record.repo_name.is_empty() {
            format!("{}/{package}-{}", category, member.version)
        } else {
            format!(
                "{}/{package}-{}::{}",
                category, member.version, member.record.repo_name
            )
        };
        let owner = parents
            .get(&format!("{}-{}", member.cp, member.version))
            .and_then(|requirers| requirers.first().cloned());
        let dep_chain = required_use_dep_chain(&owner, (category, package), &top_level, entries);
        let xinfo = req
            .atoms
            .iter()
            .find(|atom| {
                parse_dep_atom(atom, "solver_bridge_request_match").is_some_and(|parsed| {
                    format!("{}/{}", parsed.category, parsed.package) == member.cp
                })
            })
            .cloned()
            .or_else(|| {
                entries
                    .iter()
                    .flat_map(|entry| entry.deps.iter())
                    .find(|dep| dep.category == category && dep.package == package)
                    .map(|dep| dep.evaluated.clone())
            })
            .unwrap_or_else(|| member.cp.clone());
        // Walk (last-declared-first) order for top-level violations; a
        // dependency-only violation keeps plan order.
        let key = match req.atoms.iter().rposition(|atom| {
            parse_dep_atom(atom, "solver_bridge_request_key").is_some_and(|parsed| {
                format!("{}/{}", parsed.category, parsed.package) == member.cp
            })
        }) {
            Some(position) => (false, usize::MAX - position),
            None => (true, 0),
        };
        violations.push((
            key,
            render_required_use_block(RenderRequiredUseBlockArgs {
                xinfo: &xinfo,
                cpv_repo: &cpv_repo,
                use_display: &use_display,
                reduced_human: &reduced,
                full_human: &full,
                dep_chain: &dep_chain,
            }),
        ));
    }
    if !violations.is_empty() {
        violations.sort_by_key(|(key, _)| *key);
        return Err(violations.into_iter().map(|(_, block)| block).collect());
    }
    // (a)/(b) edge pass over entry deps (already USE-reduced under the
    // member's config USE, like the walk's queued atoms): each dep either
    // resolves to a plan member whose USE satisfies it, needs a
    // `package.use` flip, or is a miss the disclosure helpers classify.
    let member_strings: Vec<String> = members
        .iter()
        .map(|member| {
            let entry = member.entry;
            format!(
                // match-str-ok: solver graph entry (Option fields), not a Candidate
                "{}-{}:{}/{}::{}",
                member.cp,
                member.version,
                entry.slot.clone().unwrap_or_default(),
                entry.sub_slot.clone().unwrap_or_default(),
                entry.repo_name.clone().unwrap_or_default(),
            )
        })
        .collect();
    let member_refs: Vec<&str> = member_strings.iter().map(String::as_str).collect();
    let mut flips: HashMap<String, HashMap<String, bool>> = HashMap::new();
    let mut changes: Vec<AutounmaskChange> = Vec::new();
    struct Miss {
        category: String,
        package: String,
        display: String,
        evaluated: String,
        owners: Vec<(String, String)>,
    }
    let mut misses: Vec<Miss> = Vec::new();
    // Dependencies a parent flip rescued: `(child cp, owner, atom, suggestion)`.
    let mut rescued: Vec<RescuedDep> = Vec::new();
    let mut parent_flips: Vec<BridgeParentFlip> = Vec::new();
    for member in &members {
        // A kept install's own deps never expand under the engine's leaf
        // rule, so only merge-bound members contribute edges (they still
        // serve as match targets above).
        if !member.merge_bound {
            continue;
        }
        let owner = (member.entry.category.clone(), member.entry.package.clone());
        for dep in &member.entry.deps {
            // Choice groups resolve to the taken branch inside the engine;
            // attributing a USE atom to one branch needs the `||` walk the
            // fixpoint already ran, so deferred edges stay out.
            // Only a `||` branch is attributed by the engine's choice; a bare
            // `virtual/*` atom is deferred for ordering but still checked.
            if dep.disjunctive && dep.alt.is_some_and(|(group, _)| group != u32::MAX) {
                continue;
            }
            // Build-time keys travel for every merge-bound ebuild: the default
            // walk drops them only for a *binary* candidate without
            // `--with-bdeps` (`enqueue_deps.rs`), and the bridge offers none.
            // A binary's build-time dependencies are optional: a miss there
            // is ignored rather than reported.
            // Portage: depgraph.py, _add_pkg_dep_string
            if dep.priority.optional && dep.priority.buildtime {
                continue;
            }
            if crate::pprovided_matches(&dep.evaluated, &req.config.package_provided) {
                continue;
            }
            let Some(parsed) = parse_dep_atom(&dep.evaluated, "solver_bridge_build_deps") else {
                continue;
            };
            if parsed.blocker != portage_dep::Blocker::None {
                continue;
            }
            let member_matched = portage_dep::match_from_list(&dep.evaluated, &member_refs)
                .is_some_and(|hits| !hits.is_empty());
            // The walk settles `AlreadyInstalled` before any miss disclosure:
            // an installed instance satisfying the atom (USE-aware, like the
            // installed-only fallback) counts as satisfied even when no plan
            // member names it. Version-only helpers are repo-candidate-only,
            // so they must not decide this test.
            // Portage: resolve/pretend.rs:787-824.
            let installed_satisfies =
                super::best_installed_matching(&req.root, &dep.evaluated, &req.config).is_some();
            let matched = member_matched || installed_satisfies;
            let use_deps: Vec<portage_dep::UseDep> = parsed
                .use_deps
                .clone()
                .filter(|deps| !deps.is_empty())
                .unwrap_or_default();
            if matched {
                if use_deps.is_empty() {
                    continue;
                }
                // Installed-only satisfaction with no plan member: the vdb USE
                // already held (`best_installed_matching` above), so the edge
                // is satisfied like the walk's `AlreadyInstalled`.
                let Some(child) = members.iter().find(|candidate| {
                    format!("{}/{}", candidate.entry.category, candidate.entry.package)
                        == format!("{}/{}", parsed.category, parsed.package)
                }) else {
                    continue;
                };
                let mut child_use = child.use_set.clone();
                if let Some(applied) =
                    flips.get(&format!("{}/{}", child.entry.category, child.entry.package))
                {
                    for (flag, enabled) in applied {
                        if *enabled {
                            child_use.insert(flag.clone());
                        } else {
                            child_use.remove(flag);
                        }
                    }
                }
                let iuse_declared: HashSet<String> = child
                    .record
                    .iuse
                    .split_whitespace()
                    .map(|token| token.trim_start_matches(['+', '-']).to_string())
                    .collect();
                if portage_dep::use_deps_satisfied_union(
                    &use_deps,
                    &iuse_declared,
                    &[&req.config.iuse_effective],
                    &child_use,
                ) {
                    continue;
                }
                // The `entry_use_flags` predicate verbatim: an unsatisfied
                // plain USE-dep with a settable flip becomes a `package.use`
                // change (the need_config_change gate); otherwise a miss.
                let flip = lazy
                    .gate()
                    .repo_candidates(&parsed.category, &parsed.package)
                    .ok()
                    .and_then(|candidates| {
                        candidates
                            .iter()
                            .find(|candidate| candidate.version == child.version)
                            .and_then(|candidate| {
                                suggested_use_flip(
                                    candidate,
                                    &parsed.category,
                                    &parsed.package,
                                    &use_deps,
                                    &req.config,
                                )
                                .map(|flip| (candidate.clone(), flip))
                            })
                    });
                if let Some((candidate, flip)) = flip
                    && req.autounmask_suggest_use
                {
                    let token = flip
                        .iter()
                        .map(|(flag, enabled)| {
                            if *enabled {
                                flag.clone()
                            } else {
                                format!("-{flag}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(" ");
                    let candidates = lazy
                        .gate()
                        .repo_candidates(&parsed.category, &parsed.package)
                        .map(|arc| arc.as_ref().clone())
                        .unwrap_or_default();
                    changes.push(AutounmaskChange {
                        atom: autounmask_use_atom_form(
                            &candidate,
                            &candidates,
                            &parsed.category,
                            &parsed.package,
                            &req.config,
                        ),
                        token,
                        dep_chain: Vec::new(),
                        trigger: Some(owner.clone()),
                        mask_entry: None,
                    });
                    flips
                        .entry(format!("{}/{}", parsed.category, parsed.package))
                        .or_default()
                        .extend(flip);
                    continue;
                }
                // The parent's own flip (`_apply_parent_use_changes`): with
                // `--autounmask-backtrack` off the change is recorded and the run
                // fails on the dependency, no merge rows. `--autounmask-backtrack=y`
                // does the same: `_apply_parent_use_changes` only turns the failed
                // dependency's suggestions into changes, it never restarts.
                if req.autounmask_suggest_use
                    && let Some(flip) = parent_flip_rescue(ParentFlipRescueArgs {
                        req,
                        lazy,
                        entries,
                        owner: &owner,
                        unevaluated: &dep.atom,
                        child_iuse: &iuse_declared,
                        child_use: &child_use,
                    })
                {
                    changes.push(flip.change);
                    rescued.push((
                        (parsed.category.clone(), parsed.package.clone()),
                        owner.clone(),
                        dep.atom.clone(),
                        flip.suggestion,
                    ));
                    parent_flips.push(flip.parent_flip);
                    continue;
                }
            }
            match misses
                .iter_mut()
                .find(|miss| miss.category == parsed.category && miss.package == parsed.package)
            {
                Some(miss) => {
                    if !miss.owners.contains(&owner) {
                        miss.owners.push(owner.clone());
                    }
                }
                None => misses.push(Miss {
                    category: parsed.category.clone(),
                    package: parsed.package.clone(),
                    display: dep.atom.clone(),
                    evaluated: dep.evaluated.clone(),
                    owners: vec![owner.clone()],
                }),
            }
        }
    }
    if changes.is_empty() && misses.is_empty() && rescued.is_empty() {
        return Ok(None);
    }
    // (b) miss disclosure, one report per `cat/pkg` exactly like
    // `record_miss_disclosure` (masked first, then `[use]`, then plain).
    let mut validation = BridgeAbortValidation {
        autounmask_use_changes: changes,
        masked_deps: Vec::new(),
        use_unsat_deps: Vec::new(),
        plain_miss_deps: Vec::new(),
        nvc_entries: Vec::new(),
        nvc_dep_atoms: HashMap::new(),
        parent_flips,
        use_flips: flips,
    };
    for ((category, package), owner, atom, suggestion) in rescued {
        let mut entry = GraphEntry {
            bootstrap: None,
            discovery: 0,
            dep_input: None,
            category: category.clone(),
            package: package.clone(),
            outcome: PretendOutcome::NoVisibleCandidate,
            blockers: Vec::new(),
            slot: None,
            sub_slot: None,
            repo_name: None,
            oldbest: Vec::new(),
            use_flags_display: Vec::new(),
            use_expand_display: Vec::new(),
            use_expand_display_p: Vec::new(),
            keyword_mask: None,
            new_slot: false,
            interactive: false,
            fetch_restrict: false,
            fetch_restrict_satisfied: false,
            download_files: Vec::new(),
            required_by: vec![owner],
            source: super::CandidateSource::Ebuild,
            provenance: super::VisibilityProvenance::default(),
            keyword_suggestion: None,
            use_suggestion: None,
            parent_use_suggestion: None,
            targets_running_root: false,
            remote_binary: false,
            build_id: None,
            build_time: None,
            deps: Vec::new(),
            cycle_use_changes: None,
            cycle_targets: Vec::new(),
        };
        entry.parent_use_suggestion = Some(suggestion);
        validation.nvc_entries.push(entry);
        validation.nvc_dep_atoms.insert((category, package), atom);
    }
    for miss in &misses {
        if let Some(masked) = masked_candidates_for_atom(lazy.gate(), &miss.display, &req.config) {
            let gate = lazy.gate();
            let pool = gate
                .repo_candidates(&miss.category, &miss.package)
                .unwrap_or_default();
            let notes = crate::masked_row_notes(
                &pool,
                gate.repos,
                &masked,
                Some(&miss.display),
                &req.config,
            );
            validation.masked_deps.push(MaskedDepReport {
                category: miss.category.clone(),
                package: miss.package.clone(),
                atom: miss.display.clone(),
                masked,
                chain: Vec::new(),
                notes,
            });
        } else if let Some(rows) = use_unsat_candidates_for_atom(UseUnsatCandidatesForAtomArgs {
            root: &req.root,
            entries,
            display_atom: &miss.display,
            evaluated_atom: &miss.evaluated,
            owner: miss.owners.first(),
            config: &req.config,
            gate: lazy.gate(),
        }) {
            validation.use_unsat_deps.push(UseUnsatDepReport {
                category: miss.category.clone(),
                package: miss.package.clone(),
                atom: miss.display.clone(),
                rows,
                chain: Vec::new(),
            });
        } else {
            validation.plain_miss_deps.push(PlainMissDepReport {
                category: miss.category.clone(),
                package: miss.package.clone(),
                atom: miss.display.clone(),
                chain: Vec::new(),
                binary_only: req.usepkgonly,
            });
        }
        let mut owners = miss.owners.clone();
        owners.sort();
        owners.dedup();
        validation.nvc_entries.push(GraphEntry {
            bootstrap: None,
            discovery: 0,
            dep_input: None,
            category: miss.category.clone(),
            package: miss.package.clone(),
            outcome: PretendOutcome::NoVisibleCandidate,
            blockers: Vec::new(),
            slot: None,
            sub_slot: None,
            repo_name: None,
            oldbest: Vec::new(),
            use_flags_display: Vec::new(),
            use_expand_display: Vec::new(),
            use_expand_display_p: Vec::new(),
            keyword_mask: None,
            new_slot: false,
            interactive: false,
            fetch_restrict: false,
            fetch_restrict_satisfied: false,
            download_files: Vec::new(),
            required_by: owners,
            source: super::CandidateSource::Ebuild,
            provenance: super::VisibilityProvenance::default(),
            keyword_suggestion: None,
            use_suggestion: None,
            parent_use_suggestion: None,
            targets_running_root: false,
            remote_binary: false,
            build_id: None,
            build_time: None,
            deps: Vec::new(),
            cycle_use_changes: None,
            cycle_targets: Vec::new(),
        });
        validation.nvc_dep_atoms.insert(
            (miss.category.clone(), miss.package.clone()),
            miss.display.clone(),
        );
    }
    Ok(Some(validation))
}

/// Whether a solved plan replaces a package whose installed instance is
/// still required by an installed package of the required set.
pub(crate) fn breaks_installed_use(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    installed: &[super::InstalledPackage],
    kept: &KeptInstalled,
    entries: &[GraphEntry],
) -> bool {
    let mut seeds = req.config.blocker_retry_seed_atoms.clone();
    seeds.extend(req.atoms.iter().cloned());
    seeds.sort();
    seeds.dedup();
    let reachable =
        super::required_set_reachable_cps(&req.root, &seeds, &req.config.system_packages);
    let ctx = InstalledUseCtx {
        req,
        lazy,
        installed,
        kept,
        entries,
    };
    let parent_use = super::ParentUse {
        gate: lazy.gate(),
        config: &req.config,
        root: &req.root,
        entries,
    };
    installed.iter().any(|consumer| {
        let cp = (consumer.category.clone(), consumer.package.clone());
        reachable.contains(&cp)
            && !is_merge_bound(entries, &cp)
            && consumer_breaks_installed_use(ctx, parent_use, consumer)
    })
}

#[derive(Clone, Copy)]
struct InstalledUseCtx<'a> {
    req: &'a ResolveRequest,
    lazy: &'a LazyRepo,
    installed: &'a [super::InstalledPackage],
    kept: &'a KeptInstalled,
    entries: &'a [GraphEntry],
}

fn is_merge_bound(entries: &[GraphEntry], cp: &(String, String)) -> bool {
    entries.iter().any(|e| {
        e.category == cp.0 && e.package == cp.1 && super::merge_bound_version(&e.outcome).is_some()
    })
}

fn consumer_breaks_installed_use(
    ctx: InstalledUseCtx<'_>,
    parent_use: super::ParentUse<'_>,
    consumer: &super::InstalledPackage,
) -> bool {
    let strings =
        ctx.lazy
            .installed_dep_strings(&consumer.category, &consumer.package, &consumer.version);
    let use_set = installed_pkg_iuse_and_use(
        &ctx.req.root,
        &consumer.category,
        &consumer.package,
        &consumer.version,
    )
    .1;
    let keys: &[usize] = if ctx.req.with_bdeps {
        &[1, 4, 3, 0, 2]
    } else {
        &[1, 4, 3]
    };
    keys.iter().any(|&key| {
        let parsed = super::parse_deps(&strings[key], &ctx.lazy.config);
        let mut atoms = Vec::new();
        collect_active_atoms(&parsed, &use_set, &mut atoms);
        atoms
            .iter()
            .any(|text| installed_consumer_conflicts(ctx, parent_use, consumer, text))
    })
}

fn collect_active_atoms(
    entries: &[portage_solver::DepEntry],
    use_set: &HashSet<String>,
    out: &mut Vec<String>,
) {
    use portage_solver::DepEntry;
    for entry in entries {
        match entry {
            DepEntry::Atom(dep) if dep.blocker.is_none() => out.push(dep.to_string()),
            DepEntry::UseConditional {
                flag,
                negate,
                children,
            } => {
                if use_set.contains(flag.as_str()) != *negate {
                    collect_active_atoms(children, use_set, out);
                }
            }
            DepEntry::AllOf(children)
            | DepEntry::AnyOf(children)
            | DepEntry::ExactlyOneOf(children)
            | DepEntry::AtMostOneOf(children) => {
                collect_active_atoms(children, use_set, out);
            }
            _ => {}
        }
    }
}

fn installed_consumer_conflicts(
    ctx: InstalledUseCtx<'_>,
    parent_use: super::ParentUse<'_>,
    consumer: &super::InstalledPackage,
    atom_text: &str,
) -> bool {
    let Some(atom) = parse_dep_atom(atom_text, "solver_bridge_installed_use") else {
        return false;
    };
    if atom.blocker != portage_dep::Blocker::None {
        return false;
    }
    let Some(target) = installed_target_matches(ctx, &atom, atom_text) else {
        return false;
    };
    let parent = (
        consumer.category.as_str(),
        consumer.package.as_str(),
        consumer.version.as_str(),
    );
    let use_deps = parent_use.use_deps(parent, atom_text);
    planned_breaks_atom(ctx, &atom, atom_text, target, &use_deps)
}

fn installed_target_matches<'a>(
    ctx: InstalledUseCtx<'a>,
    atom: &portage_dep::Atom,
    atom_text: &str,
) -> Option<&'a super::InstalledPackage> {
    let key = (atom.category.clone(), atom.package.clone());
    ctx.installed.iter().find(|inst| {
        inst.category == atom.category
            && inst.package == atom.package
            && super::installed_instance_accepts(InstalledInstanceAcceptsArgs {
                root: &ctx.req.root,
                config: &ctx.req.config,
                key: &key,
                version: &inst.version,
                slot: &inst.slot,
                atom_text,
                atom,
            })
    })
}

fn planned_breaks_atom(
    ctx: InstalledUseCtx<'_>,
    atom: &portage_dep::Atom,
    atom_text: &str,
    target: &super::InstalledPackage,
    use_deps: &[portage_dep::UseDep],
) -> bool {
    let Some(entry) = ctx.entries.iter().find(|e| {
        e.category == atom.category
            && e.package == atom.package
            && e.slot.as_deref() == Some(target.slot.as_str())
            && super::merge_bound_version(&e.outcome).is_some()
    }) else {
        return false;
    };
    let Some(version) = super::merge_bound_version(&entry.outcome) else {
        return false;
    };
    let cp = format!("{}/{}", atom.category, atom.package);
    let Some(record) = ctx.lazy.record(&cp, version) else {
        return false;
    };
    let planned = format!(
        // match-str-ok: solver graph entry (Option fields), not a Candidate
        "{}/{}-{}:{}/{}::{}",
        entry.category,
        entry.package,
        version,
        entry.slot.as_deref().unwrap_or_default(),
        entry.sub_slot.as_deref().unwrap_or_default(),
        entry.repo_name.as_deref().unwrap_or_default(),
    );
    if portage_dep::match_from_list(atom_text, &[planned.as_str()]).is_none_or(|m| m.is_empty()) {
        return false;
    }
    let mut use_set = ctx.lazy.use_of(&record).as_ref().clone();
    let cpv = format!("{cp}-{version}");
    if let Some(flips) = ctx.kept.autounmask_use.get(&cpv) {
        apply_use_flips(&mut use_set, flips);
    }
    let iuse: HashSet<String> = parse_iuse(&record.iuse).into_iter().collect();
    !portage_dep::use_deps_satisfied_union(
        use_deps,
        &iuse,
        &[&ctx.req.config.iuse_effective],
        &use_set,
    )
}

/// What [`parent_flip_rescue`] reads.
pub(crate) struct ParentFlipRescueArgs<'a> {
    pub(crate) req: &'a ResolveRequest,
    pub(crate) lazy: &'a LazyRepo,
    pub(crate) entries: &'a [GraphEntry],
    /// The requiring parent `(category, package)`.
    pub(crate) owner: &'a (String, String),
    /// The dependency token as written (conditionals unevaluated).
    pub(crate) unevaluated: &'a str,
    /// The unsatisfied dependency's IUSE and effective USE.
    pub(crate) child_iuse: &'a HashSet<String>,
    pub(crate) child_use: &'a HashSet<String>,
}

/// A parent flip that makes the dependency hold.
pub(crate) struct ParentFlipRescue {
    pub(crate) change: AutounmaskChange,
    pub(crate) suggestion: super::ParentUseSuggestion,
    pub(crate) parent_flip: BridgeParentFlip,
}

/// The parent-side USE change Portage records when a USE-dep holds only after the
/// *parent's* own flag moves (`aup0b`: `aup0d[foo(-)?]` with a child that has no
/// `foo`): the same `suggested_parent_use_candidate` the default walk uses, kept
/// only when the re-evaluated dependency is satisfied by the planned child.
// Portage: depgraph.py, _apply_parent_use_changes
pub(crate) fn parent_flip_rescue(args: ParentFlipRescueArgs<'_>) -> Option<ParentFlipRescue> {
    let ParentFlipRescueArgs {
        req,
        lazy,
        entries,
        owner,
        unevaluated,
        child_iuse,
        child_use,
    } = args;
    let suggestion =
        suggested_parent_use_candidate(lazy.gate(), entries, unevaluated, owner, &req.config)?;
    let (pc, pp, _pv, target_use) = suggestion.clone();
    let (parent_cand, _iuse, parent_use, _required_use) =
        super::parent_use_state(lazy.gate(), entries, owner, &req.config)?;
    let mut new_use = parent_use.as_ref().clone();
    for (flag, want) in &target_use {
        if *want {
            new_use.insert(flag.clone());
        } else {
            new_use.remove(flag);
        }
    }
    let re_atom = portage_dep::evaluate_atom_conditionals(unevaluated, &new_use)?;
    let re_parsed = parse_dep_atom(&re_atom, "solver_bridge_re_atom")?;
    let re_use_deps = re_parsed.use_deps.clone().unwrap_or_default();
    if !portage_dep::use_deps_satisfied_union(
        &re_use_deps,
        child_iuse,
        &[&req.config.iuse_effective],
        child_use,
    ) {
        return None;
    }
    let parent_all = lazy
        .gate()
        .repo_candidates(&pc, &pp)
        .map(|arc| arc.as_ref().clone())
        .unwrap_or_default();
    let token = target_use
        .iter()
        .map(|(flag, enabled)| {
            if *enabled {
                flag.clone()
            } else {
                format!("-{flag}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    // A top-level parent's chain is pre-filled (Portage never prints the start node).
    let top_level = TopLevel {
        atoms: req.atoms.iter().map(String::as_str).collect(),
        sets: &req.argument_sets,
    };
    let dep_chain = req
        .atoms
        .iter()
        .find(|atom| {
            parse_dep_atom(atom, "solver_bridge_dep_chain").is_some_and(|a| {
                a.category == pc && a.package == pp && a.blocker == portage_dep::Blocker::None
            })
        })
        .map(|atom| top_level.required_by(atom))
        .unwrap_or_default();
    Some(ParentFlipRescue {
        change: AutounmaskChange {
            atom: autounmask_use_atom_form(&parent_cand, &parent_all, &pc, &pp, &req.config),
            token,
            trigger: None,
            mask_entry: None,
            dep_chain,
        },
        suggestion,
        parent_flip: BridgeParentFlip {
            parent: (pc, pp),
            candidate: parent_cand,
            new_use,
        },
    })
}

/// S9: file a [`BridgeAbortValidation`] into a
/// `graph_result_from_order` result: NVC entries join the graph, report
/// and change chains walk out of the final entries, and the outcome
/// re-derives through `abort_outcome` exactly like the settled walk.
pub(crate) fn bridge_apply_validation(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    result: &mut GraphResult,
    validation: BridgeAbortValidation,
) {
    // A dependency that cannot be satisfied is a single unresolved node, not
    // the solved member the engine also picked for it.
    let nvc_keys: HashSet<(String, String)> = validation
        .nvc_entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    result
        .entries
        .retain(|e| !nvc_keys.contains(&(e.category.clone(), e.package.clone())));
    result.entries.extend(validation.nvc_entries);
    // Each package a recorded change flips is shown with the flipped USE.
    for (cp, applied) in &validation.use_flips {
        let Some(entry) = result
            .entries
            .iter_mut()
            .find(|e| format!("{}/{}", e.category, e.package) == *cp)
        else {
            continue;
        };
        let version = match &entry.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                version.clone()
            }
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to.clone(),
            _ => continue,
        };
        let Some(record) = lazy.record(cp, &version) else {
            continue;
        };
        let mut use_set = lazy.use_of(&record).as_ref().clone();
        let flipped: Vec<(String, bool)> = applied.iter().map(|(f, on)| (f.clone(), *on)).collect();
        apply_use_flips(&mut use_set, &flipped);
        let (disp, pv_disp, p_disp) =
            bridge_use_columns(req, cp, &record, &version, &use_set, &entry.outcome);
        entry.use_flags_display = disp;
        entry.use_expand_display = pv_disp;
        entry.use_expand_display_p = p_disp;
    }
    // The parent keeps the flipped USE the recorded change shows.
    for flip in &validation.parent_flips {
        let (disp, pv_disp, p_disp) = super::flipped_parent_display(
            &flip.candidate,
            &flip.parent.0,
            &flip.parent.1,
            &flip.new_use,
            &req.config,
        );
        if let Some(parent) = result
            .entries
            .iter_mut()
            .find(|e| e.category == flip.parent.0 && e.package == flip.parent.1)
        {
            parent.use_flags_display = disp;
            parent.use_expand_display = pv_disp;
            parent.use_expand_display_p = p_disp;
        }
    }
    if !validation.parent_flips.is_empty() {
        // A parent-flip rescue pre-empts the `_success_without_autounmask` tail.
        result.autounmask_no_clean_tail = true;
    }
    result.masked_deps = validation.masked_deps;
    result.use_unsat_deps = validation.use_unsat_deps;
    result.plain_miss_deps = validation.plain_miss_deps;
    let top_level = TopLevel {
        atoms: req.atoms.iter().map(String::as_str).collect(),
        sets: &req.argument_sets,
    };
    for report in &mut result.masked_deps {
        let atom = report.atom.clone();
        report.chain = masked_dep_chain(MaskedDepChainArgs {
            repos: &lazy.repos,
            config: &req.config,
            entries: &result.entries,
            category: &report.category,
            package: &report.package,
            atoms: &req.atoms,
            argument_sets: &req.argument_sets,
            root: &req.root,
            atom: &atom,
        });
    }
    for report in &mut result.use_unsat_deps {
        let atom = report.atom.clone();
        report.chain = masked_dep_chain(MaskedDepChainArgs {
            repos: &lazy.repos,
            config: &req.config,
            entries: &result.entries,
            category: &report.category,
            package: &report.package,
            atoms: &req.atoms,
            argument_sets: &req.argument_sets,
            root: &req.root,
            atom: &atom,
        });
    }
    for report in &mut result.plain_miss_deps {
        let atom = report.atom.clone();
        report.chain = masked_dep_chain(MaskedDepChainArgs {
            repos: &lazy.repos,
            config: &req.config,
            entries: &result.entries,
            category: &report.category,
            package: &report.package,
            atoms: &req.atoms,
            argument_sets: &req.argument_sets,
            root: &req.root,
            atom: &atom,
        });
    }
    result.autounmask_use_changes = validation.autounmask_use_changes;
    fill_use_change_chains(
        &result.entries,
        &mut result.autounmask_use_changes,
        &top_level,
        &req.root,
    );
    // A bare USE-change gate keeps `Complete` (Portage fails it later in
    // `_display_autounmask`); a disclosed miss aborts like the walk.
    if !validation.nvc_dep_atoms.is_empty() {
        result.outcome = abort_outcome(AbortOutcomeArgs {
            entries: &result.entries,
            masked_deps: &result.masked_deps,
            circular_deps: &result.circular_deps,
            cycle_display: &result.cycle_display,
            cycle_display_idx: &[],
            nvc_dep_atoms: &validation.nvc_dep_atoms,
            virtual_cycle: &[],
        });
    }
}
