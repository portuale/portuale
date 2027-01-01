//! The source-merge loop: build, then merge, one entry at a time.

use crate::emerge_build::*;
use crate::portage_lock::BuildDirLock;
use std::collections::{HashMap, HashSet};

/// Arguments of [`run_source_merge`].
pub struct RunSourceMergeArgs<'a> {
    pub entries: &'a [GraphEntry],
    pub repos: &'a [RepoConfig],
    pub root: &'a Path,
    pub portage_tmpdir: &'a Path,
    pub options: &'a ebuild_merge::MergeOptions,
    pub keep_going: bool,
    pub buildpkg: Option<&'a ebuild_package::PackageOptions>,
    pub buildpkg_exclude: &'a [String],
    pub jobs: usize,
    pub load_average: Option<f64>,
    /// Whether to redirect each package's build output to `${T}/build.log`.
    /// Always true for `jobs` > 1; otherwise driven by `--quiet-build=y` / `-q`.
    pub capture_log: bool,
    /// Scheduler-display mode, computed once by the caller from the CLI flags
    /// and the mergelist length. Carries the display half only, never the
    /// capture decision itself.
    pub mode: StatusMode,
}

/// Portage's `emerge <atom>` with no `--pretend` and no `--buildpkgonly` /
/// `--getbinpkgonly`: for each `New` **source** entry runs the full `install`
/// phase chain plus the vdb merge. Entries are already in dependency-first
/// merge order. `AlreadyInstalled` entries are skipped; `Upgrade` /
/// `Downgrade` / `Reinstall` merge the new version and unmerge the replaced
/// same-slot version. An `Uninstall` row unmerges its package after its
/// anchors merge: at its place in the serial list, and as soon as they
/// have landed under `--jobs`.
///
/// A `Binary` entry is a hard error here (the mixed dispatcher routes those
/// to `merge_binpkg`). Failure handling is `run_merge_loop`'s.
pub fn run_source_merge(args: RunSourceMergeArgs<'_>) -> Result<MergePassReport, MergePassError> {
    let RunSourceMergeArgs {
        entries,
        repos,
        root,
        portage_tmpdir,
        options,
        keep_going,
        buildpkg,
        buildpkg_exclude,
        jobs,
        load_average,
        capture_log,
        mode,
    } = args;
    verify_source_manifests(VerifySourceManifestsArgs {
        entries,
        repos,
        options,
    })?;
    // Per-build/install cgroup accounting (silent no-op unless FEATURES=cgroup
    // and cgroupfs is writable).
    let _cgroup = CgroupGuard::start_for_options(options, mode.background, mode.verbose_level);
    // One `JobStatusDisplay` per merge run; `maxval` is the build-bound
    // count here.
    let total_builds = entries.iter().filter(|e| scheduler_needs_build(e)).count();
    let display = StatusDisplay::new(mode, total_builds, progress_color());
    crate::portageq::set_max_jobs((jobs != usize::MAX).then_some(jobs as u64));
    display.update_state(|_| {});
    if let Some(first) = entries.iter().find(|e| scheduler_needs_build(e)) {
        stale_heal::heal_stale_pins_before_plan(
            &BuildOneSourceEntryArgs {
                entry: first,
                repos,
                root,
                portage_tmpdir,
                options,
                buildpkg: None,
                capture_log,
                progress: mrg_director::MergeProgress {
                    cur: 1,
                    max: total_builds,
                },
                display: &display,
                skip_pretend: false,
            },
            entries,
        );
    }
    // `^C` / `SIGTERM` stop the phases and exit 128+N, like Portage.
    let _exit_on_signal =
        crate::ebuild_phases::ExitOnSignalGuard::install(|code| std::process::exit(code));
    if jobs > 1 {
        // A bare `-j` (mapped to `usize::MAX` by the CLI layer) runs
        // uncapped; a numbered `--jobs=N` runs capped. Both keep the
        // `--load-average` gate.
        if jobs == usize::MAX {
            let policy = mrg_director::UnlimitedPolicy::new(load_average);
            return run_build_scheduler(RunBuildSchedulerArgs {
                entries,
                repos,
                root,
                portage_tmpdir,
                options,
                keep_going,
                buildpkg,
                buildpkg_exclude,
                policy: &policy,
                display: &display,
            });
        }
        let policy = mrg_director::LoadAwarePolicy::new(jobs, load_average);
        return run_build_scheduler(RunBuildSchedulerArgs {
            entries,
            repos,
            root,
            portage_tmpdir,
            options,
            keep_going,
            buildpkg,
            buildpkg_exclude,
            policy: &policy,
            display: &display,
        });
    }
    // The serial loop merges through the director's source engine rather
    // than calling `merge_one_source_entry` directly, so the merge-engine
    // slot carries the production source-merge traffic. The captured-build
    // split stays inline: scheduler machinery, not per-unit execution.
    let source_paths = |entry: &GraphEntry| source_paths_for(options, entry, portage_tmpdir);
    let report = FailReport {
        root,
        source_paths: &source_paths,
        features: resolved_features(options),
        quiet: options.quiet,
        background: mode.background,
        quiet_fail: options.quiet_fail,
        implicit_iuse: profile_implicit_iuse(options),
    };
    // The up-front `pkg_pretend` pass runs even at `-j1`, one entry at a
    // time with each block replayed before the next starts, before any
    // build -- like the `-jN` scheduler above. Without `--keep-going` a
    // failure aborts before anything builds; with it the failed entries
    // and their dependents are dropped and the rest merges.
    // Portage: _emerge/Scheduler.py, _run_pkg_pretend
    let pretend_failures = {
        let stdout = std::io::stdout();
        let mut replay = stdout.lock();
        let wrapped: Vec<SourcePretendEntry<'_>> = entries
            .iter()
            .map(|entry| SourcePretendEntry {
                entry,
                repos,
                root,
                portage_tmpdir,
                options,
            })
            .collect();
        run_pretend_pass(RunPretendPassArgs {
            entries: &wrapped,
            jobs,
            replay: &mut replay,
        })
    };
    let loop_failures = if keep_going && !pretend_failures.is_empty() {
        pretend_failures
    } else {
        if finish_failed_pretend(FinishFailedPretendArgs {
            report: &report,
            entries,
            failures: pretend_failures,
            keep_going,
        })? {
            return Ok(MergePassReport::default());
        }
        Vec::new()
    };
    run_merge_loop_after_pretend(
        entries,
        keep_going,
        &report,
        &loop_failures,
        |_, entry, entry_progress| {
            // An `IDEPEND` dep merges into the running root, like Portage.
            let entry_root = entry_merge_root(entry, root);
            let root = entry_root.as_path();
            if is_uninstall(entry) {
                return run_uninstall_entry(RunUninstallEntryArgs {
                    entry,
                    root,
                    portage_tmpdir,
                    options,
                });
            }
            let engine = crate::merge_engines::SourceEngine {
                repos,
                root,
                portage_tmpdir,
                options,
                buildpkg,
                buildpkg_exclude,
                display: &display,
                // The up-front pass above already replayed `pretend`.
                skip_pretend: true,
            };
            let bp = buildpkg.filter(|opts| {
                entry_buildpkg_wanted(entry, repos, buildpkg_exclude, opts.buildpkg_live)
            });
            if capture_log && scheduler_needs_build(entry) {
                // The captured serial split is background by construction, so
                // these are the serial-background `>>> Jobs:` events around
                // the same halves the `-jN` scheduler runs.
                display.job_started();
                observe_task_started(entry, root, false, true);
                let build_result = build_one_source_entry(BuildOneSourceEntryArgs {
                    entry,
                    repos,
                    root,
                    portage_tmpdir,
                    options,
                    buildpkg: bp,
                    capture_log: true,
                    progress: entry_progress,
                    display: &display,
                    // The up-front pass above already replayed `pretend`:
                    // the build starts at `setup`.
                    skip_pretend: true,
                });
                if let Some(cpv) = event_cpv(entry) {
                    let log = source_paths_for(options, entry, portage_tmpdir).map(|p| p.log);
                    finish_build(&cpv, log.as_deref(), &display);
                }
                let path = match build_result {
                    Ok(path) => {
                        display.build_finished();
                        observe_task_built(entry, root);
                        path
                    }
                    Err(e) => {
                        display.job_failed();
                        display.build_finished();
                        observe_task_done(entry, root, false, true);
                        return Err(e);
                    }
                };
                if let Err(e) = merge_one_built_entry(MergeOneBuiltEntryArgs {
                    entry,
                    repos,
                    ebuild_path: &path,
                    root,
                    portage_tmpdir,
                    options,
                    progress: entry_progress,
                    display: &display,
                }) {
                    display.job_failed();
                    observe_task_done(entry, root, false, true);
                    return Err(e);
                }
                display.merge_finished();
                observe_task_done(entry, root, true, true);
                Ok(())
            } else {
                merge_serial_entry(&engine, entry, entry_progress)
            }
        },
    )
}

