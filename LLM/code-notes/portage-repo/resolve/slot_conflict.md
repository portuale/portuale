# crates/portage-repo/src/resolve/slot_conflict.rs
Slot conflicts: records, merging and rendering.

## struct SlotConflict
- The atom that reached this slot *second* doesn't accept the version the *first* one already caused to be resolved (and recursed into). Two atoms requesting *different* slots of the same package (e.g. `dev-lang/python:3.11` and `dev-lang/python:3.12`) are normal, valid coexistence, not a conflict at all -- Portage, and portuale (see `resolve_pretend_graph`), treat them so.
- Same "report, don't enforce" spirit as `BlockerConflict`: Portage's own depgraph treats an unresolved slot conflict as fatal and refuses to proceed; portuale instead reports it and keeps going (using whichever version was resolved first). `--pretend` itself never touches anything, so nothing here is truly "fatal" to calculate.
- `instances`: Portage `slot_collision_handler`'s per-`slot_atom` `(pkg, parent_atoms)` data, used to render the `!!! Multiple package instances ...` block.

## struct SlotConflictInstance
- `use_display`: Portage `pkg_use_display(pkg, ...)` for a scheduled-for-merge instance -- the `USE="…"` (+ one `VAR="…"` per non-hidden `USE_EXPAND` group) pairs on its own `(… ebuild scheduled for merge) USE="…" pulled in by` header line. Every `IUSE` flag, enabled-first, `( )`-wrapped for profile force/mask (same `build_use_expand_display` the `--info` block uses). For an installed instance the same pairs built from the vdb's own `IUSE`/`USE` (see `installed_use_display_for`).
- `installed`: Portage's installed nomerge node -- an already-installed version kept in the graph by a residual consumer pin (see `build_residual_slot_conflicts`).

## struct SlotConflictParent
- One parent that pulled a `SlotConflictInstance` into the graph. See `SlotConflictInstance::parents`.
- `parent_cpv`: `cat/pkg-ver:slot/sub_slot::repo` for a dependency, or empty for a top-level atom (rendered `<atom> (Argument)`).
- `use_display`: Portage `pkg_use_display(parent, ...)` -- the parent package's own resolved `USE="…"` on its `<atom> required by (<parent_cpv>, …) USE="…"` line. Empty for a top-level `(Argument)` parent (Portage renders a bare `""` for a non-`Package` parent). For an installed parent the vdb's own `IUSE`/`USE` (see `installed_use_display_for`).
- `installed`: Portage's installed nomerge parent -- an already-installed package whose recorded atom the merge breaks. Always false for merge-vs-merge conflicts.
- #752 / #761: `SlotConflictParent` no longer carries the parent's merge-row kind. It was stamped at five build sites (a placeholder at four, corrected at finish time by the refile, the singleton passthrough and the replay); #761 removed the field. The renderer now reads the kind from the settled entries, parsing `parent_cpv` through `split_cpv` into `parent_source_for`, so `conflict_instance_kind` and the parent label share one lookup. Installed parents never read it: the renderer takes the installed arm first.

## fn slot_conflict_meta
- The same re-lookup `slot_changed` / `deps_changed` already do. Slice 4's slot-collision block uses it to print the Portage `(<cpv>:<slot>/<sub>::<repo>, ...)` form for every conflicting instance and every parent.

