//! Running the resolver: the first pass, the locked merges, the complete-graph pass, and the running-root repaint.

use crate::pretend::*;
use portage_profile::Config;
use portage_repo::BuildpkgProactive;
use portage_repo::GraphResult;
use portage_repo::RepoConfig;

/// Colourise one line of a resolver-built abort report the way Portage's
/// `_show_unsatisfied_dep` does: `BAD`/`INFORM` for the all-masked and
/// REQUIRED_USE headers, `green` for the missed atom, `INFORM` for
/// `(dependency required by ...)` nodes. Any other line prints plain.
// Portage: _emerge/depgraph.py, _show_unsatisfied_dep
fn colorize_abort_line(line: &str, color: &Colorizer) -> String {
    // One leading blank is the report's own, not a span edge.
    let (lead, body) = line.strip_prefix('\n').map_or(("", line), |b| ("\n", b));
    let coloured = if let Some(xinfo) = body
        .strip_prefix("!!! All ebuilds that could satisfy ")
        .and_then(|b| b.strip_suffix(" have been masked."))
    {
        Some(format!(
            "!!! {}{}{}",
            color.c("BAD", "All ebuilds that could satisfy "),
            color.c("INFORM", xinfo),
            color.c("BAD", " have been masked.")
        ))
    } else if let Some(xinfo) = body
        .strip_prefix("!!! The ebuild selected to satisfy ")
        .and_then(|b| b.strip_suffix(" has unmet requirements."))
    {
        Some(format!(
            "!!! {}{}{}",
            color.c("BAD", "The ebuild selected to satisfy "),
            color.c("INFORM", xinfo),
            color.c("BAD", " has unmet requirements.")
        ))
    } else if let Some((prefix, xinfo)) = [
        "there are no ebuilds to satisfy ",
        "there are no binary packages to satisfy ",
        "there are no ebuilds built with USE flags to satisfy ",
    ]
    .iter()
    .find_map(|prefix| {
        body.strip_prefix(prefix)
            .and_then(|b| b.strip_suffix('.'))
            .map(|xinfo| (*prefix, xinfo))
    }) {
        Some(format!("{prefix}{}.", color.c("green", xinfo)))
    } else if let Some(rest) = body.strip_prefix("(dependency required by \"")
        && let Some((node, tail)) = rest.split_once("\" [")
    {
        Some(format!(
            "(dependency required by \"{}\" [{tail}",
            color.c("INFORM", node)
        ))
    } else {
        None
    };
    match coloured {
        Some(out) => format!("{lead}{out}"),
        None => line.to_string(),
    }
}

/// Colourise a resolver-built abort report line by line (see
/// [`colorize_abort_line`]); the resolver library itself stays ANSI-free.
pub(crate) fn colorize_abort_report(msg: &str, color: &Colorizer) -> String {
    if !color.enabled {
        return msg.to_string();
    }
    msg.split_inclusive('\n')
        .map(|line| {
            let (body, nl) = line.strip_suffix('\n').map_or((line, ""), |b| (b, "\n"));
            format!("{}{nl}", colorize_abort_line(body, color))
        })
        .collect()
}

/// The values [`run_resolve_phases`] reads from its caller.
pub(crate) struct RunResolvePhasesArgs<'a> {
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) config: &'a Config,
    pub(crate) config_root: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) expanded_atoms: &'a [String],
    pub(crate) set_args: &'a HashSet<String>,
    pub(crate) argument_sets: &'a HashMap<String, String>,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) color: &'a Colorizer,
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: std::rc::Rc<portage_repo::Categories>,
    /// The run's progress counters, when the event sink exists.
    pub(crate) progress: Option<std::sync::Arc<portage_util::ProgressCounters>>,
}

