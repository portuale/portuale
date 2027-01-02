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

## One build log per package (#1108, 2026-12-22)

The change touches `emerge_build/scheduler.rs` and `ebuild_merge/mod.rs` (where
packaging writes its output). No merge, unmerge or VDB write logic changed.
Same atom list and procedure as above.

- files: `l1-20261222T053250Z`, re-merge `l1-20261222T060548Z`.
- sqlite: `l1-20261222T060741Z`, re-merge `l1-20261222T064042Z`.
- redb: `l1-20261222T064237Z`, re-merge `l1-20261222T071539Z`.

All six: rc 0, 0 hard findings, 0 failures in the installed state.

## Elog and log path survive `fail-clean` (#1493, #1494, 2026-12-30)

The change touches `emerge_build/` and `ebuild_merge/mod.rs`, only on the path
of a failed build with `FEATURES=fail-clean`. No merge, unmerge or VDB write
logic changed. Same atom list as above (sys-libs/glibc and app-shells/bash).

- files, first merge only: `l1-20261230T091510Z`, rc 0, merged_count 2 on both
  sides, 0 hard findings, 0 failures in the installed state.

The re-merge and the sqlite and redb runs were skipped by the owner's choice.

## A failed package is not also reported as dropped (2027-01-01)

The change touches `emerge_build/scheduler.rs`, only the list of dropped
dependents in the summary of a failed run. No merge, unmerge or VDB write logic
changed. The same tree also carries the merge-order fix for USE dependencies on
installed packages. Same atom list as above (sys-libs/glibc and
app-shells/bash), portuale `349bcc931-dirty`.

- files: `l1-20261231T225518Z`, re-merge `l1-20261231T232847Z`.
- sqlite: `l1-20261231T233040Z`, re-merge `l1-20270101T000517Z`.
- redb: `l1-20270101T000849Z`, re-merge `l1-20270101T005713Z`.

All six: rc 0, merged_count 2 on both sides, 0 hard findings, 0 unexplained,
0 failures in the installed state.

L0 for the merge-order fix: `l0-20270101T005908Z`, 120 probes, 0 unexplained,
0 portuale violations; the same findings as `l0-20261231T125744Z`.

## Merge-path gate, main, 2027-01-02

Change: build directory lock (backlog 1530), portuale `67002ac55`.

L1, `differential-test-bed/atomlists/l1-merge-gate.txt` (`sys-libs/glibc`,
`app-shells/bash`), install and then reinstall over the installed pair:

| portuale VDB | install | reinstall |
|---|---|---|
| files | `l1-20270101T235646Z` | `l1-20270102T003202Z` |
| sqlite | `l1-20270102T003357Z` | `l1-20270102T003552Z` |
| redb | `l1-20270102T003748Z` | `l1-20270102T003943Z` |

Every cell: sys-libs/glibc and app-shells/bash merged (2/2), 0 hard findings,
0 unexplained. L0 `l0-20270102T004139Z`: 120 probes, 0 unexplained.

Not run: L3 (source build of the pair by portuale).
