# Merge-gate evidence: `--keep-going -jN` builds what the installed copy serves (#1489)

The change touches `crates/portuale/src/emerge_build/scheduler.rs` (when a
package may start building), which is on the merge path, so the gate applies.
No merge, unmerge or VDB write logic changed. Run from `../pmtest` with
`differential-test-bed/atomlists/l1-merge-gate.txt` (sys-libs/glibc and
app-shells/bash): first run, then `L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1`.

- files: `l1-20261229T195257Z`, re-merge `l1-20261229T204055Z`.

Both: rc 0, merged_count 2 on both sides, 0 hard findings, 0 unexplained,
0 failures in the installed state.

The `sqlite` and `redb` runs were not done: the owner accepted the first pair
as enough for this change (2026-12-29).

The merge beds do not fail a build, so they show only that a normal merge is
undisturbed. The new rule is pinned by the unit test
`run_build_scheduler_keep_going_builds_dependents_the_installed_copy_serves`.

L0 resolver bed: `l0-20261229T194113Z`, rc 0, 0 unexplained, 0 invariant
violations.

Full gate (`LLM/tools/gate.sh`): all steps rc 0; 5769 Rust tests passed;
contract suite 6863 passed, 3 skipped, 2 xfailed, 1 xpassed.
