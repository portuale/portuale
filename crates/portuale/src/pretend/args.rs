//! Parsing `emerge` arguments into [`EmergeOpts`].

use crate::pretend::*;

use portage_emerge_args::{ParseError, Token, parse};

/// The options `run` reads, parsed from argv (`EMERGE_DEFAULT_OPTS`
/// first, so argv wins for last-wins options).
#[derive(Debug)]
pub(crate) struct EmergeOpts<'a> {
    pub(crate) atom_args: Vec<&'a str>,
    pub(crate) pretend: bool,
    pub(crate) ask: bool,
    pub(crate) read_news: bool,
    pub(crate) resume: bool,
    pub(crate) skipfirst: bool,
    /// `--verbose` level: 0 off, 1 for `-v`, 2+ for repeated occurrences.
    pub(crate) verbose: u32,
    pub(crate) quiet: bool,
    pub(crate) newuse: bool,
    pub(crate) changed_use: bool,
    pub(crate) nodeps: bool,
    pub(crate) onlydeps: bool,
    pub(crate) onlydeps_with_rdeps: bool,
    pub(crate) onlydeps_with_ideps: bool,
    pub(crate) oneshot: bool,
    pub(crate) tree: bool,
    pub(crate) unordered_display: bool,
    pub(crate) columns: bool,
    pub(crate) alphabetical: bool,
    pub(crate) noconfmem: bool,
    pub(crate) color_opt: Option<bool>,
    pub(crate) lib_check: bool,
    pub(crate) update: bool,
    /// `--update-if-installed`: implies `update`, and drops arguments that
    /// have no installed instance. Portage: create_depgraph_params.py:139-143
    pub(crate) update_if_installed: bool,
    pub(crate) deep: portage_repo::Deep,
    pub(crate) excluded: Vec<String>,
    pub(crate) reinstall_atoms: Vec<String>,
    pub(crate) useoldpkg_atoms: Vec<String>,
    pub(crate) rebuild_if_new_slot: bool,
    pub(crate) rebuild_if_unbuilt: Option<bool>,
    pub(crate) rebuild_if_new_rev: Option<bool>,
    pub(crate) rebuild_if_new_ver: Option<bool>,
    pub(crate) binpkg_changed_deps_override: Option<bool>,
    pub(crate) use_ebuild_visibility: bool,
    pub(crate) rebuild_exclude: Vec<String>,
    pub(crate) rebuild_ignore: Vec<String>,
    pub(crate) complete_graph: bool,
    pub(crate) ignore_world: bool,
    pub(crate) complete_if_new_use: Option<bool>,
    pub(crate) complete_if_new_ver: Option<bool>,
    pub(crate) dynamic_deps: bool,
    pub(crate) misspell_suggestions: bool,
    pub(crate) package_moves: bool,
    pub(crate) implicit_system_deps: bool,
    pub(crate) usepkg_exclude: Vec<String>,
    pub(crate) usepkg_include: Vec<String>,
    pub(crate) getbinpkg_exclude: Vec<String>,
    pub(crate) getbinpkg_include: Vec<String>,
    pub(crate) json: bool,
    pub(crate) deselect: bool,
    pub(crate) deselect_n: bool,
    pub(crate) unmerge: bool,
    pub(crate) depclean: bool,
    pub(crate) prune: bool,
    pub(crate) config_action: bool,
    pub(crate) list_sets: bool,
    pub(crate) search_action: bool,
    pub(crate) searchdesc: bool,
    pub(crate) fuzzy_search: bool,
    pub(crate) regex_search_auto: bool,
    pub(crate) search_similarity: f64,
    pub(crate) check_news: bool,
    pub(crate) regen_action: bool,
    pub(crate) metadata_action: bool,
    pub(crate) sync_action: bool,
    pub(crate) clean_action: bool,
    pub(crate) rage_clean: bool,
    pub(crate) info_action: bool,
    /// `--version`/`-V`: print the `Portage ...` line, exit 0.
    pub(crate) version_action: bool,
    /// `--status`: show the running emerge jobs (the observability viewer).
    pub(crate) status_action: bool,
    pub(crate) with_bdeps: bool,
    pub(crate) with_bdeps_given: bool,
    pub(crate) with_bdeps_auto: bool,
    pub(crate) changed_deps: bool,
    pub(crate) changed_slot: bool,
    /// `--cycle-break=y`: build a package twice, first with reduced USE,
    /// to break a circular dependency (off by default).
    pub(crate) cycle_break: bool,
    /// `--cycle-break` appeared on argv or EMERGE_DEFAULT_OPTS (either value).
    pub(crate) cycle_break_given: bool,
    pub(crate) newrepo: bool,
    pub(crate) emptytree: bool,
    pub(crate) buildpkgonly: bool,
    /// `--fetchonly`/`-f`: fetch the sources, merge nothing (`--pretend`: list them).
    pub(crate) fetchonly: bool,
    /// `--fetch-all-uri`/`-F`: like `--fetchonly` for every file of `SRC_URI`; implies it.
    pub(crate) fetch_all_uri: bool,
    pub(crate) buildpkg_opt: Option<bool>,
    pub(crate) quiet_build: Option<bool>,
    /// `--quiet-fail[=y|n]`: no whole-log dump when the only build in a background run fails.
    pub(crate) quiet_fail: bool,
    pub(crate) buildpkg_exclude: Vec<String>,
    pub(crate) keep_going: Option<bool>,
    pub(crate) debug: bool,
    pub(crate) jobs: usize,
    /// Whether `--jobs`/`-j` was given (any value), so a resume can tell an
    /// explicit serial `--jobs=1` from the untouched default.
    pub(crate) jobs_given: bool,
    pub(crate) load_average: Option<f64>,
    pub(crate) root_deps: bool,
    pub(crate) with_test_deps: bool,
    pub(crate) changed_deps_report: bool,
    pub(crate) verbose_slot_rebuilds: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    pub(crate) backtrack_max: u32,
    pub(crate) solver: portage_repo::SolverKind,
    pub(crate) verbose_conflicts: bool,
    pub(crate) autounmask: Option<bool>,
    pub(crate) autounmask_keep_keywords: Option<bool>,
    pub(crate) autounmask_use: Option<bool>,
    pub(crate) autounmask_license: Option<bool>,
    pub(crate) autounmask_keep_masks: Option<bool>,
    pub(crate) autounmask_only: bool,
    pub(crate) autounmask_continue: Option<bool>,
    pub(crate) autounmask_backtrack: Option<bool>,
    pub(crate) usepkg: bool,
    // Whether `--usepkg`/`-k` was given (any value, incl. `=n` and via
    // `EMERGE_DEFAULT_OPTS`, which parses through the same function).
    // Portage tests key presence (`"--usepkg" not in myopts`), so an
    // explicit `=n` still turns bdeps-auto off; the value alone cannot.
    pub(crate) usepkg_given: bool,
    pub(crate) usepkgonly: bool,
    pub(crate) getbinpkg: bool,
    // Whether `--getbinpkg`/`-g` was given (any value). Only read to tell
    // an explicit `=n` (which vetoes the `FEATURES=getbinpkg` fold) apart
    // from the untouched default.
    pub(crate) getbinpkg_given: bool,
    pub(crate) getbinpkgonly: bool,
    pub(crate) binpkg_respect_use: Option<bool>,
    // Accepted like Portage; all three act now.
    pub(crate) binpkg_respect_user_patches: Option<bool>,
    pub(crate) circular_deps_report: Option<CircularDepsReport>,
    pub(crate) merge_wait_scope: Option<MergeWaitScope>,
    pub(crate) quickpkg_direct: Option<bool>,
    pub(crate) quickpkg_direct_root: Option<String>,
    pub(crate) rebuilt_binaries: Option<bool>,
    pub(crate) rebuilt_binaries_timestamp: Option<u64>,
    pub(crate) noreplace: bool,
    pub(crate) selective_flag: Option<bool>,
    pub(crate) shell: ebuild_phases::ShellBackend,
}

