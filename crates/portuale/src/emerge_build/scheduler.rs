//! The parallel build scheduler (`--jobs`).

use crate::emerge_build::*;
use crate::portage_lock::BuildDirLock;
use portage_repo::{BlockerSatisfiedBy, dep_edge_satisfied_by_installed};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

/// Whether the space-separated `features` list holds `token`.
fn feature_in(features: &str, token: &str) -> bool {
    features.split_whitespace().any(|t| t == token)
}

/// The entry's resolved `FEATURES`: the last `FEATURES` value in its
/// build environment, else the run-wide `options.features`. The source
/// build funnel and the up-front pretend pass must read the same list.
pub(crate) fn entry_features<'a>(
    build_env: &'a [(String, String)],
    options: &'a ebuild_merge::MergeOptions,
) -> &'a str {
    build_env
        .iter()
        .rev()
        .find(|(key, _)| key == "FEATURES")
        .map(|(_, value)| value.as_str())
        .unwrap_or(&options.features)
}

/// Arguments of [`build_one_source_entry`].
#[derive(Clone, Copy)]
pub(crate) struct BuildOneSourceEntryArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a ebuild_merge::MergeOptions,
    pub(crate) buildpkg: Option<&'a ebuild_package::PackageOptions>,
    pub(crate) capture_log: bool,
    pub(crate) progress: mrg_director::MergeProgress,
    pub(crate) display: &'a StatusDisplay,
    /// The up-front `pkg_pretend` pass already ran: start at `setup`.
    pub(crate) skip_pretend: bool,
}

/// The `install` phase chain and any `--buildpkg` binpkg for one source
/// entry, without the vdb merge. Returns the located ebuild path for
/// `merge_one_built_entry` to reuse. Safe to run from a scheduler worker
/// thread: every build gets its own `${PORTAGE_BUILDDIR}` and the
/// environment is passed explicitly. With `capture_log` the `install`
/// output goes to `${T}/build.log`, whose tail is folded into the error
/// on failure.
// Portage: EbuildBuild.py, EbuildBuild; EbuildBinpkg.py, EbuildBinpkg
pub(crate) fn build_one_source_entry(args: BuildOneSourceEntryArgs<'_>) -> Result<PathBuf, String> {
    match build_source_attempt(&args) {
        // A failed build phase may come from a stale installed dependency:
        // rebuild those and try once more. Setup errors (clean, Manifest) do not.
        Err(e) if e.contains(": build failed (") && stale_heal::heal_stale_pins(&args, &e) => {
            build_source_attempt(&args)
        }
        other => other,
    }
}

/// One build of a source entry, without the stale-dependency heal.
pub(crate) fn build_source_attempt(args: &BuildOneSourceEntryArgs<'_>) -> Result<PathBuf, String> {
    let BuildOneSourceEntryArgs {
        entry,
        repos,
        root,
        portage_tmpdir,
        options,
        buildpkg,
        capture_log,
        progress,
        display,
        skip_pretend,
    } = *args;
    let (cp, version) = scheduler_cp_version(entry)?;
    let Some(candidate) = locate_candidate(repos, &entry.category, &entry.package, &version) else {
        return Err(format!(
            "{cp}-{version}: could not locate its own ebuild file \
             (repo layout changed since resolution?)"
        ));
    };
    let path = ebuild_path(&candidate, &entry.category, &entry.package, &version);
    // The build half prints the per-package line when the build starts.
    let color = progress_color();
    let cpv = format!("{cp}-{version}");
    crate::events::pkg_start(progress.cur, progress.max, &cpv, false);
    display.status(&emerging_line(entry, &version, progress, root, &color));
    crate::emerge_build::merge_started(progress, &cpv, root);
    let entry_tmpdir = entry_portage_tmpdir(options, entry, &version, portage_tmpdir)?;
    let portage_tmpdir = entry_tmpdir.as_path();

    // A captured parallel build runs through `bash`, whose stdout+stderr
    // redirect to `build.log` cleanly at the OS level.
    let shell = if capture_log {
        ebuild_phases::ShellBackend::Bash
    } else {
        options.shell
    };
    let build_env = entry_build_env(options, entry, repos);
    // The `clean` phase runs before every build, unconditionally.
    let clean_status = ebuild_phases::run_clean(ebuild_phases::RunCleanArgs {
        ebuild_path: &path,
        root,
        portage_tmpdir,
        build_env: &build_env,
        debug: options.debug,
        config_root: &options.config_root,
        shell,
        // `clean` wipes the build directory, `${T}/build.log` link and `.logid`
        // included, so it cannot log into them.
        log_file: ebuild_phases::PhaseLog::Inherit,
    })?;
    if clean_status != 0 {
        return Err(format!("{cp}-{version}: clean failed ({clean_status})"));
    }
    // After `clean`, which removes the link and the `.logid` stamp.
    let log_path = capture_log.then(|| {
        build_log_path(
            portage_tmpdir,
            &entry.category,
            &entry.package,
            &version,
            &resolved_features(options),
        )
    });
    if let Some(lp) = &log_path {
        // Truncate, don't delete: with `PORTAGE_LOGDIR` set `lp` is a
        // symlink, and deleting it would strand the new log in `${T}`.
        // `set_len(0)` follows the link to the file.
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(lp) {
            let _ = f.set_len(0);
        }
    }
    // GLEP 74 tree verification for source builds: a package directory
    // that fails its Manifest stops with rc 1 before any build phase
    // runs. With `digest` in the entry's resolved `FEATURES` the
    // Manifest is rewritten from disk first (the same refresh the
    // `ebuild` applet runs). Binary merges never pass this funnel (no
    // package directory).
    let digest_features = entry_features(&build_env, options);
    if let Err(tree) = crate::manifest_check::check_source_build(crate::ebuild_digest::DigestArgs {
        ebuild_path: &path,
        portage_tmpdir,
        distdir: &options.distdir,
        root,
        config_root: &options.config_root,
        features: digest_features,
        shell,
        debug: options.debug,
    }) {
        return Err(format!("{cp}-{version}: {tree}"));
    }
    let status = ebuild_phases::run_commands_logged(ebuild_phases::RunCommandsLoggedArgs {
        ebuild_path: &path,
        commands: &["install"],
        root,
        portage_tmpdir,
        distdir: &options.distdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell,
        log_file: ebuild_phases::PhaseLog::capture(log_path.as_deref()),
        build_env: &build_env,
        // Same merge-path `EbuildExecuter` skip as the serial merge
        // above; the background capture only decides
        // where the phases that do run are logged.
        // Portage: _emerge/EbuildExecuter.py, _can_skip_source_phases
        skip_noop_src_phases: true,
        // Set once the up-front `pkg_pretend` pass has replayed this
        // entry's output: the build starts at `setup`.
        skip_pretend,
    })?;
    if status != 0 {
        // With `fail-clean` a failed build removes its directory; without
        // it the directory stays for inspection. The log lives in
        // `PORTAGE_LOGDIR` when one is set, so it survives the clean.
        let features = entry_features(&build_env, options);
        if feature_in(features, "fail-clean") && !feature_in(features, "noclean") {
            if let Ok(env) = ebuild_phases::compute_environment(&path, portage_tmpdir) {
                crate::ebuild_merge::elog_before_fail_clean(
                    format!("{cp}-{version}"),
                    entry_cpv_slot(entry, &version),
                    env.t(),
                    root,
                    feature_in(features, "split-elog"),
                );
            }
            let _ = ebuild_phases::run_clean(ebuild_phases::RunCleanArgs {
                ebuild_path: &path,
                root,
                portage_tmpdir,
                build_env: &build_env,
                debug: options.debug,
                config_root: &options.config_root,
                shell,
                log_file: ebuild_phases::PhaseLog::Inherit,
            });
        }
        return Err(format!("{cp}-{version}: build failed ({status})"));
    }
    if let Some(package_options) = buildpkg {
        println!(">>> Building package for {cp}-{version}...");
        // The binpkg's `USE` field is the same resolved flag set the
        // `install` phase just ran with, reused verbatim so the two can
        // never drift apart.
        let use_flags = build_env
            .iter()
            .find(|(k, _)| k == "USE")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        // Re-derive the binpkg-affecting tokens from the per-entry folded
        // list; `None` (no match) keeps the already-resolved value.
        let mut per_entry_package_options = package_options.clone();
        let per_entry_features = entry_resolved_features(
            options,
            entry,
            &std::env::var("FEATURES").unwrap_or_default(),
        );
        if let Some(features) = &per_entry_features {
            per_entry_package_options.set_resolved_features(features);
        }
        // The layout stays run-wide; the `BUILD_ID` export follows this
        // entry's own token.
        let per_entry_binpkg_multi_instance = per_entry_features
            .as_deref()
            .map(|features| {
                features
                    .split_whitespace()
                    .any(|t| t == "binpkg-multi-instance")
            })
            .unwrap_or(per_entry_package_options.binpkg_multi_instance);
        let status =
            ebuild_package::package_after_install(ebuild_package::PackageAfterInstallArgs {
                ebuild_path: &path,
                root,
                portage_tmpdir,
                options: &per_entry_package_options,
                use_flags,
                per_entry_binpkg_multi_instance,
                captured_log: log_path.as_deref(),
            })?;
        if status != 0 {
            return Err(format!("{cp}-{version}: binpkg build failed ({status})"));
        }
    }
    Ok(path)
}

/// A finished build and the hold on its directory, kept until it has merged.
pub(crate) struct Built {
    path: PathBuf,
    _builddir: Option<BuildDirLock>,
}

/// Arguments of [`merge_one_built_entry`].
pub(crate) struct MergeOneBuiltEntryArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) ebuild_path: &'a Path,
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a ebuild_merge::MergeOptions,
    pub(crate) progress: mrg_director::MergeProgress,
    pub(crate) display: &'a StatusDisplay,
}

