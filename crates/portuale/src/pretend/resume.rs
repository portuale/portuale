//! `--resume`.

use crate::ebuild_merge::MergeOptions;
use crate::ebuild_phases::ShellBackend;
use crate::emerge_build::StatusMode;
use crate::mtimedb::ResumeOpts;
use crate::pretend::*;

/// Whether `e` already landed: its vdb `CONTENTS` exists and, for a cpv the
/// plan builds twice (charter 2a, `marks`), the boot row is done as soon as
/// anything is installed while the definitive row also needs the installed
/// `USE` to carry the flag the boot build removed. `CONTENTS` alone cannot
/// tell the reduced build from the definitive one.
fn entry_merged(
    root: &Path,
    marks: &crate::mtimedb::BootMarks,
    entries: &[portage_repo::GraphEntry],
    e: &portage_repo::GraphEntry,
) -> bool {
    let Some((_, category, package, version)) = emerge_build::resume_cpv(e) else {
        return false;
    };
    let pf = format!("{package}-{version}");
    // One `stat` of the entry's `CONTENTS` through the root's backend.
    if !ebuild_merge::entry_file_is_regular(root, &category, &pf, "CONTENTS") {
        return false;
    }
    if let Some(flag) = marks.get(&format!("{category}/{pf}")) {
        return e.bootstrap.is_some()
            || ebuild_merge::read_entry_text(root, &category, &pf, "USE")
                .unwrap_or_default()
                .split_whitespace()
                .any(|f| f == flag);
    }
    // A `--cycle-break` cpv has two rows with the same cpv: the transient
    // build is merged when the installed USE matches its forced changes, and
    // the final build only when the installed USE has them reverted.
    let sibling = entries.iter().find(|o| {
        o.cycle_use_changes.is_some()
            && emerge_build::resume_cpv(o)
                .is_some_and(|(_, c, p, v)| c == category && p == package && v == version)
    });
    let installed: Vec<String> = ebuild_merge::read_entry_text(root, &category, &pf, "USE")
        .unwrap_or_default()
        .split_whitespace()
        .map(String::from)
        .collect();
    let matches = |changes: &[(String, bool)]| {
        changes
            .iter()
            .all(|(flag, enabled)| installed.iter().any(|f| f == flag) == *enabled)
    };
    match &e.cycle_use_changes {
        Some(changes) => {
            // The final build's USE also means the transient build already
            // merged, since it is always merged first.
            let final_changes: Vec<(String, bool)> =
                changes.iter().map(|(f, on)| (f.clone(), !*on)).collect();
            matches(changes) || matches(&final_changes)
        }
        None => match sibling.and_then(|t| t.cycle_use_changes.as_ref()) {
            Some(changes) => {
                let final_changes: Vec<(String, bool)> =
                    changes.iter().map(|(f, on)| (f.clone(), !*on)).collect();
                matches(&final_changes)
            }
            None => true,
        },
    }
}

/// The `(kind, category, package, version)` of every entry in `entries`
/// (source or binary) that was supposed to merge but has not landed yet:
/// the resume list for `mtimedb::write_resume_list` on the failure path.
#[cfg(test)]
pub(crate) fn entries_not_merged(
    root: &Path,
    entries: &[portage_repo::GraphEntry],
) -> Vec<crate::mtimedb::ResumeCpv> {
    let marks = emerge_build::boot_marks(entries);
    entries
        .iter()
        .filter(|e| !entry_merged(root, &marks, entries, e))
        .filter_map(emerge_build::resume_cpv)
        .collect()
}

/// A failed run's resume list and the boot marks of the rows in it.
pub(crate) struct ResumeSave {
    pub(crate) mergelist: Vec<crate::mtimedb::ResumeCpv>,
    /// The merge rows still unmerged, without the rows kept only to retry a
    /// pending removal.
    pub(crate) unmerged: Vec<crate::mtimedb::ResumeCpv>,
    pub(crate) boot: crate::mtimedb::BootMarks,
    pub(crate) cycle_break: crate::mtimedb::CycleBreakMarks,
}

/// The resume list a failed run re-saves: the still-unmerged entries, plus
/// any postinst-failed entry, whose merge landed, plus the merged rows whose
/// blocked removal is still installed, so a resume recomputes and retries the
/// removal. Portage never removes a failed entry from the saved list except
/// through a `--keep-going` resume pass, which already re-saved without it
/// (see `MergePassReport::resumed`).
// Portage: Scheduler.py, _do_merge_exit / merge (`_save_resume_list`)
pub(crate) fn unmerged_for_resume_save(
    root: &Path,
    entries: &[portage_repo::GraphEntry],
    marks: &crate::mtimedb::BootMarks,
    report: &emerge_build::MergePassReport,
) -> ResumeSave {
    let removal_anchors: std::collections::HashSet<(String, String)> = entries
        .iter()
        .filter_map(|e| {
            let portage_repo::PretendOutcome::Uninstall { version } = &e.outcome else {
                return None;
            };
            let pf = format!("{}-{version}", e.package);
            crate::ebuild_merge::entry_file_is_regular(root, &e.category, &pf, "CONTENTS")
                .then(|| e.required_by.clone())
        })
        .flatten()
        .collect();
    let still_pending = |e: &portage_repo::GraphEntry| {
        let cp = (e.category.clone(), e.package.clone());
        !entry_merged(root, marks, entries, e)
            || (!report.resumed && report.postinst_failed.contains(&cp))
    };
    let unmerged: Vec<_> = entries
        .iter()
        .filter(|e| still_pending(e))
        .filter_map(emerge_build::resume_cpv)
        .collect();
    let kept: Vec<portage_repo::GraphEntry> = entries
        .iter()
        .filter(|e| {
            still_pending(e) || removal_anchors.contains(&(e.category.clone(), e.package.clone()))
        })
        .cloned()
        .collect();
    let mergelist: Vec<_> = kept.iter().filter_map(emerge_build::resume_cpv).collect();
    ResumeSave {
        boot: emerge_build::marks_in(marks, &mergelist),
        cycle_break: emerge_build::cycle_break_marks(root, &kept),
        mergelist,
        unmerged,
    }
}