/// The values [`resolve_once`] reads from its caller.
pub(crate) struct ResolveOnceArgs<'a> {
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) config: &'a Config,
    pub(crate) config_root: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) expanded_atoms: &'a [String],
    pub(crate) set_args: &'a HashSet<String>,
    pub(crate) argument_sets: &'a HashMap<String, String>,
    pub(crate) complete: bool,
    pub(crate) locked: &'a [String],
    pub(crate) with_seeds: bool,
    pub(crate) reuse: &'a HashMap<(String, String), portage_repo::PretendOutcome>,
    /// The backtracking masks the search starts from (`ResolveRequest::seed_masks`).
    pub(crate) seed_masks: &'a portage_repo::SettledMasks,
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: std::rc::Rc<portage_repo::Categories>,
    /// Shared by the passes of one run: they walk the same graphs.
    pub(crate) tree_sim_memo: std::rc::Rc<portage_repo::TreeSimMemo>,
    /// The run's progress counters, when the event sink exists: only the walk
    /// whose result is reported carries them.
    pub(crate) progress: Option<std::sync::Arc<portage_util::ProgressCounters>>,
}

/// One resolver run: the request built from the plan and the options.
pub(crate) fn resolve_once(args: ResolveOnceArgs<'_>) -> Result<GraphResult, portage_repo::Error> {
    let ResolveOnceArgs {
        plan,
        opts,
        config,
        config_root,
        root,
        expanded_atoms,
        set_args,
        argument_sets,
        complete,
        locked,
        with_seeds,
        reuse,
        seed_masks,
        categories,
        tree_sim_memo,
        progress,
    } = args;
    let &ResolvePlan {
        ref complete_seed_atoms,
        ref running_seed_atoms,
        selective,
        autounmask_suggest_keywords,
        autounmask_suggest_use,
        autounmask_suggest_license,
        autounmask_suggest_masks,
        usepkg,
        usepkgonly,
        binpkg_respect_use,
        binpkg_respect_user_patches,
        rebuilt_binaries,
        ref root_deps_running_root,
        ref running_config,
        ref distdir,
        getbinpkg,
        rebuild_if_unbuilt,
        rebuild_if_new_rev,
        rebuild_if_new_ver,
        complete_if_new_use,
        complete_if_new_ver,
        dynamic_deps,
        ..
    } = plan;
    let &EmergeOpts {
        newuse,
        changed_use,
        nodeps,
        fetchonly,
        fetch_all_uri,
        onlydeps,
        onlydeps_with_rdeps,
        onlydeps_with_ideps,
        update,
        deep,
        ref excluded,
        with_bdeps,
        changed_deps,
        changed_slot,
        cycle_break_given,
        cycle_break,
        with_test_deps,
        changed_deps_report,
        verbose,
        ref usepkg_exclude,
        ref usepkg_include,
        buildpkg_opt,
        ref buildpkg_exclude,
        rebuilt_binaries_timestamp,
        newrepo,
        buildpkgonly,
        emptytree,
        ignore_built_slot_operator_deps,
        backtrack_max,
        ref reinstall_atoms,
        rebuild_if_new_slot,
        ref rebuild_exclude,
        ref rebuild_ignore,
        implicit_system_deps,
        solver,
        ..
    } = opts;
    let verbose = verbose > 0;
    let cfg: std::borrow::Cow<portage_profile::Config> = if !complete_seed_atoms.is_empty()
        || !running_seed_atoms.is_empty()
        || !locked.is_empty()
    {
        let mut c = config.clone();
        c.running_seed_atoms = running_seed_atoms.to_vec();
        // Blocker classification follows the complete-mode retry even
        // on a non-complete pass, while `complete_seed_atoms` stays
        // gated on `with_seeds`: filling that field here would switch
        // the slot-operator-rebuild scan on for every plain resolve.
        // Portage: depgraph.py, _complete_graph
        c.blocker_retry_seed_atoms = complete_seed_atoms.to_vec();
        if with_seeds {
            c.complete_seed_atoms = complete_seed_atoms.to_vec();
            c.complete_locked_merges = locked.to_vec();
        }
        std::borrow::Cow::Owned(c)
    } else {
        std::borrow::Cow::Borrowed(config)
    };
    // `repos.conf`'s per-repo `usepkg-exclude`/`usepkg-include` join the CLI lists.
    // Portage: _emerge/depgraph.py:384-392
    let (repo_exclude, repo_include) = portage_repo::repo_usepkg_atoms(config_root);
    // `FEATURES=buildpkg-proactive` hands the resolver the inputs of
    // Portage's `binpkg_wanted`.
    let features = config_features_list(config);
    let has_feature = |name: &str| features.iter().any(|t| t == name);
    let buildpkg_proactive = has_feature("buildpkg-proactive").then(|| BuildpkgProactive {
        buildpkg: buildpkg_from_config(buildpkg_opt, config),
        buildsyspkg: has_feature("buildsyspkg"),
        buildpkg_live: has_feature("buildpkg-live"),
        exclude: buildpkg_exclude.to_vec(),
    });
    // New code builds a `ResolveRequest` and calls the runtime-selected
    // `Resolver` directly (see `resolve_pretend_graph`'s doc comment) --
    // this is the one production call site that carries `--solver=`.
    let req = ResolveRequest {
        config_root: config_root.to_path_buf(),
        root: root.to_path_buf(),
        atoms: expanded_atoms.to_vec(),
        config: cfg.into_owned(),
        newuse,
        changed_use,
        nodeps,
        fetchonly,
        fetch_all_uri,
        onlydeps,
        onlydeps_with_rdeps,
        onlydeps_with_ideps,
        update,
        deep,
        excluded: excluded.to_vec(),
        with_bdeps,
        changed_deps,
        changed_slot,
        with_test_deps,
        changed_deps_report,
        verbose,
        selective,
        autounmask_suggest_keywords,
        autounmask_suggest_use,
        autounmask_suggest_license,
        autounmask_suggest_masks,
        usepkg,
        usepkgonly,
        binpkg_respect_use,
        binpkg_respect_user_patches: binpkg_respect_user_patches != Some(false),
        binpkg_respect_user_patches_explicit: binpkg_respect_user_patches.is_some(),
        usepkg_exclude: usepkg_exclude.iter().cloned().chain(repo_exclude).collect(),
        usepkg_include: usepkg_include.iter().cloned().chain(repo_include).collect(),
        buildpkg_proactive,
        rebuilt_binaries,
        rebuilt_binaries_timestamp,
        newrepo,
        buildpkgonly,
        root_deps_running_root: root_deps_running_root.clone(),
        running_config: running_config.clone(),
        distdir: distdir.to_path_buf(),
        empty: emptytree,
        getbinpkg,
        ignore_built_slot_operator_deps,
        backtrack_max,
        reinstall_atoms: reinstall_atoms.to_vec(),
        rebuild_if_new_slot,
        complete_if_new_use,
        complete_if_new_ver,
        rebuild_if_unbuilt,
        rebuild_if_new_rev,
        rebuild_if_new_ver,
        rebuild_exclude: rebuild_exclude.to_vec(),
        rebuild_ignore: rebuild_ignore.to_vec(),
        dynamic_deps,
        implicit_system_deps,
        complete,
        complete_reuse: reuse.clone(),
        seed_masks: seed_masks.clone(),
        set_args: set_args.clone(),
        argument_sets: argument_sets.clone(),
        solver,
        categories: Some(categories),
        tree_sim_memo: Some(tree_sim_memo),
        progress,
        cycle_break,
        cycle_break_explicit: cycle_break_given,
    };
    let _span = portage_util::profile::span(format!("resolve_once complete={complete}"));
    active_resolver_for(solver).resolve(&req)
}

