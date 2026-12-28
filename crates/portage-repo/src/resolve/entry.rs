//! Graph entries and their edges.

use crate::*;

/// What resolves a blocker row that is not unsolvable. Lets the renderer decide
/// placement without re-deriving it. Portage: depgraph.py, _serialize_tasks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockerSatisfiedBy {
    /// A merge-bound entry replaces the installed match in its own slot.
    Replacement {
        cp: (String, String),
        slot: String,
        /// Whether it happens in the running root, when that is not the target.
        running: bool,
    },
    /// An uninstall task resolves the block: `cpv` is the removed installed package
    /// (the `Uninstall` entry's own cpv); `anchor` is the side selected first -- the
    /// owner for a merging owner, the merge-bound blocked instance for an installed one.
    Uninstall {
        cpv: String,
        anchor: (String, String),
    },
}

/// A blocker atom matching an installed package or another package this run would
/// merge. Purely informational: v1 never resolves or refuses on account of a blocker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockerConflict {
    /// The raw blocker atom text, e.g. `"!!dev-libs/foo"`.
    pub atom_str: String,
    /// `true` for a strong (`!!`) blocker, `false` for a weak (`!`) one.
    pub strong: bool,
    pub matched_category: String,
    pub matched_package: String,
    pub matched_version: String,
    /// The block cannot be resolved (installed, unreplaced, unmergable): counted as
    /// unsatisfied, rendered as an error, exit 1. Portage: _serialize_tasks.
    pub unsolvable: bool,
    /// What resolves this row. Only `Replacement` is classified so far; `None` covers
    /// unsolvable and not-yet-classified rows alike, hidden until B2 models scheduling.
    pub satisfied_by: Option<BlockerSatisfiedBy>,
    /// Whether tree-mode serialization solves this row. Set resolve-side; read only by
    /// `--tree` display and counters, never by flat display, `--json` or exit codes.
    pub tree_scheduled_uninstall: bool,
}