/// Merge the saved `myopts` with the current command line: the current
/// options win (`resume_opts.update(myopts)`).
// Portage: _emerge/actions.py, action_build
pub(super) fn merge_resume_opts(saved: ResumeOpts, cli: &EmergeOpts<'_>) -> ResumeOpts {
    ResumeOpts {
        quiet: saved.quiet || cli.quiet,
        quiet_build: cli.quiet_build.or(saved.quiet_build),
        jobs: if cli.jobs_given {
            Some(cli.jobs)
        } else {
            saved.jobs
        },
        keep_going: cli.keep_going.unwrap_or(saved.keep_going),
        buildpkg: cli.buildpkg_opt.or(saved.buildpkg),
        ..saved
    }
}

/// Arguments of [`fill_resume_use_display`].
struct FillResumeUseDisplayArgs<'a> {
    repos: &'a [RepoConfig],
    categories: &'a portage_repo::Categories,
    config_root: &'a Path,
    config: &'a portage_profile::Config,
}

/// Fill a resumed source entry's verbose USE display from its ebuild.
fn fill_resume_use_display(
    entry: &mut portage_repo::GraphEntry,
    args: FillResumeUseDisplayArgs<'_>,
) {
    let portage_repo::PretendOutcome::New { version } = &entry.outcome else {
        return;
    };
    let display = portage_repo::skipped_update_use_display_for(
        portage_repo::CategoryGate::new(args.repos, args.categories, args.config_root),
        args.config,
        &entry.category,
        &entry.package,
        version,
    );
    entry.use_expand_display = display.clone();
    entry.use_expand_display_p = display;
}

/// Arguments of [`run_resume`].
pub(crate) struct RunResumeArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) config_root: &'a Path,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) skipfirst: bool,
    pub(crate) pretend: bool,
    pub(crate) color_opt: Option<bool>,
    pub(crate) jobs: usize,
    pub(crate) load_average: Option<f64>,
    pub(crate) shell: ebuild_phases::ShellBackend,
    pub(crate) debug: bool,
    /// Suppresses the post-merge info-regen einfo lines like every other
    /// action's.
    pub(crate) quiet: bool,
    /// Whether to offer the `--read-news` prompt when the pre-resolution
    /// notice printed.
    pub(crate) ask: bool,
    pub(crate) read_news: bool,
    /// The run's options, for `--fetchonly`/`--fetch-all-uri` on a resume.
    pub(crate) opts: &'a EmergeOpts<'a>,
}

