# Merge-gate evidence: porting/portage-3.0.84

The branch ports Portage 3.0.83 to 3.0.84 and touches the merge path
(`crates/portuale/src/ebuild_merge/`, `crates/portuale/src/emerge_build/`,
`crates/portuale/src/emerge_getbinpkg.rs`, `crates/portuale/src/ebuild_unmerge.rs`),
so the merge-path safety gate requires successful test merges of
`sys-libs/glibc` and `app-shells/bash`.

Run from `../pmtest` with `differential-test-bed/atomlists/l1-merge-gate.txt`
and `L1_SKIP_BUILD=1` (reusing the `_l1-pkgcache` binpkgs built from source for
the run), run id `l1-20261218T154338Z`: rc 0. Both Portage (3.0.83 reference)
and Portuale completed `merge_rc 0` with `merged_count 2` for
`sys-libs/glibc-2.43-r4` and `app-shells/bash-5.3_p20-r1`; the report has 0
hard findings and 0 unexplained findings (1418 mtime-only diffs tolerated),
and the health check reports 0 failures introduced by the merge.

Related resolver/bed and build gates from the same close-out tree:
- L0 resolver bed `l0-20261218T151946Z`: 120 probes, 91 clean, 747 explained
  findings, `UNEXPLAINED 0`, invariants 120 probes / 0 portuale violations.
- musl build/smoke gate (`musl/smoke_test.sh`): PASS, image
  `localhost/portage-rust-musl-smoke:pilot`.
