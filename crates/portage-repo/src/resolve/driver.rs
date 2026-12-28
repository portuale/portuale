//! The backtracking loop: one pass per node, settle or feed back.

use crate::resolve::explore_score::Explore;
use crate::*;
use portage_profile::Config;
use portage_util::Phase;

pub(crate) fn backtracking_resolve(req: &ResolveRequest) -> Result<GraphResult, Error> {
    let result = backtracking_resolve_inner(req)?;
    // The counters mirror the result this call returns, which is what the
    // caller prints (`backtrack: N/M`): a recursion (older/alternative owner)
    // stores again, and the outermost call wins.
    if let Some(progress) = &req.progress {
        progress.set_restarts(result.backtrack_restarts);
        progress.set_max_restarts(u64::from(result.backtrack_max));
    }
    Ok(result)
}

fn backtracking_resolve_inner(req: &ResolveRequest) -> Result<GraphResult, Error> {
    let result = resolve_once(req)?;
    // A blocker that a kept installed package forbids: its owner's next older
    // version may not block, and then the plan needs no refusal.
    if let Some(older) = older_owner_request(req, &result)
        && let Ok(plan) = backtracking_resolve(&older)
        && older_owner_plan_ok(&plan, &result, req)
    {
        return Ok(plan);
    }
    // A plan that unmerges consumers because of a blocker owner: an arm that
    // unmerges nothing is the smaller plan.
    if let Some(alt) = alternative_owner_request(req, &result)
        && let Ok(plan) = backtracking_resolve(&alt)
        && alternative_owner_plan_ok(&plan, &result, req)
    {
        return Ok(plan);
    }
    Ok(result)
}

fn resolve_once(req: &ResolveRequest) -> Result<GraphResult, Error> {
    // A resolve never writes the VDB: validate VDB memos once, not per read.
    let _vdb_frozen = portage_vdb::freeze();
    // Building the context loads the installed reachability index, the repo
    // list and the category allow-list: that is the index phase.
    if let Some(progress) = &req.progress {
        progress.set_phase(Phase::Index);
    }
    let ctx = ResolveCtx::new(req)?;
    if let Some(progress) = &req.progress {
        progress.set_phase(Phase::Resolve);
    }
    let mut result = resolve_and_co_upgrade(&ctx, req)?;
    if let Some(held) = resolve_with_held_pins(&ctx, req, &result)? {
        return Ok(held);
    }
    result.breaks_installed = breaks_installed(&ctx, &result);
    settle_plan(&ctx, req, result)
}

/// The plan of the other solver when it holds, else the default search's own
/// answer: that one follows, holds or refuses.
pub(crate) fn sound_or_default(
    req: &ResolveRequest,
    mut result: GraphResult,
) -> Result<GraphResult, Error> {
    if result_failed(&result) {
        return Ok(result);
    }
    let ctx = ResolveCtx::new(req)?;
    if breaks_installed(&ctx, &result) || unsound_plan(&ctx, &result).is_some() {
        return backtracking_resolve(req);
    }
    note_orphaned(&ctx, &mut result);
    Ok(result)
}

/// The refusal for a plan that leaves a package without what it needs. A plan
/// that waits for the user to change flags is not judged.
fn unsound_plan(ctx: &ResolveCtx<'_>, result: &GraphResult) -> Option<String> {
    if has_autounmask_changes(result) {
        return None;
    }
    unmet_merge(ctx, result).or_else(|| running_refusal(ctx, result))
}

/// The last touches on a chosen plan: its notes, and the packages it unmerges.
fn settle_plan(
    ctx: &ResolveCtx<'_>,
    req: &ResolveRequest,
    mut result: GraphResult,
) -> Result<GraphResult, Error> {
    if shallow_update(req) {
        drop_menu_rows(ctx.root, &mut result.skipped_updates);
    }
    if !result_failed(&result) {
        note_orphaned(ctx, &mut result);
        if let Some(message) = unsound_plan(ctx, &result) {
            return Err(Error::Detail(message));
        }
    }
    settle_removal_orphans(ctx, result)
}

/// How often one more package is kept working before the search gives up.
const PIN_HOLD_WALKS: usize = 8;

/// Walks again when `result` breaks an installed package: first with those that
/// have a version for it following the new provider, then with every such
/// provider kept where it is. `None` when `result` breaks none.
///
/// # Errors
/// When no plan was found that keeps them all working.
fn resolve_with_held_pins(
    ctx: &ResolveCtx<'_>,
    req: &ResolveRequest,
    result: &GraphResult,
) -> Result<Option<GraphResult>, Error> {
    let refused = result_failed(result);
    for follow in [true, false] {
        let Some(mut hold) = PinHold::new(ctx, req, result, follow) else {
            return Ok(None);
        };
        for _ in 0..PIN_HOLD_WALKS {
            let request = hold.request.clone();
            let Ok(ctx_held) = ResolveCtx::new(&request) else {
                break;
            };
            let Ok(held) = resolve_and_co_upgrade(&ctx_held, &request) else {
                break;
            };
            let clean = hold_is_clean(result, &held, &hold.providers);
            // A plan that waits for the user to change flags, or that builds a
            // package without what it needs, is not a way out.
            if follow && (has_autounmask_changes(&held) || unmet_merge(&ctx_held, &held).is_some())
            {
                break;
            }
            if result_failed(&held) {
                if clean && !refused && hold.followers.is_empty() {
                    return finish_held_plan(&ctx_held, req, result, held, hold).map(Some);
                }
                break;
            }
            // What was done for one package may break the next one.
            if hold.extend(&ctx_held, &held, follow) {
                continue;
            }
            // A follower must not cost another update; a hold may, as the last way out.
            if clean || !follow {
                return finish_held_plan(&ctx_held, req, result, held, hold).map(Some);
            }
            break;
        }
    }
    match no_sound_plan(ctx, result) {
        Some(message) if !refused => Err(Error::Detail(message)),
        // What refuses the first plan is said already.
        _ => Ok(None),
    }
}

/// The plan of a held walk, or the refusal it stands for.
fn finish_held_plan(
    ctx: &ResolveCtx<'_>,
    req: &ResolveRequest,
    first: &GraphResult,
    mut held: GraphResult,
    hold: PinHold,
) -> Result<GraphResult, Error> {
    if let Some(message) = hold_refusal(req, first, &held, &hold) {
        return Err(Error::Detail(message));
    }
    name_followed_providers(&mut held.entries, &hold.followers);
    held.pin_holds = hold.pins;
    settle_plan(ctx, req, held)
}