/// `emerge --resume [--skipfirst] [--pretend]`: replay the saved resume
/// mergelist. With `--pretend`, print the saved list and stop; otherwise
/// build + merge each entry in order (`--skipfirst` drops the first). On
/// success clear the resume list and record the saved `favorites` in the
/// world file (honouring the recorded `--oneshot` / `--onlydeps`); on
/// failure re-save the still-unmerged tail with the same `myopts`.
/// Portage: _emerge/actions.py
pub(crate) fn run_resume(args: RunResumeArgs<'_>) -> ExitCode {
    let RunResumeArgs {
        root,
        config_root,
        config,
        skipfirst,
        pretend,
        color_opt,
        quiet,
        ask,
        read_news,
        opts: emerge_opts,
        ..
    } = args;
    let color = Colorizer::new(color::resolve_havecolor(color_opt));
    let repos = match portage_repo::find_repos(config_root) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("emerge: {e}");
            return ExitCode::from(1);
        }
    };
    // The GLEP 42 pre-resolution notice prints here too (resume handling
    // lives inside `action_build`), even when the resume list turns out
    // missing or empty below. Gated on non-`--pretend`.
    // Portage: _emerge/actions.py, run_action
    let resume_pre_printed = if !pretend {
        display_news_notice_if_any(&repos, root, config, &color)
    } else {
        false
    };
    // An interrupted news prompt exits before `action_build`.
    // Portage: _emerge/UserQuery.py, query
    if offer_news_reading(OfferNewsReadingArgs {
        ask,
        read_news,
        notice_printed: resume_pre_printed,
        color: &color,
    }) {
        return ExitCode::from(130);
    }
    let Some((favorites, mut mergelist, saved_opts)) = crate::mtimedb::read_resume_list(root)
    else {
        // No usable resume list: Portage's `action_build` prints this on
        // stdout and exits 0, ahead of `post_emerge` (which, with nothing
        // merged, prints only on a `--pretend` run).
        // Portage: _emerge/actions.py, action_build
        println!(
            "{}",
            color.c("darkgreen", "emerge: It seems we have nothing to resume...")
        );
        pretend_end_news_notice(pretend, &repos, root, config, &color);
        return ExitCode::SUCCESS;
    };
    // The saved `myopts` seed the run and the current command line
    // overrides them (`resume_opts.update(myopts)`), so a `-q` run's
    // resume stays quiet and the re-save keeps what either side set.
    // Portage: _emerge/actions.py, action_build
    let opts = merge_resume_opts(saved_opts, emerge_opts);
    // The info-dir check reads the command line's own `--quiet` only:
    // Portage's `adjust_config` for a resume never reaches the settings
    // that check uses (oracle probe).
    let cmdline_quiet = quiet;
    let quiet = opts.quiet;
    let mut boot = crate::mtimedb::read_resume_bootstrap(root);
    let mut cycle_break = crate::mtimedb::read_resume_cycle_break(root);
    let planned = crate::mtimedb::read_resume_planned_removals(root);
    if skipfirst && !mergelist.is_empty() {
        // A `--cycle-break` transient build shares its entry with the final
        // build, so skipping the first entry skips every copy of it.
        let first = mergelist[0].clone();
        mergelist.retain(|e| *e != first);
    }
    // The local binary pool for resumed `Binary` rows, so a resumed binary
    // names the same `::repo` a fresh merge would. Built once even when the
    // list turns out all-source.
    // Portage: depgraph.py, _loadResumeCommand
    // A binary row saved with its build resumes that build or none.
    let saved = crate::mtimedb::read_resume_binpkgs(root);
    // The saved identity comes from a `$PKGDIR` scan, so scan it again: the
    // index file alone may lack the size and time of a package.
    let scanned;
    let config = if saved.is_empty() || config.scanned_binpkgs.is_some() {
        config
    } else {
        let mut with_scan = config.clone();
        match crate::binpkg::populate_local_pkgdir(
            Path::new(&config.pkgdir),
            super::pkgdir_index_trusted(config),
            super::pkgdir_gpkg_only(config),
        ) {
            Ok(entries) => with_scan.scanned_binpkgs = Some(entries),
            Err(e) => {
                eprintln!("emerge: scanning {}: {e}", config.pkgdir);
                return ExitCode::from(1);
            }
        }
        scanned = with_scan;
        &scanned
    };
    let resume_bin_index = portage_repo::build_local_binpkg_index(config);
    let found = emerge_build::find_saved_binpkgs(emerge_build::FindSavedBinpkgsArgs {
        config,
        root,
        local: &resume_bin_index,
        saved: &saved,
        mergelist: &mergelist,
    });
    // The tree and the configuration may have changed since the list was
    // saved, and `--skipfirst` may have dropped a row another one needs.
    let nodeps = emerge_opts.nodeps || opts.nodeps;
    {
        let args = emerge_build::RevalidateArgs {
            root,
            repos: &repos,
            config,
            binary_index: &resume_bin_index,
            saved_binpkgs: &found,
            nodeps,
            excluded: &emerge_opts.excluded,
            boot: &boot,
            cycle_break: &cycle_break,
        };
        emerge_build::revalidate_rows(&args, &mut mergelist);
        emerge_build::order_rows(&args, &mut mergelist);
    }
    // Dropping the boot row keeps the mark (the definitive row still has to
    // replace the reduced build); dropping the definitive one drops it.
    boot = emerge_build::marks_in(&boot, &mergelist);
    cycle_break = emerge_build::cycle_break_marks_in(&cycle_break, &mergelist, root);
    let ctx = ResumeContext {
        args: &args,
        config,
        repos,
        color,
        favorites,
        mergelist,
        opts,
        quiet,
        cmdline_quiet,
        boot,
        cycle_break,
        planned,
        saved,
        found,
        resume_bin_index,
        nodeps,
    };
    if ctx.mergelist.is_empty() {
        return finish_empty_resume_list(&ctx);
    }
    let mut entries = build_resume_entries(&ctx);

    // `emerge --resume --fetchonly`: fetch the saved list's sources, merge
    // nothing; `-p` lists their URIs. The saved list stays as it is.
    // Portage: _emerge/actions.py (`action_build`), Scheduler.py (fetchonly)
    if emerge_opts.fetchonly {
        return run_resume_fetchonly(&ctx, &entries);
    }

    if let Err(code) = check_resume_required_use(&ctx) {
        return code;
    }

    // The saved list holds merge rows only, so the blocker removals are
    // worked out again from the current tree and vdb.
    // Portage: depgraph.py, _resume_depgraph
    if let Err(code) = apply_resume_blocker_removals(&ctx, &mut entries) {
        return code;
    }

    if let Some(code) = display_resume_and_save(&ctx, &entries) {
        return code;
    }

    if let Some(code) = run_resume_merge_pass(&ctx, &entries) {
        return code;
    }

    finish_resume_success(&ctx, &entries)
}

/// Fixed inputs and saved state of one `--resume` run.
struct ResumeContext<'a, 'b> {
    args: &'a RunResumeArgs<'b>,
    config: &'a portage_profile::Config,
    repos: Vec<RepoConfig>,
    color: Colorizer,
    favorites: Vec<String>,
    mergelist: Vec<crate::mtimedb::ResumeCpv>,
    opts: ResumeOpts,
    quiet: bool,
    cmdline_quiet: bool,
    boot: crate::mtimedb::BootMarks,
    cycle_break: crate::mtimedb::CycleBreakMarks,
    planned: crate::mtimedb::PlannedRemovals,
    saved: Vec<crate::mtimedb::ResumeBinpkg>,
    found: emerge_build::SavedBinpkgs,
    resume_bin_index: std::sync::Arc<portage_repo::BinaryIndex>,
    nodeps: bool,
}