## fn parent_source_for (#752)
- The one lookup behind both conflict labels (#761: exported, shared by `conflict_instance_kind` and the parent label in `pretend/problem_reports.rs`): the settled entry's own `source` for the puller `(category, package, version)` tuple, `Ebuild` when no settled entry answers. Single-root match by evidence, not size: the puller tuples carry no resolving root, and neither the S0 capture (fixture `ROOT` equals `PORTAGE_RUNNING_ROOT`, no `targets_running_root` entry in `s0.json`) nor any of the 4900 corpus stdout cases (no running-root merge row at all) settles one `(category, package, version)` in both roots -- so no root is threaded, and the `Ebuild` fallback is unreachable-but-total rather than silent. A cross-root `(cat, pkg, ver)` collision shape would have to be invented (no fixture or corpus cell grounds it); if one ever appears, this is where the root goes.

## enum InstalledSide
- #57's installed-instance collisions (Portage `_add_pkg` feeds installed nomerge nodes to `_package_tracker` too, so one slot holding an installed node plus a merge node is an ordinary slot collision).

## fn build_slot_conflict
- Portage `slot_collision_handler`'s `(pkg, parent_atoms)` per `slot_atom`. Each `slot_pullers` entry files under whichever instance its atom matches (under A when it matches both -- a bare atom pulled the resolved one).
- `installed_side` (#57): an installed nomerge node's sub-slot/repo, `USE=` display and use-dep flag sets come from the vdb (`installed_refs` / `installed_use_display_for` / `installed_pkg_iuse_and_use`, exactly what `build_residual_slot_conflicts` uses) instead of from the repo candidate carrying the same version, and its instance renders `(… installed in '<root>')`. `None` for merge-vs-merge conflicts.
- An installed instance's own vdb `(sub_slot, repo)`: the repo the *installed* copy came from can differ from whatever currently provides that version, and a version no longer in any repo has no candidate at all -- both of which `slot_conflict_meta` would render as empty strings.
- The match strings carry the sub-slot (Portage matches puller atoms against full packages, not slot-only strings): without it, a *built* slot-operator puller (`cat/pkg:S/SS=`) matches neither instance and vanishes from the notice entirely -- which also starves the `need_rebuild` scan of exactly the parents it exists for. A missing sub-slot (version gone from every repo) keeps the old slot-only shape.
- USE-aware filing: Portage lists every puller and display-filters by reason; portuale's two-instance model files by match instead, so a USE-mismatching parent must land on the instance it actually pulls (e.g. `>=T-1.0[x]` under 1.0, never under the x-off 2.0 it version-matches). Without this, USE parents file under the wrong instance and vanish from the notice (their atom satisfies the other side).
- Unparseable atoms (soname and friends never reach pullers, but be permissive): file by string match.

## fn slot_conflict_puller_cpv
- The Portage `(<cpv>:<slot>/<sub>::<repo>, …)` form.

## fn record_slot_conflict
- Portage keeps one collision handler per conflicting slot, accumulating every puller; portuale pushes per mismatching atom, so a second distinct atom hitting the same pair (e.g. two USE-deps pulling the older version) must re-render the record from the pullers recorded so far -- which `build_slot_conflict` already does from the live `slot_pullers` map, making the merge a pure replace. Records that differ in any key element are unrelated and still append (the pre-existing multi-slot behavior is untouched).

## fn merge_same_slot_conflicts
- #142 S2 F1: `record_slot_conflict` files one record per mismatching atom, so a three-version contention lands as two two-instance records (pg0's `b c a` order: `(X-3,X-2)` + `(X-3,X-1)`); solving each independently keeps a version a later atom rejects, and the repoint loop's second removal finds no entry and vanishes silently -- the row settles at X-2 against B's `<X-2` bound. The joint record carries every contending instance with per-instance parents re-filed from the live pullers (a puller files under *every* instance its atom fully satisfies -- the pairwise `hits_a else hits_b` rule of `build_slot_conflict` generalized to n-way), so the solver sees the whole contention exactly like Portage's per-slot collision handler and keeps the uniquely jointly-satisfying version from any walk order. Singleton groups pass through untouched; a merged record inherits the first record's `resolved_version`/`conflicting_atom` (render fields, only read when the conflict survives the solve).
- The same structural probe `direct_solve_atom_matches` matches puller atoms against (see its doc comment): tree slot/sub-slot, USE checked against the instance's own resolved flags. #291: an installed instance carries its own vdb sub-slot (`build_slot_conflict` read it there); the tree's metadata for the same version can differ, or be absent, and would drop a built `:S/SS=` puller from the instance it actually pulls.
- #752 added `entries` to the args so the refile and the singleton passthrough arm could stamp `parent_source`; #761 removed the field and the argument again. The singleton arm now passes the mid-pass record through untouched (first-hit filing, not the refile's every-instance filing).

## fn synthesize_surviving_conflict_entries
- Backlog #148. The walk graphs one entry per `(category, package, slot)` (the `resolved_slots` conflict arm records the `SlotConflict` and moves on), so a surviving conflict's other instances have a notice but no merge row -- while Portage prints a row per instance (bed `l0-fx-20260922T192350Z`, cell `-D dev-libs/slotusegroup`: Portage schedules both `slotusetarget-1.0` and `-2.0`, portuale only `1.0`, notices identical, rc 1 both sides).
- The solver's inputs -- and every solved cell -- are byte-identical to before: a dissolved conflict has no row owed (the removal machinery already repoints or deletes the loser's row), and only a conflict Portage would print before giving up gains rows.
- Slot / sub-slot / repo / USE come from the same tree-candidate reads the notice uses (`refresh_entry_use_display` on a one-entry slice, the #141 precedent -- existing entries are untouched), `required_by` from the same cp-union the post-walk fill gives its siblings, and scheduler edges resolve to it through the USE-narrowed `match_candidates`, so it orders like a walked node. Two corrections since: USE indeed flows through `refresh_entry_use_display`, and since #610 the repo flows from the instance (`inst.repo_name`, so the row renders `::testrepo` like Portage's); slot/sub-slot stay deliberately absent -- these conflict rows render slot-less on both sides. Deliberately *not* carried over: the instance's own deps (walking them would need a second walk -- the same documented non-leaf staleness as the #142 S2 F3 keeper-blocker flattening), its blockers (a second-instance blocker is a new number, not this item), and the ebuild-metadata row decorations (`interactive`, fetch-restrict / `download_files`, `keyword_mask`, `provenance`, binary `source`) -- all default to the plain-undecorated `New` shape. Each is a filed-later residue if a bed ever shows a twin that needs it, not silent scope growth here.
- File beside its siblings: Portage prints the conflicting instances adjacently (`1.0` then `2.0` at the head of the S0.1 capture), and discovery order settles scheduler ties.
- Backlog numbers removed from the comment (original text): Backlog #610: the instance's repo, so the row renders `dev-libs/r592ds-1::testrepo` like Portage's instead of the repo-less `dev-libs/r592ds-1::`. Slot/sub-slot stay absent deliberately: these conflict rows render slot-less on both sides. Portage: D-portage.txt (r1 S0).

## fn build_residual_slot_conflicts
- Portage `_complete_graph`'s end-of-walk unsatisfied-dep loop (`depgraph.py:8770+`) adds the installed package satisfying a broken deep dependency as a nomerge node, so the run reports it as a slot collision against the merged version instead of silently breaking it -- merge instance vs installed instance, exit 1. Portuale reports the same shape without carrying the nodes.
- Verified live against Portage 3.0.82.2 (`=paired-2.0` over a keeper pinning `=paired-1.0`, and the needer/othermod triangle): Portage prints the merge list with the upgrade *and* the conflict block, exit 1 -- where portuale used to mask the version into invisibility (`!!! no visible ebuild`) or fail the top-level atom outright.
- `dropped` accumulates across backtrack passes, so a pin can outlive the reason it was recorded: its consumer may be merge-bound in the final graph (e.g. a `:=` rebuild seeded by a later pass). `reverse_dependency_constraints`'s own "consumer being replaced" skip applies against the final `entries` (Portage `depgraph.py:2512-2522`).
- Fold every dropped consumer pin for the group into the installed instance's parents (Portage lists each installed consumer beside the hard pullers already filed above). A pin belongs to a record only when it guards that record's own installed version. The pin's built `:S/SS=` atoms (`built_render`) join first, verbatim: they miss the merge version by sub-slot and are conflict atoms for the backtrack (D:2189-2197). Backlog #607: a pin whose own atom was stripped from one of those built atoms (`pin_from_built_atom`) renders only the built form, since Portage's parent atoms are the consumer's dep atoms verbatim and the stripped text never exists there (Portage 3.0.83 on r25: `<r25lib-2.0:0/1=` then the dynamic-deps `<r25lib-2.0:=`; `--dynamic-deps=n` only the first, `FakeVartree.py:179-195`). A plain pin beside a built sibling keeps both rows. The pins are processed in `Ord` order, so a pin collected in a later pass cannot reorder the parents. The record also feeds the backtrack as a conflict (`file_consumer_pin_conflicts`).

## fn residual_conflict_for_pin
- A pin matching no installed version means the consumer was already broken (Portage's `initially_unsatisfied` skip). Parents unioned across pins.
- Backlog #222: a `[use]`-carrying pin (a USE-break dropped pin) version-matches the merge by construction -- `match_from_list` never reads use-deps, same as Portage's -- so the holds check must also evaluate the pin's use-deps against the merge's own decided USE (Portage `violated_conditionals`, the same check that fired the pin). A merge whose USE still breaks the pin stays reported; an uncomputable merge USE falls back to the version-only check, today's behaviour. A pin the final version satisfies after all reconciles silently too (Portage reconciles silently).
- The installed version the pin preserves: the highest installed one it matches (Portage's `matches[-1]`).
- Merge parents: this pass's hard pullers matching the merged version (plus every top-level Argument puller -- Portage files an `(Argument)` parent under a reason exactly when the other side is installed, which a residual always is).

## gate threading (#571)
- `slot_conflict_meta`, `slot_conflict_puller_cpv`, the display fns (`slot_conflict_flag_sets`, `skipped_update_use_display_for`, `pkg_use_display_for`, `skipped_consumer_use_display`) and every `*Args` struct carrying `repos` (`Build`, `MergeSameSlot`, `Residual*`, `Synthesize*`) carry the gate. Installed instances keep their vdb branch.

## fn add_merge_parents
- #606: files each `merge_parents` row as an installed parent (`installed in`, vdb USE) of every merge-bound instance of the conflict its atom matches (tree sub-slot when the record has none). Called in `collect_feedback_inner` right after the reverse scan and again after `file_consumer_pin_conflicts` (so the backtrack ranking, `slot_conflict_mask_choices`, counts the atom: Q19's two choices both carry two atoms, as in Portage's `_slot_confict_backtrack`), and in `collect_autounmask_and_conflicts` from `BacktrackParams::merge_parents` after the residual records (so the printed block has the row). The driver's best-run report accumulates them like `dropped_pins`. Not part of the backtracker's state equality.
- Backlog numbers removed from the comment (original text): Adds each installed consumer's `||` arm the merge satisfies as a parent of the merge-bound instance it matches (backlog #606).

## struct SlotConflictParent (field removed, #761)
- The removed `parent_source` held the merge-row kind (`[binary` vs `[ebuild`); `merge_same_slot_conflicts` took `entries` fed from `state.entries` by the finish driver only to stamp it. Both are gone; see `parent_source_for`.

## fn merge_instance_meta
- #1077 (2026-12-20): a merge-bound instance's `(sub_slot, repo, slot)` comes from its `GraphEntry` first; `slot_conflict_meta` reads ebuilds only, so a version only a binary provides (host: `dev-libs/libgit2-2.0.0-1`, SLOT 0/2.0, tree has 1.9.x) came out `("", "", "")`. The conflict instance then had no sub-slot, the built pullers `libgit2:0/2.0=` matched neither instance (`portage-dep` `matches_slot` requires the sub-slot when the atom has one), `direct_solve` dropped 2.0.0 as a skipped update (`0/::` row) and kup build 3 stayed with a dangling dependency.
- Per-field fallback: an empty entry value, or a binary's `__unknown__` repo (no `REPO` in the index), falls back to the tree's value. Without it the #738 pin (`test_slot_conflict_binary_instance_reads_binary_scheduled_for_merge`) read `::__unknown__` instead of `::testrepo`.

## fn entry_sub_slot
- #1077: the existing-entry match strings in `pass/existing_slot.rs` (`step_existing_slot`), `pass/unresolved_dep.rs` and `slot_expand.rs` read the entry's own sub-slot, else the ebuild's.

## fn build_slot_conflict (#1077)
- New args `entries` (merge-bound instances read through `merge_instance_meta`) and `current` (the candidate behind `current_version` before it is graphed: `graph_resolved_entry` and the `existing_slot` paths pass the resolved candidate). The current candidate fills only the sub-slot, and the repo when the tree does not know it.
- Unit: `build_slot_conflict_reads_a_binary_only_instance_from_its_entry`. pmtest: `test_1077_binary_only_provider_build.py`.

## fn build_residual_slot_conflicts (whole atom)
- An installed parent renders `raw_atom` with its conditionals evaluated against its own USE, not the stripped `atom`: `<dev-libs/l-2[-x]` showed only the version half (backlog #1420).

## fn synthesize_surviving_conflict_entries (installed instances)
- An instance that is the installed package itself (same slot, version and USE) is marked `installed` and gets no merge row; it was shown as `rS`, a merge in a new slot (backlog #1421). The other rows say upgrade, downgrade or rebuild when the slot is occupied, `NS` only for a really new slot.

## struct ParentUse
#1454: pullers are filed with the atom as written (`b[foo=]`), for the display. Whoever judges the atom must read `flag?`/`flag=` with the parent's USE: the vdb USE for a kept installed parent, the planned USE for a merged one. `use_deps_satisfied` ignores conditional forms, so without this a conflict looked solved.

## fn build_slot_conflict (#1457)
`refile_singletons` is gone: the parents of a conflict are always filed again from the live pullers, so a parent that no longer matches is never listed as one that does. An instance's own `sub_slot` is used; the tree is read only when it is empty, because a version that exists only as a binary package has no ebuild to read (#1077).
