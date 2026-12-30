//! For every atom of `@world` (world file + `@system` +
//! `@profile`) and, transitively, of the dependencies of the version
//! Portuale would pick for it, build the ordered list of matching ebuilds.
//!
//! Order: visible before masked, then highest version first, then highest
//! repo priority -- the order `select_best_candidate` compares in. The
//! work runs level by level over a breadth-first frontier, each level
//! spread across all CPU cores with `std::thread::scope`.
//!
//! Second pass (`reorder`): all atoms aimed at one package slot are
//! collected, and the versions that satisfy every one of them move to the
//! front. The first pass follows the visible best ebuild of every slot an atom
//! can match, not only the highest one. A slot with no visible version satisfying all of its requesters
//! is reported INVALID (with `--unique`, also one with several); it is
//! still listed. The dependency edges come from the first pass and are not
//! re-walked after the reorder.
//!
//! An installed package that stays as it is contributes only its `RDEPEND`
//! and `PDEPEND` (like Portage without `--with-bdeps`); `--with-bdeps`
//! restores the build-time edges.
//! A kept package that must be built again ([`World::rebuilds`]) follows every
//! edge, like a built one; with `emptytree` that is every reached package.
//!
//! A `[foo]` / `[-foo]` USE dependency filters the versions an atom matches
//! by the candidate's own USE; the parent-relative forms (`[foo?]`, `[foo=]`)
//! are first evaluated against the USE of the package that asks.
//!
//! Known cuts: a repository without `metadata/md5-cache` is read through the
//! aux-metadata provider the caller registers (`portage_repo::register_aux_metadata_provider`);
//! an ebuild the provider cannot read is no candidate and is listed in
//! `World::unreadable`; virtuals are ordinary packages; a USE-dependency flag the
//! candidate does not declare counts as declared when it is enabled, so an
//! implicit-IUSE flag that is off is judged undeclared.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

mod blockers;
mod bootstrap;
mod late;
mod memo;
mod order;
mod rebuild;
mod reorder;
mod sets;
pub use sets::{
    ExpandedSet, SetError, SetMembers, SetResolver, defined_set_names,
    defined_set_names_with_default, is_valid_set_atom, world_read_error,
};
/// Test-only helpers: run [`analyse`] on the shared fixture config root with
/// a private ROOT that holds the world file and the installed packages.
#[cfg(test)]
pub(crate) mod testkit {
    use std::fs;
    use std::path::Path;

    use crate::{Options, World, analyse};

    /// `@world` made of `world` atoms, with `installed` (`category/pf`, `SLOT`)
    /// in the vdb, analysed against the fixture repositories. The ROOT lives in
    /// a temporary directory; the fixtures are only read.
    pub(crate) fn analyse_fixture(world: &[&str], installed: &[(&str, &str)]) -> World {
        analyse_fixture_with(world, installed, |_| {})
    }

    /// [`analyse_fixture`] with `tune` applied to the [`Options`] first.
    pub(crate) fn analyse_fixture_with(
        world: &[&str],
        installed: &[(&str, &str)],
        tune: impl FnOnce(&mut Options),
    ) -> World {
        let root = tempfile::tempdir().expect("temporary root");
        let portage = root.path().join("var/lib/portage");
        fs::create_dir_all(&portage).expect("world dir");
        fs::write(portage.join("world"), world.join("\n") + "\n").expect("world file");
        for (cpf, slot) in installed {
            let (category, _) = cpf.split_once('/').expect("category/pf");
            let dir = root.path().join("var/db/pkg").join(cpf);
            fs::create_dir_all(&dir).expect("vdb entry");
            fs::write(dir.join("CATEGORY"), format!("{category}\n")).expect("CATEGORY");
            fs::write(dir.join("SLOT"), format!("{slot}\n")).expect("SLOT");
            fs::write(dir.join("EAPI"), "8\n").expect("EAPI");
        }
        let config_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let mut opts = Options::new(root.path().to_path_buf(), config_root);
        opts.threads = 2;
        tune(&mut opts);
        analyse(&opts).expect("the fixture tree analyses")
    }
}

pub use blockers::{BlockerPlan, analyse_with_blockers};
pub use bootstrap::{Bootstrap, BuildPlan, PlanRow};
pub use late::{LateNeed, avoid_late_needs, late_build_needs};
pub use order::{Order, build_time_cycles};
pub use rebuild::{Hold, RefusedBinding};
pub use reorder::{Change, SlotSet};

use memo::Memo;
use portage_dep::Blocker;
use portage_profile::{Config, ResolveConfigArgs};
use portage_repo::{Candidate, EffectiveUseFlagsArgs, RepoConfig};
use portage_use_reduce::{
    AltPreference, MatchMode, UseReduceFlatDisjunctiveArgs, use_reduce_flat_disjunctive,
};
use std::sync::Arc;

/// What the workers share: the tree, what is installed, and verdicts
/// memoised per candidate / atom.
pub(crate) struct Memos<'a> {
    repos: &'a [RepoConfig],
    /// `cat/pkg` of everything installed, to prefer installed `||` branches.
    installed: HashSet<String>,
    /// `cat/pkg` -> installed slots (sub-slot cut off).
    installed_slots: HashMap<String, HashSet<String>>,
    /// Plan modes name the best slot of a slotless atom even when an older
    /// slot is installed; the check counts installed slots as meeting it. The
    /// same flag gates the plan-only `||` preference: a branch every atom of
    /// which the best visible candidate of its slot matches outranks a merely
    /// installed one.
    newest_slot: bool,
    /// `(cat/pkg, slot)` -> installed version, to tell a rebuild from a keep.
    installed_versions: HashMap<(String, String), String>,
    /// `cat/pkg:slot` of installed packages a plan builds again: they follow
    /// every dependency, as a built package does.
    rebuilds: BTreeSet<String>,
    /// `cat/pkg-ver` the walk may not pick: a package moved to an older
    /// version so a held provider can stay ([`analyse`]).
    banned: BTreeSet<String>,
    /// `cat/pkg` of a held provider -> the recorded atoms its best visible
    /// candidate must meet, so a `||` branch is chosen against the held version.
    held: HashMap<(String, String), Vec<String>>,
    /// Follow `DEPEND`/`BDEPEND`/`IDEPEND` of an installed, unchanged
    /// package too (`--with-bdeps`); Portage does not by default.
    with_bdeps: bool,
    visible: Memo<bool>,
    use_sets: Memo<Arc<HashSet<String>>>,
    atom_available: Memo<bool>,
    /// `||` branch -> how good it is, memoised: the plan-mode rank scans
    /// every atom's candidates, like [`Memos::atom_available`] does.
    branch_preference: Memo<AltPreference>,
    /// Dependency atom -> the `*DEPEND` variables naming it (bits of [`DEP_KEYS`]).
    deps: Memo<Arc<DepAtoms>>,
}

impl<'a> Memos<'a> {
    fn new(
        repos: &'a [RepoConfig],
        root: &Path,
        with_bdeps: bool,
        rebuilds: BTreeSet<String>,
        newest_slot: bool,
    ) -> Self {
        let installed = portage_repo::all_installed_packages(root)
            .iter()
            .map(|p| format!("{}/{}", p.category, p.package))
            .collect();
        let mut installed_slots: HashMap<String, HashSet<String>> = HashMap::new();
        let mut installed_versions = HashMap::new();
        for p in portage_repo::all_installed_packages(root).iter() {
            let slot = p.slot.split('/').next().unwrap_or_default().to_string();
            installed_versions.insert(
                (format!("{}/{}", p.category, p.package), slot.clone()),
                p.version.clone(),
            );
            installed_slots
                .entry(format!("{}/{}", p.category, p.package))
                .or_default()
                .insert(slot);
        }
        Self {
            repos,
            installed,
            installed_slots,
            installed_versions,
            rebuilds,
            banned: BTreeSet::new(),
            held: HashMap::new(),
            newest_slot,
            with_bdeps,
            visible: Memo::new(),
            use_sets: Memo::new(),
            atom_available: Memo::new(),
            branch_preference: Memo::new(),
            deps: Memo::new(),
        }
    }

    /// The same memos, refusing the banned versions and judging held providers
    /// by the atoms of the consumers that hold them.
    fn with_pins(mut self, pins: &Pins) -> Self {
        self.banned.clone_from(&pins.banned);
        for hold in &pins.holds {
            for atom in &hold.atoms {
                if let Some(a) = portage_repo::parse_dep_atom(atom, "portage-world") {
                    self.held
                        .entry((a.category, a.package))
                        .or_default()
                        .push(atom.clone());
                }
            }
        }
        self
    }

    pub(crate) fn visible(
        &self,
        c: &Candidate,
        category: &str,
        package: &str,
        config: &Config,
    ) -> bool {
        self.visible
            .get_or_compute(c.match_str(category, package), || {
                !self
                    .banned
                    .contains(&format!("{category}/{package}-{}", c.version))
                    && portage_repo::is_visible(c, category, package, config)
            })
    }

    /// The effective USE of one candidate.
    fn use_set(
        &self,
        c: &Candidate,
        category: &str,
        package: &str,
        config: &Config,
    ) -> Arc<HashSet<String>> {
        self.use_sets
            .get_or_compute(c.match_str(category, package), || {
                Arc::new(
                    portage_repo::effective_use_flags(EffectiveUseFlagsArgs {
                        config,
                        iuse: &c.iuse,
                        keywords: &c.keywords,
                        candidate_str: &c.match_str(category, package),
                        build_id: None,
                        category,
                        package,
                        eapi: &c.eapi,
                        masked_use: &c.masked_use,
                        restrict: &c.restrict,
                        properties: &c.properties,
                    })
                    .as_ref()
                    .clone(),
                )
            })
    }

    /// Whether candidate `c` matches `atom_str`: version, slot and
    /// repository like `match_from_list`, and the atom's `[flag]` /
    /// `[-flag]` dependencies against the candidate's own USE. A flag the
    /// candidate neither declares nor enables counts as undeclared unless
    /// the dependency gives a `(+)`/`(-)` default.
    // Portage: dep/__init__.py, match_from_list (use block)
    pub(crate) fn atom_matches(
        &self,
        atom_str: &str,
        c: &Candidate,
        (category, package): (&str, &str),
        config: &Config,
    ) -> bool {
        let s = c.match_str(category, package);
        if !portage_dep::match_from_list(atom_str, &[s.as_str()]).is_some_and(|m| !m.is_empty()) {
            return false;
        }
        if !atom_str.contains('[') {
            return true;
        }
        let enabled = self.use_set(c, category, package, config);
        use_deps_hold(atom_str, &c.iuse, &enabled)
    }

    fn deps(&self, c: &Candidate, category: &str, package: &str, config: &Config) -> Arc<DepAtoms> {
        // An installed package that stays as it is needs only its run-time
        // dependencies; one that is built or rebuilt needs them all.
        // Portage: depgraph.py, _add_pkg_deps (built pkgs, bdeps unset)
        let installed = self
            .installed_versions
            .get(&(format!("{category}/{package}"), c.slot.clone()))
            .map(String::as_str)
            .filter(|_| {
                !self
                    .rebuilds
                    .contains(&format!("{category}/{package}:{}", c.slot))
            });
        let keys = dependency_keys(self.with_bdeps, installed, &c.version);
        let kept = keys.len() == RUNTIME_KEYS.len();
        let key = format!("{}{}", c.match_str(category, package), u8::from(kept));
        self.deps.get_or_compute(key, || {
            Arc::new(self.dependency_atoms(c, (category, package), config, keys))
        })
    }

    /// Whether some visible ebuild matches `atom_str`.
    fn atom_available(&self, atom_str: &str, config: &Config) -> bool {
        self.atom_available
            .get_or_compute(atom_str.to_string(), || {
                let Some(atom) = portage_dep::parse_atom(atom_str) else {
                    return false;
                };
                let Ok(all) =
                    portage_repo::list_candidates(self.repos, &atom.category, &atom.package)
                else {
                    return false;
                };
                all.iter().any(|c| {
                    self.atom_matches(atom_str, c, (&atom.category, &atom.package), config)
                        && self.visible(c, &atom.category, &atom.package, config)
                })
            })
    }

    /// How good one `||` branch is: a branch whose packages each have an
    /// installed instance (in the slot an atom names, when it names one) beats
    /// one that is merely available; one with an atom no visible ebuild
    /// satisfies is never chosen. In plan mode a branch whose atoms the best
    /// visible candidates match outranks a merely installed one. Used by the
    /// planner and by `rebuild::reduced_recorded_atoms`.
    // Portage: dep_check.py, dep_zapdeps
    pub(crate) fn branch_preference(&self, branch: &[String], config: &Config) -> AltPreference {
        self.branch_preference
            .get_or_compute(branch.join("\n"), || {
                self.branch_preference_uncached(branch, config)
            })
    }

    /// The best visible candidate of `category/package`: in main slot `slot`
    /// when one is named (never a parallel one), else of the whole package.
    pub(crate) fn best_visible_in_slot(
        &self,
        category: &str,
        package: &str,
        slot: Option<&str>,
        config: &Config,
    ) -> Option<Candidate> {
        let all = portage_repo::list_candidates(self.repos, category, package).ok()?;
        let held = self.held.get(&(category.to_string(), package.to_string()));
        let mut best: Option<&Candidate> = None;
        for c in all.iter() {
            if slot.is_some_and(|s| s != c.slot) || !self.visible(c, category, package, config) {
                continue;
            }
            if held.is_some_and(|atoms| {
                atoms
                    .iter()
                    .any(|a| !self.atom_matches(a, c, (category, package), config))
            }) {
                continue;
            }
            if best.is_none_or(|b| rank(c, true, b, true) == Ordering::Greater) {
                best = Some(c);
            }
        }
        best.cloned()
    }

    /// [`branch_preference`](Self::branch_preference) without the memo.
    fn branch_preference_uncached(&self, branch: &[String], config: &Config) -> AltPreference {
        let kept: Vec<(&String, portage_dep::Atom)> = branch
            .iter()
            .filter_map(|t| {
                let atom = portage_repo::parse_dep_atom(t, "portage-world")?;
                (atom.blocker == Blocker::None).then_some((t, atom))
            })
            .collect();
        if !kept.iter().all(|(t, _)| self.atom_available(t, config)) {
            return AltPreference::Unsatisfiable;
        }
        let installed = kept.iter().all(|(_, a)| {
            let cp = format!("{}/{}", a.category, a.package);
            match a.slot.as_deref() {
                Some(slot) => self
                    .installed_slots
                    .get(&cp)
                    .is_some_and(|slots| slots.contains(slot)),
                None => self.installed.contains(&cp),
            }
        });
        if !self.newest_slot {
            return if installed {
                AltPreference::Installed
            } else {
                AltPreference::Available
            };
        }
        let best_visible = kept.iter().all(|(t, a)| {
            self.best_visible_in_slot(&a.category, &a.package, a.slot.as_deref(), config)
                .is_some_and(|c| self.atom_matches(t, &c, (&a.category, &a.package), config))
        });
        match (best_visible, installed) {
            (true, true) => AltPreference::BestVisibleInstalled,
            (true, false) => AltPreference::BestVisibleAvailable,
            (false, true) => AltPreference::Installed,
            (false, false) => AltPreference::Available,
        }
    }