/// The vdb merge for a source entry whose `install` phase already ran.
/// Always serialized; only the build above runs in parallel. Reuses
/// `run_qmerge` (same-slot replace of an upgraded/reinstalled version
/// included).
pub(crate) fn merge_one_built_entry(args: MergeOneBuiltEntryArgs<'_>) -> Result<(), String> {
    let MergeOneBuiltEntryArgs {
        entry,
        repos,
        ebuild_path,
        root,
        portage_tmpdir,
        options,
        progress,
        display,
    } = args;
    let (cp, version) = scheduler_cp_version(entry)?;
    // `pkg_preinst`/`pkg_postinst` see this entry's resolved `USE` too.
    let mut per_entry = options.clone();
    per_entry.build_env = entry_build_env(options, entry, repos);
    per_entry.cycle_break_transient = entry.cycle_use_changes.is_some();
    if let Some((protect, mask)) = reloaded_config_protect(options) {
        per_entry.config_protect = protect;
        per_entry.config_protect_mask = mask;
    }
    // The merge half's gates read the per-entry folded list, not the
    // run-wide one; `None` (no match) keeps the run-wide value.
    if let Some(features) = entry_resolved_features(
        options,
        entry,
        &std::env::var("FEATURES").unwrap_or_default(),
    ) {
        per_entry.set_resolved_features(&features);
    }
    // The merge half runs under the same resolved root the build half
    // used (resolved again here to keep the `portage_tmpdir` contract).
    let entry_tmpdir = entry_portage_tmpdir(options, entry, &version, portage_tmpdir)?;
    let portage_tmpdir = entry_tmpdir.as_path();
    // Only reached once the build half captured `install` output here, so
    // `pkg_preinst`/`pkg_postinst` output appends to the same continuous log.
    per_entry.log_file = Some(build_log_path(
        portage_tmpdir,
        &entry.category,
        &entry.package,
        &version,
        &resolved_features(options),
    ));
    // The merge half prints its per-package line before the serialized
    // vdb merge.
    let color = progress_color();
    display.status(&installing_line(entry, &version, progress, root, &color));
    let cpv = format!("{cp}-{version}");
    let t_dir = portage_tmpdir
        .join("portage")
        .join(&entry.category)
        .join(format!("{}-{version}", entry.package))
        .join("temp");
    let install_log = crate::elog::echo_logfile_for(&t_dir)
        .map(PathBuf::from)
        .or_else(|| per_entry.log_file.clone());
    let outcome = match ebuild_merge::run_qmerge(ebuild_path, root, portage_tmpdir, &per_entry) {
        Ok(outcome) => outcome,
        Err(e) => {
            finish_install(&cpv, install_log.as_deref(), display);
            return Err(e);
        }
    };
    if outcome.postinst_failed {
        // The merge landed: `>>> Completed` prints like
        // `PackageMerge._install_exit`, and the world record and the
        // post-merge clean below are both skipped for this entry (the
        // `_postinst_failure` builddir rule).
        // Portage: _emerge/PackageMerge.py, _install_exit; vartree.py
        display.status(&completed_line(entry, &version, progress, root, &color));
        crate::emerge_build::merge_completed(progress, &cpv, root);
        finish_install(&cpv, install_log.as_deref(), display);
        return Err(postinst_failed_error(&cp, &version, outcome.status));
    }
    if outcome.status != 0 {
        finish_install(&cpv, install_log.as_deref(), display);
        return Err(format!("{cp}-{version}: merge failed ({})", outcome.status));
    }
    // The `clean` phase runs after a successful merge unless
    // `FEATURES=noclean`. `run_qmerge` itself deliberately does not clean
    // (`doebuild qmerge` implies noclean), so this is where the split gets
    // the post-merge behavior.
    if !ebuild_merge::feature_enabled(&per_entry, "noclean") {
        ebuild_phases::run_clean(ebuild_phases::RunCleanArgs {
            ebuild_path,
            root,
            portage_tmpdir,
            build_env: &per_entry.build_env,
            debug: per_entry.debug,
            config_root: &per_entry.config_root,
            shell: per_entry.shell,
            log_file: ebuild_phases::PhaseLog::capture(per_entry.log_file.as_deref()),
        })?;
    }
    // The `Completed (N of M) cpv::repo` line.
    for line in &outcome.world_lines {
        display.status(line);
    }
    display.status(&completed_line(entry, &version, progress, root, &color));
    crate::emerge_build::merge_completed(progress, &cpv, root);
    finish_install(&cpv, install_log.as_deref(), display);
    Ok(())
}

/// Holds the owner of a blocker behind the earlier row that replaces the
/// blocked version, so a failed replacement is known before the owner builds.
pub(crate) fn add_blocker_edges(
    entries: &[GraphEntry],
    cp_to_indices: &std::collections::HashMap<(String, String), Vec<usize>>,
    deps: &mut [std::collections::HashSet<usize>],
) {
    for (i, entry) in entries.iter().enumerate() {
        for blocker in &entry.blockers {
            let Some(BlockerSatisfiedBy::Replacement { cp, .. }) = &blocker.satisfied_by else {
                continue;
            };
            let earlier = cp_to_indices.get(cp).into_iter().flatten();
            deps[i].extend(earlier.copied().filter(|&j| j < i));
        }
    }
}

/// Arguments of [`scheduler_skip_dependents`].
pub(crate) struct SchedulerSkipDependentsArgs<'a, 'b> {
    pub(crate) idx: usize,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) cp_to_idx: &'a std::collections::HashMap<(String, String), usize>,
    pub(crate) report: &'a FailReport<'b>,
    pub(crate) skip: &'a mut std::collections::HashSet<usize>,
    pub(crate) skipped: &'a mut Vec<String>,
}

/// Marks every (transitive) dependent of `idx` as skipped.
///
/// Only rows that merge are followed. A plan from `@world` also holds every
/// installed package the deep walk touched; they keep their old copy, so they
/// neither drop nor pass the failure on (field case 2026-12-04T10:00:07:
/// through them one failed `openmp` reached 2066 of 2229 rows). A dependent
/// whose atoms the failed package's installed copy still meets stays too.
// Portage: Scheduler.py, _calc_resume_list
pub(crate) fn scheduler_skip_dependents(args: SchedulerSkipDependentsArgs<'_, '_>) {
    let SchedulerSkipDependentsArgs {
        idx,
        entries,
        cp_to_idx,
        report,
        skip,
        skipped,
    } = args;
    let mut queue = vec![idx];
    while let Some(x) = queue.pop() {
        let failed_cp = (entries[x].category.clone(), entries[x].package.clone());
        for r_cp in &entries[x].required_by {
            if let Some(&r_idx) = cp_to_idx.get(r_cp)
                && entry_counts_toward_progress(&entries[r_idx])
                && !met_by_installed_copy(
                    &entries[r_idx],
                    &failed_cp,
                    report.root,
                    &report.implicit_iuse,
                )
                && skip.insert(r_idx)
            {
                skipped.push(format!(
                    "{}/{}",
                    entries[r_idx].category, entries[r_idx].package
                ));
                queue.push(r_idx);
            }
        }
    }
}

/// Runs up to `jobs` package *builds* concurrently, dispatching a build
/// only once every dependency in the merge set is already merged, and
/// serializing the vdb merge step. `jobs == usize::MAX` (a bare `--jobs`)
/// means "as many as the graph allows".
///
/// The `--load-average` gate reads the 1-minute load average, or `0.0` when
/// unreadable (which disables the throttle rather than stalling).
pub(crate) fn system_loadavg_1min() -> f64 {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0.0)
}

/// Arguments of [`run_build_scheduler`].
pub(crate) struct RunBuildSchedulerArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a ebuild_merge::MergeOptions,
    pub(crate) keep_going: bool,
    pub(crate) buildpkg: Option<&'a ebuild_package::PackageOptions>,
    pub(crate) buildpkg_exclude: &'a [String],
    /// The `-jN` dispatch policy: a capped or uncapped scheduler is one
    /// caller-side value, never a loop change here.
    pub(crate) policy: &'a dyn mrg_director::SchedulerPolicy,
    /// The run's status display.
    pub(crate) display: &'a StatusDisplay,
}

/// Arguments of [`pretend_one_entry`].
pub(crate) struct PretendOneEntryArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a ebuild_merge::MergeOptions,
    pub(crate) log_path: &'a Path,
}

/// One entry's `pkg_pretend`, captured to `log_path`. Mirrors the build
/// half's setup (own tmpdir, own env, `clean` first) but runs only the
/// `pretend` chain: the build later starts at `setup`.
// Portage: _emerge/Scheduler.py, _run_pkg_pretend_one
pub(crate) fn pretend_one_entry(args: PretendOneEntryArgs<'_>) -> Result<(), String> {
    let PretendOneEntryArgs {
        entry,
        repos,
        root,
        portage_tmpdir,
        options,
        log_path,
    } = args;
    let (cp, version) = scheduler_cp_version(entry)?;
    let Some(candidate) = locate_candidate(repos, &entry.category, &entry.package, &version) else {
        return Err(format!(
            "{cp}-{version}: could not locate its own ebuild file \
             (repo layout changed since resolution?)"
        ));
    };
    let path = ebuild_path(&candidate, &entry.category, &entry.package, &version);
    let entry_tmpdir = entry_portage_tmpdir(options, entry, &version, portage_tmpdir)?;
    let portage_tmpdir = entry_tmpdir.as_path();
    let build_env = entry_build_env(options, entry, repos);
    // GLEP 74 before the phase chain: `pkg_pretend` is a function of the
    // ebuild, so an unverified tree must not be sourced. With `digest`
    // the build funnel refreshes the Manifest and checks afterwards, and
    // the pretend pass must not write the tree; leave that entry alone.
    if !crate::manifest_check::features_has_digest(entry_features(&build_env, options))
        && let Some(pkg_dir) = path.parent()
        && let Err(errors) =
            crate::manifest_check::check_tree_digests(pkg_dir, &pkg_dir.join("Manifest"))
    {
        let tree = errors
            .iter()
            .map(|error| error.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!("{cp}-{version}: {tree}"));
    }
    // An `IDEPEND` dep pretends in the running root, like it builds there.
    let entry_root = entry_merge_root(entry, root);
    let root = entry_root.as_path();
    // A captured pretend always has a log, so it runs through `bash` like
    // a captured build does.
    let shell = ebuild_phases::ShellBackend::Bash;
    let clean_status = ebuild_phases::run_clean(ebuild_phases::RunCleanArgs {
        ebuild_path: &path,
        root,
        portage_tmpdir,
        build_env: &build_env,
        debug: options.debug,
        config_root: &options.config_root,
        shell,
        log_file: ebuild_phases::PhaseLog::Capture(log_path),
    })?;
    if clean_status != 0 {
        return Err(format!("{cp}-{version}: clean failed ({clean_status})"));
    }
    let run = ebuild_phases::run_commands_logged(ebuild_phases::RunCommandsLoggedArgs {
        ebuild_path: &path,
        commands: &["pretend"],
        root,
        portage_tmpdir,
        distdir: &options.distdir,
        debug: options.debug,
        config_root: &options.config_root,
        shell,
        log_file: ebuild_phases::PhaseLog::Capture(log_path),
        build_env: &build_env,
        skip_noop_src_phases: false,
        skip_pretend: false,
    });
    let status = run?;
    if status != 0 {
        return Err(format!("{cp}-{version}: pkg_pretend failed ({status})"));
    }
    process_pretend_elog(PretendElogArgs {
        entry,
        version: &version,
        root,
        portage_tmpdir,
        options,
    });
    Ok(())
}

