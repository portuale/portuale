//! The last gates before execution: ABI rebuilds, changed-deps report, buildpkgonly deps, circular dependencies.

use crate::pretend::*;
use portage_profile::Config;
use portage_repo::BinaryRejection;
use portage_repo::GraphResult;
use portage_repo::RepoConfig;

/// The warning for packages the merge order puts before a runtime dependency
/// they need, or `None` when there are none.
// Portage: depgraph.py, _show_ignored_runtime_deps
pub(crate) fn ignored_runtime_deps_warning(
    ignored: &[portage_repo::IgnoredRuntimeDep],
) -> Option<String> {
    if ignored.is_empty() {
        return None;
    }
    let mut out = String::from(
        "\n!!! The following packages will be merged before their runtime\n\
         !!! dependencies, in order to break a circular dependency. They\n\
         !!! may not work until the packages listed below them are merged:\n",
    );
    for entry in ignored {
        out.push_str(&format!("  {}\n", entry.package));
        for child in &entry.requires {
            out.push_str(&format!("    requires {child}\n"));
        }
    }
    Some(out)
}

/// The values [`final_gates`] reads from its caller.
pub(crate) struct FinalGatesArgs<'a> {
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) result: &'a GraphResult,
    pub(crate) entries: &'a Vec<GraphEntry>,
    pub(crate) root: &'a Path,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) config: &'a Config,
    pub(crate) color: &'a Colorizer,
}

