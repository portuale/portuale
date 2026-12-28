//! The counts and summary lines under the merge list, and the redisplay before a merge.

use crate::pretend::*;
use portage_profile::Config;
use portage_repo::GraphResult;
use portage_repo::RepoConfig;
use std::path::PathBuf;

/// The values [`show_merge_list_summary`] reads from its caller.
pub(crate) struct ShowMergeListSummaryArgs<'a> {
    pub(crate) show_merge_list: bool,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) circular_forced_display: bool,
    pub(crate) rendered_rows: &'a [(usize, bool)],
    pub(crate) display_entries: &'a [GraphEntry],
    pub(crate) disp_verbose: bool,
    pub(crate) disp_quiet: bool,
    pub(crate) display_list_suppressed: bool,
    pub(crate) root: &'a Path,
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) color: &'a Colorizer,
    pub(crate) result: &'a GraphResult,
    pub(crate) disp_tree: bool,
}

/// The counts and summary lines under the merge list, and the redisplay before a merge.
pub(crate) fn show_merge_list_summary(args: ShowMergeListSummaryArgs<'_>) {
    let ShowMergeListSummaryArgs {
        opts,
        circular_forced_display,
        rendered_rows,
        display_entries,
        show_merge_list,
        disp_verbose,
        disp_quiet,
        display_list_suppressed,
        root,
        top_level_pkgs,
        color,
        result,
        disp_tree,
    } = args;
    let &EmergeOpts {
        onlydeps,
        pretend,
        ask,
        ..
    } = opts;
    // The `Total: …` counters line: only under `-v` (never with `-q`), after
    // every entry line. The circular display runs forced-verbose, so the gate
    // reads the effective flags and counts rendered rows, not entries: repeats
    // count again, `[nomerge]` rows never count.
    // Portage: output.py, display
    let disp_count_entries: Option<Vec<GraphEntry>> = if circular_forced_display {
        let mut counted: Vec<GraphEntry> = Vec::new();
        for (i, ordered) in rendered_rows {
            if !ordered {
                continue;
            }
            let e = &display_entries[*i];
            match &e.outcome {
                portage_repo::PretendOutcome::New { .. }
                | portage_repo::PretendOutcome::Upgrade { .. }
                | portage_repo::PretendOutcome::Downgrade { .. }
                | portage_repo::PretendOutcome::Reinstall { .. }
                | portage_repo::PretendOutcome::Uninstall { .. } => {
                    counted.push(e.clone());
                }
                portage_repo::PretendOutcome::AlreadyInstalled { .. }
                | portage_repo::PretendOutcome::NoVisibleCandidate => {}
            }
        }
        Some(counted)
    } else {
        None
    };
    if show_merge_list && disp_verbose && !disp_quiet && !display_list_suppressed {
        println!();
        println!(
            "{}",
            package_counters_summary(PackageCountersSummaryArgs {
                entries: disp_count_entries.as_deref().unwrap_or(display_entries),
                root,
                top_level_pkgs,
                onlydeps,
                color,
                orphans: &result.orphan_blockers,
                tree: disp_tree,
                circular: &result.circular_dependency
            })
        );
    }

    // One blank line after the merge list when it printed on a non-`--pretend`
    // run without `--ask` (`ask_confirm` already opens with that blank line).
    // Portage: _emerge/actions.py, action_build
    if !pretend && show_merge_list && !ask {
        println!();
    }
}

/// The values [`render_merge_list`] reads from its caller.
pub(crate) struct RenderMergeListArgs<'a> {
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) show_merge_list: bool,
    pub(crate) disp_tree: bool,
    pub(crate) circular_forced_display: bool,
    pub(crate) display_entries: &'a [GraphEntry],
    pub(crate) expanded_atoms: &'a [String],
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) result: &'a GraphResult,
    pub(crate) rendered_rows: &'a mut Vec<(usize, bool)>,
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) disp_verbose: bool,
    pub(crate) disp_quiet: bool,
    pub(crate) color: &'a Colorizer,
    pub(crate) system_atoms: &'a Vec<String>,
    pub(crate) world_atoms: &'a [String],
    pub(crate) force_reinstall_cps: &'a HashSet<(String, String)>,
    pub(crate) blocker_lines: &'a mut Vec<String>,
    pub(crate) columnwidth: i64,
    pub(crate) gated_abort_partial: Option<&'a Vec<GraphEntry>>,
    pub(crate) deferred_abort_unsat: &'a mut Vec<usize>,
}

