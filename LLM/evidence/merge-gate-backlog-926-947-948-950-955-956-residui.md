# Merge-path safety gate — branch `backlog/926-947-948-950-955-956-residui`

Run 2026-12-03 on the batch branch, after the merge-path slices #947 (GLEP 74
tree check), #948 (`FEATURES=digest`), #950 (depclean keeps-check), #955
(`PKGUSE`) and #926 (IPC installed DB / pointer file). The portuale binary is
the branch build (`ensure_pm_built` in the bed); Portage is 3.0.83 in the
`porttest` image.

Commands (from `../pmtest`), atomlist `differential-test-bed/atomlists/l1-merge-gate.txt`
(`sys-libs/glibc`, `app-shells/bash`):

```
differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
  differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 L1_PORTUALE_VDB=redb \
  differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
```

Results, all `rc=0`:

| run | log dir | merged | hard | unexplained | health |
|---|---|---|---|---|---|
| fresh merge (sqlite) | `differential-test-bed/logs/l1-20261203T005715Z` | 2/2 | 0 | 0 | 0 failures |
| re-merge over the running pair (sqlite) | `differential-test-bed/logs/l1-20261203T013135Z` | 2/2 | 0 | 0 | 0 failures |
| re-merge over the running pair (redb) | `differential-test-bed/logs/l1-20261203T013330Z` | 2/2 | 0 | 0 | 0 failures |

Both `sys-libs/glibc` and `app-shells/bash` merged with identical counters in
Portage and portuale on both VDB backends; payload diffs 0, mtime-only diffs
are the bed's tolerated class.