/// One installed package named in an `[old-ver]` column. `repo` is `"__unknown__"`
/// when absent. Portage: output.py, convert_myoldbest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledRef {
    pub version: String,
    pub slot: String,
    pub sub_slot: String,
    pub repo: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEntry {
    pub category: String,
    pub package: String,
    pub outcome: PretendOutcome,
    /// Only ever non-empty for entries that would newly merge or upgrade.
    pub blockers: Vec<BlockerConflict>,
    /// Only `Some` for entries a slot can be tracked for; else `None`.
    pub slot: Option<String>,
    /// The candidate's own sub-slot and repo name, for the `-pv` decoration.
    /// Portage: output.py, _append_slot / _append_repository.
    pub sub_slot: Option<String>,
    pub repo_name: Option<String>,
    /// The installed version(s) this entry replaces (see notes). Portage: convert_myoldbest.
    pub oldbest: Vec<InstalledRef>,
    /// This package's own IUSE flags with resolved enabled state, sorted. Only ever
    /// non-empty for entries with readable md5-cache metadata. Always computed.
    pub use_flags_display: Vec<(String, bool)>,
    /// The same flags as `-pv` shows them: plain `USE` group plus per-`USE_EXPAND`
    /// groups (prefix stripped, hidden groups omitted); only non-empty groups appear.
    /// Portage: output.py, _display_use / map_to_use_expand / _create_use_string.
    ///
    /// The `-pv` form (every flag shown); see `use_expand_display_p` for `-p`.
    pub use_expand_display: Vec<(String, String)>,
    /// The plain `-p` form: unchanged and removed-from-IUSE flags omitted, so often
    /// empty for non-`New`; equals `use_expand_display` for a `New`.
    pub use_expand_display_p: Vec<(String, String)>,
    /// The one-character mask column (`#` hard-masked, `~` testing-only, `*` other).
    /// `None` for an ordinary candidate. Always rendered. Portage: gen_mask_str.
    pub keyword_mask: Option<char>,
    /// The `S` column: `true` for a `New` entry installed in some other slot; always
    /// `false` otherwise. Portage: output.py, _get_installed_best.
    pub new_slot: bool,
    /// The `I` column: evaluated `PROPERTIES` contains `interactive`, merge-bound only.
    pub interactive: bool,
    /// The `f`/`F` column: merge-bound *ebuild* entry with `fetch` in evaluated
    /// `RESTRICT`; only ever `false` for a binary. See `fetch_restrict_satisfied`.
    pub fetch_restrict: bool,
    /// Only meaningful with `fetch_restrict`: every distfile already in `DISTDIR` at
    /// its `Manifest` size (`f`); unparsable `SRC_URI` / missing entry counts as `F`.
    pub fetch_restrict_satisfied: bool,
    /// Per-file `(filename, size)` of distfiles missing from `DISTDIR`, so shared
    /// distfiles dedup once. Empty for non-merge-bound entries, binaries, and
    /// unparsable `SRC_URI` / incomplete `Manifest`. Portage: output.py, _calc_size.
    pub download_files: Vec<(String, u64)>,
    /// Every `(category, package)` that reached this entry via its own deps (sorted,
    /// deduplicated). Diamonds list every parent: recording is independent of the
    /// BFS's resolve-again dedup.
    pub required_by: Vec<(String, String)>,
    /// Ebuild or binary, meaningful for merge-bound entries only. See `CandidateSource`.
    pub source: CandidateSource,
    /// The `--json` state-change trace. `Default` for entries that never pick a fresh
    /// candidate. See `VisibilityProvenance`.
    pub provenance: VisibilityProvenance,
    /// `--autounmask` keyword suggestion for a dependency's own `NoVisibleCandidate`:
    /// `(version, keyword)` of the best `KEYWORDS`-masked candidate. Else `None`.
    pub keyword_suggestion: Option<(String, String)>,
    /// `--autounmask-use` suggestion: `(version, [(flag, desired_state)])` from the
    /// best plain-USE-mismatch candidate, under the same gating. Else `None`.
    pub use_suggestion: Option<(String, Vec<(String, bool)>)>,
    /// Flipping the *requesting parent's* own flag, not the candidate's. Doubles as the
    /// abort renderer's skip signal and `--json` provenance. See `suggested_parent_use_candidate`.
    pub parent_use_suggestion: Option<ParentUseSuggestion>,
    /// `true` for an entry needing building under the running root, not the target
    /// `ROOT`. `blockers` stay empty for it (a cut); USE displays repaint at display
    /// time. Residual: top-level `IDEPEND` still resolves against `ROOT`. Portage:
    /// depgraph.py, running_root_satisfies_atom.
    pub targets_running_root: bool,
    /// The `g` column: merge-bound `--getbinpkg` *remote* binary not yet in `$PKGDIR`.
    pub remote_binary: bool,
    /// The binary candidate's `BUILD_ID`, appended to the displayed version. Else `None`.
    pub build_id: Option<String>,
    /// The binary's `BUILD_TIME`, for built-vs-built ordering. Portage: Package.__gt__.
    pub build_time: Option<i64>,
    /// This entry's own direct dependencies in discovery order (`RDEPEND`, `IDEPEND`,
    /// `PDEPEND`, `DEPEND`, `BDEPEND`), each with its key-implied `DepPriority`. The
    /// whole input to merge-order serialization (edges plus `.order`). Empty for
    /// `NoVisibleCandidate` and synthetic entries (position + `required_by` fallback).
    /// Portage: depgraph.py, _add_pkg_deps / _serialize_tasks.
    pub deps: Vec<DepEdge>,
    /// Index in pre-sort BFS discovery order, stamped just before sorting; display
    /// edges enumerate in this order. `0` for entries fabricated outside a resolve.
    pub discovery: usize,
    /// The metadata and USE this entry's dependencies were read with, so `--json`
    /// can hand them to a plan checker. `None` when the entry was never expanded.
    pub dep_input: Option<std::sync::Arc<DepInput>>,
    /// A reduced-USE first build of this same slot (charter 2a bootstrap):
    /// `Some` on the boot row only, carrying the removed flag and the
    /// declared USE. The final row of the slot carries the declared USE and
    /// no marker; acyclic plans never set this. See `resolve::bootstrap`.
    pub bootstrap: Option<portage_use_reduce::BootstrapUse>,
    /// Forced USE changes of a transient `--cycle-break` build of the slot
    /// (`(flag, enabled)` pairs, sorted); `None` on every ordinary row.
    pub cycle_use_changes: Option<Vec<(String, bool)>>,
    /// Per `(category, package)` child, the transient instance this entry's
    /// edges target: `(cat, pkg, cycle_use_changes)`. Empty unless a
    /// `--cycle-break` rewrite redirected a cycle-closing edge.
    #[allow(clippy::type_complexity)]
    pub cycle_targets: Vec<(String, String, Vec<(String, bool)>)>,
}

