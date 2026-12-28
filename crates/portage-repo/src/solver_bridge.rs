//! Alternate `--solver=` backend: PubGrub over the same repo facts.
//!
//! Portuale-only (Portage's `emerge` has no `--solver`): [`super::SolverKind`]'s
//! `PubGrub` variant lands here. The backend drives lu-zero's
//! `portage-atom-pubgrub` bridge instead of the
//! backtracking walk -- the same md5-cache facts in, a [`super::GraphResult`]
//! out, so `pretend.rs` never knows which algorithm resolved the graph.
//!
//! Portuale computes all policy (resolved USE, target atoms, installed set) and
//! hands it in; the engines only pick versions. Facts load on demand per
//! `cat/pkg` over a reachability-closure BFS, so cost scales with the request,
//! not the tree.
//!
//! Deliberate v1 cuts (each would be its own slice):
//! - Keyword/license/mask suggestions come from a relaxed re-solve after a
//!   failed strict one; USE flips go through the post-solve
//!   validator.
//! - `slot_conflicts` and `skipped_updates` stay empty (no missed-update
//!   warning for a solvable plan; the route-less-holder note, is filled
//!   from repo facts and is not this cut) and a bridge failure is one `Error::Detail`
//!   line of engine-native text, not a Portage notice. Since S9 the pubgrub
//!   path replays the walk's abort predicates read-only over the solved plan,
//!   so `autounmask_use_changes` and the miss disclosures can fill.
//! - When the solver fails and the default walk fails too, `PubGrubResolver`
//!   returns the walk's own report (partial merge list, notices, exit), since
//!   a solver stops at one failing branch where Portage prints all it walked.
//! - Merge order is the walk's own `topological_merge_order`; engine install
//!   order only seeds positions.
//! - Unparsable dep-string classes feed empty deps; unparsable versions and
//!   top-level blocker atoms are skipped.
//! - Binaries join the pool under `--usepkg` (a built package's
//!   DEPEND/BDEPEND are dropped unless bdeps is on, a binary whose built
//!   `:S/SS=` dep went stale is masked and re-solved, and `--usepkgonly` drops
//!   the ebuild pool); `--deep=N` bounds kept
//!   expansion through a pre-solve BFS allowlist (the engine cannot carry
//!   depth).

use std::cell::RefCell;

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use std::fmt;

use std::io::Write;

use std::path::{Path, PathBuf};

use crate::{
    ProactiveRebuildArgs, binpkg_changed_deps_active, parse_dep_atom, proactive_rebuild_wanted,
};

use super::{
    AbortOutcomeArgs, AutounmaskChange, Candidate, Deep, EffectiveUseFlagsArgs, GraphEntry,
    GraphResult, InstalledDepStringArgs, InstalledMetaLayer, InstalledRef, InstalledUseState,
    MaskedDepChainArgs, MaskedDepReport, PlainMissDepReport, PretendOutcome,
    ReinstallFlagsForUseChangeArgs, RenderRequiredUseBlockArgs, RepoConfig, ResolveRequest,
    Resolver as PortualeResolver, TopLevel, UseUnsatCandidatesForAtomArgs, UseUnsatDepReport,
    VisibilityChangesArgs, VisibleWithRelaxArgs, abort_outcome, all_installed_packages,
    autounmask_use_atom_form, effective_use_flags, fill_non_use_change_chains,
    fill_use_change_chains, find_repos, implicit_iuse_set, installed_candidates,
    installed_dep_string, installed_pkg_iuse_and_use, installed_pkg_repo, is_visible,
    live_metadata_for_installed, masked_candidates_for_atom, masked_dep_chain, pkg_use_display_for,
    read_vdb_flag_set, read_vdb_slot, read_vdb_string, reinstall_flags_for_use_change,
    render_required_use_block, repo_aux_metadata, required_use_dep_chain, split_slot,
    suggested_parent_use_candidate, suggested_use_flip, use_unsat_candidates_for_atom,
    visibility_changes, visible_with_relax,
};

use crate::{
    BinaryBuild, BinaryIndex, CandidateSource, CategoryGate, CollectBinaryCandidatesArgs,
    ReadBinaryMetadataAnyInstanceArgs, build_local_binpkg_index, collect_binary_candidates,
    installed_refs, read_binary_metadata_any_instance,
};