/// The end of a plan must be consistent: an installed package that a blocker
/// removal leaves without a runtime dependency is either one a `--depclean`
/// would remove anyway (the plan unmerges it too, before the package it needed)
/// or one it keeps (the plan is refused).
fn settle_removal_orphans(
    ctx: &ResolveCtx<'_>,
    mut result: GraphResult,
) -> Result<GraphResult, Error> {
    let mut seeds = ctx.config.complete_seed_atoms.clone();
    seeds.extend(ctx.config.blocker_retry_seed_atoms.iter().cloned());
    seeds.sort();
    seeds.dedup();
    // Without a world nobody is protected, as in `co_upgrade_request`.
    if seeds.is_empty() {
        return Ok(result);
    }
    let orphans = removal_orphans(RemovalOrphansArgs {
        root: ctx.root,
        config: ctx.config,
        repos: &ctx.repos,
        dynamic_deps: ctx.dynamic_deps,
        ignore_built_slot_operator_deps: ctx.ignore_built_slot_operator_deps,
        seeds: &seeds,
        entries: &result.entries,
    });
    if let Some(message) = orphans_refusal(&result.entries, &orphans) {
        return Err(Error::Detail(message));
    }
    insert_orphan_removals(ctx.root, &mut result.entries, &orphans.removable);
    result.removal_owners = removal_owners(&result.entries, &orphans);
    result.blocked_orphans = blocked_orphans(
        ctx.root,
        ctx.config,
        &ctx.repos,
        ctx.dynamic_deps,
        ctx.ignore_built_slot_operator_deps,
        &seeds,
        &result.entries,
        &result.orphan_blockers,
    );
    Ok(result)
}

/// A plain `--update`, without `--deep`: the installed consumers are not walked,
/// so their `||` menus are read from the vdb and not from the walk's pick.
fn shallow_update(req: &ResolveRequest) -> bool {
    req.update && req.deep == Deep::NotRequested
}

/// One walk, then the co-upgrade walk when installed holders can follow.
fn resolve_and_co_upgrade(
    ctx: &ResolveCtx<'_>,
    req: &ResolveRequest,
) -> Result<GraphResult, Error> {
    let mut result = backtrack_search(ctx, req)?;
    result.slot_conflict_backtracking = ctx.slot_conflict_seen.get();
    // Installed holders that can follow a withheld upgrade join it: one
    // more walk with them as roots, kept only when it withholds less.
    let (request, mut no_route) = co_upgrade_request(ctx, req, &result);
    if let Some((extra, followers)) = request
        && let Ok(ctx_again) = ResolveCtx::new(&extra)
        && let Ok(mut again) = backtrack_search(&ctx_again, &extra)
        && again.skipped_updates.len() < result.skipped_updates.len()
        && again.slot_conflicts.len() <= result.slot_conflicts.len()
    {
        again.slot_conflict_backtracking = ctx_again.slot_conflict_seen.get();
        // A holder is a root of the second walk only; name the upgrade it follows
        // as its parent so the plan says why it is there.
        name_followed_providers(&mut again.entries, &followers);
        result = again;
    }
    // Name the holders that cannot follow, unless the skipped-update block
    // already names them.
    no_route.retain(|n| {
        !result
            .skipped_updates
            .iter()
            .any(|r| (&r.category, &r.package, &r.slot) == (&n.category, &n.package, &n.slot))
    });
    result.held_back_no_route = no_route;
    Ok(mend_running_root(ctx, req, result, resolve_once))
}

/// Names the upgrade each follower follows as its parent.
fn name_followed_providers(entries: &mut [GraphEntry], followers: &[Followers]) {
    for entry in entries {
        for (holder, provider) in followers {
            if (&entry.category, &entry.package) == (&holder.0, &holder.1)
                && !entry.required_by.contains(provider)
            {
                entry.required_by.push(provider.clone());
                entry.required_by.sort();
            }
        }
    }
}

fn backtrack_search(ctx: &ResolveCtx<'_>, req: &ResolveRequest) -> Result<GraphResult, Error> {
    let mut explore = Explore::from_env().filter(|_| ctx.backtrack_max > 0);
    let mut restart_causes = RestartCauseCounter::default();
    let result = backtrack_search_inner(ctx, req, &mut explore, &mut restart_causes);
    // Exploring only measures: the first settle is what the caller gets.
    let mut result = match explore {
        Some(x) => {
            x.report();
            match x.first {
                Some(first) => Ok(first),
                None => result,
            }
        }
        None => result,
    };
    if let Ok(result) = &mut result {
        restart_causes.apply(result);
    }
    result
}

/// Counts what caused each restart in one backtracking search.
#[derive(Default)]
struct RestartCauseCounter {
    entries: Vec<BacktrackRestartCause>,
}

impl RestartCauseCounter {
    fn record(&mut self, root: String, category: String, package: String, description: String) {
        if let Some(entry) = self.entries.iter_mut().find(|e| {
            e.root == root
                && e.category == category
                && e.package == package
                && e.description == description
        }) {
            entry.count += 1;
        } else {
            self.entries.push(BacktrackRestartCause {
                root,
                category,
                package,
                description,
                count: 1,
            });
        }
    }

    /// Portage only keeps the counts when the search failed and no config
    /// change alone would solve it.
    // Portage: depgraph.py, _backtrack_depgraph; _show_backtrack_restart_causes
    fn apply(&self, result: &mut GraphResult) {
        if self.entries.is_empty() || !result_failed(result) || has_autounmask_changes(result) {
            return;
        }
        result.backtrack_restart_causes = Some(BacktrackRestartCauses {
            backtracked: result.backtrack_restarts,
            causes: self.entries.clone(),
        });
    }
}

/// Whether the settled result is a failed resolve (Portage's false `success`).
pub(crate) fn result_failed(result: &GraphResult) -> bool {
    matches!(result.outcome, ResolveOutcome::Aborted { .. })
        || !result.slot_conflicts.is_empty()
        || !result.orphan_blockers.is_empty()
        || result.prune_unresolved
        || result.buildpkgonly_deps_unsatisfied
        || result
            .entries
            .iter()
            .any(|e| e.blockers.iter().any(|b| b.unsolvable))
}

/// Whether the result carries a config-change suggestion, which stops
/// Portage's loop before `need_restart` and suppresses the cause display.
pub(crate) fn has_autounmask_changes(result: &GraphResult) -> bool {
    !result.autounmask_keyword_changes.is_empty()
        || !result.autounmask_use_changes.is_empty()
        || !result.autounmask_license_changes.is_empty()
        || !result.autounmask_mask_changes.is_empty()
        || !result.slot_conflict_solutions.changes.is_empty()
}

fn cause_root(pass: &PassResult, ctx: &ResolveCtx<'_>, category: &str, package: &str) -> String {
    let running = pass
        .entries
        .iter()
        .find(|e| e.category == category && e.package == package)
        .is_some_and(|e| e.targets_running_root);
    let root = if running {
        ctx.cross_root().unwrap_or(ctx.root)
    } else {
        ctx.root
    };
    root.display().to_string()
}

