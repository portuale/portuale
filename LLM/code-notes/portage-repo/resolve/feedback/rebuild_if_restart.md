# crates/portage-repo/src/resolve/feedback/rebuild_if_restart.rs
The `--rebuild-if-*` restart: a built parent's build-time dep merged this run.

## fn rebuild_if_fresh_parents
- The pubgrub bridge delegates `--rebuild-if-*` requests to the walk (`solver_bridge/provider.rs::PubGrubResolver::resolve`), since the engine cannot restart with a seeded parent; both solvers then share this scan.
- Combines the two scans of one pass: `rebuild_if_restart_parents` over the walked entries and `rebuild_if_closure_parents` over `ctx.live_slot_op_reachable` (the complete pass's required-set closure, empty outside complete mode). #1212: the closure scan names a world dependent for an atom request; `already` carries both passes' seed sets.

## fn step_rebuild_if_restart
- Backlog #394: Portage `_rebuild_config.trigger_rebuilds` (`depgraph.py:531-576`) plus the `_need_restart` outer loop (`:5692-5698`, `:12235`). A pass that merged a build-time dep of a reached built parent (installed or binary, #1214) restarts with that parent seeded (`rebuild_if_replace_installed`) instead of settling, so the parent's own deps re-resolve -- the #24 S3 precedent (route the rebuild through the `Backtracker`, never synthesise an entry post-walk, which would skip the parent's own deps).
- Fires only on an otherwise-clean pass (no NVC, no slot conflicts -- every earlier arm returns first, exactly as Portage returns before `trigger_rebuilds`), only when a `--rebuild-if-*` flag is on, and never under `--nodeps` (Portage records no edges there). The seed set only grows and seeded parents never re-fire (`already`), so the loop terminates inside the backtrack budget; the restart consumes one try (`passes - 1`).
- Placed last in `collect_feedback`, after `step_slot_operator_probe`.

## fn step_rebuild_if_restart (#1216 `--backtrack=0`)
- With `--backtrack=0` no restart is allowed, so the fresh parent set is not seeded; instead the step stores a refusal message in `PassResult::rebuild_if_refusal` naming the parents and `--backtrack=0`, and the driver returns it as `Error::Detail` (rc 1, message says to drop `--backtrack=0` or add `--rebuild-exclude`). Before #1216 the step skipped the restart silently and settled, dropping the rebuild and exiting 0; Portage 3.0.84 fails (rc 1) on the `g4_rebuild` run-7 shape. The refusal keeps the package and option in the text per charter property 5. Unit pin `rebuild_if_deep_restart_is_refused_at_backtrack_zero`; contract test `test_1216_rebuild_if_needs_backtracking.py`.