/// The merge list: one row per entry, plus blocker rows.
pub(crate) fn render_merge_list(args: RenderMergeListArgs<'_>) {
    let RenderMergeListArgs {
        plan,
        opts,
        show_merge_list,
        disp_tree,
        circular_forced_display,
        display_entries,
        expanded_atoms,
        config,
        root,
        repos,
        result,
        rendered_rows,
        top_level_pkgs,
        disp_verbose,
        disp_quiet,
        color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
        blocker_lines,
        columnwidth,
        gated_abort_partial,
        deferred_abort_unsat,
    } = args;
    let &ResolvePlan {
        dynamic_deps,
        ref root_deps_running_root,
        ..
    } = plan;
    let &EmergeOpts {
        implicit_system_deps,
        onlydeps,
        oneshot,
        unordered_display,
        alphabetical,
        quiet,
        columns,
        pretend,
        verbose,
        ..
    } = opts;
    let verbose = verbose > 0;
    if show_merge_list {
        render_merge_rows(RenderMergeRowsArgs {
            disp_tree,
            circular_forced_display,
            display_entries,
            expanded_atoms,
            config,
            root,
            implicit_system_deps,
            repos,
            dynamic_deps,
            result,
            rendered_rows,
            top_level_pkgs,
            onlydeps,
            oneshot,
            unordered_display,
            disp_verbose,
            disp_quiet,
            alphabetical,
            root_deps_running_root,
            color,
            system_atoms,
            world_atoms,
            force_reinstall_cps,
            blocker_lines,
            quiet,
            columns,
            columnwidth,
            pretend,
            debug: opts.debug,
            gated_abort_partial,
            deferred_abort_unsat,
            verbose,
        });
    } else {
        // No list is shown, but an aborted resolve still says why.
        show_abort_disclosures(ShowAbortDisclosuresArgs {
            result,
            root,
            top_level_pkgs,
            onlydeps,
            oneshot,
            alphabetical,
            root_deps_running_root,
            color,
            system_atoms,
            world_atoms,
            force_reinstall_cps,
            quiet,
            columns,
            columnwidth,
            pretend,
            debug: opts.debug,
            gated_abort_partial,
            deferred_abort_unsat,
            verbose,
        });
    }
}

/// The values [`render_merge_rows`] reads from its caller.
pub(crate) struct RenderMergeRowsArgs<'a> {
    pub(crate) disp_tree: bool,
    pub(crate) circular_forced_display: bool,
    pub(crate) display_entries: &'a [GraphEntry],
    pub(crate) expanded_atoms: &'a [String],
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
    pub(crate) implicit_system_deps: bool,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) dynamic_deps: bool,
    pub(crate) result: &'a GraphResult,
    pub(crate) rendered_rows: &'a mut Vec<(usize, bool)>,
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) onlydeps: bool,
    pub(crate) oneshot: bool,
    pub(crate) unordered_display: bool,
    pub(crate) disp_verbose: bool,
    pub(crate) disp_quiet: bool,
    pub(crate) alphabetical: bool,
    pub(crate) root_deps_running_root: &'a Option<PathBuf>,
    pub(crate) color: &'a Colorizer,
    pub(crate) system_atoms: &'a Vec<String>,
    pub(crate) world_atoms: &'a [String],
    pub(crate) force_reinstall_cps: &'a HashSet<(String, String)>,
    pub(crate) blocker_lines: &'a mut Vec<String>,
    pub(crate) quiet: bool,
    pub(crate) columns: bool,
    pub(crate) columnwidth: i64,
    pub(crate) pretend: bool,
    /// `--debug`: forwarded to [`ShowAbortDisclosuresArgs`] for the abort
    /// preamble's banner-only shape.
    pub(crate) debug: bool,
    pub(crate) gated_abort_partial: Option<&'a Vec<GraphEntry>>,
    pub(crate) deferred_abort_unsat: &'a mut Vec<usize>,
    pub(crate) verbose: bool,
}

