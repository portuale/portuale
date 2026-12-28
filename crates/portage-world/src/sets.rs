//! Package-set definitions and expansion: the sets named in `world_sets`,
//! the command line and `--list-sets`.
//!
//! Definitions come from the built-in `portage.conf`, every file under
//! `<EPREFIX>/usr/share/portage/config/sets` (package-provided sets), and
//! `<config-root>/etc/portage/sets.conf`. Supported classes: `StaticFileSet`
//! (`filename`, or `directory` + `multiset`), `DummyPackageSet` (`packages`),
//! `WorldSelectedSet` and friends, `EverythingSet` (`@installed`),
//! `ProfilePackageSet` (`@profile`) and `PackagesSystemSet` (`@system`). Sets
//! computed from the installed packages and the repositories: `VariableSet`
//! (`@live-rebuild`, `@rust-rebuild`, … installed metadata only), `OwnerSet`
//! (`@module-rebuild`, `@x11-module-rebuild`), `ChangedDepsSet`,
//! `RebuiltBinaries`, `PreservedLibraryConsumerSet` (`@preserved-rebuild`),
//! `UnavailableSet`, `DowngradeSet` and `SubslotChangedSet`. A set of any
//! other class (`@security`) depends on state that is not read; expanding it
//! is an error.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use portage_dep::{AtomEapi, AtomOptions, Blocker, parse_atom_with};
use portage_profile::Config;
use portage_repo::{Candidate, RepoConfig};

/// The built-in set definitions, used as the base when the host has no
/// `usr/share/portage/config/sets/portage.conf`.
const BUILTIN_SETS_CONF: &str = include_str!("../../../cnf/sets/portage.conf");

/// Portage `ValidAtomValidator(atom, allow_repo=True)` for the world file and
/// set files: no wildcard, no blocker, no build-id; repo and use deps allowed.
/// Portage: env/validators.py, ValidAtomValidator
pub fn is_valid_set_atom(atom: &str) -> bool {
    let opts = AtomOptions {
        eapi: AtomEapi::None,
        allow_wildcard: false,
        allow_repo: Some(true),
        allow_build_id: Some(false),
    };
    match parse_atom_with(atom, &opts, "") {
        Ok(atom) => atom.blocker == Blocker::None,
        Err(_) => false,
    }
}

enum SetDef {
    /// One file: its lines are atoms or `@set` references.
    File(PathBuf),
    /// A directory of files, one set per file name.
    Dir(PathBuf),
    /// The `packages =` list, atoms or `@set` references.
    Packages(Vec<String>),
    /// The `world` file, the sets named in `world_sets`, or both.
    Selected {
        packages: bool,
        sets: bool,
    },
    Installed,
    /// Installed packages whose `variable` holds an include (and no
    /// exclude); for a `*DEPEND` variable the flattened atoms are compared.
    Variable(VariableSet),
    /// Installed packages owning a file under one of `files` (globs, below
    /// the root) and none of `exclude`.
    Owner {
        files: Vec<String>,
        exclude: Vec<String>,
    },
    /// Installed packages whose `RDEPEND`/`PDEPEND` differ from their ebuild's.
    ChangedDeps,
    /// Installed packages still linking against a preserved library.
    PreservedRebuild,
    /// Installed slots whose local binary package of the same version was
    /// built at another time.
    RebuiltBinaries,
    /// Installed slots with no visible ebuild.
    Unavailable,
    /// Installed slots whose best visible ebuild is older.
    Downgrade,
    /// Installed slots whose best visible ebuild has another sub-slot.
    SubslotChanged,
    /// `@profile`: the profile's `profile-set` `packages` lines.
    Profile,
    /// `@system`: the `*` lines of the profile's `packages` files.
    System,
    Unsupported(String),
}

struct VariableSet {
    variable: String,
    includes: Vec<String>,
    excludes: Vec<String>,
    excludes_output: Vec<String>,
}

struct SetEntry {
    def: SetDef,
    world_candidate: bool,
}

/// The result of expanding one set: its atoms in order, plus file-set
/// validation failures (`<path>: Validation failed at line: N, data X`).
#[derive(Debug, Default)]
pub struct ExpandedSet {
    pub atoms: Vec<String>,
    pub errors: Vec<String>,
}

/// Why a set could not be expanded. Whoever decides what to keep or remove
/// must stop on it: the set may protect any package.
#[derive(Debug, PartialEq, Eq)]
pub enum SetError {
    /// No definition and no set file has this name.
    Missing(String),
    /// The set exists but its members cannot be read.
    Unreadable(String),
    /// The set's class is not implemented.
    Unsupported { name: String, class: String },
}

impl std::fmt::Display for SetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(name) => write!(f, "set '{name}' not found"),
            Self::Unreadable(why) => f.write_str(why),
            Self::Unsupported { name, class } => {
                write!(f, "set '{name}' (class {class}) is not supported")
            }
        }
    }
}

impl std::error::Error for SetError {}

/// `reading <path>: <io error>` for a store that could not be read.
pub fn world_read_error(e: portage_vdb::Error) -> String {
    match e {
        portage_vdb::Error::Io { path, source } => {
            format!("reading {}: {source}", path.display())
        }
        e => e.to_string(),
    }
}

fn unreadable(e: portage_vdb::Error) -> SetError {
    SetError::Unreadable(world_read_error(e))
}

/// One set's own lines, atoms and `@set` references, without the members of
/// the sets it names.
#[derive(Debug, Default)]
pub struct SetMembers {
    pub lines: Vec<String>,
    pub errors: Vec<String>,
}

impl From<Vec<String>> for SetMembers {
    fn from(lines: Vec<String>) -> Self {
        Self {
            lines,
            errors: Vec::new(),
        }
    }
}

pub struct SetResolver<'a> {
    root: &'a Path,
    repos: &'a [RepoConfig],
    config: &'a Config,
    config_root: &'a Path,
    defs: HashMap<String, SetEntry>,
    /// The first place with set definitions that could not be read.
    unread: Option<String>,
}