/// The last gates before execution: ABI rebuilds, changed-deps report, buildpkgonly deps, circular dependencies.
pub(crate) fn final_gates(args: FinalGatesArgs<'_>) -> Option<ExitCode> {
    let FinalGatesArgs {
        opts,
        result,
        entries,
        root,
        repos,
        config,
        color,
    } = args;
    let &EmergeOpts {
        verbose_slot_rebuilds,
        pretend,
        ..
    } = opts;

    // The ABI-rebuild report: grouped by the provider whose new sub-slot broke
    // each consumer's built `:=` link; each package renders as
    // `(cpv:slot/sub_slot::repo, type scheduled for merge[ to '<root>'])`.
    // Gated on `--verbose-slot-rebuilds != "n"` (default on, not `--verbose`).
    // Portage: depgraph.py, _show_abi_rebuild_info
    if verbose_slot_rebuilds && !result.abi_rebuilds.is_empty() {
        // cpv -> resolved (slot, sub_slot, repo, type) for every merge-bound
        // entry, so both ends render at their resolved slot.
        let mut by_cpv: HashMap<String, (String, String, String, &str, String)> = HashMap::new();
        for e in entries {
            let version = match &e.outcome {
                portage_repo::PretendOutcome::New { version }
                | portage_repo::PretendOutcome::Reinstall { version, .. } => version.clone(),
                portage_repo::PretendOutcome::Upgrade { to, .. }
                | portage_repo::PretendOutcome::Downgrade { to, .. } => to.clone(),
                _ => continue,
            };
            let type_name = match e.source {
                portage_repo::CandidateSource::Binary => "binary",
                portage_repo::CandidateSource::Ebuild => "ebuild",
            };
            by_cpv.insert(
                format!("{}/{}-{version}", e.category, e.package),
                (
                    e.slot.clone().unwrap_or_else(|| "0".to_string()),
                    e.sub_slot.clone().unwrap_or_else(|| "0".to_string()),
                    e.repo_name.clone().unwrap_or_default(),
                    type_name,
                    // A binary's build id follows its version.
                    // Portage: Package.py, __str__
                    e.build_id
                        .as_deref()
                        .map(|id| format!("-{id}"))
                        .unwrap_or_default(),
                ),
            );
        }
        let root = crate::remote::shown_root(root);
        let root_suffix = if *root == *Path::new("/") {
            String::new()
        } else {
            format!(" to '{}'", root.display())
        };
        let render = |cpv: &str| -> String {
            match by_cpv.get(cpv) {
                Some((slot, sub_slot, repo, type_name, build)) => format!(
                    // match-str-ok: display line, not a match string
                    "({cpv}{build}:{slot}/{sub_slot}::{repo}, {type_name} scheduled for merge{root_suffix})"
                ),
                None => cpv.to_string(),
            }
        };
        println!();
        println!("The following packages are causing rebuilds:");
        println!();
        let mut provider: Option<&str> = None;
        for (child, parent) in &result.abi_rebuilds {
            if provider != Some(child.as_str()) {
                println!("  {} causes rebuilds for:", render(child));
                provider = Some(child.as_str());
            }
            println!("    {}", render(parent));
        }
    }

    // Binaries that could have saved a build. An option given for a check says
    // the user knows about it.
    if !opts.quiet {
        let unexplained = result
            .ignored_binaries
            .iter()
            .filter(|binary| match binary.reason {
                BinaryRejection::UseMismatch(_) => opts.binpkg_respect_use.is_none(),
                BinaryRejection::ChangedDeps => opts.binpkg_changed_deps_override.is_none(),
                BinaryRejection::UserPatches(_) => opts.binpkg_respect_user_patches.is_none(),
                BinaryRejection::NoEbuild { .. } => false,
            });
        eprint!(
            "{}",
            portage_repo::render_ignored_binaries(unexplained, opts.verbose > 0)
        );
    }

    // Packages merged before one of their runtime dependencies to break a
    // cycle: they may not work until the rest of the cycle merges.
    // Portage: depgraph.py, _show_ignored_runtime_deps
    if !opts.quiet
        && let Some(text) = ignored_runtime_deps_warning(&result.ignored_runtime_deps)
    {
        eprint!("{text}");
    }

    // `--exclude` keeps an installed package whose ebuild moved slot in place:
    // say so, since the user asked for the exclusion.
    if !opts.quiet {
        let moves = portage_repo::excluded_slot_moves(portage_repo::ExcludedSlotMovesArgs {
            root,
            repos,
            config,
            excluded: &opts.excluded,
        });
        if !moves.is_empty() {
            eprintln!();
            eprintln!("WARNING: --exclude keeps installed packages at their old slot:");
            for (cpv, slot, sub_slot, tree_slot, tree_sub_slot) in moves {
                eprintln!(
                    "  {cpv}: installed at {slot}/{sub_slot}, but its ebuild moved to {tree_slot}/{tree_sub_slot}"
                );
            }
        }
    }

    // The `--changed-deps-report` WARN block, ported verbatim (plain text like
    // every other portuale message). Non-empty only when the flag was given
    // without `--changed-deps`, so no extra condition is needed here.
    // Portage: depgraph.py, _changed_deps_report
    if !result.changed_deps_report.is_empty() {
        eprintln!();
        eprintln!("!!! Detected ebuild dependency change(s) without revision bump:");
        eprintln!();
        for c in &result.changed_deps_report {
            if root == Path::new("/") {
                eprintln!(
                    "    {}/{}-{}::{}",
                    c.category, c.package, c.version, c.repo_name
                );
            } else {
                eprintln!(
                    "    {}/{}-{}::{} for {}",
                    c.category,
                    c.package,
                    c.version,
                    c.repo_name,
                    root.display()
                );
            }
        }
        eprintln!();
        eprintln!("NOTE: Refer to the following page for more information about dependency");
        eprintln!("      change(s) without revision bump:");
        eprintln!();
        eprintln!("          https://wiki.gentoo.org/wiki/Project:Portage/Changed_dependencies");
        eprintln!();
        eprintln!("      In order to suppress reports about dependency changes, add");
        eprintln!("      --changed-deps-report=n to the EMERGE_DEFAULT_OPTS variable in");
        eprintln!("      '/etc/portage/make.conf'.");
        eprintln!();
        eprintln!("HINT: In order to avoid problems involving changed dependencies, use the");
        eprintln!("      --changed-deps option to automatically trigger rebuilds when changed");
        eprintln!("      dependencies are detected. Refer to the emerge man page for more");
        eprintln!("      information about this option.");
    }

    show_installed_masked(result, config, color);

    // `--buildpkgonly` with unmerged dependencies fails after the merge list.
    // See `GraphResult::buildpkgonly_deps_unsatisfied`.
    // Portage: depgraph.py, display_problems
    if result.buildpkgonly_deps_unsatisfied {
        eprintln!("\n!!! --buildpkgonly requires all dependencies to be merged.");
        eprintln!("!!! Cannot merge requested packages. Merge deps and try again.\n");
        pretend_end_news_notice(pretend, repos, root, config, color);
        return Some(ExitCode::from(1));
    }

    // An unbreakable dependency cycle among merge-bound packages: printed to
    // stderr after the merge list, then the whole action fails (exit 1),
    // pretend or not -- Portage never proceeds to build a cycle. Aborts under
    // the abort-path gate never reach here with work left, so this serves
    // gate-off and Complete resolves only.
    // Portage: _emerge/depgraph.py, _show_circular_deps
    //
    // The `Change USE:` suggestion branch is shipped; fixtures `usecyclea`,
    // `gpcyclec` and `fucyclec` pin its outcomes.
    let gated_abort = matches!(
        &result.outcome,
        portage_repo::ResolveOutcome::Aborted { .. }
    );
    if let Some(cycle) = result.circular_deps.first() {
        if !gated_abort {
            // Portage warns at handler construction, ahead of the rows the
            // merge list just printed; `json` warns for itself inside the block.
            if opts
                .circular_deps_report
                .unwrap_or(CircularDepsReport::Text)
                != CircularDepsReport::Json
            {
                warn_invalid_circular_max_use_flags(config);
            }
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
                format: opts
                    .circular_deps_report
                    .unwrap_or(CircularDepsReport::Text),
                all_cycles: &result.report_cycles,
                cycle_break_hints: &result.cycle_break_hints,
            });
        }
        pretend_end_news_notice(pretend, repos, root, config, color);
        return Some(ExitCode::from(1));
    }

    // An aborted resolve exits 1 without ever reaching the merge list. This
    // sits after the circular block because Portage's `display_problems()`
    // prints circular deps first. `mrg` needs no separate wiring: it hands its
    // argv to this same `pretend::run`, so output and exit codes are `emerge`'s.
    // Portage: _emerge/actions.py, action_build
    if let portage_repo::ResolveOutcome::Aborted { .. } = &result.outcome {
        pretend_end_news_notice(pretend, repos, root, config, color);
        return Some(ExitCode::from(1));
    }
    None
}