/// The merge-list rows and the blocker lines.
pub(crate) fn render_merge_rows(args: RenderMergeRowsArgs<'_>) {
    let RenderMergeRowsArgs {
        disp_tree,
        circular_forced_display,
        display_entries,
        expanded_atoms,
        config,
        root,
        implicit_system_deps,
        repos,
        dynamic_deps,
        result,
        rendered_rows,
        top_level_pkgs,
        onlydeps,
        oneshot,
        unordered_display,
        disp_verbose,
        disp_quiet,
        alphabetical,
        root_deps_running_root,
        color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
        blocker_lines,
        quiet,
        columns,
        columnwidth,
        pretend,
        debug,
        gated_abort_partial,
        deferred_abort_unsat,
        verbose,
    } = args;
    // Portage warns about a bad `PORTAGE_CIRCULAR_MAX_USE_FLAGS` at handler
    // construction, before the merge-list rows print -- so the forced
    // re-display warns here, ahead of its rows, not inside the error block
    // below. The `json` report path has no rows; its branch warns for itself.
    if circular_forced_display && !result.circular_deps.is_empty() {
        warn_invalid_circular_max_use_flags(config);
    }
    render_tree_rows(RenderTreeRowsArgs {
        disp_tree,
        circular_forced_display,
        display_entries,
        expanded_atoms,
        config,
        root,
        implicit_system_deps,
        repos,
        dynamic_deps,
        result,
        rendered_rows,
        top_level_pkgs,
        onlydeps,
        oneshot,
        unordered_display,
        disp_verbose,
        disp_quiet,
        alphabetical,
        root_deps_running_root,
        color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
        blocker_lines,
        quiet,
        columns,
        columnwidth,
    });

    show_abort_disclosures(ShowAbortDisclosuresArgs {
        result,
        root,
        top_level_pkgs,
        onlydeps,
        oneshot,
        alphabetical,
        root_deps_running_root,
        color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
        quiet,
        columns,
        columnwidth,
        pretend,
        debug,
        gated_abort_partial,
        deferred_abort_unsat,
        verbose,
    });

    // The collected `[blocks B ...]` lines print as one group after every
    // package line and before the counters; owner-less rows join the group.
    // Portage: output.py, Display.print_blockers
    for orphan in &result.orphan_blockers {
        blocker_lines.push(format_blocker_row(
            &format!(
                "{}/{}-{}",
                orphan.owner_category, orphan.owner_package, orphan.owner_version
            ),
            RowLayout::new(quiet, columns),
            "",
            color,
            &orphan.conflict,
        ));
    }
    for line in blocker_lines {
        println!("{line}");
    }
}

/// Start of the resolution, set once by [`start_resolution_clock`].
static RESOLUTION_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Marks the moment dependency resolution begins, for the seconds printed by
/// [`timing_line`]. Later calls keep the first mark.
pub(crate) fn start_resolution_clock() {
    RESOLUTION_START.get_or_init(std::time::Instant::now);
}

/// `Dependency resolution took N.NN s (backtrack: B/M).`, measured from
/// [`RESOLUTION_START`] (`0.00` when the clock was never started). The value
/// is passed through the deterministic switch; `None` is the resume shape
/// (`resume_depgraph` passes no backtrack counts, so Portage prints no
/// suffix).
// Portage: _emerge/depgraph.py, _show_resolution_report
pub(crate) fn timing_line(color: &Colorizer, backtrack: Option<(u64, u32)>) -> String {
    let start = RESOLUTION_START
        .get()
        .copied()
        .unwrap_or_else(std::time::Instant::now);
    timing_line_since(color, backtrack, start)
}

/// [`timing_line`] with the start of the measured interval supplied.
pub(crate) fn timing_line_since(
    color: &Colorizer,
    backtrack: Option<(u64, u32)>,
    start: std::time::Instant,
) -> String {
    let seconds = crate::deterministic::seconds(start.elapsed().as_secs_f64());
    timing_line_with(color, backtrack, seconds)
}

/// [`timing_line`] with the seconds supplied.
pub(crate) fn timing_line_with(
    color: &Colorizer,
    backtrack: Option<(u64, u32)>,
    seconds: f64,
) -> String {
    if !color.enabled {
        return match backtrack {
            Some((restarts, max)) => {
                format!(
                    "Dependency resolution took {seconds:.2} s (backtrack: {restarts}/{max}).\n\n"
                )
            }
            None => format!("Dependency resolution took {seconds:.2} s.\n\n"),
        };
    }
    let suffix = backtrack.map_or_else(String::new, |(restarts, max)| {
        format!(" (backtrack: {restarts}/{max})")
    });
    let (open, close) = color.wrap_codes("darkgreen");
    format!("Dependency resolution took {open}{seconds:.2}{close} s{suffix}.\n\n")
}

