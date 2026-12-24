//! Process-wide switches the CLI sets once per run.

use crate::*;

/// `--package-moves`: whether `profiles/updates/` `move`/`slotmove` directives apply (default on).
/// Process-global so it needn't thread through the resolver.
// Portage: main.py, actions.py
pub(crate) static PACKAGE_MOVES_ENABLED: AtomicBool = AtomicBool::new(true);

/// Set by `pretend.rs` from `--package-moves[=y|n]` before any resolution.
pub fn set_package_moves_enabled(enabled: bool) {
    PACKAGE_MOVES_ENABLED.store(enabled, AtomicOrdering::Relaxed);
}

/// `--useoldpkg-atoms ATOMS`: for a matching package, prefer binary candidates over newer
/// unbuilt ones (only with `--usepkg`/`--getbinpkg`). Process-global, set once by the CLI.
// Portage: main.py, depgraph.py
pub(crate) static USEOLDPKG_ATOMS: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Set by `pretend.rs` from `--useoldpkg-atoms ATOMS` before any resolution.
pub fn set_useoldpkg_atoms(atoms: Vec<String>) {
    *USEOLDPKG_ATOMS.write().unwrap() = atoms;
}

/// Whether `cat/pkg-version` matches an atom in the `--useoldpkg-atoms` set.
// Portage: useoldpkg_atoms.findAtomForPackage
pub(crate) fn useoldpkg_atom_matches(category: &str, package: &str, version: &str) -> bool {
    let atoms = USEOLDPKG_ATOMS.read().unwrap();
    if atoms.is_empty() {
        return false;
    }
    let cpv = format!("{category}/{package}-{version}");
    atoms.iter().any(|a| matches_cli_option_atom(a, &cpv))
}

/// Explicit `--binpkg-changed-deps=y|n` override (`None` = auto: on unless `--usepkgonly`).
/// Process-global, set once by the CLI.
// Portage: create_depgraph_params.py
pub(crate) static BINPKG_CHANGED_DEPS_OVERRIDE: RwLock<Option<bool>> = RwLock::new(None);

/// Set by `pretend.rs` from `--binpkg-changed-deps[=y|n]` before any resolution.
pub fn set_binpkg_changed_deps_override(value: Option<bool>) {
    *BINPKG_CHANGED_DEPS_OVERRIDE.write().unwrap() = value;
}

/// Whether the `--binpkg-changed-deps` binary-candidate rejection is active this
/// run: the explicit override if given, else on unless `--usepkgonly`.
// Portage: depgraph.py
pub(crate) fn binpkg_changed_deps_active(usepkgonly: bool) -> bool {
    BINPKG_CHANGED_DEPS_OVERRIDE
        .read()
        .unwrap()
        .unwrap_or(!usepkgonly)
}

/// `--use-ebuild-visibility`: also enforce ebuild visibility on a built candidate under
/// `--usepkgonly` or a `--useoldpkg-atoms` match (both otherwise exempt it). Off by default.
// Portage: main.py, depgraph.py
pub(crate) static USE_EBUILD_VISIBILITY: AtomicBool = AtomicBool::new(false);

/// Set by `pretend.rs` from `--use-ebuild-visibility[=y|n]` before any resolution.
pub fn set_use_ebuild_visibility(enabled: bool) {
    USE_EBUILD_VISIBILITY.store(enabled, AtomicOrdering::Relaxed);
}

pub(crate) fn use_ebuild_visibility() -> bool {
    USE_EBUILD_VISIBILITY.load(AtomicOrdering::Relaxed)
}

/// ` for <root>` appended to the quoted atom of an unsatisfied-dependency
/// message when the target root is not `/`. Process-global, set once by the CLI.
// Portage: _emerge/depgraph.py:6502-6503 (`root != _running_root.root`)
static DISPLAY_ROOT_SUFFIX: RwLock<String> = RwLock::new(String::new());

/// Set by `pretend.rs` from the target `ROOT` and the running root (`/`, or
/// the portuale-only `PORTAGE_RUNNING_ROOT` hook) before any resolution.
pub fn set_display_root(root: &std::path::Path, running_root: &std::path::Path) {
    let norm = |p: &std::path::Path| p.to_string_lossy().trim_end_matches('/').to_string();
    let target = norm(root);
    *DISPLAY_ROOT_SUFFIX.write().unwrap() = if target == norm(running_root) {
        String::new()
    } else {
        format!(" for {target}/")
    };
}

/// The suffix [`set_display_root`] computed (empty for `/`).
pub fn display_root_suffix() -> String {
    DISPLAY_ROOT_SUFFIX.read().unwrap().clone()
}

/// `--debug`: emit the per-package resolver trace plus the graph dump (see
/// `resolver_trace`). Process-global, set once by the CLI on the `--pretend` path.
// Portage: main.py, depgraph.py
pub(crate) static RESOLVER_DEBUG: AtomicBool = AtomicBool::new(false);

/// Set by `pretend.rs` from `--debug`/`-d` on the `--pretend` path.
pub fn set_resolver_debug(enabled: bool) {
    RESOLVER_DEBUG.store(enabled, AtomicOrdering::Relaxed);
}

/// Whether the `emerge --pretend --debug` resolver trace is active.
pub fn resolver_debug() -> bool {
    RESOLVER_DEBUG.load(AtomicOrdering::Relaxed)
}

/// Dependency tokens the resolver dropped because `portage_dep::parse_atom` could not read
/// them. Every skip goes through `note_unparsed_dep_token`; the L0 bed and contract suite
/// assert the count stays zero.
// Portage: dep/__init__.py, use_reduce with token_class=Atom
pub(crate) static UNPARSED_DEP_TOKENS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Per-site counts of the dependency tokens dropped as unparseable, keyed by the
/// call site's literal name (sorted for stable output).
static UNPARSED_DEP_SITES: std::sync::Mutex<std::collections::BTreeMap<&'static str, usize>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// Record one dependency token dropped as unparseable (debug builds also name
/// it on stderr).
pub fn note_unparsed_dep_token(token: &str, site: &'static str) {
    UNPARSED_DEP_TOKENS.fetch_add(1, AtomicOrdering::Relaxed);
    *UNPARSED_DEP_SITES.lock().unwrap().entry(site).or_insert(0) += 1;
    if cfg!(debug_assertions) {
        eprintln!("portage-repo: dropped unparseable dependency token {token:?} ({site})");
    }
}

/// Parse one dependency token as an atom. `None` means the token was unparseable and
/// was counted against `site` (see [`unparsed_dep_sites`]). Dependency-string grammar
/// tokens (`||`, `^^`, `??`, parentheses, `flag?`) are not atoms: they read as `None`
/// without a count, so raw `*DEPEND` strings can be fed in whole.
pub fn parse_dep_atom(token: &str, site: &'static str) -> Option<portage_dep::Atom> {
    if matches!(token, "||" | "^^" | "??" | "(" | ")") || token.ends_with('?') {
        return None;
    }
    let atom = portage_dep::parse_atom(token);
    if atom.is_none() {
        note_unparsed_dep_token(token, site);
    }
    atom
}

/// Unparseable dependency tokens per call site, sorted by site.
pub fn unparsed_dep_sites() -> Vec<(&'static str, usize)> {
    UNPARSED_DEP_SITES
        .lock()
        .unwrap()
        .iter()
        .map(|(site, n)| (*site, *n))
        .collect()
}

/// How many dependency tokens this process dropped as unparseable.
pub fn unparsed_dep_tokens() -> usize {
    UNPARSED_DEP_TOKENS.load(AtomicOrdering::Relaxed)
}
