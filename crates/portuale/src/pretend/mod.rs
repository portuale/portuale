//! `emerge --pretend`: resolve against every repos.conf repo and display, never
//! build. USE/ACCEPT_KEYWORDS/mask data come from the profile chain + make.conf
//! (see portage-profile), not a stand-in. DEPEND+RDEPEND recurse (diamond-safe;
//! multiple slots coexist); blockers and slot conflicts are reported, not enforced.
//! Output is a simplified subset of Portage's `--pretend` output, not byte-identical.
//! Every Portage emerge option/action is recognized by name; unimplemented ones fail
//! with an accurate message, unknown ones with "unrecognized option".
//!
//! Flag notes below; full Portage groundings live in the code-notes file.
//
//! `--update` keeps an installed version that still satisfies the atom;
//! `--deep` (`-D`, optional value) cuts recursion into installed packages'
//! dependencies; `--exclude` (`-X`, repeatable, space-separated lists) pins
//! matching packages as-is. `--deselect` (`-W`, optional value) is its own
//! standalone action, previewed under `--pretend`.
//! `--json` is portuale-only (Portage has no such mode): the whole graph as one
//! JSON line. `--verbose` (`-v`, optional value) and short-flag bundling (`-pv`)
//! follow Portage's value-taking rules; `--help` wins wherever it appears.

use crate::color::{self, Colorizer};
use portage_profile::Config;
use portage_repo::GraphResult;
use portage_repo::RepoConfig;
use std::borrow::Cow;

mod args;
mod atoms;
mod autounmask_report;
mod blocker_parents;
mod cli_atoms;
mod config_action;
mod conflicts;
mod deselect;
mod display;
mod early_actions;
mod env_config;
mod expand_targets;
mod fetch_instructions;
mod final_gates;
mod gates;
mod global_updates;
mod help;
mod info;
pub(crate) mod json;
mod merge_list;
mod merge_run;
mod merge_setup;
mod news;
mod post_merge;
mod problem_reports;
mod process_globals;
mod prompt;
mod removal;
mod resolve_phases;
mod resolve_plan;
mod resume;
mod search;
mod standalone_actions;
mod usage_text;
mod world;

#[cfg(test)]
mod tests;

pub(crate) use args::*;
pub(crate) use atoms::*;
pub(crate) use autounmask_report::*;
pub(crate) use blocker_parents::*;
pub(crate) use cli_atoms::*;
pub(crate) use config_action::*;
pub(crate) use conflicts::*;
pub(crate) use deselect::*;
pub(crate) use display::*;
pub(crate) use early_actions::*;
pub use env_config::package_options_from_env;
pub(crate) use env_config::*;
pub(crate) use expand_targets::*;
pub(crate) use fetch_instructions::*;
pub(crate) use final_gates::*;
pub(crate) use gates::*;
pub(crate) use global_updates::*;
pub(crate) use help::*;
pub(crate) use info::*;
pub(crate) use json::*;
pub(crate) use merge_list::*;
pub(crate) use merge_run::*;
pub(crate) use merge_setup::*;
pub use news::*;
pub(crate) use post_merge::*;
pub(crate) use problem_reports::*;
pub(crate) use process_globals::*;
pub(crate) use prompt::*;
pub(crate) use removal::*;
pub(crate) use resolve_phases::*;
pub(crate) use resolve_plan::*;
pub(crate) use resume::*;
pub(crate) use search::*;
pub(crate) use standalone_actions::*;
pub(crate) use usage_text::*;
pub(crate) use world::*;

use crate::difflib;

use crate::ebuild_merge;

use crate::ebuild_package;

use crate::ebuild_phases;

use crate::emerge_build;

use crate::emerge_getbinpkg;

use crate::needed_elf;

use portage_dep::{
    Atom, Blocker, Operator, SlotOperator, match_from_list, parse_atom, use_mismatch_flags,
};

use portage_repo::{
    BlockerConflict, BlockerSatisfiedBy, ChangedDepsReportEntry, GraphEntry, PretendOutcome,
    ResolveRequest, SlotConflict, active_resolver_for, all_installed_packages,
    config_root_from_env, ebuild_visible_at, root_from_env, slot_conflict_flag_sets, split_pf,
};

use std::collections::{BTreeMap, HashMap, HashSet};

use std::path::Path;

use std::process::ExitCode;

/// Reports and returns the exit code for one option/action token that is not
/// otherwise handled -- shared by standalone tokens and short-flag bundle
/// characters, so both produce identical messages.
fn report_option(token: &str) -> ExitCode {
    if let Some(found) = portage_emerge_args::lookup_reported(token) {
        // Reports and exits immediately, so this option's own value token needs
        // no skipping: nothing after this point is ever looked at.
        let kind = if found.category == portage_emerge_args::Category::Action {
            "action"
        } else {
            "option"
        };
        parse_diag(&format!(
            "emerge: {kind} {:?} is a Portage emerge {kind}, but is not yet \
             implemented in portuale -- run \"emerge --help\" for the options \
             and actions that are.\n",
            found.canonical
        ));
    } else {
        return parser_error(&format!("unrecognized arguments: {token}"));
    }
    ExitCode::from(2)
}