/// The merge-list preamble and timing report printed on stdout before an
/// aborted resolve's disclosure block: the banner (with Portage's leading
/// blank line), `Calculating dependencies ... done!`, and the timing line
/// (the wall-clock seconds print, fixed by the deterministic switch; only
/// `backtrack: N/M` is kept; suppressed under `--quiet`). Under `--quiet`
/// nothing prints at all: Portage's `_start_resolution_display` skips the
/// banner (`depgraph.py:12219`) and forces the spinner QUIET
/// (`:12259-12260`), so `end_notice()` reports no notice to complete and
/// the report never prints. `--debug` keeps only the
/// banner: Portage's `PORTAGE_DEBUG` puts the spinner in QUIET mode, so
/// neither the notice nor the report prints.
// Portage: _emerge/depgraph.py, _start_resolution_display + _show_resolution_report
pub(crate) fn abort_preamble(
    quiet: bool,
    debug: bool,
    restarts: u64,
    max: u32,
    color: &Colorizer,
) -> String {
    if quiet {
        return String::new();
    }
    let mut out = String::from("\n");
    out.push_str(&color.c(
        "darkgreen",
        "These are the packages that would be merged, in order:",
    ));
    out.push_str("\n\n");
    if debug {
        return out;
    }
    out.push_str("Calculating dependencies ... done!\n");
    if !quiet {
        out.push_str(&timing_line(color, Some((restarts, max))));
    }
    out
}

/// The values [`show_abort_disclosures`] reads from its caller.
pub(crate) struct ShowAbortDisclosuresArgs<'a> {
    pub(crate) result: &'a GraphResult,
    pub(crate) root: &'a Path,
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) onlydeps: bool,
    pub(crate) oneshot: bool,
    pub(crate) alphabetical: bool,
    pub(crate) root_deps_running_root: &'a Option<PathBuf>,
    pub(crate) color: &'a Colorizer,
    pub(crate) system_atoms: &'a Vec<String>,
    pub(crate) world_atoms: &'a [String],
    pub(crate) force_reinstall_cps: &'a HashSet<(String, String)>,
    pub(crate) quiet: bool,
    pub(crate) columns: bool,
    pub(crate) columnwidth: i64,
    pub(crate) pretend: bool,
    /// `--debug`: the spinner's QUIET mode, so the preamble keeps only the
    /// banner.
    pub(crate) debug: bool,
    pub(crate) gated_abort_partial: Option<&'a Vec<GraphEntry>>,
    pub(crate) deferred_abort_unsat: &'a mut Vec<usize>,
    pub(crate) verbose: bool,
}

/// Whether the aborted resolve's dependency disclosures wait for the
/// autounmask block: Portage's `display_problems` shows the autounmask changes
/// before the unsatisfied dependencies.
// Portage: depgraph.py, display_problems (_display_autounmask, then _unsatisfied_deps_for_display)
pub(crate) fn abort_unsat_after_autounmask(result: &GraphResult) -> bool {
    matches!(
        &result.outcome,
        portage_repo::ResolveOutcome::Aborted {
            reason: portage_repo::AbortReason::MaskedDep { .. }
                | portage_repo::AbortReason::UnsatisfiedAtom { .. },
            ..
        }
    ) && (!result.autounmask_keyword_changes.is_empty()
        || !result.autounmask_mask_changes.is_empty()
        || !result.autounmask_use_changes.is_empty()
        || !result.autounmask_license_changes.is_empty())
}

/// The `NoVisibleCandidate` entries an aborted resolve discloses: not folded
/// into a parent USE flip, not past Portage's fail-fast stop.
pub(crate) fn abort_unsat_disclosed(result: &GraphResult, entry: &GraphEntry) -> bool {
    matches!(
        entry.outcome,
        portage_repo::PretendOutcome::NoVisibleCandidate
    ) && entry.parent_use_suggestion.is_none()
        && !result
            .fail_fast_unreached
            .iter()
            .any(|(c, p)| *c == entry.category && *p == entry.package)
}