/// Says that `--solver=pubgrub` does not answer a `--rebuild-if-*` run.
fn note_solver_without_rebuild_if(opts: &EmergeOpts<'_>) {
    let rebuild_if = [
        opts.rebuild_if_unbuilt,
        opts.rebuild_if_new_rev,
        opts.rebuild_if_new_ver,
    ];
    if opts.solver == portage_repo::SolverKind::PubGrub && rebuild_if.contains(&Some(true)) {
        eprintln!("emerge: --rebuild-if-* needs the default solver, --solver=pubgrub is not used");
    }
}

/// Running the resolver: the first pass, the locked merges, the complete-graph pass, and the running-root repaint.
pub(crate) fn run_resolve_phases(args: RunResolvePhasesArgs<'_>) -> Result<GraphResult, ExitCode> {
    let RunResolvePhasesArgs {
        plan,
        opts,
        config,
        config_root,
        root,
        expanded_atoms,
        set_args,
        argument_sets,
        repos,
        color,
        categories,
        progress,
    } = args;
    if let Some(progress) = &progress {
        progress.set_phase(portage_util::Phase::Resolve);
    }
    note_solver_without_rebuild_if(opts);
    let tree_sim_memo = std::rc::Rc::<portage_repo::TreeSimMemo>::default();
    let ctx = ResolvePhasesCtx {
        plan,
        opts,
        config,
        config_root,
        root,
        expanded_atoms,
        set_args,
        argument_sets,
        repos,
        color,
        categories,
        progress,
        tree_sim_memo,
    };
    let outcome = run_resolve_passes(&ctx)?;
    let mut result = outcome.result;
    carry_phase1_missed(&mut result, outcome.phase1_missed, outcome.phase1_restarts);
    // Repaint running-rooted rows from the running root's own profile,
    // merge entries and abort-partial rows alike. Runs only on a genuine
    // cross-root run with a loaded running profile; single-root runs keep
    // the resolve-time target paint.
    if let (Some(running), Some(running_cfg)) = (
        ctx.plan.root_deps_running_root.as_deref(),
        ctx.plan.running_config.as_ref(),
    ) {
        // Display-time gate over the run-shared allow-list.
        let gate = portage_repo::CategoryGate::new(ctx.repos, &ctx.categories, ctx.config_root);
        portage_repo::repaint_running_root_entry_displays(
            gate,
            &mut result.entries,
            running,
            running_cfg,
        );
        if let portage_repo::ResolveOutcome::Aborted { partial, .. } = &mut result.outcome {
            portage_repo::repaint_running_root_entry_displays(gate, partial, running, running_cfg);
        }
    }
    // The text line prints this result's numbers, not the last walk's: a
    // complete pass or a `--rebuild-if-*` carry can move either. The merge
    // order is settled, so the run is in its order phase from here on.
    if let Some(progress) = &ctx.progress {
        progress.set_restarts(result.backtrack_restarts);
        progress.set_max_restarts(u64::from(result.backtrack_max));
        progress.set_phase(portage_util::Phase::Order);
    }
    Ok(result)
}