#[cfg(test)]
thread_local! {
    /// Diagnostics captured for the golden parser test on the current thread.
    static PARSE_DIAG_CAPTURE: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

/// Writes one parser diagnostic to stderr; under `cfg(test)` it also records it
/// for the golden parser test.
pub(crate) fn parse_diag(text: &str) {
    eprint!("{text}");
    #[cfg(test)]
    PARSE_DIAG_CAPTURE.with(|capture| {
        if let Some(captured) = capture.borrow_mut().as_mut() {
            captured.push_str(text);
        }
    });
}

/// Runs `parse` and returns its result with every diagnostic
/// [`parse_diag`] printed on this thread.
#[cfg(test)]
pub(crate) fn capture_parse_diag<T>(parse: impl FnOnce() -> T) -> (T, String) {
    PARSE_DIAG_CAPTURE.with(|capture| *capture.borrow_mut() = Some(String::new()));
    let result = parse();
    let text = PARSE_DIAG_CAPTURE
        .with(|capture| capture.borrow_mut().take())
        .unwrap_or_default();
    (result, text)
}

/// Renders one Portage `_emerge/main.py` `parser.error(message)` line: the
/// `usage:` block Portage prints above it stays cut for the
/// `parser.error`-passed messages (347-USG: their option order comes from a
/// `frozenset`, so it is not reproducible byte for byte) -- except
/// argparse-native `invalid choice` errors, whose block portuale prints
/// from the fixed 3.0.83 capture (see `parser_error`).
/// Only the error line is printed here. The message is
/// taken exactly as Portage passes it, trailing `\n` included, so
/// `parser.error`-origin lines end in a blank line while argparse-native
/// ones (`unrecognized arguments`, `invalid choice`) end in one `\n`.
/// (347-ERR); oracle `LLM/evidence/2026-10-15-346-s0/c/`.
// Portage: _emerge/main.py, parse_opts
pub(crate) fn parser_error_text(message: &str) -> String {
    format!("emerge: error: {message}\n")
}

/// Prints [`parser_error_text`] to stderr and exits 2, like
/// `parser.error` (which also exits 2).
// Portage: _emerge/main.py, parse_opts
pub(crate) fn parser_error(message: &str) -> ExitCode {
    // Portage's argparse prints the full `usage:` block above an
    // `invalid choice` error; the block's option order is hash-randomized per Portage process, so portuale prints the fixed
    // 3.0.83 capture instead (see `usage_text`, quirks Q4/Q6 analogue).
    if message.contains("invalid choice") {
        parse_diag(PORTAGE_USAGE_TEXT);
    }
    parse_diag(&parser_error_text(message));
    ExitCode::from(2)
}

/// Whether every category of the installed-package databases can be listed.
/// The lookups of a run read a failed listing as "nothing installed", which
/// would plan a needless install or remove a library in use.
///
/// # Errors
/// A database cannot be listed; the message names the directory.
fn check_installed_db_lists(roots: [&Path; 2]) -> Result<(), String> {
    for root in roots {
        portage_vdb::for_root(root).entries().map_err(|e| {
            format!(
                "!!! The installed-package database cannot be read: {e}\n!!! Nothing was changed."
            )
        })?;
    }
    Ok(())
}

/// The `--backtrack` budget when the flag is absent: Portage's own default
/// (`0` only under `--nodeps`). Single source for the initializer and `--help`.
// Portage: _emerge/depgraph.py, _backtrack_depgraph
const DEFAULT_BACKTRACK_MAX: u32 = 20;

pub fn run(args: &[String]) -> ExitCode {
    start_resolution_clock();
    if wants_help(args) {
        print_help();
        return ExitCode::SUCCESS;
    }

    // Per-invocation process-wide state resets, so an in-process caller cannot
    // leak them across runs.
    ASK_ENTER_INVALID.store(false, std::sync::atomic::Ordering::Relaxed);
    portage_repo::clear_remote_binary_index_overrides();

    // Config resolution comes before argv parsing, matching Portage's own order
    // (find `--config-root`, load the config, re-parse with `EMERGE_DEFAULT_OPTS`
    // prepended). Portuale has no `--config-root` CLI, so the passes collapse
    // into one. `--help` still short-circuits before any config load.
    // Portage: _emerge/main.py
    let root = root_from_env();
    let config_root = config_root_from_env();

    // The repos + resolved config for the resolve below (and `@system` expansion).
    let (repos, mut config) = match load_run_config(&config_root, &root) {
        Ok(loaded) => loaded,
        Err(code) => return code,
    };

    // `EMERGE_DEFAULT_OPTS` prepends to argv so argv wins for last-wins options.
    // Portage: _emerge/main.py
    let raw_args = args;
    let effective_args = args_with_emerge_defaults(&config, raw_args);
    let args: &[String] = &effective_args;

    let mut opts = match parse_emerge_args(args) {
        Ok(opts) => opts,
        Err(code) => return code,
    };
    if opts.verbose > 0 {
        opts.verbose = verbose_level(opts.verbose, command_line_verbose_level(raw_args));
    }

    // Portage sets the terminal title around the whole run
    // (`_emerge/actions.py:3694`, reset in `main.py:1377`'s `finally:`);
    // the guard restores it on every return below.
    // Portage: lib/portage/output.py, xtermTitle
    let _title = crate::title::TitleGuard::set(&config_features_list(&config));

    apply_process_globals(&opts);

    // Portage loads `mtimedb` for the target root, then the running root
    // when it differs, before anything else runs; unknown keys warn here,
    // ahead of the global-updates block below.
    // Portage: lib/_emerge/actions.py, load_emerge_config
    let running_root = portage_repo::running_root_from_env();
    for each_root in std::iter::once(&root).chain((running_root != root).then_some(&running_root)) {
        for warning in crate::mtimedb::load_mtimedb(each_root).warnings {
            eprintln!("{warning}");
        }
    }

    // The applied-updates AUTOCLEAN force, computed before any validation
    // or action dispatch like Portage's own `_global_updates` call at the
    // top of `run_action`: target root, then the running root when
    // different. The early actions below (`--deselect`, `--list-sets`,
    // `--regen`, `--metadata`) return from the validation call, so the
    // updates must already have run for them. An applied target run
    // reloads the config, so everything below sees the moved state; only
    // the target root's force reaches the merge gate below.
    // Portage: lib/_emerge/actions.py, run_action
    // On a remote run `root` is a throwaway copy of the client's state.
    let may_update = crate::remote::prepare_moves(&repos, &config, &root, opts.package_moves);
    let updates_force = may_update && {
        let stdout = std::io::stdout();
        let mut handle = stdout.lock();
        global_updates_force(GlobalUpdatesArgs {
            opts: &opts,
            repos: &repos,
            config: &mut config,
            config_root: &config_root,
            root: &root,
            out: &mut handle,
        })
    };

    if let Some(code) = validate_and_early_actions(&mut opts, config.user_virtuals_deprecated) {
        return code;
    }

    // `/etc/portage/virtuals` is deprecated and ignored: the
    // block follows the config-load warnings, for the validating actions only.
    // Portage: config.py, `validate`; _emerge/actions.py, validate_ebuild_environment
    if config.user_virtuals_deprecated && prints_user_virtuals_notice(&opts) {
        eprint!("{}", portage_profile::USER_VIRTUALS_NOTICE);
    }

    // `--version` prints the `Portage ...` line and exits 0, with no resolve
    // and no user-virtuals block (the `profile_check` early return).
    // Portage: _emerge/actions.py, run_action (`version`); _emerge/main.py
    if opts.version_action {
        println!(
            "{}",
            portage_version_line(PORTED_PORTAGE_VERSION, &repos, &root, &config_root)
        );
        return ExitCode::SUCCESS;
    }

    if !(opts.info_action || opts.search_action || opts.check_news)
        && let Err(message) = check_installed_db_lists([&root, &running_root])
    {
        eprintln!("{message}");
        return ExitCode::FAILURE;
    }

    // Portage's `settings.categories`, built once for the whole run and
    // shared by every lookup below (expand, resolve walks, display): one
    // allow-list, one unlisted-category `!!!` record.
    // Portage: dbapi/porttree.py, cp_list (the frozen `xcache`)
    let categories = std::rc::Rc::new(portage_repo::Categories::load(&repos, &config_root));

    // Colour gate, resolved once so every action path shares one `Colorizer`.
    // Portage: _emerge/actions.py, adjust_configs
    let color = Colorizer::new(color::resolve_havecolor(opts.color_opt));

    // Renice / ionice this process so every build subprocess inherits the policy.
    // Portage: _emerge/actions.py, apply_priorities
    apply_portage_scheduling_policy(&config);

    if let Some(code) = dispatch_standalone_actions(DispatchStandaloneActionsArgs {
        opts: &opts,
        config: &mut config,
        root: &root,
        config_root: &config_root,
        color: &color,
        repos: &repos,
        categories: &categories,
    }) {
        return code;
    }
    let ResolvedPlan {
        plan,
        result,
        expanded_atoms,
        selected_set_args,
        argument_sets,
        set_validation_errors,
    } = match resolve_and_plan(ResolveAndPlanArgs {
        opts: &mut opts,
        config: &mut config,
        root: &root,
        config_root: &config_root,
        repos: &repos,
        categories: &categories,
        color: &color,
    }) {
        Ok(out) => out,
        Err(code) => return code,
    };
    let _display_span = portage_util::profile::span("display_and_post");
    let entries = &result.entries;
    let DisplayShape {
        gated_abort_partial,
        display_entries,
        circular_json,
        display_list_suppressed,
        has_autounmask_changes,
        show_merge_list,
    } = display_shape(&result, &opts);
    show_resolution_header(
        &opts,
        &result,
        &color,
        pretend_changes_show_header(PretendChangesShowHeaderArgs {
            pretend: opts.pretend,
            json: opts.json,
            complete: matches!(result.outcome, portage_repo::ResolveOutcome::Complete),
            list_shown: show_merge_list,
        }) || (opts.pretend && circular_json),
    );

    show_pprovided_notice(&result, &argument_sets, &color);

    // Directly-requested (category, package) pairs: a top-level AlreadyInstalled
    // gets its own "nothing to do" line, unlike a dependency-level one.
    let top_level_pkgs: HashSet<(String, String)> = expanded_atoms
        .iter()
        .filter_map(|a| parse_atom(a))
        .map(|a| (a.category, a.package))
        .collect();

    if let Some(code) = print_json_result(PrintJsonResultArgs {
        plan: &plan,
        opts: &opts,
        display_entries,
        result: &result,
        top_level_pkgs: &top_level_pkgs,
        has_autounmask_changes,
        gated_abort_partial,
        root: &root,
    }) {
        return code;
    }

    // COLUMNWIDTH resolves unconditionally, even without `--columns`.
    let columnwidth = columnwidth_from_env();
    // `Display.pkgprint`'s `@system`/world inputs: `@system` is the profile set;
    // world is `var/lib/portage/world` (missing file is a valid empty world).
    let world_atoms: Vec<String> = read_world_atoms(&root)
        .unwrap_or_default()
        .iter()
        .map(|a| portage_repo::apply_updates_to_atom(a))
        .collect();
    let system_atoms = &config.system_packages;
    let force_reinstall_cps = force_reinstall_cps_for_result(&result, &root);
    show_resolution_report(ShowResolutionReportArgs {
        gated_abort_partial,
        result: &result,
        opts: &opts,
        plan: &plan,
        show_merge_list,
        display_entries,
        expanded_atoms: &expanded_atoms,
        config: &config,
        root: &root,
        repos: &repos,
        top_level_pkgs: &top_level_pkgs,
        color,
        system_atoms,
        world_atoms: &world_atoms,
        force_reinstall_cps: &force_reinstall_cps,
        columnwidth,
        display_list_suppressed,
        config_root: &config_root,
        categories: &categories,
    });

    finish_run(FinishRunArgs {
        plan: &plan,
        opts: &opts,
        result: &result,
        root: &root,
        repos: &repos,
        color,
        config: &config,
        has_autounmask_changes,
        set_validation_errors: &set_validation_errors,
        show_merge_list,
        entries,
        display_entries,
        config_root: &config_root,
        selected_set_args: &selected_set_args,
        system_atoms,
        updates_force,
        categories: &categories,
        top_level_pkgs: &top_level_pkgs,
        expanded_atoms: &expanded_atoms,
        argument_sets: &argument_sets,
    })
}

/// What the resolved result's display needs: the shown entries and flags.
struct DisplayShape<'a> {
    gated_abort_partial: Option<&'a Vec<GraphEntry>>,
    display_entries: &'a [GraphEntry],
    circular_json: bool,
    display_list_suppressed: bool,
    has_autounmask_changes: bool,
    show_merge_list: bool,
}

