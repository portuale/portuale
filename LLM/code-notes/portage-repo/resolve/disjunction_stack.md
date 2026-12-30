# crates/portage-repo/src/resolve/disjunction_stack.rs
Deferred `||` resolution for the default solver (02.359 S5, backlog #369).

## fn split_off_disjunctions
- Portage: `_emerge/depgraph.py`, `_queue_disjunctive_deps` (the walk over the
  `use_reduce`d struct: `||` lists appended to `disjunctions`, everything else
  yielded) and `_add_pkg_deps` (the `use_reduce` call just above it, which is
  why conditionals evaluate at split time here, not at pop time).
- The owner's effective USE is frozen at expansion: Portage evaluates
  `use_reduce` at `_add_pkg_deps` time and defers only the *choice*. A later
  in-pass autounmask flip re-runs the whole walk (driver), so the frozen USE
  never goes stale within a pass.
- Nested `||` inside a deferred alternative stays inside the stored group and
  resolves at pop time through the same `use_reduce_flat_disjunctive` call,
  i.e. immediately rather than re-deferring the way Portage's
  `_add_pkg_dep_string` re-queue would. No fixture or bed cell shapes this;
  noted, not handled.
- `virtual/*` atoms are NOT deferred (Portage appends them to the same stack
  entry): S0 (`pg359-vapp -pv`, byte-identical 4 rows) shows no divergence,
  so #397 stays unfiled per the plan condition.

## struct DeferredDisjunction
- Portage: `_queue_disjunction` (one `(pkg, dep_root, dep_priority,
  dep_struct)` entry per dep string, the whole group list resolved together)
  and `_pop_disjunction` (LIFO `.pop()`, resolved via `_add_pkg_dep_string`
  against the drained graph).
- Group order inside an entry is declaration order; entries pop newest first.
- `depth` is the entry's own depth on the main site (`enqueue_flat_deps`
  queues at `depth + 1`) and the children's depth outright on the installed
  site (`enqueue_plain_tokens` takes `child_depth`).
- The `--autounmask-use` flip path pushes a `Flip` site since #398 (was
  deliberately not a site, residue #398): see below.

## fn prepare_entry_groups / overlap_dnf_specs
- Backlog #1302: Portage `_overlap_dnf` (`lib/portage/dep/dep_check.py:940-1020`)
  plus `_dnf_convert` (`lib/portage/dep/_dnf.py:7-72`) ported over the entry's
  normalized groups. Each group is normalized with
  `portage_use_reduce::use_reduce_structured` (conditionals evaluated, single
  alternative collapsed to plain atoms like `use_reduce(opconvert=True)`), then
  split into `Plain` atoms or `Or` alternatives. Components are connected by a
  shared non-blocker `cat/pkg`; a component with two or more groups becomes one
  `Or` over the cartesian product of all groups' alternatives (rightmost
  fastest, matching `itertools.product`), duplicate groups deduplicated by
  canonical text in original index order. Non-overlapping groups and `Plain`
  entries pass through; `None` means no overlap and leaves the raw tokens
  unchanged. Portage test cases `test_overlap_dnf.py` are ported as unit tests
  in `crates/portage-repo/src/tests/disjunction_stack.rs`.
- `alternative_new_slot_count`, `alternative_scope`, `count_new_slots` and
  `slot_present` are the `new_slot_count` feed for the `minimize_slots` sort:
  see `pop_disjunction` below. The scope helper mirrors the per-group
  cross-root selection used by `resolve_target_scope_group`; installed and
  pass graph entries are searched in that root, virtual-category atoms skipped.
- #1462: `count_new_slots` takes the view its candidates come from. The walk passes `Normal`; `or_preference.rs::joined_or_groups` passes the installed consumer's view and reuses `overlap_dnf_specs` and `serialize_normalized_group`.

## fn pop_disjunction
- Portage: `_create_graph` (`while dep_stack or dep_disjunctive_stack` with
  the inner drain first). The `run_pass` loop calls this only when
  `pop_queue_item` reports both `queue` and `held_blocks` empty — the
  portuale equivalent of "the whole `dep_stack` is empty". Held seed blocks
  restore first (Portage never pops a disjunction while plain seeds are still
  stacked).
- Backlog #1302: an entry's groups are prepared by [`prepare_entry_groups`]
  before the per-group resolution loop. When overlapping `||` groups share a
  non-blocker atom cp, Portage `dep_check.py:_overlap_dnf` (soft 940-1020,
  bug 632026, duplicate-group dedup bug 891137) merges the connected component
  into one `||` group whose alternatives are conjunctions of the member
  alternatives (cartesian product); a non-overlapping group is unchanged.
  Duplicates are deduplicated by canonical group text before the product, and
  a component collapsing to one unique group keeps that group. `None` (no
  overlap) leaves the original group tokens byte-identical.