/// The `(root, cp, description)` of the conflict that caused one feedback,
/// matching Portage's `_backtrack_restart_causes`.
// Portage: depgraph.py, _backtrack_restart_causes
fn restart_cause(
    kind: &BacktrackFeedback,
    pass: &PassResult,
    ctx: &ResolveCtx<'_>,
) -> Option<(String, String, String, String)> {
    // The tuple is `(root, category, package, description)`.
    match kind {
        BacktrackFeedback::SlotConflict { choices, .. } => {
            let target = &choices.first()?.target;
            let conflict = pass.slot_conflicts.first()?;
            let root = cause_root(pass, ctx, &target.0, &target.1);
            Some((
                root,
                target.0.clone(),
                target.1.clone(),
                format!(
                    "slot conflict for {}/{}:{}",
                    target.0, target.1, conflict.slot
                ),
            ))
        }
        BacktrackFeedback::MissingDep { owner, entry, .. } => {
            let MaskReason::MissingDependency { atom, .. } = &entry.reason else {
                return None;
            };
            let (category, package) = match parse_dep_atom(atom, "restart_cause") {
                Some(parsed) => (parsed.category, parsed.package),
                None => (atom.clone(), String::new()),
            };
            let raw = entry.neg.strip_prefix("!=").unwrap_or(&entry.neg);
            let raw = raw.split('[').next().unwrap_or(raw);
            let parent_cpv = split_cpv(raw)
                .map(|(c, p, v)| format!("{c}/{p}-{v}"))
                .unwrap_or_else(|| format!("{}/{}", owner.0, owner.1));
            let root = cause_root(pass, ctx, &owner.0, &owner.1);
            Some((
                root,
                category,
                package,
                format!("{atom} required by {parent_cpv} is unsatisfied"),
            ))
        }
        BacktrackFeedback::Config { .. }
        | BacktrackFeedback::RevDep { .. }
        | BacktrackFeedback::Circular { .. } => None,
    }
}

/// How one loop arm continues the search.
enum SearchFlow {
    Continue,
    Break,
    Return(Box<GraphResult>),
}

/// How a failed walk leaves the pass loop.
enum FailedWalkFlow {
    Continue,
    Break,
    Return(Error),
}

fn backtrack_search_inner(
    ctx: &ResolveCtx<'_>,
    req: &ResolveRequest,
    explore: &mut Option<Explore>,
    restart_causes: &mut RestartCauseCounter,
) -> Result<GraphResult, Error> {
    // Portage `_backtrack_depgraph`: pop a node, run one pass, settle or
    // feed back; `--backtrack=0` explores no feedback (the root pass settles).
    // The counters belong to this search: the printed `backtrack: N/M` is
    // this search's budget and count, so a later walk of the same run resets
    // `restarts` instead of adding to the previous one.
    if let Some(progress) = &ctx.progress {
        progress.set_max_restarts(u64::from(ctx.backtrack_max));
        progress.set_restarts(0);
    }
    let initial = BacktrackParams::initial(req);
    let mut bt = Backtracker::new(
        std::cmp::max(1, ctx.backtrack_max.div_ceil(2)),
        initial.clone(),
    );
    let mut first_pass = true;
    // One per loop pass; `restarts` is Portage `_backtrack_depgraph`'s
    // `backtracked`: the passes that did not end the loop. The final
    // best-run re-pass after the loop shares the value.
    let mut passes: u64 = 0;
    let mut restarts: u64 = 0;
    // The `--backtrack=0` reverse-dependency feed: a satisfiable
    // installed-consumer pin enforces in-pass even with backtracking off.
    // A feed pass is not a retry (`restarts` stays 0).
    let mut feed_params: Option<BacktrackParams> = None;
    // USE changes `replay_walk` found needed on earlier passes.
    let mut replay_needed: HashMap<(String, String), HashMap<String, bool>> = HashMap::new();
    loop {
        let from_feed = feed_params.is_some();
        let Some(mut params) = feed_params.take().or_else(|| bt.get()) else {
            break;
        };
        // Every loop pass is a try; a feed pass is not a retry.
        if !from_feed {
            passes += 1;
        }
        // A retry whose walk fails is a failed iteration, not a result; only
        // the root pass's own failure propagates. A feed pass is just dropped.
        let pass_started = std::time::Instant::now();
        let ran = run_walked_pass(ctx, &mut params, first_pass);
        if let (Some(x), false) = (explore.as_mut(), from_feed) {
            x.pass_done(&bt, pass_started.elapsed());
        }
        let mut pass = match ran {
            Ok(pass) => pass,
            Err(e) => match failed_walk_flow(FailedWalkArgs {
                ctx,
                bt: &mut bt,
                restarts: &mut restarts,
                params,
                first_pass,
                from_feed,
                error: e,
            }) {
                FailedWalkFlow::Continue => continue,
                FailedWalkFlow::Break => break,
                FailedWalkFlow::Return(e) => return Err(e),
            },
        };
        let was_first = first_pass;
        first_pass = false;
        // The per-pass config view: the accumulator's autounmask-use changes
        // layered on as the top USE tier; cloned so the calls below can
        // borrow alongside it.
        let config_owned: Option<portage_profile::Config> = params.backtrack_config.clone();
        let config: &portage_profile::Config = config_owned.as_ref().unwrap_or(ctx.config);
        // The clean pass after an autounmask breakage is reported as it
        // stands, cut to what the fail-fast walk reached.
        if params.autounmask_disabled {
            return run_breakage_clean_pass(ctx, &initial, restarts);
        }
        let (needed_init, replay) = prepare_replay(ctx, &params, &pass, passes, &mut replay_needed);
        if replay
            .as_ref()
            .is_some_and(|r| r.failure.as_ref().is_some_and(|f| f.contradiction))
        {
            return run_breakage_clean_pass(ctx, &initial, restarts);
        }
        drop_trigger_behind_first_failure(ctx, &params, &mut pass, &needed_init);
        let decision = collect_feedback(ctx, &params, &mut pass, config);
        if let Some(message) = pass.rebuild_if_refusal.take() {
            return Err(Error::Detail(message));
        }
        // The slot-conflict handler stops the search when a USE change would
        // solve this pass's conflicts: this pass is the report.
        // Portage: depgraph.py, need_config_change (handler arm), _backtrack_depgraph
        if slot_conflict_handler_stops(ctx, &pass, config) {
            return Ok(handler_stopped_result(
                ctx, decision, pass, config, restarts,
            ));
        }
        let (decision, pass) = match finish_replay_stop(ReplayStopArgs {
            ctx,
            params: &params,
            pass,
            decision,
            config,
            restarts,
            replay: replay.as_ref(),
            needed_init: &needed_init,
        }) {
            Ok(result) => return Ok(*result),
            Err(pair) => {
                let (decision, pass) = *pair;
                (decision, pass)
            }
        };
        match decision {
            PassDecision::Settle { params } => match run_settle_arm(SettleArmArgs {
                ctx,
                params,
                pass,
                config,
                restarts: &mut restarts,
                was_first,
                from_feed,
                bt: &mut bt,
                explore,
                needed_init: &needed_init,
            }) {
                SearchFlow::Continue => continue,
                SearchFlow::Break => break,
                SearchFlow::Return(result) => return Ok(*result),
            },
            PassDecision::DeadEnd { params } => {
                match run_dead_end_arm(ctx, params, &mut bt, &mut restarts) {
                    SearchFlow::Continue => continue,
                    SearchFlow::Break => break,
                    SearchFlow::Return(result) => return Ok(*result),
                }
            }
            PassDecision::Feedback(kind) => match run_feedback_arm(FeedbackArmArgs {
                ctx,
                params,
                pass,
                config,
                restarts: &mut restarts,
                kind,
                bt: &mut bt,
                restart_causes,
                feed_params: &mut feed_params,
                needed_init: &needed_init,
                replay: replay.as_ref(),
            }) {
                SearchFlow::Continue => continue,
                SearchFlow::Break => break,
                SearchFlow::Return(result) => return Ok(*result),
            },
        }
    }
    if let Some(x) = explore.as_mut() {
        x.loop_done();
    }
    // Exhausted without settling: report the deepest terminal node, never a
    // masked-by-backtracking graph unless nothing better exists.
    let mut best = bt.get_best_run();
    // Re-run the best params with backtracking off once any restart happened.
    let req0;
    let ctx0;
    let rctx: &ResolveCtx = if restarts > 0 && ctx.backtrack_max > 0 {
        req0 = ResolveRequest {
            backtrack_max: 0,
            ..req.clone()
        };
        ctx0 = ResolveCtx::new(&req0)?;
        if let Some(x) = explore.as_mut() {
            x.mark("new_ctx");
        }
        &ctx0
    } else {
        ctx
    };
    let pass = run_walked_pass(rctx, &mut best, false)?;
    if let Some(x) = explore.as_mut() {
        x.mark("best_run_pass");
    }
    let config_owned: Option<portage_profile::Config> = best.backtrack_config.clone();
    let config: &portage_profile::Config = config_owned.as_ref().unwrap_or(ctx.config);
    let (pass, report) = best_run_report(rctx, &best, pass, config, explore);
    // With the search's accumulated changes, a dependency wanting a flag the
    // other way from a needed change means one clean pass instead.
    let mut best_needed = best.autounmask_use_config.clone();
    for (cp, flags) in &replay_needed {
        let m = best_needed.entry(cp.clone()).or_default();
        for (f, on) in flags {
            m.entry(f.clone()).or_insert(*on);
        }
    }
    if best_run_needs_clean_pass(ctx, &best, &pass, &best_needed, &replay_needed) {
        return run_breakage_clean_pass(ctx, &initial, restarts);
    }
    if let Some(x) = explore.as_mut() {
        x.mark("replay_check");
    }
    let prune_unresolved = prune_unresolved_after_backtrack(restarts, ctx, &report, &pass, config);
    if let Some(x) = explore.as_mut() {
        x.mark("prune_unresolved");
    }
    let mut result = assemble_result(rctx, &report, pass, config, restarts);
    if let Some(x) = explore.as_mut() {
        x.mark("assemble");
    }
    result.prune_unresolved = prune_unresolved;
    result.backtrack_max = ctx.backtrack_max;
    fail_fast_truncate_final(ctx, &mut result, walk_flips(&best, &best_needed));
    if let Some(x) = explore.as_mut() {
        x.mark("fail_fast_truncate");
    }
    Ok(result)
}