/// Computes the display entries and flags for a resolved result.
fn display_shape<'a>(result: &'a GraphResult, opts: &EmergeOpts<'_>) -> DisplayShape<'a> {
    let entries = &result.entries;
    // An aborted resolve renders the outcome's partial list instead of the full
    // entries (masked/unsat shapes show no list; the cycle shape shows the stuck
    // remainder). Everything else keeps the full graph; with the gate off the
    // legacy full list renders.
    // Portage: _emerge/actions.py, action_build
    let gated_abort_partial: Option<&Vec<portage_repo::GraphEntry>> = match &result.outcome {
        portage_repo::ResolveOutcome::Aborted { partial, .. } => Some(partial),
        portage_repo::ResolveOutcome::Complete => None,
    };
    let display_entries: &[portage_repo::GraphEntry] =
        gated_abort_partial.map_or(entries.as_slice(), Vec::as_slice);
    // `Total:` prints only when the merge list is displayed at all.
    // `--circular-deps-report=json` replaces the cycle's merge list with the
    // JSON document, so no list is shown at all.
    // Portage: _emerge/depgraph.py, _show_circular_deps
    let circular_json = opts.circular_deps_report == Some(CircularDepsReport::Json)
        && circular_report_shown(result);
    let display_list_suppressed =
        (gated_abort_partial.is_some() && display_entries.is_empty()) || circular_json;

    // `--autounmask-only` skips the normal merge list and exits 0 after the
    // problem blocks -- but re-shows the list when it has changes to report
    // (see `autounmask_only_reshows_merge_list`). Also forces the dry-run path.
    // A non-`--pretend` merge shows the list only with `--ask`/`--tree`/`--verbose`
    // (see `merge_list_shown`); an aborted non-`--pretend` resolve shows no list.
    // Portage: _emerge/actions.py, action_build; depgraph.py, _display_autounmask
    let has_autounmask_changes = !result.autounmask_keyword_changes.is_empty()
        || !result.autounmask_mask_changes.is_empty()
        || !result.autounmask_use_changes.is_empty()
        || !result.autounmask_license_changes.is_empty();
    let show_merge_list = (!opts.autounmask_only
        && merge_list_shown(MergeListShownArgs {
            pretend: opts.pretend,
            ask: opts.ask,
            tree: opts.tree,
            verbose: opts.verbose > 0,
            quiet: opts.quiet,
            fetching: opts.fetchonly,
        })
        && (opts.pretend || gated_abort_partial.is_none()))
        || autounmask_only_reshows_merge_list(AutounmaskOnlyReshowsMergeListArgs {
            pretend: opts.pretend,
            autounmask_only: opts.autounmask_only,
            has_changes: has_autounmask_changes,
        });
    // A run refused for a blocker prints its list even without the display
    // flags, so the rows name the packages; so does a list of files to fetch.
    // Portage: _emerge/depgraph.py, _show_unsatisfied_blockers
    let refused_unlisted = (!opts.pretend || opts.fetchonly)
        && !opts.autounmask_only
        && gated_abort_partial.is_none()
        && has_unsolvable_blockers(result);
    let show_merge_list = (show_merge_list || refused_unlisted) && !circular_json;
    DisplayShape {
        gated_abort_partial,
        display_entries,
        circular_json,
        display_list_suppressed,
        has_autounmask_changes,
        show_merge_list,
    }
}

