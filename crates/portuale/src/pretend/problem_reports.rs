//! Missing arguments, and the abort reports for cycles and unsatisfied dependencies.

use crate::pretend::*;
use portage_profile::Config;
use portage_repo::GraphResult;
use portage_repo::RepoConfig;
use portage_repo::SlotConflictInstance;
use std::collections::BTreeSet;

/// The values [`show_missing_args_and_aborts`] reads from its caller.
pub(crate) struct ShowMissingArgsAndAbortsArgs<'a> {
    pub(crate) result: &'a GraphResult,
    pub(crate) root: &'a Path,
    pub(crate) color: &'a Colorizer,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) config: &'a Config,
    pub(crate) circular_deps_report: Option<CircularDepsReport>,
}

/// Missing arguments, and the abort reports for cycles and unsatisfied dependencies.
pub(crate) fn show_missing_args_and_aborts(args: ShowMissingArgsAndAbortsArgs<'_>) {
    let ShowMissingArgsAndAbortsArgs {
        result,
        root,
        color,
        repos,
        config,
        circular_deps_report,
    } = args;
    // The world-file tail for dropped set members: the notice fires only for
    // a missing member of the world file itself; the masked-or-don't-exist
    // list names every missing arg in requested order. Neither carries a
    // `--quiet` gate; `--json` returns above, and `--columns` has no gate.
    // Portage: depgraph.py, display_problems
    if !result.held_args.is_empty() {
        println!();
        println!("!!! Left out, an installed package holds back a dependency:");
        println!();
        for h in &result.held_args {
            show_holders(&format!("{}: it", h.atom), h, |_, _| false);
        }
    }
    if !result.missing_args.is_empty() {
        let world_atoms: HashSet<String> = read_world_atoms(root)
            .unwrap_or_default()
            .into_iter()
            .map(|a| portage_repo::apply_updates_to_atom(&a))
            .collect();
        if result.missing_args.iter().any(|a| world_atoms.contains(a)) {
            println!();
            println!("!!! Problems have been detected with your world file");
            println!("!!! Please run emaint --check world");
            println!();
        }
        println!();
        println!("!!! Ebuilds for the following packages are either all");
        println!("!!! masked or don't exist:");
        println!("{}", result.missing_args.join(" "));
    }

    // With the abort gate on, an aborted cycle prints its circular block here,
    // before the autounmask section, matching Portage's `display_problems`
    // order. A masked/unsat abort prints no circular block at all.
    // Portage: depgraph.py, display_problems
    if let portage_repo::ResolveOutcome::Aborted {
        reason: portage_repo::AbortReason::UnserializableCycle { members: _ },
        ..
    } = &result.outcome
        && let Some(cycle) = result.circular_deps.first()
    {
        print_circular_block(PrintCircularBlockArgs {
            cycle,
            edge_labels: &portage_repo::cycle_edge_labels(&result.entries, cycle),
            color,
            repos,
            config,
            autounmask_use_changes: &result.autounmask_use_changes,
            entries: &result.entries,
            large_cycle_count: result.large_cycle_count,
            root,
            format: circular_deps_report.unwrap_or(CircularDepsReport::Text),
            all_cycles: &result.report_cycles,
            cycle_break_hints: &result.cycle_break_hints,
        });
    }

    // A virtual cycle prints `\n\n!!! virtual cycle detected:\n\n`, one
    // `  {cpv}::{repo}` line per probe-stack member (sorted), then `\n`,
    // to stderr, mid-resolution. No merge list, no counters, no trailing
    // error block; the shared abort gate below exits 1. Uncoloured.
    // Portage: lib/_emerge/depgraph.py, select_files
    if let portage_repo::ResolveOutcome::Aborted {
        reason: portage_repo::AbortReason::VirtualCycle { members },
        ..
    } = &result.outcome
    {
        eprint!("\n\n!!! virtual cycle detected:\n\n");
        for member in members {
            eprintln!("  {member}");
        }
        eprintln!();
    }
}

/// Updates skipped for missing dependencies.
pub(crate) fn show_skipped_missing_deps(
    quiet: bool,
    debug: bool,
    result: &GraphResult,
    color: &Colorizer,
    root: &Path,
) {
    let root_suffix = skipped_header_root_suffix(false, root, None);
    // The full per-update form: one block per masked higher version whose
    // missing atom bites nothing backtrack-masked. Same gate as above;
    // `--json` returns above, no `--columns` gate.
    // Portage: depgraph.py, _show_missed_update_unsatisfied_dep
    if !(quiet && !debug) && !result.skipped_missing_dep_full.is_empty() {
        for f in &result.skipped_missing_dep_full {
            println!();
            println!("!!! The following update has been skipped due to unsatisfied dependencies:");
            println!();
            println!("{}/{}:{}{root_suffix}", f.category, f.package, f.slot);
            println!();
            println!("  selected: {}", f.selected_display);
            println!(
                "  skipped: {} (see unsatisfied dependency below)",
                f.skipped_display
            );
            println!();
            match &f.dep {
                portage_repo::SkippedDepDisclosure::Masked(report) => {
                    println!(
                        "!!! {}{}{}",
                        color.c("BAD", "All ebuilds that could satisfy "),
                        color.c(
                            "INFORM",
                            &format!("{:?}{}", report.atom, portage_repo::display_root_suffix())
                        ),
                        color.c("BAD", " have been masked.")
                    );
                    println!(
                        "!!! One of the following masked packages is required to complete your request:"
                    );
                    print!(
                        "{}",
                        portage_repo::show_masked_packages(&report.masked, &report.notes)
                    );
                    if report
                        .masked
                        .iter()
                        .any(|(_, reasons)| reasons.iter().any(|r| r.starts_with("EAPI ")))
                    {
                        print!("{}", portage_repo::eapi_mask_upgrade_notice());
                    }
                    println!();
                    for (node, ty) in &report.chain {
                        println!(
                            "(dependency required by \"{}\" [{ty}])",
                            color.c("INFORM", node)
                        );
                    }
                    println!("For more information, see the MASKED PACKAGES section in the emerge");
                    println!("man page or refer to the Gentoo Handbook.");
                    println!();
                }
                portage_repo::SkippedDepDisclosure::Plain(report) => {
                    println!(
                        "emerge: there are no {} to satisfy {}.",
                        if report.binary_only {
                            "binary packages"
                        } else {
                            "ebuilds"
                        },
                        color.c(
                            "green",
                            &format!("{:?}{}", report.atom, portage_repo::display_root_suffix())
                        )
                    );
                    for (node, ty) in &report.chain {
                        println!(
                            "(dependency required by \"{}\" [{ty}])",
                            color.c("INFORM", node)
                        );
                    }
                    println!();
                }
            }
        }
    }

    // The abbreviated tail, after the full entries: slots whose higher masked
    // version lost to an unsatisfied dependency under backtracking. Same
    // `--quiet`-unless-`--debug` gate as the `WARNING` block; no `--columns` gate.
    // Portage: depgraph.py, _show_missed_update_unsatisfied_dep
    if !(quiet && !debug) && !result.skipped_missing_deps.is_empty() {
        println!();
        println!("!!! The following update(s) have been skipped due to unsatisfied dependencies");
        println!("!!! triggered by backtracking:");
        println!();
        for s in &result.skipped_missing_deps {
            println!("{}/{}:{}{root_suffix}", s.category, s.package, s.slot);
            if let Some(held) = &s.held {
                if told_by_a_narrower_note(result, held) {
                    println!("  it needs {}", held.needs);
                } else {
                    show_holders("it", held, |holder, version| {
                        told_by_the_skip_warning(result, &held.needs, holder, version)
                    });
                }
            }
        }
    }
}

