# Merge-path safety gate: branch backlog/1040-sweep (#1040)

Tree under test: `722a07a7` (clean working tree). The branch touched the merge
path in `emerge_build/` (`source_merge.rs`, `stale_heal.rs`, `scheduler.rs`) and
`ebuild_merge/mod.rs` (`fail_clean`).

Run from `../pmtest` through `scoperun.sh mergegate` (the bed builds this tree's binary itself):

```
differential-test-bed/run/l1-merge-from-binpkg.sh \
  differential-test-bed/atomlists/l1-merge-gate.txt          # builds the pair
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
  differential-test-bed/run/l1-merge-from-binpkg.sh \
  differential-test-bed/atomlists/l1-merge-gate.txt          # re-merge over the running pair
```

Results (default VDB backend only; the redb backend was not run):

| Run | Report | sys-libs/glibc and app-shells/bash |
|---|---|---|
| first merge | `pmtest/differential-test-bed/logs/l1-20261213T013800Z/l1-report.txt` | Portage and portuale each merged 2 packages; 0 hard findings, 0 unexplained |
| re-merge (`L1_CONSUME_REINSTALL=1`) | `pmtest/differential-test-bed/logs/l1-20261213T021213Z/l1-report.txt` | Portage and portuale each merged 2 packages; 0 hard findings, 0 unexplained; health of the installed state: 0 failures introduced by the merge |

Both runs exited 0 (`FIRST_RC=0`, `SECOND_RC=0` in the scope log). The pair
`sys-libs/glibc` + `app-shells/bash` merged on both sides.