/// Arguments of [`process_pretend_elog`].
struct PretendElogArgs<'a> {
    entry: &'a GraphEntry,
    version: &'a str,
    root: &'a Path,
    portage_tmpdir: &'a Path,
    options: &'a ebuild_merge::MergeOptions,
}

/// Hands one entry's `pkg_pretend` `${T}/logging` to the elog modules, like
/// Portage's `_run_pkg_pretend_one` `finally` (`elog_process` before the
/// clean).
fn process_pretend_elog(args: PretendElogArgs<'_>) {
    let PretendElogArgs {
        entry,
        version,
        root,
        portage_tmpdir,
        options,
    } = args;
    let cpv = format!("{}/{}-{version}", entry.category, entry.package);
    let t_dir = portage_tmpdir
        .join("portage")
        .join(&entry.category)
        .join(format!("{}-{version}", entry.package))
        .join("temp");
    crate::elog::process_batch(crate::elog::ProcessBatchArgs {
        logdir: &crate::elog::logdir(root),
        root_display: &root.display().to_string(),
        items: &[crate::elog::ElogTarget::new(
            cpv,
            t_dir,
            Some(entry_cpv_slot(entry, version)),
        )],
        phases: None,
        split_elog: crate::ebuild_merge::feature_enabled(options, "split-elog"),
    });
}

/// Whether the up-front `pkg_pretend` pass must run for this entry: a
/// `New`/`Upgrade`/`Downgrade`/`Reinstall` from either source or binary.
/// `AlreadyInstalled`/`Uninstall`/`NoVisibleCandidate` never pretend.
/// Portage: Scheduler.py, `_pkg_needs_pretend` (the EAPI/`DEFINED_PHASES`
/// half is evaluated by the phase run itself for the hookless case... see
/// `source_entry_needs_pretend` for the source gate actually applied).
pub(crate) fn pretend_needs_run(entry: &GraphEntry) -> bool {
    matches!(
        entry.outcome,
        PretendOutcome::New { .. }
            | PretendOutcome::Reinstall { .. }
            | PretendOutcome::Upgrade { .. }
            | PretendOutcome::Downgrade { .. }
    )
}

/// Portage's `_pkg_needs_pretend` EAPI/`DEFINED_PHASES` half for a source
/// entry: EAPI 4+ with `pretend` in `DEFINED_PHASES` (read from the
/// md5-cache, the same rung `list_candidates` trusts). Fail-open: an
/// unlocatable ebuild or unreadable cache keeps the entry in the pass, so
/// `pretend_one_entry` reports the real error instead of silently
/// skipping. Without this gate the pass prints `>>> Running pre-merge
/// checks` (and runs `clean`) for entries Portage never pretends, which
/// breaks the serial status-line blanks pmtest pins for pretend-less
/// packages.
// Portage: _emerge/Scheduler.py, `_pkg_needs_pretend`
pub(crate) fn source_entry_needs_pretend(entry: &GraphEntry, repos: &[RepoConfig]) -> bool {
    let Some(version) = entry_version(entry) else {
        return false;
    };
    let candidates = match portage_repo::list_candidates(repos, &entry.category, &entry.package) {
        Ok(c) => c,
        Err(_) => return true,
    };
    let Some(candidate) = candidates
        .iter()
        .filter(|c| c.version == version)
        .max_by_key(|c| c.repo_priority)
        .cloned()
    else {
        return true;
    };
    let pf = format!("{}-{version}", entry.package);
    let meta = match portage_repo::repo_aux_metadata(&candidate.repo_location, &entry.category, &pf)
    {
        Ok(m) => m,
        Err(_) => return true,
    };
    let eapi_ok = !matches!(
        meta.get("EAPI").map(String::as_str),
        Some("0" | "1" | "2" | "3")
    );
    let pretend_defined = meta
        .get("DEFINED_PHASES")
        .is_some_and(|d| d.split_whitespace().any(|p| p == "pretend"));
    eapi_ok && pretend_defined
}

/// One source entry plus everything the pretend pass needs for it: the
/// gate's repos, the run's roots and the merge options.
pub(crate) struct SourcePretendEntry<'a> {
    pub entry: &'a GraphEntry,
    pub repos: &'a [RepoConfig],
    pub root: &'a Path,
    pub portage_tmpdir: &'a Path,
    pub options: &'a ebuild_merge::MergeOptions,
}

impl PretendEntry for SourcePretendEntry<'_> {
    fn entry(&self) -> &GraphEntry {
        self.entry
    }
    fn needs_pretend(&self) -> bool {
        scheduler_needs_build(self.entry) && source_entry_needs_pretend(self.entry, self.repos)
    }
    fn entry_tmpdir(&self) -> Result<PathBuf, String> {
        let Some(version) = self.version() else {
            return Err(format!(
                "{}/{}: no version to pretend",
                self.entry.category, self.entry.package
            ));
        };
        entry_portage_tmpdir(self.options, self.entry, version, self.portage_tmpdir)
    }

    fn run_pretend(&self) -> PretendRun {
        let (cp, version) = match scheduler_cp_version(self.entry) {
            Ok(found) => found,
            Err(e) => {
                return PretendRun {
                    log: None,
                    result: Err(e),
                };
            }
        };
        let t_base = match self.entry_tmpdir() {
            Ok(t_base) => t_base,
            Err(e) => {
                return PretendRun {
                    log: None,
                    result: Err(e),
                };
            }
        };
        run_staged_pretend(RunStagedPretendArgs {
            entry: self.entry,
            cp: &cp,
            version: &version,
            portage_tmpdir: self.portage_tmpdir,
            t_base: &t_base,
            run: &|staging| {
                pretend_one_entry(PretendOneEntryArgs {
                    entry: self.entry,
                    repos: self.repos,
                    root: self.root,
                    portage_tmpdir: self.portage_tmpdir,
                    options: self.options,
                    log_path: staging,
                })
            },
        })
    }
}

/// Arguments of [`land_built_entry`].
pub(crate) struct LandBuiltEntryArgs<'a> {
    pub(crate) idx: usize,
    pub(crate) path: &'a Path,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a ebuild_merge::MergeOptions,
    pub(crate) progress: &'a [mrg_director::MergeProgress],
    pub(crate) display: &'a StatusDisplay,
}

/// The serialized vdb merge for one finished build, on the main thread
/// while workers keep building. The caller already freed the build slot
/// (`build_finished` fires at build exit, queued or not). Returns the
/// failure, if any.
// Portage: _emerge/Scheduler.py, _build_exit
fn land_built_entry(args: LandBuiltEntryArgs<'_>) -> Option<(String, bool)> {
    let LandBuiltEntryArgs {
        idx,
        path,
        entries,
        repos,
        root,
        portage_tmpdir,
        options,
        progress,
        display,
    } = args;
    let entry = &entries[idx];
    let entry_progress = progress[idx];
    let entry_root = entry_merge_root(entry, root);
    let err = merge_one_built_entry(MergeOneBuiltEntryArgs {
        entry,
        repos,
        ebuild_path: path,
        root: &entry_root,
        portage_tmpdir,
        options,
        progress: entry_progress,
        display,
    })
    .err();
    if err.is_some() {
        // The build slot is already free, so only the `failed` event
        // fires here.
        display.job_failed();
        observe_task_done(&entries[idx], &entry_root, false, true);
    }
    err.map(|e| {
        let postinst = is_postinst_failure(&e);
        (e, postinst)
    })
}

/// Arguments of [`note_landed`].
pub(crate) struct NoteLandedArgs<'a, 'b> {
    pub(crate) idx: usize,
    pub(crate) failure: Option<(String, bool)>,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) deps: &'a [HashSet<usize>],
    pub(crate) wait_set: &'a HashSet<usize>,
    pub(crate) unsatisfied_system_deps: &'a mut BTreeSet<usize>,
    pub(crate) cp_to_idx: &'a HashMap<(String, String), usize>,
    pub(crate) root: &'a Path,
    pub(crate) system_gate_forced: bool,
    pub(crate) keep_going: bool,
    pub(crate) report: &'a FailReport<'b>,
    pub(crate) ledger: &'a mut Ledger,
    pub(crate) unreported: &'a mut Vec<String>,
    pub(crate) merged: &'a mut HashSet<usize>,
    pub(crate) skip: &'a mut HashSet<usize>,
    pub(crate) gone: &'a mut HashSet<usize>,
    pub(crate) pass_report: &'a mut MergePassReport,
    pub(crate) display: &'a StatusDisplay,
    pub(crate) halted: &'a mut bool,
    pub(crate) pending_rebuilds: &'a mut PendingRebuilds,
}

