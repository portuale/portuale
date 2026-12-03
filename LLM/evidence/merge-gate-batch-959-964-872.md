# Merge-path safety gate: branch batch-959-964-872 (T5 #961)

Tree under test: `ce016457` plus the T5 working-tree changes (the L1 script
builds the worktree binary itself). Portage 3.0.83. From the pmtest worktree:

```
differential-test-bed/run/l1-merge-from-binpkg.sh \
  differential-test-bed/atomlists/l1-merge-gate.txt          # builds the pair
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
  differential-test-bed/run/l1-merge-from-binpkg.sh \
  differential-test-bed/atomlists/l1-merge-gate.txt          # re-merge over the running pair
L1_PORTUALE_VDB=redb L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
  differential-test-bed/run/l1-merge-from-binpkg.sh \
  differential-test-bed/atomlists/l1-merge-gate.txt          # same, redb VDB
```

| Run | Report | VDB | rc | Result |
|---|---|---|---|---|
| first merge | `l1-20261203T112741Z` | default | 0 | merged 2/2, 0 hard / 0 unexplained |
| re-merge over the running pair | `l1-20261203T120658Z` | default | 0 | merged 2/2, 0 hard / 0 unexplained |
| re-merge over the running pair | `l1-20261203T120929Z` | redb | 0 | merged 2/2, 0 hard / 0 unexplained |

In every run `sys-libs/glibc` (2.43-r4) and `app-shells/bash` (5.3_p20-r1)
were merged by both Portage and portuale (`merged_count 2`, `merge_rc 0` on
both sides):

- hard findings 0, explained 0, UNEXPLAINED 0, payload diffs 0
- mtime-only diffs 1418 (non-fatal)
- health of the installed state: 0 failures introduced by the merge
- the default and redb re-merges gave identical counters

Per-package extracts: `t5-glibc.log`, `t5-bash.log`. Full logs are local-only
under the pmtest `differential-test-bed/logs/` runs above.

Verdict: PASSED.

## Final gate on the committed tree (T11 Step 2, 2026-12-03)

Tree: `9116fb1b` (the branch after all tasks; T5's merge-path code is the same
one gated above). Same three commands, `L1_SKIP_BUILD=1` because the pkgcache
from the first gate was reused.

| Run | Report | VDB | rc | Result |
|---|---|---|---|---|
| first merge | `l1-20261203T143825Z` | default | 0 | merged 2/2, 0 hard / 0 unexplained |
| re-merge over the running pair | `l1-20261203T144106Z` | default | 0 | merged 2/2, 0 hard / 0 unexplained |
| re-merge over the running pair | `l1-20261203T144557Z` | redb | 0 | merged 2/2, 0 hard / 0 unexplained |

In every final run `sys-libs/glibc` (2.43-r4) and `app-shells/bash` (5.3_p20-r1)
were merged by both Portage and portuale (`merged_count 2`, `merge_rc 0` on
both sides), with hard findings 0, explained 0, UNEXPLAINED 0, payload diffs 0,
mtime-only diffs 1418 and 0 health failures introduced.

Per-package extracts: `final-glibc.log`, `final-bash.log`. Full logs are
local-only under the pmtest `differential-test-bed/logs/` runs above.

Verdict: PASSED.