impl EmergeOpts<'_> {
    /// Whether `--keep-going` is on. The field also tells an explicit `=n`,
    /// which `--resume` needs to override the saved option.
    pub(crate) fn keeps_going(&self) -> bool {
        self.keep_going.unwrap_or(false)
    }
}

impl<'a> Default for EmergeOpts<'a> {
    fn default() -> Self {
        Self {
            atom_args: Vec::new(),
            pretend: false,
            // --ask/-a: prompt after the list, before anything executes. Bare Enter
            // = Yes; "No"/EOF/SIGINT exits 130. Ignored under `--pretend`.
            ask: false,
            // --read-news: with `--ask`, offer `eselect news read` while calculating
            // dependencies. Alone it changes nothing.
            read_news: false,
            // --resume/-r replays the previous failed merge list; --skipfirst drops
            // its first entry. Portuale writes that list when a source merge fails.
            // Portage: _emerge/Scheduler.py
            resume: false,
            skipfirst: false,
            verbose: 0,
            quiet: false,
            newuse: false,
            changed_use: false,
            nodeps: false,
            onlydeps: false,
            // `--onlydeps-with-rdeps`/`--onlydeps-with-ideps`: keep the key class for
            // an `--onlydeps` root (defaults: rdeps on, ideps off). Inert without
            // `--onlydeps`.
            onlydeps_with_rdeps: true,
            onlydeps_with_ideps: false,
            // --oneshot/-1: don't record the target in world on a merge, and don't
            // colour it as a would-be world member at --pretend.
            oneshot: false,
            // --tree/-t and --unordered-display: display-only, independent of
            // resolution (see `print_tree`).
            tree: false,
            unordered_display: false,
            // --columns: display-only like --tree; mutually exclusive with --tree
            // (checked once parsing finishes).
            columns: false,
            // --alphabetical: display-only USE ordering (see `use_suffix`).
            alphabetical: false,
            // --noconfmem: ignore config memory and re-offer protected updates.
            noconfmem: false,
            // --color y|n: a REQUIRED value, not an optional-value flag. `None` =
            // not given (fall through to the NO_COLOR/NOCOLOR/isatty gate).
            color_opt: None,
            // --depclean-lib-check y|n (default y): the `NEEDED.ELF.2` scan for
            // `--depclean`/`--prune`.
            lib_check: true,
            update: false,
            update_if_installed: false,
            deep: portage_repo::Deep::NotRequested,
            excluded: Vec::new(),
            // --reinstall-atoms / --useoldpkg-atoms: repeatable, space-separated per
            // occurrence, like --exclude. A matching installed package is forced to
            // re-merge / prefers its binary over a newer ebuild.
            reinstall_atoms: Vec::new(),
            useoldpkg_atoms: Vec::new(),
            // --rebuild-if-new-slot (default y): the `:=` slot-operator auto-rebuild.
            rebuild_if_new_slot: true,
            // --rebuild-if-unbuilt / --rebuild-if-new-rev / --rebuild-if-new-ver (all
            // off by default). `Option` so the precedence below can resolve once
            // parsing finishes (`unbuilt` clears rev+ver; `rev` clears ver).
            rebuild_if_unbuilt: None,
            rebuild_if_new_rev: None,
            rebuild_if_new_ver: None,
            // `--binpkg-changed-deps[=y|n]`: `None` = auto (on unless `--usepkgonly`).
            // `--use-ebuild-visibility[=y|n]` (default off).
            binpkg_changed_deps_override: None,
            use_ebuild_visibility: false,
            // --rebuild-exclude (parent skipped) / --rebuild-ignore (dep never
            // triggers): same repeatable/space-separated shape as --exclude.
            rebuild_exclude: Vec::new(),
            rebuild_ignore: Vec::new(),
            // --complete-graph (off by default): force the deep walk over all known
            // dependencies. `--rebuild-if-*` imply it; `--nodeps` pops it.
            // Portage: create_depgraph_params.py
            complete_graph: false,
            // --ignore-world: drop `@world` (with `@selected`/`@system`/`@profile`)
            // from the complete-graph seeds, and skip the `@selected` uninstall
            // guard. No removal-action effect.
            ignore_world: false,
            // --complete-graph-if-new-use / --complete-graph-if-new-ver: both default
            // ON; only `=n` opts out. `None` = never given (on).
            complete_if_new_use: None,
            complete_if_new_ver: None,
            // --dynamic-deps (default y): an AlreadyInstalled package's `--deep` walk
            // reads the current ebuild; `=n` reads the vdb snapshot. `--nodeps`
            // forces it off.
            dynamic_deps: true,
            // --misspell-suggestions (default y): suggest close package names for a
            // nonexistent top-level `cat/pkg`. Only `=n` disables it.
            misspell_suggestions: true,
            // --package-moves (default y): whether `profiles/updates/` moves apply.
            // A process-global, like `--color`.
            package_moves: true,
            // --implicit-system-deps (default y): `@system` members count as implicit
            // dependencies. With `=n` the @system-first merge-order bias is skipped.
            implicit_system_deps: true,
            // --usepkg-exclude/--usepkg-include: same append shape as --exclude, but
            // scoped to binary-candidate eligibility (see `filter_usepkg_exclude_include`).
            usepkg_exclude: Vec::new(),
            usepkg_include: Vec::new(),
            // --getbinpkg-exclude/--getbinpkg-include: same append shape as
            // --exclude, validated with the strict family rule (see
            // `validate_exclude_options`). The refresh layer folds them
            // with each binrepo's own keys and filters the remote index
            // before candidates are read (S0 G cells).
            getbinpkg_exclude: Vec::new(),
            getbinpkg_include: Vec::new(),
            json: false,
            deselect: false,
            // `--deselect=n` (distinct from "not given"): consulted by `--depclean
            // <atoms>` (default keep-behavior on). Never triggers deselect itself.
            deselect_n: false,
            // --unmerge/-C, --depclean/-c, --prune/-P, --config: standalone actions.
            unmerge: false,
            depclean: false,
            prune: false,
            config_action: false,
            // --list-sets / --search / --searchdesc / --check-news: standalone
            // read-only query actions.
            list_sets: false,
            search_action: false,
            searchdesc: false,
            // --fuzzy-search (default y): `emerge --search`'s `SequenceMatcher` fuzzy
            // matching. Only `--fuzzy-search=n` disables it.
            fuzzy_search: true,
            // --regex-search-auto (default y): auto-detect a regex search key.
            regex_search_auto: true,
            // --search-similarity (a float 0..100, default 80): the minimum fuzzy-hit
            // ratio percentage.
            search_similarity: 80.0,
            check_news: false,
            // --regen: regenerate every repo's `metadata/md5-cache` (rejects
            // `--pretend`). --metadata transfers a repo's cache (a no-op here:
            // portuale reads `metadata/md5-cache` directly, with no `depcachedir`).
            // --sync is a permanent non-goal (moved to `emaint sync`).
            regen_action: false,
            metadata_action: false,
            sync_action: false,
            // --clean / --rage-clean: standalone removal actions. --rage-clean is a
            // fast --unmerge (same selection, skips CLEAN_DELAY + prerm/postrm);
            // --clean keeps only the newest version per slot.
            clean_action: false,
            rage_clean: false,
            // --info: a standalone read-only query action.
            info_action: false,
            version_action: false,
            // --status: the observability viewer, also read-only.
            status_action: false,
            with_bdeps: true,
            with_bdeps_given: false,
            with_bdeps_auto: true,
            changed_deps: false,
            changed_slot: false,
            cycle_break: false,
            cycle_break_given: false,
            // --newrepo: plain boolean, no value at all.
            newrepo: false,
            // --emptytree/-e: reinstall every atom in the deep dependency tree as
            // though nothing is installed.
            emptytree: false,
            // --buildpkgonly/-B: plain boolean, like --newrepo.
            buildpkgonly: false,
            fetchonly: false,
            fetch_all_uri: false,
            // --buildpkg/-b: `None` = not given (fall back to `FEATURES=buildpkg`).
            // Only matters on a non-`--pretend` source merge.
            buildpkg_opt: None,
            // `--quiet-build[=y|n]`: redirect a build's phase output to
            // `${T}/build.log`. `None` = not given. Also implied by `-q` and `-j` >1.
            quiet_build: None,
            quiet_fail: false,
            // --buildpkg-exclude: matching source entries are merged but not binpkg'd.
            buildpkg_exclude: Vec::new(),
            // --keep-going[=y|n]: only meaningful alongside `--buildpkgonly`
            // (without `--pretend`).
            keep_going: None,
            // --debug/-d: `PORTAGE_DEBUG=1` in the phase env for a build; a no-op
            // for `--pretend`. Threaded into the build/merge/config/unmerge paths.
            debug: false,
            // --jobs[=N|y|n] / -j[N]: max concurrent package builds. Default 1
            // (serial); bare/`y` means unlimited; `n` means serial; explicit `0`
            // means the CPU count.
            // The vdb merge step stays serialized; only `--regen` and plain source
            // `emerge <atom>` consult this.
            jobs: 1,
            jobs_given: false,
            // --load-average[=LA] / -l[LA]: don't start an *additional* build while
            // the 1-minute load average is above `LA`. `None` = no throttle.
            // Only meaningful together with `--jobs` > 1.
            load_average: None,
            // --root-deps (+ bare/`rdeps` form): running-root satisfiability for
            // DEPEND/BDEPEND/IDEPEND atoms. `rdeps` is a no-op at EAPI 7+.
            // Portage: main.py; see `root_deps_satisfied_atoms`.
            root_deps: false,
            with_test_deps: false,
            changed_deps_report: false,
            // --verbose-slot-rebuilds (default y, NOT gated on `--verbose`): the "are
            // causing rebuilds:" block. Only `=n` suppresses it.
            verbose_slot_rebuilds: true,
            // --ignore-built-slot-operator-deps: skip the slot-operator auto-rebuild
            // scan entirely (debugging aid).
            ignore_built_slot_operator_deps: false,
            // --backtrack=COUNT: the resolver's retry ceiling after a solvable slot
            // conflict (`--backtrack=0` disables backtracking).
            backtrack_max: DEFAULT_BACKTRACK_MAX,
            // --solver=<portage|pubgrub>: portuale-only pick of the solving
            // algorithm (default: the backtracking walk Portage runs).
            solver: portage_repo::SolverKind::Portage,
            // --verbose-conflicts: show *every* parent atom of a slot conflict.
            // Pure display; never reaches the resolver.
            verbose_conflicts: false,
            // --autounmask/--autounmask-keep-keywords: bare flag, `=y`/`=True`, or
            // `=n`. Defaults resolve below, where consumed.
            autounmask: None,
            autounmask_keep_keywords: None,
            autounmask_use: None,
            // --autounmask-license: REQUIRED value. OFF unless `--autounmask` is
            // explicit or `=y` is given.
            autounmask_license: None,
            // --autounmask-keep-masks: masks are KEPT by default; an explicit
            // `--autounmask` clears the default, only `=n`/`=y` overrides.
            autounmask_keep_masks: None,
            // --autounmask-only: resolve the graph, show the problems, return 0 --
            // skipping the whole merge list. Nothing is ever built.
            autounmask_only: false,
            // --autounmask-continue (write the changes and keep merging; pretend-gated)
            // and --autounmask-backtrack (REQUIRED value, disabled by default).
            // `--autounmask-continue` also implies `--autounmask-backtrack=y`.
            // `None` = flag not given.
            autounmask_continue: None,
            autounmask_backtrack: None,
            // --usepkg/-k, --usepkgonly/-K, --binpkg-respect-use. The respect-use
            // default ("auto", effectively on without `--usepkgonly`) resolves below.
            usepkg: false,
            usepkg_given: false,
            usepkgonly: false,
            // --getbinpkg/-g, --getbinpkgonly/-G: folded into `usepkg`/`usepkgonly`;
            // `getbinpkg` additionally turns on *remote* candidate loading.
            getbinpkg: false,
            getbinpkg_given: false,
            getbinpkgonly: false,
            binpkg_respect_use: None,
            binpkg_respect_user_patches: None,
            circular_deps_report: None,
            merge_wait_scope: None,
            // --quickpkg-direct (+ REQUIRED value) + --quickpkg-direct-root: when
            // active, every package installed in the source root becomes a binary
            // candidate for the target-`ROOT` build.
            // Portage: actions.py
            quickpkg_direct: None,
            quickpkg_direct_root: None,
            // --rebuilt-binaries: auto-on when --usepkgonly/--deep/--update are ALL
            // given together. Resolved below, once those three are known.
            rebuilt_binaries: None,
            rebuilt_binaries_timestamp: None,
            noreplace: false,
            // `None` until an explicit `--selective[=y|n]` is given, so `n` can
            // override whatever the other triggers computed.
            selective_flag: None,
            // `--shell bash|brush` (default `bash`, portuale-only): which shell backend
            // executes phase chains. Inert under `--pretend`. Threaded into every
            // non-`--pretend` phase chain (merge, removal-hook, `--config`).
            shell: ebuild_phases::ShellBackend::default(),
        }
    }
}