/// Updates `-u` left alone because an installed package's `[use]` dependency
/// only the installed version meets, with the USE change that would allow them.
/// A note: the plan is healthy and the exit code stays 0.
pub(crate) fn show_held_back_use(quiet: bool, debug: bool, result: &GraphResult, root: &Path) {
    if (quiet && !debug) || result.held_back_use.is_empty() {
        return;
    }
    let root_suffix = skipped_header_root_suffix(false, root, None);
    println!();
    println!(
        "NOTE: One or more updates were not merged because an installed package needs a USE flag:"
    );
    for h in &result.held_back_use {
        println!();
        println!("{}/{}:{}{root_suffix}", h.category, h.package, h.slot);
        println!();
        println!("  installed: {}", h.installed_version);
        println!(
            "  not merged: {} ({} needs {})",
            h.skipped_version, h.consumer, h.atom
        );
        println!(
            "  Change USE: {}/{} {}",
            h.category,
            h.package,
            h.changes.join(" ")
        );
    }
}

/// Who holds back what `subject` needs, and the command that lets it move.
/// A holder whose constraint is already `told` elsewhere is not repeated.
fn show_holders(subject: &str, held: &portage_repo::HeldArg, told: impl Fn(&str, &str) -> bool) {
    let mut untold = false;
    for (holder, version, pin) in &held.holders {
        if !told(holder, version) {
            untold = true;
            println!(
                "  {subject} needs {}, and {holder}-{version} needs {pin}",
                held.needs
            );
        }
    }
    if !untold {
        println!("  {subject} needs {}", held.needs);
    }
    let mut holders: Vec<&str> = held.holders.iter().map(|(n, _, _)| n.as_str()).collect();
    holders.dedup();
    println!("  To let it move: {}", unmerge_hint(&holders));
}

/// Whether the dependency conflict warning already shows the installed
/// `holder-version` holding back the package `needs` names.
fn told_by_the_skip_warning(
    result: &GraphResult,
    needs: &str,
    holder: &str,
    version: &str,
) -> bool {
    let Some(needs) = portage_dep::parse_atom(needs) else {
        return false;
    };
    let holder = format!("{holder}-{version}");
    result.skipped_updates.iter().any(|row| {
        row.consumer_installed
            && row.category == needs.category
            && row.package == needs.package
            && row
                .consumer_cpv
                .strip_prefix(&holder)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
    })
}

/// Whether `held` is about the provider and slot `hold` keeps back.
fn same_provider(held: &portage_repo::HeldArg, hold: &portage_repo::HeldBackNoRoute) -> bool {
    portage_dep::parse_atom(&held.needs).is_some_and(|needs| {
        needs.category == hold.category
            && needs.package == hold.package
            && needs.slot.is_none_or(|slot| slot == hold.slot)
    })
}

/// The `name-version` of each holder.
fn holder_set(holders: &[(String, String, String)]) -> BTreeSet<(&str, &str)> {
    holders
        .iter()
        .map(|(name, version, _)| (name.as_str(), version.as_str()))
        .collect()
}

/// Whether the lines under a skipped update already tell this hold: they name
/// the same holders of the provider, the constraint and the command that lets
/// it move.
fn told_under_a_skipped_update(result: &GraphResult, hold: &portage_repo::HeldBackNoRoute) -> bool {
    result
        .skipped_missing_deps
        .iter()
        .filter_map(|row| row.held.as_ref())
        .any(|held| {
            same_provider(held, hold) && holder_set(&held.holders) == holder_set(&hold.holders)
        })
}

/// Whether a note names fewer holders than `held` does for the same provider.
/// The note lists only those that cannot follow, so its command is the one to
/// give.
fn told_by_a_narrower_note(result: &GraphResult, held: &portage_repo::HeldArg) -> bool {
    result.held_back_no_route.iter().any(|hold| {
        let (noted, all) = (holder_set(&hold.holders), holder_set(&held.holders));
        same_provider(held, hold) && noted.len() < all.len() && noted.is_subset(&all)
    })
}

/// The one action that lets a held provider move: unmerge the packages
/// that cannot follow it.
fn unmerge_hint(packages: &[&str]) -> String {
    format!("emerge --unmerge {}", packages.join(" "))
}

/// Updates left alone because installed packages cannot follow them: the
/// holders with no visible version that accepts the new provider. A note; the
/// exit code stays 0, and `--quiet` hides it like the USE note above.
pub(crate) fn show_held_back_no_route(quiet: bool, debug: bool, result: &GraphResult, root: &Path) {
    let holds: Vec<_> = result
        .held_back_no_route
        .iter()
        .filter(|hold| !told_under_a_skipped_update(result, hold))
        .collect();
    if (quiet && !debug) || holds.is_empty() {
        return;
    }
    let root_suffix = skipped_header_root_suffix(false, root, None);
    println!();
    println!(
        "NOTE: One or more updates were not merged because an installed package cannot follow them:"
    );
    for h in holds {
        println!();
        println!("{}/{}:{}{root_suffix}", h.category, h.package, h.slot);
        println!();
        println!("  installed: {}", h.installed_version);
        for (holder, version, atom) in &h.holders {
            println!(
                "  not merged: {} ({holder}-{version} needs {atom})",
                h.skipped_version
            );
        }
        for (holder, _, _) in &h.holders {
            println!(
                "  No visible version of {holder} accepts {}/{}-{}.",
                h.category, h.package, h.skipped_version
            );
        }
        let mut holders: Vec<&str> = h.holders.iter().map(|(n, _, _)| n.as_str()).collect();
        holders.dedup();
        println!("  To let it move: {}", unmerge_hint(&holders));
    }
}