/// The shared bookkeeping for one landed build: success merges into the
/// schedule and the resume list, failure reports and (without
/// `--keep-going`) stops new dispatch while running builds finish.
// Portage: _emerge/Scheduler.py, _task_complete
fn note_landed(args: NoteLandedArgs<'_, '_>) {
    let NoteLandedArgs {
        idx,
        failure,
        entries,
        deps,
        wait_set,
        unsatisfied_system_deps,
        cp_to_idx,
        root,
        system_gate_forced,
        keep_going,
        report,
        ledger,
        unreported,
        merged,
        skip,
        gone,
        pass_report,
        display,
        halted,
        pending_rebuilds,
    } = args;
    match failure {
        None => {
            pending_rebuilds.note_completed(&entries[idx]);
            merged.insert(idx);
            // The system merge started: hold unrelated builds until its
            // still-unmerged runtime children land; landing one drains it.
            unsatisfied_system_deps.remove(&idx);
            if wait_set.contains(&idx) {
                unsatisfied_system_deps.extend(unsatisfied_system_runtime_deps(
                    UnsatisfiedSystemDepsArgs {
                        entries,
                        deps,
                        system_idx: idx,
                        merged,
                        root,
                        forced: system_gate_forced,
                    },
                ));
            }
            // Each successful merge leaves the saved resume list
            // (removal by value, so completion order is fine).
            if let Some(cpv) = resume_cpv(&entries[idx]) {
                crate::mtimedb::remove_merged_entry_with_cycle_break(
                    root,
                    &cpv,
                    entries[idx].cycle_use_changes.as_deref(),
                );
            }
            display.merge_finished();
            observe_task_done(
                &entries[idx],
                &entry_merge_root(&entries[idx], root),
                true,
                true,
            );
        }
        Some((e, postinst)) => {
            if postinst {
                pending_rebuilds.note_completed(&entries[idx]);
                // The merge landed: dependents stay dispatchable
                // (like `Scheduler._task_complete`), but the saved
                // resume list keeps the entry (like `vartree`,
                // which removes it only on a clean return).
                // Portage: Scheduler.py, _do_merge_exit
                merged.insert(idx);
                // No dependents are dropped (their requirement is
                // satisfied), but no new work is scheduled in this
                // pass either.
                // Portage: Scheduler.py, _keep_scheduling,
                // _calc_resume_list
                pass_report
                    .postinst_failed
                    .push((entries[idx].category.clone(), entries[idx].package.clone()));
                // The merge landed, so its children stop holding too.
                unsatisfied_system_deps.remove(&idx);
                if wait_set.contains(&idx) {
                    unsatisfied_system_deps.extend(unsatisfied_system_runtime_deps(
                        UnsatisfiedSystemDepsArgs {
                            entries,
                            deps,
                            system_idx: idx,
                            merged,
                            root,
                            forced: system_gate_forced,
                        },
                    ));
                }
                *halted = true;
            }
            if !ledger.failed(report, &entries[idx], &e) {
                unreported.push(e);
            }
            if !postinst {
                gone.insert(idx);
            }
            if !keep_going {
                // No new work starts; running builds finish and merge.
                // Portage: _emerge/Scheduler.py, _keep_scheduling
                *halted = true;
                return;
            }
            if !postinst {
                // A `--cycle-break` entry has the same mergelist entry as
                // its final build; drop every copy.
                let failed_cpv = resume_cpv(&entries[idx]);
                let failed_cp = (entries[idx].category.clone(), entries[idx].package.clone());
                for (i, e) in entries.iter().enumerate() {
                    let same = match &failed_cpv {
                        Some(cpv) => resume_cpv(e).as_ref() == Some(cpv),
                        None => (e.category.clone(), e.package.clone()) == failed_cp,
                    };
                    if same {
                        gone.insert(i);
                    }
                }
                let mut skipped = Vec::new();
                scheduler_skip_dependents(SchedulerSkipDependentsArgs {
                    idx,
                    entries,
                    cp_to_idx,
                    report,
                    skip,
                    skipped: &mut skipped,
                });
                // What would merge beside a package the lost ones were to
                // take away.
                skip_left_blocked(SkipLeftBlockedArgs {
                    entries,
                    merged,
                    skip,
                    gone,
                    cp_to_idx,
                    report,
                });
            }
        }
    }
}

/// Arguments of [`unsatisfied_system_runtime_deps`].
pub(crate) struct UnsatisfiedSystemDepsArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) deps: &'a [HashSet<usize>],
    pub(crate) system_idx: usize,
    pub(crate) merged: &'a HashSet<usize>,
    pub(crate) root: &'a Path,
    /// Test seam: act as on `/` while `root` stays the merge target.
    pub(crate) forced: bool,
}

/// The direct runtime children of a landed system entry that still need a
/// merge: while they land, unrelated builds hold, so nothing builds against
/// a half-merged system. Only direct children (indirect ones are checked
/// when their own parent merges), only `RDEPEND`/`PDEPEND` edges no
/// installed package satisfies, and only entries still to merge. Empty off
/// `/`, where such fragility does not matter.
// Portage: _emerge/Scheduler.py, _system_merge_started
pub(crate) fn unsatisfied_system_runtime_deps(
    args: UnsatisfiedSystemDepsArgs<'_>,
) -> BTreeSet<usize> {
    let UnsatisfiedSystemDepsArgs {
        entries,
        deps,
        system_idx,
        merged,
        root,
        forced,
    } = args;
    if root != Path::new("/") && !forced {
        return BTreeSet::new();
    }
    let system = &entries[system_idx];
    let mut out = BTreeSet::new();
    for &child_idx in &deps[system_idx] {
        if child_idx == system_idx || merged.contains(&child_idx) {
            continue;
        }
        let child = &entries[child_idx];
        if !scheduler_needs_build(child) {
            continue;
        }
        let mut known = false;
        let mut held = false;
        for edge in system
            .deps
            .iter()
            .filter(|e| e.category == child.category && e.package == child.package)
        {
            known = true;
            if (edge.priority.runtime || edge.priority.runtime_post)
                && !dep_edge_satisfied_by_installed(root, edge, Some(child))
            {
                held = true;
            }
        }
        // No `deps` record (a `required_by` fallback) counts as runtime,
        // like the merge-order digraph's synthesized edge.
        if held || !known {
            out.insert(child_idx);
        }
    }
    out
}

/// Whether the dispatch loop may start another build: while a system
/// package waits on unmerged runtime deps, no new build starts once one
/// already runs (the idle build keeps forward progress).
// Portage: _emerge/Scheduler.py, _schedule_tasks_imp
pub(crate) fn system_deps_hold_new_builds(in_flight: usize, unsatisfied: &BTreeSet<usize>) -> bool {
    in_flight > 0 && !unsatisfied.is_empty()
}

/// idx -> the indices (present in this graph) it depends on, from the reverse
/// `required_by` edges. A package held at two roots has two rows and every row
/// waits: the one at the running root is the one that builds. Only a cp with a
/// bootstrap-marked row narrows: the owner waits on the latest instance merged
/// before it builds, and its own `deps` must name the dep.
pub(crate) fn wait_edges(
    entries: &[GraphEntry],
    cp_to_indices: &HashMap<(String, String), Vec<usize>>,
) -> Vec<HashSet<usize>> {
    let mut deps = vec![HashSet::new(); entries.len()];
    for (d_idx, d) in entries.iter().enumerate() {
        let insts = match cp_to_indices.get(&(d.category.clone(), d.package.clone())) {
            Some(idxs) => idxs,
            None => continue,
        };
        // The synthesis clones the definitive row, so a marked row's
        // cp is exactly the multi-row bootstrap shape; anything else
        // is today's plan, untouched.
        let cycle_break = insts
            .iter()
            .any(|&i| entries[i].cycle_use_changes.is_some());
        if cycle_break {
            let d_cp = (d.category.clone(), d.package.clone());
            for r_cp in &d.required_by {
                let Some(owners) = cp_to_indices.get(r_cp) else {
                    continue;
                };
                for &o in owners {
                    let owner = &entries[o];
                    if !owner
                        .deps
                        .iter()
                        .any(|e| (e.category.clone(), e.package.clone()) == d_cp)
                    {
                        continue;
                    }
                    let target = owner
                        .cycle_targets
                        .iter()
                        .find(|(c, p, _)| c == &d_cp.0 && p == &d_cp.1)
                        .map(|(_, _, solution)| solution);
                    let peer = match target {
                        Some(target) => insts
                            .iter()
                            .copied()
                            .find(|&i| entries[i].cycle_use_changes.as_ref() == Some(target)),
                        None => insts
                            .iter()
                            .copied()
                            .filter(|&i| entries[i].cycle_use_changes.is_none())
                            .max(),
                    };
                    if peer == Some(d_idx) {
                        deps[o].insert(d_idx);
                    }
                }
            }
            continue;
        }
        let narrowing = insts.iter().any(|&i| entries[i].bootstrap.is_some());
        for r_cp in &d.required_by {
            let owners = match cp_to_indices.get(r_cp) {
                Some(idxs) => idxs,
                None => continue,
            };
            if !narrowing {
                for &last in owners {
                    // A package that names itself (a Go or Rust toolchain
                    // built by the installed version) never waits on itself.
                    if last == d_idx {
                        continue;
                    }
                    // A rebuild parent (`required_by` with no `deps` record
                    // on the owner) of an entry that itself names the owner
                    // is the owner's rebuild trigger, not a dependency:
                    // keeping the edge would make the two wait on each
                    // other forever.
                    let d_names_owner = d
                        .deps
                        .iter()
                        .any(|e| (e.category.clone(), e.package.clone()) == *r_cp);
                    let owner_names_d = entries[last]
                        .deps
                        .iter()
                        .any(|e| e.category == d.category && e.package == d.package);
                    if !owner_names_d && d_names_owner {
                        continue;
                    }
                    deps[last].insert(d_idx);
                }
                continue;
            }
            for &o in owners {
                let names = entries[o]
                    .deps
                    .iter()
                    .any(|e| e.category == d.category && e.package == d.package);
                if !names {
                    continue;
                }
                let peer = insts
                    .iter()
                    .copied()
                    .filter(|&i| i < o)
                    .max()
                    .or_else(|| insts.iter().copied().max());
                if peer == Some(d_idx) {
                    deps[o].insert(d_idx);
                }
            }
        }
    }
    deps
}

/// Adds a wait for every build dependency (`BDEPEND`, key 4) an entry records
/// in `deps`, on the rows that build at the running root, unless the wait would
/// close a cycle. A stage build first drops the waits on later reinstalls. The resolver cuts a running-root soft edge into an already
/// visited atom from `required_by`, so such a dependency would otherwise start
/// its dependent early and leave the helper missing in the build environment.
/// Portage: _emerge/Scheduler.py, _schedule_tasks
pub(crate) fn add_build_dep_edges(
    entries: &[GraphEntry],
    cp_to_indices: &HashMap<(String, String), Vec<usize>>,
    deps: &mut [HashSet<usize>],
    stage_build: bool,
) {
    if stage_build {
        // A post dependency that needs its owner back merges after it.
        for (i, ds) in deps.iter_mut().enumerate() {
            ds.retain(|&d| {
                let post_only = |edges: &[portage_repo::DepEdge], cat: &str, pkg: &str| {
                    let mut named = edges
                        .iter()
                        .filter(|e| e.category == cat && e.package == pkg);
                    let first = named.clone().next().is_some();
                    first && named.all(|e| e.priority.runtime_post && !e.priority.runtime)
                };
                let (o, p) = (&entries[i], &entries[d]);
                !(post_only(&o.deps, &p.category, &p.package)
                    && p.deps
                        .iter()
                        .any(|e| e.category == o.category && e.package == o.package))
            });
        }
        // A row waiting on a later reinstall builds against the installed copy.
        for (i, ds) in deps.iter_mut().enumerate() {
            ds.retain(|&d| {
                !(d > i && matches!(entries[d].outcome, PretendOutcome::Reinstall { .. }))
            });
        }
    }
    let cross = cross_root_plan(entries);
    for (i, e) in entries.iter().enumerate() {
        // The row at `ROOT` carries no `deps` of its own; the rows of one
        // package share their build dependencies.
        let siblings = cp_to_indices
            .get(&(e.category.clone(), e.package.clone()))
            .map_or(&[][..], Vec::as_slice);
        for edge in siblings
            .iter()
            .flat_map(|&s| entries[s].deps.iter())
            .filter(|edge| edge.key == 4)
        {
            let Some(rows) = cp_to_indices.get(&(edge.category.clone(), edge.package.clone()))
            else {
                continue;
            };
            for &j in rows {
                if j == i || (cross && !entries[j].targets_running_root) {
                    continue;
                }
                if stage_build
                    && j > i
                    && matches!(entries[j].outcome, PretendOutcome::Reinstall { .. })
                {
                    continue;
                }
                match gating_path(entries, deps, j, i) {
                    None => {
                        if deps[i].insert(j) && stage_build {
                            eprintln!(
                                "stage build: {}/{} waits on its build dependency {}/{}",
                                e.category, e.package, entries[j].category, entries[j].package
                            );
                        }
                    }
                    Some(path) if stage_build => {
                        let names: Vec<String> = path
                            .iter()
                            .map(|&n| format!("{}/{}", entries[n].category, entries[n].package))
                            .collect();
                        eprintln!(
                            "stage build: {}/{} does not wait on its build dependency {}/{}: {}",
                            e.category,
                            e.package,
                            entries[j].category,
                            entries[j].package,
                            names.join(" -> ")
                        );
                    }
                    Some(_) => {}
                }
            }
        }
    }
}

