//! `portuale portageq`: the commands of Portage's `bin/portageq`, answered
//! from the readers the rest of portuale uses (the installed-package
//! database, the repository config, the resolved make.conf stack). Every
//! command name of `bin/portageq` is dispatched, `pquery` included.
//!
//! Matching reuses the resolver's own installed-package matcher
//! (`portage_repo::best_installed_match`); there is no second matcher here.
//! Backend: `PORTUALE_VDB_BACKEND` + `PORTUALE_VDB_PATH` (exported by `mrg`
//! to its children) select a database, `PORTUALE_VDB_ROOT` names the ROOT it
//! belongs to. On redb, held read-write by a running `mrg`, `has_version`
//! and `best_version` go to the parent over the socket in `PORTUALE_VDB_IPC`.
//!
//! The commands live in `installed` (installed database), `visible`
//! (visibility), `repos` (repositories, eclasses, licenses), `config`
//! (resolved configuration) and `jobs` (observability snapshots, read by
//! `jobs` and written by `monitor` while a merge runs).
//!
//! Exit codes and strictness rules of `has_version` / `best_version`:
//! `LLM/evidence/305-s6-portageq.md` ("Rules the native implementation must
//! follow", rules 1-10). Where the captures table and the rules disagree,
//! the rules win.
// Portage: bin/portageq; dbapi/dep_expand.py, dep_expand; eapi.py, _get_eapi_attrs

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[path = "portageq/cgroup.rs"]
pub(crate) mod cgroup;
#[cfg(test)]
#[path = "portageq/tests/mod.rs"]
mod command_tests;
mod config;
mod installed;
mod jobs;
mod monitor;
mod pquery;
mod repos;
mod visible;

use portage_vdb::BackendKind;

pub(crate) use jobs::run_status;
#[cfg(test)]
pub(crate) use monitor::TEST_ACTIVE;
pub(crate) use monitor::{
    JobCounts, Monitor, ResolveMonitor, TaskStart, counts_changed, set_max_jobs, task_built,
    task_done, task_paths, task_phase, task_started, task_waiting,
};

/// The `--help` text, listing every command with its arguments.
const USAGE: &str = "\
usage: portuale portageq <command> [<eroot>] [<argument>...]

commands:
  has_version <eroot> <atom>
  best_version <eroot> <atom>
  mass_best_version <eroot> <category/package>+
  jobs [--json]
  metadata <eroot> <pkgtype> <category/package> <key>+
  contents <eroot> <category/package>
  owners <eroot> <filename>+
  is_protected <eroot> <filename>
  filter_protected <eroot>
  best_visible <eroot> [pkgtype] <atom>
  mass_best_visible <eroot> [pkgtype] <category/package>+
  all_best_visible <eroot>
  match <eroot> <atom>
  expand_virtual <eroot> <atom>
  vdb_path
  gentoo_mirrors
  repositories_configuration <eroot>
  repos_config <eroot>
  portdir
  config_protect
  config_protect_mask
  portdir_overlay
  pkgdir
  distdir
  colormap
  envvar [-v] <variable>+
  get_repos <eroot>
  master_repositories <eroot> <repo_id>+
  master_repos <eroot> <repo_id>+
  get_repo_path <eroot> <repo_id>+
  available_eclasses <eroot> <repo_id>+
  eclass_path <eroot> <repo_id> <eclass>+
  license_path <eroot> <repo_id> <license>+
  list_preserved_libs <eroot>
  pquery [options] [atom]+

pquery options:
  --no-filters          no visibility filters
  --repo <name>         repository to use
  --maintainer-email <emails>  comma-separated maintainer email regexes
  --no-regex            exact matching for --maintainer-email
  --orphaned            match only orphaned packages
  -n, --no-version      collapse matching versions";

/// One portageq command. `uses_eroot` commands take the root as their
/// first argument and refuse one that is not a directory.
struct Row {
    name: &'static str,
    uses_eroot: bool,
    handler: Option<fn(&[String]) -> u8>,
}

const fn row(name: &'static str, uses_eroot: bool, handler: Option<fn(&[String]) -> u8>) -> Row {
    Row {
        name,
        uses_eroot,
        handler,
    }
}

/// The dispatch table. A `None` handler is a command not written yet.
const COMMANDS: &[Row] = &[
    row("has_version", true, Some(|a| run_query(Cmd::HasVersion, a))),
    row(
        "best_version",
        true,
        Some(|a| run_query(Cmd::BestVersion, a)),
    ),
    row(
        "mass_best_version",
        true,
        Some(installed::mass_best_version),
    ),
    row("jobs", false, Some(jobs::jobs)),
    row("metadata", true, Some(installed::metadata)),
    row("contents", true, Some(installed::contents)),
    row("owners", true, Some(installed::owners)),
    row("is_protected", true, Some(config::is_protected)),
    row("filter_protected", true, Some(config::filter_protected)),
    row("best_visible", true, Some(visible::best_visible)),
    row("mass_best_visible", true, Some(visible::mass_best_visible)),
    row("all_best_visible", true, Some(visible::all_best_visible)),
    row("match", true, Some(installed::match_cmd)),
    row("expand_virtual", true, Some(installed::expand_virtual)),
    row("vdb_path", false, Some(config::vdb_path)),
    row("gentoo_mirrors", false, Some(config::gentoo_mirrors)),
    row(
        "repositories_configuration",
        true,
        Some(repos::repositories_configuration),
    ),
    row(
        "repos_config",
        true,
        Some(repos::repositories_configuration),
    ),
    row("portdir", false, Some(repos::portdir)),
    row("config_protect", false, Some(config::config_protect)),
    row(
        "config_protect_mask",
        false,
        Some(config::config_protect_mask),
    ),
    row("portdir_overlay", false, Some(repos::portdir_overlay)),
    row("pkgdir", false, Some(config::pkgdir)),
    row("distdir", false, Some(config::distdir)),
    row("colormap", false, Some(config::colormap)),
    row("envvar", false, Some(config::envvar)),
    row("get_repos", true, Some(repos::get_repos)),
    row(
        "master_repositories",
        true,
        Some(repos::master_repositories),
    ),
    row("master_repos", true, Some(repos::master_repositories)),
    row("get_repo_path", true, Some(repos::get_repo_path)),
    row("available_eclasses", true, Some(repos::available_eclasses)),
    row("eclass_path", true, Some(repos::eclass_path)),
    row("license_path", true, Some(repos::license_path)),
    row(
        "list_preserved_libs",
        true,
        Some(installed::list_preserved_libs),
    ),
    row("pquery", false, Some(pquery::pquery)),
];

fn usage() -> &'static str {
    USAGE
}

/// Exit code for "the helper itself failed" (cannot open the database,
/// ambiguous bare name). `phase-helpers.sh` treats anything but 0/1 from
/// `has_version` as fatal, which is right: 1 would read as "not installed".
const EX_INTERNAL: u8 = 4;
/// `os.EX_USAGE`, for a bad <eroot>.
const EX_USAGE: u8 = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cmd {
    HasVersion,
    BestVersion,
}

