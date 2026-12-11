# Merge-gate evidence: slice/1035-stale-dep-heal

The slice changed `crates/portuale/src/emerge_build/scheduler.rs`
(`build_one_source_entry` now retries once after rebuilding stale pinned
dependencies) and added `emerge_build/stale_heal.rs`. Those are merge-path
files, so the merge-path safety gate applies. No unmerge or VDB write logic
changed. Run from `../pmtest` with `differential-test-bed/atomlists/l1-merge-gate.txt`
(sys-libs/glibc and app-shells/bash), once per portuale VDB backend
(`L1_PORTUALE_VDB`), first run and then `L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1`
re-merge over the running pair.

- sqlite (default), first run `l1-20261211T163127Z`: rc 0, merged_count 2, hard 0,
  unexplained 0, health 0 failures introduced.
- sqlite, re-merge `l1-20261211T170519Z`: rc 0, merged_count 2, hard 0, health 0.
- redb, first run `l1-20261211T171107Z`: rc 0, merged_count 2, hard 0, health 0.
- redb, re-merge `l1-20261211T174436Z`: rc 0, merged_count 2, hard 0, health 0.

Neither merge reaches the heal (nothing fails to build), so the bed shows that
the wrapper did not disturb a normal merge. The heal itself is pinned by
`a_failed_build_rebuilds_its_stale_pinned_dependency_and_retries`.