/// The rows from `from` to `to` through the waits that gate a build, if any.
/// A runtime-only wait on a later row does not gate.
fn gating_path(
    entries: &[GraphEntry],
    deps: &[HashSet<usize>],
    from: usize,
    to: usize,
) -> Option<Vec<usize>> {
    let mut parent: HashMap<usize, usize> = HashMap::new();
    let mut seen = HashSet::new();
    let mut stack = vec![from];
    while let Some(n) = stack.pop() {
        if n == to {
            let mut path = vec![n];
            while let Some(&p) = parent.get(path.last()?) {
                path.push(p);
            }
            path.reverse();
            return Some(path);
        }
        if seen.insert(n) {
            for &d in deps[n].iter().filter(|&&d| !forward_runtime(entries, n, d)) {
                if d != from {
                    parent.entry(d).or_insert(n);
                }
                stack.push(d);
            }
        }
    }
    None
}

/// The wait sets as sorted adjacency lists, the shape the ring finders take.
fn sorted_adjacency(blocking: &[HashSet<usize>]) -> Vec<Vec<usize>> {
    blocking
        .iter()
        .map(|ds| {
            let mut v: Vec<usize> = ds.iter().copied().collect();
            v.sort_unstable();
            v
        })
        .collect()
}

/// Drops the runtime-only waits on later rows that still close a ring once the
/// post-merge waits are gone, then the waits on a later row that an installed
/// copy meets and a ring still holds; a wait outside every ring stays.
// Portage: depgraph.py, _serialize_tasks (cycle break, ignore_medium)
pub(crate) fn cut_forward_runtime_in_rings(
    entries: &[GraphEntry],
    blocking: &mut [HashSet<usize>],
    root: &Path,
    implicit_iuse: &HashSet<String>,
) {
    let adj = sorted_adjacency(blocking);
    let ring = portage_repo::strongly_connected_components(&adj);
    let ringed = cyclic_nodes(&adj);
    for &i in &ringed {
        blocking[i].retain(|&d| !(ring[i] == ring[d] && forward_runtime(entries, i, d)));
    }
    // A ring that is left: a build dependency on a later row is met by an
    // installed copy, and the merge order put `i` first.
    let adj = sorted_adjacency(blocking);
    let ring = portage_repo::strongly_connected_components(&adj);
    for &i in &cyclic_nodes(&adj) {
        blocking[i].retain(|&d| {
            !(ring[i] == ring[d] && forward_met_by_installed(entries, i, d, root, implicit_iuse))
        });
    }
}

/// Whether row `i` names a later row `d` and an installed copy stands in for
/// it: `d` upgrades or rebuilds an installed package, or `d` is new (a new
/// slot) and another installed version meets every atom `i` has on it.
// Portage: depgraph.py, _serialize_tasks (ignore_medium, satisfied edges)
fn forward_met_by_installed(
    entries: &[GraphEntry],
    i: usize,
    d: usize,
    root: &Path,
    implicit_iuse: &HashSet<String>,
) -> bool {
    let dep = &entries[d];
    if d <= i {
        return false;
    }
    if matches!(dep.outcome, PretendOutcome::New { .. }) {
        let cp = (dep.category.clone(), dep.package.clone());
        return met_by_installed_copy(&entries[i], &cp, root, implicit_iuse);
    }
    entries[i]
        .deps
        .iter()
        .any(|e| e.category == dep.category && e.package == dep.package)
}

/// Whether every recorded edge of row `i` on row `d` is runtime-only and `d`
/// comes later in the plan: the merge order already put `i` first, so the edge
/// orders nothing for `i`'s build. An edge with no record is not one.
// Portage: depgraph.py, _serialize_tasks (ignore_medium)
pub(crate) fn forward_runtime(entries: &[GraphEntry], i: usize, d: usize) -> bool {
    let mut edges = entries[i]
        .deps
        .iter()
        .filter(|e| e.category == entries[d].category && e.package == entries[d].package)
        .peekable();
    d > i && edges.peek().is_some() && edges.all(|e| !e.priority.buildtime)
}

/// Whether some row builds at the running root while the rest target `ROOT`.
/// With one root no row carries the flag, and every row builds at that root.
fn cross_root_plan(entries: &[GraphEntry]) -> bool {
    entries.iter().any(|e| e.targets_running_root)
}

/// Whether row `i` names row `d` only as a `BDEPEND` while `d` builds for
/// `ROOT`: a build dependency is met at the running root, so that instance of
/// `d` is not what `i` needs (the seed's own copy is).
pub(crate) fn build_dep_on_other_root(entries: &[GraphEntry], i: usize, d: usize) -> bool {
    let mut edges = entries[i]
        .deps
        .iter()
        .filter(|e| e.category == entries[d].category && e.package == entries[d].package)
        .peekable();
    cross_root_plan(entries)
        && !entries[d].targets_running_root
        && edges.peek().is_some()
        && edges.all(|e| e.key == 4)
}

/// The run builds stages: set by `sestante catalyst`, whose bootstrap plans
/// hold rings that the merge order already cut.
pub(crate) const STAGE_BUILD: &str = "PORTUALE_STAGE_BUILD";

/// Whether no other entry of `idx`'s build directory is between its start
/// and its landing. Two entries of one `cat/pkg-version` (the same package
/// for two roots) share `${PORTAGE_TMPDIR}/portage/<cat>/<pf>`: each `clean`
/// and `${T}` reset would wipe the other's work, and a built image waits in
/// that directory until it merges. Portage holds the `EbuildBuildDir` lock
/// for the whole build and merge.
/// Portage: _emerge/EbuildBuildDir.py, async_lock
pub(crate) fn builddir_is_free(
    keys: &[Option<PathBuf>],
    idx: usize,
    active: impl Fn(usize) -> bool,
) -> bool {
    let Some(key) = &keys[idx] else { return true };
    !keys
        .iter()
        .enumerate()
        .any(|(j, other)| j != idx && other.as_ref() == Some(key) && active(j))
}

/// Arguments of [`skip_left_blocked`].
pub(crate) struct SkipLeftBlockedArgs<'a, 'b> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) merged: &'a HashSet<usize>,
    pub(crate) skip: &'a mut HashSet<usize>,
    pub(crate) gone: &'a HashSet<usize>,
    pub(crate) cp_to_idx: &'a HashMap<(String, String), usize>,
    pub(crate) report: &'a FailReport<'b>,
}

/// Marks as skipped the packages that would merge beside one they block
/// once the packages that were to take it away failed, and their
/// dependents.
pub(crate) fn skip_left_blocked(args: SkipLeftBlockedArgs<'_, '_>) {
    let SkipLeftBlockedArgs {
        entries,
        merged,
        skip,
        gone,
        cp_to_idx,
        report,
    } = args;
    loop {
        let next = (0..entries.len()).find(|i| {
            entry_counts_toward_progress(&entries[*i])
                && !merged.contains(i)
                && !skip.contains(i)
                && !gone.contains(i)
                && blocker_left_standing(&entries[*i], entries, |cp| {
                    entries.iter().enumerate().any(|(j, e)| {
                        (e.category == cp.0 && e.package == cp.1)
                            && (gone.contains(&j) || (skip.contains(&j) && !merged.contains(&j)))
                    })
                })
                .is_some()
        });
        let Some(blocked) = next else { break };
        skip.insert(blocked);
        let mut skipped = Vec::new();
        scheduler_skip_dependents(SchedulerSkipDependentsArgs {
            idx: blocked,
            entries,
            cp_to_idx,
            report,
            skip,
            skipped: &mut skipped,
        });
    }
}