impl Cmd {
    fn name(self) -> &'static str {
        match self {
            Cmd::HasVersion => "has_version",
            Cmd::BestVersion => "best_version",
        }
    }
}

pub fn run(args: &[String]) -> ExitCode {
    let Some(first) = args.first().map(String::as_str) else {
        eprintln!("{}", usage());
        return ExitCode::from(EX_USAGE);
    };
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", usage());
        return ExitCode::SUCCESS;
    }
    if first == "--version" {
        println!(
            "portuale {} (portageq-compatible)",
            env!("CARGO_PKG_VERSION")
        );
        return ExitCode::SUCCESS;
    }
    let Some(row) = COMMANDS.iter().find(|r| r.name == first) else {
        // Portage's own fallback: a first word that is an atom runs pquery.
        if pquery::is_atom(first) {
            return ExitCode::from(pquery::pquery(args));
        }
        eprintln!("unknown command: {first} (see --help)");
        return ExitCode::from(1);
    };
    let rest = &args[1..];
    if row.uses_eroot
        && let Some(code) = check_eroot(rest)
    {
        return ExitCode::from(code);
    }
    let Some(handler) = row.handler else {
        eprintln!("not implemented by portuale portageq: {first}");
        return ExitCode::from(1);
    };
    ExitCode::from(handler(rest))
}

/// Portage's `uses_eroot` check: when an argument follows the command,
/// it must name a directory.
fn check_eroot(rest: &[String]) -> Option<u8> {
    let eroot = rest.first()?;
    if Path::new(eroot).is_dir() {
        return None;
    }
    eprintln!("Not a directory: '{eroot}'");
    eprintln!("Run portageq with --help for info");
    Some(EX_USAGE)
}

fn run_query(cmd: Cmd, rest: &[String]) -> u8 {
    // Rule 1.
    if rest.len() < 2 {
        println!("ERROR: insufficient parameters!");
        return 3;
    }
    let root = PathBuf::from(&rest[0]);
    let raw = rest[1].as_str();
    // Decided at the first lookup, so argument/atom errors never depend on it.
    let mut lookup: Option<Lookup> = None;

    // Strict iff EBUILD_PHASE is set; EAPI then decides.
    let strict = std::env::var_os("EBUILD_PHASE").is_some();
    let eapi: Option<String> = if strict {
        std::env::var("EAPI").ok()
    } else {
        None
    };
    let allow_repo = !strict || eapi_has_repo_deps(eapi.as_deref());

    let parsed = portage_dep::parse_atom(raw).filter(|a| a.repo.is_none() || allow_repo);

    let (atom, unevaluated): (String, Option<String>) = match parsed {
        Some(a) => {
            if strict && let Some(msg) = eapi_violation(&a, raw, eapi.as_deref()) {
                // Rule 5.
                eqawarn(&[format!("QA Notice: {}: {msg}", cmd.name())]);
            }
            // Rule 2: only when USE is present in the environment.
            let evaluated = match std::env::var("USE") {
                Ok(use_str) => {
                    let set: HashSet<String> =
                        use_str.split_whitespace().map(str::to_string).collect();
                    portage_dep::evaluate_atom_conditionals(raw, &set)
                        .unwrap_or_else(|| raw.to_string())
                }
                Err(_) => raw.to_string(),
            };
            (evaluated, Some(raw.to_string()))
        }
        None if strict => {
            // Rule 4.
            eprintln!("ERROR: Invalid atom: '{raw}'");
            return 2;
        }
        None => {
            // Rule 6: the raw string goes to `vardb.match()`, which runs
            // `dep_expand` over it.
            let source = match setup_backend(&root) {
                Ok(s) => lookup.insert(s),
                Err(e) => {
                    eprintln!("portageq: {e}");
                    return EX_INTERNAL;
                }
            };
            match dep_expand(source, &root, raw) {
                Ok(a) => (a, None),
                Err(ExpandError::Invalid) => {
                    eprintln!("ERROR: Invalid atom: '{raw}'");
                    // `has_version` exits 2, `best_version` 1 (which dies
                    // with a traceback under Portage; the line without the
                    // traceback is a documented divergence).
                    return match cmd {
                        Cmd::HasVersion => 2,
                        Cmd::BestVersion => 1,
                    };
                }
                Err(ExpandError::Ambiguous(list)) => {
                    // Uncaught under Portage too: exit 1.
                    eprintln!("ERROR: ambiguous package name '{raw}': {}", list.join(" "));
                    return 1;
                }
                Err(ExpandError::Internal(e)) => {
                    eprintln!("portageq: {e}");
                    return EX_INTERNAL;
                }
            }
        }
    };
    let source = match lookup {
        Some(s) => s,
        None => match setup_backend(&root) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("portageq: {e}");
                return EX_INTERNAL;
            }
        },
    };

    // Rule 7: the resolver's own installed-package matcher, here or in the
    // parent `mrg`.
    let implicit = || -> HashSet<String> {
        crate::pretend::load_repos_and_config(&portage_repo::config_root_from_env(), &root)
            .map(|(_, config)| config.iuse_effective)
            .unwrap_or_default()
    };
    let best = match &source {
        Lookup::Local => {
            portage_repo::best_installed_match(&root, &atom, unevaluated.as_deref(), &implicit)
        }
        Lookup::Parent(socket) => {
            match crate::vdb_ipc::query_match(
                socket,
                &root,
                &atom,
                unevaluated.as_deref(),
                &implicit,
            ) {
                Ok(best) => best,
                Err(e) => {
                    eprintln!("portageq: {e}");
                    return EX_INTERNAL;
                }
            }
        }
    };
    match cmd {
        // Rule 8.
        Cmd::HasVersion => u8::from(best.is_none()),
        // Rule 9.
        Cmd::BestVersion => {
            let line = match (&best, portage_dep::parse_atom(&atom)) {
                (Some(version), Some(a)) => format!("{}/{}-{version}", a.category, a.package),
                _ => String::new(),
            };
            println!("{line}");
            0
        }
    }
}

// ---------------------------------------------------------------------
// Backend selection
// ---------------------------------------------------------------------

/// Where this query reads the installed packages of its <eroot>.
enum Lookup {
    /// `portage_vdb::for_root(eroot)`: the files tree, or the database
    /// registered by [`setup_backend`].
    Local,
    /// The parent `mrg`, over the socket named in `PORTUALE_VDB_IPC`.
    Parent(PathBuf),
}