/// Installed packages the plan leaves with an unmet dependency: a stale `:=` binding whose
/// recorded versioned dependency forbids the new provider, or that have no
/// ebuild left, so the plan leaves them as they are. A note: the exit code
/// stays 0, and `--quiet` hides it like the notes above.
pub(crate) fn show_stale_pin_refusals(quiet: bool, debug: bool, result: &GraphResult) {
    if (quiet && !debug) || result.stale_pin_refusals.is_empty() {
        return;
    }
    println!();
    println!(
        "NOTE: One or more installed packages are left with a dependency this plan does not meet:"
    );
    println!();
    for r in &result.stale_pin_refusals {
        if r.no_ebuild {
            println!(
                "  {}: its dependency {} was built against a sub-slot {} does not have, and no visible ebuild of it is left to rebuild it from",
                r.consumer, r.atom, r.provider
            );
        } else {
            println!(
                "  {}: its dependency {} is not satisfied by {}",
                r.consumer, r.atom, r.provider
            );
        }
    }
    println!();
    println!(
        "  Rebuild them once a visible version accepts the new provider; `emerge --depclean` removes those that nothing needs."
    );
}

/// The ` in '<root>'` an installed package's description carries, empty at `/`.
// Portage: Package.py, __str__
pub(crate) fn installed_in_root(root: &Path) -> String {
    if root == Path::new("/") {
        String::new()
    } else {
        format!(" in '{}'", root.display())
    }
}

/// The restart-cause summary a failed backtracking search prints to point at
/// the packages it kept running into.
// Portage: depgraph.py, _show_backtrack_restart_causes
pub(crate) fn render_backtrack_restart_causes(
    info: &portage_repo::BacktrackRestartCauses,
    target_root: &Path,
) -> String {
    fn attempts(count: u64) -> String {
        if count == 1 {
            "1 attempt".to_string()
        } else {
            format!("{count} attempts")
        }
    }
    let mut packages: Vec<(String, String, String, u64)> = Vec::new();
    for cause in &info.causes {
        if let Some(entry) = packages.iter_mut().find(|(root, category, package, _)| {
            *root == cause.root && *category == cause.category && *package == cause.package
        }) {
            entry.3 += cause.count;
        } else {
            packages.push((
                cause.root.clone(),
                cause.category.clone(),
                cause.package.clone(),
                cause.count,
            ));
        }
    }
    // Stable descending count: ties keep first-seen order, like Counter.
    packages.sort_by_key(|a| std::cmp::Reverse(a.3));
    let mut causes: Vec<&portage_repo::BacktrackRestartCause> = info.causes.iter().collect();
    causes.sort_by_key(|a| std::cmp::Reverse(a.count));
    let mut out = format!(
        "\n!!! Backtracking did not find a solution in {}. It was\n\
         !!! restarted most often because of the following packages, which may\n\
         !!! indicate the actual problem:\n\n",
        attempts(info.backtracked)
    );
    for (root, category, package, count) in packages.iter().take(5) {
        let where_ = if Path::new(root) == target_root {
            String::new()
        } else {
            format!(" for {root}")
        };
        out.push_str(&format!(
            "  {category}/{package}{where_} ({})\n",
            attempts(*count)
        ));
        for cause in &causes {
            if cause.root == *root && cause.category == *category && cause.package == *package {
                out.push_str(&format!(
                    "    {} ({})\n",
                    cause.description,
                    attempts(cause.count)
                ));
            }
        }
        out.push('\n');
    }
    out
}

/// The restart-cause summary for display, suppressed under `--quiet`.
// Portage: depgraph.py, _show_backtrack_restart_causes
pub(crate) fn backtrack_restart_causes_text(
    quiet: bool,
    causes: Option<&portage_repo::BacktrackRestartCauses>,
    root: &Path,
) -> Option<String> {
    if quiet {
        return None;
    }
    causes.map(|info| render_backtrack_restart_causes(info, root))
}

/// Print the failed search's restart causes, suppressed under `--quiet`.
// Portage: depgraph.py, _show_backtrack_restart_causes
pub(crate) fn show_backtrack_restart_causes(quiet: bool, result: &GraphResult, root: &Path) {
    if let Some(text) =
        backtrack_restart_causes_text(quiet, result.backtrack_restart_causes.as_ref(), root)
    {
        eprint!("{text}");
    }
}

/// Portage's `Package.__str__` for a merge-bound package: the circular-skip
/// warning names the masked version and the other cycle members this way.
// Portage: Package.py, __str__
fn circular_package_str(
    package: &portage_repo::CircularPackageRef,
    root: &Path,
    color: &Colorizer,
) -> String {
    let binary = package.source == portage_repo::CandidateSource::Binary;
    let build_id = package
        .build_id
        .as_deref()
        .and_then(|id| id.parse::<i64>().ok())
        .filter(|id| *id > 0)
        .map(|id| format!("-{id}"))
        .unwrap_or_default();
    let head = format!(
        // match-str-ok: display header, not a match string
        "{}/{}-{}{}:{}/{}::{}",
        package.category,
        package.package,
        package.version,
        build_id,
        package.slot.as_deref().unwrap_or("0"),
        package.sub_slot.as_deref().unwrap_or("0"),
        package.repo_name.as_deref().unwrap_or("__unknown__"),
    );
    let head = color.c(
        if binary {
            "PKG_BINARY_MERGE"
        } else {
            "PKG_MERGE"
        },
        &head,
    );
    let kind = if binary { "binary" } else { "ebuild" };
    let mut out = format!("({head}, {kind} scheduled for merge");
    let root = crate::remote::shown_root(root);
    if *root != *Path::new("/") {
        out.push_str(&format!(" to '{}'", root.display()));
    }
    out.push(')');
    out
}