- Backlog #1302: when DNF applied, Portage's `minimize_slots=True`
  (`dep_check.py:915-918`) sorts every choice bin by `new_slot_count`
  (`dep_check.py:749-760`): the count of distinct non-virtual slots an
  alternative would newly select that are not already installed or graph
  nodes. Portuale stable-sorts each group's alternatives by that count before
  resolving it; because rank bins are filtered from the same order, stable
  sorting all alternatives first gives each tied best-rank bin the same order
  as sorting that bin (so `|| ( a b ) || ( b c )` prefers the one-slot `b`
  alternative and skips `a`/`c`; without DNF the ebuild order is kept, as in
  Portage bug 645002). Slot presence reads installed_candidates plus the
  pass's graph entries in the group's own root; virtual slots never count.
- Backlog #1238: single-alternative `||` groups such as `|| ( b ) || ( b:1 )`
  collapse to plain atoms under `use_reduce_structured`, exactly as Portage's
  `use_reduce(opconvert=True)` drops the wrapper, so `_overlap_dnf` does not
  merge them; the collapse to one slot happens in `_minimize_children` (see
  `pass/initial_outcome.md`).
- Group-free expansions push nothing, and their plains flatten through the
  unchanged closures (never invoked on `||`-free input), so the walk without
  `||` is exactly as found. `or_group_universe` and the reverse-order tricks
  in `enqueue_flat_deps` are kept by owner decision, not removed.
- Multi-`PackageArg` runs differ from Portage in one ordering corner:
  Portage drains both stacks per `PackageArg` (`_resolve`), portuale drains
  all seed blocks before the first disjunction pops. Row sets agree; order
  could differ. No cell shapes this today.

## fn enqueue_chosen_atoms
- Backlog #1277: a chosen atom satisfied only by an installed package with no tree or binary candidate clears `from_disjunction` after enqueue so the installed fallback in `apply_outcome_fallbacks` (which skips `||`-chosen edges) applies like a plain dependency; the arm's `installed` preference now makes such an atom selectable (`or_view.rs`), and the chosen edge must resolve to `AlreadyInstalled`, not a missing dependency (the `g13_orvis` world-update leg otherwise backtracked with a bogus skipped-update notice). Queue order and depth are unchanged; the clear is keyed by owner and the installed-only chosen token set.

## fn drop_onlydeps_owner_slot
- Backlog #1304: Portage keeps an `--onlydeps` node out of the package
  tracker (`depgraph.py::_add_pkg`'s `if not pkg.onlydeps:` around
  `_package_tracker.add_pkg`), so a dependency on an older version of the same
  package in the same slot does not collide with it. Portuale's one-entry-per-
  slot walk records the requested node in `resolved_slots`, so the chosen
  `<cat/pkg-2` edge under `--onlydeps` `pkg-2` would file a slot conflict and
  backtrack the target to the older version (then hide it as requested). When
  a chosen arm names another version of the owner's cp in the owner's slot,
  remove the owner's `resolved_slots` index before queueing so the dependency
  graphs as its own new entry; the hidden requested entry still carries its
  dependency edge, so `onlydeps_leaves_out` keeps the older dependency.
- Only the chosen `||`-arm path is handled here; a plain same-cp atom would
  still hit the slot index (the slot-conflict side tracked separately).

## enum DeferredSite::Flip (backlog #398)
- Portage: `_queue_disjunctive_deps` runs for every `_add_pkg_deps` expansion
  including a USE-flipped re-expansion — a restart pass expands the flipped
  package with the flip in force, so its `||` groups defer like any other.
  portuale re-expands in-walk instead, and chose the branch at flip time
  (`pg398-t`: `X` picked with neither alternative visible; Portage merges
  only `Y`). The flip now splits plains (queued in-walk, unchanged) from
  groups (pushed here) via `split_off_disjunctions` on the flipped USE.
- Pop-time resolution reuses the shared target-scope core with the backtrack
  loop's own circular map (no virtual join: a flipped owner is never given
  the Main site's pullers join, like the old expansion-time flatten).
- Pop-time enqueue mirrors the flipped pipeline: genuinely-new filter against
  pop-time visited/queued, `delta_atom_cleanly_reuses_resolved_slot`, pullers
  into `slot_pullers` plus the parent edge into `required_by_map` (Portage
  adds the parent atom even for a previously added package), `enqueue_flat_deps`
  for the kept atoms only, and merge-order edges for kept plus already-seen
  targets (Portage's drained-graph choice still orders the merge — without the
  edge `pg398` sorts `a` before `Y`). The slot-key lookup with a version check
  finds the edge target; indices are not stored (`entries.remove`/`retain`
  shift them mid-pass).
- Malformed input falls back to today's path: the splitter returns its input
  unsplit, so there are no groups and everything flattens in-walk as before.

## gate threading (#571)
- `DisjunctionPreferenceArgs` carries the gate into `alternative_downgrade_demoted` / `downgrade_probe` / `visible_tree_matches`.

## const MAX_DNF_ALTERNATIVES
- Portage `_overlap_dnf` (`dep_check.py`) has no limit. Groups that share an atom multiply: 12 two-member groups took 4 s, 16 more than 40 s with no message. Above the limit each group is resolved on its own, as before the overlap port; a possible extra slot is better than a hang.