/// Decide where the installed packages of `eroot` are read, registering
/// the database `mrg` exported for this root, if any. The default (files)
/// needs nothing: `portage_vdb::for_root` falls back to it.
fn setup_backend(eroot: &Path) -> Result<Lookup, String> {
    // A standalone `portageq` (no applet above it exported a choice)
    // follows make.conf, as those applets do; any exported value, `files`
    // included, wins without resolving the config.
    if std::env::var_os("PORTUALE_VDB_BACKEND").is_none() {
        let sel = crate::mrg::resolve_vdb_selection(
            None,
            None,
            &|_| None,
            &mut crate::mrg::make_conf_lookup(eroot),
            eroot,
        )
        .map_err(|(m, _)| format!("portageq: {m}"))?;
        if let (BackendKind::Sqlite | BackendKind::Redb, Some(path)) = (sel.backend, &sel.path) {
            let db = open_readonly(sel.backend, path, eroot)?;
            portage_vdb::register(eroot, db);
        }
        return Ok(Lookup::Local);
    }
    let backend = std::env::var("PORTUALE_VDB_BACKEND")
        .ok()
        .filter(|v| !v.is_empty());
    let Some(backend) = backend else {
        return Ok(Lookup::Local);
    };
    let kind: BackendKind = backend.parse().map_err(|_| {
        format!("PORTUALE_VDB_BACKEND={backend:?} is not one of files, sqlite, redb")
    })?;
    if kind == BackendKind::Files {
        return Ok(Lookup::Local);
    }
    if let Some(db_root) = std::env::var_os("PORTUALE_VDB_ROOT").filter(|v| !v.is_empty())
        && !same_root(Path::new(&db_root), eroot)
    {
        return Ok(Lookup::Local);
    }
    // On redb the parent holds the file; the commands read it over the
    // socket through the `IpcDb` registered here (`open_for_query`
    // probes it, so an old server still exits 4 with its message).
    if kind == BackendKind::Redb
        && let Some(socket) = std::env::var_os(crate::vdb_ipc::IPC_VAR).filter(|v| !v.is_empty())
    {
        let socket = PathBuf::from(socket);
        portage_vdb::register(
            eroot,
            std::sync::Arc::new(crate::vdb_ipc::IpcDb::new(socket.clone(), eroot)),
        );
        return Ok(Lookup::Parent(socket));
    }
    let path = std::env::var_os("PORTUALE_VDB_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| format!("PORTUALE_VDB_BACKEND={backend} needs PORTUALE_VDB_PATH"))?;
    let db = open_readonly(kind, &path, eroot)?;
    portage_vdb::register(eroot, db);
    Ok(Lookup::Local)
}

type SharedDb = std::sync::Arc<dyn portage_vdb::InstalledDb>;

fn open_readonly(kind: BackendKind, path: &Path, eroot: &Path) -> Result<SharedDb, String> {
    match kind {
        BackendKind::Sqlite => open_sqlite_readonly(path),
        BackendKind::Redb => open_redb_readonly(path, eroot),
        BackendKind::Files => Err("the files backend has no database file".into()),
    }
}

#[cfg(feature = "vdb-sqlite")]
fn open_sqlite_readonly(path: &Path) -> Result<SharedDb, String> {
    portage_vdb::SqliteDb::open_readonly(path)
        .map(|db| std::sync::Arc::new(db) as SharedDb)
        .map_err(|e| format!("cannot open the sqlite VDB {}: {e}", path.display()))
}

#[cfg(not(feature = "vdb-sqlite"))]
fn open_sqlite_readonly(_path: &Path) -> Result<SharedDb, String> {
    Err(
        "the sqlite VDB backend is not available: this portuale was built without the \
         vdb-sqlite feature"
            .into(),
    )
}

/// redb allows one process per file. A read-only open succeeds only when
/// nobody holds the file read-write (a helper run by hand, outside `mrg`).
/// Under a running `mrg` the file is held: a helper under `mrg` asks the
/// parent over `PORTUALE_VDB_IPC`, while an operator shell outside it (the
/// variable unset) follows the `<redb path>.ipc` pointer under the trust
/// rules, registering the same `IpcDb` when it is trusted and live.
#[cfg(feature = "vdb-redb")]
fn open_redb_readonly(path: &Path, eroot: &Path) -> Result<SharedDb, String> {
    match portage_vdb::RedbDb::open_readonly(path) {
        Ok(db) => Ok(std::sync::Arc::new(db) as SharedDb),
        Err(e @ portage_vdb::Error::Busy { .. }) => {
            let busy = format!(
                "cannot open the redb VDB {}: it is held open by another process (the mrg that \
             started this helper): {e}; a helper under mrg asks it over the socket named in \
             {}, which is not set here",
                path.display(),
                crate::vdb_ipc::IPC_VAR
            );
            match crate::vdb_ipc::follow_pointer(path, eroot) {
                crate::vdb_ipc::PointerOutcome::Served(db) => Ok(db),
                crate::vdb_ipc::PointerOutcome::Absent => Err(busy),
                crate::vdb_ipc::PointerOutcome::Refused(why) => Err(format!("{busy}\n{why}")),
            }
        }
        Err(e) => Err(format!("cannot open the redb VDB {}: {e}", path.display())),
    }
}

#[cfg(not(feature = "vdb-redb"))]
fn open_redb_readonly(_path: &Path, _eroot: &Path) -> Result<SharedDb, String> {
    Err(
        "the redb VDB backend is not available: this portuale was built without the vdb-redb \
         feature"
            .into(),
    )
}

/// Lexical normalisation (`.` and repeated `/` dropped, trailing `/`
/// ignored, `..` not resolved), then canonical comparison when both exist.
pub(crate) fn same_root(a: &Path, b: &Path) -> bool {
    fn lex(p: &Path) -> Vec<std::path::Component<'_>> {
        p.components()
            .filter(|c| !matches!(c, std::path::Component::CurDir))
            .collect()
    }
    if lex(a) == lex(b) {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

// ---------------------------------------------------------------------
// EAPI-aware atom validation
// ---------------------------------------------------------------------

/// Numeric EAPI for the attribute comparisons, `None` for a missing or
/// unsupported EAPI (which then yields the permissive attribute set).
fn eapi_number(eapi: Option<&str>) -> Option<u32> {
    let eapi = eapi?;
    if !portage_repo::md5_dict::eapi_is_supported(eapi) {
        return None;
    }
    let digits: String = eapi
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// Whether `::repo` atoms are allowed: false for every numbered EAPI, true
/// for the permissive set (so `::repo` is invalid under `EBUILD_PHASE`).
fn eapi_has_repo_deps(eapi: Option<&str>) -> bool {
    eapi_number(eapi).is_none()
}

/// The error for an atom the EAPI-less parse accepted but the `EAPI` forbids,
/// if any.
fn eapi_violation(atom: &portage_dep::Atom, raw: &str, eapi: Option<&str>) -> Option<String> {
    let n = eapi_number(eapi)?;
    let eapi = eapi?;
    // Pre-EAPI-5 slot grammar has no sub-slot and no operator.
    if n < 5 && (atom.slot_operator.is_some() || atom.sub_slot.is_some()) {
        return Some(raw.to_string());
    }
    if atom.slot.is_some() && n < 1 {
        return Some(format!("Slot deps are not allowed in EAPI {eapi}: '{raw}'"));
    }
    if let Some(deps) = atom.use_deps.as_ref().filter(|d| !d.is_empty()) {
        if n < 2 {
            return Some(format!("Use deps are not allowed in EAPI {eapi}: '{raw}'"));
        }
        if n < 4 && deps.iter().any(|d| d.default.is_some()) {
            return Some(format!(
                "Use dep defaults are not allowed in EAPI {eapi}: '{raw}'"
            ));
        }
    }
    if atom.blocker == portage_dep::Blocker::Strong && n < 2 {
        return Some(format!(
            "Strong blocks are not allowed in EAPI {eapi}: '{raw}'"
        ));
    }
    None
}

// ---------------------------------------------------------------------
// QA notices
// ---------------------------------------------------------------------

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The notice goes through the ebuild's own elog machinery when
/// `PORTAGE_BIN_PATH` holds `isolated-functions.sh` (via `bash -c "source
/// ... ; eqawarn '<line>'"`). Otherwise prints ` * <line>` on stderr.
fn eqawarn(lines: &[String]) {
    if let Some(bin) = std::env::var_os("PORTAGE_BIN_PATH").filter(|v| !v.is_empty()) {
        let bin = PathBuf::from(bin);
        let script = bin.join("isolated-functions.sh");
        if script.is_file() {
            let mut cmd = format!("source {} ; ", shell_quote(&script.to_string_lossy()));
            for line in lines {
                cmd.push_str(&format!("eqawarn {} ; ", shell_quote(line)));
            }
            if std::process::Command::new("bash")
                .arg("-c")
                .arg(cmd)
                .status()
                .is_ok()
            {
                return;
            }
        }
    }
    for line in lines {
        eprintln!(" * {line}");
    }
}

// ---------------------------------------------------------------------
// dep_expand (the fall-through path for strings the strict parse rejects)
// ---------------------------------------------------------------------

#[derive(Debug)]
enum ExpandError {
    Invalid,
    Ambiguous(Vec<String>),
    /// The parent pipe failed.
    Internal(String),
}

/// The categories that have `pn` installed under `root`. Also what the
/// parent pipe answers to a `categories` request.
pub(crate) fn installed_categories_of(root: &Path, pn: &str) -> Vec<String> {
    portage_vdb::for_root(root)
        .categories()
        .unwrap_or_default()
        .into_iter()
        .filter(|c| !portage_repo::installed_candidates(root, c, pn).is_empty())
        .collect()
}

/// Whether `raw` parses as an atom with wildcards and `::repo` allowed.
fn parses_as_match_atom(raw: &str) -> bool {
    let options = portage_dep::AtomOptions {
        allow_wildcard: true,
        allow_repo: Some(true),
        ..portage_dep::AtomOptions::default()
    };
    portage_dep::parse_atom_with(raw, &options, "").is_ok()
}

/// What `vardb.match()` does to a string the strict `Atom()` parse rejected:
/// a missing `=` prefix is allowed, and a bare name expands to its installed
/// category; none installed leaves `null/<pn>`, which matches nothing.
fn dep_expand(source: &Lookup, root: &Path, raw: &str) -> Result<String, ExpandError> {
    dep_expand_with(raw, |pn| match source {
        Lookup::Local => Ok(installed_categories_of(root, pn)),
        Lookup::Parent(socket) => {
            crate::vdb_ipc::query_categories(socket, root, pn).map_err(ExpandError::Internal)
        }
    })
}

/// [`dep_expand`] over a caller-supplied category lookup.
fn dep_expand_with(
    raw: &str,
    categories: impl FnOnce(&str) -> Result<Vec<String>, ExpandError>,
) -> Result<String, ExpandError> {
    let orig = raw.strip_prefix('*').unwrap_or(raw);
    if orig.is_empty() {
        return Err(ExpandError::Invalid);
    }
    let has_cat = orig.split(':').next().is_some_and(|s| s.contains('/'));
    let mut candidate = orig.to_string();
    if !has_cat && let Some(i) = orig.find(|c: char| c.is_alphanumeric() || c == '_') {
        candidate = format!("{}null/{}", &orig[..i], &orig[i..]);
    }
    let mut orig_dep = orig.to_string();
    let atom = match portage_dep::parse_atom(&candidate) {
        Some(a) => a,
        None => {
            let with_eq = format!("={candidate}");
            let a = portage_dep::parse_atom(&with_eq).ok_or(ExpandError::Invalid)?;
            candidate = with_eq;
            orig_dep = format!("={orig_dep}");
            a
        }
    };
    if has_cat {
        return Ok(candidate);
    }
    let pn = atom.package;
    let cats = categories(&pn)?;
    match cats.as_slice() {
        [] => Ok(orig_dep.replacen(&pn, &format!("null/{pn}"), 1)),
        [one] => Ok(orig_dep.replacen(&pn, &format!("{one}/{pn}"), 1)),
        many => Err(ExpandError::Ambiguous(
            many.iter().map(|c| format!("{c}/{pn}")).collect(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Command, Output};

    pub(super) fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
    }

    pub(super) fn binary() -> PathBuf {
        crate::self_exe::built_portuale_bin()
    }

    /// One sqlite conversion of the fixture VDB (`copy_all`), owned by
    /// the calling test: the guard outlives the spawned `portageq`.
    pub(super) struct SqliteSeed {
        _guard: portage_util::TempDir,
        path: PathBuf,
    }

    #[cfg(feature = "vdb-sqlite")]
    pub(super) fn sqlite_seed() -> SqliteSeed {
        let guard = portage_util::TempDir::new("portageq_sqlite");
        let path = guard.join("vdb.sqlite");
        let src = portage_vdb::FilesDb::new(&fixtures());
        let dst = portage_vdb::SqliteDb::open(&path).unwrap();
        portage_vdb::copy_all(&src, &dst, false).unwrap();
        SqliteSeed {
            _guard: guard,
            path,
        }
    }

    #[derive(Clone, Copy)]
    pub(super) enum Backend<'a> {
        Files,
        #[cfg(feature = "vdb-sqlite")]
        Sqlite(&'a Path),
    }

    pub(super) fn portageq(backend: Backend<'_>, args: &[&str], env: &[(&str, &str)]) -> Output {
        let fx = fixtures();
        let mut c = Command::new(binary());
        c.arg("portageq")
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("PORTAGE_CONFIGROOT", &fx)
            .env("ROOT", &fx);
        match backend {
            Backend::Files => {}
            #[cfg(feature = "vdb-sqlite")]
            Backend::Sqlite(path) => {
                c.env("PORTUALE_VDB_BACKEND", "sqlite")
                    .env("PORTUALE_VDB_PATH", path)
                    .env("PORTUALE_VDB_ROOT", &fx);
            }
        }
        for (k, v) in env {
            c.env(k, v);
        }
        c.output().expect("portuale portageq spawns")
    }

    /// `(rc, stdout, stderr)`.
    pub(super) type Res = (i32, String, String);

    pub(super) fn res(o: &Output) -> Res {
        (
            o.status.code().unwrap(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    /// Run `<cmd> <fixtures> <atom>` on the files tree and, with the sqlite
    /// feature, on the sqlite conversion; the two must be identical.
    pub(super) fn q(cmd: &str, atom: &str, env: &[(&str, &str)]) -> Res {
        let fx = fixtures();
        let fx = fx.to_str().unwrap();
        let files = res(&portageq(Backend::Files, &[cmd, fx, atom], env));
        #[cfg(feature = "vdb-sqlite")]
        {
            let seed = sqlite_seed();
            let sqlite = res(&portageq(
                Backend::Sqlite(&seed.path),
                &[cmd, fx, atom],
                env,
            ));
            assert_eq!(
                files, sqlite,
                "{cmd} {atom} {env:?}: files vs sqlite differ"
            );
        }
        files
    }

    fn has(atom: &str, env: &[(&str, &str)]) -> i32 {
        let (rc, out, _) = q("has_version", atom, env);
        assert_eq!(out, "", "has_version prints nothing (rule 8)");
        rc
    }

    fn best(atom: &str, env: &[(&str, &str)]) -> String {
        let (rc, out, _) = q("best_version", atom, env);
        assert_eq!(rc, 0, "best_version {atom} exits 0 (rule 9)");
        out
    }

    /// Rule 8: exit 0 when installed, 1 when not, nothing printed.
    #[test]
    fn found_and_not_found() {
        assert_eq!(has("dev-libs/keeper", &[]), 0);
        assert_eq!(has("dev-libs/nonexistent", &[]), 1);
    }

    /// Evidence capture 3; rule 7 (version operators).
    #[test]
    fn versioned_atoms() {
        assert_eq!(has(">=dev-libs/dualslotpkg-1.5", &[]), 0);
        assert_eq!(has(">dev-libs/dualslotpkg-2.0", &[]), 1);
        assert_eq!(has("<dev-libs/dualslotpkg-1", &[]), 1);
        assert_eq!(has("=dev-libs/unmergepkg-1.0", &[]), 0);
        assert_eq!(has("=dev-libs/unmergepkg-3.0", &[]), 1);
        assert_eq!(has("~dev-libs/unmergepkg-2.0", &[]), 0);
        assert_eq!(has("=dev-libs/unmergepkg-1*", &[]), 0);
    }

    /// Evidence capture 4; rule 7 (slot and sub-slot).
    #[test]
    fn slot_atoms() {
        assert_eq!(has("dev-libs/dualslotpkg:1", &[]), 0);
        assert_eq!(has("dev-libs/dualslotpkg:3", &[]), 1);
        assert_eq!(has("dev-libs/r25lib:0/1", &[]), 0);
        assert_eq!(has("dev-libs/r25lib:0/2", &[]), 1);
        assert_eq!(
            best("dev-libs/dualslotpkg:1", &[]),
            "dev-libs/dualslotpkg-1.0\n"
        );
        assert_eq!(
            best("dev-libs/dualslotpkg:2", &[]),
            "dev-libs/dualslotpkg-2.0\n"
        );
    }

    /// Rule 7 (`::repo`, allowed outside a phase).
    #[test]
    fn repo_atoms() {
        assert_eq!(has("dev-libs/newrepopkg::oldrepo", &[]), 0);
        assert_eq!(has("dev-libs/newrepopkg::testrepo", &[]), 1);
        assert_eq!(has("dev-libs/keeper::testrepo", &[]), 0);
    }

    /// Rule 7: `[flag]` / `[-flag]` against the installed package's own `USE`;
    /// a flag outside its `IUSE` never matches.
    #[test]
    fn use_deps_against_installed_use() {
        // infoinstpkg: USE=alpha, IUSE=alpha beta.
        assert_eq!(has("dev-libs/infoinstpkg[alpha]", &[]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[beta]", &[]), 1);
        assert_eq!(has("dev-libs/infoinstpkg[-alpha]", &[]), 1);
        assert_eq!(has("dev-libs/infoinstpkg[-beta]", &[]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[alpha,-beta]", &[]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[nosuchflag]", &[]), 1);
        assert_eq!(has("dev-libs/infoinstpkg[nosuchflag(+)]", &[]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[nosuchflag(-)]", &[]), 1);
    }

    /// Rule 2: `[flag?]` is evaluated against `$USE` only when `USE` is set;
    /// the dropped conditional's flag must still be in the installed `IUSE`.
    #[test]
    fn use_conditionals_follow_the_environment_use() {
        // beta is in IUSE but not enabled.
        assert_eq!(has("dev-libs/infoinstpkg[beta?]", &[("USE", "beta")]), 1);
        assert_eq!(has("dev-libs/infoinstpkg[beta?]", &[("USE", "")]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[beta?]", &[]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[alpha?]", &[("USE", "alpha")]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[!alpha?]", &[("USE", "alpha")]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[!beta?]", &[("USE", "")]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[!alpha?]", &[("USE", "")]), 1);
        assert_eq!(has("dev-libs/infoinstpkg[alpha=]", &[("USE", "alpha")]), 0);
        assert_eq!(has("dev-libs/infoinstpkg[alpha=]", &[("USE", "")]), 1);
        assert_eq!(has("dev-libs/infoinstpkg[beta=]", &[("USE", "")]), 0);
        // Not in the installed IUSE: never matches, set or not.
        assert_eq!(has("dev-libs/infoinstpkg[nosuchflag?]", &[("USE", "")]), 1);
        assert_eq!(has("dev-libs/infoinstpkg[nosuchflag?]", &[]), 1);
        // best_version evaluates the same way.
        assert_eq!(
            best("dev-libs/infoinstpkg[beta?]", &[("USE", "beta")]),
            "\n"
        );
        assert_eq!(
            best("dev-libs/infoinstpkg[beta?]", &[("USE", "")]),
            "dev-libs/infoinstpkg-1.0\n"
        );
    }

    /// Rule 4: strict and unparsable: stderr line, exit 2, no QA notice.
    #[test]
    fn strict_invalid_atom_exits_2() {
        let env = [("EBUILD_PHASE", "setup"), ("EAPI", "8")];
        for cmd in ["has_version", "best_version"] {
            let (rc, out, err) = q(cmd, "garbage-atom", &env);
            assert_eq!(rc, 2, "{cmd}");
            assert_eq!(out, "");
            assert_eq!(err, "ERROR: Invalid atom: 'garbage-atom'\n");
        }
        // Rule 3: with a numbered EAPI, `::repo` is not allowed under strict.
        let (rc, _, err) = q("has_version", "dev-libs/keeper::testrepo", &env);
        assert_eq!(rc, 2);
        assert_eq!(err, "ERROR: Invalid atom: 'dev-libs/keeper::testrepo'\n");
        // ... but is when EAPI is unset (permissive attributes).
        assert_eq!(
            has("dev-libs/keeper::testrepo", &[("EBUILD_PHASE", "setup")]),
            0
        );
    }

    /// Rules 3 and 5: strict, the atom parses without an EAPI but is invalid
    /// for it: a QA notice, and the atom still matches.
    #[test]
    fn strict_eapi_only_invalid_warns_and_still_matches() {
        let env = [("EBUILD_PHASE", "setup"), ("EAPI", "1")];
        let (rc, out, err) = q("has_version", "dev-libs/infoinstpkg[alpha]", &env);
        assert_eq!((rc, out.as_str()), (0, ""));
        assert_eq!(
            err,
            " * QA Notice: has_version: Use deps are not allowed in EAPI 1: \
             'dev-libs/infoinstpkg[alpha]'\n"
        );
        let (rc, out, err) = q("best_version", "dev-libs/infoinstpkg[alpha]", &env);
        assert_eq!((rc, out.as_str()), (0, "dev-libs/infoinstpkg-1.0\n"));
        assert!(err.contains("QA Notice: best_version: Use deps are not allowed in EAPI 1"));
        // A valid atom for the EAPI: no notice.
        let (_, _, err) = q(
            "has_version",
            "dev-libs/infoinstpkg[alpha]",
            &[("EBUILD_PHASE", "setup"), ("EAPI", "8")],
        );
        assert_eq!(err, "");
        // Not strict: EAPI is ignored.
        let (_, _, err) = q(
            "has_version",
            "dev-libs/infoinstpkg[alpha]",
            &[("EAPI", "1")],
        );
        assert_eq!(err, "");
        // Other EAPI rules.
        let a = |s: &str| portage_dep::parse_atom(s).unwrap();
        let v = |s: &str, e: &str| eapi_violation(&a(s), s, Some(e));
        assert_eq!(
            v("dev-libs/x:1", "0").unwrap(),
            "Slot deps are not allowed in EAPI 0: 'dev-libs/x:1'"
        );
        assert!(v("dev-libs/x:1", "1").is_none());
        assert_eq!(v("dev-libs/x:1=", "4").unwrap(), "dev-libs/x:1=");
        assert!(v("dev-libs/x:1=", "5").is_none());
        assert!(v("dev-libs/x[a(+)]", "3").unwrap().contains("defaults"));
        assert!(v("dev-libs/x[a(+)]", "4").is_none());
        assert!(v("!!dev-libs/x", "1").unwrap().contains("Strong blocks"));
        assert!(v("!!dev-libs/x", "2").is_none());
        assert!(eapi_violation(&a("dev-libs/x[a]"), "dev-libs/x[a]", None).is_none());
        assert!(v("dev-libs/x[a]", "no-such-eapi").is_none());
    }

    /// The QA notice goes through `$PORTAGE_BIN_PATH/isolated-functions.sh`.
    #[test]
    fn qa_notice_goes_through_isolated_functions_eqawarn() {
        let tmp = portage_util::TempDir::new("portageq_eqawarn");
        std::fs::write(
            tmp.join("isolated-functions.sh"),
            "eqawarn() { echo \"EQAWARN[$*]\" >&2; }\n",
        )
        .unwrap();
        let bin = tmp.to_str().unwrap();
        let (rc, _, err) = q(
            "has_version",
            "dev-libs/infoinstpkg[alpha]",
            &[
                ("EBUILD_PHASE", "setup"),
                ("EAPI", "1"),
                ("PORTAGE_BIN_PATH", bin),
            ],
        );
        assert_eq!(rc, 0);
        assert_eq!(
            err,
            "EQAWARN[QA Notice: has_version: Use deps are not allowed in EAPI 1: \
             'dev-libs/infoinstpkg[alpha]']\n"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Rule 6: not strict, a bare name expands to its installed category and
    /// a missing `=` is tolerated; unknown names do not match (exit 1).
    #[test]
    fn non_strict_bare_names_expand() {
        let (rc, out, err) = q("has_version", "garbage-atom", &[]);
        assert_eq!((rc, out.as_str(), err.as_str()), (1, "", ""));
        assert_eq!(has("keeper", &[]), 0);
        assert_eq!(best("keeper", &[]), "dev-libs/keeper-1.0\n");
        assert_eq!(best("unmergepkg", &[]), "dev-libs/unmergepkg-2.0\n");
        assert_eq!(has("dev-libs/unmergepkg-1.0", &[]), 0);
        assert_eq!(has("dev-libs/unmergepkg-3.0", &[]), 1);
        assert_eq!(best("virtual/libc-1.0", &[]), "virtual/libc-1.0\n");
    }

    /// Rule 6: not strict, a malformed atom: `has_version` prints
    /// `ERROR: Invalid atom` and exits 2; `best_version` exits 1 (Portage
    /// dies with a traceback; same ERROR line here, no traceback).
    #[test]
    fn non_strict_malformed_atom() {
        for atom in ["dev-libs/keeper[", "=dev-libs/keeper", "dev-libs/keeper:"] {
            let (rc, out, err) = q("has_version", atom, &[]);
            assert_eq!(rc, 2, "has_version {atom}");
            assert_eq!(out, "");
            assert_eq!(err, format!("ERROR: Invalid atom: '{atom}'\n"));
            let (rc, out, err) = q("best_version", atom, &[]);
            assert_eq!(rc, 1, "best_version {atom}");
            assert_eq!(out, "");
            assert_eq!(err, format!("ERROR: Invalid atom: '{atom}'\n"));
        }
    }

    /// Rule 9: `best_version` prints the highest matching `cat/pf`.
    #[test]
    fn best_version_prints_the_highest_match() {
        assert_eq!(
            best("dev-libs/unmergepkg", &[]),
            "dev-libs/unmergepkg-2.0\n"
        );
        assert_eq!(
            best("dev-libs/dualslotpkg", &[]),
            "dev-libs/dualslotpkg-2.0\n"
        );
        assert_eq!(
            best("<dev-libs/unmergepkg-2", &[]),
            "dev-libs/unmergepkg-1.0\n"
        );
        assert_eq!(best("dev-libs/blk0y", &[]), "dev-libs/blk0y-3\n");
    }

    /// Evidence capture 12; rule 9: nothing matches: an empty line, exit 0.
    #[test]
    fn best_version_no_match_prints_an_empty_line() {
        let (rc, out, err) = q("best_version", "dev-libs/nonexistent", &[]);
        assert_eq!((rc, out.as_str(), err.as_str()), (0, "\n", ""));
    }

    /// Rules 1 and 10: fewer than two arguments is exit 3 with the usage line.
    #[test]
    fn insufficient_parameters() {
        let fx = fixtures();
        for cmd in ["has_version", "best_version"] {
            for args in [vec![cmd], vec![cmd, fx.to_str().unwrap()]] {
                let (rc, out, err) = res(&portageq(Backend::Files, &args, &[]));
                assert_eq!(rc, 3, "{args:?}");
                assert_eq!(out, "ERROR: insufficient parameters!\n");
                assert_eq!(err, "");
            }
        }
    }

    /// Other portageq commands are refused by name; a bad <eroot> is the
    /// `Not a directory` usage error (exit 64).
    #[test]
    fn unknown_command_and_bad_eroot() {
        let (rc, out, err) = res(&portageq(Backend::Files, &["nosuchcommand", "/"], &[]));
        assert_eq!(rc, 1);
        assert_eq!(out, "");
        assert_eq!(err, "unknown command: nosuchcommand (see --help)\n");
        let (rc, out, err) = res(&portageq(
            Backend::Files,
            &["has_version", "/no/such/dir", "dev-libs/keeper"],
            &[],
        ));
        assert_eq!(rc, 64);
        assert_eq!(out, "");
        assert!(
            err.starts_with("Not a directory: '/no/such/dir'\n"),
            "{err}"
        );
    }

    /// `argv[0] == "portageq"` runs the applet (symlink beside the binary).
    #[cfg(unix)]
    #[test]
    fn argv0_dispatch() {
        let tmp = portage_util::TempDir::new("portageq_argv0");
        let link = tmp.join("portageq");
        std::os::unix::fs::symlink(binary(), &link).unwrap();
        let fx = fixtures();
        let o = Command::new(&link)
            .args(["best_version", fx.to_str().unwrap(), "dev-libs/keeper"])
            .env("ROOT", &fx)
            .output()
            .unwrap();
        assert_eq!(
            res(&o),
            (0, "dev-libs/keeper-1.0\n".to_string(), String::new())
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The database belongs to one root (`PORTUALE_VDB_ROOT`): any other
    /// <eroot> uses the files layout. An empty database for the matching root
    /// answers "nothing installed", proving it is the one opened.
    #[cfg(feature = "vdb-sqlite")]
    #[test]
    fn database_is_used_only_for_its_own_root() {
        let tmp = portage_util::TempDir::new("portageq_root");
        let empty = tmp.join("empty.sqlite");
        portage_vdb::SqliteDb::open(&empty).unwrap();
        let fx = fixtures();
        let fxs = fx.to_str().unwrap();
        let run = |db_root: Option<&str>| {
            let mut env = vec![
                ("PORTUALE_VDB_BACKEND", "sqlite"),
                ("PORTUALE_VDB_PATH", empty.to_str().unwrap()),
            ];
            if let Some(r) = db_root {
                env.push(("PORTUALE_VDB_ROOT", r));
            }
            res(&portageq(
                Backend::Files,
                &["has_version", fxs, "dev-libs/keeper"],
                &env,
            ))
            .0
        };
        // Same root (also spelled with a trailing slash): the empty db.
        assert_eq!(run(Some(fxs)), 1);
        assert_eq!(run(Some(&format!("{fxs}/"))), 1);
        // Another root: the files tree of <eroot>.
        assert_eq!(run(Some("/some/other/root")), 0);
        // No root named: the database applies to the given <eroot>.
        assert_eq!(run(None), 1);
        // A missing or unusable database is an internal error, not "not
        // installed".
        let (rc, _, err) = res(&portageq(
            Backend::Files,
            &["has_version", fxs, "dev-libs/keeper"],
            &[
                ("PORTUALE_VDB_BACKEND", "sqlite"),
                (
                    "PORTUALE_VDB_PATH",
                    tmp.join("missing.sqlite").to_str().unwrap(),
                ),
            ],
        ));
        assert_eq!(rc, 4);
        assert!(err.contains("cannot open the sqlite VDB"), "{err}");
        let (rc, _, err) = res(&portageq(
            Backend::Files,
            &["has_version", fxs, "dev-libs/keeper"],
            &[
                ("PORTUALE_VDB_BACKEND", "redb"),
                ("PORTUALE_VDB_PATH", "/x"),
            ],
        ));
        assert_eq!(rc, 4);
        assert!(err.contains("redb"), "{err}");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// A redb database nobody holds is read directly; one held without
    /// `PORTUALE_VDB_IPC` is a clean exit 4 naming the missing variable.
    #[cfg(feature = "vdb-redb")]
    #[test]
    fn redb_is_read_when_free_and_exit_4_when_held() {
        let tmp = portage_util::TempDir::new("portageq_redb");
        let path = tmp.join("vdb.redb");
        let fx = fixtures();
        let fxs = fx.to_str().unwrap();
        {
            let src = portage_vdb::FilesDb::new(&fx);
            let dst = portage_vdb::RedbDb::open(&path).unwrap();
            portage_vdb::copy_all(&src, &dst, false).unwrap();
        }
        let env = [
            ("PORTUALE_VDB_BACKEND", "redb"),
            ("PORTUALE_VDB_PATH", path.to_str().unwrap()),
            ("PORTUALE_VDB_ROOT", fxs),
        ];
        let ask = |atom: &str| res(&portageq(Backend::Files, &["has_version", fxs, atom], &env));
        let files = res(&portageq(
            Backend::Files,
            &["has_version", fxs, "dev-libs/keeper"],
            &[],
        ));
        // Free: the same answer as the files layout, for a hit and a miss.
        assert_eq!(ask("dev-libs/keeper"), files);
        assert_eq!(ask("dev-libs/not-installed-at-all").0, 1);
        // Held (read-write, like mrg): exit 4 naming the pipe variable.
        let held = portage_vdb::RedbDb::open(&path).unwrap();
        let (rc, _, err) = ask("dev-libs/keeper");
        assert_eq!(rc, 4, "{err}");
        assert!(
            err.contains("already open") && err.contains("PORTUALE_VDB_IPC"),
            "{err}"
        );
        drop(held);
        assert_eq!(ask("dev-libs/keeper"), files);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// The 35 user-facing commands of Portage's `bin/portageq` (its `def`
    /// names, minus `usage` and `main`).
    const THE_35: &str = "has_version best_version mass_best_version jobs metadata contents \
        owners is_protected filter_protected best_visible mass_best_visible all_best_visible \
        match expand_virtual vdb_path gentoo_mirrors repositories_configuration repos_config \
        portdir config_protect config_protect_mask portdir_overlay pkgdir distdir colormap \
        envvar get_repos master_repositories master_repos get_repo_path available_eclasses \
        eclass_path license_path list_preserved_libs pquery";

    /// Source: Portage `bin/portageq` (its commands are the module-level
    /// `def`s taking `argv`, `_argv`, or `pquery`'s parsed options). Every
    /// name must be dispatched.
    #[test]
    fn every_portageq_command_is_dispatched() {
        let names: Vec<&str> = THE_35.split_whitespace().collect();
        assert_eq!(names.len(), 35);
        let table: Vec<&str> = COMMANDS.iter().map(|r| r.name).collect();
        assert_eq!(table, names, "the dispatch table is the 35 names, in order");
        for r in COMMANDS {
            assert!(r.handler.is_some(), "{} is not written yet", r.name);
        }
        // Side check against the checkout, when present.
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../3rdparty/portage/bin/portageq");
        let Ok(text) = std::fs::read_to_string(&src) else {
            eprintln!("note: {} missing, side check skipped", src.display());
            return;
        };
        let mut defs: Vec<&str> = text
            .lines()
            .filter_map(|l| l.strip_prefix("    def "))
            .filter_map(|l| {
                let (name, rest) = l.split_once('(')?;
                (rest.starts_with("argv):")
                    || rest.starts_with("_argv):")
                    || rest.starts_with("parser, opts, args):"))
                .then_some(name)
            })
            .filter(|n| !matches!(*n, "usage" | "main"))
            .collect();
        let mut want = names.clone();
        defs.sort_unstable();
        want.sort_unstable();
        assert_eq!(defs, want, "Portage's command set moved");
    }

    /// Source: Portage `main` (`-h/--help` prints usage, exit 0).
    #[test]
    fn usage_lists_every_command() {
        let (rc, out, _) = res(&portageq(Backend::Files, &["--help"], &[]));
        assert_eq!(rc, 0);
        for n in THE_35.split_whitespace() {
            assert!(out.split_whitespace().any(|w| w == n), "{n} missing: {out}");
        }
    }

    /// Owner decision 2026-12-01 (Wave 0 exit gate): `--version` prints
    /// portuale's own text, not Portage's.
    #[test]
    fn version_prints_the_decided_text() {
        let (rc, out, err) = res(&portageq(Backend::Files, &["--version"], &[]));
        assert_eq!(rc, 0);
        assert_eq!(
            out,
            format!(
                "portuale {} (portageq-compatible)\n",
                env!("CARGO_PKG_VERSION")
            )
        );
        assert_eq!(err, "");
    }

    /// Portage's `uses_eroot` is not set on `envvar`: its first argument
    /// is a variable name, not a directory.
    #[test]
    fn envvar_does_not_check_its_first_argument_as_a_directory() {
        let (_, _, err) = res(&portageq(Backend::Files, &["envvar", "PKGDIR"], &[]));
        assert!(!err.contains("Not a directory"), "{err}");
    }

    #[test]
    fn dep_expand_with_expands_bare_names_by_category() {
        let one = |_: &str| Ok(vec!["dev-libs".to_string()]);
        assert_eq!(dep_expand_with("a", one).unwrap(), "dev-libs/a");
        let none = |_: &str| Ok(Vec::new());
        assert_eq!(dep_expand_with("a", none).unwrap(), "null/a");
        let many = |_: &str| Ok(vec!["dev-libs".to_string(), "app-misc".to_string()]);
        assert!(matches!(
            dep_expand_with("a", many),
            Err(ExpandError::Ambiguous(_))
        ));
    }

    #[test]
    fn same_root_compares_spellings() {
        assert!(same_root(Path::new("/a/b"), Path::new("/a/b/")));
        assert!(same_root(Path::new("/a/./b"), Path::new("/a/b")));
        assert!(!same_root(Path::new("/a/b"), Path::new("/a/c")));
        assert!(same_root(Path::new("/"), Path::new("//")));
    }

    /// Optional: the same queries against Portage's own `bin/portageq`
    /// (`PORTUALE_COMPARE_PORTAGEQ=1`; needs the `3rdparty/portage` checkout).
    #[test]
    fn matches_portageq_on_the_fixture_root() {
        if std::env::var_os("PORTUALE_COMPARE_PORTAGEQ").as_deref() != Some("1".as_ref()) {
            eprintln!(
                "skipped: set PORTUALE_COMPARE_PORTAGEQ=1 to compare with Portage's portageq"
            );
            return;
        }
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../3rdparty/portage");
        let fx = fixtures().canonicalize().unwrap();
        let fxs = fx.to_str().unwrap();
        type Case<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);
        let cases: &[Case] = &[
            ("has_version", "dev-libs/keeper", &[]),
            ("has_version", "dev-libs/nonexistent", &[]),
            ("has_version", ">=dev-libs/dualslotpkg-1.5", &[]),
            ("has_version", "dev-libs/dualslotpkg:3", &[]),
            ("has_version", "dev-libs/r25lib:0/1", &[]),
            ("has_version", "dev-libs/newrepopkg::oldrepo", &[]),
            ("has_version", "dev-libs/newrepopkg::testrepo", &[]),
            ("has_version", "dev-libs/infoinstpkg[alpha]", &[]),
            ("has_version", "dev-libs/infoinstpkg[-alpha]", &[]),
            (
                "has_version",
                "dev-libs/infoinstpkg[beta?]",
                &[("USE", "beta")],
            ),
            ("has_version", "dev-libs/infoinstpkg[beta?]", &[("USE", "")]),
            (
                "has_version",
                "dev-libs/infoinstpkg[nosuchflag?]",
                &[("USE", "")],
            ),
            (
                "has_version",
                "dev-libs/infoinstpkg[alpha=]",
                &[("USE", "")],
            ),
            ("has_version", "garbage-atom", &[]),
            ("has_version", "keeper", &[]),
            ("has_version", "dev-libs/unmergepkg-1.0", &[]),
            ("has_version", "dev-libs/keeper[", &[]),
            ("best_version", "dev-libs/unmergepkg", &[]),
            ("best_version", "dev-libs/dualslotpkg:1", &[]),
            ("best_version", "dev-libs/nonexistent", &[]),
            ("best_version", "keeper", &[]),
            (
                "has_version",
                "garbage-atom",
                &[("EBUILD_PHASE", "setup"), ("EAPI", "8")],
            ),
            (
                "has_version",
                "dev-libs/keeper::testrepo",
                &[("EBUILD_PHASE", "setup"), ("EAPI", "8")],
            ),
        ];
        for (cmd, atom, env) in cases {
            let mut c = Command::new("python3");
            c.arg(checkout.join("bin/portageq"))
                .args([cmd, fxs, atom])
                .env("PYTHONPATH", checkout.join("lib"))
                .env("PORTAGE_CONFIGROOT", &fx)
                .env("ROOT", &fx)
                .env_remove("USE")
                .env_remove("EBUILD_PHASE")
                .env_remove("EAPI");
            for (k, v) in *env {
                c.env(k, v);
            }
            if env.iter().any(|(k, _)| *k == "EBUILD_PHASE") {
                c.env("PORTAGE_BIN_PATH", checkout.join("bin"));
            }
            let real = c.output().expect("python3 portageq spawns");
            let ours = portageq(Backend::Files, &[cmd, fxs, atom], env);
            assert_eq!(
                real.status.code(),
                ours.status.code(),
                "{cmd} {atom} {env:?}: exit code"
            );
            assert_eq!(
                String::from_utf8_lossy(&real.stdout),
                String::from_utf8_lossy(&ours.stdout),
                "{cmd} {atom} {env:?}: stdout"
            );
        }
    }
}