impl<'a> SetResolver<'a> {
    pub fn new(
        root: &'a Path,
        config_root: &'a Path,
        repos: &'a [RepoConfig],
        config: &'a Config,
    ) -> Self {
        Self::with_default_config(root, config_root, repos, config, None)
    }

    /// [`SetResolver::new`] with the built-in `portage.conf` text supplied by
    /// the caller instead of the compiled-in copy.
    pub fn with_default_config(
        root: &'a Path,
        config_root: &'a Path,
        repos: &'a [RepoConfig],
        config: &'a Config,
        default_conf: Option<&str>,
    ) -> Self {
        let (defs, unread) = load_entries(config_root, default_conf);
        Self {
            root,
            repos,
            config,
            config_root,
            defs,
            unread,
        }
    }

    /// Whether `name` is a set that Portage records in `world_sets` when
    /// given directly (`world-candidate`, excluding `world` and `selected`).
    pub fn world_candidate(&self, name: &str) -> bool {
        if name == "world" || name == "selected" {
            return false;
        }
        if let Some(entry) = self.defs.get(name) {
            return !matches!(entry.def, SetDef::Dir(_)) && entry.world_candidate;
        }
        self.defs.values().any(|entry| match &entry.def {
            SetDef::Dir(dir) => entry.world_candidate && dir.join(name).is_file(),
            _ => false,
        })
    }

    /// Expands `name` (no `@`) into its atoms in order, following nested
    /// `@set` references once each.
    ///
    /// # Errors
    /// The set or a nested one is not defined, readable or supported.
    pub fn expand_set(&self, name: &str) -> Result<ExpandedSet, SetError> {
        let mut out = ExpandedSet::default();
        self.expand_into(name, &mut HashSet::new(), &mut out)?;
        Ok(out)
    }

    fn expand_into(
        &self,
        name: &str,
        seen: &mut HashSet<String>,
        out: &mut ExpandedSet,
    ) -> Result<(), SetError> {
        if !seen.insert(name.to_string()) {
            return Ok(());
        }
        let members = self.members(name)?;
        out.errors.extend(members.errors);
        for line in members.lines {
            match line.strip_prefix('@') {
                Some(nested) => {
                    self.expand_into(nested, seen, out).map_err(|e| match e {
                        // `selected` only repeats the names of `world_sets`.
                        SetError::Missing(gone) if !self.lists_world_sets(name) => {
                            SetError::Unreadable(format!(
                                "set '{name}' names a set that does not exist: '{gone}'"
                            ))
                        }
                        e => e,
                    })?;
                }
                None => out.atoms.push(line),
            }
        }
        Ok(())
    }

    /// The lines of set `name` (no `@`) itself; nested sets stay references.
    ///
    /// # Errors
    /// The set is not defined, readable or supported.
    pub fn members(&self, name: &str) -> Result<SetMembers, SetError> {
        let lines = match self.defs.get(name).map(|entry| &entry.def) {
            Some(SetDef::File(p)) => return file_members(name, p),
            // Not a section of its own: a file in a `multiset` directory.
            Some(SetDef::Dir(_)) | None => {
                let file = self.multiset_file(name)?;
                return file_members(name, &file.ok_or_else(|| self.not_found(name))?);
            }
            Some(SetDef::Unsupported(class)) => {
                return Err(SetError::Unsupported {
                    name: name.to_string(),
                    class: class.clone(),
                });
            }
            Some(SetDef::Packages(p)) => p.clone(),
            Some(SetDef::Selected { packages, sets }) => self.selected(*packages, *sets)?,
            Some(SetDef::Installed) => sorted(
                portage_repo::all_installed_packages(self.root)
                    .iter()
                    .map(|p| format!("{}/{}:{}", p.category, p.package, p.slot)),
            ),
            Some(SetDef::Variable(v)) => self.variable_set(v),
            Some(SetDef::Owner { files, exclude }) => self.owner_set(files, exclude)?,
            Some(SetDef::PreservedRebuild) => {
                portage_repo::preserved_rebuild_atoms(self.root).map_err(SetError::Unreadable)?
            }
            Some(SetDef::RebuiltBinaries) => self.rebuilt_binaries(),
            Some(SetDef::ChangedDeps) => self.changed_deps(),
            Some(SetDef::Unavailable) => self.installed_slots(|_, best| best.is_none()),
            Some(SetDef::Downgrade) => self.installed_slots(|p, best| {
                best.is_some_and(|b| crate::version_cmp(&p.version, &b.version).is_gt())
            }),
            Some(SetDef::SubslotChanged) => self.installed_slots(|p, best| {
                let pf = format!("{}-{}", p.package, p.version);
                let slot = portage_repo::vdb_entry_slot(self.root, &p.category, &pf);
                let sub = slot.split_once('/').map_or(slot.as_str(), |(_, s)| s);
                best.is_some_and(|b| sub != b.sub_slot)
            }),
            Some(SetDef::Profile) => sorted(self.config.profile_packages.iter().cloned()),
            Some(SetDef::System) => sorted(self.config.system_packages.iter().cloned()),
        };
        Ok(lines.into())
    }

    fn lists_world_sets(&self, name: &str) -> bool {
        self.defs
            .get(name)
            .is_some_and(|entry| matches!(entry.def, SetDef::Selected { .. }))
    }

    /// The error for an undefined set: it may be defined where nobody could look.
    fn not_found(&self, name: &str) -> SetError {
        match &self.unread {
            Some(why) => SetError::Unreadable(why.clone()),
            None => SetError::Missing(name.to_string()),
        }
    }