/// The circular-dependency skipped-update warning, or `None` when the search
/// did not mask an update to break a cycle.
// Portage: depgraph.py, _show_missed_update_circular_dep
pub(crate) fn render_circular_dependency_skips(
    skips: &[portage_repo::CircularDependencySkip],
    root: &Path,
    color: &Colorizer,
) -> Option<String> {
    if skips.is_empty() {
        return None;
    }
    let mut out = String::from(
        "\nWARNING: One or more updates have been skipped in order to break a circular dependency:\n\n",
    );
    for skip in skips {
        out.push_str(&format!(
            "{}/{}:{}{}\n\n",
            skip.package.category,
            skip.package.package,
            skip.package.slot.as_deref().unwrap_or("0"),
            if root == Path::new("/") {
                String::new()
            } else {
                format!(" for {}", root.display())
            }
        ));
        out.push_str(&format!(
            "  {} is in a circular dependency with\n",
            circular_package_str(&skip.package, root, color)
        ));
        let mut members: Vec<&portage_repo::CircularPackageRef> = skip.members.iter().collect();
        // Plain `cpv` string order, as Portage sorts them.
        members.sort_by_cached_key(|m| m.cpv());
        for member in members {
            out.push_str(&format!(
                "    {}\n",
                circular_package_str(member, root, color)
            ));
        }
        out.push('\n');
    }
    Some(out)
}

/// Print the circular-dependency skipped updates, suppressed under `--quiet`
/// unless `--debug`.
// Portage: depgraph.py, _show_missed_update_circular_dep
pub(crate) fn show_circular_dependency_skips(
    quiet: bool,
    debug: bool,
    result: &GraphResult,
    root: &Path,
    color: &Colorizer,
) {
    if quiet && !debug {
        return;
    }
    if let Some(text) =
        render_circular_dependency_skips(&result.circular_dependency_skips, root, color)
    {
        eprint!("{text}");
    }
}

/// The values [`show_skipped_updates`] reads from its caller.
pub(crate) struct ShowSkippedUpdatesArgs<'a> {
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) result: &'a GraphResult,
    pub(crate) root: &'a Path,
    pub(crate) gate: portage_repo::CategoryGate<'a>,
    pub(crate) color: &'a Colorizer,
}

/// Updates skipped by slot conflicts or masks.
pub(crate) fn show_skipped_updates(args: ShowSkippedUpdatesArgs<'_>) {
    let ShowSkippedUpdatesArgs {
        plan,
        opts,
        result,
        root,
        gate,
        color,
    } = args;
    let ResolvePlan {
        root_deps_running_root,
        running_config,
        ..
    } = plan;
    let &EmergeOpts { quiet, debug, .. } = opts;
    // The slot-conflict missed-update block, printed after the merge list
    // with rc 0. Rows naming the same missed package group into one block.
    // Each block is the missed package with the USE flags at fault, then one
    // `needs:`/`by:` pair per rejecting parent, kept short so that a narrow
    // terminal does not break it. Suppressed under `--quiet` unless
    // `--debug`; `--json` and `--columns` never reach here.
    // Portage: depgraph.py, _conflict_missed_update
    if !(quiet && !debug) && !result.skipped_updates.is_empty() {
        println!(
            "WARNING: One or more updates/rebuilds have been skipped due to a dependency conflict:"
        );
        for group in portage_repo::group_skipped_updates(&result.skipped_updates) {
            let Some(header) = group.first() else {
                continue;
            };
            println!();
            let header_root = skipped_header_root_suffix(
                header.missed_targets_running_root,
                root,
                root_deps_running_root.as_deref(),
            );
            println!(
                "{}/{}:{}{header_root}",
                header.category, header.package, header.slot
            );
            println!();
            // The root's own profile paints the USE of the node riding it.
            let missed_use = if header.missed_targets_running_root
                && let Some(cfg) = running_config.as_ref()
            {
                portage_repo::skipped_update_use_display_for(
                    gate,
                    cfg,
                    &header.category,
                    &header.package,
                    &header.skipped_version,
                )
            } else {
                header.skipped_use.clone()
            };
            let (missed_kind, missed_build) = match &header.skipped_build_id {
                Some(id) if !id.is_empty() => ("binary", format!("-{id}")),
                Some(_) => ("binary", String::new()),
                None => ("ebuild", String::new()),
            };
            let atoms: Vec<&str> = group
                .iter()
                .filter(|s| !s.consumer_cpv.is_empty())
                .map(|s| s.atom.as_str())
                .collect();
            let missed_slot = if atoms.iter().any(|atom| {
                skip_conflict_rejects_slot(atom, &header.slot, &header.skipped_sub_slot)
            }) {
                format!(":{}/{}", header.slot, header.skipped_sub_slot)
            } else {
                String::new()
            };
            println!(
                // match-str-ok: display line / conflict record, not a Candidate
                "  {}/{}-{}{missed_build}{missed_slot} ({missed_kind}){}",
                header.category,
                header.package,
                header.skipped_version,
                skip_conflict_use_display(
                    &atoms,
                    &header.slot,
                    &header.skipped_sub_slot,
                    &missed_use,
                    color,
                ),
            );
            for s in group.iter() {
                if s.consumer_cpv.is_empty() {
                    println!("    needs: {}", s.atom);
                    println!("    by:    (command line)");
                    continue;
                }
                // The `^` positions only choose what to color in the atom.
                // Portage: output.py, highlight_version
                let version_ok = {
                    let cpv = format!(
                        "{}/{}-{}",
                        header.category, header.package, header.skipped_version
                    );
                    let base = portage_dep::without_use(&s.atom);
                    let base = base.split("::").next().unwrap_or(base);
                    let base = base.split(':').next().unwrap_or(base);
                    portage_dep::match_from_list(base, &[cpv.as_str()])
                        .is_some_and(|m| !m.is_empty())
                };
                let marks: HashSet<usize> = skip_conflict_caret_line(
                    &s.atom,
                    &header.slot,
                    &header.skipped_sub_slot,
                    !version_ok,
                    &missed_use,
                )
                .match_indices('^')
                .map(|(i, _)| i)
                .collect();
                println!(
                    "    needs: {}",
                    colorize_marked_spans(&s.atom, &marks, color).0
                );

                // The consumer's root is named only when it is not the
                // header's.
                let own_root: &Path = if s.consumer_targets_running_root {
                    root_deps_running_root.as_deref().unwrap_or(root)
                } else {
                    root
                };
                let other_root =
                    s.consumer_targets_running_root != header.missed_targets_running_root;
                let cpv = s.consumer_cpv.split(':').next().unwrap_or(&s.consumer_cpv);
                let state = if s.consumer_installed {
                    let place = if other_root {
                        format!(" in '{}'", crate::remote::shown_root(own_root).display())
                    } else {
                        String::new()
                    };
                    format!("installed{place}")
                } else {
                    let place = if other_root {
                        format!(" to '{}'", crate::remote::shown_root(own_root).display())
                    } else {
                        String::new()
                    };
                    let binary = if s.consumer_build_id.is_some() {
                        "binary"
                    } else {
                        "ebuild"
                    };
                    format!("{binary}, to be merged{place}")
                };
                let build = s
                    .consumer_build_id
                    .as_ref()
                    .filter(|_| !s.consumer_installed)
                    .map(|id| format!("-{id}"))
                    .unwrap_or_default();
                println!("    by:    {cpv}{build} ({state})");
            }
            let provider = format!("{}/{}", header.category, header.package);
            let holders: Vec<String> = result
                .pin_holds
                .iter()
                .filter(|(_, p)| *p == provider)
                .filter_map(|(consumer, _)| portage_repo::split_cpv(consumer))
                .map(|(c, p, _)| format!("{c}/{p}"))
                .collect();
            if !holders.is_empty() {
                let holders: Vec<&str> = holders.iter().map(String::as_str).collect();
                println!();
                println!("  To let it move: {}", unmerge_hint(&holders));
            }
        }
        println!();
    }
}