    /// Non-blocker atoms of every `*DEPEND` of `best`, with the conditionals
    /// evaluated against the package's effective USE and every `||` group
    /// resolved to the one branch Portage would take.
    fn dependency_atoms(
        &self,
        best: &Candidate,
        (category, package): (&str, &str),
        config: &Config,
        keys: &[&str],
    ) -> BTreeMap<String, u8> {
        let pf = format!("{package}-{}", best.version);
        let Ok(meta) = portage_repo::repo_aux_metadata(&best.repo_location, category, &pf) else {
            return BTreeMap::new();
        };
        let use_set = portage_repo::effective_use_flags(EffectiveUseFlagsArgs {
            config,
            iuse: &best.iuse,
            keywords: &best.keywords,
            candidate_str: &best.match_str(category, package),
            build_id: None,
            category,
            package,
            eapi: &best.eapi,
            masked_use: &best.masked_use,
            restrict: &best.restrict,
            properties: &best.properties,
        });
        let mut out = BTreeMap::new();
        for key in keys {
            let Some(text) = meta.get(*key) else { continue };
            let bit = DEP_KEYS
                .iter()
                .position(|k| k == key)
                .map_or(0, |i| 1u8 << i);
            let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
            // First listed branch wins a tie.
            let mut first = |_: &[Vec<String>]| 0usize;
            let Ok(flat) = use_reduce_flat_disjunctive(
                UseReduceFlatDisjunctiveArgs {
                    tokens: &tokens,
                    uselist: &use_set,
                    mode: MatchMode::Normal,
                    empty_groups_always_true: true,
                    tie_break: &mut first,
                },
                &mut |branch| self.branch_preference(branch, config),
            ) else {
                continue;
            };
            for tok in flat {
                if let Some(a) = portage_repo::parse_dep_atom(&tok, "portage-world")
                    && a.blocker == Blocker::None
                {
                    // `[flag?]`, `[flag=]` ... become plain `[flag]`/`[-flag]`
                    // against this package's USE; a dropped one leaves none.
                    let atom =
                        portage_dep::evaluate_atom_conditionals(&tok, &use_set).unwrap_or(tok);
                    *out.entry(atom).or_default() |= bit;
                }
            }
        }
        out
    }
}

/// The `*DEPEND` variables to follow: an installed version that stays as it
/// is needs only its run-time ones, unless `--with-bdeps`.
fn dependency_keys(
    with_bdeps: bool,
    installed: Option<&str>,
    version: &str,
) -> &'static [&'static str] {
    if !with_bdeps && installed == Some(version) {
        &RUNTIME_KEYS
    } else {
        &DEP_KEYS
    }
}

/// Whether the USE dependencies of `atom_str` hold for a candidate
/// package declaring `iuse` and enabling `enabled`. A flag the package does
/// not declare is judged by the dependency's `(+)`/`(-)` default; a flag
/// that is enabled counts as declared (implicit IUSE).
fn use_deps_hold(atom_str: &str, iuse: &str, enabled: &HashSet<String>) -> bool {
    let Some(use_deps) = portage_dep::parse_atom(atom_str).and_then(|a| a.use_deps) else {
        return true;
    };
    let mut declared: HashSet<String> = iuse
        .split_whitespace()
        .map(|f| f.trim_start_matches(['+', '-']).to_string())
        .collect();
    declared.extend(enabled.iter().cloned());
    portage_dep::use_deps_satisfied(&use_deps, &declared, enabled)
}

const RUNTIME_KEYS: [&str; 2] = ["RDEPEND", "PDEPEND"];
/// Dependency atom -> the `*DEPEND` variables naming it (bits of [`DEP_KEYS`]).
type DepAtoms = BTreeMap<String, u8>;
/// Every `*DEPEND` variable; an edge's kind mask has bit `i` set for `DEP_KEYS[i]`.
pub const DEP_KEYS: [&str; 5] = ["DEPEND", "RDEPEND", "PDEPEND", "BDEPEND", "IDEPEND"];

/// The result for one atom: for every slot it can match, the best ebuild
/// of that slot (as `cat/pkg-ver`) with the atoms it depends on.
struct AtomResult {
    /// `(cat/pkg-ver, cat/pkg:slot, dependency atoms with their kinds)` per slot.
    per_slot: Vec<(String, String, Arc<DepAtoms>)>,
    /// No ebuild of any repository matches the atom (the package is gone,
    /// or no version or USE setting fits it): it points at no slot at all.
    unmatched: bool,
}

/// What one analysis reads and how.
pub struct Options {
    pub root: PathBuf,
    pub config_root: PathBuf,
    pub threads: usize,
    /// More than one satisfying version also counts as invalid.
    pub unique: bool,
    pub with_bdeps: bool,
    /// Work out which kept packages a plan must build again
    /// ([`World::rebuilds`]); a check of `@world` alone does not need them.
    /// It also narrows a slotless atom to its best slot (a plan); a check
    /// keeps the installed slots instead.
    pub rebuilds: bool,
    /// With `rebuilds`: an installed package whose recorded `USE`, cut to the `IUSE` of the
    /// version kept, differs from the configured one is built again.
    pub newuse: bool,
    /// With `rebuilds`: everything is built, so every reached slot with a
    /// chosen version is a row and a kept one is built again.
    pub emptytree: bool,
    /// Sets added to the seeds besides `@world` (`--set NAME`).
    pub extra_sets: Vec<String>,
    /// Atoms and `@set` names to start from instead of `@world`; empty
    /// means `@world`.
    pub targets: Vec<String>,
}

impl Options {
    /// `root` and `config_root` as given, every core, no extra sets.
    #[must_use]
    pub fn new(root: PathBuf, config_root: PathBuf) -> Self {
        Options {
            root,
            config_root,
            threads: std::thread::available_parallelism().map_or(1, usize::from),
            unique: false,
            with_bdeps: false,
            rebuilds: false,
            newuse: false,
            emptytree: false,
            extra_sets: Vec::new(),
            targets: Vec::new(),
        }
    }
}

/// The outcome of [`analyse`]: every package slot with its versions in final order.
pub struct World {
    /// The atoms the walk started from: `@world` and the extra sets.
    pub(crate) sets: Vec<String>,
    /// How many distinct atoms were followed.
    pub atoms: usize,
    pub slots: Vec<SlotSet>,
    /// Atoms no ebuild matches at all, with who asked for each.
    pub unmatched: Vec<(String, Vec<String>)>,
    /// `cat/pkg:slot` -> the slots it depends on, as the first pass followed them.
    pub edges: BTreeMap<String, BTreeSet<String>>,
    /// `(slot, slot it depends on)` -> the `*DEPEND` variables behind that
    /// edge, as bits of [`DEP_KEYS`].
    pub edge_kinds: BTreeMap<(String, String), u8>,
    /// The slots the first pass followed (`cat/pkg:slot`): the ones `@world`
    /// actually needs. An atom without a slot aims at one slot in a plan (the
    /// best) and at the installed visible slots in a check, so a [`SlotSet`]
    /// alone does not tell.
    pub reached: BTreeSet<String>,
    /// The slots reached from the world atoms alone, before any rebuild was
    /// seeded into the walk. A consumer outside it is judged on its runtime
    /// dependencies only.
    pub walked: BTreeSet<String>,
    /// The reached slots whose installed version a plan keeps but builds
    /// again (`cat/pkg:slot`): a recorded `:slot/sub-slot=` dependency no longer
    /// matches the provider the plan chooses, or (with `newuse`) the USE changed.
    pub rebuilds: BTreeSet<String>,
    /// The stale slot-operator bindings the plan does not repair
    /// ([`RefusedBinding`]): kept consumers the scan refused, each named once.
    pub refused: Vec<RefusedBinding>,
    /// The consumers of `refused` that a depclean removes (`cat/pkg`): they
    /// hold nothing back.
    pub abandoned: BTreeSet<String>,
    /// The rows of `refused` for an abandoned consumer that records no stale
    /// `:=` binding, only a version pin.
    pub abandoned_pins: Vec<RefusedBinding>,
    /// The consumers the plan keeps as they are whose pins hold a provider
    /// where it is ([`Hold`]).
    pub holds: Vec<Hold>,
    /// `(slot, consumer)`: a consumer the walk keeps as installed that keeps
    /// the slot below its newest version.
    pub(crate) stuck: BTreeSet<(String, String)>,
    /// The holds the last judgement could take ([`analyse`] tries each).
    pub(crate) holdable: Vec<Hold>,
    /// The holds no plan can keep: a package the user names has no version
    /// that accepts the held provider ([`HoldRefusal`]).
    pub hold_refusals: Vec<HoldRefusal>,
    /// The packages the plan goes on without, because no version of theirs
    /// accepts a held provider, directly or through what they need.
    pub left_out: Vec<HoldRefusal>,
    /// The versions the plan passes over because they need a left-out package.
    pub passed_over: Vec<PassedOver>,
    /// `cat/pkg:slot` -> the enabled USE flags of the version a plan would
    /// install there, for each reached slot with a change.
    pub planned_use: BTreeMap<String, BTreeSet<String>>,
    /// The charter 2a bootstrap that breaks the build-time cycles, if one
    /// single-flag reduction does ([`World::build_plan`] applies it).
    pub bootstrap: Option<Bootstrap>,
    /// `cat/pkg-ver` of the ebuilds of every reached package whose metadata
    /// could not be read: they are no candidates, so their dependencies
    /// are missing from the walk. Sorted.
    pub unreadable: Vec<String>,
    /// `cat/pkg:slot` -> its dependency atoms, each with the `*DEPEND`
    /// variables naming it (bits of [`DEP_KEYS`]).
    pub node_atoms: BTreeMap<String, BTreeMap<String, u8>>,
    /// Dependency atom -> the slots the walk aimed it at.
    pub atom_nodes: BTreeMap<String, BTreeSet<String>>,
}

impl World {
    /// The unreadable ebuilds of the package `atom` names.
    #[must_use]
    pub fn unreadable_for(&self, atom: &str) -> Vec<&str> {
        let Some(a) = portage_dep::parse_atom(atom) else {
            return Vec::new();
        };
        let prefix = format!("{}/{}-", a.category, a.package);
        self.unreadable
            .iter()
            .map(String::as_str)
            .filter(|u| {
                u.strip_prefix(&prefix)
                    .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
            })
            .collect()
    }

    /// The slots a plan keeps below their newest visible version because a
    /// consumer needs it so: one outside the walk of `@world` that the plan
    /// rebuilds, or one it keeps as installed:
    /// `(slot, chosen, newest, atoms that rule the newest out, those consumers)`.
    #[must_use]
    pub fn held_by_rebuilds(&self) -> Vec<HeldByRebuild> {
        // A requester is a `cat/pkg-ver`; it is seeded when the slot of that
        // package is a rebuild the walk of `@world` alone did not reach.
        let seeded = |by: &str| {
            self.rebuilds.iter().any(|node| {
                let is_by = node.split_once(':').is_some_and(|(cp, _)| {
                    by.strip_prefix(cp)
                        .and_then(|v| v.strip_prefix('-'))
                        .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
                });
                is_by && !self.walked.contains(node)
            })
        };
        let named = |atoms: &[&reorder::Asked], pick: &dyn Fn(&str) -> bool| {
            let mut found: Vec<String> = atoms
                .iter()
                .flat_map(|(_, by)| by.iter().filter(|b| pick(b)).cloned())
                .collect();
            found.sort();
            found.dedup();
            found
        };
        self.slots
            .iter()
            .filter_map(|slot| {
                let (newest, atoms) = slot.held_back()?;
                let consumers = named(&atoms, &seeded);
                let node = slot.node();
                let kept = named(&atoms, &|by| {
                    self.holds.iter().any(|h| h.consumer == by)
                        || (!seeded(by) && self.stuck.contains(&(node.clone(), by.to_string())))
                });
                (!consumers.is_empty() || !kept.is_empty()).then(|| HeldByRebuild {
                    slot: slot.node(),
                    chosen: slot.chosen().map(|c| c.version.clone()).unwrap_or_default(),
                    newest: newest.to_string(),
                    atoms: atoms.iter().map(|(a, _)| a.clone()).collect(),
                    consumers,
                    kept,
                })
            })
            .collect()
    }

    /// Whether the plan leaves the installed package `cpv` as it is: it is
    /// the version the walk chose in its slot, and not built again.
    fn keeps(&self, cpv: &str) -> bool {
        self.slots.iter().any(|s| {
            s.installed.as_deref().is_some_and(|have| {
                s.chosen().is_some_and(|c| c.version == have)
                    && !self.rebuilds.contains(&s.node())
                    && cpv
                        .strip_prefix(s.cp.as_str())
                        .and_then(|v| v.strip_prefix('-'))
                        == Some(have)
            })
        })
    }

    /// The holds that packages the walk keeps as installed put on a provider
    /// no version of which satisfies everybody: each asks for the installed
    /// version, and only packages the plan can move ask for another.
    fn walked_holds(&self, follows: &dyn Fn(&str, &SlotSet) -> bool) -> Vec<Hold> {
        let mut holds: BTreeMap<String, Hold> = BTreeMap::new();
        for slot in self.invalid() {
            let Some(have) = slot.installed.as_deref() else {
                continue;
            };
            let held = format!("{}-{have}:{}", slot.cp, slot.slot);
            let meets = |atom: &str| {
                let base = portage_dep::without_use(atom);
                let base = base.split("::").next().unwrap_or(base);
                portage_dep::match_from_list(base, &[held.as_str()]).is_some_and(|m| !m.is_empty())
            };
            let (met, unmet): (Vec<_>, Vec<_>) = slot.atoms.iter().partition(|(a, _)| meets(a));
            if unmet.iter().any(|(_, by)| by.iter().any(|b| self.keeps(b))) {
                continue;
            }
            let provider = split_cp(&slot.cp);
            for (atom, by) in met {
                for consumer in by.iter().filter(|b| self.keeps(b) && !follows(b, slot)) {
                    let hold = holds.entry(consumer.clone()).or_insert_with(|| Hold {
                        consumer: consumer.clone(),
                        atoms: Vec::new(),
                        providers: Vec::new(),
                    });
                    hold.atoms.push(atom.clone());
                    if !hold.providers.contains(&provider) {
                        hold.providers.push(provider.clone());
                    }
                }
            }
        }
        holds.into_values().collect()
    }