/// Loads the repos and resolved config, printing config-load diagnostics.
fn load_run_config(config_root: &Path, root: &Path) -> Result<(Vec<RepoConfig>, Config), ExitCode> {
    // The repos + resolved config for the resolve below (and `@system` expansion).
    let (repos, config) = match load_repos_and_config(config_root, root) {
        Ok(loaded) => loaded,
        Err(message) => {
            // Profile-layer errors already carry their Portage `!!!`
            // framing (see `portage_profile::Error`); print those verbatim.
            if message.starts_with("!!!") {
                eprintln!("{message}");
            } else if message.starts_with("Permission denied: ") {
                // Portage's `bin/emerge` `PermissionDenied` arm prints the
                // line verbatim and exits with the errno (always `EACCES`,
                // 13, via the exception's class attribute).
                // Portage: bin/emerge:63-65
                eprintln!("{message}");
                return Err(ExitCode::from(13));
            } else {
                eprintln!("emerge: {message}");
            }
            return Err(ExitCode::from(1));
        }
    };
    // Build logs and elog follow what this config chose.
    crate::elog::set_configured(root, &config);
    crate::emerge_build::configure_emerge_log(&config);
    // Config-load warnings (`--- Invalid atom …`): stderr, once each, at
    // config-load position, i.e. before `Calculating dependencies`.
    // Portage: writemsg(…, noiselevel=-1) during config load (owner Q2+Q3).
    for warning in &config.config_warnings {
        eprintln!("{warning}");
    }
    Ok((repos, config))
}

/// Arguments of [`resolve_and_plan`].
struct ResolveAndPlanArgs<'a, 'b> {
    opts: &'a mut EmergeOpts<'b>,
    config: &'a mut Config,
    root: &'a Path,
    config_root: &'a Path,
    repos: &'a [RepoConfig],
    categories: &'a std::rc::Rc<portage_repo::Categories>,
    color: &'a Colorizer,
}

/// The plan and result of one resolve, with the expanded targets they used.
struct ResolvedPlan {
    plan: ResolvePlan,
    result: GraphResult,
    expanded_atoms: Vec<String>,
    selected_set_args: Vec<String>,
    argument_sets: HashMap<String, String>,
    set_validation_errors: Vec<String>,
}

/// Expands the targets, plans the resolve and runs the resolver phases.
fn resolve_and_plan(args: ResolveAndPlanArgs<'_, '_>) -> Result<ResolvedPlan, ExitCode> {
    let ResolveAndPlanArgs {
        opts,
        config,
        root,
        config_root,
        repos,
        categories,
        color,
    } = args;
    // The resolve reads every installed package's metadata; start now, while
    // the targets are expanded and the binhost indexes are fetched.
    if opts.pretend {
        portage_repo::prewarm_installed(root, repos);
    }
    let _expand_span = portage_util::profile::span("expand_targets");
    let ExpandTargetsOut {
        expanded_atoms,
        selected_set_args,
        set_args,
        argument_sets,
        set_validation_errors,
        binary_path_atoms,
    } = expand_targets(ExpandTargetsArgs {
        opts: &*opts,
        color,
        config: &*config,
        root,
        config_root,
        repos,
        categories: categories.as_ref(),
    })?;
    enable_binary_path_atoms(opts, &binary_path_atoms);

    drop(_expand_span);
    let _plan_span = portage_util::profile::span("plan_resolve");
    let plan = plan_resolve(PlanResolveArgs {
        opts,
        config,
        root,
        repos,
        config_root,
        color,
    })?;
    drop(_plan_span);
    let _resolve_span = portage_util::profile::span("run_resolve_phases");
    // The counters and timer exist for the event sink or for the resolved
    // `observability` feature; a run with neither allocates nothing and
    // starts no thread. The resolver sets the phases itself (index while it
    // builds its context, resolve for the walk, order once the merge order is
    // sorted).
    let observability = config
        .resolved_incremental("FEATURES")
        .map(|tokens| tokens.join(" "))
        .unwrap_or_else(|| std::env::var("FEATURES").unwrap_or_default())
        .split_whitespace()
        .any(|token| token == "observability");
    // The resolve monitor publishes the timer's ticks until resolution ends;
    // the merge's own monitor starts later under the same pid-qualified names.
    let resolve_monitor = crate::portageq::ResolveMonitor::start(config);
    let progress = crate::progress::counters(opts.backtrack_max, observability);
    let emitter = progress.as_ref().and_then(|counters| {
        crate::progress::start(std::sync::Arc::clone(counters), observability)
    });
    let resolved = run_resolve_phases(RunResolvePhasesArgs {
        plan: &plan,
        opts: &*opts,
        config: &*config,
        config_root,
        root,
        expanded_atoms: &expanded_atoms,
        set_args: &set_args,
        argument_sets: &argument_sets,
        repos,
        color,
        categories: std::rc::Rc::clone(categories),
        progress: progress.clone(),
    });
    // The merge order is built when `run_resolve_phases` returns: stop the
    // timer and flush the final line, then close the resolve monitor before
    // any merge monitor binds the same names, whatever the outcome.
    if let Some(emitter) = emitter {
        emitter.finish();
    }
    if let Some(monitor) = resolve_monitor {
        monitor.close();
    }
    let result = resolved?;
    drop(_resolve_span);
    Ok(ResolvedPlan {
        plan,
        result,
        expanded_atoms,
        selected_set_args,
        argument_sets,
        set_validation_errors,
    })
}