/// The values [`show_deferred_unsat`] reads from its caller.
pub(crate) struct ShowDeferredUnsatArgs<'a> {
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) deferred_abort_unsat: &'a [usize],
    pub(crate) result: &'a GraphResult,
    pub(crate) root: &'a Path,
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) columnwidth: i64,
    pub(crate) color: &'a Colorizer,
    pub(crate) system_atoms: &'a Vec<String>,
    pub(crate) world_atoms: &'a [String],
    pub(crate) force_reinstall_cps: &'a HashSet<(String, String)>,
}

/// Unsatisfied dependencies whose report waited for the merge list.
pub(crate) fn show_deferred_unsat(args: ShowDeferredUnsatArgs<'_>) {
    let ShowDeferredUnsatArgs {
        plan,
        opts,
        deferred_abort_unsat,
        result,
        root,
        top_level_pkgs,
        columnwidth,
        color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
    } = args;
    let ResolvePlan {
        root_deps_running_root,
        ..
    } = plan;
    let &EmergeOpts {
        onlydeps,
        oneshot,
        verbose,
        quiet,
        alphabetical,
        columns,
        ..
    } = opts;
    let verbose = verbose > 0;
    if !deferred_abort_unsat.is_empty() {
        let mut thrown_away: Vec<String> = Vec::new();
        for &i in deferred_abort_unsat {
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

/// The values [`show_slot_conflicts`] reads from its caller.
pub(crate) struct ShowSlotConflictsArgs<'a> {
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) result: &'a GraphResult,
    pub(crate) root: &'a Path,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) config: &'a Config,
    pub(crate) useoldpkg_atoms_render: &'a [String],
    pub(crate) color: &'a Colorizer,
    pub(crate) config_root: &'a Path,
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
}

/// The slot-conflict notice.
pub(crate) fn show_slot_conflicts(args: ShowSlotConflictsArgs<'_>) {
    let ShowSlotConflictsArgs {
        plan,
        opts,
        result,
        root,
        repos,
        config,
        useoldpkg_atoms_render,
        color,
        config_root,
        categories,
    } = args;
    let &ResolvePlan { usepkgonly, .. } = plan;
    let &EmergeOpts {
        verbose_conflicts,
        ref excluded,
        backtrack_max,
        quiet,
        newuse,
        update,
        ..
    } = opts;
    // The slot-conflict notice: the preamble, one block per conflicting
    // slot, the per-instance `pulled in by` lines with the `^` marker, the
    // `(and N more ...)` tail, the `--verbose-conflicts` footer, the
    // `need_rebuild` trailer, and the advisory. Display-only: the
    // exit-code consequence lives at the "display, then fail" gate.
    // Portage: _emerge/depgraph.py, _show_slot_collision_notice;
    // resolver/slot_collision.py
    if !result.slot_conflicts.is_empty() {
        let mut any_omitted = false;
        // Installed parents with built slot-operator atoms that cannot be
        // rebuilt, in first-seen order, printed once after all conflicts.
        let mut need_rebuild: Vec<(String, String)> = Vec::new();
        let installed_pkgs: std::collections::HashSet<(String, String, String)> =
            all_installed_packages(root)
                .iter()
                .map(|p| (p.category.clone(), p.package.clone(), p.version.clone()))
                .collect();
        let mut flags = ConflictFlags::default();
        println!();
        println!("!!! Multiple package instances within a single package slot have been pulled");
        println!("!!! into the dependency graph, resulting in a slot conflict:");
        for c in &result.slot_conflicts {
            println!();
            println!("{}/{}:{}", c.category, c.package, c.slot);
            for inst in &c.instances {
                show_conflict_instance(ShowConflictInstanceArgs {
                    inst,
                    c,
                    root,
                    repos,
                    config,
                    config_root,
                    categories,
                    entries: &result.entries,
                    verbose_conflicts,
                    excluded,
                    useoldpkg_atoms_render,
                    usepkgonly,
                    installed_pkgs: &installed_pkgs,
                    need_rebuild: &mut need_rebuild,
                    color,
                    any_omitted: &mut any_omitted,
                    flags: &mut flags,
                });
            }
        }
        // Portage ends every instance with a blank line, so the NOTE line
        // follows one and the closing blank comes after it.
        // Portage: resolver/slot_collision.py, get_conflict
        println!();
        if any_omitted {
            println!(
                "{}",
                color.c(
                    "INFORM",
                    "NOTE: Use the '--verbose-conflicts' option to display parents omitted above"
                )
            );
        }
        // Installed parents with built slot-operator atoms that cannot
        // be rebuilt.
        if !need_rebuild.is_empty() {
            println!();
            println!("!!! The slot conflict(s) shown above involve package(s) which may need to");
            println!("!!! be rebuilt in order to solve the conflict(s). However, the following");
            println!("!!! package(s) cannot be rebuilt for the reason(s) shown:");
            println!();
            for (ppkg, reason) in &need_rebuild {
                println!("  {ppkg}: {reason}");
            }
            println!();
        }
        println!();
        // When the handler has something to say it replaces the generic advice.
        // Portage: _emerge/depgraph.py, _show_slot_collision_notice
        if let Some(text) = slot_conflict_explanation(SlotConflictExplanationArgs {
            solutions: &result.slot_conflict_solutions,
            is_a_version_conflict: flags.is_a_version_conflict,
            conflict_is_unspecific: flags.conflict_is_unspecific,
            newuse_and_update: newuse && update,
            color,
        }) {
            print!("{text}");
            return;
        }
        if quiet {
            return;
        }
        for line in [
            "It may be possible to solve this problem by using package.mask to",
            "prevent one of those packages from being selected. However, it is also",
            "possible that conflicting dependencies exist such that they are",
            "impossible to satisfy simultaneously.  If such a conflict exists in",
            "the dependencies of two different packages, then those packages can",
        ] {
            println!("{line}");
        }
        // The `--backtrack` hint shows unless backtracking is off or already
        // at >= 30; a loop ended early by `need_config_change` still counts
        // as allowing backtracking.
        // Portage: _emerge/depgraph.py
        if backtrack_max > 0 && backtrack_max < 30 && !result.settled_with_backtracking {
            println!("not be installed simultaneously. You may want to try a larger value of");
            println!("the --backtrack option, such as --backtrack=30, in order to see if");
            println!("that will solve this conflict automatically.");
        } else {
            println!("not be installed simultaneously.");
        }
        println!();
        println!("For more information, see MASKED PACKAGES section in the emerge man");
        println!("page or refer to the Gentoo Handbook.");
        println!();
    }
}

/// The values [`show_conflict_instance`] reads from its caller.
pub(crate) struct ShowConflictInstanceArgs<'a> {
    pub(crate) inst: &'a SlotConflictInstance,
    pub(crate) c: &'a SlotConflict,
    pub(crate) root: &'a Path,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) config: &'a Config,
    pub(crate) config_root: &'a Path,
    /// The settled merge list: a surviving instance reads its
    /// binary/ebuild label from its own merge row, so the two agree.
    pub(crate) entries: &'a [GraphEntry],
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
    pub(crate) verbose_conflicts: bool,
    pub(crate) excluded: &'a Vec<String>,
    pub(crate) useoldpkg_atoms_render: &'a [String],
    pub(crate) usepkgonly: bool,
    pub(crate) installed_pkgs: &'a HashSet<(String, String, String)>,
    pub(crate) need_rebuild: &'a mut Vec<(String, String)>,
    pub(crate) color: &'a Colorizer,
    pub(crate) any_omitted: &'a mut bool,
    pub(crate) flags: &'a mut ConflictFlags,
}