/// Runs up to `jobs` package *builds* concurrently, dispatching a build
/// only once every blocking dependency is already merged, and serializing
/// the vdb merge step. A `pkg_pretend` pass runs before any build, its
/// outputs replayed in merge-list order; merges in the wait scope land
/// only while no build runs; inside a cycle post-merge edges do not gate
/// a build. `jobs == usize::MAX` (a bare `--jobs`) means "as many as the
/// graph allows".
///
/// Each build's phase output goes to its own `${T}/build.log` (captured).
/// A non-`--keep-going` failure stops scheduling new work; running builds
/// finish and merge.
pub(crate) fn run_build_scheduler(
    args: RunBuildSchedulerArgs<'_>,
) -> Result<MergePassReport, MergePassError> {
    let RunBuildSchedulerArgs {
        entries,
        repos,
        root,
        portage_tmpdir,
        options,
        keep_going,
        buildpkg,
        buildpkg_exclude,
        policy,
        display,
    } = args;

    let n = entries.len();
    // `cat/pkg` -> the row indices carrying it, in merge order. A slot
    // can hold two rows: the charter 2a boot row plus its definitive
    // rebuild (`GraphEntry::bootstrap`). `cp_to_idx` below keeps the old
    // last-index mapping for failure attribution and skip propagation,
    // whose per-cp answers do not change; the wait graph itself resolves
    // per row (see below).
    let cp_to_idx: HashMap<(String, String), usize> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| ((e.category.clone(), e.package.clone()), i))
        .collect();
    let mut cp_to_indices: HashMap<(String, String), Vec<usize>> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        cp_to_indices
            .entry((e.category.clone(), e.package.clone()))
            .or_default()
            .push(i);
    }

    let stage_build = std::env::var_os(STAGE_BUILD).is_some_and(|v| v == "1");
    let implicit_iuse = profile_implicit_iuse(options);
    let graph = scheduler_graph(entries, &cp_to_indices, root, &implicit_iuse, stage_build);
    if stage_build {
        let name = |n: usize| format!("{}/{}", entries[n].category, entries[n].package);
        for (i, b) in graph.blocking.iter().enumerate() {
            let mut waits: Vec<String> = b.iter().map(|&d| name(d)).collect();
            waits.sort();
            let mut all: Vec<String> = graph.deps[i]
                .iter()
                .map(|&d| {
                    let mark = if graph.bridged.contains(&(i, d)) {
                        "~"
                    } else {
                        ""
                    };
                    format!("{mark}{}", name(d))
                })
                .collect();
            all.sort();
            eprintln!(
                "stage build: {} #{i}{} waits on {} | all: {}",
                name(i),
                if graph.cyclic.contains(&i) {
                    " (cycle)"
                } else {
                    ""
                },
                waits.join(" "),
                all.join(" ")
            );
        }
    }
    // Who merges only while no build runs: the scope's set, or everything
    // under `FEATURES=merge-wait` (on by default).
    // Portage: _emerge/Scheduler.py, _build_exit
    let system_atoms: Vec<String> = options
        .resolved_config
        .as_deref()
        .map(|c| c.system_packages.clone())
        .unwrap_or_default();
    // Running jobs execute tools from the running root and build against
    // SYSROOT, which this model keeps at the running root. A separate
    // target ROOT is not visible, even with `--root-deps` (it adds build
    // deps to ROOT, but builds do not use them from there).
    let wait_roots = if options
        .running_root
        .as_deref()
        .is_some_and(|running| !crate::portageq::same_root(running, root))
    {
        WaitRoots::RunningOnly
    } else {
        WaitRoots::All
    };
    let wait_set = merge_wait_set(entries, &system_atoms, options.merge_wait_scope, wait_roots);
    // Who else barriers: `FEATURES=merge-wait` holds every merge, but the
    // check is per package (a `package.env` entry can add or drop the
    // token for one package), falling back to the run-wide list.
    // Portage: _emerge/Scheduler.py, _build_exit
    let run_hold = features_hold_all_merges(&resolved_features(options));
    let calling_features = std::env::var("FEATURES").unwrap_or_default();
    let hold: Vec<bool> = entries
        .iter()
        .map(|e| {
            entry_resolved_features(options, e, &calling_features)
                .as_deref()
                .map_or(run_hold, features_hold_all_merges)
        })
        .collect();

    // Entries that need no build count as already merged, so their
    // dependents become dispatchable immediately.
    let merged: HashSet<usize> = (0..n)
        .filter(|&i| !scheduler_needs_build(&entries[i]))
        .collect();
    // An entry whose build directory cannot be told has no key and fails
    // on its own when it starts.
    let builddirs: Vec<Option<PathBuf>> = entries
        .iter()
        .map(|entry| {
            let version = entry_version(entry)?;
            let tmpdir = entry_portage_tmpdir(options, entry, version, portage_tmpdir).ok()?;
            Some(pretend_pass::builddir_path(&tmpdir, entry, version))
        })
        .collect();
    let source_paths = |entry: &GraphEntry| source_paths_for(options, entry, portage_tmpdir);
    let report = FailReport {
        root,
        source_paths: &source_paths,
        features: resolved_features(options),
        quiet: options.quiet,
        background: display.mode.background,
        quiet_fail: options.quiet_fail,
        implicit_iuse,
    };
    let ctx = SchedulerContext {
        entries,
        repos,
        root,
        portage_tmpdir,
        options,
        keep_going,
        buildpkg,
        buildpkg_exclude,
        policy,
        display,
        cp_to_idx,
        cp_to_indices,
        deps: graph.deps,
        bridged: graph.bridged,
        blocking: graph.blocking,
        wait_set,
        hold,
        builddirs,
        report,
    };
    let mut state = SchedulerState {
        progress: merge_progress_map(entries),
        merged,
        started: HashSet::new(),
        uninstall_ran: HashSet::new(),
        skip: HashSet::new(),
        gone: HashSet::new(),
        ledger: Ledger::default(),
        unreported: Vec::new(),
        pass_report: MergePassReport::default(),
        pending_rebuilds: PendingRebuilds::default(),
        resumed: false,
        wait_queue: VecDeque::new(),
        unsatisfied_system_deps: BTreeSet::new(),
    };

    // The up-front `pkg_pretend` pass runs before any build, its outputs
    // replayed in merge-list order. Without `--keep-going` a failure
    // aborts before anything builds; with it the failed entries and their
    // dependents are dropped and the rest merges.
    // Portage: _emerge/Scheduler.py, _run_pkg_pretend
    let pretend_failures = run_upfront_pretend(&ctx);
    if ctx.keep_going && !pretend_failures.is_empty() {
        apply_pretend_failures(&ctx, &mut state, pretend_failures);
    } else if finish_failed_pretend(FinishFailedPretendArgs {
        report: &ctx.report,
        entries: ctx.entries,
        failures: pretend_failures,
        keep_going: ctx.keep_going,
    })? {
        return Ok(state.pass_report);
    }

    run_scheduler_loop(&ctx, &mut state)?;

    // An entry that never started while nothing failed or was skipped means
    // the wait graph holds a dependency that can never merge. Saying so beats
    // finishing with rc 0 and packages missing from the system.
    let stuck = stuck_entries(&ctx, &state);
    // The resumed pass: whatever never ran because a dependency failed is
    // dropped with a notice.
    // Portage: Scheduler.py, _merge (resume loop), _calc_resume_list
    report_dropped_dependents(&ctx, &mut state);
    // Without `--keep-going` the first failure halts the pass, so what it left
    // unstarted is not stuck: only a keep-going run reaches the end of its list.
    let halted_by_failure = !ctx.keep_going && state.ledger.has_failures();
    if !stuck.is_empty() && !halted_by_failure {
        let message = format!(
            "emerge: the merge list cannot proceed:\n{}",
            stuck.join("\n")
        );
        eprintln!("{message}");
        // `finish` below prints the failure summary and returns the error
        // when there are failures; with none, the stuck list is the error.
        if !state.ledger.has_failures() {
            return Err(MergePassError {
                message,
                report: state.pass_report,
            });
        }
    }
    let first = (!state.unreported.is_empty()).then(|| state.unreported.join("\n"));
    let result = match state.ledger.finish(&ctx.report, ctx.keep_going, first) {
        Ok(()) => Ok(state.pass_report),
        Err(message) => Err(MergePassError {
            message,
            report: state.pass_report,
        }),
    };
    state.pending_rebuilds.warn_pending();
    result
}

/// The wait graph of one scheduler pass and the rows still in a ring.
struct SchedulerGraph {
    deps: Vec<HashSet<usize>>,
    bridged: HashSet<(usize, usize)>,
    blocking: Vec<HashSet<usize>>,
    cyclic: HashSet<usize>,
}

/// Builds the wait graph of one scheduler pass and cuts the waits that do
/// not gate a build.
fn scheduler_graph(
    entries: &[GraphEntry],
    cp_to_indices: &HashMap<(String, String), Vec<usize>>,
    root: &Path,
    implicit_iuse: &HashSet<String>,
    stage_build: bool,
) -> SchedulerGraph {
    let mut deps = wait_edges(entries, cp_to_indices);
    if stage_build {
        for (i, ds) in deps.iter_mut().enumerate() {
            ds.retain(|&d| !build_dep_on_other_root(entries, i, d));
        }
    }
    add_build_dep_edges(entries, cp_to_indices, &mut deps, stage_build);
    add_blocker_edges(entries, cp_to_indices, &mut deps);
    // Add the order edges that run through installed packages, except where
    // they would close a cycle the plan itself does not have.
    // A bridge dependency that fails or is skipped leaves its old version
    // installed, so it releases the dependent instead of stranding it.
    let mut bridged: HashSet<(usize, usize)> = HashSet::new();
    for (i, j) in super::installed_bridge::installed_bridge_edges(entries, root) {
        if !super::installed_bridge::reaches(&deps, j, i) && deps[i].insert(j) {
            bridged.insert((i, j));
        }
    }
    // Inside a cycle post-merge edges do not gate a build; everything
    // else dispatches exactly as before.
    // Portage: _emerge/Scheduler.py, _find_cyclic_nodes
    let adj: Vec<Vec<usize>> = deps
        .iter()
        .map(|ds| {
            let mut v: Vec<usize> = ds.iter().copied().collect();
            v.sort_unstable();
            v
        })
        .collect();
    let cyclic = cyclic_nodes(&adj);
    let mut blocking = blocking_deps(entries, &deps, &cyclic);
    cut_forward_runtime_in_rings(entries, &mut blocking, root, implicit_iuse);
    SchedulerGraph {
        deps,
        bridged,
        blocking,
        cyclic,
    }
}

/// The fixed inputs and derived wait graph of one scheduler pass.
struct SchedulerContext<'a, 'r> {
    entries: &'a [GraphEntry],
    repos: &'a [RepoConfig],
    root: &'a Path,
    portage_tmpdir: &'a Path,
    options: &'a ebuild_merge::MergeOptions,
    keep_going: bool,
    buildpkg: Option<&'a ebuild_package::PackageOptions>,
    buildpkg_exclude: &'a [String],
    policy: &'a dyn mrg_director::SchedulerPolicy,
    display: &'a StatusDisplay,
    cp_to_idx: HashMap<(String, String), usize>,
    cp_to_indices: HashMap<(String, String), Vec<usize>>,
    deps: Vec<HashSet<usize>>,
    bridged: HashSet<(usize, usize)>,
    blocking: Vec<HashSet<usize>>,
    wait_set: HashSet<usize>,
    hold: Vec<bool>,
    builddirs: Vec<Option<PathBuf>>,
    report: FailReport<'r>,
}

/// Mutable bookkeeping of one scheduler pass.
struct SchedulerState {
    // Every build/merge half below prints its entry's own snapshot.
    progress: Vec<mrg_director::MergeProgress>,
    merged: HashSet<usize>,
    started: HashSet<usize>,
    uninstall_ran: HashSet<usize>,
    skip: HashSet<usize>,
    gone: HashSet<usize>,
    ledger: Ledger,
    unreported: Vec<String>,
    pass_report: MergePassReport,
    pending_rebuilds: PendingRebuilds,
    // A fatal failure (`--keep-going`) ends the pass like Portage's
    // `_keep_scheduling` gate: what never ran re-plans in a resumed pass
    // with restarted counters. Only postinst failures halt this way (a
    // build failure leaves already-running work to land in the same pass,
    // matching the pinned `-j` keep-going shape).
    resumed: bool,
    // Finished builds whose merge waits for idle builders, in finish
    // order. Drained one at a time whenever no build runs, so a queued
    // system merge never runs beside another merge or build.
    // Portage: _emerge/Scheduler.py, _merge_wait_queue
    wait_queue: VecDeque<(usize, Built)>,
    // System merges' still-unmerged runtime children: while non-empty and
    // builds run, no new build starts. Per-run state, dropped on return
    // like Portage drops it in the merge-loop cleanup.
    // Portage: _emerge/Scheduler.py, _unsatisfied_system_deps
    unsatisfied_system_deps: BTreeSet<usize>,
}