/// Handle a failed walk pass.
struct FailedWalkArgs<'a, 'b> {
    ctx: &'a ResolveCtx<'b>,
    bt: &'a mut Backtracker,
    restarts: &'a mut u64,
    params: BacktrackParams,
    first_pass: bool,
    from_feed: bool,
    error: Error,
}

fn failed_walk_flow(args: FailedWalkArgs<'_, '_>) -> FailedWalkFlow {
    let FailedWalkArgs {
        ctx,
        bt,
        restarts,
        params,
        first_pass,
        from_feed,
        error,
    } = args;
    if from_feed {
        return FailedWalkFlow::Continue;
    }
    if !first_pass {
        bt.adopt_current(params);
        // A failed iteration counts too, but only while nodes remain;
        // the cap is checked first.
        if *restarts >= u64::from(ctx.backtrack_max) {
            return FailedWalkFlow::Break;
        }
        if !bt.unexplored.is_empty() {
            *restarts += 1;
            if let Some(progress) = &ctx.progress {
                progress.set_restarts(*restarts);
            }
        }
        return FailedWalkFlow::Continue;
    }
    FailedWalkFlow::Return(error)
}

type NeededUseChanges = HashMap<(String, String), HashMap<String, bool>>;

/// Build the replay and fold needed USE changes into later passes.
fn prepare_replay(
    ctx: &ResolveCtx<'_>,
    params: &BacktrackParams,
    pass: &PassResult,
    passes: u64,
    replay_needed: &mut NeededUseChanges,
) -> (NeededUseChanges, Option<merge_order::WalkReplay>) {
    // The walk over this pass with the USE changes it needs; a flip
    // contradicting one already needed fails the pass into one clean pass.
    let mut needed_init = params.autounmask_use_config.clone();
    for (cp, flags) in replay_needed.iter() {
        let m = needed_init.entry(cp.clone()).or_default();
        for (f, on) in flags {
            m.entry(f.clone()).or_insert(*on);
        }
    }
    // With `--autounmask-backtrack` off only the first pass carrying an
    // autounmask change is replayed.
    let replay = (params.autounmask_suggest_use
        && (ctx.autounmask_backtrack_enabled || passes == 1)
        && (pass_has_use_changes(params, pass)
            || !pass.slot_conflicts.is_empty()
            || !replay_needed.is_empty()))
    .then(|| replay_walk(ctx, &pass.entries, true, &needed_init));
    // The changes this walk needed carry into every later try.
    if ctx.autounmask_backtrack_enabled
        && let Some(r) = replay.as_ref()
    {
        for (cp, flags) in &r.needed {
            let m = replay_needed.entry(cp.clone()).or_default();
            for (f, on) in flags {
                m.entry(f.clone()).or_insert(*on);
            }
        }
    }
    (needed_init, replay)
}

/// Assemble the report for a pass stopped by the slot-conflict handler.
fn handler_stopped_result(
    ctx: &ResolveCtx<'_>,
    decision: PassDecision,
    pass: PassResult,
    config: &Config,
    restarts: u64,
) -> GraphResult {
    let grown: BacktrackParams = match decision {
        PassDecision::Settle { params } | PassDecision::DeadEnd { params } => *params,
        PassDecision::Feedback(
            BacktrackFeedback::Config { params }
            | BacktrackFeedback::RevDep { params }
            | BacktrackFeedback::Circular { params },
        ) => *params,
        PassDecision::Feedback(
            BacktrackFeedback::SlotConflict { base, .. }
            | BacktrackFeedback::MissingDep { base, .. },
        ) => *base,
    };
    let mut result = assemble_result(ctx, &grown, pass, config, restarts);
    result.settled_with_backtracking = ctx.backtrack_max > 0;
    result
}