/// Finishes a resume whose saved list is empty after revalidation.
fn finish_empty_resume_list(ctx: &ResumeContext<'_, '_>) -> ExitCode {
    // `--skipfirst` or the revalidation dropped every entry. Portage
    // still re-resolves the empty list: a display run (`--pretend`, `--tree`, `--verbose`)
    // prints the banner and then says there is nothing to resume, while
    // a merge run prints `*** Resuming merge...`, merges nothing and
    // re-saves the empty list.
    // Portage: _emerge/actions.py, action_build; Scheduler.py, _calc_resume_list
    let display =
        ctx.args.pretend || ctx.args.opts.tree || (ctx.args.opts.verbose > 0 && !ctx.quiet);
    let notice = super::gates::resolution_notice_shown(
        ctx.quiet || ctx.args.opts.debug,
        ctx.args.opts.nodeps,
    );
    if display {
        if !ctx.quiet {
            let banner = if ctx.args.opts.tree {
                "These are the packages that would be merged, in reverse order:"
            } else {
                "These are the packages that would be merged, in order:"
            };
            println!("\n{}\n", ctx.color.c("darkgreen", banner));
            if notice {
                println!("Calculating dependencies ... done!");
                print!("{}", super::timing_line(&ctx.color, None));
            }
        }
        println!(
            "{}",
            ctx.color
                .c("darkgreen", "emerge: It seems we have nothing to resume...")
        );
        pretend_end_news_notice(
            ctx.args.pretend,
            &ctx.repos,
            ctx.args.root,
            ctx.config,
            &ctx.color,
        );
        return ExitCode::SUCCESS;
    }
    let fav_refs: Vec<&str> = ctx.favorites.iter().map(String::as_str).collect();
    let _ = crate::mtimedb::write_resume_list_full(
        ctx.args.root,
        &fav_refs,
        &ctx.mergelist,
        &ctx.opts,
        &ctx.boot,
        &ctx.cycle_break,
        &ctx.planned,
        &ctx.saved,
    );
    if notice {
        println!("Calculating dependencies ... done!");
        print!("{}", super::timing_line(&ctx.color, None));
    }
    println!("{}", ctx.color.c("GOOD", "*** Resuming merge..."));
    ExitCode::SUCCESS
}

/// Builds the resumed rows from the saved mergelist and applies their marks.
fn build_resume_entries(ctx: &ResumeContext<'_, '_>) -> Vec<portage_repo::GraphEntry> {
    let categories = ctx
        .args
        .pretend
        .then(|| portage_repo::Categories::load_quiet(&ctx.repos, ctx.args.config_root));
    let mut entries: Vec<portage_repo::GraphEntry> = ctx
        .mergelist
        .iter()
        .map(|(kind, c, p, v)| {
            let source = match kind {
                crate::mtimedb::ResumeEntryKind::Ebuild => portage_repo::CandidateSource::Ebuild,
                crate::mtimedb::ResumeEntryKind::Binary => portage_repo::CandidateSource::Binary,
            };
            // A resumed binary entry re-resolves its `::repo` from the
            // binary pool, never from the ebuild repos.
            // Portage: depgraph.py, _loadResumeCommand
            let build = ctx
                .found
                .get(&format!("{c}/{p}-{v}"))
                .filter(|_| source == portage_repo::CandidateSource::Binary)
                .and_then(|saved| saved.found.as_ref())
                .map(|f| &f.candidate);
            let binary_repo = if let Some(candidate) = build {
                Some(candidate.repo_name.clone())
            } else if source == portage_repo::CandidateSource::Binary {
                emerge_build::resume_binary_repo(emerge_build::ResumeBinaryRepoArgs {
                    local: ctx.resume_bin_index.as_ref(),
                    binrepos: &ctx.config.binrepos,
                    root: ctx.args.root,
                    category: c,
                    package: p,
                    version: v,
                })
            } else {
                None
            };
            let mut entry = emerge_build::resume_entry(emerge_build::ResumeEntryArgs {
                category: c,
                package: p,
                version: v,
                source,
                repos: &ctx.repos,
                binary_repo: binary_repo.as_deref(),
            });
            if let Some(candidate) = build {
                entry.build_id = candidate.build_id.clone();
                entry.build_time = candidate.build_time;
                entry.remote_binary = candidate.remote;
            }
            // The `mtimedb` resume list records only `cat/pkg-ver`, so the
            // resolver's `use_flags_display` population is skipped here.
            // Recompute it for a source build: an empty one makes a
            // USE-conditional ebuild `die` in `src_compile`. A binary entry
            // carries its own baked USE, so it needs nothing here.
            if source == portage_repo::CandidateSource::Ebuild {
                entry.use_flags_display =
                    portage_repo::candidate_use_flags_display(&ctx.repos, ctx.config, c, p, v);
                entry.interactive =
                    portage_repo::candidate_interactive(&ctx.repos, ctx.config, c, p, v);
                if let Some(categories) = &categories {
                    fill_resume_use_display(
                        &mut entry,
                        FillResumeUseDisplayArgs {
                            repos: &ctx.repos,
                            categories,
                            config_root: ctx.args.config_root,
                            config: ctx.config,
                        },
                    );
                }
            }
            entry
        })
        .collect();
    emerge_build::apply_boot_marks(&mut entries, &ctx.boot);
    emerge_build::apply_cycle_break_marks(&mut entries, &ctx.cycle_break);
    entries
}

