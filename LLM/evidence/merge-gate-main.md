# Merge-gate evidence: `--resume` revalidates the saved rows (#1102)

The change touches `crates/portuale/src/emerge_build/resume.rs` (row
revalidation before a resumed merge), which is on the merge path, so the gate
applies. No merge, unmerge or VDB write logic changed. Run from `../pmtest`
with `differential-test-bed/atomlists/l1-merge-gate.txt` (sys-libs/glibc and
app-shells/bash), once per `L1_PORTUALE_VDB` backend: first run, then
`L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1` over the running pair.

- files: `l1-20261221T233219Z`, re-merge `l1-20261222T000537Z`.
- sqlite: `l1-20261222T000730Z`, re-merge `l1-20261222T004046Z`.
- redb: `l1-20261222T004242Z`, re-merge `l1-20261222T011558Z`.

All six: rc 0, merged_count 2 on both sides, 0 hard findings.

Neither merge resumes, so the bed shows only that a normal merge is
undisturbed. The revalidation itself is pinned by pmtest
`test_1102_resume_revalidates_rows.py`.