/// One entry through the director's source engine, with the `pkg_start` /
/// `pkg_done` pair around it.
///
/// The fused serial loop has no `ObservedRun`; the getbinpkg loop that calls
/// the same engine supplies the pair through its own `ObservedRun`, so the
/// pair cannot live inside the engine.
fn merge_serial_entry(
    engine: &crate::merge_engines::SourceEngine<'_>,
    entry: &GraphEntry,
    progress: mrg_director::MergeProgress,
) -> Result<(), String> {
    if !scheduler_needs_build(entry) {
        return engine.merge_entry(entry, progress);
    }
    let Some(cpv) = event_cpv(entry) else {
        return engine.merge_entry(entry, progress);
    };
    crate::events::task_started(&cpv);
    let result = engine.merge_entry(entry, progress);
    crate::events::pkg_done(&cpv, result.is_ok());
    result
}

/// The shared per-entry loop for `run_source_merge` /
/// `emerge_getbinpkg::run_merge_plan`. Without `keep_going` stops at the
/// first failure. With `--keep-going` records the failure, re-plans like
/// Portage's resume pass (the entries that (transitively) require the failed
/// one are dropped with a notice, the progress counter restarts over what is
/// left) and merges the rest. Every failure is reported through `report`.
/// An `Uninstall` row is skipped when a package it follows failed or was
/// dropped, and its own failure drops nothing.
/// A postinst failure needs no re-plan: its merge landed, so dependents
/// stay satisfiable and simply continue (still under a restarted counter,
/// like Portage's resumed pass).
// Portage: Scheduler.py, _merge (resume loop), _calc_resume_list
pub(crate) fn run_merge_loop<F>(
    entries: &[GraphEntry],
    keep_going: bool,
    report: &FailReport<'_>,
    merge_one: F,
) -> Result<MergePassReport, MergePassError>
where
    F: FnMut(usize, &GraphEntry, mrg_director::MergeProgress) -> Result<(), String>,
{
    run_merge_loop_with_pretend(entries, keep_going, report, &[], merge_one)
}