/// The `--resume --fetchonly` action.
fn run_resume_fetchonly(
    ctx: &ResumeContext<'_, '_>,
    entries: &[portage_repo::GraphEntry],
) -> ExitCode {
    if ctx.args.pretend {
        println!(
            "\n{}\n",
            ctx.color.c(
                "darkgreen",
                "These are the packages that would be fetched, in order:"
            )
        );
    }
    if super::gates::resolution_notice_shown(ctx.quiet || ctx.args.opts.debug, ctx.args.opts.nodeps)
    {
        println!("Calculating dependencies ... done!");
        print!("{}", super::timing_line(&ctx.color, None));
    }
    println!("*** Resuming merge...");
    ExitCode::from(super::run_fetchonly_action(super::FetchonlyActionArgs {
        opts: ctx.args.opts,
        entries,
        config: ctx.config,
        repos: &ctx.repos,
        root: ctx.args.root,
        config_root: ctx.args.config_root,
    }))
}

/// Refuses a resumed list whose rows break `REQUIRED_USE`.
fn check_resume_required_use(ctx: &ResumeContext<'_, '_>) -> Result<(), ExitCode> {
    let broken = emerge_build::rows_breaking_required_use(
        &emerge_build::RevalidateArgs {
            root: ctx.args.root,
            repos: &ctx.repos,
            config: ctx.config,
            binary_index: ctx.resume_bin_index.as_ref(),
            saved_binpkgs: &ctx.found,
            nodeps: ctx.nodeps,
            excluded: &ctx.args.opts.excluded,
            boot: &ctx.boot,
            cycle_break: &ctx.cycle_break,
        },
        &ctx.mergelist,
    );
    if !broken.is_empty() {
        eprintln!("\n!!! Error: The resumed package list cannot be built as configured.\n");
        for line in &broken {
            eprintln!("  {line}");
        }
        return Err(ExitCode::from(1));
    }
    Ok(())
}

/// Recomputes and applies the blocker removals for the resumed rows.
fn apply_resume_blocker_removals(
    ctx: &ResumeContext<'_, '_>,
    entries: &mut Vec<portage_repo::GraphEntry>,
) -> Result<(), ExitCode> {
    if ctx.nodeps {
        return Ok(());
    }
    let seed_atoms = super::world::read_world_atoms(ctx.args.root).unwrap_or_default();
    // The saved binhost builds are not in the local pool.
    let blocker_index = ctx.resume_bin_index.with_records(
        ctx.found
            .values()
            .filter_map(|saved| saved.found.as_ref())
            .filter(|f| f.candidate.remote)
            .map(|f| f.record.clone())
            .collect(),
    );
    let pass = {
        let entries_ref: &[portage_repo::GraphEntry] = entries;
        portage_repo::resume_blocker_removals(portage_repo::ResumeBlockerRemovalsArgs {
            root: ctx.args.root,
            config_root: ctx.args.config_root,
            config: ctx.config,
            repos: &ctx.repos,
            binary_index: &blocker_index,
            entries: entries_ref,
            seed_atoms: &seed_atoms,
        })
    };
    let removed = pass.causes.iter().map(|c| c.cpv.clone()).collect();
    let mut unresolved = pass.unresolved;
    unresolved.extend(emerge_build::rows_broken_by_removals(
        &emerge_build::RevalidateArgs {
            root: ctx.args.root,
            repos: &ctx.repos,
            config: ctx.config,
            binary_index: ctx.resume_bin_index.as_ref(),
            saved_binpkgs: &ctx.found,
            nodeps: ctx.nodeps,
            excluded: &ctx.args.opts.excluded,
            boot: &ctx.boot,
            cycle_break: &ctx.cycle_break,
        },
        &ctx.mergelist,
        &removed,
    ));
    if !unresolved.is_empty() {
        eprintln!(
            "\n!!! Error: The resumed package list contains packages which cannot be \
             installed at the same time on the same system.\n"
        );
        for line in &unresolved {
            eprintln!("  {line}");
        }
        return Err(ExitCode::from(1));
    }
    emerge_build::place_removals(entries, pass.removals);
    emerge_build::attach_resumed_blockers(
        &emerge_build::RevalidateArgs {
            root: ctx.args.root,
            repos: &ctx.repos,
            config: ctx.config,
            binary_index: ctx.resume_bin_index.as_ref(),
            saved_binpkgs: &ctx.found,
            nodeps: ctx.nodeps,
            excluded: &ctx.args.opts.excluded,
            boot: &ctx.boot,
            cycle_break: &ctx.cycle_break,
        },
        entries,
    );
    for line in emerge_build::planned_removals_notice(ctx.args.root, &ctx.planned, &pass.causes) {
        eprintln!("{line}");
    }
    Ok(())
}