/// The values of the autounmask-backtrack stop check.
struct ReplayStopArgs<'a> {
    ctx: &'a ResolveCtx<'a>,
    params: &'a BacktrackParams,
    pass: PassResult,
    decision: PassDecision,
    config: &'a Config,
    restarts: u64,
    replay: Option<&'a merge_order::WalkReplay>,
    needed_init: &'a HashMap<(String, String), HashMap<String, bool>>,
}

/// Apply the two identical autounmask-backtrack stop arms.
fn finish_replay_stop(
    args: ReplayStopArgs<'_>,
) -> Result<Box<GraphResult>, Box<(PassDecision, PassResult)>> {
    let ReplayStopArgs {
        ctx,
        params,
        pass,
        decision,
        config,
        restarts,
        replay,
        needed_init,
    } = args;
    match decision {
        PassDecision::Feedback(BacktrackFeedback::SlotConflict { base, .. })
            if ctx.backtrack_max > 0
                && !ctx.autounmask_backtrack_enabled
                && let Some(r) = replay
                && r.failure.is_none()
                && r.needed != *needed_init =>
        {
            Ok(Box::new(replay_stop_result(ReplayStopResultArgs {
                ctx,
                params,
                pass,
                base,
                config,
                restarts,
                replay: r,
                needed_init,
            })))
        }
        PassDecision::Feedback(BacktrackFeedback::MissingDep { base, .. })
            if ctx.backtrack_max > 0
                && !ctx.autounmask_backtrack_enabled
                && let Some(r) = replay
                && r.needed != *needed_init =>
        {
            Ok(Box::new(replay_stop_result(ReplayStopResultArgs {
                ctx,
                params,
                pass,
                base,
                config,
                restarts,
                replay: r,
                needed_init,
            })))
        }
        decision => Err(Box::new((decision, pass))),
    }
}

/// The values of one autounmask-backtrack stop report.
struct ReplayStopResultArgs<'a> {
    ctx: &'a ResolveCtx<'a>,
    params: &'a BacktrackParams,
    pass: PassResult,
    base: Box<BacktrackParams>,
    config: &'a Config,
    restarts: u64,
    replay: &'a merge_order::WalkReplay,
    needed_init: &'a NeededUseChanges,
}

/// Build the report of an autounmask-backtrack stop.
fn replay_stop_result(args: ReplayStopResultArgs<'_>) -> GraphResult {
    let ReplayStopResultArgs {
        ctx,
        params,
        pass,
        base,
        config,
        restarts,
        replay: r,
        needed_init,
    } = args;
    let mut pass = pass;
    apply_replay_flips(
        ctx,
        &mut pass.entries,
        r,
        &params.autounmask_use_config,
        &mut pass.autounmask_use_changes,
    );
    let entries = pass.entries.clone();
    let slot_conflicts = std::mem::take(&mut pass.slot_conflicts);
    let mut result = assemble_result(ctx, &base, pass, config, restarts);
    result.slot_conflicts = slot_conflicts;
    result.settled_with_backtracking = true;
    replay_slot_conflicts(ctx, &entries, r, &mut result.slot_conflicts);
    fail_fast_truncate_final(ctx, &mut result, Some(needed_init));
    result
}

/// The values of the settled-pass arm.
struct SettleArmArgs<'a, 'b> {
    ctx: &'a ResolveCtx<'a>,
    params: Box<BacktrackParams>,
    pass: PassResult,
    config: &'a Config,
    restarts: &'b mut u64,
    was_first: bool,
    from_feed: bool,
    bt: &'b mut Backtracker,
    explore: &'b mut Option<Explore>,
    needed_init: &'a HashMap<(String, String), HashMap<String, bool>>,
}

/// Run the settled-pass arm.
fn run_settle_arm(args: SettleArmArgs<'_, '_>) -> SearchFlow {
    let SettleArmArgs {
        ctx,
        params,
        pass,
        config,
        restarts,
        was_first,
        from_feed,
        bt,
        explore,
        needed_init,
    } = args;

    let settled = params.clone();
    let result = assemble_result(ctx, &params, pass, config, *restarts);
    // A retry pass that dropped a set member and still reports a
    // slot conflict is a failed iteration; a drop on a
    // conflict-free pass settles.
    if !result.missing_args.is_empty()
        && !result.slot_conflicts.is_empty()
        && !was_first
        && !from_feed
    {
        bt.adopt_current(*settled);
        if !bt.unexplored.is_empty() {
            *restarts += 1;
            if let Some(progress) = &ctx.progress {
                progress.set_restarts(*restarts);
            }
        }
        return SearchFlow::Continue;
    }
    let mut result = result;
    fail_fast_truncate_final(ctx, &mut result, walk_flips(&params, needed_init));
    if let Some(x) = explore.as_mut() {
        if x.settle(bt, result) {
            return SearchFlow::Return(Box::new(x.first.clone().expect("settle stores the first")));
        }
        return SearchFlow::Continue;
    }
    SearchFlow::Return(Box::new(result))
}

/// Run the dead-end pass arm.
fn run_dead_end_arm(
    ctx: &ResolveCtx<'_>,
    params: Box<BacktrackParams>,
    bt: &mut Backtracker,
    restarts: &mut u64,
) -> SearchFlow {
    // The node is consumed but keeps the pass's merged accumulators
    // for the best-run re-pass below.
    bt.adopt_current(*params);
    // Same cap as the failed-iteration arm above; a dead end with
    // nodes left counts like any other failed pass.
    if *restarts >= u64::from(ctx.backtrack_max) {
        return SearchFlow::Break;
    }
    if !bt.unexplored.is_empty() {
        *restarts += 1;
        if let Some(progress) = &ctx.progress {
            progress.set_restarts(*restarts);
        }
    }
    SearchFlow::Continue
}

/// The values of the feedback pass arm.
struct FeedbackArmArgs<'a, 'b> {
    ctx: &'a ResolveCtx<'a>,
    params: BacktrackParams,
    pass: PassResult,
    config: &'a Config,
    restarts: &'b mut u64,
    kind: BacktrackFeedback,
    bt: &'b mut Backtracker,
    restart_causes: &'b mut RestartCauseCounter,
    feed_params: &'b mut Option<BacktrackParams>,
    needed_init: &'a HashMap<(String, String), HashMap<String, bool>>,
    replay: Option<&'a merge_order::WalkReplay>,
}