/// The `!!! The following installed packages are masked:` block, printed
/// after the merge list and after any `--autounmask` prompt.
pub(crate) fn show_installed_masked(result: &GraphResult, config: &Config, color: &Colorizer) {
    // Installed packages the resolve kept although `package.mask` hides them.
    // Portage prints the block after the merge list: header, one line per
    // package, the masking file and comment once per distinct comment, a
    // blank line, then the MASKED PACKAGES pointer.
    // Portage: depgraph.py, display_problems; show_masked_packages
    if !result.installed_masked.is_empty() {
        eprintln!(
            "\n{} The following installed packages are masked:",
            color.c("BAD", "!!!")
        );
        let mut shown_comments: Vec<Vec<String>> = Vec::new();
        for m in &result.installed_masked {
            eprintln!(
                "- {}/{}-{}::{} (masked by: package.mask)",
                m.category, m.package, m.version, m.repo_name
            );
            if let Some((path, comment)) = m
                .mask_entry
                .as_deref()
                .and_then(|entry| portage_profile::masking_file_comment(config, entry))
                && !shown_comments.contains(&comment)
            {
                eprintln!("{}:", path.display());
                for line in &comment {
                    eprintln!("{line}");
                }
                eprintln!();
                shown_comments.push(comment);
            }
        }
        eprintln!("For more information, see the MASKED PACKAGES section in the emerge");
        eprintln!("man page or refer to the Gentoo Handbook.");
        eprintln!();
    }
}

