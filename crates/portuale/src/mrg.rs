//! `mrg`: a portuale-only applet (there will never be a Portage counterpart)
//! offering Portage's `emerge` option surface -- every short and long option
//! keeps Portage's spelling -- over portuale's own emerge codepath. A clap
//! front end parses the options, translates the match into canonical
//! long-form argv (see `to_emerge_argv`), and hands it to `pretend::run`,
//! the exact function the `emerge` applet runs. Only the option *names* are
//! shared; semantics beyond the names may differ. Exit codes follow argparse
//! (0 for success/help, 2 for usage errors) via clap's own rendering.
// Portage: _emerge/main.py (options, shortmapping, longopt_aliases, argument_options, actions)

use clap::builder::PossibleValuesParser;
use clap::{Arg, ArgAction, ArgMatches, Command};
#[cfg(any(feature = "vdb-sqlite", feature = "vdb-redb"))]
use portage_vdb::InstalledDb;
use std::process::ExitCode;

/// How one emerge option is modelled. Drives the clap `Arg` build (in
/// `command()`) and the `to_emerge_argv` forward translation, so the two
/// can never drift apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Plain boolean: `ArgAction::SetTrue`. (The y/n optional-value family
    /// is modelled as flags too; see the notes.)
    Flag,
    /// Required value: `ArgAction::Set`.
    Value,
    /// Optional numeric value (`--deep`/`--jobs`/`--load-average`):
    /// `ArgAction::Set`, `num_args(0..=1)`, bare -> `missing`.
    OptionalValue,
    /// Repeatable: `ArgAction::Append`.
    Append,
}

struct Opt {
    /// clap arg id (the dest), also the `to_emerge_argv` lookup key.
    id: &'static str,
    /// Canonical long option, exactly as Portage spells it.
    long: &'static str,
    /// Secondary long name for the `longopt_aliases` pair
    /// (`--cols`/`--skip-first`); `None` for everything else.
    alias: Option<&'static str>,
    /// Short option, exactly as Portage's `shortmapping` /
    /// `argument_options` spells it; `None` when Portage has none.
    short: Option<char>,
    kind: Kind,
    /// Value choices for required-value options (empty = accept any string).
    choices: &'static [&'static str],
    /// Bare-flag default for `OptionalValue` options.
    missing: &'static str,
    /// One-line help shown by `mrg --help` (short, honest, portuale's own
    /// wording).
    help: &'static str,
}

/// Splits `OPTIONS` into "Actions" and everything else, for clap's help headings.
const ACTION_IDS: &[&str] = &[
    "clean",
    "check_world",
    "plan_world",
    "config",
    "depclean",
    "info",
    "list_sets",
    "regen",
    "search",
    "status",
    "sync",
    "unmerge",
    "version",
];