/// Run the feedback pass arm.
fn run_feedback_arm(args: FeedbackArmArgs<'_, '_>) -> SearchFlow {
    let FeedbackArmArgs {
        ctx,
        params,
        pass,
        config,
        restarts,
        kind,
        bt,
        restart_causes,
        feed_params,
        needed_init,
        replay,
    } = args;

    if ctx.backtrack_max == 0 {
        // No search: report the root pass with its merged working
        // copy -- except the feed above, which enforces satisfiable
        // reverse-dep pins in-pass.
        match kind {
            BacktrackFeedback::RevDep { params: grown } if !ctx.nodeps => {
                *feed_params = Some(*grown);
                return SearchFlow::Continue;
            }
            kind => {
                let grown: BacktrackParams = match kind {
                    BacktrackFeedback::Config { params }
                    | BacktrackFeedback::RevDep { params }
                    | BacktrackFeedback::Circular { params } => *params,
                    BacktrackFeedback::SlotConflict { base, .. } => *base,
                    BacktrackFeedback::MissingDep { base, .. } => *base,
                };
                let mut result = assemble_result(ctx, &grown, pass, config, *restarts);
                fail_fast_truncate_final(ctx, &mut result, walk_flips(&params, needed_init));
                return SearchFlow::Return(Box::new(result));
            }
        }
    }
    // A restart counts even when every child it adds is rejected.
    // A grown autounmask config Portage would not restart for is
    // not a Portage pass and is not counted.
    let counts = grow_restart_counts(GrowRestartArgs {
        ctx,
        params: &params,
        pass: &pass,
        kind: &kind,
        replay,
    });
    // Break when the restart budget is spent; fall through to the
    // best-run re-pass after the loop. An uncounted grow is the
    // same Portage pass, so the budget does not stop it.
    if counts && *restarts >= u64::from(ctx.backtrack_max) {
        return SearchFlow::Break;
    }
    if counts && std::env::var_os("PORTUALE_TRACE_RESTARTS").is_some() {
        eprintln!("restart {}: {}", *restarts + 1, describe_feedback(&kind));
    }
    if let Some((root, cat, pkg, description)) = restart_cause(&kind, &pass, ctx) {
        restart_causes.record(root, cat, pkg, description);
    }
    bt.feedback(kind);
    if counts {
        *restarts += 1;
        if let Some(progress) = &ctx.progress {
            progress.set_restarts(*restarts);
        }
    }

    SearchFlow::Continue
}

/// Assemble the fallback report from the best-run pass.
fn best_run_report(
    rctx: &ResolveCtx<'_>,
    best: &BacktrackParams,
    pass: PassResult,
    config: &Config,
    explore: &mut Option<Explore>,
) -> (PassResult, BacktrackParams) {
    // The terminal node's accumulators predate the search: re-derive the
    // pass-local ones (dropped/enforced pins) through the settle path, so
    // the fallback report matches what the best params settle on their own
    // pass. Any other decision re-runs untouched, exactly as before.
    // Portage: _backtrack_depgraph falls back to the best run's own report.
    // `collect_feedback` mutates the pass it is given, and the fallback below
    // needs the untouched one: keep a copy instead of walking the graph again.
    let untouched = pass.clone();
    if let Some(x) = explore.as_mut() {
        x.mark("pass_clone");
    }
    let mut probe = pass;
    let settled: Option<Box<BacktrackParams>> =
        match collect_feedback(rctx, best, &mut probe, config) {
            PassDecision::Settle { params } => Some(params),
            _ => None,
        };
    if let Some(x) = explore.as_mut() {
        x.mark("collect_feedback");
    }
    // The settled params are owned; the untouched path re-runs and clones.
    let (pass, report): (PassResult, BacktrackParams) = match settled {
        Some(params) => (probe, *params),
        None => {
            // The terminal node's accumulators predate the search, and the
            // fired-but-unstuck masks live on discarded nodes: re-derive the
            // pin reports for the fallback, so an unhealable conflict still
            // aborts loudly instead of assembling silent rc 0. Selection is
            // already done, so only the report accumulators merge (never
            // `slot_constraints` or new masks).
            // Portage: _backtrack_depgraph falls back to the best run's own report.
            let naked = untouched;
            let mut report = best.clone();
            let scan = scan_reverse_dependencies(rctx, &naked);
            for pin in &scan.enforced {
                if !report.reverse_dep_pins.contains(pin) {
                    report.reverse_dep_pins.push(pin.clone());
                }
            }
            // No pass follows that could hold an enforced pin: the report says
            // what it breaks, as for a dropped one.
            for pin in scan.enforced.into_iter().chain(scan.dropped) {
                if !report.dropped_pins.contains(&pin) {
                    report.dropped_pins.push(pin);
                }
            }
            for row in scan.merge_parents {
                if !report.merge_parents.contains(&row) {
                    report.merge_parents.push(row);
                }
            }
            if let Some(x) = explore.as_mut() {
                x.mark("report_scan");
            }
            (naked, report)
        }
    };
    (pass, report)
}

/// Whether the best run needs one clean pass after an autounmask contradiction.
fn best_run_needs_clean_pass(
    ctx: &ResolveCtx<'_>,
    best: &BacktrackParams,
    pass: &PassResult,
    best_needed: &HashMap<(String, String), HashMap<String, bool>>,
    replay_needed: &HashMap<(String, String), HashMap<String, bool>>,
) -> bool {
    !best.autounmask_disabled
        && best.autounmask_suggest_use
        && (pass_has_use_changes(best, pass)
            || !pass.slot_conflicts.is_empty()
            || !replay_needed.is_empty())
        && replay_walk(ctx, &pass.entries, true, best_needed)
            .failure
            .is_some_and(|f| f.contradiction)
}

/// One pass, repeated while its slot conflicts keep a version that was never
/// walked and lacks something it needs. Each repeat masks the version that one
/// replaces, so they end; `params` keeps those masks. This is not a retry of
/// the search: the plan would otherwise miss a dependency.
fn run_walked_pass(
    ctx: &ResolveCtx<'_>,
    params: &mut BacktrackParams,
    first_pass: bool,
) -> Result<PassResult, Error> {
    loop {
        let pass = run_pass(ctx, params, first_pass)?;
        let mut grown = false;
        for (category, package, version) in &pass.keeper_needs_walk {
            grown |= params.mask_version(category, package, version);
        }
        if !grown {
            return Ok(pass);
        }
    }
}

/// The USE changes Portage's walk folds on a pass run with `params`: `needed`
/// when the pass suggests USE changes, else none (every USE miss stops it).
// Portage: depgraph.py, _pkg_use_enabled (autounmask)
fn walk_flips<'a>(params: &BacktrackParams, needed: &'a UseChanges) -> Option<&'a UseChanges> {
    (params.autounmask_suggest_use && !params.autounmask_disabled).then_some(needed)
}