/// The unsatisfied-dependency disclosures of an aborted resolve.
pub(crate) fn show_abort_disclosures(args: ShowAbortDisclosuresArgs<'_>) {
    let ShowAbortDisclosuresArgs {
        result,
        root,
        top_level_pkgs,
        onlydeps,
        oneshot,
        alphabetical,
        root_deps_running_root,
        color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
        quiet,
        columns,
        columnwidth,
        pretend,
        debug,
        gated_abort_partial,
        deferred_abort_unsat,
        verbose,
    } = args;
    // The aborted partial list carries no `NoVisibleCandidate` entries, so
    // re-emit their disclosure lines here in full-entries order (stderr,
    // like the loop above). A non-`--pretend` abort prints the disclosures but
    // never the preamble or the partial list.
    // Portage: _emerge/depgraph.py, display_problems
    if gated_abort_partial.is_some()
        && matches!(
            &result.outcome,
            portage_repo::ResolveOutcome::Aborted {
                reason: portage_repo::AbortReason::MaskedDep { .. }
                    | portage_repo::AbortReason::UnsatisfiedAtom { .. }
                    | portage_repo::AbortReason::VirtualCycle { .. },
                ..
            }
        )
    {
        if pretend {
            // The merge-list preamble and timing line print before the abort
            // block on stderr; the partial list itself is empty for these arms.
            print!(
                "{}",
                abort_preamble(
                    quiet,
                    debug,
                    result.backtrack_restarts,
                    result.backtrack_max,
                    color
                )
            );
        }
        let mut thrown_away: Vec<String> = Vec::new();
        for (i, entry) in result.entries.iter().enumerate() {
            // A dependency collected into a parent USE flip renders no row
            // (the USE-changes block below is its whole output).
            if abort_unsat_disclosed(result, entry) {
                // After the autounmask block, printed by `show_autounmask`.
                if abort_unsat_after_autounmask(result) {
                    continue;
                }
                // With a slot conflict recorded, this line waits until after
                // the slot-conflict block (Portage's `display_problems` order).
                if !result.slot_conflicts.is_empty() {
                    deferred_abort_unsat.push(i);
                    continue;
                }
                print_entry_line(PrintEntryLineArgs {
                    entries: &result.entries,
                    root,
                    index: i,
                    indent: "",
                    ordered: true,
                    top_level_pkgs,
                    onlydeps,
                    oneshot,
                    verbose,
                    quiet,
                    alphabetical,
                    columns,
                    columnwidth,
                    running_root: root_deps_running_root.as_deref(),
                    color,
                    system_atoms,
                    world_atoms,
                    force_reinstall_cps,
                    blocker_lines: &mut thrown_away,
                    masked_deps: &result.masked_deps,
                    use_unsat_deps: &result.use_unsat_deps,
                    plain_miss_deps: &result.plain_miss_deps,
                    force_sizes: false,
                    circular: &result.circular_dependency,
                });
            }
        }
    }
}

/// The values [`render_tree_rows`] reads from its caller.
pub(crate) struct RenderTreeRowsArgs<'a> {
    pub(crate) disp_tree: bool,
    pub(crate) circular_forced_display: bool,
    pub(crate) display_entries: &'a [GraphEntry],
    pub(crate) expanded_atoms: &'a [String],
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
    pub(crate) implicit_system_deps: bool,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) dynamic_deps: bool,
    pub(crate) result: &'a GraphResult,
    pub(crate) rendered_rows: &'a mut Vec<(usize, bool)>,
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) onlydeps: bool,
    pub(crate) oneshot: bool,
    pub(crate) unordered_display: bool,
    pub(crate) disp_verbose: bool,
    pub(crate) disp_quiet: bool,
    pub(crate) alphabetical: bool,
    pub(crate) root_deps_running_root: &'a Option<PathBuf>,
    pub(crate) color: &'a Colorizer,
    pub(crate) system_atoms: &'a Vec<String>,
    pub(crate) world_atoms: &'a [String],
    pub(crate) force_reinstall_cps: &'a HashSet<(String, String)>,
    pub(crate) blocker_lines: &'a mut Vec<String>,
    pub(crate) quiet: bool,
    pub(crate) columns: bool,
    pub(crate) columnwidth: i64,
}