/// An explicit `--jobs=0` means the CPU count. Shared by every `--jobs`
/// spelling below.
fn jobs_count(n: usize) -> usize {
    if n == 0 {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    } else {
        n
    }
}
/// One option token: the argv word, its value, and where that value sat.
struct ApplyArgs<'o, 'a> {
    opts: &'o mut EmergeOpts<'a>,
    spec: &'static portage_emerge_args::OptSpec,
    value: Option<&'a str>,
    value_index: Option<usize>,
    word: &'a str,
}

/// The value a value-taking token always carries.
fn value_of<'a>(a: &ApplyArgs<'_, 'a>) -> &'a str {
    a.value.expect("a value option carries a value")
}

/// `argument OPT: invalid choice` line, as argparse words it.
// Portage: _emerge/main.py, parse_opts
fn invalid_choice(opt: &str, value: &str, choices: &str) -> ExitCode {
    parser_error(&format!(
        "argument {opt}: invalid choice: '{value}' (choose from {choices})"
    ))
}

/// Format of the circular-dependency report (`--circular-deps-report`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CircularDepsReport {
    Text,
    Json,
}

/// Which packages `--merge-wait-scope` treats as system packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum MergeWaitScope {
    /// `@system` plus its transitive runtime dependencies (Portage's
    /// default, preserving the historical behaviour).
    #[default]
    Deep,
    System,
    Toolchain,
    None,
}

