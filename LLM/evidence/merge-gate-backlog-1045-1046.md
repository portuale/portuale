# Merge-gate evidence: backlog/1045-1046

The branch changes `crates/portuale/src/emerge_build/scheduler.rs` (#1054: the
runtime-only wait on a later row is cut inside a ring in every run, not only
for stage builds) and `crates/portuale/src/remote/ssh.rs` (#1058). The first is
a merge-path file, so the merge-path safety gate applies. No merge, unmerge or
VDB write logic changed. Run from `../pmtest` with
`differential-test-bed/atomlists/l1-merge-gate.txt` (sys-libs/glibc and
app-shells/bash), once per portuale VDB backend (`L1_PORTUALE_VDB`), first run
and then `L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1` re-merge over the running
pair. Every run: rc 0, merged_count 2, hard findings 0, UNEXPLAINED 0, health of
the installed state 0 failures introduced.

| Backend | First run | Re-merge |
|---|---|---|
| files (default) | `l1-20261216T181423Z` | `l1-20261216T193104Z` |
| sqlite | `l1-20261216T230016Z` | `l1-20261216T233754Z` |
| redb | `l1-20261217T075300Z` | `l1-20261217T091110Z` |

Reports are under `differential-test-bed/logs/<run id>/l1-report.txt` in pmtest.
The runs were made before main's `2bddc469` (the `gating_path` parent fix) was
merged into this branch; the L0 resolver bed was not run.
