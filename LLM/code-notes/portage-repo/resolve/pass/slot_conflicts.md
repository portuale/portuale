# crates/portage-repo/src/resolve/pass/slot_conflicts.rs
Solves the pass's slot conflicts directly where one instance can go, and drops the loser.

## fn solve_pass_slot_conflicts
- A removal with no keeper is the degenerate all-unforced shape (no notice was recorded for it either); the row is deleted outright.
- The kept instance takes over the removed instance's merge row (Portage merges it; portuale holds one row per cp). Repointing keeps `required_by`, merge order and USE wiring stable. Per-flag `(flag, enabled)` pairs (the entry shape), not the `(VAR, body)` display pairs: vdb record for an installed keeper, tree candidate + effective USE for a merge keeper.
- Backlog #1235: repointing a merge keeper rebuilds the entry's `deps` and `dep_input` from the keeper's own metadata and effective USE. The row originally carried the removed instance's edges, so a child demanded only by the loser stayed attached to the winner and kept constraining the plan.
- An installed keeper becomes `AlreadyInstalled` like Portage's kept installed node.
- History (#142 S2 F3): the F2 owner-version gate files exactly the keeper's blockers and drops the losers'.

## gate threading (#571)
- `DirectSolveInput`, both `slot_conflict_flag_sets` sites and the pool use `ctx.gate()`.

## fn solve_pass_slot_conflicts (backlog #602 signal)
- Before the direct solve, a non-empty conflict list with `backtrack_max > 0` sets `ResolveCtx::slot_conflict_seen`. It is set here, not from the driver's `pass.slot_conflicts`, because a conflict this function solves directly never reaches the driver, and Portage enters complete mode for it all the same (`_resolve_conflicts` looks at the package tracker before `_process_slot_conflicts`). `backtracking_resolve` copies the flag into `GraphResult::slot_conflict_backtracking`.

## fn keeper_lacks_something / is_met / left_installed_matches
Replace `keeper_contradicts_plan` and `plan_rejects` (2026-12-28): the question is whether a dependency of the kept instance is met by the plan or by an installed package the plan leaves alone; a yes means no second walk is needed.

## fn left_installed_matches
The installed instance must satisfy the `[flag]` dependency too (`installed_entry_satisfies_use`): with it ignored, a kept version whose `d[foo]` the installed `d` lacks was planned without `d`.

## fn repoint_entry (#1459)
- The row took the keeper's version and `use_flags_display` but kept the rendered USE columns of the removed instance, so `-pv` showed `USE="-foo"` for a `c-1` built with `foo`. `refresh_entry_use_display` renders them again.

## fn keeper_rebuilds
The keeper of a solved conflict is never walked, so it lost every requested
rebuild: `--newuse`/`--changed-use` (#1506), then `--rebuilt-binaries`,
`--changed-deps`, `--changed-slot` and `--newrepo` (#1507). Instead of
repainting the row, `keeper_lacks_something` now asks for a walk: the driver
masks the removed version and the normal selection builds the row, with its
reason and its binary source.
