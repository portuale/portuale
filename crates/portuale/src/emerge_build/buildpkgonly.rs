//! `--buildpkgonly`: build binary packages without merging.

use crate::emerge_build::*;
use crate::portage_lock::BuildDirLock;

/// Arguments of [`run_buildpkgonly`].
pub struct RunBuildpkgonlyArgs<'a> {
    pub entries: &'a [GraphEntry],
    pub config: &'a portage_profile::Config,
    pub repos: &'a [RepoConfig],
    pub root: &'a Path,
    pub portage_tmpdir: &'a Path,
    pub options: &'a PackageOptions,
    pub keep_going: bool,
    /// `--jobs` after the interactive-package fallback; the up-front
    /// `pkg_pretend` pass runs up to this many pretends at once.
    pub jobs: usize,
    /// Scheduler-display mode (background + Jobs visibility only).
    pub mode: StatusMode,
}

/// Builds a binary package (never merges) for every entry Portage's
/// `--buildpkgonly` would build. Without `keep_going` returns the first
/// failure and stops; with it every entry is attempted (safe: the pretend
/// gate guarantees no entry depends on another) and failures are returned
/// together as one combined error.
pub fn run_buildpkgonly(args: RunBuildpkgonlyArgs<'_>) -> Result<(), String> {
    let RunBuildpkgonlyArgs {
        entries,
        config,
        repos,
        root,
        portage_tmpdir,
        options,
        keep_going,
        jobs,
        mode,
    } = args;
    // Per-build cgroup accounting (silent no-op unless FEATURES=cgroup and
    // cgroupfs is writable).
    let _cgroup = CgroupGuard::start_for_config(config, mode.background, mode.verbose_level);
    // The run-wide half of `config.environ()`, once for the whole run.
    let run_wide = run_wide_phase_env(config);
    let progress = merge_progress_map(entries);
    // One `JobStatusDisplay` per merge run; no Jobs events fire here.
    let total_builds = entries
        .iter()
        .filter(|e| scheduler_needs_build(e) && e.cycle_use_changes.is_none())
        .count();
    let display = StatusDisplay::new(mode, total_builds, progress_color());
    let flush_elog = || crate::elog::flush_echo_summary(&progress_color());
    // This loop fires no `>>> Jobs:` events; the observability counters are
    // kept here.
    let observed = ObservedRun::new(total_builds);
    // The up-front `pkg_pretend` pass runs before any build, even for
    // `--buildpkgonly` (Portage's `_merge` gates it on `fetchonly` only,
    // and `_run_pkg_pretend_one` handles `MERGE_TYPE=buildonly`).
    // A failure aborts before anything builds.
    // Portage: _emerge/Scheduler.py, _run_pkg_pretend
    {
        use std::sync::Arc as StdArc;
        let pretend_options = ebuild_merge::MergeOptions {
            distdir: options.distdir.clone(),
            config_root: options.config_root.clone(),
            shell: options.shell,
            debug: options.debug,
            build_env: run_wide.clone(),
            resolved_config: Some(StdArc::new(config.clone())),
            package_env_vars: config.package_env_vars.clone(),
            ..ebuild_merge::MergeOptions::default()
        };
        let source_paths =
            |entry: &GraphEntry| source_paths_for(&pretend_options, entry, portage_tmpdir);
        let report = FailReport {
            root,
            source_paths: &source_paths,
            features: resolved_features(&pretend_options),
            quiet: false,
            background: mode.background,
            quiet_fail: false,
            implicit_iuse: profile_implicit_iuse(&pretend_options),
        };
        let failures = {
            let stdout = std::io::stdout();
            let mut replay = stdout.lock();
            let wrapped: Vec<SourcePretendEntry<'_>> = entries
                .iter()
                .map(|entry| SourcePretendEntry {
                    entry,
                    repos,
                    root,
                    portage_tmpdir,
                    options: &pretend_options,
                })
                .collect();
            run_pretend_pass(RunPretendPassArgs {
                entries: &wrapped,
                jobs,
                replay: &mut replay,
            })
        };
        if finish_failed_pretend(FinishFailedPretendArgs {
            report: &report,
            entries,
            failures,
            keep_going,
        })? {
            return Ok(());
        }
    }
    let mut failures = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        // A cycle-break transient build is never packaged.
        if entry.source == CandidateSource::Binary || entry.cycle_use_changes.is_some() {
            continue;
        }
        let Some(version) = entry_version(entry) else {
            continue;
        };
        let Some(candidate) = locate_candidate(repos, &entry.category, &entry.package, version)
        else {
            let failure = format!(
                "{}/{}-{version}: could not locate its own ebuild file \
                 (repo layout changed since resolution?)",
                entry.category, entry.package
            );
            if keep_going {
                failures.push(failure);
                continue;
            }
            flush_elog();
            return Err(failure);
        };
        let path = ebuild_path(&candidate, &entry.category, &entry.package, version);
        // Portage prints the same `Emerging (N of M)` line here and no
        // `Installing`/`Completed` line afterwards.
        let color = progress_color();
        let entry_progress = progress[idx];
        crate::events::pkg_start(
            entry_progress.cur,
            entry_progress.max,
            &format!("{}/{}-{version}", entry.category, entry.package),
            false,
        );
        display.status(&emerging_line(entry, version, entry_progress, root, &color));
        // `--buildpkgonly` carries no `MergeOptions`; match the same
        // `cat/pkg-ver:slot/sub` identity against `config` directly.
        let cpv_slot = entry_cpv_slot(entry, version);
        // Re-derive this entry's tmpdir from its matched `package.env`
        // value; a missing matched directory aborts the entry.
        let process_tmpdir = std::env::var_os("PORTAGE_TMPDIR").map(PathBuf::from);
        let entry_tmpdir = match crate::ebuild_phases::resolve_entry_portage_tmpdir(
            &config.package_env_vars,
            &cpv_slot,
            portage_tmpdir,
            process_tmpdir.as_deref(),
        ) {
            Ok(dir) => dir,
            Err(e) => {
                let failure = format!("{}/{}-{version}: {e}", entry.category, entry.package);
                if keep_going {
                    failures.push(failure);
                    continue;
                }
                flush_elog();
                return Err(failure);
            }
        };
        let portage_tmpdir = entry_tmpdir.as_path();
        // Held from the pre-clean to the post-build clean.
        let _builddir_lock =
            match BuildDirLock::acquire(&builddir_path(portage_tmpdir, entry, version)) {
                Ok(lock) => lock,
                Err(e) => {
                    let failure = format!("{}/{}-{version}: {e}", entry.category, entry.package);
                    if keep_going {
                        failures.push(failure);
                        continue;
                    }
                    flush_elog();
                    return Err(failure);
                }
            };
        let build_env = buildpkgonly_entry_build_env(BuildpkgonlyEntryBuildEnvArgs {
            config,
            repos,
            entry,
            candidate: &candidate,
            cpv_slot: &cpv_slot,
            run_wide: &run_wide,
        });
        let use_flags = build_env
            .iter()
            .find(|(k, _)| k == "USE")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        // The pre/post `clean` phases run unconditionally around the
        // build; a failed clean fails the build.
        let clean_failure = |phase: &str| -> Option<String> {
            match ebuild_phases::run_clean(ebuild_phases::RunCleanArgs {
                ebuild_path: &path,
                root,
                portage_tmpdir,
                build_env: &build_env,
                debug: options.debug,
                config_root: &options.config_root,
                shell: options.shell,
                log_file: ebuild_phases::PhaseLog::Inherit,
            }) {
                Ok(0) => None,
                Ok(status) => Some(format!(
                    "{}/{}-{version}: {phase} clean failed ({status})",
                    entry.category, entry.package
                )),
                Err(e) => Some(format!(
                    "{}/{}-{version}: {phase} clean failed: {e}",
                    entry.category, entry.package
                )),
            }
        };
        // Re-derive the binpkg-affecting `PackageOptions` fields from this
        // entry's own resolved `FEATURES`, not the shared run-wide value.
        // `PackageOptions` keeps no `FEATURES` string, so the digest check
        // below reads the same binding: `build_env` layers the run-wide
        // value under the per-entry fold, making the last pair the
        // resolved list.
        let entry_features = build_env
            .iter()
            .rev()
            .find(|(k, _)| k == "FEATURES")
            .map(|(_, v)| v.as_str());
        let mut per_entry_options = options.clone();
        if let Some(features) = entry_features {
            per_entry_options.set_resolved_features(features);
        }
        // GLEP 74 tree verification: the image is built from the package
        // directory, so a failing tree stops the entry before any phase,
        // the same guard the source-merge funnels run. With `digest` in
        // the entry's resolved `FEATURES` the Manifest is rewritten from
        // disk first.
        if let Err(tree) =
            crate::manifest_check::check_source_build(crate::ebuild_digest::DigestArgs {
                ebuild_path: &path,
                portage_tmpdir,
                distdir: &options.distdir,
                root,
                config_root: &options.config_root,
                features: entry_features.unwrap_or_default(),
                shell: options.shell,
                debug: options.debug,
            })
        {
            let failure = format!("{}/{}-{version}: {tree}", entry.category, entry.package);
            if keep_going {
                failures.push(failure);
                continue;
            }
            flush_elog();
            return Err(failure);
        }
        observed.start(entry, root, false);
        let failure = match clean_failure("pre") {
            Some(failure) => Some(failure),
            None => match ebuild_package::run_package(ebuild_package::RunPackageArgs {
                ebuild_path: &path,
                root,
                portage_tmpdir,
                options: &per_entry_options,
                build_env: &build_env,
                use_flags,
                // Scheduler-driven `--buildpkgonly` (`EbuildBuild`) goes
                // through `EbuildExecuter`, so the no-op source-phase skip
                // fires exactly like on the merge path.
                // Portage: _emerge/EbuildBuild.py, _emerge/EbuildExecuter.py
                skip_noop_src_phases: true,
                // The up-front pass above already replayed `pretend`:
                // the build starts at `setup`.
                skip_pretend: true,
            }) {
                Ok(0) => clean_failure("post"),
                Ok(_) => Some(format!(
                    "{}/{}-{version}: build failed",
                    entry.category, entry.package
                )),
                Err(e) => Some(format!(
                    "{}/{}-{version}: {e}",
                    entry.category, entry.package
                )),
            },
        };
        if let Some(cpv) = event_cpv(entry) {
            let log = build_log_path(
                portage_tmpdir,
                &entry.category,
                &entry.package,
                version,
                entry_features.unwrap_or_default(),
            );
            finish_build(&cpv, Some(&log), &display);
        }
        observed.finish(entry, root, failure.is_none());
        if let Some(failure) = failure {
            if keep_going {
                failures.push(failure);
                continue;
            }
            flush_elog();
            return Err(failure);
        }
    }
    flush_elog();
    if failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} package(s) failed to build (--keep-going):\n{}",
            failures.len(),
            failures.join("\n")
        ))
    }
}