/// The `force_reinstall` set for the red `r` bracket column.
fn force_reinstall_cps_for_result(result: &GraphResult, root: &Path) -> HashSet<(String, String)> {
    // The red `r` bracket column: the merge-bound consumer side of an
    // ABI-rebuild edge, and only when the edge caused its rebuild (an
    // already-merging upgrade consumer is untagged unless the replace set
    // names it). The provider side is never tagged through this edge:
    // Portage has no provider-side `force_reinstall` rule.
    // Portage: resolver/output.py, PkgAttrDisplay
    let mut force_reinstall_cps = abi_rebuild_force_reinstall_cps(AbiRebuildForceReinstallArgs {
        abi_rebuilds: &result.abi_rebuilds,
        entries: &result.entries,
        root,
    });
    // The `--rebuild-if-*` restart parents: tagged `force_reinstall` by the
    // `__auto_rebuild__` set arg, while the merged dep stays untagged (so
    // unlike the ABI pair above this is consumer-only, and there is no
    // "causing rebuilds" block).
    // Portage: _gen_reinstall_sets; output.py, PkgAttrDisplay.force_reinstall
    force_reinstall_cps.extend(result.rebuild_if_reinstalls.iter().cloned());
    // The slot-operator replace set tags its members the same way, upgrades
    // included: the row reads `r U` when the search filed the package there.
    // Portage: depgraph.py, _iter_atoms_for_pkg (`__auto_slot_operator_replace_installed__`)
    force_reinstall_cps.extend(result.slot_operator_replaced.iter().cloned());
    force_reinstall_cps
}

/// The rows of `entries` a run executes: all of them, or under `--onlydeps`
/// those the merge list shows.
pub(crate) fn executed_entries<'a>(
    entries: &'a [GraphEntry],
    onlydeps: bool,
    requested: &HashSet<(String, String)>,
) -> Cow<'a, [GraphEntry]> {
    if !onlydeps {
        return Cow::Borrowed(entries);
    }
    Cow::Owned(
        entries
            .iter()
            .enumerate()
            .filter(|(i, _)| !portage_repo::onlydeps_leaves_out(entries, *i, requested))
            .map(|(_, e)| e.clone())
            .collect(),
    )
}

/// The values [`finish_run`] reads from its caller.
pub(crate) struct FinishRunArgs<'a> {
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) result: &'a GraphResult,
    pub(crate) root: &'a Path,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) color: Colorizer,
    pub(crate) config: &'a Config,
    pub(crate) has_autounmask_changes: bool,
    pub(crate) set_validation_errors: &'a [String],
    pub(crate) show_merge_list: bool,
    pub(crate) entries: &'a Vec<GraphEntry>,
    pub(crate) display_entries: &'a [GraphEntry],
    pub(crate) config_root: &'a Path,
    pub(crate) selected_set_args: &'a [String],
    pub(crate) system_atoms: &'a Vec<String>,
    /// This run's applied-updates force (target root only).
    pub(crate) updates_force: bool,
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
    /// The requested `(category, package)` pairs.
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    /// The requested atoms, sets expanded.
    pub(crate) expanded_atoms: &'a [String],
    /// The sets each requested atom came from.
    pub(crate) argument_sets: &'a HashMap<String, String>,
}

/// After the report: the skipped-update notices, the failure gates and the merge.
pub(crate) fn finish_run(args: FinishRunArgs<'_>) -> ExitCode {
    let FinishRunArgs {
        plan,
        opts,
        result,
        root,
        repos,
        color,
        config,
        has_autounmask_changes,
        set_validation_errors,
        show_merge_list,
        entries,
        display_entries,
        config_root,
        selected_set_args,
        system_atoms,
        updates_force,
        categories,
        top_level_pkgs,
        expanded_atoms,
        argument_sets,
    } = args;
    // A failed backtracking search names the packages whose conflicts
    // caused its restarts, before the missed-update notices.
    show_backtrack_restart_causes(opts.quiet, result, root);

    // Display-time gate over the run-shared allow-list (surviving entries
    // are listed, so the gate passes everything through).
    show_skipped_updates(ShowSkippedUpdatesArgs {
        plan,
        opts,
        result,
        root,
        gate: portage_repo::CategoryGate::new(repos, categories, config_root),
        color: &color,
    });

    show_skipped_missing_deps(opts.quiet, opts.debug, result, &color, root);
    show_circular_dependency_skips(opts.quiet, opts.debug, result, root, &color);
    show_held_back_use(opts.quiet, opts.debug, result, root);
    show_held_back_no_route(opts.quiet, opts.debug, result, root);
    show_stale_pin_refusals(opts.quiet, opts.debug, result);

    show_missing_args_and_aborts(ShowMissingArgsAndAbortsArgs {
        result,
        root,
        color: &color,
        repos,
        config,
        circular_deps_report: opts.circular_deps_report,
    });

    if let Some(code) = show_autounmask(ShowAutounmaskArgs {
        opts,
        color: &color,
        result,
        repos,
        root,
        config,
        has_autounmask_changes,
    }) {
        // A named set's dropped lines print after the merge list and its
        // USE-change prompt (Portage depgraph.py:11142-11145), even when
        // the USE changes already fail the run.
        for error in set_validation_errors {
            eprintln!("{error}");
        }
        show_mask_notices(result, &color);
        return code;
    }
    for error in set_validation_errors {
        eprintln!("{error}");
    }

    if let Some(code) = failure_gates(FailureGatesArgs {
        opts,
        result,
        show_merge_list,
        color: &color,
        repos,
        root,
        config,
        blocker_parents: BlockerParents {
            result,
            root,
            requested: expanded_atoms,
            argument_sets,
        },
    }) {
        return code;
    }

    print_resolver_debug(root, entries, &opts.reinstall_atoms, result);

    // Everything from here on acts on the plan, not on the whole graph.
    let shown;
    let entries = if opts.onlydeps {
        shown = executed_entries(entries, true, top_level_pkgs).into_owned();
        &shown
    } else {
        entries
    };
    let display_entries = &executed_entries(display_entries, opts.onlydeps, top_level_pkgs);

    if let Some(code) = final_gates(FinalGatesArgs {
        opts,
        result,
        entries,
        root,
        repos,
        config,
        color: &color,
    }) {
        return code;
    }

    // Execution below is non-`--pretend` only; see `emerge_build` for what builds.
    if let Some(code) = run_after_display(RunAfterDisplayArgs {
        opts,
        display_entries,
        plan,
        config_root,
        selected_set_args,
        show_merge_list,
        root,
        entries,
        system_atoms,
        repos,
        color,
        config,
        updates_force,
    }) {
        return code;
    }

    // A `--pretend` run prints the GLEP 42 notice at the end (the vdb never
    // changes under `--pretend`). Portage: post_emerge.py
    pretend_end_news_notice(opts.pretend, repos, root, config, &color);

    ExitCode::SUCCESS
}

/// The values [`show_resolution_report`] reads from its caller.
pub(crate) struct ShowResolutionReportArgs<'a> {
    pub(crate) gated_abort_partial: Option<&'a Vec<GraphEntry>>,
    pub(crate) result: &'a GraphResult,
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) show_merge_list: bool,
    pub(crate) display_entries: &'a [GraphEntry],
    pub(crate) expanded_atoms: &'a [String],
    pub(crate) config: &'a Config,
    pub(crate) root: &'a Path,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) top_level_pkgs: &'a HashSet<(String, String)>,
    pub(crate) color: Colorizer,
    pub(crate) system_atoms: &'a Vec<String>,
    pub(crate) world_atoms: &'a [String],
    pub(crate) force_reinstall_cps: &'a HashSet<(String, String)>,
    pub(crate) columnwidth: i64,
    pub(crate) display_list_suppressed: bool,
    pub(crate) config_root: &'a Path,
    /// The run-shared allow-list, built once by the caller.
    pub(crate) categories: &'a portage_repo::Categories,
}

