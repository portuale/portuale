# Merge gate — backlog/atlas-1225-oc

Wave 0 end, 2026-12-26. Binary built from portuale `81f840594` and pmtest
`80b439c`; frozen copy `/var/tmp/bedbin/portuale`, sha256
`6d15460078c754194efc693788a6964570ce82c480c48b7eda491cccb5753d07`.
Run from the integration worktree's `pmtest` with
`differential-test-bed/atomlists/l1-merge-gate.txt` (`sys-libs/glibc`,
`app-shells/bash`), `PMTEST_PM=portuale-bed PMTEST_NO_BUILD=1 L1_SKIP_BUILD=1`,
first merge then `L1_CONSUME_REINSTALL=1` re-merge over the running pair, for
each `L1_PORTUALE_VDB` backend.

| VDB backend | first merge | re-merge |
|---|---|---|
| files | rc 0, `l1-20261226T011510Z` | rc 0, `l1-20261226T011704Z` |
| sqlite | rc 0, `l1-20261226T011856Z` | rc 0, `l1-20261226T012050Z` |
| redb | rc 0, `l1-20261226T012244Z` | rc 0, `l1-20261226T012438Z` |

All six cells: `merged_count 2` on both sides, rc 0, 0 hard findings, 0
unexplained, 0 payload diffs, 0 health failures introduced. Logs:
`/home/vivo/repo/PORTUALE/olanes/.batch/logs/wave0-merge-*.log`.

Wave 0 changed no merge logic: it moved tests, split `solver_bridge.rs`, and
cleaned test temporary directories. `sys-libs/glibc` and `app-shells/bash`
merge results agree on all three database backends.