/// The `--debug` resolver trace stages printed after the merge list.
pub(crate) fn print_resolver_debug(
    root: &Path,
    entries: &Vec<GraphEntry>,
    reinstall_atoms: &[String],
    result: &GraphResult,
) {
    // Stage 5: the slot-operator/`forced rebuilds` DEBUG dump on stdout, right
    // before the "causing rebuilds" block. Only the edges that actually forced
    // a rebuild this run are listed (a documented fidelity gap: Portage lists
    // every installed `:=` edge).
    // Portage: depgraph.py, _compute_abi_rebuild_info
    if portage_repo::resolver_debug() {
        let root_str = root.display().to_string();
        let mut by_cpv: HashMap<String, (String, String, String, String, &str)> = HashMap::new();
        for e in entries {
            let version = match &e.outcome {
                portage_repo::PretendOutcome::New { version }
                | portage_repo::PretendOutcome::Reinstall { version, .. } => version.clone(),
                portage_repo::PretendOutcome::Upgrade { to, .. }
                | portage_repo::PretendOutcome::Downgrade { to, .. } => to.clone(),
                _ => continue,
            };
            let ty = match e.source {
                portage_repo::CandidateSource::Binary => "binary",
                portage_repo::CandidateSource::Ebuild => "ebuild",
            };
            by_cpv.insert(
                format!("{}/{}-{version}", e.category, e.package),
                (
                    format!("{}/{}", e.category, e.package),
                    e.slot.clone().unwrap_or_else(|| "0".to_string()),
                    e.sub_slot.clone().unwrap_or_else(|| "0".to_string()),
                    e.repo_name
                        .clone()
                        .unwrap_or_else(|| "__unknown__".to_string()),
                    ty,
                ),
            );
        }
        let label = |cpv: &str| -> String {
            match by_cpv.get(cpv) {
                Some((_, slot, sub_slot, repo, ty)) => {
                    // match-str-ok: display line, not a match string
                    format!("({cpv}:{slot}/{sub_slot}::{repo}, {ty} scheduled for merge)")
                }
                None => format!("({cpv}, installed)"),
            }
        };

        println!("forced reinstall atoms:");
        if !reinstall_atoms.is_empty() {
            println!("   root: {root_str}");
            for atom in reinstall_atoms {
                println!("      atom: {atom}");
            }
        }
        print!("\n\n");

        println!("slot operator dependencies:");
        let mut by_slot_atom: std::collections::BTreeMap<String, Vec<&(String, String)>> =
            std::collections::BTreeMap::new();
        for pair in &result.abi_rebuilds {
            let slot_atom = match by_cpv.get(&pair.0) {
                Some((cp, slot, ..)) => format!("{cp}:{slot}"),
                None => pair.0.clone(),
            };
            by_slot_atom.entry(slot_atom).or_default().push(pair);
        }
        for (slot_atom, pairs) in &by_slot_atom {
            println!("   ({root_str}, {slot_atom})");
            for (provider, consumer) in pairs {
                println!("      parent: {}", label(consumer));
                println!("        child: {} (runtime_slot_op)", label(provider));
            }
        }
        print!("\n\n");

        println!("forced rebuilds:");
        let mut by_child: std::collections::BTreeMap<&str, Vec<&str>> =
            std::collections::BTreeMap::new();
        for (provider, consumer) in &result.abi_rebuilds {
            by_child.entry(provider).or_default().push(consumer);
        }
        if !by_child.is_empty() {
            println!("   root: {root_str}");
            for (child, parents) in &by_child {
                println!("      child: {}", label(child));
                for parent in parents {
                    println!("         parent: {}", label(parent));
                }
            }
        }
        print!("\n\n");

        // `PORTUALE_BT_TRACE=1` diagnostics for the post-assemble display
        // fields (`GraphResult::abi_rebuilds` / `slot_operator_replaced`);
        // this is their only print site. Stderr, so the pinned `--debug`
        // stdout is untouched.
        if std::env::var("PORTUALE_BT_TRACE").is_ok_and(|value| value == "1") {
            let mut replaced: Vec<String> = result
                .slot_operator_replaced
                .iter()
                .map(|(c, p)| format!("{c}/{p}"))
                .collect();
            replaced.sort_unstable();
            eprintln!(
                "BT-RESULT slot_operator_replaced {} {replaced:?}",
                replaced.len()
            );
            eprintln!(
                "BT-RESULT abi_rebuilds {} {:?}",
                result.abi_rebuilds.len(),
                result.abi_rebuilds
            );
        }
    }
}

/// The values [`failure_gates`] reads from its caller.
pub(crate) struct FailureGatesArgs<'a> {
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) result: &'a GraphResult,
    pub(crate) show_merge_list: bool,
    pub(crate) color: &'a Colorizer,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) root: &'a Path,
    pub(crate) config: &'a Config,
}