impl GraphEntry {
    /// A row with nothing known but its package and outcome: an ebuild for the
    /// target root, with no slot, dependencies or display state. Callers fill
    /// in the rest.
    pub fn bare(category: String, package: String, outcome: PretendOutcome) -> GraphEntry {
        GraphEntry {
            category,
            package,
            outcome,
            bootstrap: None,
            discovery: 0,
            dep_input: None,
            blockers: Vec::new(),
            slot: None,
            sub_slot: None,
            repo_name: None,
            oldbest: Vec::new(),
            use_flags_display: Vec::new(),
            use_expand_display: Vec::new(),
            use_expand_display_p: Vec::new(),
            keyword_mask: None,
            new_slot: false,
            interactive: false,
            fetch_restrict: false,
            fetch_restrict_satisfied: false,
            download_files: Vec::new(),
            required_by: Vec::new(),
            source: CandidateSource::Ebuild,
            provenance: VisibilityProvenance::default(),
            keyword_suggestion: None,
            use_suggestion: None,
            parent_use_suggestion: None,
            targets_running_root: false,
            remote_binary: false,
            build_id: None,
            build_time: None,
            deps: Vec::new(),
            cycle_use_changes: None,
            cycle_targets: Vec::new(),
        }
    }

    /// A bare source-rebuild row for an installed package: the same version
    /// built again, with no dependencies and no display state. For a rebuild
    /// the plan never listed.
    pub fn installed_rebuild(
        category: String,
        package: String,
        version: String,
        slot: String,
    ) -> GraphEntry {
        GraphEntry {
            slot: Some(slot),
            ..GraphEntry::bare(
                category,
                package,
                PretendOutcome::Reinstall {
                    version,
                    changed_flags: Vec::new(),
                    deps_changed: false,
                    slot_changed: false,
                    rebuilt_binary: false,
                    new_repo: false,
                    slot_operator_rebuild: false,
                },
            )
        }
    }
}

/// Whether `--onlydeps` leaves `entries[index]` out of the merge: it is a
/// `requested` package and no other package in the plan depends on it.
// Portage: depgraph.py, _pkg
pub fn onlydeps_leaves_out(
    entries: &[GraphEntry],
    index: usize,
    requested: &HashSet<(String, String)>,
) -> bool {
    let is_requested =
        |e: &GraphEntry| requested.contains(&(e.category.clone(), e.package.clone()));
    let child = &entries[index];
    // A removal is not a merge of the requested package.
    if matches!(child.outcome, PretendOutcome::Uninstall { .. }) || !is_requested(child) {
        return false;
    }
    // An installed parent only pulls in a package that is not installed yet.
    let new = matches!(child.outcome, PretendOutcome::New { .. });
    !entries.iter().enumerate().any(|(i, parent)| {
        i != index
            && (new || is_requested(parent) || merge_bound_version(&parent.outcome).is_some())
            && parent.deps.iter().any(|d| {
                d.is_followed()
                    && d.category == child.category
                    && d.package == child.package
                    && atom_matches_entry(&d.evaluated, child)
            })
    })
}