/// Fixed inputs and shared memo of the resolver passes of one run.
struct ResolvePhasesCtx<'a> {
    plan: &'a ResolvePlan,
    opts: &'a EmergeOpts<'a>,
    config: &'a Config,
    config_root: &'a Path,
    root: &'a Path,
    expanded_atoms: &'a [String],
    set_args: &'a HashSet<String>,
    argument_sets: &'a HashMap<String, String>,
    repos: &'a [RepoConfig],
    color: &'a Colorizer,
    categories: std::rc::Rc<portage_repo::Categories>,
    progress: Option<std::sync::Arc<portage_util::ProgressCounters>>,
    tree_sim_memo: std::rc::Rc<portage_repo::TreeSimMemo>,
}

/// One pass's ask to [`resolve_once`].
struct ResolvePassArgs<'a> {
    complete: bool,
    locked: &'a [String],
    with_seeds: bool,
    reuse: &'a HashMap<(String, String), portage_repo::PretendOutcome>,
    seed_masks: &'a portage_repo::SettledMasks,
}

/// Runs one resolver pass with the run's shared settings.
fn run_phase(
    ctx: &ResolvePhasesCtx<'_>,
    pass: ResolvePassArgs<'_>,
) -> Result<GraphResult, portage_repo::Error> {
    resolve_once(ResolveOnceArgs {
        plan: ctx.plan,
        opts: ctx.opts,
        config: ctx.config,
        config_root: ctx.config_root,
        root: ctx.root,
        expanded_atoms: ctx.expanded_atoms,
        set_args: ctx.set_args,
        argument_sets: ctx.argument_sets,
        complete: pass.complete,
        locked: pass.locked,
        with_seeds: pass.with_seeds,
        reuse: pass.reuse,
        seed_masks: pass.seed_masks,
        categories: std::rc::Rc::clone(&ctx.categories),
        tree_sim_memo: std::rc::Rc::clone(&ctx.tree_sim_memo),
        progress: ctx.progress.clone(),
    })
}