    /// The kept consumers of each held slot that no visible version of
    /// theirs can take to its newest version.
    fn stuck_consumers(
        &self,
        follows: &dyn Fn(&str, &SlotSet) -> bool,
    ) -> BTreeSet<(String, String)> {
        let mut stuck = BTreeSet::new();
        for slot in self.slots.iter().filter(|s| s.installed.is_some()) {
            let Some((_, atoms)) = slot.held_back() else {
                continue;
            };
            for consumer in atoms.iter().flat_map(|(_, by)| by) {
                if self.keeps(consumer) && !follows(consumer, slot) {
                    stuck.insert((slot.node(), consumer.clone()));
                }
            }
        }
        stuck
    }

    /// Slots no visible version satisfies the requesters of.
    pub fn invalid(&self) -> impl Iterator<Item = &SlotSet> {
        self.slots.iter().filter(|s| s.invalid)
    }
}

/// A held provider that a package the plan would install cannot live with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldRefusal {
    /// `cat/pkg` that has no version accepting the held provider.
    pub dropped: String,
    /// `cat/pkg-ver` of the installed consumer that holds the provider.
    pub consumer: String,
    /// `cat/pkg` of the held provider.
    pub provider: String,
}

/// A version the plan passes over for an older one: it needs a held provider,
/// or a package the plan leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassedOver {
    /// `cat/pkg-ver` passed over.
    pub cpv: String,
    /// `cat/pkg` it needs.
    pub needs: String,
    /// Whether `needs` is the held provider itself, else it is left out.
    pub held: bool,
    /// `cat/pkg-ver` of the installed consumer behind that.
    pub consumer: String,
}

/// A slot held below its newest version by a rebuilt consumer
/// ([`World::held_by_rebuilds`]).
#[derive(Debug, PartialEq, Eq)]
pub struct HeldByRebuild {
    pub slot: String,
    pub chosen: String,
    pub newest: String,
    pub atoms: Vec<String>,
    /// The consumers the plan rebuilds.
    pub consumers: Vec<String>,
    /// The consumers the plan keeps as they are ([`Hold`]).
    pub kept: Vec<String>,
}

/// The seed atoms: `@world` and the sets named in `opts.extra_sets`.
///
/// # Errors
/// The repositories or the configuration cannot be read.
pub fn seeds(opts: &Options) -> Result<BTreeSet<String>, String> {
    let repos = portage_repo::find_repos_quiet(&opts.config_root).map_err(|e| e.to_string())?;
    let config = load_config(&opts.config_root, &opts.root, &repos)?;
    world_atoms(opts, &repos, &config)
}

/// Follows `@world` and its dependencies and orders the versions of every slot.
///
/// # Errors
/// The repositories or the configuration cannot be read.
pub fn analyse(opts: &Options) -> Result<World, String> {
    analyse_banned(opts, &BTreeSet::new())
}

/// [`analyse`] that never picks the `cat/pkg-ver` versions in `banned`.
fn analyse_banned(opts: &Options, banned: &BTreeSet<String>) -> Result<World, String> {
    let repos = portage_repo::find_repos_quiet(&opts.config_root).map_err(|e| e.to_string())?;
    let config = load_config(&opts.config_root, &opts.root, &repos)?;
    let ctx = (&repos[..], &config);
    let mut pins = Pins {
        banned: banned.clone(),
        ..Pins::default()
    };
    let mut refusals: Vec<HoldRefusal> = Vec::new();
    let mut left_out: Vec<HoldRefusal> = Vec::new();
    let mut passed_over: Vec<PassedOver> = Vec::new();
    let mut world = analyse_with(opts, ctx, &pins)?;
    // Whether some visible version of `consumer` lives with the newest
    // version of `slot`.
    let follows = |consumer: &str, slot: &SlotSet| {
        let (Some((category, package, version)), Some(newest)) =
            (portage_repo::split_cpv(consumer), slot.newest_visible())
        else {
            return false;
        };
        portage_repo::holder_follows(portage_repo::HolderFollowArgs {
            repos: &repos,
            config_root: &opts.config_root,
            config: &config,
            root: &opts.root,
            holder: &(category, package, version),
            provider: &split_cp(&slot.cp),
            // match-str-ok: partial form (no ::repo) built from the newest candidate's fields
            new_provider: &format!(
                "{}-{}:{}/{}",
                slot.cp, newest.version, slot.slot, newest.sub_slot
            ),
            with_bdeps: opts.with_bdeps,
        })
    };
    // A consumer no version of which can follow the upgrade keeps the provider
    // where it is. A package the plan installs that needs the new provider
    // moves to an older version. With none, it is left out of the plan, or
    // the plan is refused when the user named it.
    while let Some(next) = world
        .holdable
        .iter()
        .cloned()
        .chain(world.walked_holds(&follows))
        .find(|h| !pins.holds.iter().any(|k| k.consumer == h.consumer))
    {
        pins.holds.push(next.clone());
        world = analyse_with(opts, ctx, &pins)?;
        while let Some(conflict) = hold_conflict(&world, &next, &pins) {
            let refusal = |dropped: String| HoldRefusal {
                dropped,
                consumer: next.consumer.clone(),
                provider: conflict.provider.clone(),
            };
            if conflict.movers.is_empty() {
                refusals.push(refusal(conflict.asked.join(", ")));
                break;
            }
            pins.banned.extend(conflict.movers.iter().cloned());
            passed_over.extend(conflict.movers.iter().map(|cpv| PassedOver {
                cpv: cpv.clone(),
                needs: conflict.provider.clone(),
                consumer: next.consumer.clone(),
                held: true,
            }));
            world = analyse_with(opts, ctx, &pins)?;
            for cp in gone_packages(&world, &conflict.movers) {
                if is_target(opts, &cp) {
                    refusals.push(refusal(cp));
                } else {
                    left_out.push(refusal(cp));
                }
            }
            if !refusals.is_empty() {
                break;
            }
        }
        if !refusals.is_empty() {
            break;
        }
    }
    // What needs a left-out package moves to a version that does not, or is
    // left out too: the plan never carries the unmet dependency.
    while refusals.is_empty() {
        let movers: Vec<(BTreeSet<String>, HoldRefusal)> = left_out
            .iter()
            .map(|why| (dependants(&world, &why.dropped, &pins), why.clone()))
            .filter(|(movers, _)| !movers.is_empty())
            .collect();
        if movers.is_empty() {
            break;
        }
        pins.banned
            .extend(movers.iter().flat_map(|(m, _)| m.iter().cloned()));
        world = analyse_with(opts, ctx, &pins)?;
        for (movers, why) in movers {
            passed_over.extend(movers.iter().map(|cpv| PassedOver {
                cpv: cpv.clone(),
                needs: why.dropped.clone(),
                consumer: why.consumer.clone(),
                held: false,
            }));
            for cp in gone_packages(&world, &movers) {
                let refusal = HoldRefusal {
                    dropped: cp,
                    ..why.clone()
                };
                if is_target(opts, &refusal.dropped) {
                    refusals.push(refusal);
                } else if !left_out.iter().any(|l| l.dropped == refusal.dropped) {
                    left_out.push(refusal);
                }
            }
        }
    }
    // A package with no version left is named as left out instead.
    passed_over.retain(|p| {
        !left_out.iter().any(|l| {
            p.cpv
                .strip_prefix(l.dropped.as_str())
                .and_then(|v| v.strip_prefix('-'))
                .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit()))
        })
    });
    world.passed_over = passed_over;
    world.stuck = world.stuck_consumers(&follows);
    world.holds = pins.holds;
    world.hold_refusals = refusals;
    world.left_out = left_out;
    Ok(world)
}

/// What the walk is told besides `@world`: the held consumers and the
/// versions it may not pick.
#[derive(Default)]
struct Pins {
    holds: Vec<Hold>,
    banned: BTreeSet<String>,
}

/// A held provider that ends `invalid`: the atoms its installed version does
/// not meet, and who asked for them.
struct HoldConflict {
    /// `cat/pkg` of the provider.
    provider: String,
    /// The atoms the held version does not meet.
    asked: Vec<String>,
    /// `cat/pkg-ver` of the packages the plan installs that asked for them
    /// and can still move to an older version.
    movers: BTreeSet<String>,
}

/// The conflict `hold` leaves in `world`, if a provider it names ends
/// `invalid`.
fn hold_conflict(world: &World, hold: &Hold, pins: &Pins) -> Option<HoldConflict> {
    let slot = world
        .slots
        .iter()
        .find(|s| s.invalid && hold.providers.contains(&split_cp(&s.cp)))?;
    let have = slot.installed.as_deref().unwrap_or_default();
    let held = format!("{}-{have}:{}", slot.cp, slot.slot);
    let mut asked = Vec::new();
    let mut movers = BTreeSet::new();
    for (atom, by) in &slot.atoms {
        let base = portage_dep::without_use(atom);
        let base = base.split("::").next().unwrap_or(base);
        if portage_dep::match_from_list(base, &[held.as_str()]).is_some_and(|m| !m.is_empty()) {
            continue;
        }
        asked.push(atom.clone());
        movers.extend(
            by.iter()
                .filter(|b| b.as_str() != "@world" && !b.contains(':'))
                .filter(|b| !pins.holds.iter().any(|h| &h.consumer == *b))
                .filter(|b| !pins.banned.contains(*b))
                .cloned(),
        );
        // A world atom that names the new provider cannot be moved.
        if by.iter().any(|b| b == "@world") {
            movers.clear();
            break;
        }
    }
    Some(HoldConflict {
        provider: slot.cp.clone(),
        asked,
        movers,
    })
}

/// The `cat/pkg` of each of `cpvs` that `world` installs no version of.
fn gone_packages(world: &World, cpvs: &BTreeSet<String>) -> BTreeSet<String> {
    cpvs.iter()
        .filter_map(|cpv| portage_repo::split_cpv(cpv))
        .map(|(category, package, _)| format!("{category}/{package}"))
        .filter(|cp| {
            !world
                .slots
                .iter()
                .any(|s| &s.cp == cp && s.chosen().is_some())
        })
        .collect()
}

/// `cat/pkg-ver` of the packages the plan changes that need `cp` in a way no
/// installed version of it meets.
fn dependants(world: &World, cp: &str, pins: &Pins) -> BTreeSet<String> {
    let slots = || world.slots.iter().filter(|s| s.cp == cp);
    let installed: Vec<String> = slots()
        .filter_map(|s| Some(format!("{cp}-{}:{}", s.installed.as_deref()?, s.slot)))
        .collect();
    let installed: Vec<&str> = installed.iter().map(String::as_str).collect();
    slots()
        .flat_map(|s| &s.atoms)
        .filter(|(atom, _)| {
            let base = portage_dep::without_use(atom);
            let base = base.split("::").next().unwrap_or(base);
            portage_dep::match_from_list(base, &installed).is_none_or(|m| m.is_empty())
        })
        .flat_map(|(_, by)| by)
        .filter(|b| b.as_str() != "@world" && !b.contains(':'))
        .filter(|b| !pins.holds.iter().any(|h| &h.consumer == *b))
        .filter(|b| !pins.banned.contains(*b) && !world.keeps(b))
        .cloned()
        .collect()
}

/// Whether the user names the package `cp` among the targets.
fn is_target(opts: &Options, cp: &str) -> bool {
    opts.targets
        .iter()
        .filter_map(|t| portage_dep::parse_atom(t))
        .any(|a| format!("{}/{}", a.category, a.package) == cp)
}

/// `(category, package)` of a `cat/pkg`.
fn split_cp(cp: &str) -> (String, String) {
    cp.split_once('/')
        .map_or_else(Default::default, |(c, p)| (c.to_string(), p.to_string()))
}

/// One analysis with the `holds` seeded as requesters of their pinned atoms.
fn analyse_with(
    opts: &Options,
    ctx: (&[RepoConfig], &Config),
    pins: &Pins,
) -> Result<World, String> {
    // A package that must be built again follows more dependencies, which
    // can need more rebuilds: walk again until the set stops growing.
    let mut rebuilds = BTreeSet::new();
    // What the first walk reaches from the world atoms; later walks are
    // seeded with rebuilds, so their `reached` is wider.
    let mut walked: Option<BTreeSet<String>> = None;
    loop {
        let mut world = walk(opts, ctx, &rebuilds, pins)?;
        world.walked = walked.get_or_insert_with(|| world.reached.clone()).clone();
        if !opts.rebuilds {
            world.bootstrap = bootstrap::select(&world, ctx.1);
            return Ok(world);
        }
        let mut stale = judge(opts, ctx, &world, &rebuilds, pins);
        if !stale.rebuild.is_subset(&rebuilds) {
            rebuilds.extend(stale.rebuild);
            continue;
        }
        // A rebuild seeded by an earlier pass whose binding is no longer
        // stale is needless unless dropping it moves the plan: try each.
        let moot: Vec<String> = rebuilds.difference(&stale.rebuild).cloned().collect();
        for node in moot.into_iter().filter(|_| !opts.emptytree) {
            let mut trial = rebuilds.clone();
            trial.remove(&node);
            let mut again = walk(opts, ctx, &trial, pins)?;
            again.walked.clone_from(&world.walked);
            let judged = judge(opts, ctx, &again, &trial, pins);
            if judged.rebuild.is_subset(&trial) {
                (rebuilds, world, stale) = (trial, again, judged);
            }
        }
        world.rebuilds = rebuilds;
        world.refused = stale.refused;
        world.abandoned = stale.abandoned;
        world.abandoned_pins = stale.abandoned_pins;
        world.holdable = stale.holdable;
        world.bootstrap = bootstrap::select(&world, ctx.1);
        return Ok(world);
    }
}

/// The stale bindings (and, with `newuse`, the changed USE) of the kept packages.
fn judge(
    opts: &Options,
    (repos, config): (&[RepoConfig], &Config),
    world: &World,
    rebuilds: &BTreeSet<String>,
    pins: &Pins,
) -> rebuild::StaleBindings {
    let mut stale = if opts.emptytree {
        rebuild::StaleBindings {
            rebuild: rebuild::every_kept(world, &opts.root),
            refused: Vec::new(),
            holdable: Vec::new(),
            abandoned: BTreeSet::new(),
            abandoned_pins: Vec::new(),
        }
    } else {
        let memos = Memos::new(
            repos,
            &opts.root,
            opts.with_bdeps,
            rebuilds.clone(),
            opts.rebuilds,
        )
        .with_pins(pins);
        rebuild::slot_operator(world, (&opts.root, &opts.config_root), &memos, config)
    };
    if opts.newuse {
        stale
            .rebuild
            .extend(rebuild::changed_use(world, &opts.root, config));
    }
    stale
}

