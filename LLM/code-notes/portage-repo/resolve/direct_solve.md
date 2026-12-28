# crates/portage-repo/src/resolve/direct_solve.rs
Solves slot conflicts directly, without backtracking.

## struct DirectSolveInput
- Backlog #90 (S2): Portage `_solve_non_slot_operator_slot_conflicts` (`depgraph.py:1774-2106`), run unconditionally by `_process_slot_conflicts` (`:2108-2116`) -- no backtracking gate (the bt0 capture says `backtrack: 0/0`, zero retries, yet reconciled). Portuale used to reconcile solvable shapes only through its backtrack retry loop, so at `--backtrack=0` it recorded the conflict (notice + rc 1 since #62) where Portage is silent.
- A conflict package with no non-conflict parent edge is unforced and removed (`_remove_pkg`), its parents re-walked (`_dep_stack` + `_create_graph`), and the removed instance reported via `_conflict_missed_update["slot conflict"]`. Portuale mirrors the verdict computation (forced/non-forced sets, `or_tuple` first-pulled, `non_matching_forced` protection, the `is_arg_parent` installed exclusion, the `_slot_operator_replace_installed` skip) over its own recorded `SlotConflict`s; removal drops the merge entries and prunes single-instance survivors, and the re-walk is folded into the settle (the walk already resolved every remaining entry -- S2 cells carry no blockers on removed instances, so no `_validate_blockers` rerun is owed).
- Backlog #1235: indirect conflict candidates (children reachable only through conflict packages, `:1808-1829`) are modelled. Merge-bound entries whose every parent entry is a conflict participant or another indirect entry become `Indirect` graph nodes, get edges from their parents, and are removed as orphans when no forced node reaches them. The whole conflict set shares one forced propagation (`propagate_forced`), so an indirect node linking two conflicts (the losing candidate's child pinning another package) no longer constrains the plan and is dropped at `--backtrack=0` too. The winner's repointed row also gets its own dependency edges recomputed from its metadata (`pass/slot_conflicts.rs`), not the loser's.
- Removal runs after the blocker filing (Portage validates blockers after solving): blocker rows anchored to a removed entry are out of scope -- no S2 cell has them.

## struct DirectSolveOutput
- Merge instances to drop, each with the surviving same-slot version that takes over its merge row (`(category, package, removed_version, kept_version)`). The row is repointed rather than deleted: Portage merges the kept instance (its row stays), while the removed one vanishes -- and portuale holds one row per cp anyway. Conflicts with >= 2 surviving instances (the rest dissolve with the removal -- their story is the skip notice, not a block).

## fn direct_solve_atom_matches
- Portage `(parent, atom)` matching (`atom.match(pkg.with_use(...))`, `:1921-1930`) with portuale's display-grade metadata: the structural probe carries the tree slot/sub-slot (the same `slot_conflict_meta` convention the record path uses), and `[use]` deps are checked against the instance's own resolved flags (merge entry display, else tree-effective, else vdb -- see `direct_solve_instance_use`). `for_skipped` selects Portage's plain-match form used for the missed-update recording (`:2083-2094`, no `is_arg_parent` gate there).
- A bare `cat/pkg:=` matches its own conflict's every instance: Portage matches the raw atom structurally (`atom.match(...)` has no built-binding step -- the `:=` only narrows by slot linkage), while portuale's list matcher does not implement the built operator at all (it would match nothing and wrongly dissolve the need_rebuild-trailer conflict). Slot and cp always agree here (edges are per-conflict); version/USE never discriminate a same-slot `:=` pull.
- #270: a *versioned* bare `:=` atom (`>=cat/pkg-4.02:=`) still discriminates by version in Portage (`atom.match` applies the version; the `:=` only narrows by slot linkage, which this per-conflict edge already shares), so drop the operator and match the rest. Without this `mllabltk`'s `>=mlocaml-4.02:=` accepted the installed `4.01.0` and never forced the `4.02.1` instance.

## fn direct_solve_instance_use
- Portage `pkg.with_use(self._pkg_use_enabled(pkg))`: a merge instance with an entry reads its resolved display flags, a merge instance without one (shadowed second instance) reads the tree candidate effectively, an installed instance reads its vdb record.

