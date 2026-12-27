# crates/portage-repo/src/resolve/assemble.rs
Assembling the final result.

## fn assemble_result::backtrack_restarts
- Backlog #59 S2: the search's restart count (`passes - 1` inside `backtracking_resolve`'s loop).
- #977 S2: the result's counts are stored into the run's `ProgressCounters` as the result is built (`set_restarts(backtrack_restarts)`, `set_max_restarts(ctx.backtrack_max)`), so the snapshot carries the same `backtrack: N/M` the text line prints. A later assembly of the same search overwrites them.
- Backlog numbers removed from the comment (original text): A slot-operator rebuild joins the walk as a parentless root, so no edge says why it is in the plan: name the provider whose new sub-slot caused it (#713).

## fn assemble_result abi-rebuild fallback
- #713 parent naming reads the full scan/continuity pair list before `drop_masked_pairs` removes display pairs for a masked installed provider, so a rebuilt consumer still names the provider whose new sub-slot put it in the plan.
- Portage depgraph's slot-operator auto-rebuild (backlog #24 S3): the consumers themselves are walked nodes now (seeded + flipped in `run_pass` from `params.slot_operator_replace_installed`). `collect_feedback` already ran the scan for every pass it decided.
- Nothing is synthesised here -- only the `_forced_rebuilds` display pairs are recomputed for `_show_abi_rebuild_info`.
- Backlog #268: raw request atoms for the #252 gate.

## fn assemble_result continuity pairs
- Backlog #214 (v2 `#24e`): continuity pairs for conflict-fired rebuilds (see `slot_conflict_abi_display_pairs`) -- shapes the scan already covers render exactly once.

## fn assemble_result emptytree gate (#601)
- Portage's `--emptytree` never selects an installed package (`depgraph.py:7917-7925`), so `_slot_operator_update_probe` has no installed parent or child to file: `_dynamic_config._slot_operator_replace_installed` stays empty, `_gen_reinstall_sets` (`:5473-5497`) yields no slot-operator set arg, and `_compute_abi_rebuild_info` (`:931-950`) seeds `_forced_rebuilds` from nothing. Under `ctx.empty` the display pairs (scan + continuity) and the `r`-tagging `probe_replaced` mirror are therefore both empty; `--rebuild-if-*`'s `__auto_rebuild__` args are unaffected.
- Pinned by `tests::graph::emptytree_files_no_slot_operator_rebuild_pairs`: the same graph without `-e` still pairs the provider with its rebuilt consumer.

## fn assemble_result rebuild-if entries
- Same `all_installed_packages` scan / entry shape as the slot-operator pass.
- Portage `_rebuild_config.trigger_rebuilds()` (`--rebuild-if-unbuilt` / `--rebuild-if-new-rev` / `--rebuild-if-new-ver`): an installed package whose build-time dep is being merged this run gets its own `[ebuild R]` rebuild entry.

## fn assemble_result resolution-walk dump
- Emitted here (final entries, successful pass) rather than threaded through the BFS (see `resolver_trace::dump_resolution_walk`).

## fn assemble_result merge-order sort
- Backlog #278: Portage `get_cycles` iterates digraph insertion order.
- #977 S2: the sort is where `Phase::Order` is stored (`topological_merge_order` is the merge order's only producer; `crates/portuale` renders the already-sorted entries). `run_pass` resets the phase to `Resolve` at the next pass start.

## fn buildpkgonly_deps_unsatisfied
- Backlog #1246: the check follows Portage's `_resolve` `hasallzeros(ignore_priority=DepPrioritySatisfiedRange.ignore_medium)` over the entries' edges (`resolved_dep_targets`): an edge to another merge-bound entry is ignored when an installed package satisfies its atom (`dep_edge_satisfied_by_installed`), when the edge is optional, or when it is not a build-time edge (except an unsatisfied runtime slot-operator edge). A dependency satisfied by an installed older version no longer refuses an upgrade whose dependency also merges; a dependency not installed at all still refuses. Shared with the PubGrub bridge (`solver_bridge/outcome.rs`). Pinned by pmtest `test_1246_buildpkgonly_installed_satisfies.py`.
- Portage `depgraph.py:5706-5717` (see `GraphResult::buildpkgonly_deps_unsatisfied`). Backlog #72 B3.
- Backlog #143 S1: Portage's hard blocker edge defeats the all-zeros check the same way (upstream pg1 A/B: the three rows print, then the two `!!!` lines, rc 1). After the S1 gate the only uninstalls that can exist under `buildpkgonly` are strong-buildtime ones, exactly Portage's abort shape.

## fn build_cycle_display (buildpkgonly check)
- Calls `buildpkgonly_deps_unsatisfied`; the call site itself is unchanged.

## fn build_cycle_display (hard cycles)
- `topological_merge_order` already left such a cycle in discovery order (it can't linearize one).

## fn build_cycle_display (restart cycles)
- Backlog #221: either backtracking never ran (`--backtrack=0`, where Portage fails instead of retrying: pg5's runtime-closing ring) or a retry ran and the demotion did not break it (Portage's `unsolved_cycle` -- e.g. a single-branch `||` closing the ring, demoted but still picked as last resort). Portage's own error block covers these (its `get_cycles` runs over the `medium_soft` rung, which keeps unsatisfied runtime edges). Same precedence as `collect_feedback`'s own trigger; with backtracking on, a clean pass carrying a trigger cycle always retries out of `collect_feedback`, so a settled one either broke the ring (nothing to report) or is unsolved (recorded map).
- Backlog #517 (a): the ring rotates so the lowest-`discovery` node comes last (its successor starts the print), matching Portage's `get_cycles` choice of printing from the first node's child -- the old lowest-index rotation put `sbrA` first where Portage starts at `sbrB`. It also dedupes the one-cycle-per-hard-edge repeats into a single ring.

## fn build_cycle_display (cycle enumeration)
- Portage `circular_dependency_handler`, fed by `get_cycles` over the `medium_soft` rung. Only a reported hard cycle consumes either number.

## fn collect_autounmask_and_conflicts (records)
- Backtracking slice: recorded during the already-resolved-slot re-check (see `autounmask_use_change_records`) -- the "necessary to proceed" block.

## fn collect_autounmask_and_conflicts (coalescing)
- Portage `_display_autounmask` iterates `_needed_use_config_changes.items()` (one entry per `pkg`) and joins every flipped flag of that pkg into a single `>=<cpv> flag -flag …` line, in the order the flips were discovered. E.g. `>=dev-qt/qtbase-6.11.1` needing both `cups` and `vulkan` (each from a different consumer) landed on two lines. Join tokens, drop a flag already present.

## fn collect_autounmask_and_conflicts (USE-line refresh)
- Portage `_pkg_use_enabled` consults `_needed_use_config_changes` for the display regardless.
- Portage `--autounmask-backtrack` off (the default): the backward-cascade re-check folded a `package.use` change into `autounmask_use_config` but the driver did NOT re-drive the walk, so the affected package's entry still shows its pre-flip USE.

## fn collect_autounmask_and_conflicts (residual slot conflicts)
- Portage's nomerge-node collision report. Backlog #57: the keeper-reachable triangle (othermod's `<2.0` against the merged 2.0, and keeper's dropped pin against the same pair). Portage renders one block whose installed side lists both parents -- exactly the residual record, which carries the dropped consumer pins on top of the same hard pullers.
- Fed through `record_slot_conflict`, not appended blind: the walker's own installed-instance check can now produce a record for the very same `(package, merge version, installed version)` triple (the keeper-reachable triangle).

## fn collect_withheld_updates
- Backlog #90 (S2) + #92: same shape, same rc 0; the renderer cannot tell the producers apart.
- Backlog #209: Portage never reports the slot-operator path -- the minimizer/probe selection writes no `_runtime_pkg_mask` and no `_conflict_missed_update`, so `_show_missed_update` (`_emerge/depgraph.py:1566`) has nothing to render (the r25 shape merges silently at `backtrack: 0/20`, both bound forms of the consumer's pin). A plain-pin withhold still synthesizes its rows: Portage reaches it through the slot-conflict solver, whose "Record missed updates" tail (`:2089-2110`) runs with no `_allow_backtracking` gate, so the notice prints even with backtracking off (the #90 S2 two-target cell pins it).
- Withhold rows: alphabetical by package, then atom and consumer. Backlog #270: like Portage's `_conflict_missed_update` dict (insertion order of the solver's removals, `depgraph.py:1529-1565`), not alphabetical.
- `raw_atom` is the verbatim recorded text: the live `:=` form and the recorded `:S/SS=` form both carry a slot operator there, while `atom` is normalised (the built form strips to a bare version pin), so the raw text is what classifies the path.

## fn finalize_dep_reports
- The atom+masked data was recorded at each `NoVisibleCandidate` push. Backlog #20 for the `[use]` disclosures.
- Backlog #135 (d): the binary-dep path creates NVC entries at the merge-entry push, where the disclosure block does not run -- the reason `--usepkgonly`'s `newpkg` miss used to fall through to the bare line with `plain_miss_deps` empty.
- Backlog #195 (round 2): Portage drops the collected item from `_unsatisfied_deps_for_display`. Invariant: the `parent_flip_recorded` latch is only ever inserted on the record-and-fail path, after `suggested_parent_use_candidate` returned `Some` -- so every latched key has `parent_use_suggestion.is_some()`, and the latch-keyed walk-time gate suppresses exactly the entries these `is_some()` gates suppress. One corner breaks the converse: when the re-probe fails after the suggestion returned `Some` (the `NoVisibleCandidate` break in the `'parent_flip` arm), the entry keeps `Some` with no latch -- walk-time records a miss block for it, but the sweep and the abort renderer still skip it. Benign (no corpus cell hits it) and deliberate: the flip genuinely did not rescue the dep.
- Backlog #135 (e); backlog #248 (same no-start-node rule as the USE fill).

## fn assemble_result outcome classification
- Backlog #19 Slice 3 (see `abort_outcome`). Backlog #193: Portage's `_virt_deps_visible` recursion over the selected providers; like `find_hard_cycles` it is unconditional -- its own cheap gate (no merge-bound virtual, no probe) keeps ordinary resolves free.

## fn assemble_result missed-updates gate
- Backlog #129 (S1): Portage `display_problems` (`depgraph.py:11127-11132`) -- slot collisions or unsatisfied blockers hide missed updates as possibly irrelevant.
- Portage chains the mask dict before the handler removals (`:1533-1536`); both sources collapse per `(root, slot_atom)` keeping the highest missed pkg (`:1553-1562`, see `collapse_skipped_updates`); direct-solve rows keep first-seen block order.
- Backlog #292: portuale restarted over a conflict Portage settles in its in-pass solver, so the same record sits in both sources. Rows inside the slot keep their order.

## fn assemble_result autounmask_no_clean_tail
- Backlog #217: the Settle/Feedback params carry the pass's overlay union (see `collect_feedback`'s `grown`) -- i.e. Portage's final pass grew `_needed_use_config_changes` for a digraph node and wanted a restart instead of reaching the `_success_without_autounmask` tail -- or the pass rescued a failed dep via a parent USE flip (Portage `_apply_parent_use_changes` collecting post-failure).

## fn assemble_result (#394 restart record)
- Backlog #394: `rebuild_if_reinstalls` is the seeded parents that settled as merges (any of the four merge outcomes), sorted and deduped -- the `__auto_rebuild__` record behind the red `r`.

## gate threading (#571)
- `BuildResidualSlotConflictsArgs`, `BacktrackMissedUpdatesArgs`, `constraint_withheld_updates` and the entry-USE refresh use `ctx.gate()`.

## fn success-path ignored-user-patches rows (#509)
- `ignored_binaries` is computed from the settled merge list: see `binary_gate.md`.

## fn assemble_result: slot_conflict_solutions (#597)
- Portage's `_show_slot_collision_notice` builds the handler for the displayed pass (`depgraph.py:1740-1742`) whether or not the loop built one. The search runs here over the final records (merge-vs-merge plus residual installed-instance conflicts) and the printer decides from the result whether to explain.

## fn assemble_result residual-conflict gate (#594)
- The residual installed-instance conflicts (`build_residual_slot_conflicts`, from the dropped-pin scan of the fallback re-pass) are skipped when the walk stopped at an unsatisfied dependency outside complete mode (`!ctx.complete && pass_has_unsatisfied_dep`, the R1 gate in `feedback::pass_has_unsatisfied_dep`). Portage's stopped graph never reaches the installed instances -- they only enter through `_complete_graph` (`depgraph.py:9482`, inside `altlist` after `_resolve` returns at `:5691-5693`), so the final display (`:11273-11276`, `:1735-1736` over `_package_tracker.slot_conflicts()`) shows no such block. The try count on these cells (0/20 against Portage's 1/20) is R6's dead-end count, not this gate.

## fn assemble_result

- Charter 2a bootstrap (backlog #753): when a single USE-flag
  reduction breaks a reported hard cycle, synthesize the boot row
  after the sort and read the reduced edge set instead of failing.
  The re-run below also recomputes every other field, so any cycle
  the reduction does not break still fails exactly as today.

## `--cycle-break` rewrite and hints (Portage 3.0.84)
- `assemble_result` applies `apply_cycle_break` before sorting; a rewritten graph is judged by `remaining_cycles` instead of `find_hard_cycles`; automatic charter 2a bootstrap is suppressed when `cycle_break` or `cycle_break_explicit` is set. `cycle_break_hints` and `autounmask_cycle_break_hints` are computed for the final display.

## fn assemble_result installed-masked notice

Portage fills `_masked_installed` for every installed package that is a graph
node and fails the visibility check (`depgraph.py`, `_validate_blockers`,
`pkg_in_graph`). In complete mode its graph holds the installed closure of the
required sets, not only the rows the walk printed. Portuale's complete pass
does not walk installed dependencies (forcing `--deep` there made big upgrades
take minutes), so a masked installed package reached only as a dependency
(the stage3 `sys-libs/glibc-2.43-r2` in the L0 bed, 85 of 120 cells) had no
`AlreadyInstalled` row and no notice. The scan now also reads
`live_slot_op_reachable`, the same closure the slot-operator scans use, minus
every cp the plan has a row for. Pin: `test_1098_masked_installed_dependency.py`
(item 1098, found by 1093). Without `--deep` Portage prints the block too.

The first version of this scan still printed nothing in the bed: the installed
`glibc-2.43-r2` has no ebuild left in the tree (only newer versions), so the
candidate lookup by version found nothing. Portage tests the installed
package's own cpv, slot and repository, so `installed_masking_candidate`
stands in for the missing ebuild. A second gap: `show_autounmask` ends the run
before `final_gates`, so the block is also printed there
(`show_mask_notices`), after the set errors, as Portage's
`display_problems` orders it (autounmask, set errors, installed masked).

## fn assemble_result (runtime-order note)
- #1228: no "merged before their runtime dependencies" note when a hard cycle ends the run; nothing merges.

## fn collect_autounmask_and_conflicts (USE-line refresh from every asked change)
- The refresh reads `pass.autounmask_use_changes` after coalescing, not `params.autounmask_use_config` alone: a first flip lives only in the former, so `a` -> `l[x]`, `c` -> `l[z]` showed `USE="x -z"` while asking for `z x` (backlog #1417).