/// Runs the up-front `pkg_pretend` pass over the build-bound entries.
fn run_upfront_pretend(ctx: &SchedulerContext<'_, '_>) -> Vec<(usize, String)> {
    // The replay sink is stdout: `pkg_pretend` output is important
    // enough to bypass `--quiet`/`--jobs`, like Portage. The lock
    // must drop before the loop below prints anything itself.
    let stdout = std::io::stdout();
    let mut replay = stdout.lock();
    let wrapped: Vec<SourcePretendEntry<'_>> = ctx
        .entries
        .iter()
        .map(|entry| SourcePretendEntry {
            entry,
            repos: ctx.repos,
            root: ctx.root,
            portage_tmpdir: ctx.portage_tmpdir,
            options: ctx.options,
        })
        .collect();
    run_pretend_pass(RunPretendPassArgs {
        entries: &wrapped,
        jobs: ctx.policy.max_jobs(),
        replay: &mut replay,
    })
}

/// Applies the `--keep-going` handling of up-front `pkg_pretend` failures.
fn apply_pretend_failures(
    ctx: &SchedulerContext<'_, '_>,
    state: &mut SchedulerState,
    pretend_failures: Vec<(usize, String)>,
) {
    let entries = ctx.entries;
    let failed: Vec<usize> = pretend_failures.iter().map(|(idx, _)| *idx).collect();
    for (idx, e) in &pretend_failures {
        if !state.ledger.failed(&ctx.report, &entries[*idx], e) {
            state.unreported.push(e.clone());
        }
    }
    for &idx in &failed {
        let failed_cpv = resume_cpv(&entries[idx]);
        let failed_cp = (entries[idx].category.clone(), entries[idx].package.clone());
        for (i, e) in entries.iter().enumerate() {
            let same = match &failed_cpv {
                Some(cpv) => resume_cpv(e).as_ref() == Some(cpv),
                None => (e.category.clone(), e.package.clone()) == failed_cp,
            };
            if same {
                state.gone.insert(i);
            }
        }
    }
    for &idx in &failed {
        let mut skipped = Vec::new();
        scheduler_skip_dependents(SchedulerSkipDependentsArgs {
            idx,
            entries,
            cp_to_idx: &ctx.cp_to_idx,
            report: &ctx.report,
            skip: &mut state.skip,
            skipped: &mut skipped,
        });
    }
    skip_left_blocked(SkipLeftBlockedArgs {
        entries,
        merged: &state.merged,
        skip: &mut state.skip,
        gone: &state.gone,
        cp_to_idx: &ctx.cp_to_idx,
        report: &ctx.report,
    });
    let remaining: Vec<usize> = (0..entries.len())
        .filter(|&i| {
            scheduler_needs_build(&entries[i])
                && !state.skip.contains(&i)
                && !state.gone.contains(&i)
        })
        .collect();
    if (0..entries.len()).any(|i| !state.gone.contains(&i)) {
        state.ledger.resuming(ctx.report.quiet);
        state.resumed = true;
        state.pass_report.resumed = true;
        let rerun: Vec<GraphEntry> = remaining.iter().map(|&i| entries[i].clone()).collect();
        for (k, m) in merge_progress_map(&rerun).into_iter().enumerate() {
            state.progress[remaining[k]] = m;
        }
        if !remaining.is_empty() {
            ctx.display.reset_for_resume(remaining.len());
            resave_resume_list(ctx.root, &remaining, entries);
        }
    }
}

/// Whether row `i` need not wait on row `d` any more: `d` merged, or it failed
/// or was dropped and the copy that stays installed is enough for `i`.
fn wait_is_over(
    ctx: &SchedulerContext<'_, '_>,
    state: &SchedulerState,
    i: usize,
    d: usize,
) -> bool {
    if state.merged.contains(&d) {
        return true;
    }
    if !state.gone.contains(&d) && !state.skip.contains(&d) {
        return false;
    }
    let lost = &ctx.entries[d];
    ctx.bridged.contains(&(i, d))
        || met_by_installed_copy(
            &ctx.entries[i],
            &(lost.category.clone(), lost.package.clone()),
            ctx.report.root,
            &ctx.report.implicit_iuse,
        )
}

/// Runs the dispatch and resume loop until no build remains.
fn run_scheduler_loop(
    ctx: &SchedulerContext<'_, '_>,
    state: &mut SchedulerState,
) -> Result<(), String> {
    use std::sync::mpsc;

    std::thread::scope(|scope| -> Result<(), String> {
        let (tx, rx) = mpsc::channel::<(usize, Result<Built, String>)>();
        let n = ctx.entries.len();
        loop {
            let mut halted = false;
            let mut in_flight = 0usize;
            let mut dispatched_this_pass = false;
            loop {
                // Merge-wait: with no builders running, land the whole
                // queued batch in finish order before anything else
                // dispatches, so a merge freed by one landing never builds
                // beside a still-queued one.
                // Portage: _emerge/Scheduler.py, _schedule_tasks
                if in_flight == 0 {
                    drain_wait_queue(ctx, state, &mut halted);
                }
                // Uninstall rows run once their anchors have landed, before
                // any later build starts. After a failure too: a build that
                // was running then has merged, and must not stay beside the
                // package it blocks.
                run_ready_uninstalls(ctx, state, &mut halted);
                // `max_jobs` caps concurrency, then `should_start` gates one more
                // build on the live load average. The first build is never
                // gated, so the DAG cannot deadlock.
                // Rows whose build directory another process holds.
                let mut busy: HashSet<usize> = HashSet::new();
                while !halted && in_flight < ctx.policy.max_jobs() {
                    if !ctx.policy.should_start(in_flight, system_loadavg_1min()) {
                        break;
                    }
                    // While a system package waits on unmerged runtime deps,
                    // start nothing new once a build runs; the idle build
                    // keeps forward progress.
                    if system_deps_hold_new_builds(in_flight, &state.unsatisfied_system_deps) {
                        break;
                    }
                    // With nothing built or building, this process holds no
                    // build directory and may wait for a busy one.
                    let idle = in_flight == 0 && state.wait_queue.is_empty();
                    let next = (0..n).find(|&i| {
                        !busy.contains(&i)
                            && scheduler_needs_build(&ctx.entries[i])
                            && !state.started.contains(&i)
                            && !state.skip.contains(&i)
                            && !state.gone.contains(&i)
                            && !state.merged.contains(&i)
                            && builddir_is_free(&ctx.builddirs, i, |j| {
                                state.started.contains(&j)
                                    && !state.merged.contains(&j)
                                    && !state.skip.contains(&j)
                                    && !state.gone.contains(&j)
                            })
                            && ctx.blocking[i]
                                .iter()
                                .all(|&d| wait_is_over(ctx, state, i, d))
                    });
                    let next = next.or_else(|| busy.iter().min().copied().filter(|_| idle));
                    let Some(idx) = next else { break };
                    let builddir = ctx.builddirs[idx].clone();
                    let lock = builddir
                        .as_deref()
                        .and_then(|dir| BuildDirLock::try_acquire(dir).ok().flatten());
                    // Waiting while holding another directory could deadlock
                    // two runs against each other.
                    let waits = builddir.is_some() && lock.is_none();
                    if waits && !idle {
                        busy.insert(idx);
                        continue;
                    }
                    state.started.insert(idx);
                    dispatched_this_pass = true;
                    in_flight += 1;
                    // The `>>> Jobs:` line prints at dispatch, before the
                    // worker's `>>> Emerging` line.
                    ctx.display.job_started();
                    // The worker closure is `move` and cannot borrow the map.
                    let entry_progress = state.progress[idx];
                    let tx = tx.clone();
                    let bp = ctx.buildpkg.filter(|opts| {
                        entry_buildpkg_wanted(
                            &ctx.entries[idx],
                            ctx.repos,
                            ctx.buildpkg_exclude,
                            opts.buildpkg_live,
                        )
                    });
                    let entry = &ctx.entries[idx];
                    // An `IDEPEND` dep builds and merges in the running root.
                    let entry_root = entry_merge_root(entry, ctx.root);
                    observe_task_started(entry, &entry_root, false, true);
                    let repos = ctx.repos;
                    let portage_tmpdir = ctx.portage_tmpdir;
                    let options = ctx.options;
                    let display = ctx.display;
                    scope.spawn(move || {
                        let root = entry_root.as_path();
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            let lock = match (lock, builddir) {
                                (None, Some(dir)) => Some(BuildDirLock::acquire(&dir)?),
                                (lock, _) => lock,
                            };
                            build_one_source_entry(BuildOneSourceEntryArgs {
                                entry,
                                repos,
                                root,
                                portage_tmpdir,
                                options,
                                buildpkg: bp,
                                // Each build's output goes to its own
                                // `${T}/build.log` so parallel builds
                                // don't interleave on the terminal.
                                capture_log: true,
                                progress: entry_progress,
                                display,
                                // `pkg_pretend` ran up front and its
                                // output already replayed: the build
                                // starts at `setup`.
                                skip_pretend: true,
                            })
                            .map(|path| Built {
                                path,
                                _builddir: lock,
                            })
                        }))
                        .unwrap_or_else(|payload| Err(worker_panic_message(entry, payload)));
                        let _ = tx.send((idx, r));
                    });
                    // Nothing else starts beside a waiting worker: a build
                    // finishing now would sit on its directory meanwhile.
                    if waits {
                        break;
                    }
                }

                if in_flight == 0 {
                    break;
                }

                let (idx, build_result) = rx
                    .recv()
                    .map_err(|e| format!("scheduler channel closed unexpectedly: {e}"))?;
                in_flight -= 1;
                handle_build_result(ctx, state, idx, build_result, &mut halted);
            }
            // What never ran (a halted pass's leftovers, never a skipped or
            // failed entry) re-plans in a resumed pass with restarted counters.
            let remaining: Vec<usize> = (0..n)
                .filter(|&i| {
                    scheduler_needs_build(&ctx.entries[i])
                        && !state.started.contains(&i)
                        && !state.skip.contains(&i)
                        && !state.gone.contains(&i)
                })
                .collect();
            if remaining.is_empty() {
                break;
            }
            if !ctx.keep_going || !dispatched_this_pass {
                // Without `--keep-going` every failure returns early, so this arm
                // is unreachable; without a single dispatch all pass the leftovers
                // wait on a skipped or failed entry and join the dropped epilogue
                // below.
                break;
            }
            // Portage: Scheduler.py, _merge (resume loop), _calc_resume_list
            state.ledger.resuming(ctx.report.quiet);
            state.resumed = true;
            state.pass_report.resumed = true;
            ctx.display.reset_for_resume(remaining.len());
            let rerun: Vec<GraphEntry> =
                remaining.iter().map(|&i| ctx.entries[i].clone()).collect();
            for (k, m) in merge_progress_map(&rerun).into_iter().enumerate() {
                state.progress[remaining[k]] = m;
            }
            resave_resume_list(ctx.root, &remaining, ctx.entries);
        }
        Ok(())
    })
}