/// The two flags the handler's explanation reads, set while the conflict is
/// rendered.
// Portage: resolver/slot_collision.py, is_a_version_conflict / conflict_is_unspecific
#[derive(Default)]
pub(crate) struct ConflictFlags {
    pub(crate) is_a_version_conflict: bool,
    pub(crate) conflict_is_unspecific: bool,
}

/// A surviving conflict instance's merge-row kind: the block must agree with
/// the `[binary`/`[ebuild` merge-list row (charter property 5).
fn conflict_instance_kind(
    entries: &[GraphEntry],
    category: &str,
    package: &str,
    version: &str,
) -> &'static str {
    scheduled_kind(portage_repo::parent_source_for(
        entries, category, package, version,
    ))
}

/// A merge-bound conflict parent's kind, read from the settled entries
/// through its `category/package-version:slot/sub::repo` display string.
fn parent_source_of(entries: &[GraphEntry], parent_cpv: &str) -> portage_repo::CandidateSource {
    let cpv = parent_cpv.split(':').next().unwrap_or_default();
    portage_repo::split_cpv(cpv).map_or(portage_repo::CandidateSource::Ebuild, |(c, p, v)| {
        portage_repo::parent_source_for(entries, &c, &p, &v)
    })
}

/// `binary` or `ebuild` followed by what Portage's `str(Package)` says.
pub(crate) fn scheduled_kind(source: portage_repo::CandidateSource) -> &'static str {
    if source == portage_repo::CandidateSource::Binary {
        "binary scheduled for merge"
    } else {
        "ebuild scheduled for merge"
    }
}