impl MergeWaitScope {
    /// The `emerge` spelling, also used in the saved resume list.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            MergeWaitScope::Deep => "deep",
            MergeWaitScope::System => "system",
            MergeWaitScope::Toolchain => "toolchain",
            MergeWaitScope::None => "none",
        }
    }

    /// Parses what [`MergeWaitScope::as_str`] writes.
    pub(crate) fn parse(s: &str) -> Option<MergeWaitScope> {
        match s {
            "deep" => Some(MergeWaitScope::Deep),
            "system" => Some(MergeWaitScope::System),
            "toolchain" => Some(MergeWaitScope::Toolchain),
            "none" => Some(MergeWaitScope::None),
            _ => None,
        }
    }
}

/// Prompt and process-wide flags.
fn apply_prompt_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--pretend" => a.opts.pretend = true,
        "--ask-enter-invalid" => {
            ASK_ENTER_INVALID.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        "--ignore-default-opts" => {}
        "--ask" => match a.value {
            None | Some("y" | "True") => a.opts.ask = true,
            Some("n") => a.opts.ask = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--read-news" => match a.value {
            None | Some("y" | "True") => a.opts.read_news = true,
            Some("n") => a.opts.read_news = false,
            Some(_) => return Err(report_option(a.word)),
        },
        _ => return Ok(false),
    }
    Ok(true)
}

/// Update-mode flags.
fn apply_mode_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--newuse" => a.opts.newuse = true,
        "--changed-use" => a.opts.changed_use = true,
        "--nodeps" => a.opts.nodeps = true,
        "--onlydeps" => a.opts.onlydeps = true,
        "--onlydeps-with-rdeps" => match a.value {
            None | Some("y" | "True") => a.opts.onlydeps_with_rdeps = true,
            Some("n") => a.opts.onlydeps_with_rdeps = false,
            Some(other) => {
                return Err(invalid_choice(a.spec.long, other, "'True', 'y', 'n'"));
            }
        },
        "--onlydeps-with-ideps" => match a.value {
            None | Some("y" | "True") => a.opts.onlydeps_with_ideps = true,
            Some("n") => a.opts.onlydeps_with_ideps = false,
            Some(other) => {
                return Err(invalid_choice(a.spec.long, other, "'True', 'y', 'n'"));
            }
        },
        "--oneshot" => a.opts.oneshot = true,
        _ => return Ok(false),
    }
    Ok(true)
}