/// Lands queued merges in finish order while no build is in flight.
fn drain_wait_queue(ctx: &SchedulerContext<'_, '_>, state: &mut SchedulerState, halted: &mut bool) {
    while !state.wait_queue.is_empty() {
        let (qidx, built) = state.wait_queue.pop_front().expect("non-empty");
        ctx.display.set_merge_wait(state.wait_queue.len());
        observe_task_waiting(
            &ctx.entries[qidx],
            false,
            &entry_merge_root(&ctx.entries[qidx], ctx.root),
        );
        let failure = land_built_entry(LandBuiltEntryArgs {
            idx: qidx,
            path: &built.path,
            entries: ctx.entries,
            repos: ctx.repos,
            root: ctx.root,
            portage_tmpdir: ctx.portage_tmpdir,
            options: ctx.options,
            progress: &state.progress,
            display: ctx.display,
        });
        note_landed(NoteLandedArgs {
            idx: qidx,
            failure,
            entries: ctx.entries,
            deps: &ctx.deps,
            wait_set: &ctx.wait_set,
            unsatisfied_system_deps: &mut state.unsatisfied_system_deps,
            cp_to_idx: &ctx.cp_to_idx,
            root: ctx.root,
            system_gate_forced: ctx.options.system_gate_forced,
            keep_going: ctx.keep_going,
            report: &ctx.report,
            ledger: &mut state.ledger,
            unreported: &mut state.unreported,
            merged: &mut state.merged,
            skip: &mut state.skip,
            gone: &mut state.gone,
            pass_report: &mut state.pass_report,
            display: ctx.display,
            halted,
            pending_rebuilds: &mut state.pending_rebuilds,
        });
    }
}

/// Runs uninstall rows whose anchor entries have landed.
fn run_ready_uninstalls(
    ctx: &SchedulerContext<'_, '_>,
    state: &mut SchedulerState,
    halted: &mut bool,
) {
    for (idx, entry) in ctx.entries.iter().enumerate() {
        if !is_uninstall(entry) || state.uninstall_ran.contains(&idx) {
            continue;
        }
        if *halted && !ctx.keep_going && entry.required_by.is_empty() {
            continue;
        }
        let anchors_done = entry.required_by.iter().all(|cp| {
            ctx.cp_to_indices.get(cp).into_iter().flatten().all(|&j| {
                !scheduler_needs_build(&ctx.entries[j])
                    || state.merged.contains(&j)
                    || state.skip.contains(&j)
                    || state.gone.contains(&j)
            })
        });
        if !anchors_done {
            continue;
        }
        state.uninstall_ran.insert(idx);
        let cp_failed = |cp: &(String, String)| {
            ctx.cp_to_indices.get(cp).into_iter().flatten().any(|&i| {
                state.gone.contains(&i) || (state.skip.contains(&i) && !state.merged.contains(&i))
            })
        };
        if uninstall_waits_on_gone(entry, cp_failed) {
            continue;
        }
        let entry_root = entry_merge_root(entry, ctx.root);
        if let Err(e) = run_uninstall_entry(RunUninstallEntryArgs {
            entry,
            root: &entry_root,
            portage_tmpdir: ctx.portage_tmpdir,
            options: ctx.options,
        }) {
            if !state.ledger.failed(&ctx.report, entry, &e) {
                state.unreported.push(e);
            }
            if !ctx.keep_going {
                *halted = true;
                break;
            }
        }
    }
}

/// Books the result of one finished build: queues a gated merge or lands it.
fn handle_build_result(
    ctx: &SchedulerContext<'_, '_>,
    state: &mut SchedulerState,
    idx: usize,
    build_result: Result<Built, String>,
    halted: &mut bool,
) {
    if let Some(cpv) = event_cpv(&ctx.entries[idx]) {
        let log = source_paths_for(ctx.options, &ctx.entries[idx], ctx.portage_tmpdir)
            .map(|paths| paths.log);
        finish_build(&cpv, log.as_deref(), ctx.display);
    }

    let (failure, queued): (Option<(String, bool)>, bool) = match build_result {
        Ok(built) => {
            // The build slot is free before the serialized
            // merge starts, queued or not.
            ctx.display.build_finished();
            let entry_root = entry_merge_root(&ctx.entries[idx], ctx.root);
            observe_task_built(&ctx.entries[idx], &entry_root);
            // A gated merge always queues, landing FIFO once idle
            // instead of beside a running build.
            // Portage: _emerge/Scheduler.py, _build_exit
            if ctx.wait_set.contains(&idx) || ctx.hold[idx] {
                state.wait_queue.push_back((idx, built));
                ctx.display.set_merge_wait(state.wait_queue.len());
                observe_task_waiting(&ctx.entries[idx], true, &entry_root);
                (None, true)
            } else {
                (
                    land_built_entry(LandBuiltEntryArgs {
                        idx,
                        path: &built.path,
                        entries: ctx.entries,
                        repos: ctx.repos,
                        root: ctx.root,
                        portage_tmpdir: ctx.portage_tmpdir,
                        options: ctx.options,
                        progress: &state.progress,
                        display: ctx.display,
                    }),
                    false,
                )
            }
        }
        Err(e) => {
            ctx.display.job_failed();
            ctx.display.build_finished();
            observe_task_done(
                &ctx.entries[idx],
                &entry_merge_root(&ctx.entries[idx], ctx.root),
                false,
                true,
            );
            (Some((e, false)), false)
        }
    };
    // A queued merge is neither merged nor failed yet: only a
    // landed build runs the shared bookkeeping.
    if !queued {
        note_landed(NoteLandedArgs {
            idx,
            failure,
            entries: ctx.entries,
            deps: &ctx.deps,
            wait_set: &ctx.wait_set,
            unsatisfied_system_deps: &mut state.unsatisfied_system_deps,
            cp_to_idx: &ctx.cp_to_idx,
            root: ctx.root,
            system_gate_forced: ctx.options.system_gate_forced,
            keep_going: ctx.keep_going,
            report: &ctx.report,
            ledger: &mut state.ledger,
            unreported: &mut state.unreported,
            merged: &mut state.merged,
            skip: &mut state.skip,
            gone: &mut state.gone,
            pass_report: &mut state.pass_report,
            display: ctx.display,
            halted,
            pending_rebuilds: &mut state.pending_rebuilds,
        });
    }
}

/// Names every build-bound entry that never started and what it waits on.
fn stuck_entries(ctx: &SchedulerContext<'_, '_>, state: &SchedulerState) -> Vec<String> {
    let entries = ctx.entries;
    let merged = &state.merged;
    (0..entries.len())
        .filter(|&i| {
            scheduler_needs_build(&entries[i])
                && !state.started.contains(&i)
                && !state.skip.contains(&i)
                && !state.gone.contains(&i)
                && !merged.contains(&i)
        })
        .map(|i| {
            let waits: Vec<String> = ctx.blocking[i]
                .iter()
                .filter(|d| !merged.contains(d))
                .map(|&d| {
                    let kind = if ctx.bridged.contains(&(i, d)) {
                        " (installed bridge)"
                    } else {
                        ""
                    };
                    format!("{}/{}{kind}", entries[d].category, entries[d].package)
                })
                .collect();
            format!(
                "{}/{} was never started; it waits on {}",
                entries[i].category,
                entries[i].package,
                if waits.is_empty() {
                    "nothing (not dispatched)".to_string()
                } else {
                    waits.join(", ")
                }
            )
        })
        .collect()
}

/// The rows to announce as dropped, in plan order.
pub(crate) fn dropped_rows(
    skip: &HashSet<usize>,
    merged: &HashSet<usize>,
    gone: &HashSet<usize>,
) -> Vec<usize> {
    // A failed row is skipped too when the dependency walk cycles back to it
    // (PDEPEND); it is already reported as failed.
    let mut dropped: Vec<usize> = skip
        .iter()
        .copied()
        .filter(|i| !merged.contains(i) && !gone.contains(i))
        .collect();
    dropped.sort_unstable();
    dropped
}

/// Drops skipped dependents after a failure with or without a notice.
fn report_dropped_dependents(ctx: &SchedulerContext<'_, '_>, state: &mut SchedulerState) {
    if !ctx.keep_going || state.skip.is_empty() {
        return;
    }
    if !state.resumed {
        state.ledger.resuming(ctx.report.quiet);
    }
    for i in dropped_rows(&state.skip, &state.merged, &state.gone) {
        let cp_gone = |cp: &(String, String)| {
            ctx.entries.iter().enumerate().any(|(j, e)| {
                (e.category == cp.0 && e.package == cp.1)
                    && (state.gone.contains(&j)
                        || (state.skip.contains(&j) && !state.merged.contains(&j)))
            })
        };
        if let Some(blocker) = blocker_left_standing(&ctx.entries[i], ctx.entries, cp_gone) {
            state
                .ledger
                .blocked(&ctx.report, &ctx.entries[i], &blocked_cpv(blocker));
            continue;
        }
        let mut atoms: Vec<String> = state
            .gone
            .iter()
            .chain(state.skip.iter())
            .flat_map(|&g| {
                atoms_requiring(
                    &ctx.entries[i],
                    &(
                        ctx.entries[g].category.clone(),
                        ctx.entries[g].package.clone(),
                    ),
                )
            })
            .collect();
        atoms.sort();
        atoms.dedup();
        state.ledger.dropped(&ctx.report, &ctx.entries[i], &atoms);
    }
}

/// The failure a worker thread that panicked reports in place of its result.
/// Without it the scheduler would wait forever on a result nobody sends (its
/// own `tx` clone keeps the channel open), so a panic became a silent hang.
pub(crate) fn worker_panic_message(
    entry: &GraphEntry,
    payload: Box<dyn std::any::Any + Send>,
) -> String {
    let what = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".into());
    format!(
        "{}/{}: build thread panicked: {what}",
        entry.category, entry.package
    )
}