/// Prints a resolver error the way Portage does and returns the exit code.
fn handle_resolve_result(
    ctx: &ResolvePhasesCtx<'_>,
    r: Result<portage_repo::GraphResult, crate::error::Error>,
) -> Result<GraphResult, ExitCode> {
    match r {
        Ok(result) => Ok(result),
        Err(e) => {
            let msg = e.to_string();
            // A run that aborts on a top-level all-masked
            // target prints the resolution notice first (stdout), exactly
            // what `show_resolution_header` prints on the other abort arms.
            // Portage: _emerge/depgraph.py, _start_resolution_display
            if top_level_abort_notice_shown(&msg) {
                show_resolution_header_with_counts(ShowResolutionHeaderWithCountsArgs {
                    opts: ctx.opts,
                    backtrack_restarts: 0,
                    backtrack_max: ctx.opts.backtrack_max,
                    pretend_abort: ctx.opts.pretend,
                    pretend_changes: false,
                    color: ctx.color,
                });
            }
            // A REQUIRED_USE unmet-requirements abort prints the resolution
            // preamble first (stdout), like every other `--pretend` run that
            // reaches resolution: Portage emits it at action start
            // (`_start_resolution_display`), ahead of the rows.
            if is_required_use_report(&msg) {
                print!(
                    "{}",
                    abort_preamble(
                        ctx.opts.quiet,
                        ctx.opts.debug,
                        0,
                        ctx.opts.backtrack_max,
                        ctx.color
                    )
                );
            }
            // Portage never prefixes a `!!!`-headed report with `emerge: `;
            // it is emitted verbatim. The resolver library builds these
            // strings plain; Portage's `_show_unsatisfied_dep` spans are
            // coloured here, at the print site.
            // Portage: _emerge/depgraph.py, _show_unsatisfied_dep
            let msg = colorize_abort_report(&msg, ctx.color);
            if msg.trim_start().starts_with("!!!") {
                eprint!("{msg}");
            } else {
                if is_plain_miss_report(&msg) {
                    eprintln!();
                }
                eprint!("emerge: {msg}");
            }
            let pkgdir = std::path::PathBuf::from(&ctx.config.pkgdir);
            let dbs = SimilarNameDbs {
                ebuild: !ctx.plan.usepkgonly,
                // `--usepkgonly` and `--getbinpkg` each imply `--usepkg`.
                // Portage: actions.py, run_action
                pkgdir: (ctx.plan.usepkg || ctx.plan.usepkgonly || ctx.plan.getbinpkg)
                    .then_some(pkgdir.as_path()),
                binrepos: if ctx.plan.getbinpkg {
                    &ctx.config.binrepos
                } else {
                    &[]
                },
            };
            if let Some(extra) = misspell_suggestion_block(
                &msg,
                portage_repo::CategoryGate::new(ctx.repos, &ctx.categories, ctx.config_root),
                ctx.root,
                ctx.opts.misspell_suggestions,
                dbs,
            ) {
                eprint!("{extra}");
            }
            eprintln!();
            Err(ExitCode::from(1))
        }
    }
}

type Phase1Missed = (
    Vec<portage_repo::SkippedUpdate>,
    Vec<portage_repo::SkippedMissingDep>,
    Vec<portage_repo::SkippedMissingDepFull>,
    Vec<portage_repo::HeldBackNoRoute>,
);

/// What the two-phase resolve produced before the final repaint.
struct ResolvePassesOutcome {
    result: GraphResult,
    phase1_missed: Option<Phase1Missed>,
    phase1_restarts: u64,
}