/// Display-only flags.
fn apply_display_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--tree" => a.opts.tree = true,
        "--unordered-display" => a.opts.unordered_display = true,
        "--columns" => a.opts.columns = true,
        "--alphabetical" => a.opts.alphabetical = true,
        "--color" => {
            a.opts.color_opt = match value_of(a) {
                "y" => Some(true),
                "n" => Some(false),
                other => {
                    return Err(parser_error(&format!(
                        "argument --color: invalid choice: '{other}' (choose from 'y', 'n')"
                    )));
                }
            };
        }
        "--depclean-lib-check" => {
            a.opts.lib_check = !matches!(a.value, Some("n" | "N"));
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Depth and backtrack limits.
fn apply_depth_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--update" => a.opts.update = true,
        "--update-if-installed" => {
            a.opts.update = true;
            a.opts.update_if_installed = true;
        }
        "--noreplace" => a.opts.noreplace = true,
        "--deep" => match (a.value, a.value_index) {
            (None, _) => a.opts.deep = portage_repo::Deep::Unlimited,
            (Some(value), Some(_)) => match value.parse::<u32>() {
                Ok(0) => a.opts.deep = portage_repo::Deep::NotRequested,
                Ok(n) => a.opts.deep = portage_repo::Deep::Bounded(n),
                Err(_) => {
                    // The older parser kept the word as a positional; the
                    // shared parser reads it as a wider integer, so put it back.
                    a.opts.deep = portage_repo::Deep::Unlimited;
                    a.opts.atom_args.push(value);
                }
            },
            (Some(value), None) => match value.parse::<u32>() {
                Ok(0) => a.opts.deep = portage_repo::Deep::NotRequested,
                Ok(n) => a.opts.deep = portage_repo::Deep::Bounded(n),
                Err(_) => {
                    return Err(parser_error(&format!(
                        "Invalid --deep parameter: '{value}'\n"
                    )));
                }
            },
        },
        "--backtrack" => match (a.value, a.value_index) {
            (None, _) => {}
            (Some(value), Some(_)) => {
                if let Ok(n) = value.parse::<u32>() {
                    a.opts.backtrack_max = n;
                } else {
                    a.opts.atom_args.push(value);
                }
            }
            (Some(value), None) => match value.parse::<u32>() {
                Ok(n) => a.opts.backtrack_max = n,
                Err(_) => {
                    return Err(parser_error(&format!(
                        "Invalid --backtrack parameter: '{value}'\n"
                    )));
                }
            },
        },
        _ => return Ok(false),
    }
    Ok(true)
}

/// Repeatable atom-list flags.
fn apply_atom_list_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--exclude" => {
            let value = value_of(a);
            a.opts
                .excluded
                .extend(value.split_whitespace().map(String::from));
        }
        "--reinstall-atoms" => {
            let value = value_of(a);
            a.opts
                .reinstall_atoms
                .extend(value.split_whitespace().map(String::from));
        }
        "--useoldpkg-atoms" => {
            let value = value_of(a);
            a.opts
                .useoldpkg_atoms
                .extend(value.split_whitespace().map(String::from));
        }
        "--rebuild-exclude" => {
            let value = value_of(a);
            a.opts
                .rebuild_exclude
                .extend(value.split_whitespace().map(String::from));
        }
        "--rebuild-ignore" => {
            let value = value_of(a);
            a.opts
                .rebuild_ignore
                .extend(value.split_whitespace().map(String::from));
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Rebuild-trigger flags.
fn apply_rebuild_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--dynamic-deps" => a.opts.dynamic_deps = !matches!(a.value, Some("n" | "N")),
        "--misspell-suggestions" => {
            a.opts.misspell_suggestions = !matches!(a.value, Some("n" | "N"));
        }
        "--package-moves" => a.opts.package_moves = !matches!(a.value, Some("n" | "N")),
        "--implicit-system-deps" => {
            a.opts.implicit_system_deps = !matches!(a.value, Some("n" | "N"));
        }
        "--rebuild-if-new-slot" => {
            a.opts.rebuild_if_new_slot = !matches!(a.value, Some("n" | "N"));
        }
        "--rebuild-if-unbuilt" => {
            a.opts.rebuild_if_unbuilt =
                Some(a.value.is_none() || matches!(a.value, Some("y" | "True")));
        }
        "--rebuild-if-new-rev" => {
            a.opts.rebuild_if_new_rev =
                Some(a.value.is_none() || matches!(a.value, Some("y" | "True")));
        }
        "--rebuild-if-new-ver" => {
            a.opts.rebuild_if_new_ver =
                Some(a.value.is_none() || matches!(a.value, Some("y" | "True")));
        }
        "--binpkg-changed-deps" => {
            a.opts.binpkg_changed_deps_override =
                Some(a.value.is_none() || matches!(a.value, Some("y" | "True")));
        }
        "--use-ebuild-visibility" => {
            a.opts.use_ebuild_visibility =
                a.value.is_none() || matches!(a.value, Some("y" | "True"));
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Complete-graph and binary-eligibility flags.
fn apply_graph_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--complete-graph" => {
            a.opts.complete_graph = a.value.is_none() || matches!(a.value, Some("y" | "True"));
        }
        "--ignore-world" => {
            a.opts.ignore_world = a.value.is_none() || matches!(a.value, Some("y" | "True"));
        }
        "--complete-graph-if-new-use" => {
            a.opts.complete_if_new_use = Some(!matches!(a.value, Some("n" | "N")));
        }
        "--complete-graph-if-new-ver" => {
            a.opts.complete_if_new_ver = Some(!matches!(a.value, Some("n" | "N")));
        }
        "--usepkg-exclude" => {
            let value = value_of(a);
            a.opts
                .usepkg_exclude
                .extend(value.split_whitespace().map(String::from));
        }
        "--usepkg-include" => {
            let value = value_of(a);
            a.opts
                .usepkg_include
                .extend(value.split_whitespace().map(String::from));
        }
        "--getbinpkg-exclude" => {
            let value = value_of(a);
            a.opts
                .getbinpkg_exclude
                .extend(value.split_whitespace().map(String::from));
        }
        "--getbinpkg-include" => {
            let value = value_of(a);
            a.opts
                .getbinpkg_include
                .extend(value.split_whitespace().map(String::from));
        }
        "--buildpkg-exclude" => {
            let value = value_of(a);
            a.opts
                .buildpkg_exclude
                .extend(value.split_whitespace().map(String::from));
        }
        "--shell" => {
            a.opts.shell = match value_of(a) {
                "bash" => ebuild_phases::ShellBackend::Bash,
                "brush" => ebuild_phases::ShellBackend::Brush,
                other => {
                    parse_diag(&format!(
                        "emerge: --shell: {other:?} is not \"bash\" or \"brush\"\n"
                    ));
                    return Err(ExitCode::from(1));
                }
            };
        }
        "--solver" => {
            a.opts.solver = match portage_repo::SolverKind::parse(value_of(a)) {
                Some(kind) => kind,
                None => {
                    parse_diag(&format!(
                        "emerge: --solver: {:?} is not \"portage\" or \"pubgrub\"\n",
                        value_of(a)
                    ));
                    return Err(ExitCode::from(2));
                }
            };
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Each `-v`/`--verbose` raises the level by one; `--verbose=n` resets it.
fn apply_verbose_value(level: u32, value: Option<&str>) -> Option<u32> {
    match value {
        None | Some("y" | "True") => Some(level.saturating_add(1)),
        Some("n") => Some(0),
        Some(_) => None,
    }
}

/// The effective verbosity level: take the higher of the combined level
/// (`EMERGE_DEFAULT_OPTS` plus command line) and the command-line level rather
/// than their sum, unless `--verbose=n` on the command line reset the mixed
/// sequence.
// Portage: _emerge/main.py, verbose_level
pub(crate) fn verbose_level(combined: u32, cmdline: u32) -> u32 {
    if combined > cmdline {
        (combined - cmdline).max(cmdline)
    } else {
        combined
    }
}

/// The `--verbose` level counted from `args` alone, without reporting parse
/// diagnostics; used for the command-line half of [`verbose_level`].
pub(crate) fn command_line_verbose_level(args: &[String]) -> u32 {
    let Ok(tokens) = parse(args) else {
        return 0;
    };
    let mut level = 0;
    for token in tokens {
        if let Token::Opt { spec, value, .. } = token
            && spec.long == "--verbose"
            && let Some(next) = apply_verbose_value(level, value)
        {
            level = next;
        }
    }
    level
}

/// Verbosity and deselect flags.
fn apply_output_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--json" => a.opts.json = true,
        "--verbose" => match apply_verbose_value(a.opts.verbose, a.value) {
            Some(level) => a.opts.verbose = level,
            None => return Err(report_option(a.word)),
        },
        "--quiet" => match a.value {
            None | Some("y" | "True") => a.opts.quiet = true,
            Some("n") => a.opts.quiet = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--nospinner" => {}
        "--deselect" => match a.value {
            None | Some("y" | "True") => a.opts.deselect = true,
            Some("n") => {
                a.opts.deselect = false;
                a.opts.deselect_n = true;
            }
            Some(_) => return Err(report_option(a.word)),
        },
        _ => return Ok(false),
    }
    Ok(true)
}

/// Removal actions and with-bdeps flags.
fn apply_action_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--unmerge" => a.opts.unmerge = true,
        "--depclean" => a.opts.depclean = true,
        "--prune" => a.opts.prune = true,
        "--config" => a.opts.config_action = true,
        "--with-bdeps" => match value_of(a) {
            "y" => {
                a.opts.with_bdeps = true;
                a.opts.with_bdeps_given = true;
            }
            "n" => {
                a.opts.with_bdeps = false;
                a.opts.with_bdeps_given = true;
            }
            value => {
                return Err(parser_error(&format!(
                    "argument --with-bdeps: invalid choice: '{value}' (choose from 'y', 'n')"
                )));
            }
        },
        "--with-bdeps-auto" => match value_of(a) {
            "y" => a.opts.with_bdeps_auto = true,
            "n" => a.opts.with_bdeps_auto = false,
            value => {
                return Err(parser_error(&format!(
                    "argument --with-bdeps-auto: invalid choice: '{value}' (choose from 'y', 'n')"
                )));
            }
        },
        _ => return Ok(false),
    }
    Ok(true)
}