/// Portage re-reads `env.d` for every package task: returns the reloaded
/// config when `<eroot>/etc/profile.env` changed since `config` was
/// resolved, `None` otherwise (the caller keeps its old path).
// Portage: Scheduler.py, _allocate_config
pub(crate) fn env_d_reloaded(config: &portage_profile::Config) -> Option<portage_profile::Config> {
    if config.envd_eroot.as_os_str().is_empty() || !config.env_d_changed(&config.envd_eroot) {
        return None;
    }
    let mut reloaded = config.clone();
    reloaded.reload_env_d(&config.envd_eroot);
    Some(reloaded)
}

/// The reloaded `(CONFIG_PROTECT, CONFIG_PROTECT_MASK)` pair when
/// `profile.env` changed since the run config was resolved, `None`
/// otherwise (the run-wide values stand).
pub(crate) fn reloaded_config_protect(
    options: &ebuild_merge::MergeOptions,
) -> Option<(String, String)> {
    let reloaded = options
        .resolved_config
        .as_deref()
        .and_then(env_d_reloaded)?;
    let mut probe = ebuild_merge::MergeOptions {
        config_protect: options.config_protect.clone(),
        config_protect_mask: options.config_protect_mask.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    probe.apply_config_protect(&reloaded);
    Some((probe.config_protect, probe.config_protect_mask))
}

/// Arguments of [`buildpkgonly_entry_build_env`].
pub(crate) struct BuildpkgonlyEntryBuildEnvArgs<'a> {
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) entry: &'a GraphEntry,
    pub(crate) candidate: &'a Candidate,
    pub(crate) cpv_slot: &'a str,
    pub(crate) run_wide: &'a [(String, String)],
}