    /// The file of set `name` in a `multiset` directory.
    fn multiset_file(&self, name: &str) -> Result<Option<PathBuf>, SetError> {
        for entry in self.defs.values() {
            let SetDef::Dir(dir) = &entry.def else {
                continue;
            };
            let path = dir.join(name);
            match std::fs::metadata(&path) {
                Ok(found) if found.is_file() => return Ok(Some(path)),
                Err(e) if !is_absent(&e) => {
                    return Err(SetError::Unreadable(cannot_read(&path, &e)));
                }
                _ => {}
            }
        }
        Ok(None)
    }

    /// The valid atoms of the `world` file, then the `world_sets` names. A bad
    /// world line is dropped silently, as in Portage.
    fn selected(&self, packages: bool, sets: bool) -> Result<Vec<String>, SetError> {
        let db = portage_vdb::for_root(self.root);
        let mut lines = Vec::new();
        if packages {
            lines = db.world().map_err(unreadable)?.atoms;
            lines.retain(|a| is_valid_set_atom(a));
        }
        if sets {
            let names = db.world_sets().map_err(unreadable)?.sets;
            lines.extend(
                names
                    .iter()
                    .map(|s| format!("@{}", s.trim_start_matches('@'))),
            );
        }
        Ok(lines)
    }
}

fn sorted(atoms: impl Iterator<Item = String>) -> Vec<String> {
    atoms.collect::<BTreeSet<_>>().into_iter().collect()
}

impl SetResolver<'_> {
    /// `cat/pkg:slot` of every installed package for which `keep` holds,
    /// given the best visible ebuild of the same slot.
    fn installed_slots(
        &self,
        keep: impl Fn(&portage_repo::InstalledPackage, Option<&Candidate>) -> bool,
    ) -> Vec<String> {
        let mut out = Vec::new();
        for p in portage_repo::all_installed_packages(self.root).iter() {
            let slot = p.slot.split('/').next().unwrap_or_default();
            let best = portage_repo::list_candidates(self.repos, &p.category, &p.package)
                .ok()
                .and_then(|all| {
                    all.iter()
                        .filter(|c| {
                            c.slot == slot
                                && portage_repo::is_visible(c, &p.category, &p.package, self.config)
                        })
                        .max_by(|a, b| crate::rank(a, true, b, true))
                        .cloned()
                });
            if keep(p, best.as_ref()) {
                out.push(format!("{}/{}:{slot}", p.category, p.package));
            }
        }
        out
    }

    /// `OwnerSet.mapPathsToAtoms`: the `cat/pkg:slot` of every package whose
    /// `CONTENTS` lists a path matching `files`, minus the packages that also
    /// own a path matching `exclude`. Globs expand below the root.
    // Portage: _sets/dbapi.py, OwnerSet.mapPathsToAtoms
    fn owner_set(&self, files: &[String], exclude: &[String]) -> Result<Vec<String>, SetError> {
        let paths = self.expand_globs(files);
        let excluded = self.expand_globs(exclude);
        let all: Vec<&[u8]> = paths
            .iter()
            .chain(&excluded)
            .map(|p| p.as_bytes())
            .collect();
        let owners = portage_vdb::for_root(self.root)
            .owners(&all)
            .map_err(unreadable)?;
        let mut atoms = BTreeSet::new();
        let mut out_atoms = BTreeSet::new();
        for (path, key) in owners {
            let Some((package, _)) = portage_repo::split_pf(&key.pf) else {
                continue;
            };
            let slot = portage_repo::vdb_entry_slot(self.root, &key.category, &key.pf);
            let slot = slot.split('/').next().unwrap_or("0");
            let atom = format!("{}/{package}:{slot}", key.category);
            let path = String::from_utf8_lossy(&path)
                .trim_start_matches('/')
                .to_string();
            if excluded.iter().any(|e| e.trim_start_matches('/') == path) {
                out_atoms.insert(atom.clone());
            }
            atoms.insert(atom);
        }
        Ok(atoms.difference(&out_atoms).cloned().collect())
    }

    /// Each pattern (a path below the root, `*` and `?` allowed) expanded to
    /// the paths that exist, with a leading `/` and without the root.
    fn expand_globs(&self, patterns: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        for p in patterns {
            let full = self.root.join(p.trim_start_matches('/'));
            let Some(full) = full.to_str() else { continue };
            for hit in glob::glob(full).into_iter().flatten().flatten() {
                if let Ok(rel) = hit.strip_prefix(self.root) {
                    out.push(format!("/{}", rel.display()));
                }
            }
        }
        out
    }

    /// `=cat/pkg-ver` of every installed package whose run-time dependency
    /// strings differ from its ebuild's (see
    /// [`portage_repo::installed_deps_changed`]).
    ///
    /// Not `ChangedDepsSet.load` itself: that wraps `strip_slots`, which
    /// returns `None`, in the comparison, so Portage's set is always empty
    /// (`LLM/portage-quirks.md`). This is the set the class means to build.
    // Portage: _sets/dbapi.py, ChangedDepsSet.load
    fn changed_deps(&self) -> Vec<String> {
        let categories = portage_repo::Categories::load(self.repos, self.config_root);
        let gate = portage_repo::CategoryGate::new(self.repos, &categories, self.config_root);
        portage_repo::all_installed_packages(self.root)
            .iter()
            .filter(|p| {
                portage_repo::installed_deps_changed(
                    self.root,
                    (&p.category, &p.package, &p.version),
                    gate,
                )
            })
            .map(|p| format!("={}/{}-{}", p.category, p.package, p.version))
            .collect()
    }

    /// `cat/pkg:slot` of each installed package for which `$PKGDIR` holds a
    /// binary of the same version with a non-zero `BUILD_TIME` that differs
    /// from the installed one (the newest such binary when several exist).
    /// Only the local `$PKGDIR` is read.
    // Portage: _sets/dbapi.py, RebuiltBinaries._filter
    fn rebuilt_binaries(&self) -> Vec<String> {
        let index = portage_repo::build_local_binpkg_index(self.config);
        let db = portage_vdb::for_root(self.root);
        let mut out = Vec::new();
        for p in portage_repo::all_installed_packages(self.root).iter() {
            let bin_time = portage_repo::list_binary_candidates(&index, &p.category, &p.package)
                .iter()
                .filter(|c| c.version == p.version)
                .filter_map(|c| c.build_time)
                .max()
                .unwrap_or(0);
            if bin_time == 0 {
                continue;
            }
            let key =
                portage_vdb::EntryKey::new(&p.category, format!("{}-{}", p.package, p.version));
            let installed = db
                .aux_get(&key, "BUILD_TIME")
                .ok()
                .flatten()
                .and_then(|t| t.trim().parse::<i64>().ok());
            if installed != Some(bin_time) {
                let slot = p.slot.split('/').next().unwrap_or("0");
                out.push(format!("{}/{}:{slot}", p.category, p.package));
            }
        }
        out
    }

    fn variable_set(&self, v: &VariableSet) -> Vec<String> {
        let db = portage_vdb::for_root(self.root);
        let mut out = Vec::new();
        for p in portage_repo::all_installed_packages(self.root).iter() {
            let key =
                portage_vdb::EntryKey::new(&p.category, format!("{}-{}", p.package, p.version));
            let read = |name: &str| db.aux_get(&key, name).ok().flatten().unwrap_or_default();
            let slot = p.slot.split('/').next().unwrap_or_default();
            let cp = format!("{}/{}", p.category, p.package);
            let hit = if v.variable.contains("DEPEND") {
                variable_depend_hit(v, &cp, &read(&v.variable), &read("USE"))
            } else {
                let values: HashSet<String> = read(&v.variable)
                    .split_whitespace()
                    .map(String::from)
                    .collect();
                (v.includes.is_empty() || v.includes.iter().any(|i| values.contains(i)))
                    && !v.excludes.iter().any(|e| values.contains(e))
            };
            if hit {
                out.push(format!("{cp}:{slot}"));
            }
        }
        out
    }
}