/// The merge loop after the up-front `pkg_pretend` pass recorded
/// `pretend_failures` under `--keep-going`: those rows are reported as
/// failed once before the loop, their dependents are dropped, and the
/// rest merges. With no failures it is [`run_merge_loop`] unchanged.
pub(crate) fn run_merge_loop_after_pretend<F>(
    entries: &[GraphEntry],
    keep_going: bool,
    report: &FailReport<'_>,
    pretend_failures: &[(usize, String)],
    merge_one: F,
) -> Result<MergePassReport, MergePassError>
where
    F: FnMut(usize, &GraphEntry, mrg_director::MergeProgress) -> Result<(), String>,
{
    run_merge_loop_with_pretend(entries, keep_going, report, pretend_failures, merge_one)
}

fn run_merge_loop_with_pretend<F>(
    entries: &[GraphEntry],
    keep_going: bool,
    report: &FailReport<'_>,
    pretend_failures: &[(usize, String)],
    mut merge_one: F,
) -> Result<MergePassReport, MergePassError>
where
    F: FnMut(usize, &GraphEntry, mrg_director::MergeProgress) -> Result<(), String>,
{
    // cp -> the cps that depend on it (the union of each entry's own
    // `required_by`: a `--cycle-break` cp has two rows).
    let mut dependents: HashMap<(String, String), Vec<(String, String)>> = HashMap::new();
    for e in entries {
        let bucket = dependents
            .entry((e.category.clone(), e.package.clone()))
            .or_default();
        for owner in &e.required_by {
            if !bucket.contains(owner) {
                bucket.push(owner.clone());
            }
        }
    }
    let cp_of = |e: &GraphEntry| (e.category.clone(), e.package.clone());
    // Only merging rows can be dropped or pass a failure on: an installed row
    // keeps its old copy (see `scheduler_skip_dependents`).
    let merging: HashSet<(String, String)> = entries
        .iter()
        .filter(|e| entry_counts_toward_progress(e))
        .map(cp_of)
        .collect();
    let by_cp: HashMap<(String, String), &GraphEntry> =
        entries.iter().map(|e| (cp_of(e), e)).collect();

    let mut ledger = Ledger::default();
    let mut unreported: Vec<String> = Vec::new();
    let mut pass_report = MergePassReport::default();
    let mut pending_rebuilds = PendingRebuilds::default();
    // cps that failed or were dropped, and the dropped ones already announced.
    let mut gone: HashSet<(String, String)> = HashSet::new();
    let mut pending: Vec<usize> = (0..entries.len()).collect();
    let mut progress = merge_progress_map(entries);
    let mut pos = 0;
    if !pretend_failures.is_empty() {
        let mut failed_cps = Vec::new();
        for (idx, e) in pretend_failures {
            if !ledger.failed(report, &entries[*idx], e) {
                unreported.push(e.clone());
            }
            failed_cps.push(cp_of(&entries[*idx]));
        }
        if keep_going {
            let rest: Vec<usize> = (0..entries.len())
                .filter(|&i| !failed_cps.contains(&cp_of(&entries[i])))
                .collect();
            if rest.is_empty() {
                pending.clear();
            } else {
                pending = replan_after_failures(ReplanAfterFailuresArgs {
                    entries,
                    pending: &rest,
                    failed: &failed_cps,
                    dependents: &dependents,
                    merging: &merging,
                    by_cp: &by_cp,
                    report,
                    ledger: &mut ledger,
                    gone: &mut gone,
                    progress: &mut progress,
                    pass_report: &mut pass_report,
                });
            }
        }
    }
    while pos < pending.len() {
        let idx = pending[pos];
        let entry = &entries[idx];
        if uninstall_waits_on_gone(entry, |cp| gone.contains(cp)) {
            pos += 1;
            continue;
        }
        let Err(e) = merge_one(idx, entry, progress[idx]) else {
            pending_rebuilds.note_completed(entry);
            if let Some(cpv) = resume_cpv(entry) {
                // Each successful merge removes its own package from the
                // up-front-saved resume list, so a SIGKILL leaves exactly the
                // tail for `--resume`.
                crate::mtimedb::remove_merged_entry_with_cycle_break(
                    report.root,
                    &cpv,
                    entry.cycle_use_changes.as_deref(),
                );
            }
            pos += 1;
            continue;
        };
        let postinst = is_postinst_failure(&e);
        if postinst {
            pending_rebuilds.note_completed(entry);
            // The merge landed (Portage removes it from the in-memory
            // mergelist but drops no dependents: their requirement is
            // satisfied by the live vdb entry).
            // Portage: Scheduler.py, _do_merge_exit / _calc_resume_list
            pass_report.postinst_failed.push(cp_of(entry));
        }
        if !ledger.failed(report, entry, &e) {
            unreported.push(e);
        }
        if !keep_going {
            break;
        }
        if is_uninstall(entry) {
            // A failed unmerge leaves the package installed: nothing that
            // follows depends on its removal.
            pos += 1;
            continue;
        }
        let rest = &pending[pos + 1..];
        if rest.is_empty() {
            break;
        }
        let failed = if postinst {
            Vec::new()
        } else {
            vec![cp_of(entry)]
        };
        let survivors = replan_after_failures(ReplanAfterFailuresArgs {
            entries,
            pending: rest,
            failed: &failed,
            dependents: &dependents,
            merging: &merging,
            by_cp: &by_cp,
            report,
            ledger: &mut ledger,
            gone: &mut gone,
            progress: &mut progress,
            pass_report: &mut pass_report,
        });
        pending = survivors;
        pos = 0;
    }
    let first = (!unreported.is_empty()).then(|| unreported.join("\n"));
    let result = match ledger.finish(report, keep_going, first) {
        Ok(()) => Ok(pass_report),
        Err(message) => Err(MergePassError {
            message,
            report: pass_report,
        }),
    };
    pending_rebuilds.warn_pending();
    result
}