/// The resolution report: merge list, summary, cycle re-display, conflicts.
pub(crate) fn show_resolution_report(args: ShowResolutionReportArgs<'_>) {
    let ShowResolutionReportArgs {
        gated_abort_partial,
        result,
        opts,
        plan,
        show_merge_list,
        display_entries,
        expanded_atoms,
        config,
        root,
        repos,
        top_level_pkgs,
        color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
        columnwidth,
        display_list_suppressed,
        config_root,
        categories,
    } = args;
    // The final merge list, once per run and before any of it is displayed.
    // A `--fetchonly` list is not a plan to merge, so that run emits none.
    if !opts.fetchonly && crate::progress::has_sink() {
        crate::events::plan(&entries_json(
            &executed_entries(display_entries, opts.onlydeps, top_level_pkgs),
            top_level_pkgs,
            opts.verbose > 0,
            plan.root_deps_running_root.as_deref(),
        ));
    }
    // Blocker lines collect while walking and print as one group afterwards.
    let mut blocker_lines: Vec<String> = Vec::new();
    // Abort-path unsatisfied lines held back until after the slot-conflict block.
    // Portage: _emerge/depgraph.py, display_problems
    let mut deferred_abort_unsat: Vec<usize> = Vec::new();
    // A circular abort renders the merge list with forced `--verbose --tree`
    // (quiet popped); the legacy path keeps the user-flagged list plus its own
    // re-display below.
    // Portage: _emerge/depgraph.py, _show_circular_deps
    let circular_forced_display = gated_abort_partial.is_some()
        && matches!(
            &result.outcome,
            portage_repo::ResolveOutcome::Aborted {
                reason: portage_repo::AbortReason::UnserializableCycle { .. },
                ..
            }
        );
    let (disp_tree, disp_verbose, disp_quiet) = if circular_forced_display {
        (true, true, false)
    } else {
        (opts.tree, opts.verbose > 0, opts.quiet)
    };
    // The rendered tree rows, for the circular `Total:` recount only.
    let mut rendered_rows: Vec<(usize, bool)> = Vec::new();
    // A circular abort prints the resolution preamble before the re-display,
    // like every other `--pretend` run: Portage emits it at action start
    // (`_start_resolution_display`), ahead of the rows. The
    // non-pretend abort keeps the legacy silent shape.
    if circular_forced_display
        && opts.pretend
        && !matches!(opts.circular_deps_report, Some(CircularDepsReport::Json))
        && !result.circular_deps.is_empty()
    {
        print!(
            "{}",
            abort_preamble(
                disp_quiet,
                opts.debug,
                result.backtrack_restarts,
                result.backtrack_max,
                &color
            )
        );
    }
    render_merge_list(RenderMergeListArgs {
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
        rendered_rows: &mut rendered_rows,
        top_level_pkgs,
        disp_verbose,
        disp_quiet,
        color: &color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
        blocker_lines: &mut blocker_lines,
        columnwidth,
        gated_abort_partial,
        deferred_abort_unsat: &mut deferred_abort_unsat,
    });

    show_merge_list_summary(ShowMergeListSummaryArgs {
        opts,
        circular_forced_display,
        rendered_rows: &rendered_rows,
        display_entries,
        show_merge_list,
        disp_verbose,
        disp_quiet,
        display_list_suppressed,
        root,
        top_level_pkgs,
        color: &color,
        result,
        disp_tree,
    });
    if show_merge_list && !display_list_suppressed && !opts.fetchonly {
        show_fetch_instructions(&FetchInstructionsArgs {
            entries: display_entries,
            top_level_pkgs,
            opts,
            repos,
            root,
            config_root,
        });
    }

    // The cycle-only re-display between the merge list and the error block:
    // `result.cycle_display` as flat merge lines (no tree nesting or `[nomerge]`
    // marking -- portuale's tree model never abandons the list). Skipped when the
    // abort path already rendered the remainder as the merge list itself.
    // Portage: _emerge/depgraph.py, _show_circular_deps
    let skip_redisplay = gated_abort_partial.is_some()
        && matches!(
            &result.outcome,
            portage_repo::ResolveOutcome::Aborted {
                reason: portage_repo::AbortReason::UnserializableCycle { .. },
                ..
            }
        );
    show_cycle_redisplay(ShowCycleRedisplayArgs {
        plan,
        opts,
        show_merge_list,
        result,
        skip_redisplay,
        display_entries,
        root,
        top_level_pkgs,
        columnwidth,
        color: &color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
    });

    show_slot_conflicts(ShowSlotConflictsArgs {
        plan,
        opts,
        result,
        root,
        repos,
        config,
        useoldpkg_atoms_render: &opts.useoldpkg_atoms,
        color: &color,
        config_root,
        categories,
    });
    show_deferred_unsat(ShowDeferredUnsatArgs {
        plan,
        opts,
        deferred_abort_unsat: &deferred_abort_unsat,
        result,
        root,
        top_level_pkgs,
        columnwidth,
        color: &color,
        system_atoms,
        world_atoms,
        force_reinstall_cps,
    });
}

/// Arguments of [`abi_rebuild_force_reinstall_cps`].
pub(crate) struct AbiRebuildForceReinstallArgs<'a> {
    /// The settled `(provider_cpv, consumer_cpv)` display pairs.
    pub(crate) abi_rebuilds: &'a [(String, String)],
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) root: &'a Path,
}

