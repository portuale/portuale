# crates/portage-repo/src/resolve/driver.rs
The backtracking loop: one pass per node, settle or feed back.

## fn backtracking_resolve
- Phase C2 (023): Portage `_backtrack_depgraph` -- pop a node, run one pass, settle or feed the outcome back, and when the search is exhausted re-run with the deepest terminal (config-only) params. `--backtrack=0` explores no feedback at all (Portage's `_allow_backtracking` gate): the root pass settles as-is.
- #59 S2, R6 #600: Portage `_backtrack_depgraph`'s `backtracked` counter -- one per loop pass that does not end the loop. A restart always counts (D:12414-12416), even when every child it adds is rejected (no accepted node still ends the loop through the empty stack); any other failed pass counts only while unexplored nodes remain (`elif backtracker`, D:12417-12418). The final best-run re-pass after the loop shares the value, exactly as Portage's counter is frozen before its own best-run re-pass. A grown `--autounmask-use` config Portage would not restart for (its fail-fast walk fails first, or the flip changes nothing Portage checks) is not a Portage pass and is not counted: `grow_restart_counts` replays Portage's `want_restart_for_use_change` (flattened `*DEPEND`/`LICENSE` under the new USE, or a USE dep of an existing parent the change breaks) and requires the replay to complete.
- Backlog #209: the `--backtrack=0` reverse-dependency feed loop. Portage `_resolve_conflicts` (`_emerge/depgraph.py:9444`) runs `_complete_graph()` (`:8562`) with no `_allow_backtracking` gate (that flag only gates auto-enabling `complete` mode on slot conflicts at `:9444-9450`, and the slot-op trigger at `:2131`), so a satisfiable installed-consumer pin enforces in-pass even with backtracking off. Portuale's scan runs post-pass, so its `RevDep` working copy feeds one more pass here instead of settling -- a feed loop, not a backtrack retry (`restarts` stays 0, Portage `backtrack: 0/0`). Bounded: `reverse_dep_masked` latches every enforced `(cp, atom)`, so a pass that adds nothing new falls through to `Settle`. `--nodeps` is excluded: Portage pops `recurse` there (`create_depgraph_params.py:181-183`), so its complete graph never runs.
- Backlog #244: the USE changes `replay_walk` found needed on earlier passes (see the `_feedback_config` note in the loop).
- Portage `_backtrack_depgraph`: a retry whose walk fails (a masked top-level select, backlog #198's single-version peel) is a failed iteration, not a result -- the search continues and an exhausted search falls back to the best run. Only the root pass's own failure propagates (nothing to fall back to). A feed pass has no node to adopt into, so it is just dropped.
- Failed iterations without feedback count too (`elif backtracker: backtracked += 1`) and the cap is checked first (`backtracked >= max_retries`) (#297).
- The per-pass config view: the accumulator's autounmask-use changes layered on as the top USE tier (see `Config::autounmask_use`). Cloned (not borrowed) out of the node params so the decision/assembly calls below can borrow alongside it; the clone only allocates on autounmask-growth passes.
- The clean pass after an autounmask breakage is Portage's last pass (`allow_backtracking=False`) -- reported as it stands, cut to what the fail-fast walk reached.
- Portage's own walk over this pass, with the USE changes it needs (`_needed_use_config_changes`). A flip that contradicts one already needed fails the pass right there (`depgraph.py:7714`) -- no slot-conflict or config feedback is ever computed for it (`_resolve` returns before `_process_slot_conflicts`), and the failure is an autounmask breakage (`autounmask_breakage_detected`, `:11779`): one clean pass follows (`:12262-12280`).
- With `--autounmask-backtrack` off Portage stops after the first pass that carries an autounmask change (`need_config_change`), so only that pass is replayed; later passes portuale runs for other feedback have no Portage counterpart to mirror.
- Portage `_feedback_config` (`--autounmask-backtrack=y`): the changes this walk needed carry into every later try, including the ones portuale's own pass never recorded (its walk skips the flip when the requester first lands on another instance of the slot).
- Portage `need_config_change` (`depgraph.py:11708`): with `--autounmask-backtrack` off, a pass whose graph carries an autounmask change ends the loop before any slot-conflict backtracking (`_autounmask_backtrack_disabled`) -- the pass is the report, conflict block, change block and "terminated early" notice together.
- The settle arm: backlog #286 -- a retry pass that dropped a set member and still reports a slot conflict is a failed iteration, like the abort the drop replaced -- the search goes on to masks that settle cleanly (`btnr`: masking the world-selected `btrb` ends in the very conflict the bound mask was meant to avoid). A drop on an otherwise conflict-free pass settles (#276).
- The dead-end arm: Portage's abandoned `_create_graph` attempt: the node is consumed, but it keeps the pass's merged accumulators so a best-run re-pass reports the same USE changes and dropped pins the abandoned pass saw. The search itself continues elsewhere; the report comes from the best run below. Same cap as the failed-iteration arm (#297).
- The no-search arm: report the root pass with its merged working copy, exactly like the old single pass -- except the #209 feed above, which enforces satisfiable reverse-dep pins in-pass like Portage's ungated `_complete_graph`.
- Portage `_backtrack_depgraph` breaks when `backtracked >= max_retries` before feeding back; `restarts` is the number of restarts already done (passes-1); breaking falls through to the best-run re-pass after the loop.
- Exhausted without settling: the best run (deepest terminal node) is reported, never a masked-by-backtracking graph unless nothing better exists (Portage `get_best_run`).
- Backlog #563: the best-run re-pass re-derives the pass-local settle accumulators (dropped/enforced pins) through `collect_feedback` before assembling, and only assembles with them on `Settle` -- any other decision re-runs untouched, exactly as before. The terminal node's own accumulators predate the search (mask feedback children are non-terminal, so `get_best_run` comes back to the root with empty pins), and the re-pass never ran `collect_feedback`, so without this the fallback silently drops the residual/withhold reports: a pinned-newver `=dev-libs/p563pull-2` fell back to a clean upgrade that breaks the installed pinner with zero notice, where Portage aborts rc 1 with the slot conflict. Portage recomputes the report from the best run's own walk every time, so re-deriving is the faithful shape; the re-pass walk is deterministic, so a settle here reports what the best params settle on their own pass.
- Portage re-runs the best params with `allow_backtracking=False` once any restart happened (`backtracked`): every `--backtrack=0` gate applies to that last pass (#295).
- Backlog #244: Portage's post-loop `autounmask_breakage_detected()` (`depgraph.py:12262`): with the changes the search accumulated, a dependency of the best run wants a flag the other way from a needed change -- one clean pass instead.
- Backlog #563 fix round 1 (residual loss): when the re-pass derivation
  returns non-`Settle`, the fallback re-runs untouched AND merges a direct
  `reverse_dependency_constraints` pin scan into the report accumulators
  (dropped + enforced only -- never `slot_constraints` or new masks, since
  selection is done). Without this, a fired-but-unstuck mask (keeper: mask
  strands the explicit arg, retry errors, `restarts==0` exhaustion) fell
  back to pin-less root params and assembled silent rc 0; now the residual
  aborts loudly. The Task-3 `std::mem::take(grown)` orphaning suspect was
  disproven by instrumentation (the masked child IS accepted and explored;
  its retry errors) -- the loss was purely the pin-less fallback assembly.
- Backlog numbers removed from the comment (original text): Installed holders that can follow a withheld upgrade join it (#698): one more walk with them as roots, kept only when it withholds less.
- Backlog numbers removed from the comment (original text): A holder is a root of the second walk only; name the upgrade it follows as its parent so the plan says why it is there (#713).
- Backlog numbers removed from the comment (original text): #703: name the holders that cannot follow, unless the skipped-update block already names them.

## gate threading (#571)
- The naked re-run's `ReverseDependencyConstraintsArgs` and the `BacktrackMissedUpdatesArgs` sites use the owning ctx's gate.

## fn slot_conflict_handler_stops (#597)
- Portage's `need_config_change` handler arm (`_emerge/depgraph.py:11849-11865`) with the loop break at `:12401-12418`. The handler is built once per pass, on that pass's slot conflicts, so the check runs once per pass and a stop is only ever caused by the pass that found the change.
- Portage skips the arm when blocker conflicts are accepted: `--backtrack=0` together with any of `--buildpkgonly`, `--nodeps`, `--fetchonly` or `--fetch-all-uri` (`_accept_blocker_conflicts`, `:9302-9315`). Backlog #599 threaded the two fetch flags into `ResolveCtx`; `accept_blocker_conflicts` is the predicate and is inert whenever backtracking is on (its first conjunct), so no existing row moved.
- (Until 2026-12-28.) Stop on the root pass: that pass is the report (`settled_with_backtracking` set, so the generic advice's `--backtrack=30` sentence stays out when it prints). Stop on a later pass: the loop breaks and the best-run pass with backtracking off follows, which drops the suggestion (quirk Q20: `need_display_problems()` is false for the stopped pass because the arm only returns True in the call that builds the handler). The final pass's own handler runs at assembly time on its own conflicts.
- Only conflicts the walk recorded are visible here. The residual installed-instance conflicts are added at assembly (`build_residual_slot_conflicts`), so a keeper like the cgp USE break (settles on the root pass) is explained by the assembly-time search, not by this stop.

## exit count (R6 #600: the printed count is Portage's `backtracked`)
- `restarts` is bumped by every loop pass that does not end the loop: a feedback always (D:12414-12416, even with all children rejected; the grow-config arm only when Portage would restart for the flip), a failed walk or dead end only while unexplored nodes remain (D:12417-12418). The cap is checked first everywhere (D:12411). The old `passes - 1` undercounted the first restart and every dead end with nodes left, and overcounted grow flips Portage never takes.
- The same rule is why the ordinary unsolvable slot-conflict cells print one less than Portage (host 3.0.83: 6 against 5 on `slotconflictunsolvable`, `slotconfgroup`, `scuseparent`, 4 against 3 on `slotusegroup`) and the missing-dependency abort cells print 0 where Portage prints 1 (`ormissbad`): fixed here, moving the harvested rows listed in `LLM/evidence/2026-10-26-575-residues/r6/drift-after.tsv` (+1 each, count line only).
- #613 (closed 2026-11-07): the search now takes Portage's two-choice slot-conflict restart for a consumer pin whose installed instance is a conflict package too (`fresh_pin_conflicts` in `feedback/reverse_dep_pins.rs`), so world-B `abk0d` counts `2/2` like Portage. The budget check moved after `grow_restart_counts`: an uncounted grow is the same Portage pass (Portage folds the flip in-pass with `need_restart=False`), so a spent budget no longer breaks before it; without that, the `{A-3}`-masked third pass stopped on its `y` grow and the best run (`A-3`, `x`) was reported at `--backtrack=2`.

## the MissingDep autounmask-backtrack stop (#594)
- The `--autounmask-backtrack=n` break also covers a `MissingDep` decision when the pass recorded an autounmask change: `need_config_change` is checked before `need_restart` (`depgraph.py:11838-11885`, `:12407-12418`), so the pass is the report even though a missing dependency was filed. Unlike the slot-conflict arm, no `failure.is_none()` is required: the replay stops at the first failure, so everything it recorded came before the stop.
- "Before the stop" is what the None-first replay order is for: with target-less edges first, a fixable USE miss later in the key never precedes the missing dep (the keeper that already matched keeps matching), while a change the walk genuinely reached first (another parent, LIFO) still breaks. Keepers that record no change (`needed == needed_init`) never break. The clean-pass contradiction arm above still runs first.

## fn drop_trigger_behind_first_failure (#609)
- Portage files the "missing dependency" backtrack (D:3517) only for the dependency its walk stops at. portuale's pass arms `missing_dep_trigger` wherever it meets a package-less atom, so the trigger is checked against the replayed walk (`replay_walk`, folding USE changes as `walk_flips` says): when the replay's first failure is a different merge-bound edge, the trigger is dropped and nothing restarts. `r594qtop --autounmask=n` and `r594htop` went 1/20 -> 0/20 like Portage (the `r594qa` USE stop and the `r594ha` masked stop come first in LIFO order). No failure in the replay, a failure at an installed parent, or a failure on a `||` edge keeps the trigger (the replay is conservative). Generalises `trigger_preempted_by_use_miss` (same parent only) across parents.

## fn walk_flips (#609)
- The USE changes Portage's `_create_graph` folds on a pass: only when the pass suggests USE changes (`autounmask_suggest_use`, not the breakage clean pass); otherwise every USE miss is a stop.

## fn backtracking_resolve / backtrack_search (backlog #602)
- Split so the wrapper can read `ResolveCtx::slot_conflict_seen` after the search on every return path and copy it into `GraphResult::slot_conflict_backtracking`. The body is unchanged.

## fn resolve_and_co_upgrade (#826)
- The old body of `backtracking_resolve` moved here unchanged (one walk, the co-upgrade walk, the route-less holder notes). `backtracking_resolve` now calls it once, then once more with the consumer reached when `pin_hold_request` finds an out-of-walk consumer that cannot follow a provider move (see `co_upgrade.md`). The first `ResolveCtx` and the `_vdb_frozen` guard serve both runs' setup; the held run builds its own context from the held request. `resolve_phases.rs` calls the resolver several times per `emerge` (phase 1 has no seeds, so no hold; the seeded rerun and the complete pass hold); the hold is a plan-time decision inside whichever call has seeds.

## fn backtracking_resolve (#844)
- Owner decision 2026-11-29: after the walk, `older_owner_request` / `older_owner_plan_ok` try the blocker owner's older version when a kept installed consumer forbids the removal the blocker needs (`resolve_once` is the former body). Recursion ends because each request only adds masks that are new.

## fn settle_removal_orphans (#844)
- Last step of `resolve_once`, for the plain and the held result. Seeds are the complete-graph and blocker-retry seeds (the world); with none nobody is protected, as in `co_upgrade_request`. Removable orphans become `Uninstall` rows; a kept one makes the result carry `blocked_orphans` (the unresolved-block case) or fails with the refusal text. See `feedback/removal_orphans.md`.

## fn backtrack_search_inner (#1216)
- After `collect_feedback`, a `PassResult::rebuild_if_refusal` turns into `Error::Detail`; this is the `--backtrack=0` refusal of a needed `--rebuild-if-*` rebuild, printed by the CLI as rc 1 with the package and option.

## fn backtracking_resolve (#851)
- After the older-owner retry: when the plan unmerges removable orphans because of a blocker owner (`removal_owners`), `alternative_owner_request` masks that owner version and the walk runs again; `alternative_owner_plan_ok` takes the new plan only when it unmerges nothing and the owner is not merged at all (an older version of the same owner is not an alternative: a plain dependency keeps its newest version and the consumers go, root `dpr848`). Owner decision 2026-11-29, charter property 3: an `||` arm that forces no unmerge beats one that does, even a later one (root `or848r`). Same step in `resolve_pubgrub_unstale`.

## progress counters (#977 S2)
- `nodes` and `deps` are bumped at the S0-measured sites behind `ctx.progress`: one per graph-entry push (`pass/graph_entry.rs`, `pass/unresolved_dep.rs`) and one per successful walk-queue pop (`pass/pop_queue_item.rs`). Both are cumulative over the run; no pass resets them.
- `restarts`/`max_restarts` mirror the *search*, never an increment count. Every `restarts += 1` arm stores the variable, and so does `assemble_result` when it builds the result. A fresh search stores the budget and `0` first, so a later walk of the same run replaces the previous walk's count instead of adding to it (the plan allows this; matching the printed line wins over session monotonicity).
- `backtracking_resolve` is a thin wrapper over `backtracking_resolve_inner` that stores the returned result's `backtrack_restarts`/`backtrack_max`. The recursion (older/alternative owner) stores at each level, so the outermost call -- whose result is printed -- is the last writer.
- The S0 scratch counter reported 10 for a printed `5/20`: that is two walks, not two arms per restart. A deep `-puDN @world` also starts `run_resolve_phases`'s speculative duplicate of phase 1; each walk stopped at 5 (`PORTUALE_TRACE_RESTARTS` shows `restart 1..5` twice). The speculative walk gets `progress: None`, so it cannot double `nodes`/`deps` or reset the shared `restarts` mid-run.
- `resolve_once` sets `Phase::Index` while `ResolveCtx::new` loads the installed/repo/category data and `Phase::Resolve` after it; `run_pass` sets `Resolve` again so an assembly's `Order` never sticks into the next pass.

## fn restart_cause / RestartCauseCounter
- 3.0.84 prompt 1010 (bug 598503): count what each backtracking restart ran
  into (slot conflict of the first conflict's first choice, or an unsatisfied
  dependency with its parent CPV) and attach the counts to a failed result.
  Portage `depgraph.py::_backtrack_restart_causes`; suppressed when a config
  change alone would solve the failure.

## fn backtrack_search_inner (#1236, kept instance never walked)
- The direct slot-conflict solve can replace a merge row with a second instance that the walk recorded but never expanded, so nothing checked its dependencies: `x-1` needing `<z-2` was planned beside `z-2` with rc 0. With a search the mask on the loser makes the next pass walk `x-1`; at `--backtrack=0` there was no next pass. Portage walks both instances before it solves. `keeper_needs_walk` (only for a keeper whose plain dependency the plan contradicts; `||` groups are not looked at) asks for one feed pass with the loser masked. It is not a retry. The missed-update row for the loser is not printed, as with the search.

## final re-pass report scan
- The best-run re-pass calls `scan_reverse_dependencies` like every other pass. It had its own copy of the call, without `complete: ctx.complete || portage_complete` and without the build-time-only filter: under `-uD` an installed parent's broken `[-x]` was then not reported at all and the run ended rc 0 (backlog #1416).
- Enforced pins are also filed as `dropped_pins`: no pass follows that could hold them, so what the plan breaks becomes a residual slot conflict. `residual_conflict_for_pin` skips the ones that still hold.

## fn run_walked_pass
2026-12-28 (opencode review 004, finding 1). A keeper of the direct slot-conflict solve that the walk recorded but never expanded is masked in and the pass is repeated, in the search loop and in the re-pass of the best run alike, until `keeper_needs_walk` is empty. Before, only the loop did it, and `--backtrack=0` used its own feed; an unsolvable keeper then came back with rc 0 and a plan whose dependencies did not hold.

## slot_conflict_handler_stops
2026-12-28, #1192: a stop on a later try is the report too. Before, as in Portage (Q20), the loop broke and a final pass from the best run followed, without the USE change just found.

## fn resolve_with_held_pins (#1457)
Tries `follow = true`, then `follow = false`. A plan that already failed is returned as it is: it merges nothing, so it breaks nobody. With `follow` the plan is taken only when it costs no other update (`hold_is_clean`); without it any sound plan is taken, because consistency (property 1) comes before newness (property 3).

## fn next_try, replay_stops_search
2026-12-28 (review of the split): a failed walk and a dead end did the same three steps (keep the parameters, stop at the cap, count only while a node is left); both call `next_try`. The two arms that end the search with `--autounmask-backtrack` off are one question, `replay_stops_search`. `PassDecision::into_params` replaces three matches.