/// Optional-value boolean toggles.
fn apply_toggle_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--changed-deps" => match a.value {
            None | Some("y" | "True") => a.opts.changed_deps = true,
            Some("n") => a.opts.changed_deps = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--changed-deps-report" => match a.value {
            None | Some("y" | "True") => a.opts.changed_deps_report = true,
            Some("n") => a.opts.changed_deps_report = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--cycle-break" => {
            a.opts.cycle_break_given = true;
            match a.value {
                None | Some("y" | "True") => a.opts.cycle_break = true,
                Some("n") => a.opts.cycle_break = false,
                Some(value) => {
                    return Err(invalid_choice(a.spec.long, value, "'True', 'y', 'n'"));
                }
            }
        }
        "--verbose-conflicts" => match a.value {
            None | Some("y") => a.opts.verbose_conflicts = true,
            Some("n") => a.opts.verbose_conflicts = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--verbose-slot-rebuilds" => match a.value {
            None | Some("y") => a.opts.verbose_slot_rebuilds = true,
            Some("n") => a.opts.verbose_slot_rebuilds = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--ignore-built-slot-operator-deps" => match a.value {
            None | Some("y") => a.opts.ignore_built_slot_operator_deps = true,
            Some("n") => a.opts.ignore_built_slot_operator_deps = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--selective" => match a.value {
            None | Some("y" | "True") => a.opts.selective_flag = Some(true),
            Some("n") => a.opts.selective_flag = Some(false),
            Some(_) => return Err(report_option(a.word)),
        },
        _ => return Ok(false),
    }
    Ok(true)
}

/// Build-output flags.
fn apply_build_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--changed-slot" => match a.value {
            None | Some("y" | "True") => a.opts.changed_slot = true,
            Some("n") => a.opts.changed_slot = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--newrepo" => a.opts.newrepo = true,
        "--noconfmem" => a.opts.noconfmem = true,
        "--emptytree" => a.opts.emptytree = true,
        "--buildpkgonly" => a.opts.buildpkgonly = true,
        "--fetchonly" => a.opts.fetchonly = true,
        "--fetch-all-uri" => {
            a.opts.fetch_all_uri = true;
            a.opts.fetchonly = true;
        }
        "--buildpkg" => match a.value {
            None | Some("y") => a.opts.buildpkg_opt = Some(true),
            Some("n") => a.opts.buildpkg_opt = Some(false),
            Some(_) => return Err(report_option(a.word)),
        },
        "--quiet-fail" => match a.value {
            None | Some("y") => a.opts.quiet_fail = true,
            Some("n") => a.opts.quiet_fail = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--quiet-build" => match a.value {
            None | Some("y" | "True") => a.opts.quiet_build = Some(true),
            Some("n") => a.opts.quiet_build = Some(false),
            Some(_) => return Err(report_option(a.word)),
        },
        "--keep-going" => match a.value {
            None | Some("y" | "True") => a.opts.keep_going = Some(true),
            Some("n") => a.opts.keep_going = Some(false),
            Some(_) => return Err(report_option(a.word)),
        },
        "--debug" => a.opts.debug = true,
        "--resume" => a.opts.resume = true,
        _ => return Ok(false),
    }
    Ok(true)
}

