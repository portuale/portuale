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

/// One solution member the post-solve validator checks.
struct Member<'a> {
    cp: String,
    version: String,
    merge_bound: bool,
    record: LoadedVersion,
    use_set: HashSet<String>,
    entry: &'a GraphEntry,
}

/// One unclassified dependency miss collected by the edge pass.
struct Miss {
    category: String,
    package: String,
    display: String,
    evaluated: String,
    owners: Vec<(String, String)>,
}

/// Mutable findings of the edge pass.
#[derive(Default)]
struct EdgeEffects {
    flips: HashMap<String, HashMap<String, bool>>,
    changes: Vec<AutounmaskChange>,
    misses: Vec<Miss>,
    rescued: Vec<RescuedDep>,
    parent_flips: Vec<BridgeParentFlip>,
}

/// Shared inputs of the edge pass.
struct EdgeScan<'a> {
    req: &'a ResolveRequest,
    lazy: &'a LazyRepo,
    entries: &'a [GraphEntry],
    members: &'a [Member<'a>],
    member_strings: Vec<String>,
}

/// The values of one matched USE dependency.
struct MatchedUseDep<'a> {
    owner: &'a (String, String),
    dep: &'a super::DepEdge,
    parsed: &'a portage_dep::Atom,
    use_deps: Vec<portage_dep::UseDep>,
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
    let members = validate_members(lazy, entries);
    check_required_use(req, lazy, parents, entries, &members)?;
    let mut effects = scan_dependencies(req, lazy, entries, &members);
    if effects.changes.is_empty() && effects.misses.is_empty() && effects.rescued.is_empty() {
        return Ok(None);
    }
    let mut validation = BridgeAbortValidation {
        autounmask_use_changes: std::mem::take(&mut effects.changes),
        masked_deps: Vec::new(),
        use_unsat_deps: Vec::new(),
        plain_miss_deps: Vec::new(),
        nvc_entries: Vec::new(),
        nvc_dep_atoms: HashMap::new(),
        parent_flips: std::mem::take(&mut effects.parent_flips),
        use_flips: std::mem::take(&mut effects.flips),
    };
    file_rescued_deps(&mut validation, std::mem::take(&mut effects.rescued));
    file_misses(&mut validation, req, lazy, entries, &effects.misses);
    Ok(Some(validation))
}

/// Build the member table the validator reads from the solved entries.
fn validate_members<'a>(lazy: &LazyRepo, entries: &'a [GraphEntry]) -> Vec<Member<'a>> {
    // Merge-bound members plus installed-kept solution members: the
    // engine's plan treats a kept install as the selected version, so its
    // dependents' atoms match against it (the pg34-nlib shape: the child
    // is `AlreadyInstalled` while the parent still needs the flip). Only
    // merge-bound members get the REQUIRED_USE check and edge expansion,
    // like the walk (installed outcomes skip both).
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
    members
}