/// The tree-mode rows of the merge list.
pub(crate) fn render_tree_rows(args: RenderTreeRowsArgs<'_>) {
    let RenderTreeRowsArgs {
        disp_tree,
        circular_forced_display,
        display_entries,
        expanded_atoms,
        config,
        root,
        implicit_system_deps,
        repos,
        dynamic_deps,
        result,
        rendered_rows,
        top_level_pkgs,
        onlydeps,
        oneshot,
        unordered_display,
        disp_verbose,
        disp_quiet,
        alphabetical,
        root_deps_running_root,
        color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
        blocker_lines,
        quiet,
        columns,
        columnwidth,
    } = args;
    if disp_tree {
        // The tree-mode serialization order, computed on the displayed
        // slice so abort-partial lists stay self-consistent.
        let tree_order = if circular_forced_display {
            // Portage's circular re-display walks `handler.merge_list`
            // (the reduced leaf-drain order) through the same `display()`
            // reversal; `display_entries` (the abort `partial`) already is
            // that reduced order, so it goes in as-is and `print_tree`'s
            // reversal produces Portage's walk.
            // Portage: depgraph.py, _show_circular_deps.
            (0..display_entries.len()).collect()
        } else {
            portage_repo::tree_display_order(portage_repo::TreeDisplayOrderArgs {
                entries: display_entries,
                top_level_atoms: expanded_atoms,
                config,
                root,
                implicit_system_deps,
                repos,
                dynamic_deps,
                circular: &result.circular_dependency,
            })
        };
        *rendered_rows = print_tree(PrintTreeArgs {
            entries: display_entries,
            display_order: &tree_order,
            root,
            top_level_pkgs,
            onlydeps,
            oneshot,
            unordered_display,
            verbose: disp_verbose,
            quiet: disp_quiet,
            alphabetical,
            running_root: root_deps_running_root.as_deref(),
            color,
            system_atoms,
            world_atoms,
            force_reinstall_cps,
            blocker_lines: &mut *blocker_lines,
            masked_deps: &result.masked_deps,
            use_unsat_deps: &result.use_unsat_deps,
            plain_miss_deps: &result.plain_miss_deps,
            force_sizes: circular_forced_display,
            circular: &result.circular_dependency,
        });
    } else {
        // Blocker rows print right after their replacement's package line.
        // Portage: output.py
        let inline_blockers = collect_inline_blocker_lines(CollectInlineBlockerLinesArgs {
            entries: display_entries,
            root,
            quiet,
            columns,
            color,
            circular: &result.circular_dependency,
        });
        for i in 0..display_entries.len() {
            print_entry_line(PrintEntryLineArgs {
                entries: display_entries,
                root,
                index: i,
                indent: "",
                ordered: true,
                top_level_pkgs,
                onlydeps,
                oneshot,
                verbose: disp_verbose,
                quiet: disp_quiet,
                alphabetical,
                columns,
                columnwidth,
                running_root: root_deps_running_root.as_deref(),
                color,
                system_atoms,
                world_atoms,
                force_reinstall_cps,
                blocker_lines: &mut *blocker_lines,
                masked_deps: &result.masked_deps,
                use_unsat_deps: &result.use_unsat_deps,
                plain_miss_deps: &result.plain_miss_deps,
                force_sizes: circular_forced_display,
                circular: &result.circular_dependency,
            });
            for (_, line) in inline_blockers.iter().filter(|(after, _)| *after == i) {
                println!("{line}");
            }
        }
    }
}

/// The values [`print_json_result`] reads from its caller.
pub(crate) struct PrintJsonResultArgs<'a> {
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) display_entries: &'a [GraphEntry],
    pub(crate) result: &'a GraphResult,
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) has_autounmask_changes: bool,
    pub(crate) gated_abort_partial: Option<&'a Vec<GraphEntry>>,
    pub(crate) root: &'a Path,
}