/// The `actions` frozenset + `options` list + y/n optional-value family
/// (the non-value options). Every entry keeps Portage's spelling.
const OPTIONS: &[Opt] = &[
    // --- The `actions` frozenset: a standalone action replaces the
    // ordinary resolve-and-show behavior. (`help` is clap's own.)
    Opt {
        id: "clean",
        long: "--clean",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "remove all objects from the package cache (dangerous)",
    },
    Opt {
        id: "config",
        long: "--config",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "run the pkg_config phase for a package",
    },
    Opt {
        id: "depclean",
        long: "--depclean",
        alias: None,
        short: Some('c'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "remove unused packages from the system",
    },
    Opt {
        id: "info",
        long: "--info",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "show system information for the package manager",
    },
    // Portuale-only (Portage has no `--check-world`): `@world` and its
    // dependencies must be satisfiable by visible ebuilds. Handled in `run`
    // by `check_world`, never forwarded to the emerge codepath.
    Opt {
        id: "check_world",
        long: "--check-world",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "list the @world slots no visible ebuild satisfies (exit 1 if any)",
    },
    // Portuale-only: with `--check-world`, one JSON finding per line; with
    // `--plan-world`, the plan in the `emerge --json` shape; with the
    // preflight-only remote run, the preflight object.
    Opt {
        id: "json",
        long: "--json",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "with --check-world: one JSON object per finding, then a summary; with --plan-world: the plan as an emerge --json document; with the preflight-only remote run (no atoms, no --remote-binpkg, no --pretend): the preflight report as one JSON object; refused anywhere else",
    },
    // Portuale-only: what `-uDNp @world` would install, from `portage-world`
    // (see `plan_world`); `--sort` orders its rows.
    Opt {
        id: "plan_world",
        long: "--plan-world",
        alias: None,
        short: None,
        kind: Kind::OptionalValue,
        choices: &[],
        missing: "update",
        help: "list what @world would install, without the resolver: =update (default) or =emptytree",
    },
    Opt {
        id: "sort",
        long: "--sort",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["alpha", "depend", "resolver"],
        missing: "",
        help: "with --plan-world: order of the rows (default alpha)",
    },
    Opt {
        id: "list_sets",
        long: "--list-sets",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "show all sets",
    },
    Opt {
        id: "regen",
        long: "--regen",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "regenerate metadata cache, no questions asked",
    },
    Opt {
        id: "search",
        long: "--search",
        alias: None,
        short: Some('s'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "search for a package by name",
    },
    Opt {
        id: "status",
        long: "--status",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "show running emerge jobs (ignored with another action)",
    },
    Opt {
        id: "sync",
        long: "--sync",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "sync the repos",
    },
    Opt {
        id: "unmerge",
        long: "--unmerge",
        alias: None,
        short: Some('C'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "remove packages from the system",
    },
    Opt {
        id: "version",
        long: "--version",
        alias: None,
        short: Some('V'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "show the version of the package manager",
    },
    // --- The `options` list (plain boolean store_true options), with
    // `shortmapping` shorts where Portage defines one.
    Opt {
        id: "buildpkgonly",
        long: "--buildpkgonly",
        alias: None,
        short: Some('B'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "build binary packages only (never merge)",
    },
    Opt {
        id: "columns",
        long: "--columns",
        alias: Some("cols"),
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "display output in columns",
    },
    Opt {
        id: "debug",
        long: "--debug",
        alias: None,
        short: Some('d'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "enable debug output",
    },
    Opt {
        id: "emptytree",
        long: "--emptytree",
        alias: None,
        short: Some('e'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "reinstall every atom in the resolved set, deep",
    },
    Opt {
        id: "fetchonly",
        long: "--fetchonly",
        alias: None,
        short: Some('f'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "only fetch the distribution files",
    },
    Opt {
        id: "noconfmem",
        long: "--noconfmem",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "no CONFIG_PROTECT support",
    },
    Opt {
        id: "newrepo",
        long: "--newrepo",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "reinstall packages whose repository has changed",
    },
    Opt {
        id: "newuse",
        long: "--newuse",
        alias: None,
        short: Some('N'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "reinstall packages whose USE have changed",
    },
    Opt {
        id: "nodeps",
        long: "--nodeps",
        alias: None,
        short: Some('O'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "skip dependency resolution entirely",
    },
    Opt {
        id: "noreplace",
        long: "--noreplace",
        alias: None,
        short: Some('n'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "do not reinstall already-installed packages",
    },
    Opt {
        id: "nospinner",
        long: "--nospinner",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "suppress the spinner",
    },
    Opt {
        id: "oneshot",
        long: "--oneshot",
        alias: None,
        short: Some('1'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "do not add the packages to the world file",
    },
    Opt {
        id: "onlydeps",
        long: "--onlydeps",
        alias: None,
        short: Some('o'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "only merge the dependencies, not the packages",
    },
    Opt {
        id: "pretend",
        long: "--pretend",
        alias: None,
        short: Some('p'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "only show what would be done (dry run)",
    },
    Opt {
        id: "resume",
        long: "--resume",
        alias: None,
        short: Some('r'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "resume the last merge operation",
    },
    Opt {
        id: "searchdesc",
        long: "--searchdesc",
        alias: None,
        short: Some('S'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "search the description too",
    },
    Opt {
        id: "skipfirst",
        long: "--skipfirst",
        alias: Some("skip-first"),
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "skip the first package on a --resume run",
    },
    Opt {
        id: "tree",
        long: "--tree",
        alias: None,
        short: Some('t'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "display the dependency tree",
    },
    Opt {
        id: "update",
        long: "--update",
        alias: None,
        short: Some('u'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "update packages to the best available version",
    },
    // --- The y/n/True optional-value family (`default_arg_opts`),
    // modelled as plain flags (see the notes for why). Short aliases are
    // Portage's own.
    Opt {
        id: "ask",
        long: "--ask",
        alias: None,
        short: Some('a'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "prompt before performing any actions",
    },
    Opt {
        id: "read_news",
        long: "--read-news",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "with --ask: offer to read unread news via eselect",
    },
    Opt {
        id: "buildpkg",
        long: "--buildpkg",
        alias: None,
        short: Some('b'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "build binary packages",
    },
    Opt {
        id: "deselect",
        long: "--deselect",
        alias: None,
        short: Some('W'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "remove atoms/sets from the world file",
    },
    Opt {
        id: "fail_clean",
        long: "--fail-clean",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "clean temp files after build failure",
    },
    Opt {
        id: "fuzzy_search",
        long: "--fuzzy-search",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "enable fuzzy search",
    },
    Opt {
        id: "getbinpkg",
        long: "--getbinpkg",
        alias: None,
        short: Some('g'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "fetch binary packages",
    },
    Opt {
        id: "getbinpkgonly",
        long: "--getbinpkgonly",
        alias: None,
        short: Some('G'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "fetch binary packages only",
    },
    Opt {
        id: "ignore_world",
        long: "--ignore-world",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "ignore the @world set and its dependencies",
    },
    Opt {
        id: "keep_going",
        long: "--keep-going",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "continue as much as possible after an error",
    },
    Opt {
        id: "quiet",
        long: "--quiet",
        alias: None,
        short: Some('q'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "reduced or condensed output",
    },
    Opt {
        id: "quiet_build",
        long: "--quiet-build",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "redirect build output to logs",
    },
    Opt {
        id: "quiet_fail",
        long: "--quiet-fail",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "suppress display of the build log on stdout",
    },
    Opt {
        id: "select",
        long: "--select",
        alias: None,
        short: Some('w'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "add specified packages to the world set",
    },
    Opt {
        id: "use_ebuild_visibility",
        long: "--use-ebuild-visibility",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "use ebuild metadata for visibility checks on binpkgs",
    },
    Opt {
        id: "usepkg",
        long: "--usepkg",
        alias: None,
        short: Some('k'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "use binary packages",
    },
    Opt {
        id: "usepkgonly",
        long: "--usepkgonly",
        alias: None,
        short: Some('K'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "use only binary packages",
    },
    Opt {
        id: "usepkg_exclude_live",
        long: "--usepkg-exclude-live",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "do not use binary packages for live ebuilds",
    },
    Opt {
        id: "verbose",
        long: "--verbose",
        alias: None,
        short: Some('v'),
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "verbose output",
    },
    Opt {
        id: "with_test_deps",
        long: "--with-test-deps",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "pull in test deps for matched packages",
    },
    // --- Required-value options. `choices` non-empty = the closed choice
    // set; empty = accept any store value like the `action: "store"` case.
    Opt {
        id: "color",
        long: "--color",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["y", "n"],
        missing: "",
        help: "enable or disable color output",
    },
    Opt {
        id: "misspell_suggestions",
        long: "--misspell-suggestions",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["y", "n"],
        missing: "",
        help: "enable package name misspell suggestions",
    },
    Opt {
        id: "with_bdeps",
        long: "--with-bdeps",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["y", "n"],
        missing: "",
        help: "include unnecessary build-time dependencies",
    },
    Opt {
        id: "with_bdeps_auto",
        long: "--with-bdeps-auto",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["y", "n"],
        missing: "",
        help: "automatically enable --with-bdeps (unless --usepkg)",
    },
    Opt {
        id: "search_index",
        long: "--search-index",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["y", "n"],
        missing: "",
        help: "enable or disable indexed search",
    },
    Opt {
        id: "backtrack",
        long: "--backtrack",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "how many times to backtrack if dep calculation fails",
    },
    // Portuale-only (Portage has no `--solver`): which dependency
    // solver resolves the graph. Forwarded `--solver=<value>` to the
    // emerge codepath, which parses and validates it.
    Opt {
        id: "solver",
        long: "--solver",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["portage", "pubgrub"],
        missing: "",
        help: "which dependency solver resolves the graph (default portage)",
    },
    Opt {
        id: "config_root",
        long: "--config-root",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "specify the portage configuration location",
    },
    Opt {
        id: "prefix",
        long: "--prefix",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "specify the installation prefix",
    },
    Opt {
        id: "quickpkg_direct_root",
        long: "--quickpkg-direct-root",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "root to use as the quickpkg-direct source",
    },
    Opt {
        id: "root",
        long: "--root",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "specify the target root filesystem",
    },
    Opt {
        id: "search_similarity",
        long: "--search-similarity",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "minimum similarity % for fuzzy search",
    },
    Opt {
        id: "sysroot",
        long: "--sysroot",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "location for build deps during cross compilation",
    },
    // --- The optional-value numeric options. Bare form inserts Portage's
    // own literal default "True"; `join_optional_values` + `require_equals`
    // keep the conditional "consume only valid values" semantics.
    Opt {
        id: "deep",
        long: "--deep",
        alias: None,
        short: Some('D'),
        kind: Kind::OptionalValue,
        choices: &[],
        missing: "True",
        help: "how deep to recurse into dependencies",
    },
    Opt {
        id: "jobs",
        long: "--jobs",
        alias: None,
        short: Some('j'),
        kind: Kind::OptionalValue,
        choices: &[],
        missing: "True",
        help: "number of packages to build simultaneously",
    },
    Opt {
        id: "load_average",
        long: "--load-average",
        alias: None,
        short: Some('l'),
        kind: Kind::OptionalValue,
        choices: &[],
        missing: "True",
        help: "no new builds when the load average is at least this",
    },
    // --- `action: "append"` options (repeatable).
    Opt {
        id: "buildpkg_exclude",
        long: "--buildpkg-exclude",
        alias: None,
        short: None,
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "space-separated atoms to never build as binpkgs",
    },
    Opt {
        id: "exclude",
        long: "--exclude",
        alias: None,
        short: Some('X'),
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "space-separated atoms to exclude entirely",
    },
    Opt {
        id: "getbinpkg_exclude",
        long: "--getbinpkg-exclude",
        alias: None,
        short: None,
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "atoms to not fetch from remote binary repos",
    },
    Opt {
        id: "getbinpkg_include",
        long: "--getbinpkg-include",
        alias: None,
        short: None,
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "atoms to fetch from remote binary repos",
    },
    Opt {
        id: "reinstall_atoms",
        long: "--reinstall-atoms",
        alias: None,
        short: None,
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "atoms to treat as if they were not installed",
    },
    Opt {
        id: "usepkg_include",
        long: "--usepkg-include",
        alias: None,
        short: None,
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "atoms to use from binary packages",
    },
    Opt {
        id: "useoldpkg_atoms",
        long: "--useoldpkg-atoms",
        alias: None,
        short: None,
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "atoms to prefer old binpkgs over newer ebuilds",
    },
    Opt {
        id: "rebuild_exclude",
        long: "--rebuild-exclude",
        alias: None,
        short: None,
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "atoms to never rebuild via the --rebuild flag",
    },
    Opt {
        id: "rebuild_ignore",
        long: "--rebuild-ignore",
        alias: None,
        short: None,
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "atoms whose dependents are never rebuilt via --rebuild",
    },
    Opt {
        id: "usepkg_exclude",
        long: "--usepkg-exclude",
        alias: None,
        short: None,
        kind: Kind::Append,
        choices: &[],
        missing: "",
        help: "atoms to ignore matching binary packages for",
    },
    // --- Portuale-only remote options (see docs/remote-merge.md). Never
    // forwarded to the emerge codepath: `--remote-hostname` selects the
    // remote executor instead of `to_emerge_argv` + `pretend::run`, and
    // any other `--remote-*` without it is a usage error.
    Opt {
        id: "remote_hostname",
        long: "--remote-hostname",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "remote client hostname for binary-package install (selects remote execution)",
    },
    Opt {
        id: "remote_user",
        long: "--remote-user",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "SSH login user on the client (must own the target ROOT)",
    },
    Opt {
        id: "remote_port",
        long: "--remote-port",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "SSH port on the client (default 22)",
    },
    Opt {
        id: "remote_key_file",
        long: "--remote-key-file",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "private key file for client authentication (ssh-agent recommended)",
    },
    Opt {
        id: "remote_timeout",
        long: "--remote-timeout",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "seconds to wait when establishing the SSH connection (default 10)",
    },
    Opt {
        id: "remote_ssh_args",
        long: "--remote-ssh-args",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "extra arguments passed to every ssh invocation",
    },
    Opt {
        id: "remote_strict_host_key_checking",
        long: "--remote-strict-host-key-checking",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["accept-new", "yes", "no"],
        missing: "",
        help: "host-key policy: trust-on-first-use (default), strict, or off",
    },
    Opt {
        id: "remote_max_clock_skew",
        long: "--remote-max-clock-skew",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "abort if client/server clocks differ by more seconds (default 900, 0 disables)",
    },
    Opt {
        id: "remote_root",
        long: "--remote-root",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "target ROOT on the client (default /)",
    },
    Opt {
        id: "remote_workdir",
        long: "--remote-workdir",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "per-unit work area on the client (default /var/tmp/portage-remote)",
    },
    Opt {
        id: "remote_transport",
        long: "--remote-transport",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["ssh", "local"],
        missing: "",
        help: "how driver scripts and files reach the client (default ssh)",
    },
    Opt {
        id: "remote_binpkg",
        long: "--remote-binpkg",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "bundle, stream and unpack one explicit binpkg file (bypasses resolution)",
    },
    Opt {
        id: "remote_config_protect",
        long: "--remote-config-protect",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "space-separated CONFIG_PROTECT list for the client merge (default /etc)",
    },
    Opt {
        id: "remote_config_protect_mask",
        long: "--remote-config-protect-mask",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "space-separated CONFIG_PROTECT_MASK list for the client merge (default /etc/env.d)",
    },
    Opt {
        id: "remote_etc_portage",
        long: "--remote-etc-portage",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "where /etc/portage resolves from: server:<path> or client:<path> (default client:/etc/portage)",
    },
    Opt {
        id: "remote_vdb",
        long: "--remote-vdb",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "where the client installed-db lives: server:<path> (stateless: no old hooks, fail-closed collisions) or client:<path> (default client:<root>/var/db/pkg)",
    },
    Opt {
        id: "remote_edb",
        long: "--remote-edb",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "where the server keeps the binhost index cache: server:<path> (default the server's <ROOT>/var/cache/edb); the client has no binhosts",
    },
    Opt {
        id: "remote_ledger_dir",
        long: "--remote-ledger-dir",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "server ledger directory override (default <placed-PKGDIR>/remote-ledger)",
    },
    Opt {
        id: "remote_require_ledger_match",
        long: "--remote-require-ledger-match",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "enforce that the client's ledger provenance matches the server's record for this hostname (abort on mismatch, before anything merges)",
    },
    Opt {
        id: "remote_portuale_binary",
        long: "--remote-portuale-binary",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "portuale binary to install and verify on the client (default: this binary); preflight compares its SHA-256 and ELF machine with the client's, and the install streams this file",
    },
    Opt {
        id: "remote_portuale_dir",
        long: "--remote-portuale-dir",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "absolute client directory holding the portuale binary (default: first writable of /opt/bin, /usr/local/bin); a non-root login needs this pointing at a directory it can write",
    },
    Opt {
        id: "remote_list_installed",
        long: "--remote-list-installed",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "print the client installed packages as one JSON array (refused with atoms, --remote-binpkg or actions)",
    },
    Opt {
        id: "remote_list_ledger",
        long: "--remote-list-ledger",
        alias: None,
        short: None,
        kind: Kind::Flag,
        choices: &[],
        missing: "",
        help: "print the client's ledger as one JSON array (alone: no atoms, actions, --pretend or other run options)",
    },
    // mrg-only: which installed-package database backend the run reads.
    // Never reaches `to_emerge_argv` (ids start with `vdb_`) and is not an
    // `emerge` option.
    Opt {
        id: "vdb_backend",
        long: "--vdb-backend",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &["files", "sqlite", "redb"],
        missing: "",
        help: "installed-package database backend: files (default, the classic VDB tree), sqlite or redb; also PORTUALE_VDB_BACKEND (environment, then make.conf)",
    },
    // mrg-only: behaviour that is not a plain option yet (`future_options.rs`).
    // Consumed by the action that uses it; never reaches `emerge`.
    Opt {
        id: "future_options",
        long: "--future-options",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "switch on behaviour that is not a plain option yet: name,other=value (see docs/future-options.md); also PORTUALE_FUTURE_OPTIONS (environment, then make.conf)",
    },
    Opt {
        id: "vdb_path",
        long: "--vdb-path",
        alias: None,
        short: None,
        kind: Kind::Value,
        choices: &[],
        missing: "",
        help: "database file for sqlite/redb (default <ROOT>/var/lib/portage/vdb.sqlite or vdb.redb); also PORTUALE_VDB_PATH; ignored with files",
    },
];

/// Builds the clap `Arg` for one `Opt` entry, keeping Portage's short/long
/// spellings.
fn build_arg(opt: &Opt) -> Arg {
    let mut arg = Arg::new(opt.id)
        .long(opt.long.trim_start_matches("--"))
        .help(opt.help);
    if let Some(alias) = opt.alias {
        arg = arg.alias(alias.trim_start_matches("--"));
    }
    if let Some(short) = opt.short {
        arg = arg.short(short);
    }
    match opt.kind {
        Kind::Flag => arg.action(ArgAction::SetTrue),
        Kind::Value => {
            if opt.choices.is_empty() {
                arg.action(ArgAction::Set)
            } else {
                arg.action(ArgAction::Set)
                    .value_parser(PossibleValuesParser::new(opt.choices))
            }
        }
        Kind::OptionalValue => arg
            .action(ArgAction::Set)
            .num_args(0..=1)
            .require_equals(true)
            .default_missing_value(opt.missing),
        Kind::Append => arg.action(ArgAction::Append),
    }
}

/// The clap `Command` for the whole `mrg` surface: every emerge option
/// (grouped into clap's "Actions"/"Options" help sections) plus the target
/// package atoms as positionals.
pub fn command() -> Command {
    let mut cmd = Command::new("mrg")
        .about("a modern command-line front end for the Portuale package manager")
        .after_help(crate::future_options::describe());
    cmd = cmd.arg(
        Arg::new("package")
            .action(ArgAction::Append)
            .value_name("ATOM"),
    );
    for opt in OPTIONS {
        let heading = if ACTION_IDS.contains(&opt.id) {
            "Actions"
        } else {
            "Options"
        };
        cmd = cmd.arg(build_arg(opt).help_heading(heading));
    }
    cmd
}

/// The action flag set on this invocation, if any (the `actions` frozenset
/// members that select something other than a merge). Remote execution only
/// runs installs, `--unmerge` and `--depclean`: any other action with `--remote-hostname`
/// is a usage error (checked in `remote/`).
pub(crate) fn action_selected(matches: &ArgMatches) -> Option<&'static str> {
    ACTION_IDS
        .iter()
        .find(|id| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine))
        .copied()
}

/// Every action flag set on this invocation, and `--deselect`.
pub(crate) fn actions_selected(matches: &ArgMatches) -> impl Iterator<Item = &'static str> {
    ACTION_IDS
        .iter()
        .chain(&["deselect"])
        .filter(|id| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine))
        .copied()
}

/// Whether the emerge codepath (`pretend::run`, the parse loop in
/// `pretend.rs`) has a branch for `long`. Options it handles are forwarded
/// with their value (`--long=<value>`); the rest go BARE so `pretend::run`
/// names them honestly instead of rejecting a `--long=value` form it never
/// saw. The list is keyed to the parse-loop sections in `pretend.rs` and the
/// `lib/_emerge/main.py` option table that `portage_emerge_args::OPTIONS` records.
fn emerge_handles(long: &str) -> bool {
    matches!(
        long,
        // actions -- pretend.rs:7267-7820
        "--clean"
            | "--config"
            | "--depclean"
            | "--info"
            | "--list-sets"
            | "--regen"
            | "--search"
            | "--sync"
            | "--unmerge"
            // flags -- pretend.rs:7240-7920
            | "--buildpkgonly"
            | "--columns"
            | "--debug"
            | "--emptytree"
            | "--newrepo"
            | "--newuse"
            | "--nodeps"
            | "--noreplace"
            | "--oneshot"
            | "--onlydeps"
            | "--pretend"
            | "--resume"
            | "--searchdesc"
            | "--skipfirst"
            | "--tree"
            | "--update"
            | "--ask"
            | "--buildpkg"
            | "--deselect"
            | "--fuzzy-search"
            | "--getbinpkg"
            | "--getbinpkgonly"
            | "--keep-going"
            | "--quiet"
            | "--quiet-build"
            | "--read-news"
            | "--use-ebuild-visibility"
            | "--usepkg"
            | "--usepkgonly"
            | "--verbose"
            | "--with-test-deps"
            // value options -- pretend.rs:6835-7888
            | "--color"
            | "--misspell-suggestions"
            | "--with-bdeps"
            | "--with-bdeps-auto"
            | "--backtrack"
            | "--solver"
            | "--quickpkg-direct-root"
            | "--search-similarity"
            // optional-value numerics -- pretend.rs:6886-7875
            | "--deep"
            | "--jobs"
            | "--load-average"
            // append options -- pretend.rs:7170-7218, 7660-7690
            | "--buildpkg-exclude"
            | "--exclude"
            | "--getbinpkg-exclude"
            | "--getbinpkg-include"
            | "--rebuild-exclude"
            | "--rebuild-ignore"
            | "--reinstall-atoms"
            | "--usepkg-exclude"
            | "--usepkg-include"
            | "--useoldpkg-atoms"
    )
}

/// Translates a clap match into the canonical long-form argv the emerge
/// codepath (`pretend::run`) parses. Options are emitted in OPTIONS-table
/// definition order (the codepath is order-independent; a canonical order
/// keeps the result deterministic), then the target atoms last. Every
/// emitted token either starts with `--` or is an atom, so the codepath's
/// `-x y` optional-value peek can never consume an unrelated token.
fn to_emerge_argv(matches: &ArgMatches) -> Vec<String> {
    let mut argv = Vec::new();
    for opt in OPTIONS {
        // Remote options never reach the emerge codepath: remote mode
        // runs its own front half and executor.
        if opt.id.starts_with("remote_") {
            continue;
        }
        // `--vdb-backend` / `--vdb-path` are mrg-only: `setup_vdb`
        // consumes them before `pretend::run`, which never sees them.
        if opt.id.starts_with("vdb_") || opt.id == "future_options" {
            continue;
        }
        let long = opt.long;
        match opt.kind {
            Kind::Flag => {
                if matches.get_flag(opt.id) {
                    argv.push(long.to_string());
                }
            }
            Kind::Value => {
                if let Some(v) = matches.get_one::<String>(opt.id) {
                    if emerge_handles(long) {
                        argv.push(format!("{long}={v}"));
                    } else {
                        argv.push(long.to_string());
                    }
                }
            }
            Kind::OptionalValue => {
                if let Some(v) = matches.get_one::<String>(opt.id) {
                    if emerge_handles(long)
                        && (v == "True" || (long == "--jobs" && matches!(v.as_str(), "y" | "n")))
                    {
                        // The bare/inserted-literal and `-j y|n` unlimited
                        // forms forward BARE (the codepath's strict `=`
                        // validation would reject them, and bare `--jobs`
                        // is what `-j y` means on the Portage side).
                        argv.push(long.to_string());
                    } else if emerge_handles(long) {
                        argv.push(format!("{long}={v}"));
                    } else {
                        // Not implemented by the codepath (unreachable for
                        // the three current optionals, but keep the rule
                        // uniform): report the option under its own name.
                        argv.push(long.to_string());
                    }
                }
            }
            Kind::Append => {
                let vals: Vec<&String> = matches
                    .get_many::<String>(opt.id)
                    .map(|iter| iter.collect())
                    .unwrap_or_default();
                if vals.is_empty() {
                    continue;
                }
                if emerge_handles(long) {
                    argv.extend(vals.iter().map(|v| format!("{long}={v}")));
                } else {
                    argv.push(long.to_string());
                }
            }
        }
    }
    if let Some(atoms) = matches.get_many::<String>("package") {
        argv.extend(atoms.map(String::clone));
    }
    argv
}

/// Portage's `valid_integers` (`int(s) >= 0`).
fn valid_integer(s: &str) -> bool {
    let Ok(v) = s.parse::<i128>() else {
        return false;
    };
    v >= 0
}

/// The `--jobs` variant: Portage's `valid_integers_or_y_or_n`.
fn valid_integer_or_y_or_n(s: &str) -> bool {
    valid_integer(s) || s == "y" || s == "n"
}

/// Portage's `valid_floats` (`float(s) >= 0`). A non-finite result still
/// compares against 0 like Python's `float(s) >= 0` does.
fn valid_float(s: &str) -> bool {
    let Ok(v) = s.parse::<f64>() else {
        return false;
    };
    v >= 0.0
}

/// Portage's `insert_optional_args`, trimmed to what this parser needs:
/// `--deep`/`-D`, `--jobs`/`-j`, `--load-average`/`-l` consume the *separate*
/// following token as their value only when it passes Portage's own
/// validator, and never otherwise. Since the clap arg is
/// `require_equals(true)`, that join happens here: a bare `-D cat/pkg` stays
/// `-D` (bare, `"True"`) with `cat/pkg` as an atom, and `-j 4` becomes
/// `--jobs=4`. Attached short forms (`-j4`, `-D2`, `-l2.5`) are joined to
/// their explicit long form too. Every other token passes through untouched.
fn join_optional_values(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut iter = args.iter();
    'outer: while let Some(arg) = iter.next() {
        // Attached short forms (`-j4`, `-D2`, `-l2.5`): Portage expands
        // these itself, and clap's require_equals rejects the attached
        // spelling, so join them into the explicit long form here when the
        // suffix is a valid value.
        for (short, long, validator) in [
            ("-D", "--deep", valid_integer as fn(&str) -> bool),
            ("-j", "--jobs", valid_integer_or_y_or_n as fn(&str) -> bool),
            ("-l", "--load-average", valid_float as fn(&str) -> bool),
        ] {
            if let Some(suffix) = arg.strip_prefix(short).filter(|s| !s.is_empty()) {
                if validator(suffix) {
                    out.push(format!("{long}={suffix}"));
                } else {
                    out.push(arg.clone());
                }
                continue 'outer;
            }
        }
        let (joinable, validator) = match arg.as_str() {
            "--deep" | "-D" => (Some("--deep"), valid_integer as fn(&str) -> bool),
            "--jobs" | "-j" => (Some("--jobs"), valid_integer_or_y_or_n as fn(&str) -> bool),
            "--load-average" | "-l" => (Some("--load-average"), valid_float as fn(&str) -> bool),
            _ => (None, valid_integer as fn(&str) -> bool),
        };
        if let Some(long) = joinable {
            match iter.clone().next() {
                Some(next) if validator(next) => {
                    let next = next.to_owned();
                    iter.next();
                    out.push(format!("{long}={next}"));
                }
                _ => out.push(arg.clone()),
            }
        } else {
            out.push(arg.clone());
        }
    }
    out
}

/// True for the preflight-only remote run: a hostname, no target atoms,
/// no `--remote-binpkg`, no `--pretend`. Only this shape honors `--json`
/// outside `--check-world`/`--plan-world`, printing the preflight object.
fn preflight_only_remote(matches: &ArgMatches) -> bool {
    matches.get_one::<String>("remote_hostname").is_some()
        && matches.get_many::<String>("package").is_none()
        && matches.get_one::<String>("remote_binpkg").is_none()
        && !matches.get_flag("pretend")
}

/// `mrg`'s entry point, dispatched from main.rs's multicall `run`. Parses
/// `args` (already stripped of the applet name) with the clap command, then
/// either runs the remote preflight/executor (`--remote-hostname` present)
/// or translates the match into canonical long-form argv and hands it to the
/// emerge codepath -- `pretend::run`, the exact function the `emerge` applet
/// runs, so resolution output and exit codes are literally emerge's. clap
/// keeps its own parser, help, and exit behaviour (help -> 0, usage
/// error -> 2); everything else is the emerge codepath's.
pub fn run(args: &[String]) -> ExitCode {
    let bin = "mrg";
    let joined = join_optional_values(args);
    let argv = std::iter::once(bin).chain(joined.iter().map(String::as_str));
    match command().try_get_matches_from(argv) {
        Ok(matches) if matches.get_flag("check_world") => crate::check_world::run(&matches),
        Ok(matches)
            if matches.contains_id("plan_world")
                && matches.get_one::<String>("plan_world").is_some() =>
        {
            crate::plan_world::run(&matches)
        }
        Ok(matches)
            if matches.get_flag("json")
                && !matches.get_flag("status")
                && !preflight_only_remote(&matches) =>
        {
            eprintln!("mrg: --json needs --check-world or --plan-world");
            ExitCode::from(2)
        }
        Ok(matches)
            if matches.contains_id("sort") && matches.get_one::<String>("sort").is_some() =>
        {
            eprintln!("mrg: --sort needs --plan-world");
            ExitCode::from(2)
        }
        Ok(matches) => match crate::remote::check_remote(&matches) {
            Ok(remote) => {
                // A remote run whose VDB is `client:` (the default) keeps
                // the files layout on the client; the backend options do not
                // apply to it.
                let client_vdb = matches!(&remote, Some(ctx)
                    if !matches.get_flag("pretend")
                        && matches!(ctx.vdb, crate::remote::ConfigPlacement::Client(_)));
                // Held for the whole run: the redb parent pipe stops and its
                // socket is removed when this drops.
                // A `server:` VDB is read as a files tree.
                let server_vdb = matches!(&remote, Some(ctx)
                    if matches!(ctx.vdb, crate::remote::ConfigPlacement::Server(_)));
                let vdb_ipc = match refuse_server_vdb_database(&matches, server_vdb)
                    .and_then(|()| setup_vdb(&matches, client_vdb))
                {
                    Ok(server) => server,
                    Err((message, code)) => {
                        eprintln!("{message}");
                        return ExitCode::from(code);
                    }
                };
                let code = match remote {
                    Some(ctx) if matches.get_flag("unmerge") || matches.get_flag("depclean") => {
                        crate::remote::run_remote_removal(&matches, ctx)
                    }
                    // `--pretend` takes the remote front half (preflight,
                    // client config) and prints the plan; nothing ships.
                    // The ledger listing refuses `--pretend` itself.
                    Some(ctx)
                        if matches.get_flag("pretend")
                            && !matches.get_flag("remote_list_ledger")
                            && !matches.get_flag("remote_list_installed") =>
                    {
                        let argv = to_emerge_argv(&matches);
                        crate::remote::run_remote_resolve(&matches, ctx, argv)
                    }
                    Some(ctx) => {
                        let argv = to_emerge_argv(&matches);
                        crate::remote::run_remote_cli(&matches, ctx, argv)
                    }
                    None => crate::pretend::run(&to_emerge_argv(&matches)),
                };
                drop(vdb_ipc);
                // Drop the registered backends: redb records a clean close
                // only when its last handle drops, and the registry is a
                // static that never would. Without this, the next
                // read-only open (`--pretend`, `portuale vdb status`, a
                // `portageq` outside mrg) refuses the file as "not closed
                // cleanly" until a read-write open repairs it.
                portage_vdb::reset();
                code
            }
            Err(message) => {
                eprintln!("{message}");
                ExitCode::from(2)
            }
        },
        Err(err) => {
            let code = err.exit_code() as u8;
            let _ = err.print();
            ExitCode::from(code)
        }
    }
}

// ---------------------------------------------------------------------
// VDB backend selection
// ---------------------------------------------------------------------

use portage_vdb::BackendKind;
use std::path::{Path, PathBuf};

/// Environment / make.conf variable naming the backend.
const VDB_BACKEND_VAR: &str = "PORTUALE_VDB_BACKEND";
/// Environment / make.conf variable naming the database file.
const VDB_PATH_VAR: &str = "PORTUALE_VDB_PATH";
/// Exported (not read) by `mrg`: the ROOT the exported database belongs
/// to, so the native `portageq` opens it only for that root.
const VDB_ROOT_VAR: &str = "PORTUALE_VDB_ROOT";

/// What `resolve_vdb_selection` decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VdbSelection {
    pub(crate) backend: BackendKind,
    /// The database file for `sqlite`/`redb` (absolute); `None` for
    /// `files`.
    pub(crate) path: Option<PathBuf>,
}

/// Default database file for `backend` under `root`:
/// `${EROOT}/var/lib/portage/vdb.{sqlite,redb}` (no `EPREFIX`, so `EROOT` is
/// `ROOT`).
fn default_vdb_path(root: &Path, backend: BackendKind) -> PathBuf {
    let name = match backend {
        BackendKind::Redb => "vdb.redb",
        // `files` has no database file; callers never ask.
        BackendKind::Sqlite | BackendKind::Files => "vdb.sqlite",
    };
    root.join("var/lib/portage").join(name)
}

/// Pure precedence logic. Backend: `--vdb-backend` > `PORTUALE_VDB_BACKEND`
/// in the process environment > the same variable in make.conf (`conf`, only
/// called when needed) > `files`. Path: `--vdb-path` > `PORTUALE_VDB_PATH`
/// (environment, then make.conf) > the per-backend default under `root`.
/// An empty value counts as unset. Errors carry the exit code (2 for a bad
/// value, a usage error).
pub(crate) fn resolve_vdb_selection(
    flag_backend: Option<&str>,
    flag_path: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
    conf: &mut dyn FnMut(&str) -> Option<String>,
    root: &Path,
) -> Result<VdbSelection, (String, u8)> {
    let nonempty = |v: Option<String>| v.filter(|s| !s.is_empty());
    let (raw_backend, origin) = if let Some(v) = flag_backend.filter(|s| !s.is_empty()) {
        (Some(v.to_string()), "--vdb-backend")
    } else if let Some(v) = nonempty(env(VDB_BACKEND_VAR)) {
        (Some(v), "PORTUALE_VDB_BACKEND (environment)")
    } else if let Some(v) = nonempty(conf(VDB_BACKEND_VAR)) {
        (Some(v), "PORTUALE_VDB_BACKEND (make.conf)")
    } else {
        (None, "")
    };
    let backend = match raw_backend {
        None => BackendKind::Files,
        Some(v) => v.parse::<BackendKind>().map_err(|_| {
            (
                format!("{origin}: {v:?} is not one of files, sqlite, redb"),
                2,
            )
        })?,
    };
    if backend == BackendKind::Files {
        return Ok(VdbSelection {
            backend,
            path: None,
        });
    }
    let raw_path = flag_path
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| nonempty(env(VDB_PATH_VAR)))
        .or_else(|| nonempty(conf(VDB_PATH_VAR)));
    let path = match raw_path {
        Some(p) => std::path::absolute(&p).unwrap_or_else(|_| PathBuf::from(p)),
        None => default_vdb_path(root, backend),
    };
    Ok(VdbSelection {
        backend,
        path: Some(path),
    })
}

/// Open the selected backend. `readonly` (a `--pretend` run) opens a
/// database without write access. Never creates a database.
fn open_vdb_backend(
    sel: &VdbSelection,
    root: &Path,
    readonly: bool,
) -> Result<Option<std::sync::Arc<dyn portage_vdb::InstalledDb>>, String> {
    let Some(path) = &sel.path else {
        return Ok(None);
    };
    match sel.backend {
        BackendKind::Files => Ok(None),
        BackendKind::Redb => open_redb_backend(path, root, readonly),
        BackendKind::Sqlite => open_sqlite_backend(path, root, readonly),
    }
}

/// Check if the database backend is stale (the source files VDB changed since conversion).
#[cfg(any(feature = "vdb-sqlite", feature = "vdb-redb"))]
fn stale_db_warning(
    mark: Option<(u64, String)>,
    files_gen: u64,
    db_path: &Path,
    kind: BackendKind,
) -> Option<String> {
    let (mark_gen, mark_src) = mark?;
    // If import_mark is set but the files generation is 0, the source doesn't exist anymore
    if files_gen == 0 {
        return None;
    }
    // If the source generation differs from the mark, the database is stale
    if files_gen != mark_gen {
        let src_root = std::path::Path::new(&mark_src);
        let vdb_path = portage_vdb::FilesDb::new(src_root)
            .vdb_dir()
            .unwrap_or_else(|| src_root.to_path_buf());
        return Some(format!(
            "!!! The installed-package database in {} changed since {} was converted from it; run: portuale vdb convert --force --from files:{} --to {kind}:{}",
            vdb_path.display(),
            db_path.display(),
            mark_src,
            db_path.display()
        ));
    }
    None
}

/// One `!!!` line per entry a crashed merge left in the `merging` state.
/// Nothing is removed automatically. Called once, right after the database
/// is opened and before any merge of this run.
#[cfg(any(feature = "vdb-sqlite", feature = "vdb-redb"))]
pub(crate) fn pending_entries_warnings(
    pending: &[portage_vdb::EntryKey],
    db_path: &Path,
    kind: BackendKind,
) -> Vec<String> {
    pending
        .iter()
        .map(|k| {
            format!(
                "!!! {k} was left half-merged in {db} (an interrupted merge); inspect: \
                 portuale vdb status {kind}:{db}; remove it: \
                 portuale vdb sweep --remove {k} {kind}:{db}",
                db = db_path.display()
            )
        })
        .collect()
}

/// Shared by the database backends: refuse a missing file (mrg never
/// creates one), then, after the open, print the stale-import warning
/// and one warning per entry an interrupted merge left behind.
#[cfg(any(feature = "vdb-sqlite", feature = "vdb-redb"))]
fn check_db_exists(path: &Path, root: &Path, kind: BackendKind) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    Err(format!(
        "the {kind} VDB {} does not exist (portuale never creates one implicitly); \
         convert first: portuale vdb convert --from files:{} --to {kind}:{}",
        path.display(),
        root.display(),
        path.display()
    ))
}

#[cfg(any(feature = "vdb-sqlite", feature = "vdb-redb"))]
fn warn_about_db(db: &dyn portage_vdb::InstalledDb, path: &Path, kind: BackendKind) {
    // Check for stale database conversion
    let import_mark = db.import_mark().ok().flatten();
    if let Some((_, mark_src)) = &import_mark
        && let Ok(files_gen) =
            portage_vdb::FilesDb::new(std::path::Path::new(mark_src)).generation()
        && let Some(warning) = stale_db_warning(import_mark, files_gen, path, kind)
    {
        eprintln!("{warning}");
    }
    // Orphans of an interrupted merge: report only.
    if let Ok(pending) = db.pending_entries() {
        for w in pending_entries_warnings(&pending, path, kind) {
            eprintln!("{w}");
        }
    }
}

#[cfg(any(feature = "vdb-sqlite", feature = "vdb-redb"))]
fn open_db_backend<D: portage_vdb::InstalledDb + 'static>(
    path: &Path,
    root: &Path,
    kind: BackendKind,
    open: impl FnOnce(&Path) -> portage_vdb::Result<D>,
) -> Result<Option<std::sync::Arc<dyn portage_vdb::InstalledDb>>, String> {
    check_db_exists(path, root, kind)?;
    match open(path) {
        Ok(db) => {
            warn_about_db(&db, path, kind);
            Ok(Some(std::sync::Arc::new(db)))
        }
        // `Busy` already names the file and the one-process rule.
        Err(e @ portage_vdb::Error::Busy { .. }) => Err(format!("the {kind} VDB is busy: {e}")),
        Err(e) => Err(format!(
            "cannot open the {kind} VDB {}: {e}",
            path.display()
        )),
    }
}

#[cfg(feature = "vdb-sqlite")]
fn open_sqlite_backend(
    path: &Path,
    root: &Path,
    readonly: bool,
) -> Result<Option<std::sync::Arc<dyn portage_vdb::InstalledDb>>, String> {
    open_db_backend(path, root, BackendKind::Sqlite, |p| {
        if readonly {
            portage_vdb::SqliteDb::open_readonly(p)
        } else {
            portage_vdb::SqliteDb::open(p)
        }
    })
}

#[cfg(not(feature = "vdb-sqlite"))]
fn open_sqlite_backend(
    _path: &Path,
    _root: &Path,
    _readonly: bool,
) -> Result<Option<std::sync::Arc<dyn portage_vdb::InstalledDb>>, String> {
    Err(
        "the sqlite VDB backend is not available: this portuale was built without the \
         vdb-sqlite feature"
            .into(),
    )
}

#[cfg(feature = "vdb-redb")]
fn open_redb_backend(
    path: &Path,
    root: &Path,
    readonly: bool,
) -> Result<Option<std::sync::Arc<dyn portage_vdb::InstalledDb>>, String> {
    // redb allows one process per file: a read-write mrg holds it until
    // it exits (its ebuild phases reach it through the parent pipe).
    open_db_backend(path, root, BackendKind::Redb, |p| {
        if readonly {
            portage_vdb::RedbDb::open_readonly(p)
        } else {
            portage_vdb::RedbDb::open(p)
        }
    })
}

#[cfg(not(feature = "vdb-redb"))]
fn open_redb_backend(
    _path: &Path,
    _root: &Path,
    _readonly: bool,
) -> Result<Option<std::sync::Arc<dyn portage_vdb::InstalledDb>>, String> {
    Err(
        "the redb VDB backend is not available: this portuale was built without the \
         vdb-redb feature"
            .into(),
    )
}

/// make.conf lookup for the backend variables, the same config stack
/// `pretend::run` resolves. It runs a second full config resolve, so it is
/// only reached when the flag and the environment leave the choice open. A
/// config that fails to load yields no value here; `pretend::run` reports
/// that error itself.
pub(crate) fn make_conf_lookup(root: &Path) -> impl FnMut(&str) -> Option<String> {
    make_conf_lookup_at(portage_repo::config_root_from_env(), root.to_path_buf())
}

/// [`make_conf_lookup`] for a config root given explicitly (`--config-root`).
pub(crate) fn make_conf_lookup_at(
    config_root: PathBuf,
    root: PathBuf,
) -> impl FnMut(&str) -> Option<String> {
    let mut loaded: Option<Option<portage_profile::Config>> = None;
    move |key: &str| {
        let config = loaded
            .get_or_insert_with(|| crate::pretend::load_config_quiet(&config_root, &root).ok());
        config.as_ref()?.other_vars.get(key).cloned()
    }
}

/// Refuses `--remote-vdb=server:` with a database backend: the resolve reads
/// that path as a files tree, while the backend would be the database of the
/// server's own `ROOT`.
///
/// # Errors
///
/// The selected backend is not `files`, or the selection is not valid.
fn refuse_server_vdb_database(matches: &ArgMatches, server_vdb: bool) -> Result<(), (String, u8)> {
    if !server_vdb {
        return Ok(());
    }
    let root = portage_repo::root_from_env();
    let sel = resolve_vdb_selection(
        matches.get_one::<String>("vdb_backend").map(String::as_str),
        matches.get_one::<String>("vdb_path").map(String::as_str),
        &|k| std::env::var(k).ok(),
        &mut make_conf_lookup(&root),
        &root,
    )
    .map_err(|(m, code)| (format!("mrg: {m}"), code))?;
    if sel.backend == BackendKind::Files {
        return Ok(());
    }
    Err((
        format!(
            "mrg: --remote-vdb=server: names a files tree and cannot be used with the {} VDB \
             backend (--vdb-backend, PORTUALE_VDB_BACKEND or make.conf)",
            sel.backend
        ),
        2,
    ))
}

/// `mrg`'s backend selection: `--vdb-backend` / `--vdb-path`, then the
/// shared rule [`select_vdb`] applies (environment, then make.conf).
/// `client_vdb` is a remote run whose VDB is the client's own `client:`
/// tree: it stays files, and the options are refused.
fn setup_vdb(
    matches: &ArgMatches,
    client_vdb: bool,
) -> Result<Option<crate::vdb_ipc::Server>, (String, u8)> {
    let flag_backend = matches.get_one::<String>("vdb_backend").map(String::as_str);
    let flag_path = matches.get_one::<String>("vdb_path").map(String::as_str);
    if client_vdb {
        if flag_backend.is_some() || flag_path.is_some() {
            return Err((
                "mrg: --vdb-backend/--vdb-path cannot be combined with a client: VDB \
                 (--remote-vdb=client:...): the client's VDB stays a files tree"
                    .to_string(),
                2,
            ));
        }
        return Ok(None);
    }
    select_vdb("mrg", flag_backend, flag_path, matches.get_flag("pretend"))
}

/// Select, open and register the VDB backend for the target ROOT, then
/// export it to child processes. `mrg` runs it before `pretend::run`;
/// `emerge` and `ebuild` run it before their own work, from the environment
/// and make.conf only. `who` prefixes every message.
///
/// The choice is always exported, `files` included: an ebuild phase's
/// `portageq` then never has to resolve make.conf itself, and every process
/// of the run agrees on one database.
///
/// redb (not `readonly`): this process now holds the file, so the ebuild
/// phases' `has_version` / `best_version` cannot open it. The parent pipe
/// (`vdb_ipc.rs`, redb only) is started here and its socket exported as
/// `PORTUALE_VDB_IPC`; the returned guard keeps it running until the caller's
/// run returns. Failing to start it is an error (exit 1) rather than a merge
/// whose first `has_version` would fail half-way.
///
/// Only the target ROOT is registered: the running root (`/`, consulted for
/// `--root-deps`/BDEPEND style lookups when ROOT is not `/`) keeps the files
/// layout.
pub(crate) fn select_vdb(
    who: &str,
    flag_backend: Option<&str>,
    flag_path: Option<&str>,
    readonly: bool,
) -> Result<Option<crate::vdb_ipc::Server>, (String, u8)> {
    let root = portage_repo::root_from_env();
    let sel = resolve_vdb_selection(
        flag_backend,
        flag_path,
        &|k| std::env::var(k).ok(),
        &mut make_conf_lookup(&root),
        &root,
    )
    .map_err(|(m, code)| (format!("{who}: {m}"), code))?;
    if sel.backend == BackendKind::Files {
        if flag_path.is_some() {
            eprintln!("{who}: warning: --vdb-path is ignored with the files backend");
        }
        // Nothing else reads the environment yet (no thread started).
        unsafe {
            std::env::set_var(VDB_BACKEND_VAR, BackendKind::Files.as_str());
            std::env::remove_var(crate::vdb_ipc::IPC_VAR);
        }
        return Ok(None);
    }
    let db = open_vdb_backend(&sel, &root, readonly).map_err(|m| (format!("{who}: {m}"), 1))?;
    let mut server = None;
    if let (Some(db), Some(path)) = (db, &sel.path) {
        portage_vdb::register(&root, db);
        if sel.backend == BackendKind::Redb && !readonly {
            server = Some(crate::vdb_ipc::Server::start(&root).map_err(|e| {
                (
                    format!(
                        "{who}: cannot start the {} server the ebuild phases need on redb: {e}",
                        crate::vdb_ipc::IPC_VAR
                    ),
                    1,
                )
            })?);
            // Operator shells outside this run find the socket through
            // `<redb path>.ipc`; the phases do not need it (they inherit
            // the variable), so a pointer that cannot be written is a
            // warning, never a failed merge.
            if let Some(running) = server.as_mut()
                && let Err(e) = running.publish_pointer(path)
            {
                eprintln!("{who}: warning: cannot write the socket pointer: {e}");
            }
        }
        // For the ebuild phases (and the native portageq).
        // Nothing else reads the environment yet: the only other thread
        // is the pipe's accept thread, blocked in `accept` (nobody knows
        // the socket before this export).
        unsafe {
            std::env::set_var(VDB_BACKEND_VAR, sel.backend.as_str());
            std::env::set_var(VDB_PATH_VAR, path);
            std::env::set_var(VDB_ROOT_VAR, &root);
            // Never let a variable inherited from an outer run point the
            // children at another process's pipe.
            match &server {
                Some(s) => std::env::set_var(crate::vdb_ipc::IPC_VAR, s.socket()),
                None => std::env::remove_var(crate::vdb_ipc::IPC_VAR),
            }
        }
    }
    Ok(server)
}

#[cfg(test)]
mod tests;