impl BlockerConflict {
    /// The entry of `entries` that replaces the blocked package in its slot.
    pub fn replacement_in(&self, entries: &[GraphEntry]) -> Option<usize> {
        let Some(BlockerSatisfiedBy::Replacement { cp, slot, running }) = &self.satisfied_by else {
            return None;
        };
        entries.iter().position(|e| {
            e.targets_running_root == *running
                && (&e.category, &e.package) == (&cp.0, &cp.1)
                && e.slot.as_ref() == Some(slot)
                && merge_bound_version(&e.outcome).is_some_and(|v| *v != self.matched_version)
        })
    }
}

/// What one entry's dependency strings were evaluated against.
#[derive(Debug, PartialEq, Eq)]
pub struct DepInput {
    /// The candidate's metadata (`*DEPEND`, `REQUIRED_USE`, `IUSE`, ...).
    pub metadata: std::sync::Arc<HashMap<String, String>>,
    /// The candidate's effective USE.
    pub use_flags: HashSet<String>,
}

/// A root-qualified `cat/pkg`: the same cp merged in both roots is two nodes, so every
/// node-keyed map uses this. Portage: depgraph.py (Package.root_config).
pub type RootCp = (bool, String, String);

/// Per walked dependency edge, whether it was ever pulled build-time-only and/or via
/// a softer route. Unbreakable in a cycle when hard-only (or under an unsatisfied
/// non-optional slot-operator priority the token text cannot see). Root-qualified on
/// both ends. Built in `resolve_pretend_graph`; read by merge-order and cycles.
/// Portage: resolver/package_tracker.py (PackageTracker).
pub(crate) type EdgeKindMap = HashMap<(RootCp, RootCp), (bool, bool)>;

/// Which root an edge's child lands in: `RDEPEND`/`PDEPEND` stay with the owner;
/// `IDEPEND`/`DEPEND`/`BDEPEND` go to the running root. Key ordinals are
/// `DepEdge::key`'s: 0=`RDEPEND`, 1=`IDEPEND`, 2=`PDEPEND`, 3=`DEPEND`, 4=`BDEPEND`.
/// Portage: depgraph.py, _add_pkg_deps.
pub(crate) fn dep_child_root(owner_targets_running_root: bool, key: u8) -> bool {
    match key {
        // `RDEPEND` / `PDEPEND`: the owner's own root (`myroot`).
        0 | 2 => owner_targets_running_root,
        // `IDEPEND` / `DEPEND` / `BDEPEND`: the running root.
        1 | 3 | 4 => true,
        // Unreachable; kept owner-local like the run-time keys.
        _ => owner_targets_running_root,
    }
}

/// Mark the edges whose child lands outside the running root: in a cross-root
/// run those of the run-time keys of a target-root owner.
// Portage: depgraph.py, _cross
pub(crate) fn mark_cross_edges(deps: &mut [DepEdge], cross_run: bool, owner_running: bool) {
    for d in deps {
        d.priority.cross = cross_run && !dep_child_root(owner_running, d.key);
    }
}