/// One walk of `@world`, with the `rebuilds` followed as built packages.
fn walk(
    opts: &Options,
    (repos, config): (&[RepoConfig], &Config),
    rebuilds: &BTreeSet<String>,
    pins: &Pins,
) -> Result<World, String> {
    let memo = Memos::new(
        repos,
        &opts.root,
        opts.with_bdeps,
        rebuilds.clone(),
        opts.rebuilds,
    )
    .with_pins(pins);
    let seeds = world_atoms(opts, repos, config)?;

    // atom -> who asked for it.
    let mut requesters: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for seed in &seeds {
        requesters
            .entry(seed.clone())
            .or_default()
            .insert("@world".into());
    }
    let sets: Vec<String> = seeds.iter().cloned().collect();
    let mut frontier: Vec<String> = seeds.into_iter().collect();
    // A package the plan builds again is followed even when the world does
    // not reach it; it asks for itself.
    if !opts.emptytree {
        for node in rebuilds {
            if !frontier.contains(node) {
                requesters
                    .entry(node.clone())
                    .or_default()
                    .insert(node.clone());
                frontier.push(node.clone());
            }
        }
    }
    // A held consumer stays as it is: its recorded pins ask for the provider.
    for hold in &pins.holds {
        for atom in &hold.atoms {
            requesters
                .entry(atom.clone())
                .or_default()
                .insert(hold.consumer.clone());
            if !frontier.contains(atom) {
                frontier.push(atom.clone());
            }
        }
    }
    let mut done: BTreeSet<String> = BTreeSet::new();
    let mut unmatched: BTreeSet<String> = BTreeSet::new();
    // atom -> the slots it reaches; slot -> the atoms it depends on.
    let mut atom_nodes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut node_atoms: BTreeMap<String, BTreeMap<String, u8>> = BTreeMap::new();

    while !frontier.is_empty() {
        let results = parallel_map(&frontier, opts.threads, |atom| {
            process_atom(atom, repos, config, &memo)
        });
        let mut next = BTreeSet::new();
        for (atom, res) in frontier.iter().zip(results) {
            done.insert(atom.clone());
            if res.unmatched {
                unmatched.insert(atom.clone());
            }
            for (by, node, deps) in res.per_slot {
                atom_nodes
                    .entry(atom.clone())
                    .or_default()
                    .insert(node.clone());
                let kinds = node_atoms.entry(node).or_default();
                for (dep, mask) in deps.iter() {
                    *kinds.entry(dep.clone()).or_default() |= mask;
                }
                for dep in deps.keys().cloned() {
                    requesters
                        .entry(dep.clone())
                        .or_default()
                        .insert(by.clone());
                    if !done.contains(&dep) {
                        next.insert(dep);
                    }
                }
            }
        }
        frontier = next.into_iter().collect();
    }

    // Second pass, one job per package.
    let mut by_cp: BTreeMap<(String, String), Vec<&String>> = BTreeMap::new();
    for atom in &done {
        if let Some(a) = portage_dep::parse_atom(atom) {
            by_cp.entry((a.category, a.package)).or_default().push(atom);
        }
    }
    let jobs: Vec<_> = by_cp.into_iter().collect();
    let unreadable = unreadable_of(&jobs, repos, opts.threads);
    let ctx = reorder::Ctx {
        requesters: &requesters,
        repos,
        config,
        memo: &memo,
        unique: opts.unique,
    };
    let reordered: Vec<Vec<reorder::SlotSet>> =
        parallel_map(&jobs, opts.threads, |((cat, pkg), atoms)| {
            reorder::reorder(cat, pkg, atoms, &ctx)
        });

    let slots: Vec<SlotSet> = reordered.into_iter().flatten().collect();
    let unmatched = unmatched
        .into_iter()
        .map(|atom| {
            let by = requesters
                .get(&atom)
                .map_or_else(Vec::new, |r| r.iter().cloned().collect());
            (atom, by)
        })
        .collect();
    let reached: BTreeSet<String> = atom_nodes.values().flatten().cloned().collect();
    let planned_use = planned_use(&slots, &reached, rebuilds, config);
    // slot -> the slots it depends on (itself left out).
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut edge_kinds: BTreeMap<(String, String), u8> = BTreeMap::new();
    for (node, atoms) in &node_atoms {
        let to = edges.entry(node.clone()).or_default();
        for (atom, mask) in atoms {
            for dep in atom_nodes.get(atom).into_iter().flatten() {
                if dep != node {
                    to.insert(dep.clone());
                    *edge_kinds.entry((node.clone(), dep.clone())).or_default() |= mask;
                }
            }
        }
    }
    Ok(World {
        sets,
        atoms: done.len(),
        slots,
        unmatched,
        edges,
        edge_kinds,
        reached,
        walked: BTreeSet::new(),
        rebuilds: BTreeSet::new(),
        refused: Vec::new(),
        abandoned: BTreeSet::new(),
        abandoned_pins: Vec::new(),
        holds: Vec::new(),
        stuck: BTreeSet::new(),
        holdable: Vec::new(),
        hold_refusals: Vec::new(),
        left_out: Vec::new(),
        passed_over: Vec::new(),
        planned_use,
        bootstrap: None,
        unreadable,
        node_atoms,
        atom_nodes,
    })
}

/// The enabled USE of the chosen version of every reached slot a plan changes.
fn planned_use(
    slots: &[SlotSet],
    reached: &BTreeSet<String>,
    rebuilds: &BTreeSet<String>,
    config: &Config,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut out = BTreeMap::new();
    for slot in slots {
        let Some(best) = slot.chosen() else { continue };
        if !reached.contains(&slot.node())
            || (slot.change().is_none() && !rebuilds.contains(&slot.node()))
        {
            continue;
        }
        let (category, package) = slot.cp.split_once('/').unwrap_or_default();
        let flags = portage_repo::effective_use_flags(EffectiveUseFlagsArgs {
            config,
            iuse: &best.iuse,
            keywords: &best.keywords,
            candidate_str: &best.match_str(category, package),
            build_id: None,
            category,
            package,
            eapi: &best.eapi,
            masked_use: &best.masked_use,
            restrict: &best.restrict,
            properties: &best.properties,
        });
        out.insert(slot.node(), flags.iter().cloned().collect());
    }
    out
}

/// The unreadable ebuilds of every reached package, sorted and unique.
fn unreadable_of<T: Sync>(
    jobs: &[((String, String), T)],
    repos: &[RepoConfig],
    threads: usize,
) -> Vec<String> {
    let found = parallel_map(jobs, threads, |((cat, pkg), _)| {
        portage_repo::unreadable_ebuilds(repos, cat, pkg)
    });
    let mut all: Vec<String> = found.into_iter().flatten().collect();
    all.sort();
    all.dedup();
    all
}

/// index; results keep the order of `items`.
fn parallel_map<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let out = Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|s| {
        for _ in 0..threads.min(items.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, AtomicOrdering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let r = f(item);
                    out.lock().expect("results lock").push((i, r));
                }
            });
        }
    });
    let mut out = out.into_inner().expect("results lock");
    out.sort_by_key(|(i, _)| *i);
    out.into_iter().map(|(_, r)| r).collect()
}

/// The best ebuild of every slot the atom matches (visible first, then
/// highest version, then highest repo priority) and its dependency atoms.
fn process_atom(atom_str: &str, repos: &[RepoConfig], config: &Config, memo: &Memos) -> AtomResult {
    let empty = |unmatched| AtomResult {
        per_slot: Vec::new(),
        unmatched,
    };
    let Some(atom) = portage_dep::parse_atom(atom_str) else {
        return empty(false);
    };
    let Ok(all) = portage_repo::list_candidates(repos, &atom.category, &atom.package) else {
        return empty(true);
    };
    let mut best: BTreeMap<&str, (&Candidate, bool)> = BTreeMap::new();
    for c in all
        .iter()
        .filter(|c| memo.atom_matches(atom_str, c, (&atom.category, &atom.package), config))
    {
        let visible = memo.visible(c, &atom.category, &atom.package, config);
        let slot = best.entry(c.slot.as_str()).or_insert((c, visible));
        if rank(c, visible, slot.0, slot.1) == Ordering::Greater {
            *slot = (c, visible);
        }
    }
    let unmatched = best.is_empty();
    if atom.slot.is_none() {
        let cp = format!("{}/{}", atom.category, atom.package);
        narrow_slotless(
            &mut best,
            memo.installed_slots.get(&cp),
            memo.newest_slot,
            |a, b| rank(a.0, a.1, b.0, b.1),
        );
    }
    AtomResult {
        per_slot: best
            .into_values()
            // A masked best is never installed: its dependencies don't count.
            .filter(|(_, visible)| *visible)
            .map(|(c, _)| {
                (
                    format!("{}/{}-{}", atom.category, atom.package, c.version),
                    format!("{}/{}:{}", atom.category, atom.package, c.slot),
                    memo.deps(c, &atom.category, &atom.package, config),
                )
            })
            .collect(),
        unmatched,
    }
}

/// An atom without a slot is one requirement, not one per slot. A check is
/// met by the visible slots already installed, else by the best slot alone;
/// a plan names the best slot alone, so the newest version wins.
fn narrow_slotless<T>(
    best: &mut BTreeMap<&str, (T, bool)>,
    installed: Option<&HashSet<String>>,
    newest_slot: bool,
    cmp: impl Fn(&(T, bool), &(T, bool)) -> Ordering,
) {
    if best.len() < 2 {
        return;
    }
    let keep: Vec<&str> = if newest_slot {
        Vec::new()
    } else {
        best.iter()
            .filter(|(slot, (_, visible))| {
                *visible
                    && installed.is_some_and(|h| h.contains(slot.split('/').next().unwrap_or(slot)))
            })
            .map(|(slot, _)| *slot)
            .collect()
    };
    if keep.is_empty() {
        let top = best
            .iter()
            .max_by(|a, b| cmp(a.1, b.1))
            .map(|(slot, _)| *slot);
        best.retain(|slot, _| Some(*slot) == top);
    } else {
        best.retain(|slot, _| keep.contains(slot));
    }
}

/// `Greater` when `a` should come before `b`.
pub(crate) fn rank(a: &Candidate, av: bool, b: &Candidate, bv: bool) -> Ordering {
    av.cmp(&bv)
        .then_with(|| version_cmp(&a.version, &b.version))
        .then_with(|| a.repo_priority.cmp(&b.repo_priority))
}

pub(crate) fn version_cmp(a: &str, b: &str) -> Ordering {
    portage_versions::vercmp(a, b).map_or(Ordering::Equal, |n| n.cmp(&0))
}

fn load_config(config_root: &Path, root: &Path, repos: &[RepoConfig]) -> Result<Config, String> {
    let main = repos
        .iter()
        .find(|r| r.is_main)
        .ok_or("no main repo found in repos.conf")?;
    let overlays: Vec<(String, PathBuf)> = repos
        .iter()
        .filter(|r| !r.is_main)
        .map(|r| (r.name.clone(), r.location.clone()))
        .collect();
    let masters = repos
        .iter()
        .map(|r| (r.name.clone(), r.masters.clone()))
        .collect();
    let aliases: Vec<(String, PathBuf)> = repos
        .iter()
        .flat_map(|r| r.aliases.iter().map(|a| (a.clone(), r.location.clone())))
        .collect();
    portage_profile::resolve_config(ResolveConfigArgs {
        config_root,
        main_repo_location: &main.location,
        overlay_repos: &overlays,
        repo_aliases: &aliases,
        main_repo_name: &main.name,
        repo_masters: &masters,
        eroot: root,
    })
    .map_err(|e| e.to_string())
}

/// The atoms of the three sets `@world` is made of.
pub struct SeedSets {
    pub system: BTreeSet<String>,
    pub profile: BTreeSet<String>,
    /// The world file and every set named in `world_sets`.
    pub selected: BTreeSet<String>,
}

/// `@system`, `@profile` and `@selected`, each on its own.
///
/// # Errors
/// The repositories, the configuration or a set cannot be read.
pub fn seed_sets(opts: &Options) -> Result<SeedSets, String> {
    let repos = portage_repo::find_repos_quiet(&opts.config_root).map_err(|e| e.to_string())?;
    let config = load_config(&opts.config_root, &opts.root, &repos)?;
    let selected = SetResolver::new(&opts.root, &opts.config_root, &repos, &config)
        .expand_set("selected")
        .map_err(|e| e.to_string())?
        .atoms
        .into_iter()
        .filter(|a| portage_dep::parse_atom(a).is_some())
        .collect();
    Ok(SeedSets {
        system: system_atoms(&config),
        profile: profile_atoms(&config),
        selected,
    })
}

fn system_atoms(config: &Config) -> BTreeSet<String> {
    config
        .system_packages
        .iter()
        .map(|a| a.trim_start_matches('*').to_string())
        .filter(|a| portage_dep::parse_atom(a).is_some())
        .collect()
}

fn profile_atoms(config: &Config) -> BTreeSet<String> {
    config
        .profile_packages
        .iter()
        .filter(|a| portage_dep::parse_atom(a).is_some())
        .cloned()
        .collect()
}