/// Print one instance of a slot conflict with the parents that pull it in.
pub(crate) fn show_conflict_instance(args: ShowConflictInstanceArgs<'_>) {
    let ShowConflictInstanceArgs {
        inst,
        c,
        root,
        repos,
        config,
        config_root,
        entries,
        categories,
        verbose_conflicts,
        excluded,
        useoldpkg_atoms_render,
        usepkgonly,
        installed_pkgs,
        need_rebuild,
        color,
        any_omitted: any_omitted_out,
        flags,
    } = args;
    let gate = portage_repo::CategoryGate::new(repos, categories, config_root);
    let mut any_omitted = *any_omitted_out;
    println!();
    // Portage appends ` (no parents)` to the header when the instance
    // has none, instead of a bare `pulled in by`.
    // Portage: resolver/slot_collision.py, _prepare_conflict_msg_and_check_for_specificity
    let trailer = if inst.parents.is_empty() {
        " (no parents)".to_string()
    } else {
        " pulled in by".to_string()
    };
    if inst.installed {
        // An installed instance names its position.
        println!(
            // match-str-ok: display line / conflict record, not a Candidate
            "  ({}/{}-{}:{}/{}::{}, installed{}) {}{}",
            c.category,
            c.package,
            inst.version,
            c.slot,
            inst.sub_slot,
            inst.repo_name,
            installed_in_root(root),
            render_pkg_use_display(&inst.use_display),
            trailer
        );
    } else {
        println!(
            // match-str-ok: display line / conflict record, not a Candidate
            "  ({}/{}-{}:{}/{}::{}, {}) {}{}",
            c.category,
            c.package,
            inst.version,
            c.slot,
            inst.sub_slot,
            inst.repo_name,
            conflict_instance_kind(entries, &c.category, &c.package, &inst.version),
            render_pkg_use_display(&inst.use_display),
            trailer
        );
    }
    // Compare against every other instance in the slot by identity,
    // not version: a same-version merge/installed twin still sees
    // its twin, so the USE parent classifies.
    // Portage: resolver/slot_collision.py
    let others: Vec<ConflictOther> = c
        .instances
        .iter()
        .filter(|o| !std::ptr::eq(*o, inst))
        .map(|o| {
            // An installed other's own vdb-recorded flag sets,
            // like the `use_display` on its header line.
            let (iuse, use_flags) = if o.installed {
                portage_repo::installed_pkg_iuse_and_use(root, &c.category, &c.package, &o.version)
            } else {
                slot_conflict_flag_sets(gate, config, &c.category, &c.package, &o.version)
            };
            ConflictOther {
                cpv: format!(
                    // match-str-ok: display line / conflict record, not a Candidate
                    "{}/{}-{}:{}/{}::{}",
                    c.category, c.package, o.version, c.slot, o.sub_slot, o.repo_name
                ),
                iuse,
                use_flags,
                installed: o.installed,
            }
        })
        .collect();
    let mut classified: Vec<ClassifiedParent> = Vec::new();
    // An installed parent renders `required by (<cpv>, installed
    // in '<root>')`.
    let mut classified_installed: Vec<bool> = Vec::new();
    for p in &inst.parents {
        let Some(atom) = parse_atom(&p.atom) else {
            continue;
        };
        // `flag?` and `flag=` ask for what the parent's own USE says.
        let mut asked = atom.clone();
        asked.use_deps = atom.use_deps.as_ref().map(|deps| {
            portage_dep::evaluate_use_dep_conditionals(deps, &enabled_display_flags(&p.use_display))
        });
        let (mut reasons, use_unconditional) = slot_conflict_reasons(&asked, &others);
        // A bare command-line parent classifies like any parent: Portage
        // shows `{atom} (Argument)` whenever it carries a version, slot
        // or USE reason, and reserves the installed-other gate below for
        // the reason-less fallback (the `("AtomArg", None)` key).
        // Portage: resolver/slot_collision.py, _prepare_conflict_msg_and_check_for_specificity
        if p.parent_cpv.is_empty() && reasons.is_empty() && others.iter().any(|o| o.installed) {
            reasons.push(SlotConflictReason::Argument);
        }
        if reasons.is_empty() {
            continue;
        }
        classified.push(ClassifiedParent {
            parent_cpv: &p.parent_cpv,
            atom_str: &p.atom,
            atom,
            reasons,
            parent_source: parent_source_of(entries, &p.parent_cpv),
            use_unconditional,
            use_display: &p.use_display,
        });
        classified_installed.push(p.installed);
    }
    let num_all_specific: usize = classified.iter().map(|p| p.reasons.len()).sum();
    // Group parents by reason, first-seen order preserved.
    let mut groups: Vec<(SlotConflictReason, Vec<usize>)> = Vec::new();
    for (i, p) in classified.iter().enumerate() {
        for reason in &p.reasons {
            match groups.iter_mut().find(|(r, _)| r == reason) {
                Some((_, members)) => members.push(i),
                None => groups.push((reason.clone(), vec![i])),
            }
        }
    }
    let mut selected = select_conflict_parents(SelectConflictParentsArgs {
        groups: &groups,
        verbose_conflicts,
        classified: &classified,
        excluded,
        useoldpkg_atoms_render,
        usepkgonly,
        repos,
        config,
        installed_pkgs,
        need_rebuild,
        config_root,
        categories,
    });
    // A displayed package parent rejected for its version or slot makes this
    // a version conflict; parents shown but not selected do not count.
    flags.is_a_version_conflict |= selected.iter().any(|&m| {
        !classified[m].parent_cpv.is_empty()
            && classified[m].reasons.iter().any(|r| {
                matches!(
                    r,
                    SlotConflictReason::Version(_) | SlotConflictReason::Slot(_)
                )
            })
    });
    flags.conflict_is_unspecific |= !inst.parents.is_empty() && selected.is_empty();
    show_selected_parents(ShowSelectedParentsArgs {
        selected: &mut selected,
        classified: &classified,
        color,
        classified_installed: &classified_installed,
        root,
        had_parents: !inst.parents.is_empty(),
    });
    let omitted = num_all_specific - selected.len();
    if omitted > 0 {
        any_omitted = true;
        let noun = if selected.len() > 1 {
            "problems"
        } else {
            "problem"
        };
        println!("    (and {omitted} more with the same {noun})");
    }
    *any_omitted_out = any_omitted;
}

/// The values [`select_conflict_parents`] reads from its caller.
pub(crate) struct SelectConflictParentsArgs<'a> {
    pub(crate) groups: &'a [(SlotConflictReason, Vec<usize>)],
    pub(crate) verbose_conflicts: bool,
    pub(crate) classified: &'a [ClassifiedParent<'a>],
    pub(crate) excluded: &'a Vec<String>,
    pub(crate) useoldpkg_atoms_render: &'a [String],
    pub(crate) usepkgonly: bool,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) config: &'a Config,
    pub(crate) installed_pkgs: &'a HashSet<(String, String, String)>,
    pub(crate) need_rebuild: &'a mut Vec<(String, String)>,
    pub(crate) config_root: &'a Path,
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
}

/// Choose the parents of a conflict instance to show, per reason group, and note the unrebuildable ones.
pub(crate) fn select_conflict_parents(args: SelectConflictParentsArgs<'_>) -> Vec<usize> {
    let SelectConflictParentsArgs {
        groups,
        verbose_conflicts,
        classified,
        excluded,
        useoldpkg_atoms_render,
        usepkgonly,
        repos,
        config,
        installed_pkgs,
        need_rebuild,
        config_root,
        categories,
    } = args;
    // Representative selection: farthest version per `cp` for a
    // `version` group, the first member for a `slot` group, every
    // member of a `use` group, and every member under
    // `--verbose-conflicts`.
    // Portage: resolver/slot_collision.py
    let mut selected: Vec<usize> = Vec::new();
    for (reason, members) in groups {
        if verbose_conflicts {
            selected.extend(members.iter().copied());
            continue;
        }
        match reason {
            SlotConflictReason::Version(sub) => {
                let mut best: Vec<(String, usize)> = Vec::new();
                for &m in members {
                    let atom = &classified[m].atom;
                    let cp = format!("{}/{}", atom.category, atom.package);
                    match best.iter_mut().find(|(c, _)| *c == cp) {
                        None => best.push((cp, m)),
                        Some((_, cur)) => {
                            let cur_ver = classified[*cur].atom.version.as_deref().unwrap_or("");
                            let new_ver = atom.version.as_deref().unwrap_or("");
                            let cmp = portage_versions::vercmp(new_ver, cur_ver);
                            let farther = match *sub {
                                "ge" | "eq" => cmp == Some(1),
                                "le" => cmp == Some(-1),
                                _ => false,
                            };
                            if farther {
                                *cur = m;
                            }
                        }
                    }
                }
                selected.extend(best.into_iter().map(|(_, m)| m));
            }
            SlotConflictReason::Slot(_) => {
                if let Some(&first) = members.first() {
                    selected.push(first);
                }
            }
            SlotConflictReason::Use(_) => {
                selected.extend(members.iter().copied());
            }
            SlotConflictReason::Argument => {
                selected.extend(members.iter().copied());
            }
        }
    }
    // The `need_rebuild` scan runs over every `slot`-group parent
    // (verbose or not): an unrebuildable parent is always shown,
    // and recorded for the once-per-notice trailer below.
    for (reason, members) in groups {
        if !matches!(reason, SlotConflictReason::Slot(_)) {
            continue;
        }
        for &m in members {
            let p = &classified[m];
            if let Some(why) = slot_conflict_need_rebuild(SlotConflictNeedRebuildArgs {
                parent_cpv: p.parent_cpv,
                atom: &p.atom,
                excluded,
                useoldpkg_atoms: useoldpkg_atoms_render,
                usepkgonly,
                repos,
                config,
                installed: installed_pkgs,
                config_root,
                categories,
            }) {
                if !selected.contains(&m) {
                    selected.push(m);
                }
                let entry = (format!("({}, installed)", p.parent_cpv), why);
                if !need_rebuild.contains(&entry) {
                    need_rebuild.push(entry);
                }
            }
        }
    }
    selected
}