/// Portage's walk stops at its first unsatisfied dependency and backtracks
/// for that one only: drop a missing-dependency trigger the replayed walk
/// never reaches because an earlier merge-bound edge fails first.
// Portage: depgraph.py, _create_graph; _add_dep ("missing dependency")
fn drop_trigger_behind_first_failure(
    ctx: &ResolveCtx<'_>,
    params: &BacktrackParams,
    pass: &mut PassResult,
    needed_init: &HashMap<(String, String), HashMap<String, bool>>,
) {
    let Some(((tc, tp), _, t_atom)) = pass.missing_dep_trigger.as_ref() else {
        return;
    };
    if ctx.portage_complete(&pass.entries) {
        return;
    }
    let flips = walk_flips(params, needed_init);
    let empty = HashMap::new();
    let r = replay_walk(ctx, &pass.entries, flips.is_some(), flips.unwrap_or(&empty));
    let Some(f) = r.failure.as_ref() else {
        return;
    };
    let parent = &pass.entries[f.parent];
    let edge = &parent.deps[f.edge];
    if merge_bound_version(&parent.outcome).is_none() || edge.disjunctive {
        return;
    }
    let same_edge = parent.category == *tc
        && parent.package == *tp
        && (edge.atom == *t_atom || edge.evaluated == *t_atom);
    if !same_edge {
        pass.missing_dep_trigger = None;
    }
}

/// Arguments of [`grow_restart_counts`].
struct GrowRestartArgs<'a> {
    ctx: &'a ResolveCtx<'a>,
    params: &'a BacktrackParams,
    pass: &'a PassResult,
    kind: &'a BacktrackFeedback,
    replay: Option<&'a merge_order::WalkReplay>,
}

/// Whether this feedback restarts the search the way Portage would: every
/// feedback counts except a grown autounmask config Portage would not restart
/// for (a flip its fail-fast walk never reaches, or one that changes nothing
/// Portage checks).
// Portage: depgraph.py, _backtrack_depgraph; _pkg_use_enabled's
// want_restart_for_use_change
fn grow_restart_counts(args: GrowRestartArgs<'_>) -> bool {
    let GrowRestartArgs {
        ctx,
        params,
        pass,
        kind,
        replay,
    } = args;
    let BacktrackFeedback::Config { params: grown } = kind else {
        return true;
    };
    // Only the grow arm can be a pass Portage would not take: the breakage
    // arm disables the suggestions, and a filed probe restart counts.
    if !pass.autounmask_grew
        || (grown.autounmask_disabled && !params.autounmask_disabled)
        || grown.slot_operator_replace_installed != params.slot_operator_replace_installed
        || grown.probe_replaced != params.probe_replaced
    {
        return true;
    }
    let Some(replay) = replay else { return true };
    // Portage restarts for a USE change only when its walk completes: a
    // failed walk files no restart (it is a failed pass, not a restart).
    if replay.failure.is_some() {
        return false;
    }
    let changes = &grown.autounmask_use_config;
    pass.use_overlay.iter().any(|(cp, flags)| {
        flags.iter().any(|(flag, want)| {
            // Reached: the fail-fast replay folded the same flip before its
            // failure; otherwise Portage's walk never got there.
            if replay.needed.get(cp).and_then(|m| m.get(flag)) != Some(want) {
                return false;
            }
            flip_wants_restart(FlipRestartArgs {
                ctx,
                pass,
                cp,
                changes,
            })
        })
    })
}

/// Arguments of [`flip_wants_restart`].
struct FlipRestartArgs<'a> {
    ctx: &'a ResolveCtx<'a>,
    pass: &'a PassResult,
    cp: &'a (String, String),
    changes: &'a HashMap<(String, String), HashMap<String, bool>>,
}

/// Portage's `want_restart_for_use_change` on one flipped package: its
/// flattened dependencies or license change under the new USE, or the change
/// breaks a USE dep of one of its existing parents. Anything unprovable
/// restarts, like before.
// Portage: depgraph.py, _pkg_use_enabled
fn flip_wants_restart(args: FlipRestartArgs<'_>) -> bool {
    let FlipRestartArgs {
        ctx,
        pass,
        cp,
        changes,
    } = args;
    if flattened_deps_change(ctx, pass, cp, changes) {
        return true;
    }
    parent_use_dep_breaks(pass, cp, changes)
}

/// Whether any merge-bound version of `cp` flattens its dependencies or
/// license differently under the flipped USE.
fn flattened_deps_change(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    cp: &(String, String),
    changes: &HashMap<(String, String), HashMap<String, bool>>,
) -> bool {
    let empty: HashMap<String, bool> = HashMap::new();
    let changed = changes.get(cp).unwrap_or(&empty);
    let mut versions: Vec<(String, Option<String>)> = Vec::new();
    for e in &pass.entries {
        if (e.category.clone(), e.package.clone()) != *cp {
            continue;
        }
        let version = match &e.outcome {
            PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
                Some(version.clone())
            }
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => {
                Some(to.clone())
            }
            _ => None,
        };
        if let Some(version) = version
            && !versions.iter().any(|(v, _)| v == &version)
        {
            versions.push((version, e.repo_name.clone()));
        }
    }
    if versions.is_empty() {
        return true;
    }
    versions.iter().any(|(version, repo)| {
        let Ok(cands) = ctx.repo_candidates(&cp.0, &cp.1) else {
            return true;
        };
        let Some(cand) = cands
            .iter()
            .find(|c| &c.version == version && repo.as_deref().is_none_or(|r| r == c.repo_name))
        else {
            return true;
        };
        let old_use = effective_use_flags(EffectiveUseFlagsArgs {
            config: ctx.config,
            iuse: &cand.iuse,
            keywords: &cand.keywords,
            candidate_str: &cand.match_str(&cp.0, &cp.1),
            build_id: cand.build_id.as_deref(),
            category: &cp.0,
            package: &cp.1,
            eapi: &cand.eapi,
            masked_use: &cand.masked_use,
            restrict: &cand.restrict,
            properties: &cand.properties,
        });
        let mut new_use: HashSet<String> = old_use.as_ref().clone();
        for (flag, want) in changed {
            if *want {
                new_use.insert(flag.clone());
            } else {
                new_use.remove(flag);
            }
        }
        let pf = format!("{}-{version}", cp.1);
        let Ok(metadata) = repo_aux_metadata(&cand.repo_location, &cp.0, &pf) else {
            return true;
        };
        [
            "BDEPEND", "DEPEND", "IDEPEND", "PDEPEND", "RDEPEND", "LICENSE",
        ]
        .iter()
        .any(|key| {
            let text = metadata.get(*key).map(String::as_str).unwrap_or("");
            let tokens: Vec<String> = text.split_whitespace().map(str::to_string).collect();
            let old_flat = portage_use_reduce::use_reduce_flat(
                &tokens,
                &old_use,
                portage_use_reduce::MatchMode::Normal,
            );
            let new_flat = portage_use_reduce::use_reduce_flat(
                &tokens,
                &new_use,
                portage_use_reduce::MatchMode::Normal,
            );
            match (old_flat, new_flat) {
                (Ok(old_flat), Ok(new_flat)) => {
                    let mut old_sorted = old_flat;
                    let mut new_sorted = new_flat;
                    old_sorted.sort();
                    new_sorted.sort();
                    old_sorted != new_sorted
                }
                _ => true,
            }
        })
    })
}

