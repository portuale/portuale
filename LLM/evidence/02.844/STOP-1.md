# 02.844 STOP-1: NEEDS_CONTEXT (more than 10 contract pins move)

Rule used: owner rule of 2026-11-28/29 (end state consistent; an installed consumer C of a blocker-removed
package P is either refused, or removed in the same run when a `--depclean` would remove it anyway).

## What S0 found (captures in `before/`, roots from `mkroots.sh`)

| root | shape | before (default and pubgrub, `-u` and `-uD`) |
|---|---|---|
| `blk` | `p838blk-2` blocks `!<p569prov-5.44`; `p573virt-1`, `p569virt-1` outside the world closure | rc 0, `[uninstall] p569prov-5.42`, 4 unmet runtime deps (wrong) |
| `b44` | same with the single-version `p844blk-1` (new fixture) | same, wrong |
| `blkw` | `p573virt` in the world (kept by depclean) | already rc 1, `[blocks B]` (the blocker closure vetoes the uninstall), clean |
| `b44w` | same, single-version blocker owner | already rc 1, clean |
| `blkb`, `b44b` | consumer kept by a depclean only through a build-time edge (`p844bd-1` DEPEND) | already rc 1, clean |

So the "kept by depclean" half is already refused by the existing blocker closure on both solvers (the choice of the
older `p838blk-1` is not made: the plan is refused, `[blocks B]`, which the rule allows). The only wrong plans are the
ones whose consumers a depclean removes anyway, and the owner rule's answer for them is to unmerge them in the same
run. That is a new plan row, and every fixture where a blocker unmerges a package that installed fixtures still need
(`blockerpkg` -> `samepkg`, five consumers) is the same shape.

## The prototype (saved in `prototype-patch/`)

`removal_orphans` (new file) finds the installed packages outside the walk whose recorded runtime atoms no remaining
instance meets after the plan's `Uninstall` rows, follows the chain, and asks the repo's own depclean closure
(`portage_repo::depclean_cleanlist`, as `emerge --depclean` calls it; roots = world atoms, `@system`, `@profile`) whether
each is kept. Kept: the plan is refused with `hold_message`. Removable: an `Uninstall` row is inserted before the row
of what it needs. Default solver only (the pubgrub half is not written, see below).

Result on `blk` and `b44` (default solver, `prototype-default/`): rc 0, health 0 new failures, plan has
`[uninstall] p569virt-1`, `[uninstall] p573virt-1`, `[uninstall] p569prov-5.42`. Rust workspace tests: all pass
(the 5 unit pins of the earlier prototype do not move, because nothing is refused). `cargo test` is green.

## Pins that move (whole contract suite, default solver only: `prototype-patch/suite-default-solver.log`)

10 failing tests, all because `[uninstall]` rows for the fixture consumers of `samepkg` / `blocked` appear (and the
`Total:` line counts them):

1. `test_emerge_pretend_contract.py::test_blocker_lines_print_after_every_package_line_not_inline`
2. `test_emerge_pretend_contract.py::test_blocker_line_is_coloured_under_color_y`
3. `test_emerge_pretend_contract.py::test_oracle_b4_uninstall_row_counters_and_quiet_shape` (6 uninstalls, was 1)
4. `test_emerge_pretend_contract.py::test_oracle_b4_satisfied_blocker_prints_after_the_uninstall_row`
5. `test_emerge_pretend_contract.py::test_strong_blocker_matches_an_installed_package`
6. `test_emerge_pretend_contract.py::test_oracle_b2c_uninstall_resolved_block_sees_the_complete_mode_sets` (`bconsumer` row)
7. `test_emerge_pretend_contract.py::test_pv_totals_summary_line`
8. `test_emerge_pretend_contract.py::test_oracle_87_rdepend_disjunctive_wait_is_default_bed_covered` (`--tree`)
9. `test_output_invariants.py::test_output_is_identical_under_shuffled_directory_order`
10. `test_portuale.py::test_solver_backends_report_matched_blockers`

Plus corpus drift (not blessable by me): the CASES `blocker:` rows of `test_pretend_case_exit_code` (10 ids:
`--color=y -pc`, `--json: blocker match`, `blocker: --color=y -v`, `--color=y colours`, `--json blocker pa...`,
`--tree hangs`, `--tree still ends`, `-v widens`, `line prints after`, `strong (!!)`), 4 harvested pins
(`test_blocker_line_is_coloured_under_color_y`, `test_blocker_lines_print_after_every_package_line_not_inline`,
`test_strong_blocker_matches_an_installed_package`, `test_oracle_slotop_missed_update`) and 18 expanded corpus rows
(`blockerpkg` and `blockerorderpkg` under 9 option sets each). Several of these pin what Portage itself prints
(`oracle_b4_*`: Portage unmerges only `samepkg`).

Pubgrub has the same shape (`test_solver_backends_report_matched_blockers` and the blocker CASES run both solvers), so
the moved set is at least this one once the pubgrub half is written.

## Decision needed from the owner

A. Accept the extra unmerge rows: re-pin the 10 tests, bless the corpus drift (pmtest commit), then write the pubgrub
   half (same `removal_orphans`, hooked after `file_bridge_blocker_conflicts`, kept -> `Err`, removable -> rows). Or
B. Narrow further than the depclean test: the fixtures' consumers are removable too, so no depclean-based narrowing
   separates them from `blk`; a separator would have to be something else (for example "only when the consumer was
   installed by the same world package"), which the owner rule does not say. Or
C. Leave plans whose consumers a depclean would remove as today (unmet until the user runs `--depclean`), which breaks
   the rule for `blk`/`b44`.

Nothing of #844 is applied to `crates/`: the working tree is the HEAD code (patch in `prototype-patch/`, apply with
`git apply prototype-patch/tracked.diff` and copy `removal_orphans.rs.txt` to
`crates/portage-repo/src/resolve/feedback/removal_orphans.rs`).
Fixtures `p844blk` (single version, blocker) and `p844bd` (world package whose installed record needs `p573virt` at
build time) are in `../pmtest/fixtures/repo/dev-libs/` with real md5-cache entries.