## fn direct_solve_arg_mode
- Portage `_want_installed_pkg` (`depgraph.py:7280-7302`) folded to what the direct solve needs: the installed instance is "argued" (excluded from every parent's match list) exactly when the user explicitly requested that cp (a top-level atom targets it) without `--exclude` and outside selective mode. Excluded/selective runs want the installed package (`True`), as does a cp nobody asked for.

## fn direct_solve_slot_conflicts
- Insertion order for `or_tuple` first-pulled (`:1998-2006`): merge instances in walk (entries) order, installed ones after (Portage's tracker order for installed nodes is walk-dependent; every S2 oracle tuple is all-merge, so this is untested beyond that -- documented here, not silently assumed).
- All conflict members, for the non-conflict test (`:1897-1901`): a parent whose (cp, version, installedness) names a conflict instance draws a package-to-package edge instead of the `non_conflict_node` substitution.
- `parent_identity`: full `cat/pkg-ver:slot/sub::repo` form (Portage's own): strip the slot/repo suffix `split_cpv` cannot read.

## fn conflict_held_for_rebuild / fn conflict_parent_node / fn add_conflict_edges
- Slot-operator rebuild conflicts never enter the direct solve (`:1784-1788`): their key is `(root, slot_atom)`; portuale's replace set is cp-keyed, which is the same gate at this granularity (#24/#78 territory, not #90). Neither do conflicts that feed the need_rebuild trailer: an installed parent whose built slot-operator atom (`:=` with a sub-slot, Portage `Atom.slot_operator_built`) cannot rebuild (`--exclude` / `--useoldpkg-atoms`) is Portage's rebuild-path residue, not remove-path material -- removing the reinstall would silence the trailer the F-A2 gate exists to print. (The masked-or-unavailable-ebuild reason stays the filed follow-up: this gate only knows the two pinned reasons.)
- Edges: (parent node, matched instance indices). A top-level `(Argument)` pull (empty cpv): no package parent, so the shared sink. Its atom still matches normally. A parent that is an indirect entry maps to its own node instead of the sink (#1235).
- Autounmask-broken USE or multislot (`:1926-1931`, bug 220341): protect the whole conflict from removal instead of solving it wrong.

## fn indirect_entries / fn add_indirect_edges / fn propagate_forced
- `protect_forced_instances` became the shared `propagate_forced` taking graph seeds from `graph_seeds`.
- 2026-12-27 review: one loop drains the plain edges, resolves one `or_tuple`, and repeats, so a tuple found through an earlier tuple's winner is resolved too. Seeds are a list, not a `HashSet`: their order decides which tuple is resolved first.
- `indirect_entries` is a fixpoint over the entries in order. The earlier queue started from a `HashSet` and never looked again at a rejected candidate, so the same command gave different plans. A requested package (`top_level`) is never indirect: with `--backtrack=0` it silently left the plan together with the loser that also needed it.
- Backlog #1235: children reachable only through conflict packages and indirect entries (`:1808-1829`) join the global conflict graph; `or_tuple`s resolve only once every plain package had its chance (`:1994-2006`), an already-forced member satisfies the dependency, otherwise the first-pulled member wins ("the package that was pulled first, as this should be the most desirable choice"). Dependencies of forced packages join the set (`:2012-2020`), and indirect entries no forced node reaches are emitted as empty-keeper removals so the loser's children leave the plan.

## fn pair_instance_with_others
- The take-over version: the first surviving same-cp instance (installed, or a forced merge) in conflict order -- never the removed instance itself. Empty when every instance drops (degenerate: no edge reached anything); then the entry is deleted outright with no notice owed (there is no keeper to report against).
- Missed-update recording (`:2063-2106`): for the removed instance, every parent of every *other* instance whose atom does not accept it. No `is_arg_parent` gate here, exactly like Portage.
- Backlog #230: the slot instances' own `use_display` is the slot-collision notice's IUSE-only rendering; the skipped block renders Portage's full `pkg_use_display` instead (recomputed here -- the notice keeps its own).
- #270: a parent no merge entry replaces, whose installed instance carries the atom, is Portage's installed (nomerge) node -- `installed in '<root>'`, vdb slot/repo, like the #205 rows of `backtrack_missed_updates` -- not a merge-scheduled one. A merge-scheduled parent keeps the tree form.
- Backlog #242 Slice D: per-node roots (the missed instance rides the rejecting parent's edge; a merge parent rides its entry; installed parents ride the walk root — always the target walk here).
- #270: blocks in the order their missed package was first recorded (Portage renders its `_conflict_missed_update` dict in insertion order, `depgraph.py:1529-1565`); only the parents inside one block are sorted -- Portage iterates a set there, so any fixed order is as good, and a stable one keeps the output deterministic.

## gate threading (#571)
- `DirectSolveInput` carries the gate into the skipped-block displays; `direct_solve_instance_use` stays raw (installed-anchored addressed read of the instance's own version).

## fn direct_solve_atom_matches (#1077)
- A merge instance is probed with `merge_instance_meta` (graph entry first), an installed one with `slot_conflict_meta` as before. A binary-only version probed as `cat/pkg-ver:/::` matched no atom with a slot.

## fn binary_parent_has_ebuild / solve_one_conflict (#1264, #1263)
- A slot conflict whose parent edge is a merge-bound binary package's built slot-operator atom and which has a visible same-or-newer ebuild replacement in its slot is left to the feedback ABI probe instead of the direct solve. The probe masks the stale binary parent; without the deferral the direct solve drops the newer provider and keeps the old binary's dependency (the g11_slotbt bins_bare shape).

## fn solve_one_conflict (#1219 benchmark, see above)
- An `or_tuple` picks the member with the fewest conflicts left with two forced instances, then the first pulled. Portage takes the first pulled only, and aborts with a slot conflict at `--backtrack=0` when that member's own dependency pins another version (`oldslotprov-2.0` -> `oldslotabi` -> `=oldslotprov-1.0`). A consistent plan exists, so portuale takes it (charter: the end state must be consistent). #1235 had lost this case; pinned by `test_debug_oldslot_conflict_*` in `test_emerge_pretend_contract.py`.

## fn instances_without_entry
- The plan holds one row per package and slot, so the other merge instance of a conflict has no entry and `parent_entries_of` cannot see its dependencies. Without its edges the kept instance's own dependency looked like the loser's orphan: `emerge -puD oldslotcons` planned nothing (#1235) or planned `oldslotprov-1.0` without `oldslotabi`. All `||` alternatives count, so at worst a package stays that a second walk would have dropped.
- Removed 2026-12-28: `run_walked_pass` (`resolve/driver.rs`) walks every kept instance the plan had not expanded, so there is no instance without an entry left to look for.