/// Shows the resumed list under `--pretend` and re-saves the list to merge.
fn display_resume_and_save(
    ctx: &ResumeContext<'_, '_>,
    entries: &[portage_repo::GraphEntry],
) -> Option<ExitCode> {
    // `emerge --resume --pretend`: show the saved list and stop, merging
    // nothing and touching neither the resume list nor `world`. An entry
    // whose cpv is already installed renders `[ebuild R]` (Portage's
    // re-resolution); the rest render `[ebuild N ...]`.
    // Portage: _emerge/actions.py
    let display_entries = resume_display_entries(ctx.args.root, entries);
    if let Some(code) = resume_pretend(ResumePretendArgs {
        pretend: ctx.args.pretend,
        quiet: ctx.quiet,
        nodeps: ctx.args.opts.nodeps,
        debug: ctx.args.opts.debug,
        verbose: ctx.args.opts.verbose > 0,
        entries: &display_entries,
        root: ctx.args.root,
        opts: ctx.opts,
        color: ctx.color,
        repos: &ctx.repos,
        config: ctx.config,
    }) {
        return Some(code);
    }

    // A resumed run re-saves before merging too: this drops a
    // `--skipfirst`-skipped head and leaves exactly the tail behind if
    // this run is itself killed. A preview never touches the list.
    // Portage: Scheduler.merge, _save_resume_list
    let fav_refs: Vec<&str> = ctx.favorites.iter().map(String::as_str).collect();
    let _ = crate::mtimedb::write_resume_list_full(
        ctx.args.root,
        &fav_refs,
        &ctx.mergelist,
        &ctx.opts,
        &ctx.boot,
        &ctx.cycle_break,
        &ctx.planned,
        &ctx.saved,
    );

    // Portage re-resolves the saved list (`resume_depgraph`) and then
    // `Scheduler.merge` prints the banner, ahead of the interactive-task
    // notice below.
    // Portage: _emerge/actions.py, Scheduler.py (merge, `*** Resuming merge...`)
    if super::gates::resolution_notice_shown(ctx.quiet || ctx.args.opts.debug, ctx.args.opts.nodeps)
    {
        println!("Calculating dependencies ... done!");
        print!("{}", super::timing_line(&ctx.color, None));
    }
    println!("{}", ctx.color.c("GOOD", "*** Resuming merge..."));
    None
}

/// Builds the resumed merge options and runs the merge.
fn run_resume_merge_pass(
    ctx: &ResumeContext<'_, '_>,
    entries: &[portage_repo::GraphEntry],
) -> Option<ExitCode> {
    let mut merge_options = ebuild_merge::MergeOptions::from_env(ctx.args.shell, ctx.args.debug);
    merge_options.noconfmem |= ctx.args.opts.noconfmem;
    // Real `preinst_mask()`: config-resolved `INSTALL_MASK` + the
    // `no{man,info,doc}` `FEATURES` fold (the env read `from_env` did is
    // the `ebuild <file> merge` fallback -- override it here like the
    // non-resume `emerge` path does).
    (
        merge_options.install_mask,
        merge_options.install_mask_prunes_usr_share,
    ) = config_install_mask(ctx.config);
    merge_options.set_resolved_features(&config_features_string(ctx.config));
    // `CONFIG_PROTECT[_MASK]` from the resolved config, as the non-resume
    // `emerge` path does.
    merge_options.apply_config_protect(ctx.config);
    merge_options.apply_collision_ignore(ctx.config);
    merge_options.apply_package_empty_abort(ctx.config);
    merge_options.apply_distdir(ctx.config);
    // The run-wide phase env and `package.env` vars the non-resume
    // `emerge` path resolves (see `run_wide_phase_env` there):
    // a resumed source build is a genuine build and needs the same phase
    // env -- without these a resumed `src_compile` sees `CFLAGS=""`.
    // (The per-entry resolved `USE` already flows via
    // `candidate_use_flags_display` above.)
    merge_options.build_env = crate::emerge_build::run_wide_phase_env(ctx.config);
    merge_options.resolved_config = Some(std::sync::Arc::new(ctx.config.clone()));
    merge_options.package_env_vars = ctx.config.package_env_vars.clone();
    // The saved `myopts` replays the scope the original run used; unset
    // means Portage's `deep` default.
    merge_options.merge_wait_scope = ctx.opts.merge_wait_scope.unwrap_or_default();
    // An all-source list goes through `run_source_merge`; a list with a
    // resumed binary entry goes through `run_merge_plan` instead (the
    // resume mergelist can mix both). The saved `myopts` carries no
    // `--quiet`/`--verbose`, so the display is serial unless `-j` > 1.
    let jobs = ctx.opts.jobs.unwrap_or(ctx.args.jobs);
    let resume_mode = emerge_build::scheduler_status_mode(
        jobs,
        ctx.quiet,
        ctx.opts.quiet_build,
        entries.len(),
        false,
    );
    let (resume_mode, jobs) = emerge_build::apply_interactive_tasks(
        resume_mode,
        jobs,
        entries,
        ctx.args.root,
        &ctx.color,
    );
    resume_merge(ResumeMergeArgs {
        entries,
        repos: &ctx.repos,
        root: ctx.args.root,
        portage_tmpdir: ctx.args.portage_tmpdir,
        merge_options: &merge_options,
        capture_log: ctx.opts.quiet_build.unwrap_or(false) || ctx.quiet,
        jobs,
        load_average: ctx.args.load_average,
        resume_mode,
        shell: ctx.args.shell,
        debug: ctx.args.debug,
        config: ctx.config,
        favorites: &ctx.favorites,
        boot: &ctx.boot,
        planned: &ctx.planned,
        binpkgs: &ctx.saved,
        buildpkg_exclude: &ctx.args.opts.buildpkg_exclude,
        opts: ctx.opts,
        color: ctx.color,
    })
}