/// Attribute a skipped-update row's missed node and merge parent to their resolving
/// roots, for the per-node `to '<root>'` suffix and per-root USE. The parent sits in
/// its entry's root (first merge-match wins); the miss sits where the rejecting
/// parent's edge points (buildtime off a target parent: the running root). Both are
/// `false` on a single-root run; installed parents attribute target, not derived.
pub(crate) fn skipped_update_roots(
    entries: &[GraphEntry],
    missed: (&str, &str),
    parent: (&str, &str, &str),
    atom: &str,
) -> (bool, bool) {
    fn merge_version(e: &GraphEntry) -> Option<&str> {
        match &e.outcome {
            PretendOutcome::New { version } => Some(version.as_str()),
            PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => {
                Some(to.as_str())
            }
            PretendOutcome::Reinstall { version, .. } => Some(version.as_str()),
            _ => None,
        }
    }
    let (cc, cp2, cv) = parent;
    let parent = entries
        .iter()
        .find(|e| {
            e.category.as_str() == cc
                && e.package.as_str() == cp2
                && merge_version(e).is_some_and(|v| v == cv)
        })
        .or_else(|| {
            entries.iter().find(|e| {
                e.category.as_str() == cc && e.package.as_str() == cp2 && merge_version(e).is_some()
            })
        });
    let Some(parent) = parent else {
        return (false, false);
    };
    let consumer_running = parent.targets_running_root;
    let edge = parent
        .deps
        .iter()
        .find(|d| d.category == missed.0 && d.package == missed.1 && d.atom == atom)
        .or_else(|| {
            parent
                .deps
                .iter()
                .find(|d| d.category == missed.0 && d.package == missed.1)
        });
    let cross_active = entries.iter().any(|e| e.targets_running_root);
    let missed_running = match edge {
        Some(d) => cross_active && dep_child_root(parent.targets_running_root, d.key),
        None => false,
    };
    (missed_running, consumer_running)
}

/// Arguments of [`topological_merge_order`].
pub(crate) struct TopologicalMergeOrderArgs<'a> {
    pub(crate) entries: Vec<GraphEntry>,
    pub(crate) top_level_atoms: &'a [String],
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) root: &'a Path,
    pub(crate) implicit_system_deps: bool,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) dynamic_deps: bool,
    pub(crate) circular: &'a HashMap<RootCp, Vec<CircularDepChild>>,
}

/// Put `entries` in Portage's dependency-first *merge* order, over a digraph built from
/// each entry's `deps` plus `required_by` fallback edges. See the merge-order module
/// header for coverage. Portage: depgraph.py, _serialize_tasks.
///
/// Cycle reporting still reads `edge_kind_map` from this call site; `--json` and
/// `--buildpkgonly` read this order directly; `--tree` seeds its discovery from it.
/// `circular` must demote exactly like the walk did, or a phantom edge re-closes it.
///
/// Returns the sorted entries plus per-position pre-bias insertion ranks for the cycle
/// reporter. Inputs under 2 entries short-circuit with plain array positions.
pub(crate) fn topological_merge_order(
    args: TopologicalMergeOrderArgs<'_>,
) -> (Vec<GraphEntry>, Vec<usize>) {
    let TopologicalMergeOrderArgs {
        entries,
        top_level_atoms,
        config,
        root,
        implicit_system_deps,
        repos,
        dynamic_deps,
        circular,
    } = args;
    // Stamp BFS discovery order before the merge sort consumes it: the input vec IS
    // discovery order, and the `--tree` walk orders display parents by it.
    let mut entries = entries;
    for (seq, entry) in entries.iter_mut().enumerate() {
        entry.discovery = seq;
    }
    if entries.len() < 2 {
        // Portage still dumps `digraph:` for a single-package merge; portuale
        // short-circuits the scheduler, so dump explicitly under `--debug`.
        if entries.len() == 1 && resolver_debug() {
            merge_order::debug_dump_graph_only(&entries, top_level_atoms, root, circular);
        }
        let rank: Vec<usize> = (0..entries.len()).collect();
        return (entries, rank);
    }
    let (order, insertion_rank) =
        merge_order::serialize_merge_order(merge_order::SerializeMergeOrderArgs {
            entries: &entries,
            top_level_atoms,
            config,
            root,
            implicit_system_deps,
            repos,
            dynamic_deps,
            circular,
        });
    let mut slots: Vec<Option<GraphEntry>> = entries.into_iter().map(Some).collect();
    let rank: Vec<usize> = order.iter().map(|&i| insertion_rank[i]).collect();
    let mut entries: Vec<GraphEntry> = order
        .into_iter()
        .map(|i| slots[i].take().expect("each index emitted once"))
        .collect();
    merge_order::refuse_early_owners(&mut entries, crate::is_running_root(root));
    (entries, rank)
}