/// Arguments of [`replan_after_failures`].
struct ReplanAfterFailuresArgs<'a, 'b> {
    entries: &'a [GraphEntry],
    pending: &'a [usize],
    failed: &'a [(String, String)],
    dependents: &'a HashMap<(String, String), Vec<(String, String)>>,
    merging: &'a HashSet<(String, String)>,
    by_cp: &'a HashMap<(String, String), &'a GraphEntry>,
    report: &'a FailReport<'b>,
    ledger: &'a mut Ledger,
    gone: &'a mut HashSet<(String, String)>,
    progress: &'a mut [mrg_director::MergeProgress],
    pass_report: &'a mut MergePassReport,
}

/// Drop every dependent of `failed` (and anything blocked by the loss)
/// from `pending`, announce the drops, and restart the progress counter
/// over the survivors.
// Portage: Scheduler.py, _calc_resume_list
fn replan_after_failures(args: ReplanAfterFailuresArgs<'_, '_>) -> Vec<usize> {
    let ReplanAfterFailuresArgs {
        entries,
        pending,
        failed,
        dependents,
        merging,
        by_cp,
        report,
        ledger,
        gone,
        progress,
        pass_report,
    } = args;
    let cp_of = |e: &GraphEntry| (e.category.clone(), e.package.clone());
    let mut dropped_cps: HashSet<(String, String)> = HashSet::new();
    let mut blocked: HashMap<(String, String), String> = HashMap::new();
    for cp in failed {
        gone.insert(cp.clone());
    }
    let mut queue: Vec<(String, String)> = failed.to_vec();
    while let Some(x) = queue.pop() {
        for p in dependents.get(&x).into_iter().flatten() {
            let met = by_cp.get(p).is_some_and(|dep| {
                met_by_installed_copy(dep, &x, report.root, &report.implicit_iuse)
            });
            if merging.contains(p) && !met && gone.insert(p.clone()) {
                dropped_cps.insert(p.clone());
                queue.push(p.clone());
            }
        }
        if !queue.is_empty() {
            continue;
        }
        // Nothing left to follow: what the lost packages blocked.
        for &i in pending {
            let e = &entries[i];
            let cp = cp_of(e);
            if !merging.contains(&cp) || gone.contains(&cp) {
                continue;
            }
            if let Some(b) = blocker_left_standing(e, entries, |cp| gone.contains(cp)) {
                blocked.insert(cp.clone(), blocked_cpv(b));
                gone.insert(cp.clone());
                dropped_cps.insert(cp.clone());
                queue.push(cp);
            }
        }
    }
    ledger.resuming(report.quiet);
    pass_report.resumed = true;
    let mut survivors = Vec::new();
    for &i in pending {
        let e = &entries[i];
        if let Some(blocked) = blocked.get(&cp_of(e)) {
            ledger.blocked(report, e, blocked);
        } else if dropped_cps.contains(&cp_of(e)) {
            let atoms: Vec<String> = {
                let mut atoms: Vec<String> =
                    gone.iter().flat_map(|cp| atoms_requiring(e, cp)).collect();
                atoms.sort();
                atoms.dedup();
                atoms
            };
            ledger.dropped(report, e, &atoms);
        } else if !gone.contains(&cp_of(e)) {
            survivors.push(i);
        }
    }
    // The counter restarts over what is left.
    let remaining: Vec<GraphEntry> = survivors.iter().map(|&i| entries[i].clone()).collect();
    for (k, m) in merge_progress_map(&remaining).into_iter().enumerate() {
        progress[survivors[k]] = m;
    }
    resave_resume_list(report.root, &survivors, entries);
    survivors
}