/// `VariableSet._filter` for a `*DEPEND` variable: the package is out when
/// it matches `excludes_output`; otherwise the first flattened atom that
/// matches an exclude (out) or an include (in) decides. Atoms are compared
/// by `category/package`, which is all the shipped sets use.
// Portage: _sets/dbapi.py, VariableSet._filter
fn variable_depend_hit(v: &VariableSet, cp: &str, text: &str, use_text: &str) -> bool {
    if v.excludes_output.iter().any(|e| e == cp) {
        return false;
    }
    let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
    let enabled: HashSet<String> = use_text.split_whitespace().map(String::from).collect();
    let Ok(flat) = portage_use_reduce::use_reduce_flat(
        &tokens,
        &enabled,
        portage_use_reduce::MatchMode::Normal,
    ) else {
        return false;
    };
    for tok in flat {
        let Some(a) = portage_repo::parse_dep_atom(&tok, "portage-world") else {
            continue;
        };
        let dep_cp = format!("{}/{}", a.category, a.package);
        if v.excludes.contains(&dep_cp) {
            return false;
        }
        if v.includes.contains(&dep_cp) {
            return true;
        }
    }
    false
}

fn is_absent(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(e.kind(), NotFound | NotADirectory)
}

fn cannot_read(path: &Path, e: &std::io::Error) -> String {
    format!("reading {}: {e}", path.display())
}

/// Every file under `dir`, sorted, skipping dot/tilde names and VCS dirs.
/// `unread` receives the first directory that exists and cannot be listed.
fn files_under(dir: &Path, unread: &mut Option<String>) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>, unread: &mut Option<String>) {
        let read = match std::fs::read_dir(dir) {
            Ok(read) => read,
            Err(e) => {
                if !is_absent(&e) {
                    unread.get_or_insert_with(|| cannot_read(dir, &e));
                }
                return;
            }
        };
        let mut entries: Vec<_> = read.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name.ends_with('~') {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                if matches!(
                    name.as_ref(),
                    "CVS" | "RCS" | "SCCS" | "git" | "hg" | "bzr" | "svn"
                ) {
                    continue;
                }
                walk(&entry.path(), out, unread);
            } else if file_type.is_file() {
                out.push(entry.path());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out, unread);
    out
}

fn global_sets_dir() -> PathBuf {
    let eprefix = std::env::var("EPREFIX").unwrap_or_default();
    let eprefix = eprefix.trim_end_matches('/');
    if eprefix.is_empty() {
        PathBuf::from("/usr/share/portage/config/sets")
    } else {
        Path::new(eprefix).join("usr/share/portage/config/sets")
    }
}

/// `[section]`, `key = value`, `#` comments and `%(PORTAGE_CONFIGROOT)s`,
/// merged into `sections` (a later file overrides individual keys).
fn collect_sets_conf(
    text: &str,
    config_root: &Path,
    sections: &mut HashMap<String, HashMap<String, String>>,
) {
    let root = format!(
        "{}/",
        config_root.display().to_string().trim_end_matches('/')
    );
    let mut current: Option<String> = None;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with(['#', ';']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = Some(name.trim().to_string());
        } else if let Some((k, v)) = line.split_once('=')
            && let Some(name) = &current
        {
            let k = k.trim().to_ascii_lowercase();
            // An unreadable switch must not stop a set from being recorded.
            if k == "world-candidate" && get_boolean(v).is_none() {
                continue;
            }
            let v = v.trim().replace("%(PORTAGE_CONFIGROOT)s", &root);
            sections.entry(name.clone()).or_default().insert(k, v);
        }
    }
}

fn get_boolean(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "yes" | "on" | "true" => Some(true),
        "0" | "no" | "off" | "false" => Some(false),
        _ => None,
    }
}