pub(crate) use super::BlockerSatisfiedBy;
pub(crate) use super::BuildUseExpandDisplayArgs;
pub(crate) use super::Categories;
pub(crate) use super::ClosureRoots;
pub(crate) use super::CollectUnwalkedInstalledBlockersArgs;
pub(crate) use super::DepEdge;
pub(crate) use super::DepInput;
pub(crate) use super::EdgeKindMap;
pub(crate) use super::Error;
pub(crate) use super::FetchBytesToDownloadArgs;
pub(crate) use super::FetchRestrictFilesAllPresentArgs;
pub(crate) use super::FiledBlocker;
pub(crate) use super::FindHardCyclesArgs;
pub(crate) use super::Followers;
pub(crate) use super::ForcedOrMaskedFlagsArgs;
pub(crate) use super::GreedySlotsBelowBestArgs;
pub(crate) use super::HeldBackNoRoute;
pub(crate) use super::HolderRouteArgs;
pub(crate) use super::InstalledInstanceAcceptsArgs;
pub(crate) use super::InstalledPackage;
pub(crate) use super::InstalledReachability;
pub(crate) use super::LeftOut;
pub(crate) use super::OrphanBlocker;
pub(crate) use super::ParentUse;
pub(crate) use super::ParentUseSuggestion;
pub(crate) use super::PendingBlocker;
pub(crate) use super::RemovalOrphansArgs;
pub(crate) use super::ResolveBlockersWithSeedsArgs;
pub(crate) use super::ResolveOutcome;
pub(crate) use super::SlotConflictSolutions;
pub(crate) use super::SlotOperatorRebuildEntriesArgs;
pub(crate) use super::SlotOperatorRebuilds;
pub(crate) use super::StalePinRefusal;
pub(crate) use super::TopologicalMergeOrderArgs;
pub(crate) use super::VisibilityProvenance;
pub(crate) use super::WithheldProvider;
pub(crate) use super::alternative_owner_plan_ok;
pub(crate) use super::alternative_owner_request;
pub(crate) use super::autounmask_levels;
pub(crate) use super::backtracking_resolve;
pub(crate) use super::best_installed_for_atom;
pub(crate) use super::best_installed_matching;
pub(crate) use super::blocked_orphans;
pub(crate) use super::build_use_expand_display;
pub(crate) use super::collect_unwalked_installed_blockers;
pub(crate) use super::cpv_cycles;
pub(crate) use super::dep_child_root;
pub(crate) use super::fetch_bytes_to_download;
pub(crate) use super::fetch_restrict_files_all_present;
pub(crate) use super::file_blocker_conflicts;
pub(crate) use super::fill_uninstall_displays;
pub(crate) use super::find_hard_cycles;
pub(crate) use super::flat_dep_atoms;
pub(crate) use super::flipped_parent_display;
pub(crate) use super::forced_or_masked_flags;
pub(crate) use super::greedy_lookahead;
pub(crate) use super::greedy_lookahead_in;
pub(crate) use super::greedy_slots_below_best;
pub(crate) use super::hold_message;
pub(crate) use super::holder_has_route;
pub(crate) use super::holder_routes;
pub(crate) use super::insert_orphan_removals;
pub(crate) use super::installed_instance_accepts;
pub(crate) use super::is_built_slot_op;
pub(crate) use super::keyword_mask_marker;
pub(crate) use super::mark_cross_edges;
pub(crate) use super::merge_bound_cpv;
pub(crate) use super::merge_bound_dep_atoms;
pub(crate) use super::merge_bound_version;
pub(crate) use super::merge_order;
pub(crate) use super::older_owner_plan_ok;
pub(crate) use super::older_owner_request;
pub(crate) use super::orphans_refusal;
pub(crate) use super::parent_use_state;
pub(crate) use super::provider_atoms;
pub(crate) use super::provider_atoms_accept;
pub(crate) use super::removal_orphans;
pub(crate) use super::removal_owners;
pub(crate) use super::request_updates;
pub(crate) use super::required_set_reachable_cps;
pub(crate) use super::resolve_blockers_with_seeds;
pub(crate) use super::resolved_dep_targets;
pub(crate) use super::slot_operator_rebuild_entries;
pub(crate) use super::split_cpv;
pub(crate) use super::topological_merge_order;
pub(crate) use super::tree_follow_atoms;
pub(crate) use super::tree_route_atoms;
pub(crate) use super::use_display;
pub(crate) use super::vercmp_ordering;
pub(crate) use super::visibility_provenance;

#[cfg(test)]
mod tests;

mod deps;
mod fact_tree;
mod kept;
mod or_overrides;
mod outcome;
mod pool;
mod provider;
mod solve;
mod validation;

pub(crate) use deps::*;
pub(crate) use fact_tree::*;
pub(crate) use kept::*;
pub(crate) use or_overrides::*;
pub(crate) use outcome::*;
pub(crate) use pool::*;
pub(crate) use provider::*;
pub(crate) use solve::*;
pub(crate) use validation::*;