/// Standalone query and removal actions.
fn apply_query_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--list-sets" => a.opts.list_sets = true,
        "--search" => a.opts.search_action = true,
        "--searchdesc" => {
            a.opts.search_action = true;
            a.opts.searchdesc = true;
        }
        "--fuzzy-search" => a.opts.fuzzy_search = !matches!(a.value, Some("n" | "N")),
        "--regex-search-auto" => {
            a.opts.regex_search_auto = !matches!(a.value, Some("n" | "N"));
        }
        "--search-similarity" => {
            let value = value_of(a);
            match value.parse::<f64>() {
                Ok(n) if (0.0..=100.0).contains(&n) => a.opts.search_similarity = n,
                Ok(_) => {
                    parse_diag(&format!(
                        "emerge: Invalid --search-similarity parameter (not between 0 and 100): '{value}'\n"
                    ));
                    return Err(ExitCode::from(2));
                }
                Err(_) => {
                    parse_diag(&format!(
                        "emerge: Invalid --search-similarity parameter (not a number): '{value}'\n"
                    ));
                    return Err(ExitCode::from(2));
                }
            }
        }
        "--check-news" => a.opts.check_news = true,
        "--regen" => a.opts.regen_action = true,
        "--metadata" => a.opts.metadata_action = true,
        "--sync" => a.opts.sync_action = true,
        "--clean" => a.opts.clean_action = true,
        "--rage-clean" => a.opts.rage_clean = true,
        "--info" => a.opts.info_action = true,
        "--version" => a.opts.version_action = true,
        "--status" => a.opts.status_action = true,
        "--skipfirst" | "--skip-first" => a.opts.skipfirst = true,
        _ => return Ok(false),
    }
    Ok(true)
}

/// Parallelism and test-dep flags.
fn apply_jobs_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--jobs" => {
            a.opts.jobs_given = true;
            a.opts.jobs = match a.value {
                None | Some("y" | "True") => usize::MAX,
                Some("n") => 1,
                Some(value) => match value.parse::<usize>() {
                    Ok(n) => jobs_count(n),
                    Err(_) if a.value_index.is_none() => {
                        return Err(parser_error(&format!(
                            "Invalid --jobs parameter: '{value}'\n"
                        )));
                    }
                    Err(_) => {
                        // The older parser kept the word as a positional.
                        a.opts.atom_args.push(value);
                        usize::MAX
                    }
                },
            };
        }
        "--load-average" => {
            if let Some(value) = a.value {
                match value.parse::<f64>() {
                    Ok(la) if la > 0.0 => a.opts.load_average = Some(la),
                    _ => {
                        return Err(parser_error(&format!(
                            "Invalid --load-average parameter: '{value}'\n"
                        )));
                    }
                }
            }
        }
        "--root-deps" => match a.value {
            None | Some("True" | "rdeps") => a.opts.root_deps = true,
            Some(_) => return Err(report_option(a.word)),
        },
        "--with-test-deps" => match a.value {
            None | Some("y" | "True") => a.opts.with_test_deps = true,
            Some("n") => a.opts.with_test_deps = false,
            Some(_) => return Err(report_option(a.word)),
        },
        _ => return Ok(false),
    }
    Ok(true)
}

/// Autounmask driver flags.
fn apply_autounmask_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--autounmask" => match a.value {
            None | Some("y") => a.opts.autounmask = Some(true),
            Some("n") => a.opts.autounmask = Some(false),
            Some(_) => return Err(report_option(a.word)),
        },
        "--autounmask-only" => {
            a.opts.autounmask_only = a.value.is_none() || matches!(a.value, Some("y" | "True"));
        }
        "--autounmask-continue" => {
            a.opts.autounmask_continue =
                Some(a.value.is_none() || matches!(a.value, Some("y" | "True")));
        }
        "--autounmask-backtrack" => match value_of(a) {
            "y" => a.opts.autounmask_backtrack = Some(true),
            "n" => a.opts.autounmask_backtrack = Some(false),
            value => {
                return Err(parser_error(&format!(
                    "argument --autounmask-backtrack: invalid choice: '{value}' (choose from 'y', 'n')"
                )));
            }
        },
        "--autounmask-keep-keywords" => match a.value {
            None | Some("y" | "True") => a.opts.autounmask_keep_keywords = Some(true),
            Some("n") => a.opts.autounmask_keep_keywords = Some(false),
            Some(value) => {
                parse_diag(&format!(
                    "emerge: option \"--autounmask-keep-keywords\": invalid choice: {value:?} (choose from \"True\", \"y\", \"n\")\n"
                ));
                return Err(ExitCode::from(2));
            }
        },
        _ => return Ok(false),
    }
    Ok(true)
}

/// Autounmask scope flags.
fn apply_autounmask_scope_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--autounmask-use" => match value_of(a) {
            "y" => a.opts.autounmask_use = Some(true),
            "n" => a.opts.autounmask_use = Some(false),
            value => {
                parse_diag(&format!(
                    "emerge: option \"--autounmask-use\": invalid choice: {value:?} (choose from \"y\", \"n\")\n"
                ));
                return Err(ExitCode::from(2));
            }
        },
        "--autounmask-license" => match value_of(a) {
            "y" => a.opts.autounmask_license = Some(true),
            "n" => a.opts.autounmask_license = Some(false),
            value => {
                parse_diag(&format!(
                    "emerge: option \"--autounmask-license\": invalid choice: {value:?} (choose from \"y\", \"n\")\n"
                ));
                return Err(ExitCode::from(2));
            }
        },
        "--autounmask-keep-masks" => match a.value {
            None | Some("y" | "True") => a.opts.autounmask_keep_masks = Some(true),
            Some("n") => a.opts.autounmask_keep_masks = Some(false),
            Some(value) => {
                parse_diag(&format!(
                    "emerge: option \"--autounmask-keep-masks\": invalid choice: {value:?} (choose from \"True\", \"y\", \"n\")\n"
                ));
                return Err(ExitCode::from(2));
            }
        },
        _ => return Ok(false),
    }
    Ok(true)
}

/// Binary-package flags.
fn apply_binpkg_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--usepkg" => {
            a.opts.usepkg_given = true;
            match a.value {
                None | Some("y") => a.opts.usepkg = true,
                Some("n") => a.opts.usepkg = false,
                Some(_) => return Err(report_option(a.word)),
            }
        }
        "--usepkgonly" => match a.value {
            None | Some("y") => a.opts.usepkgonly = true,
            Some("n") => a.opts.usepkgonly = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--getbinpkg" => {
            a.opts.getbinpkg_given = true;
            match a.value {
                None | Some("y") => a.opts.getbinpkg = true,
                Some("n") => a.opts.getbinpkg = false,
                Some(_) => return Err(report_option(a.word)),
            }
        }
        "--getbinpkgonly" => match a.value {
            None | Some("y") => a.opts.getbinpkgonly = true,
            Some("n") => a.opts.getbinpkgonly = false,
            Some(_) => return Err(report_option(a.word)),
        },
        "--binpkg-respect-use" => match a.value {
            None | Some("y") => a.opts.binpkg_respect_use = Some(true),
            Some("n") => a.opts.binpkg_respect_use = Some(false),
            Some(_) => return Err(report_option(a.word)),
        },
        "--rebuilt-binaries" => match a.value {
            None | Some("y") => a.opts.rebuilt_binaries = Some(true),
            Some("n") => a.opts.rebuilt_binaries = Some(false),
            Some(_) => return Err(report_option(a.word)),
        },
        _ => return Ok(false),
    }
    Ok(true)
}

