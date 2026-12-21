# Merge-gate evidence: fix-1068-1069-replaced-holders

Backlog #1070 bug A changed `crates/portuale/src/emerge_getbinpkg.rs`: a
binhost entry no longer takes the `$PKGDIR` file that shares its version and
`BUILD_ID` (`local_binpkg_of`), and the remote record is looked up by
`BUILD_ID` and `BUILD_TIME` (`remote_binpkg_target`,
`binary_entry_needs_pretend`). That is a merge-path file, so the gate applies.
No unmerge or VDB write logic changed. Run from `../pmtest` with
`differential-test-bed/atomlists/l1-merge-gate.txt` (sys-libs/glibc and
app-shells/bash), with `L1_SKIP_BUILD=1` (the pair was already in the bed's
pkgcache), once per portuale VDB backend (`L1_PORTUALE_VDB`), first run and
then `L1_CONSUME_REINSTALL=1` re-merge over the running pair.

- sqlite (default), first run `l1-20261220T102422Z`: rc 0, merged_count 2,
  hard 0, unexplained 0, health 0 failures introduced.
- sqlite, re-merge `l1-20261220T102736Z`: rc 0, merged_count 2, hard 0,
  unexplained 0, health 0.
- redb, first run `l1-20261220T102929Z`: rc 0, merged_count 2, hard 0,
  unexplained 0, health 0.
- redb, re-merge `l1-20261220T103124Z`: rc 0, merged_count 2, hard 0,
  unexplained 0, health 0.

The bed merges local `$PKGDIR` binaries, so it exercises the unchanged local
arm of `local_binpkg_of`. The binhost arm is pinned by
`a_remote_entry_does_not_take_the_local_file_with_its_build_id`.

## Backlog #1073 (2026-12-20)

#1073 changed `emerge_build/` (`uninstall.rs` new, `source_merge.rs`
`run_merge_loop` and the serial closure, `scheduler.rs` uninstall post-pass)
and `emerge_getbinpkg.rs` (`run_merge_plan` closure): a plan's `[uninstall]`
rows now unmerge their package through `ebuild_merge::unmerge_one_installed`.
The unmerge itself and the VDB write order did not change. Same cells as
above (`L1_SKIP_BUILD=1`, binary `d543bdd0-dirty`, release profile), run
through `/var/tmp/t1073-gate.sh`:

- sqlite, first run `l1-20261220T140113Z`: rc 0, merged_count 2, hard 0,
  unexplained 0, health 0 failures introduced.
- sqlite, re-merge `l1-20261220T140313Z`: rc 0, merged_count 2, hard 0,
  unexplained 0, health 0.
- redb, first run `l1-20261220T140516Z`: rc 0, merged_count 2, hard 0,
  unexplained 0, health 0.
- redb, re-merge `l1-20261220T140713Z`: rc 0, merged_count 2, hard 0,
  unexplained 0, health 0.

The gate plan has no `[uninstall]` row, so these runs show the change does
not disturb the glibc+bash merge; the new code path itself is pinned by
pmtest `test_1073_uninstall_rows_are_executed.py`.

## Re-run on `85eab049` (2026-12-20, after #1077-#1082)

Binary `85eab049`, release profile, `L1_SKIP_BUILD=1` (the Portage-built
glibc and bash gpkgs of the cache), atom list `l1-merge-gate.txt`, backend
`files` only: the owner decided on 2026-12-20 that the `files` cell is enough
for this run, so `sqlite` and `redb` were not repeated (their last cells are
the four above, on `d543bdd0-dirty`).

- files, first run `l1-20261220T190910Z`: rc 0, merged_count 2 on both sides,
  hard 0, explained 0, health 0 failures introduced.
- files, re-merge (`L1_CONSUME_REINSTALL=1`) `l1-20261220T191201Z`: rc 0,
  merged_count 2, hard 0, explained 0, health 0.
- `l1-20261220T191357Z` is the `sqlite` first run that started and was stopped
  by the coordinator before it finished; it is not a result.

## Backlog #1075 (2026-12-21)

#1075 changed `crates/portuale/src/remote/` (`plan.rs`, `stages.rs`,
`binpkg_flow.rs`): the remote binary plan now unmerges its `[uninstall]` rows
on the client instead of refusing the plan. Binary `f9d7776d-dirty`, release
profile, backend `files` only (the owner's 2026-12-20 decision above), atom
list `l1-merge-gate.txt`; the first run built the glibc and bash pair.

- files, first run `l1-20261221T094531Z`: rc 0, merged_count 2, hard 0,
  explained 0, UNEXPLAINED 0.
- files, re-merge (`L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1`)
  `l1-20261221T102739Z`: rc 0, merged_count 2, hard 0, explained 0,
  UNEXPLAINED 0, health 0 failures introduced.

The bed merges locally and never goes through `remote/`, so it shows only that
the local merge is undisturbed. The remote path is pinned by pmtest
`test_1075_remote_plan_executes_uninstall_rows.py`.