/// The `--json` output, which replaces the merge list.
pub(crate) fn print_json_result(args: PrintJsonResultArgs<'_>) -> Option<ExitCode> {
    let PrintJsonResultArgs {
        plan,
        opts,
        display_entries,
        result,
        top_level_pkgs,
        has_autounmask_changes,
        gated_abort_partial,
        root,
    } = args;
    let ResolvePlan {
        root_deps_running_root,
        ..
    } = plan;
    let &EmergeOpts {
        json,
        verbose,
        autounmask_only,
        pretend,
        autounmask_continue,
        ..
    } = opts;
    let verbose = verbose > 0;
    if json {
        // The same once-per-run `plan` event as the text path; a
        // `--fetchonly` list is not a plan to merge.
        if !opts.fetchonly && crate::progress::has_sink() {
            crate::events::plan(&entries_json(
                display_entries,
                top_level_pkgs,
                verbose,
                root_deps_running_root.as_deref(),
            ));
        }
        print_json(PrintJsonArgs {
            entries: display_entries,
            backtrack_restarts: result.backtrack_restarts,
            backtrack_max: result.backtrack_max,
            slot_conflicts: &result.slot_conflicts,
            changed_deps_report: &result.changed_deps_report,
            autounmask_keyword_changes: &result.autounmask_keyword_changes,
            autounmask_use_changes: &result.autounmask_use_changes,
            autounmask_license_changes: &result.autounmask_license_changes,
            autounmask_mask_changes: &result.autounmask_mask_changes,
            abi_rebuilds: &result.abi_rebuilds,
            orphan_blockers: &result.orphan_blockers,
            stale_pin_refusals: &result.stale_pin_refusals,
            outcome: &result.outcome,
            top_level_pkgs,
            verbose,
            running_root: root_deps_running_root.as_deref(),
            root,
            request: &opts.atom_args,
            candidate_options: CandidateOptions {
                usepkg: opts.usepkg,
                usepkgonly: opts.usepkgonly,
                getbinpkg: opts.getbinpkg,
                getbinpkgonly: opts.getbinpkgonly,
            },
        });
        // Same non-zero-on-autounmask-changes contract as the text path: a
        // `--json` consumer's exit-code check must see the "config still needs
        // editing" signal too. `--autounmask-only` stays exit 0.
        if has_autounmask_changes
            && !autounmask_only
            && !(!pretend && autounmask_continue == Some(true))
        {
            return Some(ExitCode::from(1));
        }
        // An unsolvable blocker fails the run for a `--json` consumer's `$?`
        // check too -- entry-owned rows and orphans alike.
        // Portage: _emerge/actions.py, action_build
        if has_unsolvable_blockers(result) {
            return Some(ExitCode::from(1));
        }
        // Same slot-conflict rule as the text path; `--autounmask-only`
        // reports and exits 0.
        if !autounmask_only && slot_conflict_refuses(opts, result) {
            return Some(ExitCode::from(1));
        }
        if changes_quickpkg_source(result) {
            return Some(ExitCode::from(1));
        }
        // An aborted resolve exits 1 in every output format.
        if gated_abort_partial.is_some() {
            return Some(ExitCode::from(1));
        }
        return Some(ExitCode::SUCCESS);
    }
    None
}

/// The notice for targets satisfied by package.provided, printed before the
/// merge list. A world entry can be cleaned up, so it also says how.
/// `argument_sets` maps a set member to its set path (`@world @selected`).
// Portage: _emerge/depgraph.py, display_problems
pub(crate) fn show_pprovided_notice(
    result: &GraphResult,
    argument_sets: &HashMap<String, String>,
    color: &Colorizer,
) {
    if result.pprovided_atoms.is_empty() {
        return;
    }
    eprint!("{}", color.c("BAD", "\nWARNING: "));
    if result.pprovided_atoms.len() > 1 {
        eprintln!("Requested packages will not be merged because they are listed in");
    } else {
        eprintln!("A requested package will not be merged because it is listed in");
    }
    eprintln!("package.provided:\n");
    let mut in_world = false;
    for atom in &result.pprovided_atoms {
        let set = argument_sets
            .get(atom)
            .and_then(|path| path.rsplit(' ').next())
            .map_or("args", |set| set.trim_start_matches('@'));
        in_world |= matches!(set, "selected" | "world");
        eprintln!("  {} pulled in by '{set}'", color.c("INFORM", atom));
    }
    eprintln!();
    if in_world {
        eprintln!("This problem can be solved in one of the following ways:\n");
        eprintln!("  A) Use emaint to clean offending packages from world (if not installed).");
        eprintln!("  B) Uninstall offending packages (cleans them from world).");
        eprintln!("  C) Remove offending entries from package.provided.\n");
        eprintln!("The best course of action depends on the reason that an offending");
        eprintln!("package.provided entry exists.\n");
    }
}

