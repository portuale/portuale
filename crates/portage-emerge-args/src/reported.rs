//! The tables that decide which word the caller reports as "recognized, but
//! not yet implemented".
//!
//! These are not [`crate::OPTIONS`] filtered on `implemented`: they also name
//! options portuale does implement, for spellings the parser rejects and the
//! caller must distinguish from an unknown word. Which spelling the parser
//! claims is [`crate::parse`]'s business; these tables only answer what the
//! caller should print.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Boolean,
    Value,
    Action,
}

#[derive(Debug, Clone, Copy)]
pub struct Lookup {
    pub category: Category,
    pub canonical: &'static str,
}

/// Portage's boolean (no-argument) options: the `options` list plus the two
/// `longopt_aliases` entries.
pub const BOOLEAN_OPTIONS: &[(&str, Option<&str>)] = &[
    ("--alphabetical", None),
    ("--buildpkgonly", Some("-B")),
    ("--columns", None),
    ("--debug", Some("-d")),
    ("--digest", None),
    ("--emptytree", Some("-e")),
    ("--verbose-conflicts", None),
    ("--fetchonly", Some("-f")),
    ("--fetch-all-uri", Some("-F")),
    ("--noconfmem", None),
    ("--newrepo", None),
    ("--nobindeps", None),
    ("--quiet-repo-display", None),
    ("--quiet-unmerge-warn", None),
    ("--resume", Some("-r")),
    ("--searchdesc", Some("-S")),
    ("--skipfirst", None),
    ("--tree", Some("-t")),
    ("--unordered-display", None),
    ("--update-if-installed", None),
    ("--cols", None),
    ("--skip-first", None),
];

/// Portage's value-taking options: the `argument_options` dict (each key,
/// with its `shortopt` if any).
pub const VALUE_OPTIONS: &[(&str, Option<&str>)] = &[
    ("--alert", Some("-A")),
    // Implemented: the interactive prompt (see pretend.rs).
    ("--autounmask", None),
    // Recognized; inert under --pretend except one warning (see pretend.rs).
    // Implemented: resolve, show problems, exit 0 (see pretend.rs).
    ("--autounmask-license", None),
    ("--autounmask-unrestricted-atoms", None),
    ("--autounmask-use", None),
    ("--autounmask-keep-keywords", None),
    ("--autounmask-keep-masks", None),
    ("--autounmask-write", None),
    ("--accept-properties", None),
    ("--accept-restrict", None),
    ("--backtrack", None),
    ("--buildpkg", Some("-b")),
    ("--buildpkg-exclude", None),
    ("--config-root", None),
    ("--color", None),
    // Implemented: forced deep walk (see pretend.rs and portage-repo).
    ("--depclean-lib-check", None),
    // Implemented: on by default; `=n` walks the vdb dep snapshot.
    ("--fail-clean", None),
    // Implemented: fuzzy matching + regex-auto detection (see pretend.rs).
    ("--ignore-built-slot-operator-deps", None),
    ("--ignore-soname-deps", None),
    // Implemented: drops `@world` from the complete-graph seeds (see pretend.rs).
    ("--jobs", Some("-j")),
    ("--jobs-tmpdir-require-free-gb", None),
    ("--keep-going", None),
    ("--load-average", Some("-l")),
    // Implemented: close-name suggestions for unknown `cat/pkg` (see pretend.rs).
    ("--reinstall", None),
    // Implemented: force a matching installed package to re-merge (see pretend.rs).
    ("--binpkg-respect-use", None),
    ("--getbinpkg", Some("-g")),
    ("--getbinpkgonly", Some("-G")),
    ("--getbinpkg-exclude", None),
    ("--getbinpkg-include", None),
    ("--usepkg-exclude", None),
    ("--usepkg-include", None),
    // Implemented: blank an `--onlydeps` root's runtime deps on `=n` (see pretend.rs).
    // Implemented: filters for the `--rebuild-if-*` scan (see pretend.rs).
    // Implemented: `=n` disables `profiles/updates/` move application.
    ("--prefix", None),
    ("--pkg-format", None),
    // Implemented: source root's installed packages join the binary pool (see portage-repo).
    // Implemented: verbosity control, parsed by the caller (see pretend.rs).
    ("--quiet-fail", None),
    // Implemented: offer `eselect news read` with `--ask` (see pretend.rs).
    // Implemented: rebuild an installed package whose build-time dep is merged this run.
    ("--rebuilt-binaries", None),
    ("--rebuilt-binaries-timestamp", None),
    // Implemented, see the `--fuzzy-search` note above.
    ("--root", None),
    ("--root-deps", None),
    ("--search-index", None),
    ("--select", Some("-w")),
    ("--sync-submodule", None),
    ("--sysroot", None),
    // Implemented: prefer an existing binary over a newer unbuilt ebuild (see portage-repo).
    ("--usepkg", Some("-k")),
    ("--usepkgonly", Some("-K")),
    ("--usepkg-exclude-live", None),
    ("--verbose-missing-ebuilds", None),
    ("--verbose-slot-rebuilds", None),
];

/// Portage's actions (things that replace, not augment, "calculate and show
/// a merge list"): the `actions` frozenset, with `shortmapping` aliases.
/// `--help`/`-h` is excluded (handled by the caller, like `--pretend`).
pub const ACTIONS: &[(&str, Option<&str>)] = &[
    ("--clean", None),
    ("--check-news", None),
    ("--config", None),
    ("--depclean", Some("-c")),
    ("--info", None),
    ("--list-sets", None),
    ("--metadata", None),
    ("--moo", None),
    ("--prune", Some("-P")),
    ("--rage-clean", None),
    ("--regen", None),
    ("--search", Some("-s")),
    ("--status", None),
    ("--sync", None),
    ("--unmerge", Some("-C")),
    ("--version", Some("-V")),
];

fn find(table: &[(&'static str, Option<&'static str>)], name: &str) -> Option<&'static str> {
    table
        .iter()
        .find(|(long, short)| *long == name || *short == Some(name))
        .map(|(long, _)| *long)
}

/// Looks `token` (a single argv entry, e.g. `"--digest"`, `"-B"`, or
/// `"--root-deps=bogus"`) up across all three tables. Returns `None` when it
/// isn't a Portage option/action at all.
pub fn lookup_reported(token: &str) -> Option<Lookup> {
    let name = match token.split_once('=') {
        Some((name, _)) if name.starts_with("--") => name,
        _ => token,
    };
    if let Some(canonical) = find(BOOLEAN_OPTIONS, name) {
        return Some(Lookup {
            category: Category::Boolean,
            canonical,
        });
    }
    if let Some(canonical) = find(VALUE_OPTIONS, name) {
        return Some(Lookup {
            category: Category::Value,
            canonical,
        });
    }
    if let Some(canonical) = find(ACTIONS, name) {
        return Some(Lookup {
            category: Category::Action,
            canonical,
        });
    }
    None
}