/// The seed atoms: `opts.targets` when given, else `@world` as
/// `portage.conf` defines it (`@profile @selected @system`: the world file,
/// every set named in `world_sets` expanded through `sets.conf`, `@system`
/// and `@profile`), plus `opts.extra_sets` either way.
fn world_atoms(
    opts: &Options,
    repos: &[RepoConfig],
    config: &Config,
) -> Result<BTreeSet<String>, String> {
    let (root, config_root) = (&opts.root, &opts.config_root);
    let mut atoms = BTreeSet::new();
    let sets = SetResolver::new(root, config_root, repos, config);
    let expand = |name: &str| sets.expand_set(name).map_err(|e| e.to_string());
    let world = ["@world".to_string()];
    let targets = if opts.targets.is_empty() {
        &world[..]
    } else {
        &opts.targets[..]
    };
    for target in targets {
        match target.as_str() {
            "@world" => {
                atoms.extend(expand("selected")?.atoms);
                atoms.extend(system_atoms(config));
                atoms.extend(profile_atoms(config));
            }
            "@system" => atoms.extend(system_atoms(config)),
            "@profile" => atoms.extend(profile_atoms(config)),
            other => match other.strip_prefix('@') {
                Some(name) => atoms.extend(expand(name)?.atoms),
                None => {
                    atoms.insert(other.to_string());
                }
            },
        }
    }
    for name in &opts.extra_sets {
        atoms.extend(expand(name)?.atoms);
    }
    atoms.retain(|a| portage_dep::parse_atom(a).is_some());
    Ok(atoms)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Slots as `(slot, version, visible)`; version is the rank.
    fn narrow(
        slots: &[(&'static str, u32, bool)],
        installed: &[&str],
        newest_slot: bool,
    ) -> Vec<&'static str> {
        let mut best: BTreeMap<&str, (u32, bool)> =
            slots.iter().map(|&(s, v, vis)| (s, (v, vis))).collect();
        let have: HashSet<String> = installed.iter().map(|s| s.to_string()).collect();
        narrow_slotless(&mut best, Some(&have), newest_slot, |a, b| {
            a.1.cmp(&b.1).then(a.0.cmp(&b.0))
        });
        best.into_keys().collect()
    }

    #[test]
    fn installed_slot_meets_the_atom() {
        // 1.90 is installed; the newer 1.99 is not needed for a slotless atom.
        assert_eq!(
            narrow(&[("1.90", 90, true), ("1.99", 99, true)], &["1.90"], false),
            ["1.90"]
        );
    }

    /// Charter property 3: a plan names the newest slot even when an older
    /// one is installed; the installed slot is listed only when another atom
    /// reaches it.
    #[test]
    fn plan_mode_takes_the_best_slot_only_even_when_an_older_one_is_installed() {
        assert_eq!(
            narrow(&[("1.90", 90, true), ("1.99", 99, true)], &["1.90"], true),
            ["1.99"]
        );
    }

    #[test]
    fn every_installed_slot_is_kept() {
        assert_eq!(
            narrow(
                &[("1", 1, true), ("2", 2, true), ("3", 3, true)],
                &["1", "3"],
                false,
            ),
            ["1", "3"]
        );
    }

    #[test]
    fn nothing_installed_takes_the_best_slot_only() {
        assert_eq!(
            narrow(&[("1.90", 90, true), ("1.99", 99, true)], &[], false),
            ["1.99"]
        );
    }

    #[test]
    fn a_visible_slot_beats_a_higher_masked_one() {
        // The experiment's `rank` puts visible first; so does the cmp here.
        let mut best: BTreeMap<&str, (u32, bool)> =
            [("a", (5, false)), ("b", (1, true))].into_iter().collect();
        narrow_slotless(&mut best, None, false, |x, y| {
            x.1.cmp(&y.1).then(x.0.cmp(&y.0))
        });
        assert_eq!(best.into_keys().collect::<Vec<_>>(), ["b"]);
    }

    #[test]
    fn an_installed_but_masked_slot_does_not_count() {
        assert_eq!(
            narrow(&[("1", 1, false), ("2", 2, true)], &["1"], false),
            ["2"]
        );
    }

    #[test]
    fn an_unchanged_installed_version_follows_runtime_edges_only() {
        assert_eq!(dependency_keys(false, Some("1.0"), "1.0"), RUNTIME_KEYS);
    }

    #[test]
    fn a_rebuilt_or_new_version_follows_every_edge() {
        assert_eq!(dependency_keys(false, Some("1.0"), "1.1"), DEP_KEYS);
        assert_eq!(dependency_keys(false, None, "1.0"), DEP_KEYS);
    }

    #[test]
    fn with_bdeps_follows_every_edge_even_when_unchanged() {
        assert_eq!(dependency_keys(true, Some("1.0"), "1.0"), DEP_KEYS);
    }

    fn flags(list: &[&str]) -> HashSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_use_dep_needs_the_flag_enabled() {
        let atom = "dev-libs/foo[ssl]";
        assert!(use_deps_hold(atom, "+ssl doc", &flags(&["ssl"])));
        assert!(!use_deps_hold(atom, "ssl doc", &flags(&[])));
    }

    #[test]
    fn a_negative_use_dep_needs_the_flag_disabled() {
        let atom = "dev-libs/foo[-ssl]";
        assert!(use_deps_hold(atom, "ssl", &flags(&[])));
        assert!(!use_deps_hold(atom, "ssl", &flags(&["ssl"])));
    }

    #[test]
    fn an_undeclared_flag_follows_the_default_or_fails() {
        assert!(!use_deps_hold("dev-libs/foo[ssl]", "doc", &flags(&[])));
        assert!(use_deps_hold("dev-libs/foo[ssl(+)]", "doc", &flags(&[])));
        assert!(!use_deps_hold("dev-libs/foo[ssl(-)]", "doc", &flags(&[])));
    }

    #[test]
    fn an_atom_without_use_deps_always_holds() {
        assert!(use_deps_hold("dev-libs/foo", "", &flags(&[])));
    }

    #[test]
    fn a_single_slot_is_left_alone() {
        assert_eq!(narrow(&[("0", 1, false)], &[], false), ["0"]);
    }

    /// The slots `parent` (`cat/pkg:0`) depends on, as the first pass followed them.
    fn edges_of(world: &World, parent: &str) -> BTreeSet<String> {
        world
            .edges
            .get(parent)
            .unwrap_or_else(|| panic!("{parent} was not followed"))
            .clone()
    }

    /// `odw0a` names one package per `*DEPEND` variable, and is given as a
    /// target while `@world` is empty: every edge carries its variable's bit.
    #[test]
    fn a_target_is_followed_and_each_edge_knows_its_dependency_kind() {
        let world = testkit::analyse_fixture_with(&[], &[], |o| {
            o.targets = vec!["dev-libs/odw0a".into()];
        });
        let kinds: Vec<(String, &str)> = world
            .edge_kinds
            .iter()
            .filter(|((from, _), _)| from == "dev-libs/odw0a:0")
            .map(|((_, to), mask)| {
                let key = DEP_KEYS[mask.trailing_zeros() as usize];
                assert_eq!(mask.count_ones(), 1);
                (to.clone(), key)
            })
            .collect();
        let expected = [
            ("dev-libs/odw0b:0", "DEPEND"),
            ("dev-libs/odw0c:0", "RDEPEND"),
            ("dev-libs/odw0d:0", "PDEPEND"),
            ("dev-libs/odw0e:0", "IDEPEND"),
            ("dev-libs/odw0f:0", "BDEPEND"),
        ]
        .map(|(to, key)| (to.to_string(), key));
        assert_eq!(kinds, expected);
    }

    fn set(slots: &[&str]) -> BTreeSet<String> {
        slots.iter().map(|s| s.to_string()).collect()
    }

    /// One parent per (form, own-flag state). Each asks for `w701flagon`
    /// (flag ON) and `w701flagoff` (flag OFF) with the same relative `[...]`,
    /// so which child it still reaches tells how the form was evaluated:
    /// `[flag]` reaches the ON child, `[-flag]` the OFF one, a dropped
    /// dependency both.
    fn relative_use_edges(form: &str, state: &str) -> BTreeSet<String> {
        let parent = format!("dev-libs/w701par-{form}-{state}");
        let world = testkit::analyse_fixture(&[&parent], &[]);
        edges_of(&world, &format!("{parent}:0"))
    }

    const ON: &str = "dev-libs/w701flagon:0";
    const OFF: &str = "dev-libs/w701flagoff:0";

    /// PMS `dependencies.tex`, "2-style and 4-style USE dependencies" (`[opt?]`) / charter property 1: `[flag?]` means `[flag]`
    /// when the asking package has the flag on and no constraint when off.
    #[test]
    fn a_use_dep_if_on_follows_the_asking_package_flag() {
        assert_eq!(relative_use_edges("ifp", "on"), set(&[ON]));
        assert_eq!(relative_use_edges("ifp", "off"), set(&[ON, OFF]));
    }

    /// PMS `dependencies.tex`, "2-style and 4-style USE dependencies" (`[!opt?]`) / charter property 1: `[!flag?]` means
    /// no constraint when the asker has the flag on and `[-flag]` when off.
    #[test]
    fn a_use_dep_if_off_follows_the_asking_package_flag() {
        assert_eq!(relative_use_edges("ifn", "on"), set(&[ON, OFF]));
        assert_eq!(relative_use_edges("ifn", "off"), set(&[OFF]));
    }

    /// PMS `dependencies.tex`, "2-style and 4-style USE dependencies" (`[opt=]`) / charter property 1: `[flag=]` copies the
    /// asking package's flag state.
    #[test]
    fn a_use_dep_equal_copies_the_asking_package_flag() {
        assert_eq!(relative_use_edges("eqp", "on"), set(&[ON]));
        assert_eq!(relative_use_edges("eqp", "off"), set(&[OFF]));
    }

    /// PMS `dependencies.tex`, "2-style and 4-style USE dependencies" (`[!opt=]`) / charter property 1: `[!flag=]` is the
    /// opposite of the asking package's flag state.
    #[test]
    fn a_use_dep_opposite_inverts_the_asking_package_flag() {
        assert_eq!(relative_use_edges("eqn", "on"), set(&[OFF]));
        assert_eq!(relative_use_edges("eqn", "off"), set(&[ON]));
    }

    /// Charter property 1: a `||` branch whose packages are installed is
    /// taken before an earlier branch that is merely available.
    #[test]
    fn an_installed_branch_is_taken_first() {
        let world = testkit::analyse_fixture(&["dev-libs/w701or"], &[("dev-libs/w701orb-1", "0")]);
        assert_eq!(
            edges_of(&world, "dev-libs/w701or:0"),
            set(&["dev-libs/w701orb:0"])
        );
    }

    /// Charter property 1: with no branch installed, the first visible
    /// branch is taken.
    #[test]
    fn with_nothing_installed_the_first_visible_branch_is_taken() {
        let world = testkit::analyse_fixture(&["dev-libs/w701or"], &[]);
        assert_eq!(
            edges_of(&world, "dev-libs/w701or:0"),
            set(&["dev-libs/w701ora:0"])
        );
    }

    /// Charter property 1: a first branch no visible ebuild satisfies
    /// (keyworded `~amd64`) yields to the next one.
    #[test]
    fn a_masked_first_branch_yields_to_the_next() {
        let world = testkit::analyse_fixture(&["dev-libs/w701orm"], &[]);
        assert_eq!(
            edges_of(&world, "dev-libs/w701orm:0"),
            set(&["dev-libs/w701orb:0"])
        );
    }

    /// Charter properties 1 and 5 (PMS, metadata cache: an entry may be
    /// missing): an ebuild whose metadata cannot be read is reported, not
    /// taken for a missing package.
    #[test]
    fn an_unreadable_ebuild_is_reported() {
        let tree = fixture_copy();
        let dir = tree.path().join("repo/dev-libs/w692unread");
        std::fs::create_dir_all(&dir).expect("package dir");
        std::fs::write(
            dir.join("w692unread-1.ebuild"),
            "EAPI=8\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\n",
        )
        .expect("ebuild without a cache entry");
        for threads in [1, 4] {
            let world = testkit::analyse_fixture_with(&["dev-libs/w692unread"], &[], |o| {
                o.config_root = tree.path().to_path_buf();
                o.threads = threads;
            });
            assert_eq!(world.unreadable, ["dev-libs/w692unread-1"]);
            assert_eq!(
                world.unreadable_for("dev-libs/w692unread"),
                ["dev-libs/w692unread-1"]
            );
        }
    }

    /// A private copy of the fixture tree, to add ebuilds to.
    fn fixture_copy() -> tempfile::TempDir {
        let tree = tempfile::tempdir_in("/var/tmp").expect("temporary config root");
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/.");
        let copied = std::process::Command::new("cp")
            .arg("-a")
            .arg(fixtures)
            .arg(tree.path())
            .status();
        assert!(copied.expect("cp runs").success());
        tree
    }

    /// A repository ebuild with its md5-cache entry, in the tree copy `root`.
    fn add_ebuild(root: &Path, cpv: &str, slot: &str, rdepend: &str) {
        add_ebuild_fields(root, cpv, slot, &[("RDEPEND", rdepend)]);
    }

    /// An ebuild like [`add_ebuild`], with arbitrary metadata variables
    /// (`BDEPEND`, `DEPEND`, ...) besides `EAPI`, `SLOT` and `KEYWORDS`.
    fn add_ebuild_fields(root: &Path, cpv: &str, slot: &str, fields: &[(&str, &str)]) {
        let (category, pf) = cpv.split_once('/').expect("category/pf");
        let package = pf.rsplit_once('-').expect("pf").0;
        let mut vars = vec![("EAPI", "8"), ("SLOT", slot), ("KEYWORDS", "amd64")];
        vars.extend_from_slice(fields);
        let text: String = vars.iter().map(|(k, v)| format!("{k}=\"{v}\"\n")).collect();
        let dir = root.join("repo").join(category).join(package);
        std::fs::create_dir_all(&dir).expect("package dir");
        std::fs::write(dir.join(format!("{pf}.ebuild")), &text).expect("ebuild");
        let md5 = std::process::Command::new("md5sum")
            .arg(dir.join(format!("{pf}.ebuild")))
            .output()
            .expect("md5sum runs")
            .stdout;
        let md5 = String::from_utf8_lossy(&md5);
        let cache = root.join("repo/metadata/md5-cache").join(category);
        std::fs::create_dir_all(&cache).expect("cache dir");
        let mut entry: Vec<String> = vars.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
        entry.sort();
        let entry =
            entry.concat() + &format!("_md5_={}\n", md5.split(' ').next().unwrap_or_default());
        std::fs::write(cache.join(pf), entry).expect("cache entry");
    }

    /// PMS `dependencies.tex`, `sec:slot-dep`: a consumer is rebuilt when the plan
    /// moves the sub-slot its `:=` dependency recorded, or when the recorded
    /// sub-slot already differs from the installed provider's; a `:*` consumer, and
    /// one whose other recorded pins forbid the plan, are not.
    #[test]
    fn a_sub_slot_change_rebuilds_the_slot_operator_consumers_only() {
        let tree = fixture_copy();
        add_ebuild(tree.path(), "dev-libs/w693prov-2", "0/2", "");
        add_ebuild(tree.path(), "dev-libs/w693calm-1", "0/1", "");
        add_ebuild(
            tree.path(),
            "dev-libs/w693cons-1",
            "0",
            "dev-libs/w693prov:=",
        );
        add_ebuild(
            tree.path(),
            "dev-libs/w693star-1",
            "0",
            "dev-libs/w693prov:*",
        );
        add_ebuild(
            tree.path(),
            "dev-libs/w693stale-1",
            "0",
            "dev-libs/w693calm:=",
        );
        let world = [
            "dev-libs/w693cons",
            "dev-libs/w693star",
            "dev-libs/w693stale",
        ];
        let installed = [
            ("dev-libs/w693prov-1", "0/1"),
            ("dev-libs/w693calm-1", "0/1"),
            ("dev-libs/w693cons-1", "0"),
            ("dev-libs/w693star-1", "0"),
            ("dev-libs/w693stale-1", "0"),
        ];
        let world = testkit::analyse_fixture_with(&world, &installed, |o| {
            o.config_root = tree.path().to_path_buf();
            o.rebuilds = true;
            for (cpf, recorded) in [
                ("w693cons-1", "dev-libs/w693prov:0/1="),
                ("w693star-1", "dev-libs/w693prov:*"),
                ("w693stale-1", "dev-libs/w693calm:0/9="),
            ] {
                std::fs::write(
                    o.root.join("var/db/pkg/dev-libs").join(cpf).join("RDEPEND"),
                    recorded,
                )
                .expect("recorded RDEPEND");
            }
        });
        assert_eq!(
            world.rebuilds.iter().collect::<Vec<_>>(),
            ["dev-libs/w693cons:0", "dev-libs/w693stale:0"]
        );
    }

    /// PMS `dependencies.tex`, `sec:slot-dep`, charter property 1: a kept
    /// consumer whose recorded `:=` binding is stale is rebuilt even though
    /// the plan leaves its provider alone, unless the rebuild would hold a
    /// changed provider back (a recorded versioned dep forbids the chosen
    /// version) or the consumer has no visible ebuild; those two are refused
    /// and named, with the provider the binding names when it is installed.
    #[test]
    fn a_stale_binding_is_rebuilt_or_refused() {
        type Case<'a> = (
            &'a str,                            // case name
            &'a [(&'a str, &'a str, &'a str)],  // ebuilds: cpv, SLOT, "RDEPEND[;DEPEND]"
            &'a [(&'a str, &'a str)],           // installed: cpf, SLOT
            (&'a str, &'a str),                 // the consumer and its recorded RDEPEND
            &'a [&'a str],                      // expected rebuilds
            Option<(&'a str, Option<&'a str>)>, // expected refusal: atom, provider
            &'a [&'a str],                      // world atoms; empty means the consumer
        );
        let cases: [Case; 7] = [
            (
                "stale :=, provider left alone",
                &[
                    ("dev-libs/w741prov-2", "0/2", ""),
                    ("dev-libs/w741user-1", "0", "dev-libs/w741prov:="),
                ],
                &[("dev-libs/w741prov-2", "0/2"), ("dev-libs/w741user-1", "0")],
                ("w741user-1", "dev-libs/w741prov:0/1="),
                &["dev-libs/w741user:0"],
                None,
                &[],
            ),
            (
                "a pin the tree lets go is rebuilt",
                &[
                    ("dev-libs/w741core-2", "0/2", ""),
                    ("dev-libs/w741user-1", "0", "dev-libs/w741core"),
                ],
                &[("dev-libs/w741core-1", "0/1"), ("dev-libs/w741user-1", "0")],
                ("w741user-1", "=dev-libs/w741core-1* dev-libs/w741core:0/9="),
                &["dev-libs/w741user:0"],
                None,
                &[],
            ),
            (
                "no visible ebuild for the consumer",
                &[("dev-libs/w741prov-2", "0/2", "")],
                &[("dev-libs/w741prov-2", "0/2"), ("dev-libs/w741gone-1", "0")],
                ("w741gone-1", "dev-libs/w741prov:0/1="),
                &[],
                Some(("dev-libs/w741prov:0/1=", None)),
                &[],
            ),
            (
                "the tree pins the old provider too",
                &[
                    ("dev-libs/w741core-1", "0/1", ""),
                    ("dev-libs/w741core-2", "0/2", ""),
                    ("dev-libs/w741user-1", "0", ";=dev-libs/w741core-1*"),
                    ("dev-libs/w741pull-1", "0", ">=dev-libs/w741core-2"),
                ],
                &[("dev-libs/w741core-1", "0/1"), ("dev-libs/w741user-1", "0")],
                ("w741user-1", "=dev-libs/w741core-1* dev-libs/w741core:0/9="),
                &[],
                Some(("=dev-libs/w741core-1*", Some("dev-libs/w741core-2"))),
                &["dev-libs/w741user", "dev-libs/w741pull"],
            ),
            (
                "a pin the tree lets go is rebuilt outside the walk too",
                &[
                    ("dev-libs/w741core-2", "0/2", ""),
                    ("dev-libs/w741user-1", "0", "dev-libs/w741core"),
                ],
                &[("dev-libs/w741core-1", "0/1"), ("dev-libs/w741user-1", "0")],
                ("w741user-1", "=dev-libs/w741core-1* dev-libs/w741core:0/1="),
                &["dev-libs/w741user:0"],
                None,
                &["dev-libs/w741core"],
            ),
            (
                "two pins, the tree lets one go: refused on the other",
                &[
                    ("dev-libs/w741core-2", "0/2", ""),
                    ("dev-libs/w741side-1", "0/1", ""),
                    ("dev-libs/w741side-2", "0/2", ""),
                    (
                        "dev-libs/w741user-1",
                        "0",
                        "dev-libs/w741core;=dev-libs/w741side-1*",
                    ),
                    ("dev-libs/w741pull-1", "0", ">=dev-libs/w741side-2"),
                ],
                &[
                    ("dev-libs/w741core-1", "0/1"),
                    ("dev-libs/w741side-1", "0/1"),
                    ("dev-libs/w741user-1", "0"),
                ],
                (
                    "w741user-1",
                    "=dev-libs/w741core-1* =dev-libs/w741side-1* dev-libs/w741core:0/9=",
                ),
                &[],
                Some(("=dev-libs/w741side-1*", Some("dev-libs/w741side-2"))),
                &["dev-libs/w741user", "dev-libs/w741pull"],
            ),
            (
                "the tree follows the new provider through another || arm",
                &[
                    ("dev-libs/w741core-2", "0/2", ""),
                    ("dev-libs/w741alt-1", "0", ""),
                    (
                        "dev-libs/w741user-1",
                        "0",
                        "|| ( =dev-libs/w741core-1* dev-libs/w741alt ) dev-libs/w741core:=",
                    ),
                ],
                &[("dev-libs/w741core-1", "0/1"), ("dev-libs/w741user-1", "0")],
                ("w741user-1", "=dev-libs/w741core-1* dev-libs/w741core:0/1="),
                &["dev-libs/w741user:0"],
                None,
                &[],
            ),
        ];
        for (name, ebuilds, installed, (consumer, recorded), rebuilds, refusal, world_atoms) in
            cases
        {
            let tree = fixture_copy();
            for (cpv, slot, text) in ebuilds {
                let (rdepend, depend) = text.split_once(';').unwrap_or((text, ""));
                let fields: Vec<(&str, &str)> = [("RDEPEND", rdepend), ("DEPEND", depend)]
                    .into_iter()
                    .filter(|(_, v)| !v.is_empty())
                    .collect();
                add_ebuild_fields(tree.path(), cpv, slot, &fields);
            }
            let atom = format!("dev-libs/{}", consumer.rsplit_once('-').unwrap().0);
            let atoms: Vec<&str> = if world_atoms.is_empty() {
                vec![atom.as_str()]
            } else {
                world_atoms.to_vec()
            };
            let world = testkit::analyse_fixture_with(&atoms, installed, |o| {
                o.config_root = tree.path().to_path_buf();
                o.rebuilds = true;
                std::fs::write(
                    o.root
                        .join("var/db/pkg/dev-libs")
                        .join(consumer)
                        .join("RDEPEND"),
                    recorded,
                )
                .expect("recorded RDEPEND");
            });
            assert_eq!(
                world.rebuilds.iter().collect::<Vec<_>>(),
                rebuilds,
                "{name}"
            );
            let expected: Vec<crate::rebuild::RefusedBinding> = refusal
                .into_iter()
                .map(|(atom, provider)| crate::rebuild::RefusedBinding {
                    consumer: format!("dev-libs/{}", consumer.rsplit_once('-').unwrap().0),
                    atom: atom.to_string(),
                    provider: provider.map(str::to_string),
                })
                .collect();
            assert_eq!(world.refused, expected, "{name}");
        }
    }

    /// `(cpv, slot, extra ebuild variables)` of one scratch ebuild.
    type TestEbuild<'a> = (&'a str, &'a str, &'a [(&'a str, &'a str)]);

    /// One scratch world for the consumer-outside-the-walk tests: `ebuilds`
    /// are added to a copy of the fixture tree, `installed` to the VDB, and
    /// `recorded` writes `(cpf, key, text)` into the installed entries. A
    /// depclean keeps every installed package: the world also holds a package
    /// with no ebuild left that needs them all.
    fn outside_world(
        world_atoms: &[&str],
        ebuilds: &[TestEbuild],
        installed: &[(&str, &str)],
        recorded: &[(&str, &str, &str)],
    ) -> World {
        let needed: Vec<String> = installed
            .iter()
            .map(|(cpf, _)| cpf.rsplit_once('-').unwrap().0.to_string())
            .collect();
        let needed = needed.join(" ");
        let world_atoms = [world_atoms, &["dev-libs/wkeeper"]].concat();
        let installed = [installed, &[("dev-libs/wkeeper-1", "0")]].concat();
        let recorded = [recorded, &[("wkeeper-1", "RDEPEND", needed.as_str())]].concat();
        unkept_world(&world_atoms, ebuilds, &installed, &recorded)
    }

    /// [`outside_world`] with nothing but `world_atoms` keeping a package.
    fn unkept_world(
        world_atoms: &[&str],
        ebuilds: &[TestEbuild],
        installed: &[(&str, &str)],
        recorded: &[(&str, &str, &str)],
    ) -> World {
        let tree = fixture_copy();
        for (cpv, slot, fields) in ebuilds {
            add_ebuild_fields(tree.path(), cpv, slot, fields);
        }
        testkit::analyse_fixture_with(world_atoms, installed, |o| {
            o.config_root = tree.path().to_path_buf();
            o.rebuilds = true;
            for (cpf, key, text) in recorded {
                std::fs::write(o.root.join("var/db/pkg/dev-libs").join(cpf).join(key), text)
                    .expect("recorded dependency");
            }
        })
    }

    const PROV_MOVES: [(&str, &str); 2] =
        [("dev-libs/w768prov-1", "0/1"), ("dev-libs/w768user-1", "0")];

    /// Charter property 5: a stale consumer the walk from `@world` does not
    /// reach is judged by its best visible ebuild, so the refusal names the
    /// recorded pin and the provider version, not "no visible ebuild".
    #[test]
    fn a_stale_consumer_outside_the_walk_is_judged_by_its_best_visible_ebuild() {
        let world = outside_world(
            &["dev-libs/w768prov"],
            &[
                ("dev-libs/w768prov-2", "0/2", &[]),
                (
                    "dev-libs/w768user-1",
                    "0",
                    &[("RDEPEND", "=dev-libs/w768prov-1*")],
                ),
            ],
            &PROV_MOVES,
            &[(
                "w768user-1",
                "RDEPEND",
                "=dev-libs/w768prov-1* dev-libs/w768prov:0/1=",
            )],
        );
        assert!(world.rebuilds.is_empty(), "{:?}", world.rebuilds);
        assert_eq!(
            world.refused,
            [crate::rebuild::RefusedBinding {
                consumer: "dev-libs/w768user".to_string(),
                atom: "=dev-libs/w768prov-1*".to_string(),
                provider: Some("dev-libs/w768prov-2".to_string()),
            }]
        );
    }

    /// One consumer outside the walk that records its tree's pin on the
    /// provider; `extra` adds ebuilds, `world_atoms` what `@world` holds.
    fn pinned_outside_world(world_atoms: &[&str], tree_dep: &str, extra: &[TestEbuild]) -> World {
        let user = [("RDEPEND", tree_dep)];
        let mut ebuilds: Vec<TestEbuild> = vec![
            ("dev-libs/w827prov-1", "0/1", &[]),
            ("dev-libs/w827prov-2", "0/2", &[]),
            ("dev-libs/w827user-1", "0", &user),
        ];
        ebuilds.extend_from_slice(extra);
        outside_world(
            world_atoms,
            &ebuilds,
            &[("dev-libs/w827prov-1", "0/1"), ("dev-libs/w827user-1", "0")],
            &[(
                "w827user-1",
                "RDEPEND",
                "=dev-libs/w827prov-1* dev-libs/w827prov:0/1=",
            )],
        )
    }

    /// Charter properties 1 and 5: a consumer outside the walk whose tree
    /// pins the provider, and which no version can follow, keeps the
    /// provider where it is. No rebuild row, no refusal, and the hold is named.
    #[test]
    fn a_pinned_consumer_outside_the_walk_with_no_route_holds_the_provider() {
        let world = pinned_outside_world(&["dev-libs/w827prov"], "=dev-libs/w827prov-1*", &[]);
        assert!(world.rebuilds.is_empty(), "{:?}", world.rebuilds);
        assert!(world.refused.is_empty(), "{:?}", world.refused);
        let held = world.held_by_rebuilds();
        assert_eq!(
            held,
            [HeldByRebuild {
                slot: "dev-libs/w827prov:0".into(),
                chosen: "1".into(),
                newest: "2".into(),
                atoms: vec!["=dev-libs/w827prov-1*".into()],
                consumers: Vec::new(),
                kept: vec!["dev-libs/w827user-1".into()],
            }]
        );
        let prov = world.slots.iter().find(|s| s.cp == "dev-libs/w827prov");
        assert_eq!(prov.and_then(|s| s.change()), None);
    }

    /// Charter property 1 and the owner rule of 2026-11-28 (the end state of a
    /// plan is consistent): a package the plan installs that needs the new
    /// provider moves to the older version that accepts the held one.
    #[test]
    fn a_package_that_needs_the_new_provider_moves_to_the_older_version() {
        let world = pinned_outside_world(
            &["dev-libs/w827prov", "dev-libs/w827need"],
            "=dev-libs/w827prov-1*",
            &[
                (
                    "dev-libs/w827need-1",
                    "0",
                    &[("RDEPEND", "=dev-libs/w827prov-1*")],
                ),
                (
                    "dev-libs/w827need-2",
                    "0",
                    &[("RDEPEND", ">=dev-libs/w827prov-2")],
                ),
            ],
        );
        assert_eq!(world.holds.len(), 1, "{:?}", world.holds);
        assert!(world.hold_refusals.is_empty(), "{:?}", world.hold_refusals);
        assert!(world.refused.is_empty(), "{:?}", world.refused);
        let chosen = |cp: &str| {
            let slot = world.slots.iter().find(|s| s.cp == cp);
            slot.and_then(|s| s.chosen()).map(|c| c.version.clone())
        };
        assert_eq!(chosen("dev-libs/w827prov").as_deref(), Some("1"));
        assert_eq!(chosen("dev-libs/w827need").as_deref(), Some("1"));
    }

    /// Charter property 3 (no needless work): a `||` group that offers the held
    /// provider or another package is met by the held provider, so the other
    /// package is not planned. Before, the arm was chosen against the newest
    /// provider, which the hold had already ruled out.
    #[test]
    fn a_branch_is_chosen_against_the_held_provider() {
        let virt = [(
            "RDEPEND",
            "|| ( =dev-libs/w827prov-1* dev-libs/w843alt ) dev-libs/w827prov:=",
        )];
        let world = outside_world(
            &["dev-libs/w827prov", "dev-libs/w827need"],
            &[
                ("dev-libs/w827prov-1", "0/1", &[]),
                ("dev-libs/w827prov-2", "0/2", &[]),
                (
                    "dev-libs/w827user-1",
                    "0",
                    &[("RDEPEND", "=dev-libs/w827prov-1*")],
                ),
                ("dev-libs/w843alt-1", "0", &[]),
                ("dev-libs/w843virt-1", "0", &virt),
                (
                    "dev-libs/w827need-1",
                    "0",
                    &[("RDEPEND", "=dev-libs/w827prov-1* dev-libs/w843virt")],
                ),
                (
                    "dev-libs/w827need-2",
                    "0",
                    &[("RDEPEND", "=dev-libs/w827prov-2* dev-libs/w843virt")],
                ),
            ],
            &[("dev-libs/w827prov-1", "0/1"), ("dev-libs/w827user-1", "0")],
            &[(
                "w827user-1",
                "RDEPEND",
                "=dev-libs/w827prov-1* dev-libs/w827prov:0/1=",
            )],
        );
        assert_eq!(world.holds.len(), 1, "{:?}", world.holds);
        let chosen = |cp: &str| {
            let slot = world.slots.iter().find(|s| s.cp == cp);
            slot.and_then(|s| s.chosen()).map(|c| c.version.clone())
        };
        assert_eq!(chosen("dev-libs/w827need").as_deref(), Some("1"));
        assert_eq!(
            chosen("dev-libs/w843alt"),
            None,
            "{:?}",
            world.slots.iter().map(|s| &s.cp).collect::<Vec<_>>()
        );
    }

    /// Charter property 1: a consumer a depclean removes holds nothing. The
    /// provider moves, the consumer is not built again and is listed.
    #[test]
    fn an_abandoned_consumer_holds_nothing() {
        let world = unkept_world(
            &["dev-libs/w827prov"],
            &[
                ("dev-libs/w827prov-1", "0/1", &[]),
                ("dev-libs/w827prov-2", "0/2", &[]),
                (
                    "dev-libs/w827user-1",
                    "0",
                    &[("RDEPEND", "=dev-libs/w827prov-1*")],
                ),
            ],
            &[("dev-libs/w827prov-1", "0/1"), ("dev-libs/w827user-1", "0")],
            &[("w827user-1", "RDEPEND", "dev-libs/w827prov:0/1=")],
        );
        assert!(world.holds.is_empty(), "{:?}", world.holds);
        assert!(world.rebuilds.is_empty(), "{:?}", world.rebuilds);
        assert_eq!(
            world.abandoned.iter().collect::<Vec<_>>(),
            ["dev-libs/w827user"]
        );
        let prov = world.slots.iter().find(|s| s.cp == "dev-libs/w827prov");
        assert!(prov.and_then(|s| s.change()).is_some());
    }

    /// The same, when no version of a world package accepts the held
    /// provider: the plan leaves it out, with every package that needs it,
    /// and records each with the consumer and the provider.
    #[test]
    fn a_world_package_with_no_version_that_accepts_the_hold_is_left_out() {
        let world = pinned_outside_world(
            &["dev-libs/w827prov", "dev-libs/w827top"],
            "=dev-libs/w827prov-1*",
            &[
                (
                    "dev-libs/w827need-1",
                    "0",
                    &[("RDEPEND", ">=dev-libs/w827prov-2")],
                ),
                (
                    "dev-libs/w827top-1",
                    "0",
                    &[("RDEPEND", "dev-libs/w827need")],
                ),
            ],
        );
        assert!(world.hold_refusals.is_empty(), "{:?}", world.hold_refusals);
        let left = |dropped: &str| HoldRefusal {
            dropped: dropped.into(),
            consumer: "dev-libs/w827user-1".into(),
            provider: "dev-libs/w827prov".into(),
        };
        assert_eq!(
            world.left_out,
            [left("dev-libs/w827need"), left("dev-libs/w827top")]
        );
        for cp in ["dev-libs/w827need", "dev-libs/w827top"] {
            assert_eq!(chosen_version(&world, cp, "0"), None, "{cp}");
        }
    }

    /// A package the user names is not left out: the plan is refused.
    #[test]
    fn a_target_with_no_version_that_accepts_the_hold_is_refused() {
        let tree = fixture_copy();
        for (cpv, slot, rdepend) in [
            ("dev-libs/w827prov-1", "0/1", ""),
            ("dev-libs/w827prov-2", "0/2", ""),
            ("dev-libs/w827user-1", "0", "=dev-libs/w827prov-1*"),
            ("dev-libs/w827need-1", "0", ">=dev-libs/w827prov-2"),
        ] {
            add_ebuild_fields(tree.path(), cpv, slot, &[("RDEPEND", rdepend)]);
        }
        let installed = [("dev-libs/w827prov-1", "0/1"), ("dev-libs/w827user-1", "0")];
        let world = testkit::analyse_fixture_with(&["dev-libs/w827user"], &installed, |o| {
            o.config_root = tree.path().to_path_buf();
            o.rebuilds = true;
            o.targets = vec![
                "dev-libs/w827need".into(),
                "dev-libs/w827prov".into(),
                "dev-libs/w827user".into(),
            ];
            std::fs::write(
                o.root.join("var/db/pkg/dev-libs/w827user-1/RDEPEND"),
                "=dev-libs/w827prov-1* dev-libs/w827prov:0/1=",
            )
            .expect("recorded dependency");
        });
        assert!(world.left_out.is_empty(), "{:?}", world.left_out);
        assert_eq!(
            world.hold_refusals,
            [HoldRefusal {
                dropped: "dev-libs/w827need".into(),
                consumer: "dev-libs/w827user-1".into(),
                provider: "dev-libs/w827prov".into(),
            }]
        );
    }

    /// A consumer whose tree accepts the new provider has a route, so its
    /// recorded pin holds nothing: it is built again.
    #[test]
    fn a_consumer_with_a_route_does_not_hold_the_provider() {
        let world = pinned_outside_world(&["dev-libs/w827prov"], "dev-libs/w827prov", &[]);
        assert!(world.holds.is_empty(), "{:?}", world.holds);
        assert!(world.refused.is_empty(), "{:?}", world.refused);
        assert!(
            world.rebuilds.contains("dev-libs/w827user:0"),
            "{:?}",
            world.rebuilds
        );
    }

    /// Charter property 1 (PMS `dependencies.tex`, `sec:slot-dep`): a stale
    /// consumer outside the walk that nothing holds is rebuilt, and the
    /// rebuild is a row of the plan, not only a member of `rebuilds`.
    #[test]
    fn a_stale_consumer_outside_the_walk_is_rebuilt_when_nothing_holds_it() {
        let world = outside_world(
            &["dev-libs/w768prov"],
            &[
                ("dev-libs/w768prov-2", "0/2", &[]),
                (
                    "dev-libs/w768user-1",
                    "0",
                    &[("RDEPEND", "dev-libs/w768prov:=")],
                ),
            ],
            &PROV_MOVES,
            &[("w768user-1", "RDEPEND", "dev-libs/w768prov:0/1=")],
        );
        assert_eq!(
            world.rebuilds.iter().collect::<Vec<_>>(),
            ["dev-libs/w768user:0"]
        );
        assert!(world.refused.is_empty(), "{:?}", world.refused);
        let rows = world.ordered(&Order::Alpha);
        let row = rows.iter().find(|s| s.node() == "dev-libs/w768user:0");
        assert!(row.is_some(), "the rebuild has no row");
        assert!(matches!(world.change(row.unwrap()), Some(Change::Rebuild)));
    }

    /// A seeded consumer brings its tree dependencies into the walk: when its
    /// tree pins the old provider, the provider stays and the consumer is
    /// still a row.
    #[test]
    fn a_seeded_consumer_whose_tree_pins_the_provider_keeps_the_provider() {
        let world = outside_world(
            &["dev-libs/w768prov"],
            &[
                ("dev-libs/w768prov-1", "0/1", &[]),
                ("dev-libs/w768prov-2", "0/2", &[]),
                (
                    "dev-libs/w768user-1",
                    "0",
                    &[("RDEPEND", "=dev-libs/w768prov-1* dev-libs/w768prov:=")],
                ),
            ],
            &PROV_MOVES,
            &[("w768user-1", "RDEPEND", "dev-libs/w768prov:0/1=")],
        );
        let rows: Vec<String> = world
            .ordered(&Order::Alpha)
            .iter()
            .map(|s| s.node())
            .collect();
        assert!(
            rows.contains(&"dev-libs/w768user:0".to_string()),
            "the consumer is rebuilt: {rows:?}"
        );
        assert!(
            !rows.contains(&"dev-libs/w768prov:0".to_string()),
            "the provider is not moved: {rows:?}"
        );
    }

    /// The tree of a seeded consumer pins the provider; a second kept
    /// consumer, stale only while the provider moves, sits beside it.
    fn pinned_provider_world() -> World {
        outside_world(
            &["dev-libs/w777prov"],
            &[
                ("dev-libs/w777prov-1", "0/1", &[]),
                ("dev-libs/w777prov-2", "0/2", &[]),
                (
                    "dev-libs/w777pin-1",
                    "0",
                    &[("RDEPEND", "=dev-libs/w777prov-1* dev-libs/w777prov:=")],
                ),
                (
                    "dev-libs/w777mid-1",
                    "0",
                    &[("RDEPEND", "dev-libs/w777prov:=")],
                ),
            ],
            &[
                ("dev-libs/w777prov-1", "0/1"),
                ("dev-libs/w777pin-1", "0"),
                ("dev-libs/w777mid-1", "0"),
            ],
            &[
                ("w777pin-1", "RDEPEND", "dev-libs/w777prov:0/1="),
                ("w777mid-1", "RDEPEND", "dev-libs/w777prov:0/1="),
            ],
        )
    }

    /// Charter property 3 (no needless work): a rebuild seeded while the
    /// provider was still moving is dropped once the pin of another seeded
    /// consumer keeps the provider; the pinning consumer stays a rebuild.
    #[test]
    fn a_seeded_rebuild_whose_binding_stops_being_stale_is_dropped() {
        let world = pinned_provider_world();
        assert_eq!(
            world.rebuilds.iter().collect::<Vec<_>>(),
            ["dev-libs/w777pin:0"]
        );
    }

    /// Charter property 5 (a hold-back is named): the provider kept below
    /// its newest version is reported with the atom and the seeded consumer.
    #[test]
    fn a_provider_held_by_a_seeded_consumer_is_named() {
        let held = pinned_provider_world().held_by_rebuilds();
        assert_eq!(
            held,
            [HeldByRebuild {
                slot: "dev-libs/w777prov:0".into(),
                chosen: "1".into(),
                newest: "2".into(),
                atoms: vec!["=dev-libs/w777prov-1*".into()],
                consumers: vec!["dev-libs/w777pin-1".into()],
                kept: Vec::new(),
            }]
        );
    }

    /// PMS `dependencies.tex` (`:=` breaks a runtime binding): a binding
    /// recorded only in `DEPEND` counts for a consumer the walk reached, and
    /// not for one outside it.
    #[test]
    fn a_depend_only_binding_outside_the_walk_is_not_rebuilt() {
        let ebuilds: [TestEbuild; 2] = [
            ("dev-libs/w768prov-2", "0/2", &[]),
            (
                "dev-libs/w768user-1",
                "0",
                &[("DEPEND", "dev-libs/w768prov:=")],
            ),
        ];
        let recorded = [("w768user-1", "DEPEND", "dev-libs/w768prov:0/1=")];
        let outside = outside_world(&["dev-libs/w768prov"], &ebuilds, &PROV_MOVES, &recorded);
        assert!(
            outside.rebuilds.is_empty() && outside.refused.is_empty(),
            "{:?} {:?}",
            outside.rebuilds,
            outside.refused
        );
        let walked = outside_world(
            &["dev-libs/w768prov", "dev-libs/w768user"],
            &ebuilds,
            &PROV_MOVES,
            &recorded,
        );
        assert_eq!(
            walked.rebuilds.iter().collect::<Vec<_>>(),
            ["dev-libs/w768user:0"]
        );
    }

    /// A seeded consumer is judged on the same keys in every pass: a pin
    /// recorded only in `DEPEND` never turns its rebuild into a refusal.
    #[test]
    fn a_seeded_consumer_is_judged_on_the_same_keys_in_every_iteration() {
        let world = outside_world(
            &["dev-libs/w768prov"],
            &[
                ("dev-libs/w768prov-2", "0/2", &[]),
                (
                    "dev-libs/w768user-1",
                    "0",
                    &[("RDEPEND", "dev-libs/w768prov:=")],
                ),
            ],
            &PROV_MOVES,
            &[
                ("w768user-1", "RDEPEND", "dev-libs/w768prov:0/1="),
                ("w768user-1", "DEPEND", "=dev-libs/w768prov-1*"),
            ],
        );
        assert_eq!(
            world.rebuilds.iter().collect::<Vec<_>>(),
            ["dev-libs/w768user:0"]
        );
        assert!(world.refused.is_empty(), "{:?}", world.refused);
        assert!(!world.walked.contains("dev-libs/w768user:0"));
        assert!(world.reached.contains("dev-libs/w768user:0"));
    }

    /// Owner decision Q3(a) of 2026-11-16: a recorded text that does not
    /// reduce is not a refusal; the tree ebuild decides, as in the resolver.
    #[test]
    fn an_unreduced_record_falls_back_to_the_tree() {
        let world = outside_world(
            &["dev-libs/w768prov", "dev-libs/w768user"],
            &[
                ("dev-libs/w768prov-2", "0/2", &[]),
                (
                    "dev-libs/w768user-1",
                    "0",
                    &[("RDEPEND", "dev-libs/w768prov:=")],
                ),
            ],
            &PROV_MOVES,
            &[("w768user-1", "RDEPEND", "|| ( dev-libs/w768prov:0/1=")],
        );
        assert_eq!(
            world.rebuilds.iter().collect::<Vec<_>>(),
            ["dev-libs/w768user:0"]
        );
        assert!(world.refused.is_empty(), "{:?}", world.refused);
    }

    /// A tree where `w746auto` builds with `w746help`, which needs `w746loc` at run time.
    fn build_time_in_fact_tree(root: &Path) {
        add_ebuild_fields(
            root,
            "dev-libs/w746auto-1",
            "0",
            &[("BDEPEND", "dev-libs/w746help")],
        );
        add_ebuild(root, "dev-libs/w746help-1", "0", "dev-libs/w746loc");
        add_ebuild(root, "dev-libs/w746loc-1", "0", "dev-libs/w746get");
        add_ebuild(root, "dev-libs/w746get-1", "0", "");
    }

    /// Charter property 2 (PMS 8.1: a build tool must be usable): a direct runtime edge
    /// out of a package the plan builds with is a build-time need, so the cut spares it
    /// (one level).
    #[test]
    fn a_build_tool_makes_its_runtime_closure_build_time() {
        let tree = fixture_copy();
        build_time_in_fact_tree(tree.path());
        let world = testkit::analyse_fixture_with(&["dev-libs/w746auto"], &[], |o| {
            o.config_root = tree.path().to_path_buf();
        });
        let used = crate::order::build_time_used(&world.edge_kinds);
        assert!(used.contains("dev-libs/w746help:0"));
        assert!(!crate::order::is_cuttable_runtime_edge(
            &world.edge_kinds,
            &used,
            &(
                "dev-libs/w746help:0".to_string(),
                "dev-libs/w746loc:0".to_string()
            ),
        ));
    }

    /// Charter property 2: a runtime edge out of a package nothing builds with can
    /// still be cut to serialize the cycle.
    #[test]
    fn a_runtime_dependency_of_a_runtime_dependency_is_not_build_time() {
        let tree = fixture_copy();
        build_time_in_fact_tree(tree.path());
        let world = testkit::analyse_fixture_with(&["dev-libs/w746auto"], &[], |o| {
            o.config_root = tree.path().to_path_buf();
        });
        let used = crate::order::build_time_used(&world.edge_kinds);
        assert!(!used.contains("dev-libs/w746loc:0"));
        assert!(crate::order::is_cuttable_runtime_edge(
            &world.edge_kinds,
            &used,
            &(
                "dev-libs/w746loc:0".to_string(),
                "dev-libs/w746get:0".to_string()
            ),
        ));
    }

    /// The fast plan agrees with the resolver: a rebuild re-records the
    /// chosen ebuild's live dependencies, so when the tree no longer names
    /// the stale provider there is nothing left to repair -- the consumer
    /// stays out silently, neither rebuilt nor refused.
    #[test]
    fn a_consumer_whose_tree_dropped_the_dependency_is_left_alone() {
        let tree = fixture_copy();
        add_ebuild(tree.path(), "dev-libs/w741prov-2", "0/2", "");
        add_ebuild(tree.path(), "dev-libs/w741solo-1", "0", "");
        let installed = [("dev-libs/w741prov-2", "0/2"), ("dev-libs/w741solo-1", "0")];
        let world = testkit::analyse_fixture_with(&["dev-libs/w741solo"], &installed, |o| {
            o.config_root = tree.path().to_path_buf();
            o.rebuilds = true;
            std::fs::write(
                o.root
                    .join("var/db/pkg/dev-libs/w741solo-1")
                    .join("RDEPEND"),
                "dev-libs/w741prov:0/1=",
            )
            .expect("recorded RDEPEND");
        });
        assert!(world.rebuilds.is_empty(), "{:?}", world.rebuilds);
        assert!(world.refused.is_empty(), "{:?}", world.refused);
    }

    /// The openssl shape: `w740user` reaches `|| ( w740compat:3 w740prov:0/3 )`, the
    /// kept `w740sudo` reaches `w740prov:=`; `w740prov-3` is installed, `w740prov-4`
    /// and `w740compat-3` are visible.
    fn newest_arm_tree(root: &Path) {
        add_ebuild(
            root,
            "dev-libs/w740user-1",
            "0",
            "|| ( dev-libs/w740compat:3 dev-libs/w740prov:0/3 )",
        );
        add_ebuild(root, "dev-libs/w740sudo-1", "0", "dev-libs/w740prov:=");
        add_ebuild(root, "dev-libs/w740prov-3", "0/3", "");
        add_ebuild(root, "dev-libs/w740prov-4", "0/4", "");
        add_ebuild(root, "dev-libs/w740compat-3", "3", "");
    }

    /// The analysis of [`newest_arm_tree`] in plan (`true`) or check
    /// (`false`) mode.
    fn newest_arm_world(rebuilds: bool) -> World {
        let tree = fixture_copy();
        newest_arm_tree(tree.path());
        let installed = [("dev-libs/w740prov-3", "0/3"), ("dev-libs/w740sudo-1", "0")];
        testkit::analyse_fixture_with(
            &["dev-libs/w740user", "dev-libs/w740sudo"],
            &installed,
            |o| {
                o.config_root = tree.path().to_path_buf();
                o.rebuilds = rebuilds;
            },
        )
    }

    /// The chosen version of `cp:slot`, when the world reaches it.
    fn chosen_version(world: &World, cp: &str, slot: &str) -> Option<String> {
        world
            .slots
            .iter()
            .find(|s| s.cp == cp && s.slot == slot)
            .and_then(|s| s.chosen())
            .map(|c| c.version.clone())
    }

    /// What a plan would do to `cp:slot`: new, upgraded, or nothing.
    fn slot_change(world: &World, cp: &str, slot: &str) -> Option<Change> {
        world
            .slots
            .iter()
            .find(|s| s.cp == cp && s.slot == slot)
            .and_then(|s| s.change())
    }

    /// Charter property 3: in plan mode the `||` branch the best visible candidates
    /// match wins, so the plan upgrades the provider instead of pinning the installed
    /// sub-slot.
    #[test]
    fn a_plan_prefers_the_branch_that_admits_the_best_version() {
        let world = newest_arm_world(true);
        assert_eq!(
            slot_change(&world, "dev-libs/w740compat", "3"),
            Some(Change::New)
        );
        assert_eq!(
            chosen_version(&world, "dev-libs/w740prov", "0"),
            Some("4".to_string())
        );
        assert_eq!(
            slot_change(&world, "dev-libs/w740prov", "0"),
            Some(Change::Upgrade)
        );
    }

    /// Plan 02.740: a check keeps today's `||` order (the installed arm
    /// wins), so it still sees the installed sub-slot and no compat package.
    #[test]
    fn the_same_branch_choice_in_check_mode_keeps_the_installed_one() {
        let world = newest_arm_world(false);
        assert_eq!(
            chosen_version(&world, "dev-libs/w740prov", "0"),
            Some("3".to_string())
        );
        assert_eq!(chosen_version(&world, "dev-libs/w740compat", "3"), None);
    }

    /// Charter property 3: an installed arm that only a version bound
    /// excludes from the best visible version loses to an arm that admits
    /// it. `<prov-2` is satisfied by the installed `prov-1`, but the best
    /// visible `prov-2` is outside it, so the plan takes `alt` (a check
    /// keeps the installed arm).
    #[test]
    fn an_installed_arm_excluded_only_by_a_version_bound_loses_in_a_plan() {
        for (rebuilds, alt_change) in [(true, Some(Change::New)), (false, None)] {
            let tree = fixture_copy();
            add_ebuild(
                tree.path(),
                "dev-libs/w765user-1",
                "0",
                "|| ( <dev-libs/w765prov-2 dev-libs/w765alt )",
            );
            for cpv in ["w765prov-1", "w765prov-2", "w765alt-1"] {
                add_ebuild(tree.path(), &format!("dev-libs/{cpv}"), "0", "");
            }
            let installed = [("dev-libs/w765prov-1", "0"), ("dev-libs/w765user-1", "0")];
            let world = testkit::analyse_fixture_with(&["dev-libs/w765user"], &installed, |o| {
                o.config_root = tree.path().to_path_buf();
                o.rebuilds = rebuilds;
            });
            assert_eq!(
                slot_change(&world, "dev-libs/w765alt", "0"),
                alt_change,
                "plan mode: {rebuilds}"
            );
        }
    }

    /// Plan 02.740 (the selenium `|| ( firefox firefox-bin )` shape, with
    /// `firefox-bin` installed): two best-visible arms tie on the new rank,
    /// so the installed one wins and no extra package is pulled in.
    #[test]
    fn a_best_visible_tie_prefers_the_installed_branch() {
        let tree = fixture_copy();
        add_ebuild(
            tree.path(),
            "dev-libs/w740tie-1",
            "0",
            "|| ( dev-libs/w740a dev-libs/w740b )",
        );
        add_ebuild(tree.path(), "dev-libs/w740a-1", "0", "");
        add_ebuild(tree.path(), "dev-libs/w740b-1", "0", "");
        let world = testkit::analyse_fixture_with(
            &["dev-libs/w740tie"],
            &[("dev-libs/w740b-1", "0")],
            |o| {
                o.config_root = tree.path().to_path_buf();
                o.rebuilds = true;
            },
        );
        assert_eq!(
            chosen_version(&world, "dev-libs/w740b", "0"),
            Some("1".to_string())
        );
        assert_eq!(chosen_version(&world, "dev-libs/w740a", "0"), None);
    }

    /// Plan 02.740 (the openssl direction, pinned apart from the tie): an
    /// installed arm its slot's best visible version cannot satisfy loses to
    /// a best-visible uninstalled one, because keeping it would pin an older
    /// version (charter property 3).
    #[test]
    fn a_stale_installed_arm_loses_to_a_best_visible_uninstalled_one() {
        let tree = fixture_copy();
        add_ebuild(
            tree.path(),
            "dev-libs/w740stale-1",
            "0",
            "|| ( dev-libs/w740alt dev-libs/w740old:0/1 )",
        );
        add_ebuild(tree.path(), "dev-libs/w740alt-1", "0", "");
        add_ebuild(tree.path(), "dev-libs/w740old-1", "0/1", "");
        add_ebuild(tree.path(), "dev-libs/w740old-2", "0/2", "");
        let world = testkit::analyse_fixture_with(
            &["dev-libs/w740stale"],
            &[("dev-libs/w740old-1", "0/1")],
            |o| {
                o.config_root = tree.path().to_path_buf();
                o.rebuilds = true;
            },
        );
        assert_eq!(
            slot_change(&world, "dev-libs/w740alt", "0"),
            Some(Change::New)
        );
        // The losing arm requests nothing: the installed package stays alone.
        assert_eq!(chosen_version(&world, "dev-libs/w740old", "0"), None);
    }

    /// Plan 02.740: a slot-restricted arm is judged against its own slot's
    /// best, never the package's newest slot, so `w740prov:1` stays
    /// best-visible with `w740prov-2:2` present.
    #[test]
    fn a_parallel_slot_arm_is_judged_against_its_own_slot() {
        let tree = fixture_copy();
        add_ebuild(
            tree.path(),
            "dev-libs/w740multi-1",
            "0",
            "|| ( dev-libs/w740prov:1 dev-libs/w740alt )",
        );
        add_ebuild(tree.path(), "dev-libs/w740prov-1", "1", "");
        add_ebuild(tree.path(), "dev-libs/w740prov-2", "2", "");
        add_ebuild(tree.path(), "dev-libs/w740alt-1", "0", "");
        let world = testkit::analyse_fixture_with(&["dev-libs/w740multi"], &[], |o| {
            o.config_root = tree.path().to_path_buf();
            o.rebuilds = true;
        });
        assert_eq!(
            chosen_version(&world, "dev-libs/w740prov", "1"),
            Some("1".to_string())
        );
        assert_eq!(
            slot_change(&world, "dev-libs/w740prov", "1"),
            Some(Change::New)
        );
    }

    /// Plan 02.787 (owner answer Q1 (B)): two arms of one `||` group whose
    /// slots' best visible versions both match tie on the plan-mode rank; the
    /// arm whose slot is already installed wins, so the plan pulls no new slot.
    #[test]
    fn a_tied_or_group_keeps_the_installed_slot() {
        let tree = fixture_copy();
        add_ebuild(
            tree.path(),
            "dev-libs/w787user-1",
            "0",
            "|| ( dev-libs/w787p:2 dev-libs/w787p:1 )",
        );
        add_ebuild(tree.path(), "dev-libs/w787p-1", "1", "");
        add_ebuild(tree.path(), "dev-libs/w787p-2", "2", "");
        let installed = [("dev-libs/w787p-1", "1"), ("dev-libs/w787user-1", "0")];
        let world = testkit::analyse_fixture_with(&["dev-libs/w787user"], &installed, |o| {
            o.config_root = tree.path().to_path_buf();
            o.rebuilds = true;
        });
        // The losing arm requests nothing, the kept arm is requested.
        let requests = |slot: &str| {
            world
                .slots
                .iter()
                .find(|s| s.cp == "dev-libs/w787p" && s.slot == slot)
                .map_or(0, |s| s.atoms.len())
        };
        assert_eq!(requests("2"), 0);
        assert_eq!(requests("1"), 1);
    }

    /// Plan 02.787, owner requirement: choosing the installed slot's arm does
    /// not freeze an old version. The newest visible version of the installed
    /// slot (charter property 3) is still an upgrade, and the other slot stays
    /// unrequested.
    #[test]
    fn a_tied_or_group_still_upgrades_the_installed_slot() {
        let tree = fixture_copy();
        add_ebuild(
            tree.path(),
            "dev-libs/w787user-1",
            "0",
            "|| ( dev-libs/w787p:2 dev-libs/w787p:1 )",
        );
        add_ebuild(tree.path(), "dev-libs/w787p-1", "1", "");
        add_ebuild(tree.path(), "dev-libs/w787p-1.1", "1", "");
        add_ebuild(tree.path(), "dev-libs/w787p-2", "2", "");
        let installed = [("dev-libs/w787p-1", "1"), ("dev-libs/w787user-1", "0")];
        let world = testkit::analyse_fixture_with(&["dev-libs/w787user"], &installed, |o| {
            o.config_root = tree.path().to_path_buf();
            o.rebuilds = true;
        });
        assert_eq!(
            chosen_version(&world, "dev-libs/w787p", "1"),
            Some("1.1".to_string())
        );
        assert_eq!(
            slot_change(&world, "dev-libs/w787p", "1"),
            Some(Change::Upgrade)
        );
        let requested = world
            .slots
            .iter()
            .find(|s| s.cp == "dev-libs/w787p" && s.slot == "2")
            .map_or(0, |s| s.atoms.len());
        assert_eq!(requested, 0);
    }
}