/// Re-save the resume list for a resumed `--keep-going` pass: the failed
/// entry is gone (attempted), the survivors stay replayable. Reads the
/// up-front save's favorites and options back so only the mergelist is
/// replaced. A pass with nothing left keeps the per-merge shrink's tail.
// Portage: Scheduler.py, _merge (resume loop), _save_resume_list
pub(crate) fn resave_resume_list(root: &Path, survivors: &[usize], entries: &[GraphEntry]) {
    if survivors.is_empty() {
        return;
    }
    let Some((favorites, _, opts)) = crate::mtimedb::read_resume_list(root) else {
        return;
    };
    let mergelist: Vec<crate::mtimedb::ResumeCpv> = survivors
        .iter()
        .filter_map(|&i| resume_cpv(&entries[i]))
        .collect();
    let fav_refs: Vec<&str> = favorites.iter().map(String::as_str).collect();
    let marks = marks_in(&crate::mtimedb::read_resume_bootstrap(root), &mergelist);
    let cycle_break = cycle_break_marks_for_indices(root, entries, survivors);
    let _ = crate::mtimedb::write_resume_list_full(
        root,
        &fav_refs,
        &mergelist,
        &opts,
        &marks,
        &cycle_break,
        &crate::mtimedb::read_resume_planned_removals(root),
        &crate::mtimedb::read_resume_binpkgs(root),
    );
}

