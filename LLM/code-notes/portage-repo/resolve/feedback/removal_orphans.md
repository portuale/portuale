# crates/portage-repo/src/resolve/feedback/removal_orphans.rs
Installed packages that a plan's blocker removals leave unmet (backlog #844).

## module
- Owner rule 2026-11-29 (A), charter property 1: the end state of a plan is consistent. When a blocker unmerges package P and an installed consumer C still needs P, the plan asks the repo's own depclean closure (`depclean_cleanlist`, the call `emerge --depclean` makes; roots are the world atoms, `@system`, `@profile`) whether C is kept. Removable: the plan unmerges C too, before the row of what it needs (`insert_orphan_removals`). Kept: the plan is refused (`orphans_refusal`), after trying the blocker owner's older versions (`older_owner_request`).
- Replaces the earlier prototype described in `co_upgrade.md` (`fn pin_hold_request (#838)`), which only refused. Evidence: `LLM/evidence/02.844/` (`STOP-1.md`, `before/`, `prototype-patch/`). Portage unmerges P only and leaves C unmet (captures `oracle_b4_*`); portuale differs on purpose.
- Both solvers call the same code: the default solver in `driver.rs` (`settle_removal_orphans`), pubgrub in `solver_bridge.rs` (`settle_removal_orphans` after the solve rounds, so a round that fails later cannot skip it).

## fn removal_orphans
- Entry point over a plan: the removals are its `Uninstall` rows. Delegates to `orphans_of_removals`.

## fn orphans_of_removals
- Follows the chain: a removed consumer may orphan its own consumers, so removable orphans join the removal list. A package the plan merges is judged by the walk; one it only keeps (an `AlreadyInstalled` row) is judged by what is left of its providers (a first version used "any non-Uninstall row" and missed the world consumer of root `blkw`).
- The installed list is sorted by cpv: the vdb is read in directory order and the plan must not depend on it (`test_output_is_identical_under_shuffled_directory_order` was red without it).
- A `:slot/sub=` binding counts without its sub-slot (`met`): a rebuild mends a stale binding, a missing package nothing mends.
- Roots: `blk`, `b44` (removable), `blkw`, `b44w` (kept, world), `blkb`, `b44b` (kept through a build-time edge of `p844bd-1`); `LLM/evidence/02.844/mkroots.sh`.

## fn depclean_kept
- When a dependency string cannot be read the closure is unknown: every installed package counts as kept (refuse rather than remove).

## fn blocked_orphan_hints
- The unresolved-block case: the blocker closure already vetoed the uninstall (the plan prints `[blocks B]`, rc 1), so there is no `Uninstall` row. The unsolvable conflicts' installed targets are treated as the removals, and each kept orphan becomes one message naming the consumer and `emerge --unmerge <cat/pkg>`. Stored in `GraphResult::blocked_orphan_hints`, printed by `failure_gates` after the Portage-style Error block (stderr only; stdout is unchanged).

## fn orphans_refusal
- First kept orphan as an `Error::Detail` / pubgrub `Err` text: names the blocker owner, the provider, the consumer and the one action.

## fn insert_orphan_removals
- Rows are inserted just before the row that removes what the consumer needs, in discovery order, so a chain unmerges consumer-first. `uninstall_entry` builds the row with the owners' `required_by`.

## fn older_owner_request
- Owner decision 2026-11-29: before refusing, try the blocker owner's next older version. The request is cloned with `=cat/pkg-ver` of each unsolvable owner added to `config.package_mask`; the visibility digest `is_visible_base` is frozen at config resolve time, so it is recomputed (without it the mask is silently ignored by the memoised `is_visible`). Masks already present are not added again, which ends the recursion (a missing guard overflowed the stack on `blkw`).
- Only when `blocked_orphan_hints` is non-empty, so no other blocker plan changes.

## fn older_owner_plan_ok
- The plan with the owners masked replaces the refused one only when it has no kept orphan, no unresolved blocker, and still merges every package the refused plan merged (a dropped world package is not an answer).