/// [`run_buildpkgonly`]'s per-entry build env: `run_wide` plus the
/// entry's matched `package.env` build vars with the per-package `FEATURES`
/// fold on top, then [`entry_phase_env_tail`]. A free function (not a loop
/// closure) so it is directly unit-testable without a build.
pub(crate) fn buildpkgonly_entry_build_env(
    args: BuildpkgonlyEntryBuildEnvArgs<'_>,
) -> Vec<(String, String)> {
    let BuildpkgonlyEntryBuildEnvArgs {
        config,
        repos,
        entry,
        candidate,
        cpv_slot,
        run_wide,
    } = args;
    // A package task re-reads env.d; recompute `run_wide` from the
    // reloaded config when `profile.env` changed.
    let reloaded = env_d_reloaded(config);
    let (config, run_wide) = match &reloaded {
        Some(r) => (r, run_wide_phase_env(r)),
        None => (config, run_wide.to_vec()),
    };
    let run_wide = run_wide.as_slice();
    let profile_only_variables = config
        .resolved_incremental("PROFILE_ONLY_VARIABLES")
        .unwrap_or_default();
    let mut build_env = run_wide.to_vec();
    build_env.extend(matched_package_env_vars(
        &config.package_env_vars,
        cpv_slot,
        &profile_only_variables,
        run_wide,
    ));
    let run_wide_features = run_wide
        .iter()
        .find(|(k, _)| k == "FEATURES")
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    let calling_features = std::env::var("FEATURES").unwrap_or_default();
    if let Some(features) = resolved_features_for(
        &config.package_env_vars,
        cpv_slot,
        run_wide_features,
        &calling_features,
    ) {
        build_env.push(("FEATURES".to_string(), features.clone()));
        build_env.push(("PORTAGE_FEATURES".to_string(), features));
    }
    build_env.extend(entry_phase_env_tail(
        Some(config),
        repos,
        entry,
        Some(candidate),
    ));
    // A `--buildpkgonly` build is neither a source merge nor a binary
    // install (`EbuildBuild` sets exactly this; the emerge scheduler sets
    // `source` the same way for real merges). `exports_merge_type`
    // (EAPI 4+) is enforced centrally in `apply_eapi_phase_env`.
    // Portage: _emerge/EbuildBuild.py
    if !build_env.iter().any(|(k, _)| k == "MERGE_TYPE") {
        build_env.push(("MERGE_TYPE".to_string(), "buildonly".to_string()));
    }
    // Re-derive the xpak pipe command from the layered env, as the
    // install phases save it and `__dyn_package` reads it back through
    // `${T}/environment`.
    crate::ebuild_package::refresh_entry_compression_command(&mut build_env, Some(config));
    build_env
}
