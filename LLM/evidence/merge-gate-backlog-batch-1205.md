# Merge-path safety gate: branch backlog/batch-1205 (2026-12-05)

Tree under test: `portuale-batch` (integration branch) at `20dd1cb5`, with
the pmtest pin `9aa1381` on `pmtest` `backlog/batch-1205`. The bed ran the
frozen binary `/var/tmp/bedbin/portuale`, built from that tree
(`PMTEST_PM=portuale-bed PMTEST_NO_BUILD=1`); `managers/managers.yaml` points
`portuale-bed.repo` at `../portuale-batch` in the working tree only (not
committed), so the container mounts the checkout the frozen binary was built
from.

Merge-path files on the branch: `crates/portuale/src/ebuild_merge/`,
`emerge_build/`, `emerge_getbinpkg.rs`, `ebuild_unmerge.rs` (987 resume VDB
rule, 989 timing, 1010 symlinked-package category).

From `pmtest/differential-test-bed`:

```
differential-test-bed/run/l1-merge-from-binpkg.sh \
  differential-test-bed/atomlists/l1-merge-gate.txt          # builds the pair
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
  differential-test-bed/run/l1-merge-from-binpkg.sh \
  differential-test-bed/atomlists/l1-merge-gate.txt          # re-merge over the running pair
```

| Run | Report | rc |
|---|---|---|
| first merge, default VDB | `l1-20261205T223040Z` | 0 |
| re-merge over the running pair, default VDB | `l1-20261205T230428Z` | 0 |

In both runs `sys-libs/glibc` (2.43-r4) and `app-shells/bash` (5.3_p20-r1)
were merged by Portage and by portuale (`merged_count 2`, `merge_rc 0` on
both sides):

- hard findings 0, explained 0, UNEXPLAINED 0, payload diffs 0
- mtime-only diffs 1418 (non-fatal)
- health of the installed state: 0 failures introduced by the merge
- both runs produced identical counters

Logs are local-only under pmtest `differential-test-bed/logs/`.
Not run: the other L1 cells. L0 is a separate run (batch tail).
Verdict: PASSED.