/// The set definitions, and the first source of them that could not be read.
fn load_entries(
    config_root: &Path,
    default_conf: Option<&str>,
) -> (HashMap<String, SetEntry>, Option<String>) {
    let mut unread = None;
    let mut sections = HashMap::new();
    collect_sets_conf(
        default_conf.unwrap_or(BUILTIN_SETS_CONF),
        config_root,
        &mut sections,
    );
    let mut paths = files_under(&global_sets_dir(), &mut unread);
    let user = config_root.join("etc/portage/sets.conf");
    if user.is_dir() {
        paths.extend(files_under(&user, &mut unread));
    } else {
        paths.push(user);
    }
    for path in paths {
        match std::fs::read_to_string(&path) {
            Ok(text) => collect_sets_conf(&text, config_root, &mut sections),
            Err(e) if is_absent(&e) => {}
            Err(e) => {
                unread.get_or_insert_with(|| cannot_read(&path, &e));
            }
        }
    }
    let mut entries = build_entries(&sections);
    // The default `usersets` section, in case no sets.conf defines it.
    entries
        .entry("usersets".into())
        .or_insert_with(|| SetEntry {
            def: SetDef::Dir(config_root.join("etc/portage/sets")),
            world_candidate: true,
        });
    (entries, unread)
}

fn build_entries(sections: &HashMap<String, HashMap<String, String>>) -> HashMap<String, SetEntry> {
    let mut entries = HashMap::new();
    for (name, keys) in sections {
        let class = keys.get("class").map(String::as_str).unwrap_or_default();
        let class = class.rsplit('.').next().unwrap_or(class);
        let def = match class {
            "StaticFileSet" => match (keys.get("filename"), keys.get("directory")) {
                (Some(f), _) => SetDef::File(PathBuf::from(f)),
                (None, Some(d)) => SetDef::Dir(PathBuf::from(d)),
                _ => SetDef::Unsupported(class.to_string()),
            },
            "DummyPackageSet" => SetDef::Packages(
                keys.get("packages")
                    .map(|p| p.split_whitespace().map(String::from).collect())
                    .unwrap_or_default(),
            ),
            "WorldSelectedSet" | "WorldSelectedPackagesSet" | "WorldSelectedSetsSet" => {
                SetDef::Selected {
                    packages: class != "WorldSelectedSetsSet",
                    sets: class != "WorldSelectedPackagesSet",
                }
            }
            "EverythingSet" => SetDef::Installed,
            "OwnerSet" => match keys.get("files") {
                Some(files) => SetDef::Owner {
                    files: shlex::split(files).unwrap_or_default(),
                    exclude: keys
                        .get("exclude-files")
                        .and_then(|e| shlex::split(e))
                        .unwrap_or_default(),
                },
                None => SetDef::Unsupported(class.to_string()),
            },
            "ChangedDepsSet" => SetDef::ChangedDeps,
            "RebuiltBinaries" => SetDef::RebuiltBinaries,
            "PreservedLibraryConsumerSet" => SetDef::PreservedRebuild,
            "UnavailableSet" => SetDef::Unavailable,
            "DowngradeSet" => SetDef::Downgrade,
            "SubslotChangedSet" => SetDef::SubslotChanged,
            // Metadata from the repositories instead of the installed
            // packages is not read.
            "VariableSet" if keys.get("metadata-source").is_none_or(|m| m == "vartree") => {
                let list = |k: &str| -> Vec<String> {
                    keys.get(k)
                        .map(|v| v.split_whitespace().map(String::from).collect())
                        .unwrap_or_default()
                };
                match keys.get("variable") {
                    Some(variable) => SetDef::Variable(VariableSet {
                        variable: variable.clone(),
                        includes: list("includes"),
                        excludes: list("excludes"),
                        excludes_output: list("excludes_output"),
                    }),
                    None => SetDef::Unsupported(class.to_string()),
                }
            }
            "ProfilePackageSet" => SetDef::Profile,
            "PackagesSystemSet" => SetDef::System,
            other => SetDef::Unsupported(other.to_string()),
        };
        let world_candidate = keys
            .get("world-candidate")
            .and_then(|v| get_boolean(v))
            .unwrap_or(false);
        entries.insert(
            name.clone(),
            SetEntry {
                def,
                world_candidate,
            },
        );
    }
    entries
}

fn names_of(defs: &HashMap<String, SetEntry>) -> Vec<String> {
    let mut names = Vec::new();
    for (name, entry) in defs {
        match &entry.def {
            SetDef::Dir(dir) => {
                for path in files_under(dir, &mut None) {
                    if path
                        .file_name()
                        .is_some_and(|n| n.to_string_lossy().ends_with(".metadata"))
                    {
                        continue;
                    }
                    if let Ok(rel) = path.strip_prefix(dir) {
                        names.push(rel.to_string_lossy().replace('\\', "/"));
                    }
                }
            }
            _ => names.push(name.clone()),
        }
    }
    names
}

/// The defined set names: sections that define a set plus one name per file
/// in every multiset directory.
pub fn defined_set_names(config_root: &Path) -> Vec<String> {
    defined_set_names_with_default(config_root, None)
}

/// [`defined_set_names`] with the built-in `portage.conf` text supplied by
/// the caller instead of the compiled-in copy.
pub fn defined_set_names_with_default(
    config_root: &Path,
    default_conf: Option<&str>,
) -> Vec<String> {
    names_of(&load_entries(config_root, default_conf).0)
}