/// Clears the resume list, records favorites and prints the post-merge tails.
fn finish_resume_success(
    ctx: &ResumeContext<'_, '_>,
    entries: &[portage_repo::GraphEntry],
) -> ExitCode {
    crate::mtimedb::clear_resume_list(ctx.args.root);
    let fav_refs: Vec<&str> = ctx.favorites.iter().map(String::as_str).collect();
    // The saved `favorites` are only world-recorded when the original run
    // would have recorded them (recorded `--oneshot`/`--onlydeps`).
    if let Err(e) = update_world_file(UpdateWorldFileArgs {
        root: ctx.args.root,
        target_atoms: &fav_refs,
        entries,
        system_atoms: &[],
        repos: &ctx.repos,
        oneshot: ctx.opts.oneshot,
        onlydeps: ctx.opts.onlydeps,
    }) {
        eprintln!("emerge: {e}");
        return ExitCode::from(1);
    }

    // The info-dir regen fires after a `--resume` too (the vdb changed),
    // before the preserved-libs advisory.
    // Portage: post_emerge.py, post_emerge
    let noinfo = config_features_list(ctx.config)
        .iter()
        .any(|t| t == "noinfo");
    if let Err(e) = crate::info_files::post_merge_info_update(
        ctx.args.root,
        &ctx.color,
        ctx.cmdline_quiet,
        noinfo,
    ) {
        eprintln!("emerge: {e}");
        return ExitCode::from(1);
    }
    crate::preserved_libs::show_preserved_libs_notice(ctx.args.root, &ctx.color, false, false);
    // The GLEP 42 notice prints a second time once the resumed merge
    // changed the vdb.
    // Portage: post_emerge.py, post_emerge
    display_news_notice_if_any(&ctx.repos, ctx.args.root, ctx.config, &ctx.color);

    ExitCode::SUCCESS
}

/// The `--resume --pretend` display entries: Portage re-resolves the saved
/// mergelist (`resume_depgraph`), so an entry whose exact cpv is already
/// installed (a failed `pkg_postinst` lands the vdb entry) renders
/// `[ebuild R]`, not `[ebuild N]`. The saved list pins `=cpv`, so a vdb
/// `CONTENTS` check for that cpv is the whole re-resolution. The merge
/// entries themselves are never flipped: the retry must rebuild regardless.
// Portage: _emerge/actions.py (resume path), depgraph.py, _loadResumeCommand
pub(crate) fn resume_display_entries(
    root: &Path,
    entries: &[portage_repo::GraphEntry],
) -> Vec<portage_repo::GraphEntry> {
    entries
        .iter()
        .map(|e| {
            let mut display = e.clone();
            if let portage_repo::PretendOutcome::New { version } = &e.outcome
                && crate::ebuild_merge::entry_file_is_regular(
                    root,
                    &e.category,
                    &format!("{}-{version}", e.package),
                    "CONTENTS",
                )
            {
                display.outcome = portage_repo::PretendOutcome::Reinstall {
                    version: version.clone(),
                    changed_flags: Vec::new(),
                    deps_changed: false,
                    slot_changed: false,
                    rebuilt_binary: false,
                    new_repo: false,
                    slot_operator_rebuild: false,
                };
            }
            display
        })
        .collect()
}

/// The values [`resume_pretend`] reads from its caller.
pub(crate) struct ResumePretendArgs<'a> {
    pub(crate) pretend: bool,
    pub(crate) quiet: bool,
    pub(crate) nodeps: bool,
    /// `--debug`: the spinner's QUIET mode, so no resolution notice.
    pub(crate) debug: bool,
    /// `--verbose`: show the repository, USE display and fetch size.
    pub(crate) verbose: bool,
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) root: &'a Path,
    pub(crate) opts: ResumeOpts,
    pub(crate) color: Colorizer,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) config: &'a Config,
}

/// The `--resume --pretend` display.
pub(crate) fn resume_pretend(args: ResumePretendArgs<'_>) -> Option<ExitCode> {
    let ResumePretendArgs {
        pretend,
        quiet,
        nodeps,
        debug,
        verbose,
        entries,
        root,
        opts,
        color,
        repos,
        config,
    } = args;
    if pretend {
        // The banner and calculation notice precede the rows like any
        // completed `--pretend` resolve.
        // Portage: _emerge/actions.py, action_build; depgraph.py, display
        if !quiet {
            println!(
                "\n{}\n",
                color.c(
                    "darkgreen",
                    "These are the packages that would be merged, in order:"
                )
            );
            if super::gates::resolution_notice_shown(quiet || debug, nodeps) {
                println!("Calculating dependencies ... done!");
                print!("{}", super::timing_line(&color, None));
            }
        }
        let mut blocker_lines: Vec<String> = Vec::new();
        for (i, _entry) in entries.iter().enumerate() {
            print_entry_line(PrintEntryLineArgs {
                entries,
                root,
                index: i,
                indent: "",
                ordered: true,
                top_level_pkgs: &HashSet::new(),
                onlydeps: false,
                oneshot: opts.oneshot,
                verbose,
                quiet,
                alphabetical: false,
                columns: false,
                columnwidth: 0,
                running_root: None,
                color: &color,
                system_atoms: &[],
                world_atoms: &[], // `--resume --pretend` never re-resolves, so it can't
                // know about slot-operator rebuilds -- see the marker
                // caveat above.
                force_reinstall_cps: &HashSet::new(),
                blocker_lines: &mut blocker_lines, // No resolve ran, so no masked-dependency,
                // USE-unsatisfied or plain-miss disclosure either (any
                // NVC entry here renders the bare line).
                masked_deps: &[],
                use_unsat_deps: &[],
                plain_miss_deps: &[],
                force_sizes: false,
                circular: &HashMap::new(),
            });
        }
        // Portage reaches `post_emerge` after the `--resume --pretend`
        // display too.
        pretend_end_news_notice(pretend, repos, root, config, &color);
        return Some(ExitCode::SUCCESS);
    }
    None
}

