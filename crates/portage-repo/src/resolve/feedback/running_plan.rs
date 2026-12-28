//! The part of a plan that goes into a separate running root, resolved again
//! by itself when it does not hold.

use super::pin_hold::BrokenPackages;
use super::*;

/// Resolves the running root's part of `result` as a request of its own, when
/// the plan for both roots leaves something there unmet. With `--emptytree` a
/// second try keeps what is installed there. Returns `result` as it is when
/// that part holds, or when no better one is found.
pub(crate) fn mend_running_root(
    ctx: &ResolveCtx<'_>,
    req: &ResolveRequest,
    result: GraphResult,
    resolve: impl Fn(&ResolveRequest) -> Result<GraphResult, Error>,
) -> GraphResult {
    let Some(running) = ctx.cross_root() else {
        return result;
    };
    if result_failed(&result) || running_root_holds(ctx, &result) {
        return result;
    }
    let request = running_request(req, running, build_atoms(ctx, &result.entries));
    let again = request.empty.then(|| ResolveRequest {
        empty: false,
        ..request.clone()
    });
    std::iter::once(&request)
        .chain(&again)
        .filter_map(|request| running_part(request, &resolve))
        .map(|part| with_running_part(result.clone(), part))
        .find(|mended| running_root_holds(ctx, mended))
        .unwrap_or(result)
}

/// The plan of `request`, empty when it asks for nothing. `None` when it fails
/// or needs the user, and when it unmerges something: only the target root's
/// removals are carried out.
fn running_part(
    request: &ResolveRequest,
    resolve: impl Fn(&ResolveRequest) -> Result<GraphResult, Error>,
) -> Option<(Vec<GraphEntry>, Vec<SkippedUpdate>)> {
    if request.atoms.is_empty() {
        return Some(Default::default());
    }
    let part = resolve(request).ok()?;
    let removes = |e: &GraphEntry| matches!(e.outcome, PretendOutcome::Uninstall { .. });
    let usable = !result_failed(&part)
        && !has_autounmask_changes(&part)
        && !part.entries.iter().any(removes);
    usable.then_some((part.entries, part.skipped_updates))
}

/// Whether every package the plan touches or leaves in the running root, and
/// every build that relies on it, has what it needs.
fn running_root_holds(ctx: &ResolveCtx<'_>, result: &GraphResult) -> bool {
    unmet_merge(ctx, result).is_none() && running_refusal(ctx, result).is_none()
}

/// The refusal when the plan breaks an installed package of the running root.
pub(crate) fn running_refusal(ctx: &ResolveCtx<'_>, result: &GraphResult) -> Option<String> {
    let root = ctx.cross_root()?.display();
    BrokenPackages::of_running_root(ctx, &result.entries)?.refusal(&format!(" in {root}"))
}

/// What the packages built for the target root need in the running root.
pub(super) fn build_atoms(ctx: &ResolveCtx<'_>, entries: &[GraphEntry]) -> Vec<String> {
    let mut atoms: Vec<String> = target_entries(ctx, entries)
        .iter()
        .filter(|e| merge_bound_version(&e.outcome).is_some())
        .flat_map(|e| {
            // A binary package needs its `IDEPEND` (key 1) only.
            let built = e.source == CandidateSource::Ebuild;
            let needed = move |d: &&DepEdge| {
                d.is_followed() && dep_child_root(false, d.key) && (built || d.key == 1)
            };
            e.deps.iter().filter(needed)
        })
        .map(|d| d.evaluated.clone())
        .collect();
    atoms.sort();
    atoms.dedup();
    atoms
}

/// The request for `atoms` in the running root, with that root's configuration
/// and sets. What is installed there and good enough stays.
fn running_request(req: &ResolveRequest, running: &Path, atoms: Vec<String>) -> ResolveRequest {
    let mut config = req.running_config.as_ref().unwrap_or(&req.config).clone();
    config.complete_seed_atoms = req.config.running_seed_atoms.clone();
    config.blocker_retry_seed_atoms = req.config.running_seed_atoms.clone();
    config.running_seed_atoms = Vec::new();
    config.complete_locked_merges = Vec::new();
    ResolveRequest {
        config_root: running.to_path_buf(),
        root: running.to_path_buf(),
        root_deps_running_root: None,
        running_config: None,
        config,
        atoms,
        selective: true,
        complete: true,
        onlydeps: false,
        update: false,
        deep: Deep::NotRequested,
        newuse: false,
        changed_use: false,
        reinstall_atoms: Vec::new(),
        argument_sets: HashMap::new(),
        set_args: HashSet::new(),
        complete_reuse: HashMap::new(),
        seed_masks: Default::default(),
        tree_sim_memo: None,
        ..req.clone()
    }
}

/// `result` with the running root's rows and skipped updates replaced.
fn with_running_part(
    mut result: GraphResult,
    (mut rows, mut skipped): (Vec<GraphEntry>, Vec<SkippedUpdate>),
) -> GraphResult {
    for row in &mut rows {
        row.targets_running_root = true;
    }
    for skip in &mut skipped {
        skip.missed_targets_running_root = true;
        skip.consumer_targets_running_root = true;
    }
    result.entries.retain(|e| !e.targets_running_root);
    result
        .skipped_updates
        .retain(|s| !s.missed_targets_running_root);
    rows.append(&mut result.entries);
    result.entries = rows;
    result.skipped_updates.append(&mut skipped);
    result
}
