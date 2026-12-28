# crates/portage-repo/src/solver_bridge/validation.rs
Post-solve abort validation (REQUIRED_USE, USE flips, miss disclosure) and filing into GraphResult.

## fn parent_flip_rescue
Backlog #429(b). The default walk's record-and-fail arm (`resolve/pass/parent_use_flip.rs`, `--autounmask-backtrack` off) over the solved plan: `suggested_parent_use_candidate` finds the parent flip, kept only when the re-evaluated dependency holds for the planned child. The change is recorded, the parent entry gets the flipped USE columns (`flipped_parent_display`, shared with the walk), the dependency becomes an unresolved node with `parent_use_suggestion` (not a miss report) and `autounmask_no_clean_tail` is set. Portage: depgraph.py, `_apply_parent_use_changes`. The `--autounmask-backtrack=y` re-solve arm is #438.

## struct BridgeAbortValidation
- Backlog numbers removed from the comment (original text): S9 (#363/#364/#365): what the read-only post-solve validator fills in: the abort channels `graph_result_from_order` leaves empty when the engine solved a plan Portage would have refused.

## fn bridge_validate_aborts
- Backlog numbers removed from the comment (original text): S9 (#363/#364/#365): replay the default path's three abort predicates over a solved pubgrub plan -- REQUIRED_USE (`entry_use_display`), miss disclosure (`record_miss_disclosure`) and the USE-change gate (`entry_use_flags`) -- reusing their helpers. Read-only: `order` and `parents` are untouched, and `None` (no notices) leaves the result exactly as `graph_result_from_order` built it. `Err` is a REQUIRED_USE refusal, the same `Error::Detail` text the walk returns.
- Backlog #1244, #1245: the edge pass skips an optional build-time edge (`dep.priority.optional && dep.priority.buildtime`, set for binaries in `bridge_entry_deps`), so an absent/masked build dep does not become a miss report.

## fn bridge_apply_validation
- Backlog numbers removed from the comment (original text): S9 (#363/#364/#365): file a [`BridgeAbortValidation`] into a `graph_result_from_order` result: NVC entries join the graph, report and change chains walk out of the final entries, and the outcome re-derives through `abort_outcome` exactly like the settled walk.