/// Which `(category, package)` an ABI-rebuild edge force-reinstalls for
/// the red `r` column. Consumer side: a merge-bound consumer is tagged
/// only when the edge caused its rebuild (an already-merging upgrade
/// consumer is untagged here; the replace set can still name it). Provider side:
/// a provider that reinstalls the *same* version (a slot/sub-slot move,
/// e.g. libarchive 3.1.1 `0` -> `0/13` under `--changed-slot`) keeps its
/// `r` -- Portage schedules that reinstall as a forced rebuild and tags
/// it (`_forced_rebuilds`; the slotchange-case4 oracle pins `rR`
/// libarchive). A provider that *upgrades* to a new version is never
/// tagged through this edge: Portage tags `r` only through a
/// `force_reinstall` arg (`resolver/output.py`,
/// `PkgAttrDisplay.force_reinstall`), and the only such args are the
/// rebuild/reinstall/replace sets (`_gen_reinstall_sets`,
/// `depgraph.py:5479-5480`) -- there is no provider-side ABI rule for
/// upgrades (host Portage prints a plain `U` for upgraded
/// providers like `boost-1.53.0`, `libmysqlclient-21`,
/// `slotbindtarget-2.0` and `casctarget-2.0`, while a replace-set-filed
/// provider like `mbabilib-2.0` keeps its `r` through the set).
pub(crate) fn abi_rebuild_force_reinstall_cps(
    args: AbiRebuildForceReinstallArgs<'_>,
) -> HashSet<(String, String)> {
    let AbiRebuildForceReinstallArgs {
        abi_rebuilds,
        entries,
        root,
    } = args;
    let force_reinstall_cps: HashSet<(String, String)> = abi_rebuilds
        .iter()
        .flat_map(|(provider, consumer)| [(provider, true), (consumer, false)])
        .filter_map(|(cpv, is_provider)| {
            let (c, p, v) = portage_repo::split_cpv(cpv)?;
            if is_provider {
                // Same-version reinstalls (slot moves) keep the provider
                // `r`; version upgrades never do through this edge.
                let reinstall_in_slot = entries.iter().any(|e| {
                    e.category == c
                        && e.package == p
                        && matches!(
                            &e.outcome,
                            portage_repo::PretendOutcome::Reinstall { version, .. }
                                if *version == v
                        )
                        && {
                            let slot = e.slot.clone();
                            portage_repo::installed_candidates(root, &c, &p)
                                .iter()
                                .any(|(_, s, _)| slot.as_ref().is_none_or(|want| s == want))
                        }
                });
                if !reinstall_in_slot {
                    return None;
                }
            } else {
                // The consumer side is tagged only when the edge caused its
                // rebuild. A consumer merge-bound for an upgrade this run is
                // already merging, and Portage files no such parent through
                // `dep.parent` into the replace set:
                // `_slot_operator_trigger_reinstalls` probes only a built
                // parent (`depgraph.py:3124-3127`, and the merge-bound
                // replacement node is not built), while
                // `_slot_operator_update_backtrack` files `dep.parent` only
                // when it is installed (`:2454-2456`) -- its merge-bound
                // branch needs `new_dep.parent`, which requires a probe on the
                // installed instance, i.e. an installed graph node. So the
                // `@__auto_slot_operator_replace_installed__` atom that
                // `_iter_atoms_for_pkg` needs for `force_reinstall` does not
                // name it through that arm. It still appears in the "causing
                // rebuilds" block, which walks `_slot_operator_deps` and does
                // not require `built` (`_compute_abi_rebuild_info`, `:931-1145`).
                // Portage: depgraph.py, _iter_atoms_for_pkg;
                // _gen_reinstall_sets (`:5479-5480`)
                let merging = entries.iter().any(|e| {
                    e.category == c
                        && e.package == p
                        && matches!(
                            &e.outcome,
                            portage_repo::PretendOutcome::Upgrade { .. }
                                | portage_repo::PretendOutcome::Downgrade { .. }
                        )
                });
                if merging {
                    return None;
                }
            }
            Some((c, p))
        })
        .collect();
    force_reinstall_cps
}

/// The values [`run_after_display`] reads from its caller.
pub(crate) struct RunAfterDisplayArgs<'a> {
    pub(crate) opts: &'a EmergeOpts<'a>,
    pub(crate) display_entries: &'a [GraphEntry],
    pub(crate) plan: &'a ResolvePlan,
    pub(crate) config_root: &'a Path,
    pub(crate) selected_set_args: &'a [String],
    pub(crate) show_merge_list: bool,
    pub(crate) root: &'a Path,
    pub(crate) entries: &'a Vec<GraphEntry>,
    pub(crate) system_atoms: &'a Vec<String>,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) color: Colorizer,
    pub(crate) config: &'a Config,
    /// This run's applied-updates force (target root only).
    pub(crate) updates_force: bool,
}

/// Runs the `--fetchonly`/`--fetch-all-uri` job over `entries`; the exit code.
/// `DISTDIR` follows the calling env, then the config, then Portage's default.
struct FetchonlyActionArgs<'a> {
    opts: &'a EmergeOpts<'a>,
    entries: &'a [GraphEntry],
    config: &'a Config,
    repos: &'a [RepoConfig],
    root: &'a Path,
    config_root: &'a Path,
}

fn run_fetchonly_action(args: FetchonlyActionArgs<'_>) -> u8 {
    let FetchonlyActionArgs {
        opts,
        entries,
        config,
        repos,
        root,
        config_root,
    } = args;
    let portage_tmpdir = std::env::var_os("PORTAGE_TMPDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| portage_repo::portage_tmpdir_from_config(config));
    let distdir = std::env::var_os("DISTDIR")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            config
                .other_vars
                .get("DISTDIR")
                .map(std::path::PathBuf::from)
        })
        .unwrap_or_else(|| std::path::PathBuf::from("/var/cache/distfiles"));
    // A listing starts nothing worth watching; a real fetch publishes its task.
    let _monitor = (!opts.pretend).then(|| crate::portageq::Monitor::start_for_config(config));
    let code = emerge_build::run_fetchonly(emerge_build::RunFetchonlyArgs {
        entries,
        config,
        repos,
        root,
        pkgdir: &std::path::PathBuf::from(&config.pkgdir),
        portage_tmpdir: &portage_tmpdir,
        distdir: &distdir,
        config_root,
        shell: opts.shell,
        debug: opts.debug,
        pretend: opts.pretend,
        all_uri: opts.fetch_all_uri,
        keep_going: opts.keeps_going(),
    });
    u8::try_from(code).unwrap_or(1)
}

/// Says before a merge that rows the plan shows for the running root will be
/// merged into `root`.
fn warn_running_root_rows(entries: &[portage_repo::GraphEntry], root: &std::path::Path) {
    let running = portage_repo::running_root_from_env();
    let moved = entries
        .iter()
        .filter(|e| {
            e.targets_running_root
                && !matches!(
                    e.outcome,
                    portage_repo::PretendOutcome::AlreadyInstalled { .. }
                        | portage_repo::PretendOutcome::Uninstall { .. }
                        | portage_repo::PretendOutcome::NoVisibleCandidate
                )
                && emerge_build::entry_merge_root(e, root) != running
        })
        .count();
    if moved > 0 && running != root {
        eprintln!(
            " * {moved} package(s) planned for the running root will be merged into ROOT: \
             set PORTUALE_ALLOW_RUNNING_ROOT_WRITES=1 to write to {}.",
            running.display()
        );
    }
}