/// Arguments of [`merge_one_source_entry`].
pub(crate) struct MergeOneSourceEntryArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a ebuild_merge::MergeOptions,
    pub(crate) buildpkg: Option<&'a ebuild_package::PackageOptions>,
    pub(crate) progress: mrg_director::MergeProgress,
    pub(crate) display: &'a StatusDisplay,
    /// The up-front `pkg_pretend` pass already ran it (serial `-j1` now
    /// runs the same pass as the `-jN` scheduler): start at `setup`.
    /// Portage: _emerge/Scheduler.py, _run_pkg_pretend
    pub(crate) skip_pretend: bool,
}

/// One entry of `run_source_merge`'s loop, also the `Source`-entry arm of
/// the mixed source+binary merge. `AlreadyInstalled` is a silent no-op; a
/// `Binary` entry is a hard error here.
pub(crate) fn merge_one_source_entry(args: MergeOneSourceEntryArgs<'_>) -> Result<(), String> {
    let MergeOneSourceEntryArgs {
        entry,
        repos,
        root,
        portage_tmpdir,
        options,
        buildpkg,
        progress,
        display,
        skip_pretend,
    } = args;
    let cp = format!("{}/{}", entry.category, entry.package);
    let version = match &entry.outcome {
        // A blocker-removal task is not a merge; skipped like an
        // installed no-op.
        PretendOutcome::AlreadyInstalled { .. } | PretendOutcome::Uninstall { .. } => {
            return Ok(());
        }
        PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
            version.clone()
        }
        PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to.clone(),
        PretendOutcome::NoVisibleCandidate => {
            return Err(format!("{cp}: no visible ebuild to merge"));
        }
    };
    if entry.source == CandidateSource::Binary {
        return Err(format!(
            "{cp}-{version}: resolved to a binary package -- pass `--getbinpkg` \
             for a mixed source+binary merge, or `--getbinpkgonly` for binary-only"
        ));
    }

    let Some(candidate) = locate_candidate(repos, &entry.category, &entry.package, &version) else {
        return Err(format!(
            "{cp}-{version}: could not locate its own ebuild file \
             (repo layout changed since resolution?)"
        ));
    };
    let path = ebuild_path(&candidate, &entry.category, &entry.package, &version);

    // The per-package line.
    let color = progress_color();
    let cpv_full = format!("{cp}-{version}");
    crate::emerge_build::note_build_started(&cpv_full);
    crate::events::pkg_start(progress.cur, progress.max, &cpv_full, false);
    display.status(&emerging_line(entry, &version, progress, root, &color));
    crate::emerge_build::merge_started(progress, &cpv_full, root);
    if buildpkg.is_some() {
        println!(">>> Building package for {cpv_full}...");
    }
    let mut per_entry = options.clone();
    // This entry's resolved `USE`, so `use()` in the phases sees the flags.
    per_entry.build_env = entry_build_env(options, entry, repos);
    per_entry.cycle_break_transient = entry.cycle_use_changes.is_some();
    if let Some((protect, mask)) = reloaded_config_protect(options) {
        per_entry.config_protect = protect;
        per_entry.config_protect_mask = mask;
    }
    // This entry's gates read the per-entry folded list; `None` (no match)
    // keeps the run-wide value.
    if let Some(features) = entry_resolved_features(
        options,
        entry,
        &std::env::var("FEATURES").unwrap_or_default(),
    ) {
        per_entry.set_resolved_features(&features);
    }
    // This entry's build directories live under the matched value, so the
    // pre-clean and the merge below share the resolved root.
    let base_tmpdir = portage_tmpdir;
    let entry_tmpdir = entry_portage_tmpdir(options, entry, &version, portage_tmpdir)?;
    let portage_tmpdir = entry_tmpdir.as_path();
    // Held from the pre-clean to the post-merge clean.
    let _builddir_lock = BuildDirLock::acquire(&builddir_path(portage_tmpdir, entry, &version))?;
    // The `clean` phase runs before every build, unconditionally (`noclean`
    // only skips the *post*-merge clean). Without it a stale `.installed`
    // marker or an already-prepared image from an earlier build in the same
    // `${PORTAGE_BUILDDIR}` would silently skip `install`.
    // Portage: EbuildBuild.py, _start_pre_clean
    let clean_status = ebuild_phases::run_clean(ebuild_phases::RunCleanArgs {
        ebuild_path: &path,
        root,
        portage_tmpdir,
        build_env: &per_entry.build_env,
        debug: per_entry.debug,
        config_root: &per_entry.config_root,
        shell: per_entry.shell,
        log_file: ebuild_phases::PhaseLog::capture(per_entry.log_file.as_deref()),
    })?;
    if clean_status != 0 {
        return Err(format!("{cp}-{version}: clean failed ({clean_status})"));
    }
    // GLEP 74 tree verification for source builds, the same guard the
    // parallel scheduler runs: with `digest` in the entry's resolved
    // `FEATURES` the Manifest is rewritten from disk first. A package
    // directory that fails its Manifest stops with rc 1 before any
    // build phase runs. Binary merges never pass this funnel (no
    // package directory).
    if let Err(tree) = crate::manifest_check::check_source_build(crate::ebuild_digest::DigestArgs {
        ebuild_path: &path,
        portage_tmpdir,
        distdir: &per_entry.distdir,
        root,
        config_root: &per_entry.config_root,
        features: &per_entry.features,
        shell: per_entry.shell,
        debug: per_entry.debug,
    }) {
        return Err(format!("{cp}-{version}: {tree}"));
    }
    // `Installing` prints from `run_merge`'s pre-merge hook, after the build
    // phase output and before the vdb merge; a failed build never reaches
    // the hook, so no `Installing` prints for it.
    let installing = installing_line(entry, &version, progress, root, &color);
    let build_done = std::cell::Cell::new(false);
    let build_summary_logged = std::cell::Cell::new(false);
    let log_path = build_log_path(
        portage_tmpdir,
        &entry.category,
        &entry.package,
        &version,
        &resolved_features(&per_entry),
    );
    let t_dir = portage_tmpdir
        .join("portage")
        .join(&entry.category)
        .join(format!("{}-{version}", entry.package))
        .join("temp");
    let install_log = std::cell::RefCell::new(log_path.clone());
    let finish_build_once = || {
        if !build_summary_logged.replace(true) {
            finish_build(&cpv_full, Some(&log_path), display);
        }
    };
    let print_installing = || {
        if let Some(real) = crate::elog::echo_logfile_for(&t_dir) {
            *install_log.borrow_mut() = PathBuf::from(real);
        }
        finish_build_once();
        build_done.set(true);
        display.status(&installing);
    };
    let run_build_and_merge = || {
        ebuild_merge::run_merge_with_hook(ebuild_merge::RunMergeWithHookArgs {
            ebuild_path: &path,
            root,
            portage_tmpdir,
            options: &per_entry,
            buildpkg,
            before_merge: Some(&print_installing as &dyn Fn()),
            skip_pretend,
        })
    };
    let mut outcome = match run_build_and_merge() {
        Ok(outcome) => outcome,
        Err(e) => {
            if build_done.get() {
                finish_install(&cpv_full, Some(install_log.borrow().as_path()), display);
            } else {
                finish_build_once();
            }
            return Err(e);
        }
    };
    // A build that failed before the merge hook may come from a stale
    // installed dependency: rebuild those and try once more, from a clean
    // build directory, as the parallel path does.
    if outcome.status != 0 && !build_done.get() {
        let healed = stale_heal::heal_stale_pins(
            &BuildOneSourceEntryArgs {
                entry,
                repos,
                root,
                portage_tmpdir: base_tmpdir,
                options,
                buildpkg,
                capture_log: false,
                progress,
                display,
                skip_pretend,
            },
            &format!("{cp}-{version}: build failed ({})", outcome.status),
        );
        if healed {
            let clean_status = ebuild_phases::run_clean(ebuild_phases::RunCleanArgs {
                ebuild_path: &path,
                root,
                portage_tmpdir,
                build_env: &per_entry.build_env,
                debug: per_entry.debug,
                config_root: &per_entry.config_root,
                shell: per_entry.shell,
                log_file: ebuild_phases::PhaseLog::capture(per_entry.log_file.as_deref()),
            })?;
            if clean_status != 0 {
                finish_build_once();
                return Err(format!("{cp}-{version}: clean failed ({clean_status})"));
            }
            outcome = match run_build_and_merge() {
                Ok(outcome) => outcome,
                Err(e) => {
                    if build_done.get() {
                        finish_install(&cpv_full, Some(install_log.borrow().as_path()), display);
                    } else {
                        finish_build_once();
                    }
                    return Err(e);
                }
            };
        }
    }
    let failed_half = if build_done.get() { "merge" } else { "build" };
    if !build_done.get() {
        finish_build_once();
    }
    if outcome.postinst_failed {
        // The merge landed (files and vdb entry are live): `>>> Completed`
        // prints like `PackageMerge._install_exit`, and the world record
        // below is skipped for this entry. The clean above was already
        // skipped by the merge itself (the `_postinst_failure` builddir
        // rule); the error carries the endgame wording.
        // Portage: _emerge/PackageMerge.py, _install_exit; vartree.py
        display.status(&completed_line(entry, &version, progress, root, &color));
        crate::emerge_build::merge_completed(progress, &cpv_full, root);
        finish_install(&cpv_full, Some(install_log.borrow().as_path()), display);
        return Err(postinst_failed_error(&cp, &version, outcome.status));
    }
    if outcome.status != 0 {
        finish_install(&cpv_full, Some(install_log.borrow().as_path()), display);
        return Err(format!(
            "{cp}-{version}: {failed_half} failed ({})",
            outcome.status
        ));
    }
    // The `Completed (N of M) cpv::repo` line.
    for line in &outcome.world_lines {
        display.status(line);
    }
    display.status(&completed_line(entry, &version, progress, root, &color));
    crate::emerge_build::merge_completed(progress, &cpv_full, root);
    finish_install(&cpv_full, Some(install_log.borrow().as_path()), display);
    Ok(())
}