/// Whether the flipped USE breaks a USE dep of an existing parent: for every
/// edge landing on `cp`, a mentioned flag whose required state mismatches the
/// change restarts. Unparseable and conditional atoms restart, like before.
// Portage: depgraph.py, _pkg_use_enabled
fn parent_use_dep_breaks(
    pass: &PassResult,
    cp: &(String, String),
    changes: &HashMap<(String, String), HashMap<String, bool>>,
) -> bool {
    let empty: HashMap<String, bool> = HashMap::new();
    let changed = changes.get(cp).unwrap_or(&empty);
    if changed.is_empty() {
        return false;
    }
    pass.entries.iter().any(|e| {
        e.deps.iter().any(|d| {
            if d.category != cp.0 || d.package != cp.1 {
                return false;
            }
            let Some(atom) = parse_dep_atom(&d.atom, "grow restart count") else {
                return true;
            };
            let Some(use_deps) = atom.use_deps.as_deref() else {
                return false;
            };
            let mut enabled: HashSet<String> = HashSet::new();
            let mut disabled: HashSet<String> = HashSet::new();
            for dep in use_deps {
                match dep.op {
                    portage_dep::UseDepOp::Enabled => {
                        enabled.insert(dep.flag.clone());
                    }
                    portage_dep::UseDepOp::Disabled => {
                        disabled.insert(dep.flag.clone());
                    }
                    _ => return true,
                }
            }
            changed.iter().any(|(flag, want)| {
                let want_enabled = enabled.contains(flag);
                (want_enabled || disabled.contains(flag)) && want_enabled != *want
            })
        })
    })
}

/// Whether unresolved dependencies are pruned from the final result after a backtrack.
pub(crate) fn prune_unresolved_after_backtrack(
    restarts: u64,
    ctx: &ResolveCtx<'_>,
    best: &BacktrackParams,
    pass: &PassResult,
    config: &Config,
) -> bool {
    restarts > 0
        && ctx.backtrack_max > 0
        && !best.prune_rebuilds
        && !best.slot_operator_replace_installed.is_empty()
        && pass.slot_conflicts.is_empty()
        && {
            let (skipped, missing, full) = backtrack_missed_updates(BacktrackMissedUpdatesArgs {
                root: ctx.root,
                config,
                entries: &pass.entries,
                params: best,
                missing_args: &[],
                gate: ctx.gate(),
            });
            !skipped.is_empty()
                || !missing.is_empty()
                || !full.is_empty()
                || !pass.skipped_updates.is_empty()
        }
}

/// Whether the slot-conflict handler finds a USE change for the conflicts of
/// `pass`, which ends the backtracking search. The handler only runs when the
/// pass may not accept its blocker conflicts.
// Portage: depgraph.py, need_config_change; _accept_blocker_conflicts
fn slot_conflict_handler_stops(
    ctx: &ResolveCtx<'_>,
    pass: &PassResult,
    config: &portage_profile::Config,
) -> bool {
    if pass.slot_conflicts.is_empty()
        || accept_blocker_conflicts(
            ctx.backtrack_max,
            BlockerConflictOpts {
                buildpkgonly: ctx.buildpkgonly,
                nodeps: ctx.nodeps,
                fetchonly: ctx.fetchonly,
                fetch_all_uri: ctx.fetch_all_uri,
            },
        )
    {
        return false;
    }
    !solve_slot_conflict_records(SolveRecordsArgs {
        conflicts: &pass.slot_conflicts,
        config,
        root: ctx.root,
        gate: ctx.gate(),
    })
    .changes
    .is_empty()
}

/// The options `_accept_blocker_conflicts` reads besides backtracking.
struct BlockerConflictOpts {
    buildpkgonly: bool,
    nodeps: bool,
    fetchonly: bool,
    fetch_all_uri: bool,
}

/// Portage `_accept_blocker_conflicts`: with backtracking off, an option that
/// tolerates conflicts drops the slot-conflict handler's USE-change search.
// Portage: depgraph.py, _accept_blocker_conflicts
fn accept_blocker_conflicts(backtrack_max: u32, opts: BlockerConflictOpts) -> bool {
    backtrack_max == 0 && (opts.buildpkgonly || opts.nodeps || opts.fetchonly || opts.fetch_all_uri)
}

/// One line for `PORTUALE_TRACE_RESTARTS`: why a restart was taken.
fn describe_feedback(kind: &BacktrackFeedback) -> String {
    match kind {
        BacktrackFeedback::Config { .. } => "config".into(),
        BacktrackFeedback::RevDep { .. } => "reverse-dependency pin".into(),
        BacktrackFeedback::Circular { .. } => "circular dependency".into(),
        BacktrackFeedback::SlotConflict { choices, .. } => format!(
            "slot conflict: mask {}",
            choices
                .iter()
                .map(|c| {
                    format!(
                        "{}/{}-{} (opposed by {}: {})",
                        c.target.0,
                        c.target.1,
                        c.target.2,
                        c.parents.len(),
                        c.parents
                            .iter()
                            .map(|(p, a)| format!("{}/{}-{} wants {a}", p.0, p.1, p.2))
                            .collect::<Vec<_>>()
                            .join("; ")
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        BacktrackFeedback::MissingDep { owner, .. } => {
            format!("missing dependency of {}/{}", owner.0, owner.1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BlockerConflictOpts as Opts, accept_blocker_conflicts as accept};

    fn opts([buildpkgonly, nodeps, fetchonly, fetch_all_uri]: [bool; 4]) -> Opts {
        Opts {
            buildpkgonly,
            nodeps,
            fetchonly,
            fetch_all_uri,
        }
    }

    #[test]
    fn accept_blocker_conflicts_mirrors_portage() {
        // Backtracking on: never acceptable, whatever the flags.
        assert!(!accept(1, opts([true, true, true, true])));
        assert!(!accept(20, opts([false, false, true, false])));
        // Backtracking off: each tolerable option on its own.
        assert!(accept(0, opts([true, false, false, false])));
        assert!(accept(0, opts([false, true, false, false])));
        assert!(accept(0, opts([false, false, true, false])));
        assert!(accept(0, opts([false, false, false, true])));
        // Backtracking off with none of them: the handler still runs.
        assert!(!accept(0, opts([false, false, false, false])));
    }
}