/// Phase 1 and the optional complete or seeded second walk.
fn run_resolve_passes(ctx: &ResolvePhasesCtx<'_>) -> Result<ResolvePassesOutcome, ExitCode> {
    let root = ctx.root;
    let config = ctx.config;
    let config_root = ctx.config_root;
    let repos = ctx.repos;
    let color = ctx.color;
    let pretend = ctx.opts.pretend;
    let nodeps = ctx.opts.nodeps;
    let deep = ctx.opts.deep;
    std::thread::scope(|scope| -> Result<ResolvePassesOutcome, ExitCode> {
        // Phase 1 is always non-complete: the authoritative merge list.
        // Portage's `_complete_graph` runs after the normal graph is built
        // and only extends it, never adding a new merge.
        // Portage: depgraph.py, _complete_graph
        // With `--deep` the run walks the whole graph a second time, with the
        // seeds fed in, when phase 1 shows a complete graph is wanted. That walk
        // reads nothing phase 1 produces, so it starts now on another core and
        // is used (or dropped) once phase 1 has decided. Same function, same
        // inputs, so the result is the one the later call would have given.
        let speculate = !nodeps
            && !ctx.plan.complete_graph
            && deep != portage_repo::Deep::NotRequested
            && !portage_repo::resolver_debug()
            && !std::env::vars().any(|(k, _)| {
                k.starts_with("PORTUALE_") && (k.contains("TRACE") || k.contains("DEBUG"))
            });
        let spec = speculate.then(|| {
            let plan = ctx.plan;
            let opts = ctx.opts;
            let expanded_atoms = ctx.expanded_atoms;
            let set_args = ctx.set_args;
            let argument_sets = ctx.argument_sets;
            scope.spawn(move || {
                let categories =
                    std::rc::Rc::new(portage_repo::Categories::load_quiet(repos, config_root));
                resolve_once(ResolveOnceArgs {
                    plan,
                    opts,
                    config,
                    config_root,
                    root,
                    expanded_atoms,
                    set_args,
                    argument_sets,
                    complete: false,
                    locked: &[],
                    with_seeds: true,
                    reuse: &HashMap::new(),
                    seed_masks: &portage_repo::SettledMasks::default(),
                    categories,
                    tree_sim_memo: std::rc::Rc::default(),
                    // A throwaway duplicate of phase 1's walk running beside
                    // it: counting it would double `nodes`/`deps` and reset
                    // the shared `restarts` mid-run.
                    progress: None,
                })
            })
        });
        let empty_reuse: HashMap<(String, String), portage_repo::PretendOutcome> = HashMap::new();
        let no_masks = portage_repo::SettledMasks::default();
        let result = match handle_resolve_result(
            ctx,
            run_phase(
                ctx,
                ResolvePassArgs {
                    complete: false,
                    locked: &[],
                    with_seeds: false,
                    reuse: &empty_reuse,
                    seed_masks: &no_masks,
                },
            )
            .map_err(crate::error::Error::from),
        ) {
            Ok(result) => result,
            Err(code) => {
                pretend_end_news_notice(pretend, repos, root, config, color);
                return Err(code);
            }
        };
        // The `cp`s phase 1 would actually merge. The complete pass may not
        // merge anything outside this set.
        let locked_merges = phase1_locked_merges(&result);
        let complete_reuse = phase2_complete_reuse(&result);
        // A `--rebuild-if-*` restart consumes a backtrack try, so phase 1's
        // count carries into the second walk -- but only then: an unseeded
        // first walk can misfire a probe the seeded re-walk avoids (r25).
        // Portage: depgraph.py, _complete_graph
        let phase1_restarts = result.backtrack_restarts;
        // The complete walk starts from the masks phase 1 settled under: Portage
        // runs `_complete_graph` inside that same depgraph, so a version phase 1
        // backtracked away (a top-level pick included) stays masked there.
        // Portage: depgraph.py, _resolve_conflicts
        let phase1_masks = result.settled_masks.clone();
        let phase1_rebuild_if = !result.rebuild_if_reinstalls.is_empty();
        // Phase 2 (`_complete_graph`): run when `--complete-graph` is explicit
        // or auto-enabled (first graph changes an installed package while a
        // `--complete-graph-if-new-*` / `--rebuild-if-new-slot` switch is on).
        // Skipped entirely under `--nodeps`. It never changes the visible
        // merge list (the locked set gates it); it only widens `--json` /
        // `--changed-deps-report` / slot-op accounting.
        // Portage: depgraph.py, _complete_graph
        let auto_enable = !nodeps && {
            // The allow-list for the complete-graph decision: entries are
            // merge-bound (listed), so this gate never fires its `!!!`.
            let gate = portage_repo::CategoryGate::new(repos, &ctx.categories, config_root);
            portage_repo::complete_graph_auto_enable(portage_repo::CompleteGraphAutoEnableArgs {
                entries: &result.entries,
                if_new_use: ctx.plan.complete_if_new_use,
                if_new_ver: ctx.plan.complete_if_new_ver,
                if_new_slot: ctx.opts.rebuild_if_new_slot,
                root,
                config,
                gate,
            })
        };
        // A slot conflict while backtracking puts Portage in complete mode too.
        // That run's missed updates and backtracks stay the first walk's: the
        // second walk reuses its picks and never meets the conflict again.
        // Portage: depgraph.py, _resolve_conflicts
        let conflict_only = !ctx.plan.complete_graph
            && !auto_enable
            && !nodeps
            && result.slot_conflict_backtracking;
        let auto_enable = auto_enable || conflict_only;
        let phase1_missed = conflict_only.then(|| {
            (
                result.skipped_updates.clone(),
                result.skipped_missing_deps.clone(),
                result.skipped_missing_dep_full.clone(),
                result.held_back_no_route.clone(),
            )
        });
        let want_complete =
            ctx.plan.complete_graph || (deep == portage_repo::Deep::NotRequested && auto_enable);
        // A first walk that already aborted (a masked or flip-only dependency) keeps its
        // report: Portage reaches `_complete_graph` only after `_create_graph()` succeeded.
        // Portage: depgraph.py, _resolve (select_files)
        let phase1_aborted = matches!(result.outcome, portage_repo::ResolveOutcome::Aborted { .. });
        // The `--debug` trace narrates the first walk only for a conflict-only
        // second walk: it changes no row the trace shows.
        let trace_on = portage_repo::resolver_debug();
        if conflict_only {
            portage_repo::set_resolver_debug(false);
        }
        let result = if phase1_aborted {
            result
        } else if want_complete {
            match handle_resolve_result(
                ctx,
                run_phase(
                    ctx,
                    ResolvePassArgs {
                        complete: true,
                        locked: &locked_merges,
                        with_seeds: true,
                        reuse: &complete_reuse,
                        seed_masks: &phase1_masks,
                    },
                )
                .map_err(crate::error::Error::from),
            ) {
                Ok(mut result) => {
                    if phase1_rebuild_if {
                        result.backtrack_restarts = result.backtrack_restarts.max(phase1_restarts);
                    }
                    result
                }
                Err(code) => {
                    pretend_end_news_notice(pretend, repos, root, config, color);
                    return Err(code);
                }
            }
        } else if auto_enable {
            // `--deep` in force (the only way to reach here with `auto_enable`
            // true): re-run the phase-1 walk with the seeds fed in. A
            // deterministic input means an identical walk; the only delta is
            // the slot-operator-rebuild scan now seeing `slot_op_reachable`.
            // Portage: depgraph.py, _complete_graph
            let rerun = match spec {
                Some(handle) => handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
                None => run_phase(
                    ctx,
                    ResolvePassArgs {
                        complete: false,
                        locked: &[],
                        with_seeds: true,
                        reuse: &empty_reuse,
                        seed_masks: &no_masks,
                    },
                ),
            };
            match handle_resolve_result(ctx, rerun.map_err(crate::error::Error::from)) {
                // The seeded walk is dropped when every update it withholds
                // beyond the first walk's is held by an installed consumer's
                // build-time dependency alone: the first walk never
                // meets such a pin, and a rebuild does not need it. It stays when
                // the first walk breaks an installed package.
                Ok(again)
                    if withholds_only_for_build_time_pins(root, &result, &again)
                        && !result.breaks_installed =>
                {
                    result
                }
                Ok(mut result) => {
                    if phase1_rebuild_if {
                        result.backtrack_restarts = result.backtrack_restarts.max(phase1_restarts);
                    }
                    result
                }
                Err(code) => {
                    pretend_end_news_notice(pretend, repos, root, config, color);
                    return Err(code);
                }
            }
        } else {
            result
        };
        portage_repo::set_resolver_debug(trace_on);
        Ok(ResolvePassesOutcome {
            result,
            phase1_missed,
            phase1_restarts,
        })
    })
}

