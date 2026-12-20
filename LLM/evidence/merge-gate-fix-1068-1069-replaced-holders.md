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