/// The `--binpkg-respect-user-patches`, `--circular-deps-report` and
/// `--merge-wait-scope` rows Portage 3.0.83 added.
// Portage: _emerge/main.py, insert_optional_args / parse_opts
fn apply_new_option_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--binpkg-respect-user-patches" => match a.value {
            None | Some("True" | "y") => a.opts.binpkg_respect_user_patches = Some(true),
            Some("n") => a.opts.binpkg_respect_user_patches = Some(false),
            Some(value) => {
                return Err(invalid_choice(a.spec.long, value, "'True', 'y', 'n'"));
            }
        },
        "--circular-deps-report" => match a.value {
            None | Some("True" | "text") => {
                a.opts.circular_deps_report = Some(CircularDepsReport::Text);
            }
            Some("json") => a.opts.circular_deps_report = Some(CircularDepsReport::Json),
            Some(value) => {
                return Err(invalid_choice(a.spec.long, value, "'True', 'text', 'json'"));
            }
        },
        "--merge-wait-scope" => {
            let value = value_of(a);
            a.opts.merge_wait_scope = Some(MergeWaitScope::parse(value).ok_or_else(|| {
                invalid_choice(a.spec.long, value, "'deep', 'system', 'toolchain', 'none'")
            })?);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Quickpkg and timestamp flags.
fn apply_quickpkg_opts(a: &mut ApplyArgs<'_, '_>) -> Result<bool, ExitCode> {
    match a.spec.long {
        "--rebuilt-binaries-timestamp" => {
            let value = value_of(a);
            match value.parse::<u64>() {
                Ok(n) => a.opts.rebuilt_binaries_timestamp = Some(n),
                Err(_) => {
                    parse_diag(&format!(
                        "emerge: invalid --rebuilt-binaries-timestamp parameter: {value:?}\n"
                    ));
                    return Err(ExitCode::from(2));
                }
            }
        }
        "--quickpkg-direct" => match value_of(a) {
            "y" => a.opts.quickpkg_direct = Some(true),
            "n" => a.opts.quickpkg_direct = Some(false),
            value => {
                parse_diag(&format!(
                    "emerge: option \"--quickpkg-direct\": invalid choice: {value:?} (choose from \"y\", \"n\")\n"
                ));
                return Err(ExitCode::from(2));
            }
        },
        "--quickpkg-direct-root" => {
            a.opts.quickpkg_direct_root = Some(value_of(a).to_string());
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// Applies one token to `opts`, or reports it as unrecognized.
fn apply_token<'a>(
    opts: &mut EmergeOpts<'a>,
    args: &'a [String],
    token: &Token<'a>,
) -> Result<(), ExitCode> {
    match token {
        Token::Positional { text, .. } => {
            opts.atom_args.push(text);
            Ok(())
        }
        Token::Opt {
            spec,
            value,
            index,
            value_index,
        } => {
            let mut a = ApplyArgs {
                opts,
                spec,
                value: *value,
                value_index: *value_index,
                word: args[*index].as_str(),
            };
            if apply_prompt_opts(&mut a)?
                || apply_mode_opts(&mut a)?
                || apply_display_opts(&mut a)?
                || apply_depth_opts(&mut a)?
                || apply_atom_list_opts(&mut a)?
                || apply_rebuild_opts(&mut a)?
                || apply_graph_opts(&mut a)?
                || apply_output_opts(&mut a)?
                || apply_action_opts(&mut a)?
                || apply_toggle_opts(&mut a)?
                || apply_build_opts(&mut a)?
                || apply_query_opts(&mut a)?
                || apply_jobs_opts(&mut a)?
                || apply_autounmask_opts(&mut a)?
                || apply_autounmask_scope_opts(&mut a)?
                || apply_binpkg_opts(&mut a)?
                || apply_new_option_opts(&mut a)?
                || apply_quickpkg_opts(&mut a)?
            {
                return Ok(());
            }
            Err(report_option(a.word))
        }
    }
}

/// The argv position a tokenizer error points at.
fn parse_error_index(err: &ParseError) -> usize {
    match err {
        ParseError::Unknown { index, .. }
        | ParseError::MissingValue { index, .. }
        | ParseError::InvalidChoice { index, .. } => *index,
    }
}

/// The parser diagnostic for one [`ParseError`], worded as before.
fn report_parse_error(err: ParseError) -> ExitCode {
    match err {
        ParseError::Unknown { shown, .. } => report_option(&shown),
        ParseError::MissingValue { long, .. } => missing_value(long),
        ParseError::InvalidChoice { long, value, .. } => {
            let choices = match long {
                "--circular-deps-report" => "'True', 'text', 'json'",
                _ => "'True', 'y', 'n'",
            };
            invalid_choice(long, &value, choices)
        }
    }
}

/// The missing-value line for one option.
fn missing_value(long: &str) -> ExitCode {
    match long {
        "--exclude" => parser_error("argument --exclude/-X: expected one argument"),
        "--shell" => {
            parse_diag("emerge: option '--shell' requires a value (bash or brush)\n");
            ExitCode::from(2)
        }
        "--solver" => {
            parse_diag("emerge: option '--solver' requires a value (portage or pubgrub)\n");
            ExitCode::from(2)
        }
        "--search-similarity" => {
            parse_diag("emerge: option '--search-similarity' requires a value\n");
            ExitCode::from(2)
        }
        other => parser_error(&format!("argument {other}: expected one argument")),
    }
}

/// Parses `args` into [`EmergeOpts`]. `Err` carries the exit code of an
/// option error, already reported.
pub(crate) fn parse_emerge_args(args: &[String]) -> Result<EmergeOpts<'_>, ExitCode> {
    let mut opts = EmergeOpts::default();
    match parse(args) {
        Ok(tokens) => {
            for token in &tokens {
                apply_token(&mut opts, args, token)?;
            }
        }
        Err(err) => {
            // The tokenizer stops at its first bad word; apply the words
            // before it so an earlier apply-time error still wins, as before.
            let index = parse_error_index(&err);
            let prefix =
                parse(&args[..index]).expect("the words before a tokenizer error tokenize");
            for token in &prefix {
                apply_token(&mut opts, args, token)?;
            }
            return Err(report_parse_error(err));
        }
    }
    Ok(opts)
}
