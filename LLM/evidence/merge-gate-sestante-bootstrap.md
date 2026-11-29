# Merge-gate evidence: sestante-bootstrap

Commit `0b5a315f` moved the binary-package code (gpkg/xpak reading, extraction,
digests, local index) out of `crates/portuale` into the new crate
`crates/portage-binpkg`, and replaced `XattrPolicy::from_options` by
`MergeOptions::xattr_policy` in `ebuild_merge/after_install.rs` and
`from_binpkg.rs`. Those are merge-path files, so the merge-path safety gate
applies. No unmerge or VDB write logic changed. Run from `../pmtest` with
`differential-test-bed/atomlists/l1-merge-gate.txt` (sys-libs/glibc-2.43-r4 and
app-shells/bash-5.3_p20-r1), once per portuale VDB backend, first run and then
`L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1` re-merge over the running pair.

- sqlite, first run `l1-20261129T200607Z`: rc 0, merged_count 2, hard findings 0,
  health of the installed state 0 failures introduced.
- sqlite, re-merge: rc 0, merged_count 2, hard 0, health 0 failures introduced.
- redb, first run (report `l1-20261129T205838Z` belongs to the redb re-merge's
  predecessor pair; see `gate.log`): rc 0, merged_count 2, hard 0, health 0
  failures introduced.
- redb, re-merge: rc 0, merged_count 2, hard 0, health 0 failures introduced.

Reports are under `differential-test-bed/logs/<run id>/l1-report.txt` in pmtest.