/// The header printed before the merge list of a non-pretend run, and of a
/// `--pretend` run whose resolve completed with autounmask changes (backlog
/// Portage's `_show_merge_list` runs `display` before the change
/// blocks, even though the run then fails).
pub(crate) fn show_resolution_header(
    opts: &EmergeOpts<'_>,
    result: &GraphResult,
    color: &Colorizer,
    pretend_changes: bool,
) {
    show_resolution_header_with_counts(ShowResolutionHeaderWithCountsArgs {
        opts,
        backtrack_restarts: result.backtrack_restarts,
        backtrack_max: result.backtrack_max,
        pretend_abort: false,
        pretend_changes,
        color,
    });
}

/// The values [`show_resolution_header_with_counts`] reads from its caller.
pub(crate) struct ShowResolutionHeaderWithCountsArgs<'a> {
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) backtrack_restarts: u64,
    pub(crate) backtrack_max: u32,
    pub(crate) pretend_abort: bool,
    pub(crate) pretend_changes: bool,
    pub(crate) color: &'a Colorizer,
}

/// The same notice with explicit backtrack counts: a non-`--pretend` run
/// that aborts before any `GraphResult` exists (the top-level all-masked
/// arm) prints it with zero restarts -- the argument dies on first
/// dequeue, before any backtrack -- over the run's backtrack max.
/// `pretend_abort` prints the header of a `--pretend` run that aborts
/// there (Portage prints it with `-p` too); `pretend_changes`
/// prints the header of a `--pretend` run whose resolve completed with
/// autounmask changes (Portage's `_show_merge_list` before the change
/// blocks).
pub(crate) fn show_resolution_header_with_counts(args: ShowResolutionHeaderWithCountsArgs<'_>) {
    let ShowResolutionHeaderWithCountsArgs {
        opts,
        backtrack_restarts,
        backtrack_max,
        pretend_abort,
        pretend_changes,
        color,
    } = args;
    let &EmergeOpts {
        pretend,
        quiet,
        ask,
        tree,
        verbose,
        buildpkgonly,
        unordered_display,
        nodeps,
        fetchonly,
        ..
    } = opts;
    let verbose = verbose > 0;
    // `--pretend --fetchonly` prints the same display (its list is URIs, see
    // `run_fetchonly_action`); a plain `--pretend` prints it with the merge list.
    // The resolution-phase display for a non-`--pretend` run, printed whether
    // or not the list itself is shown and whether or not resolution succeeds.
    // See `resolution_header_shown`/`resolution_notice_shown` for the gates.
    // Portage: _emerge/depgraph.py, _start_resolution_display
    if (!pretend || fetchonly || pretend_abort || pretend_changes) && !quiet {
        if resolution_header_shown(ResolutionHeaderShownArgs {
            ask,
            tree,
            verbose,
            quiet,
        }) || (pretend && fetchonly)
            || pretend_abort
            || pretend_changes
        {
            // `These are the packages that would be ...`: `in reverse order` for
            // `--tree` (a plain `:` under `--unordered-display`), `built` under
            // `--buildpkgonly`, else `merged, in order:`.
            println!();
            let action = if fetchonly {
                "fetched"
            } else if buildpkgonly {
                "built"
            } else {
                "merged"
            };
            // `--tree` does not apply to fetching (depgraph.py:_start_resolution_display).
            let banner = if tree && !fetchonly {
                if unordered_display {
                    format!("These are the packages that would be {action}:")
                } else {
                    format!("These are the packages that would be {action}, in reverse order:")
                }
            } else {
                format!("These are the packages that would be {action}, in order:")
            };
            println!("{}", color.c("darkgreen", &banner));
            println!();
        }
        if resolution_notice_shown(quiet || opts.debug, nodeps) {
            // Ported from the pinned source (one space before `...`).
            println!("Calculating dependencies ... done!");
            // The wall-clock seconds print, fixed by the deterministic
            // switch; the `backtrack: B/M` suffix keeps its trailing blank
            // line.
            print!(
                "{}",
                timing_line(color, Some((backtrack_restarts, backtrack_max)))
            );
        }
    }
}