/// The values [`resume_merge`] reads from its caller.
pub(crate) struct ResumeMergeArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) merge_options: &'a MergeOptions,
    pub(crate) capture_log: bool,
    pub(crate) jobs: usize,
    pub(crate) load_average: Option<f64>,
    pub(crate) resume_mode: StatusMode,
    pub(crate) shell: ShellBackend,
    pub(crate) debug: bool,
    pub(crate) config: &'a Config,
    pub(crate) favorites: &'a [String],
    /// The saved list's boot marks, re-saved with the unmerged tail.
    pub(crate) boot: &'a crate::mtimedb::BootMarks,
    /// The original plan's removals, re-saved unchanged.
    pub(crate) planned: &'a crate::mtimedb::PlannedRemovals,
    /// The saved binary builds, re-saved with the unmerged tail.
    pub(crate) binpkgs: &'a [crate::mtimedb::ResumeBinpkg],
    /// `--buildpkg-exclude` from the current command line.
    pub(crate) buildpkg_exclude: &'a [String],
    pub(crate) opts: ResumeOpts,
    pub(crate) color: Colorizer,
}

/// Run the resumed merge and report its failure.
pub(crate) fn resume_merge(args: ResumeMergeArgs<'_>) -> Option<ExitCode> {
    let ResumeMergeArgs {
        entries,
        repos,
        root,
        portage_tmpdir,
        merge_options,
        capture_log,
        jobs,
        load_average,
        resume_mode,
        shell,
        debug,
        config,
        favorites,
        boot,
        planned,
        binpkgs,
        buildpkg_exclude,
        opts,
        color,
    } = args;
    let mut package_options = package_options_from_env(
        shell,
        debug,
        Some(&config_features_string(config)),
        Some(config),
    );
    if let Some(header) = package_options.pkgindex_header.as_mut() {
        portage_profile::pkgindex_header_apply_buildpkg_opt(header, opts.buildpkg);
    }
    let buildpkg = buildpkg_from_config(opts.buildpkg, config).then_some(&package_options);
    let merge_result = if entries
        .iter()
        .all(|e| e.source == portage_repo::CandidateSource::Ebuild)
    {
        emerge_build::run_source_merge(emerge_build::RunSourceMergeArgs {
            entries,
            repos,
            root,
            portage_tmpdir,
            options: merge_options,
            keep_going: opts.keep_going,
            buildpkg,
            buildpkg_exclude,
            jobs,
            load_average,
            capture_log,
            mode: resume_mode,
        })
    } else if let Err(e) =
        emerge_build::verify_source_manifests(emerge_build::VerifySourceManifestsArgs {
            entries,
            repos,
            options: merge_options,
        })
    {
        Err(emerge_build::MergePassError::from(e))
    } else {
        emerge_getbinpkg::run_merge_plan(emerge_getbinpkg::RunMergePlanArgs {
            entries,
            config,
            repos,
            root,
            pkgdir: &package_options.pkgdir,
            portage_tmpdir,
            merge_options,
            keep_going: opts.keep_going,
            buildpkg,
            buildpkg_exclude,
            jobs,
            mode: resume_mode,
        })
    };
    if let Err(e) = merge_result {
        let still = unmerged_for_resume_save(root, entries, boot, &e.report);
        let fav_refs: Vec<&str> = favorites.iter().map(String::as_str).collect();
        // A failure with nothing unmerged leaves the per-merge shrink's
        // own tail alone.
        if !still.mergelist.is_empty() {
            let _ = crate::mtimedb::write_resume_list_full(
                root,
                &fav_refs,
                &still.mergelist,
                &opts,
                &still.boot,
                &still.cycle_break,
                planned,
                binpkgs,
            );
        }
        // A merge-time binpkg digest/missing-file failure already printed
        // its own tail: no `emerge:` line. The silent resume re-save above
        // stays; Portage keeps the list resumable too. A failure the merge
        // loop already reported adds no `emerge:` line either.
        if !crate::emerge_getbinpkg::is_binpkg_digest_failure(&e.message)
            && !crate::emerge_getbinpkg::is_binpkg_missing_failure(&e.message)
            && !emerge_build::is_reported_failure(&e.message)
        {
            eprintln!("emerge: {}", e.message);
        }
        // The notice prints when the vdb changed (at least one resumed
        // entry landed); see `merge_failure_news_notice`.
        merge_failure_news_notice(
            still.unmerged.len() < entries.len(),
            repos,
            root,
            config,
            &color,
        );
        return Some(ExitCode::from(1));
    }
    None
}