/// The values [`show_selected_parents`] reads from its caller.
pub(crate) struct ShowSelectedParentsArgs<'a> {
    pub(crate) selected: &'a mut Vec<usize>,
    pub(crate) classified: &'a [ClassifiedParent<'a>],
    pub(crate) color: &'a Colorizer,
    pub(crate) classified_installed: &'a [bool],
    pub(crate) root: &'a Path,
    pub(crate) had_parents: bool,
}

/// Print the selected parents of a conflict instance, unconditional USE dependencies first.
pub(crate) fn show_selected_parents(args: ShowSelectedParentsArgs<'_>) {
    let ShowSelectedParentsArgs {
        selected,
        classified,
        color,
        classified_installed,
        root,
        had_parents,
    } = args;
    selected.sort_unstable();
    selected.dedup();
    // `unconditional_use_deps` first (Portage's own set order is
    // nondeterministic; portuale keeps the stable classified
    // order within each half).
    selected.sort_by_key(|m| !classified[*m].use_unconditional);
    for &m in &*selected {
        let p = &classified[m];
        let version_violated = p
            .reasons
            .iter()
            .any(|r| matches!(r, SlotConflictReason::Version(_)));
        let slot_violated = p
            .reasons
            .iter()
            .any(|r| matches!(r, SlotConflictReason::Slot(_)));
        let use_flags: Vec<String> = p
            .reasons
            .iter()
            .filter_map(|r| match r {
                SlotConflictReason::Use(f) => Some(f.clone()),
                _ => None,
            })
            .collect();
        let idx = slot_conflict_caret_idx(
            p.atom_str,
            &p.atom,
            version_violated,
            slot_violated,
            &use_flags,
        );
        // The violated spans render red under `--color y`; the `^`
        // markers are placed on the displayed string, so color
        // and carets agree (Portage marks pre-color indices and
        // drifts: a genuine upstream bug not reproduced here).
        let (atom_display, shifted) = colorize_marked_spans(p.atom_str, &idx, color);
        // A bare command-line parent renders `<atom> (Argument)`
        // with no marker line; an installed parent names its
        // position like an installed instance does.
        if p.parent_cpv.is_empty() {
            println!("    {atom_display} (Argument)");
            continue;
        }
        let parent_pos = if classified_installed[m] {
            format!("{}, installed{}", p.parent_cpv, installed_in_root(root))
        } else {
            format!("{}, {}", p.parent_cpv, scheduled_kind(p.parent_source))
        };
        let cur_line = format!(
            "{} required by ({}) {}\n",
            atom_display,
            parent_pos,
            render_pkg_use_display(p.use_display)
        );
        let marker: String = (0..cur_line.chars().count())
            .map(|k| if shifted.contains(&k) { '^' } else { ' ' })
            .collect();
        print!("    {cur_line}");
        println!("    {marker}");
    }
    if selected.is_empty() && had_parents {
        println!("    (no parents that aren't satisfied by other packages in this slot)");
    }
}

/// The values [`show_cycle_redisplay`] reads from its caller.
pub(crate) struct ShowCycleRedisplayArgs<'a> {
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) show_merge_list: bool,
    pub(crate) result: &'a GraphResult,
    pub(crate) skip_redisplay: bool,
    pub(crate) display_entries: &'a [GraphEntry],
    pub(crate) root: &'a Path,
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) columnwidth: i64,
    pub(crate) color: &'a Colorizer,
    pub(crate) system_atoms: &'a Vec<String>,
    pub(crate) world_atoms: &'a [String],
    pub(crate) force_reinstall_cps: &'a HashSet<(String, String)>,
}

/// The circular-dependency block shown again after the merge list.
pub(crate) fn show_cycle_redisplay(args: ShowCycleRedisplayArgs<'_>) {
    let ShowCycleRedisplayArgs {
        plan,
        opts,
        show_merge_list,
        result,
        skip_redisplay,
        display_entries,
        root,
        top_level_pkgs,
        columnwidth,
        color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
    } = args;
    let ResolvePlan {
        root_deps_running_root,
        ..
    } = plan;
    let &EmergeOpts {
        onlydeps,
        oneshot,
        verbose,
        quiet,
        alphabetical,
        columns,
        ..
    } = opts;
    let verbose = verbose > 0;
    if show_merge_list && !result.cycle_display.is_empty() && !skip_redisplay {
        println!();
        let mut thrown_away: Vec<String> = Vec::new();
        for cpv in &result.cycle_display {
            let Some((idx, _entry)) = display_entries.iter().enumerate().find(|(_, e)| {
                let ver = match &e.outcome {
                    portage_repo::PretendOutcome::New { version }
                    | portage_repo::PretendOutcome::Reinstall { version, .. } => version,
                    portage_repo::PretendOutcome::Upgrade { to, .. }
                    | portage_repo::PretendOutcome::Downgrade { to, .. } => to,
                    _ => return false,
                };
                format!("{}/{}-{ver}", e.category, e.package) == *cpv
            }) else {
                continue;
            };
            print_entry_line(PrintEntryLineArgs {
                entries: display_entries,
                root,
                index: idx,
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

/// Whether the circular-dependency report is printed for `result`: a hard
/// cycle exists and the resolve did not abort for another reason first.
// Portage: depgraph.py, display_problems
pub(crate) fn circular_report_shown(result: &GraphResult) -> bool {
    if result.circular_deps.is_empty() {
        return false;
    }
    match &result.outcome {
        portage_repo::ResolveOutcome::Aborted { reason, .. } => {
            matches!(
                reason,
                portage_repo::AbortReason::UnserializableCycle { .. }
            )
        }
        _ => true,
    }
}