/// Check every merge-bound member's REQUIRED_USE and render the first failure.
fn check_required_use(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    parents: &HashMap<String, Vec<(String, String)>>,
    entries: &[GraphEntry],
    members: &[Member<'_>],
) -> Result<(), String> {
    let top_level = TopLevel {
        atoms: req.atoms.iter().map(String::as_str).collect(),
        sets: &req.argument_sets,
    };
    // (c) REQUIRED_USE first: like `assemble_pass_result`, a violation fails
    // the whole call, so edge misses never report alongside one.
    let mut violations: Vec<((bool, usize), String)> = Vec::new();
    for member in members {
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
    Ok(())
}

/// Collect USE flips, misses and rescued dependencies from the planned edges.
fn scan_dependencies(
    req: &ResolveRequest,
    lazy: &LazyRepo,
    entries: &[GraphEntry],
    members: &[Member<'_>],
) -> EdgeEffects {
    let mut effects = EdgeEffects::default();
    let scan = EdgeScan {
        req,
        lazy,
        entries,
        members,
        member_strings: members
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
            .collect(),
    };
    let member_refs: Vec<&str> = scan.member_strings.iter().map(String::as_str).collect();
    for member in scan.members {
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
            if crate::pprovided_matches(&dep.evaluated, &scan.req.config.package_provided) {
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
                super::best_installed_matching(&scan.req.root, &dep.evaluated, &scan.req.config)
                    .is_some();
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
                if apply_matched_use_dep(
                    &scan,
                    MatchedUseDep {
                        owner: &owner,
                        dep,
                        parsed: &parsed,
                        use_deps,
                    },
                    &mut effects,
                ) {
                    continue;
                }
            }
            record_miss(&mut effects.misses, &owner, &parsed, dep);
        }
    }
    effects
}

/// Record one matched USE-dependency flip or miss; true when it was handled.
fn apply_matched_use_dep(
    scan: &EdgeScan<'_>,
    matched: MatchedUseDep<'_>,
    effects: &mut EdgeEffects,
) -> bool {
    let MatchedUseDep {
        owner,
        dep,
        parsed,
        use_deps,
    } = matched;
    let req = scan.req;
    let lazy = scan.lazy;
    let entries = scan.entries;
    // Installed-only satisfaction with no plan member: the vdb USE
    // already held (`best_installed_matching` above), so the edge
    // is satisfied like the walk's `AlreadyInstalled`.
    let Some(child) = scan.members.iter().find(|candidate| {
        format!("{}/{}", candidate.entry.category, candidate.entry.package)
            == format!("{}/{}", parsed.category, parsed.package)
    }) else {
        return true;
    };
    let mut child_use = child.use_set.clone();
    if let Some(applied) = effects
        .flips
        .get(&format!("{}/{}", child.entry.category, child.entry.package))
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
        return true;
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
        effects.changes.push(AutounmaskChange {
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
        effects
            .flips
            .entry(format!("{}/{}", parsed.category, parsed.package))
            .or_default()
            .extend(flip);
        return true;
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
            owner,
            unevaluated: &dep.atom,
            child_iuse: &iuse_declared,
            child_use: &child_use,
        })
    {
        effects.changes.push(flip.change);
        effects.rescued.push((
            (parsed.category.clone(), parsed.package.clone()),
            owner.clone(),
            dep.atom.clone(),
            flip.suggestion,
        ));
        effects.parent_flips.push(flip.parent_flip);
        return true;
    }
    false
}

/// Append one miss to the deduplicated miss list.
fn record_miss(
    misses: &mut Vec<Miss>,
    owner: &(String, String),
    parsed: &portage_dep::Atom,
    dep: &super::DepEdge,
) {
    match misses
        .iter_mut()
        .find(|miss| miss.category == parsed.category && miss.package == parsed.package)
    {
        Some(miss) => {
            if !miss.owners.contains(owner) {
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

/// File the saved parents and child NVC nodes for rescued dependencies.
fn file_rescued_deps(validation: &mut BridgeAbortValidation, rescued: Vec<RescuedDep>) {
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
}

/// File one report and NVC entry per dependency miss.
fn file_misses(
    validation: &mut BridgeAbortValidation,
    req: &ResolveRequest,
    lazy: &LazyRepo,
    entries: &[GraphEntry],
    misses: &[Miss],
) {
    for miss in misses {
        file_miss(validation, req, lazy, entries, miss);
    }
}

/// File one dependency miss's report and NVC entry.
fn file_miss(
    validation: &mut BridgeAbortValidation,
    req: &ResolveRequest,
    lazy: &LazyRepo,
    entries: &[GraphEntry],
    miss: &Miss,
) {
    if let Some(masked) = masked_candidates_for_atom(lazy.gate(), &miss.display, &req.config) {
        let gate = lazy.gate();
        let pool = gate
            .repo_candidates(&miss.category, &miss.package)
            .unwrap_or_default();
        let notes =
            crate::masked_row_notes(&pool, gate.repos, &masked, Some(&miss.display), &req.config);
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
    validation.nvc_entries.push(miss_entry(miss));
    validation.nvc_dep_atoms.insert(
        (miss.category.clone(), miss.package.clone()),
        miss.display.clone(),
    );
}

/// The NVC graph entry for one dependency miss.
fn miss_entry(miss: &Miss) -> GraphEntry {
    let mut owners = miss.owners.clone();
    owners.sort();
    owners.dedup();
    GraphEntry {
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
    }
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