/// The `cp`s phase 1 would actually merge; the complete pass is locked to them.
fn phase1_locked_merges(result: &GraphResult) -> Vec<String> {
    result
        .entries
        .iter()
        .filter(|e| {
            matches!(
                e.outcome,
                portage_repo::PretendOutcome::New { .. }
                    | portage_repo::PretendOutcome::Upgrade { .. }
                    | portage_repo::PretendOutcome::Downgrade { .. }
                    | portage_repo::PretendOutcome::Reinstall { .. }
            )
        })
        .map(|e| format!("{}/{}", e.category, e.package))
        .collect()
}

/// Phase 1's picks for the complete walk, excluding multi-slot cps.
fn phase2_complete_reuse(
    result: &GraphResult,
) -> HashMap<(String, String), portage_repo::PretendOutcome> {
    // Phase 1's `New`/`Upgrade`/`Downgrade` picks for the complete walk:
    // complete mode never wants an update, so without this a non-top-level
    // merge demotes to kept; Portage keeps the graph node
    // (`_select_pkg_from_graph`). `Reinstall`s stay out, all of them: the
    // complete walk re-derives a reinstall through its own machinery --
    // the slot-operator scan + eliminate, the `--rebuild-if-*` restart
    // step, the `--reinstall-atoms`/USE/argument flips -- which is also
    // what records (or withholds) its red `r` and what latches a refused
    // display pair. Reusing a reinstall record would freeze a flag the
    // re-derivation drops -- e.g. a top-level consumer Portage rebuilds
    // as a plain argument `R`, never `rR` (oracle `soc` cell, host Portage
    // 3.0.82.2: no pair, no block).
    // Portage: depgraph.py, _complete_graph
    let complete_reuse: HashMap<(String, String), portage_repo::PretendOutcome> = result
        .entries
        .iter()
        .filter(|e| {
            matches!(
                e.outcome,
                portage_repo::PretendOutcome::New { .. }
                    | portage_repo::PretendOutcome::Upgrade { .. }
                    | portage_repo::PretendOutcome::Downgrade { .. }
            )
        })
        .map(|e| ((e.category.clone(), e.package.clone()), e.outcome.clone()))
        .collect();
    // A cp with picks in more than one slot is keyed once but settles per
    // slot: reusing one slot's pick would drop the other (firefox's
    // rust-bin:1.96.1 next to :1.94.1), so those re-resolve as before.
    let multi_slot: std::collections::HashSet<(String, String)> = {
        let mut seen = std::collections::HashSet::new();
        result
            .entries
            .iter()
            .map(|e| (e.category.clone(), e.package.clone()))
            .filter(|k| !seen.insert(k.clone()))
            .collect()
    };
    let mut complete_reuse = complete_reuse;
    complete_reuse.retain(|k, _| !multi_slot.contains(k));
    complete_reuse
}