/// The lines of a set file; one that is no valid atom is reported by number.
fn file_members(name: &str, path: &Path) -> Result<SetMembers, SetError> {
    let text = std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => SetError::Missing(name.to_string()),
        _ => SetError::Unreadable(format!("reading {}: {e}", path.display())),
    })?;
    let mut out = SetMembers::default();
    for (i, line) in text.lines().map(str::trim).enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('@') || is_valid_set_atom(line) {
            out.lines.push(line.to_string());
        } else {
            out.errors.push(format!(
                "{}: Validation failed at line: {}, data {line}",
                path.display(),
                i + 1
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variable(includes: &[&str], excludes: &[&str], excludes_output: &[&str]) -> VariableSet {
        let list = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        VariableSet {
            variable: "BDEPEND".into(),
            includes: list(includes),
            excludes: list(excludes),
            excludes_output: list(excludes_output),
        }
    }

    #[test]
    fn a_depend_variable_matches_an_included_package() {
        let v = variable(&["dev-lang/rust"], &[], &[]);
        assert!(variable_depend_hit(
            &v,
            "app/x",
            ">=dev-lang/rust-1.80 dev-libs/a",
            ""
        ));
        assert!(!variable_depend_hit(&v, "app/x", "dev-libs/a", ""));
    }

    #[test]
    fn an_inactive_conditional_atom_does_not_count() {
        let v = variable(&["dev-lang/rust"], &[], &[]);
        let text = "rust? ( dev-lang/rust )";
        assert!(!variable_depend_hit(&v, "app/x", text, ""));
        assert!(variable_depend_hit(&v, "app/x", text, "rust"));
    }

    #[test]
    fn the_first_matching_atom_decides_between_include_and_exclude() {
        let v = variable(&["dev-lang/rust"], &["dev-lang/rust-bin"], &[]);
        assert!(!variable_depend_hit(
            &v,
            "app/x",
            "dev-lang/rust-bin dev-lang/rust",
            ""
        ));
        assert!(variable_depend_hit(
            &v,
            "app/x",
            "dev-lang/rust dev-lang/rust-bin",
            ""
        ));
    }

    #[test]
    fn excludes_output_removes_the_package_itself() {
        let v = variable(&["dev-lang/rust"], &[], &["dev-lang/rust"]);
        assert!(!variable_depend_hit(
            &v,
            "dev-lang/rust",
            "dev-lang/rust",
            ""
        ));
    }

    fn defs_from_text(text: &str, root: &Path) -> HashMap<String, SetEntry> {
        let mut sections = HashMap::new();
        collect_sets_conf(text, root, &mut sections);
        build_entries(&sections)
    }

    #[test]
    fn sets_conf_reads_a_variable_set_and_skips_other_metadata_sources() {
        let defs = defs_from_text(
            "[live]\nclass = portage.sets.dbapi.VariableSet\nvariable = PROPERTIES\nincludes = live\n\
             [other]\nclass = portage.sets.dbapi.VariableSet\nvariable = PROPERTIES\n\
             includes = live\nmetadata-source = porttree\n\
             [down]\nclass = portage.sets.dbapi.DowngradeSet\n",
            Path::new("/"),
        );
        assert!(matches!(defs["live"].def, SetDef::Variable(_)));
        assert!(matches!(defs["other"].def, SetDef::Unsupported(_)));
        assert!(matches!(defs["down"].def, SetDef::Downgrade));
    }

    #[test]
    fn sets_conf_reads_an_owner_set_with_quoted_and_excluded_paths() {
        let defs = defs_from_text(
            "[mod]\nclass = portage.sets.dbapi.OwnerSet\nfiles = /lib/modules \"/opt/my dir\"\n\
             exclude-files = /usr/src/linux*\n\
             [bad]\nclass = portage.sets.dbapi.OwnerSet\n",
            Path::new("/"),
        );
        match &defs["mod"].def {
            SetDef::Owner { files, exclude } => {
                assert_eq!(files, &["/lib/modules", "/opt/my dir"]);
                assert_eq!(exclude, &["/usr/src/linux*"]);
            }
            _ => panic!("not an owner set"),
        }
        assert!(matches!(defs["bad"].def, SetDef::Unsupported(_)));
    }

    #[test]
    fn sets_conf_reads_changed_deps_and_rebuilt_binaries() {
        let defs = defs_from_text(
            "[cd]\nclass = portage.sets.dbapi.ChangedDepsSet\n\
             [rb]\nclass = portage.sets.dbapi.RebuiltBinaries\n\
             [pr]\nclass = portage.sets.libs.PreservedLibraryConsumerSet\n\
             [sec]\nclass = portage.sets.security.NewAffectedSet\n",
            Path::new("/"),
        );
        assert!(matches!(defs["cd"].def, SetDef::ChangedDeps));
        assert!(matches!(defs["rb"].def, SetDef::RebuiltBinaries));
        assert!(matches!(defs["pr"].def, SetDef::PreservedRebuild));
        assert!(matches!(defs["sec"].def, SetDef::Unsupported(_)));
    }

    #[test]
    fn a_later_conf_file_merges_keys_and_keeps_the_world_candidate_flag() {
        let mut sections = HashMap::new();
        collect_sets_conf(
            "[usersets]\nclass = portage.sets.files.StaticFileSet\n\
             directory = /sets\nmultiset = true\nworld-candidate = true\n",
            Path::new("/"),
            &mut sections,
        );
        collect_sets_conf(
            "[usersets]\nworld-candidate = false\n\
             [profile]\nclass = portage.sets.ProfilePackageSet.ProfilePackageSet\n\
             [system]\nclass = portage.sets.profiles.PackagesSystemSet\n",
            Path::new("/"),
            &mut sections,
        );
        let defs = build_entries(&sections);
        assert!(matches!(defs["usersets"].def, SetDef::Dir(_)));
        assert!(!defs["usersets"].world_candidate);
        assert!(matches!(defs["profile"].def, SetDef::Profile));
        assert!(matches!(defs["system"].def, SetDef::System));
    }

    #[test]
    fn names_skip_multiset_sections_and_include_their_files() {
        let dir = tempfile::tempdir().expect("temp dir");
        let sets = dir.path().join("sets");
        std::fs::create_dir_all(&sets).expect("sets dir");
        std::fs::write(sets.join("one"), "dev-libs/a\n").expect("set file");
        std::fs::write(sets.join("two"), "dev-libs/b\n").expect("set file");
        let mut sections = HashMap::new();
        collect_sets_conf(
            &format!(
                "[usersets]\nclass = portage.sets.files.StaticFileSet\n\
                 directory = {}/sets\nmultiset = true\n\
                 world-candidate = true\n\
                 [plain]\nclass = portage.sets.base.DummyPackageSet\npackages = dev-libs/c\n",
                dir.path().display()
            ),
            dir.path(),
            &mut sections,
        );
        let mut names = names_of(&build_entries(&sections));
        names.sort();
        assert_eq!(names, ["one", "plain", "two"]);
    }

    /// The five sets, written the way Portage's shipped `portage.conf` defines them (the
    /// host file is read first, but these later definitions replace it).
    const SETS_CONF: &str = "[live-rebuild]\nclass = portage.sets.dbapi.VariableSet\n\
        variable = PROPERTIES\nincludes = live\n\
        [changed-subslot]\nclass = portage.sets.dbapi.SubslotChangedSet\n\
        [unavailable]\nclass = portage.sets.dbapi.UnavailableSet\n\
        [golang-rebuild]\nclass = portage.sets.dbapi.VariableSet\nvariable = BDEPEND\n\
        includes = dev-lang/go\nexcludes_output = dev-lang/go dev-lang/go-bootstrap\n\
        [rust-rebuild]\nclass = portage.sets.dbapi.VariableSet\nvariable = BDEPEND\n\
        includes = dev-lang/rust dev-lang/rust-bin\n\
        excludes_output = dev-lang/rust dev-lang/rust-bin\n";

    /// `(category/pf, SLOT, extra vdb files)` of one installed package.
    type Installed<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

    /// `set` expanded on a private ROOT that holds only `installed`
    /// (`category/pf`, `SLOT`, extra vdb files) and the fixture repository,
    /// with the test's own `sets.conf`. Nothing is written to the fixtures.
    fn expand(set: &str, installed: &[Installed]) -> Vec<String> {
        let dir = tempfile::tempdir().expect("temporary root");
        let root = dir.path();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures")
            .canonicalize()
            .expect("fixtures");
        let etc = root.join("etc/portage");
        std::fs::create_dir_all(etc.join("repos.conf")).expect("repos.conf dir");
        std::fs::write(
            etc.join("repos.conf/repos.conf"),
            format!(
                "[DEFAULT]\nmain-repo = testrepo\n[testrepo]\nlocation = {}\n\
                 [overlay]\nlocation = {}\npriority = 10\n",
                fixtures.join("repo").display(),
                fixtures.join("overlay").display()
            ),
        )
        .expect("repos.conf");
        std::os::unix::fs::symlink(
            fixtures.join("repo/profiles/default"),
            etc.join("make.profile"),
        )
        .expect("make.profile");
        std::fs::write(etc.join("sets.conf"), SETS_CONF).expect("sets.conf");
        for (cpf, slot, files) in installed {
            let (category, _) = cpf.split_once('/').expect("category/pf");
            let entry = root.join("var/db/pkg").join(cpf);
            std::fs::create_dir_all(&entry).expect("vdb entry");
            for (name, text) in [("CATEGORY", category), ("SLOT", slot), ("EAPI", "8")]
                .iter()
                .chain(files.iter())
            {
                std::fs::write(entry.join(name), format!("{text}\n")).expect("vdb file");
            }
        }
        let repos = portage_repo::find_repos_quiet(root).expect("repos");
        let config = crate::load_config(root, root, &repos).expect("config");
        SetResolver::new(root, root, &repos, &config)
            .expand_set(set)
            .unwrap()
            .atoms
            .into_iter()
            .collect()
    }

    /// Devmanual "ebuild-writing/variables" (`PROPERTIES`): `live` marks a package built from a
    /// moving upstream; `@live-rebuild` lists the installed ones. Include, exclude, near miss.
    #[test]
    fn live_rebuild_lists_exactly_these_packages() {
        let got = expand(
            "live-rebuild",
            &[
                ("dev-libs/w701live-9999", "0", &[("PROPERTIES", "live")]),
                (
                    "dev-libs/w701notlive-1",
                    "0",
                    &[("PROPERTIES", "interactive")],
                ),
                (
                    "dev-libs/w701livelike-1",
                    "0",
                    &[("PROPERTIES", "live-ish")],
                ),
            ],
        );
        assert_eq!(got, ["dev-libs/w701live:0"]);
    }

    /// Charter property 2 (installed software follows its toolchain): `@rust-rebuild` lists
    /// installed packages with a `dev-lang/rust` build dependency, never rust itself, never an
    /// inactive `USE` branch.
    #[test]
    fn rust_rebuild_lists_exactly_these_packages() {
        let got = expand(
            "rust-rebuild",
            &[
                (
                    "dev-libs/w701userust-1",
                    "0",
                    &[("BDEPEND", "dev-lang/rust")],
                ),
                ("dev-lang/rust-bin-1", "0", &[("BDEPEND", "dev-lang/rust")]),
                (
                    "dev-libs/w701maybe-1",
                    "0",
                    &[("BDEPEND", "rust? ( dev-lang/rust )"), ("USE", "doc")],
                ),
            ],
        );
        assert_eq!(got, ["dev-libs/w701userust:0"]);
    }

    /// Same rule for `@golang-rebuild` (`dev-lang/go`, not `dev-lang/go-bootstrap` itself, not
    /// a package that only needs another Go tool).
    #[test]
    fn golang_rebuild_lists_exactly_these_packages() {
        let got = expand(
            "golang-rebuild",
            &[
                ("dev-libs/w701usego-1", "0", &[("BDEPEND", "dev-lang/go")]),
                (
                    "dev-lang/go-bootstrap-1",
                    "0",
                    &[("BDEPEND", "dev-lang/go")],
                ),
                (
                    "dev-libs/w701gotool-1",
                    "0",
                    &[("BDEPEND", "dev-go/w701tool")],
                ),
            ],
        );
        assert_eq!(got, ["dev-libs/w701usego:0"]);
    }

    /// PMS `ebuild-vars.tex`, "SLOT": a changed sub-slot is a rebuild signal. `@changed-subslot`
    /// lists the installed slot whose best visible ebuild has another sub-slot; an equal
    /// sub-slot is excluded, a masked newer ebuild is a near miss (not visible, so not a change).
    #[test]
    fn changed_subslot_lists_exactly_these_packages() {
        let got = expand(
            "changed-subslot",
            &[
                ("dev-libs/w701subup-1", "0/1", &[]),
                ("dev-libs/w701subsame-1", "0/1", &[]),
                ("dev-libs/w701submask-1", "0/1", &[]),
            ],
        );
        assert_eq!(got, ["dev-libs/w701subup:0"]);
    }

    /// Charter property 1: `@unavailable` lists installed slots no visible ebuild offers
    /// (no ebuild at all, or only a masked one); an older installed version of a visible
    /// package is a near miss.
    #[test]
    fn unavailable_lists_exactly_these_packages() {
        let got = expand(
            "unavailable",
            &[
                ("dev-libs/w701gone-1", "0", &[]),
                ("dev-libs/w701submask-1", "0/1", &[]),
                ("dev-libs/w701subsame-1", "0/1", &[]),
                ("dev-libs/w701subup-1", "0/1", &[]),
            ],
        );
        assert_eq!(got, ["dev-libs/w701gone:0", "dev-libs/w701submask:0"]);
    }

    /// A configuration root with the given files, and its resolver.
    fn with_files<T>(files: &[(&str, &str)], test: impl FnOnce(&Path, SetResolver<'_>) -> T) -> T {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        for (name, text) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let config = Config::default();
        test(dir, SetResolver::new(dir, dir, &[], &config))
    }

    #[test]
    fn a_set_file_drops_invalid_lines_and_names_them() {
        // Portage: env/loaders.py, ItemFileLoader; env/validators.py
        let text = "*/x\ndev-libs/x-*\ndev-libs/x::r\n=dev-libs/x-1-2\n# note\n!dev-libs/x\ndev-libs/x[y]\n";
        with_files(&[("etc/portage/sets/s", text)], |root, sets| {
            let out = sets.expand_set("s").unwrap();
            assert_eq!(out.atoms, ["dev-libs/x::r", "dev-libs/x[y]"]);
            let path = root.join("etc/portage/sets/s").display().to_string();
            let error =
                |n: u32, data: &str| format!("{path}: Validation failed at line: {n}, data {data}");
            assert_eq!(
                out.errors,
                [
                    error(1, "*/x"),
                    error(2, "dev-libs/x-*"),
                    error(4, "=dev-libs/x-1-2"),
                    error(6, "!dev-libs/x"),
                ]
            );
        });
    }

    #[test]
    fn the_two_halves_of_selected_are_separate_sets() {
        let files = [
            ("var/lib/portage/world", "dev-libs/a\nnot an atom\n"),
            ("var/lib/portage/world_sets", "@mine\n"),
            ("etc/portage/sets/mine", "dev-libs/b\n@mine\n"),
        ];
        with_files(&files, |_, sets| {
            let atoms = |name: &str| sets.expand_set(name).unwrap().atoms;
            assert_eq!(atoms("selected-packages"), ["dev-libs/a"]);
            assert_eq!(atoms("selected-sets"), ["dev-libs/b"]);
            assert_eq!(atoms("selected"), ["dev-libs/a", "dev-libs/b"]);
        });
    }

    #[test]
    fn a_set_that_cannot_be_expanded_is_an_error() {
        let files = [
            ("etc/portage/sets/outer", "dev-libs/a\n@gone\n"),
            ("var/lib/portage/world/not-a-file", ""),
        ];
        with_files(&files, |_, sets| {
            let error = |name: &str| sets.expand_set(name).map(|_| ()).unwrap_err();
            assert_eq!(error("gone"), SetError::Missing("gone".into()));
            assert!(matches!(error("outer"), SetError::Unreadable(why) if why.contains("'gone'")));
            assert!(matches!(error("selected"), SetError::Unreadable(_)));
            assert!(matches!(error("security"), SetError::Unsupported { .. }));
        });
    }

    #[test]
    fn the_installed_set_names_each_slot_once() {
        let files = [
            ("var/db/pkg/dev-libs/z-2.0/SLOT", "0\n"),
            ("var/db/pkg/dev-libs/a-1.0/SLOT", "3/7\n"),
        ];
        with_files(&files, |_, sets| {
            let atoms = sets.expand_set("installed").unwrap().atoms;
            assert_eq!(atoms, ["dev-libs/a:3", "dev-libs/z:0"]);
        });
    }

    #[test]
    fn a_user_set_is_recorded_unless_sets_conf_says_no() {
        // Portage: _sets/__init__.py. Option names ignore case, section names
        // do not; the later line and the later file win.
        let conf = "etc/portage/sets.conf";
        let recorded = |confs: &[(&str, &str)]| {
            let mut files = vec![("etc/portage/sets/mine", "dev-libs/a\n")];
            files.extend(confs);
            with_files(&files, |_, sets| sets.world_candidate("mine"))
        };
        assert!(recorded(&[]));
        assert!(!recorded(&[(
            conf,
            "[usersets]\nWORLD-CANDIDATE = false\n"
        )]));
        assert!(recorded(&[(conf, "[UserSets]\nworld-candidate = false\n")]));
        assert!(recorded(&[(
            conf,
            "[usersets]\nworld-candidate = no\nworld-candidate = True\n"
        )]));
        assert!(recorded(&[(conf, "[usersets]\nworld-candidate = maybe\n")]));
        assert!(recorded(&[
            (
                "etc/portage/sets.conf/10",
                "[usersets]\nworld-candidate = 0\n"
            ),
            (
                "etc/portage/sets.conf/20",
                "[usersets]\nworld-candidate = on\n"
            ),
        ]));
    }
}