/// Whether the plan holds a blocker nothing resolves. An orphan row is
/// unsolvable by construction, so it counts like an entry-owned one.
pub(crate) fn has_unsolvable_blockers(result: &GraphResult) -> bool {
    result
        .entries
        .iter()
        .any(|e| e.blockers.iter().any(|b| b.unsolvable))
        || !result.orphan_blockers.is_empty()
}

/// Whether a recorded slot conflict fails the run. It depends on the data and
/// never on what was printed. With backtracking off, a run that installs
/// nothing, or that ignores dependencies, goes on.
// Portage: depgraph.py, _accept_blocker_conflicts
pub(crate) fn slot_conflict_refuses(opts: &EmergeOpts<'_>, result: &GraphResult) -> bool {
    let tolerated = opts.backtrack_max == 0 && (opts.buildpkgonly || opts.fetchonly || opts.nodeps);
    !result.slot_conflicts.is_empty() && !tolerated
}

/// Whether the plan changes the root `--quickpkg-direct` takes its packages
/// from. The files of an installed package are read while the run goes on, so
/// that root has to stay as it is.
// Portage: depgraph.py, _resolve (`_quickpkg_direct_deps_unsatisfied`)
pub(crate) fn changes_quickpkg_source(result: &GraphResult) -> bool {
    let running = portage_repo::running_root_from_env();
    let running = running.canonicalize().unwrap_or(running);
    portage_repo::quickpkg_direct_root().is_some_and(|source| source == running)
        && result.entries.iter().any(|entry| {
            entry.targets_running_root
                && !matches!(entry.outcome, PretendOutcome::AlreadyInstalled { .. })
        })
}

/// Unsolvable blockers, unresolved slot conflicts with backtracking off, a
/// changing `--quickpkg-direct` source, and an unresolved --prune.
pub(crate) fn failure_gates(args: FailureGatesArgs<'_>) -> Option<ExitCode> {
    let FailureGatesArgs {
        opts,
        result,
        show_merge_list,
        color,
        repos,
        root,
        config,
    } = args;
    let pretend = opts.pretend;
    // A blocked installed package the resolver could neither replace nor
    // unmerge fails the run (exit 1). The per-parent detail is a documented
    // cut; the sentence, the docs link and the exit code are what matters.
    // Portage: _emerge/depgraph.py, _show_unsatisfied_blockers
    // A run that would act on the plan is refused whether or not the list
    // printed. An aborted resolve is left to `final_gates`, which names why.
    let aborted = matches!(result.outcome, portage_repo::ResolveOutcome::Aborted { .. });
    if has_unsolvable_blockers(result) && (show_merge_list || (!pretend && !aborted)) {
        eprintln!();
        for line in [
            "Error: The above package list contains packages which cannot be",
            "installed at the same time on the same system.",
        ] {
            eprintln!(" {} {line}", color.c("BAD", "*"));
        }
        eprintln!(
            "\nFor more information about {}, please refer to the following",
            color.c("BAD", "Blocked Packages")
        );
        eprintln!("section of the Gentoo Linux x86 Handbook (architecture is irrelevant):\n");
        eprintln!("https://wiki.gentoo.org/wiki/Handbook:X86/Working/Portage#Blocked_packages\n");
        pretend_end_news_notice(pretend, repos, root, config, color);
        return Some(ExitCode::from(1));
    }

    if slot_conflict_refuses(opts, result) {
        pretend_end_news_notice(pretend, repos, root, config, color);
        return Some(ExitCode::from(1));
    }
    if changes_quickpkg_source(result) {
        let source = portage_repo::running_root_from_env();
        eprintln!(
            "\n!!! --quickpkg-direct takes packages from '{}', and this plan would change it.",
            source.display()
        );
        eprintln!("!!! Merge the packages listed for that root first, then try again.\n");
        pretend_end_news_notice(pretend, repos, root, config, color);
        return Some(ExitCode::from(1));
    }
    // An unresolved `--prune`: display, then fail (no `prune_rebuilds` restart).
    // Portage: _emerge/depgraph.py, _resolve
    if result.prune_unresolved {
        pretend_end_news_notice(pretend, repos, root, config, color);
        return Some(ExitCode::from(1));
    }
    None
}