/// Carries phase 1's backtrack count and missed-update reports into the result.
fn carry_phase1_missed(
    result: &mut GraphResult,
    phase1_missed: Option<Phase1Missed>,
    phase1_restarts: u64,
) {
    if let Some((updates, missing, missing_full, held)) = phase1_missed {
        result.backtrack_restarts = result.backtrack_restarts.max(phase1_restarts);
        if result.skipped_updates.is_empty() {
            result.skipped_updates = updates;
        }
        if result.skipped_missing_deps.is_empty() {
            result.skipped_missing_deps = missing;
        }
        if result.skipped_missing_dep_full.is_empty() {
            result.skipped_missing_dep_full = missing_full;
        }
        if result.held_back_no_route.is_empty() {
            result.held_back_no_route = held;
        }
    }
}

/// Whether `again` withholds updates `first` did not, and every one of them
/// is held by an installed consumer that names the binding only in
/// `DEPEND`/`BDEPEND`.
fn withholds_only_for_build_time_pins(
    root: &Path,
    first: &portage_repo::GraphResult,
    again: &portage_repo::GraphResult,
) -> bool {
    let key =
        |r: &portage_repo::SkippedUpdate| (r.category.clone(), r.package.clone(), r.slot.clone());
    let known: std::collections::HashSet<_> = first.skipped_updates.iter().map(key).collect();
    let fresh: Vec<_> = again
        .skipped_updates
        .iter()
        .filter(|r| !known.contains(&key(r)))
        .collect();
    !fresh.is_empty()
        && fresh.iter().all(|row| {
            let cpv = row.consumer_cpv.split(':').next().unwrap_or_default();
            row.consumer_installed
                && portage_repo::installed_binding_is_build_time_only(root, cpv, &row.atom)
        })
}