/// Everything a non-`--pretend` run does after the display: prompts, then the merge.
pub(crate) fn run_after_display(args: RunAfterDisplayArgs<'_>) -> Option<ExitCode> {
    let RunAfterDisplayArgs {
        opts,
        display_entries,
        plan,
        config_root,
        selected_set_args,
        show_merge_list,
        root,
        entries,
        system_atoms,
        repos,
        color,
        config,
        updates_force,
    } = args;
    if !(opts.pretend || opts.fetchonly || opts.buildpkgonly) {
        warn_running_root_rows(entries, root);
    }
    // A remote `--pretend` preview: the read-only gates and the unit count.
    if opts.pretend
        && let Some(code) = crate::remote::pretend_remote_tail(entries, config)
    {
        return Some(code);
    }
    // `--pretend --fetchonly`: the URIs, no merge list. Portage runs the Scheduler in
    // listing mode after an optional prompt (actions.py:541-543, EbuildFetchonly.py).
    if opts.pretend && opts.fetchonly {
        if opts.ask
            && !ask_confirm(
                &color,
                "Would you like to fetch the source files for these packages?",
            )
        {
            return Some(ExitCode::from(130));
        }
        return match run_fetchonly_action(FetchonlyActionArgs {
            opts,
            entries,
            config,
            repos,
            root,
            config_root,
        }) {
            0 => None,
            code => Some(ExitCode::from(code)),
        };
    }
    if !opts.pretend {
        // An empty displayed plan quits here (before the rotation and the
        // scheduler), after every failure gate above. `--resume` never reaches
        // here. The selective deferral still rotates and records world favorites.
        // Portage: _emerge/actions.py, action_build
        let mergecount = display_entries
            .iter()
            .filter_map(emerge_build::resume_cpv)
            .count();
        // Selective-without-`--oneshot` world candidates: plain favorites and
        // user `@set`s (built-ins never count). `--onlydeps` counts like
        // `--oneshot` here. See `selective_noop_deferred`.
        let deferred = selective_noop_deferred(SelectiveNoopDeferredArgs {
            selective: plan.selective,
            oneshot_or_onlydeps: opts.oneshot || opts.onlydeps,
            has_world_candidates: opts.atom_args.iter().any(|a| !a.starts_with('@'))
                || !selected_set_args.is_empty(),
        });
        if let Some(code) = show_nothing_to_merge(ShowNothingToMergeArgs {
            opts,
            show_merge_list,
            mergecount,
            deferred,
            root,
            selected_set_args,
            entries,
            system_atoms,
            repos,
            color,
        }) {
            return Some(code);
        }
        // `--ask` prompts once, after the whole merge list, before anything builds.
        // Portage: _emerge/actions.py, action_build
        let prompt = if opts.fetchonly {
            "Would you like to fetch the source files for these packages?"
        } else {
            "Would you like to merge these packages?"
        };
        if opts.ask && !ask_confirm(&color, prompt) {
            return Some(ExitCode::from(130));
        }
        // `--fetchonly`: download only. Nothing below runs: no vdb, world or resume
        // writes (mtimedb is read-only under fetch-only).
        // Portage: _emerge/actions.py, action_build; mtimedb.py
        if opts.fetchonly {
            return Some(ExitCode::from(run_fetchonly_action(FetchonlyActionArgs {
                opts,
                entries,
                config,
                repos,
                root,
                config_root,
            })));
        }
        let MergeSetupOut {
            status_mode,
            jobs,
            package_options,
            portage_tmpdir,
            mut merge_options,
        } = merge_setup(opts, entries, config, root);
        merge_options.world_recorder = world_recorder(root, opts, system_atoms, repos);
        merge_options.quiet = opts.quiet;
        merge_options.quiet_fail = opts.quiet_fail;

        // With `FEATURES=buildpkg` / `--buildpkg`, a binpkg of each source entry
        // is written into `$PKGDIR` as a side effect of the merge.
        let buildpkg_on = buildpkg_from_config(opts.buildpkg_opt, config);
        let buildpkg = buildpkg_on.then_some(&package_options);
        // `emerge -k`: the resolver may have put a local-`$PKGDIR` binary on the
        // plan, so the per-entry binary-vs-source executor runs here too, not just
        // under `getbinpkg`. A pure local merge stays offline (binhost touched
        // only when the file is missing).
        let has_binary_entry = entries
            .iter()
            .any(|e| e.source == portage_repo::CandidateSource::Binary);
        if opts.buildpkgonly {
            // Dropping the monitor removes the file and the socket on every exit path.
            let _monitor = crate::portageq::Monitor::start_for_merge(&merge_options);
            if let Err(e) = emerge_build::run_buildpkgonly(emerge_build::RunBuildpkgonlyArgs {
                entries,
                config,
                repos,
                root,
                portage_tmpdir: &portage_tmpdir,
                options: &package_options,
                keep_going: opts.keeps_going(),
                jobs,
                mode: status_mode,
            }) {
                eprintln!("emerge: {e}");
                return Some(ExitCode::from(1));
            }
        } else if plan.getbinpkg || has_binary_entry {
            if let Some(failed) = run_binary_merge_plan(RunBinaryMergePlanArgs {
                opts,
                entries,
                config,
                repos,
                root,
                portage_tmpdir: &portage_tmpdir,
                package_options: &package_options,
                merge_options: &merge_options,
                buildpkg,
                status_mode,
            }) {
                return Some(finish_failed_merge(FinishFailedMergeArgs {
                    failed,
                    opts,
                    root,
                    system_atoms,
                    repos,
                    config,
                    selected_set_args,
                    color,
                }));
            }
        } else if let Some(failed) = run_source_merge_plan(RunSourceMergePlanArgs {
            opts,
            jobs,
            entries,
            root,
            repos,
            portage_tmpdir: &portage_tmpdir,
            merge_options: &merge_options,
            buildpkg,
            status_mode,
        }) {
            return Some(finish_failed_merge(FinishFailedMergeArgs {
                failed,
                opts,
                root,
                system_atoms,
                repos,
                config,
                selected_set_args,
                color,
            }));
        }

        if let Some(code) = record_world_after_merge(RecordWorldAfterMergeArgs {
            opts,
            root,
            entries,
            system_atoms,
            repos,
            selected_set_args,
        }) {
            return Some(code);
        }

        // With a user-set `AUTOCLEAN=yes` -- or the applied-updates
        // force from this run's fresh `profiles/updates/` files -- a
        // successful merge is followed by the `--clean` selection
        // system-wide (a `--buildpkgonly` run builds without merging,
        // so it never cleans). `--pretend` cannot reach here, and a
        // failed merge returns above.
        // Portage: _emerge/actions.py, action_build; run_action (force)
        if !opts.buildpkgonly && (autoclean_enabled(config) || updates_force) {
            run_autoclean_after_merge(RunAutocleanAfterMergeArgs {
                root,
                config_root,
                config,
                repos,
                shell: opts.shell,
                debug: opts.debug,
                ask: opts.ask,
                quiet: opts.quiet,
                noinfo: config_features_list(config).iter().any(|t| t == "noinfo"),
                color: &color,
                jobs: opts.jobs,
                load_average: opts.load_average,
            });
        }

        if let Some(code) = show_post_merge_notices(ShowPostMergeNoticesArgs {
            opts,
            entries,
            config,
            root,
            color,
            repos,
        }) {
            return Some(code);
        }
    }
    None
}
