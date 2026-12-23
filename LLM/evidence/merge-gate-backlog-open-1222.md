# Merge gate, backlog/open-1222

2026-12-23, binary built from portuale `26370aeaf`, pmtest `2b27b71`.
`l1-merge-from-binpkg.sh` with `atomlists/l1-merge-gate.txt` (sys-libs/glibc,
app-shells/bash), on a frozen copy of the binary.

| VDB backend | first merge | re-merge (`L1_CONSUME_REINSTALL=1`) |
|---|---|---|
| files | rc 0 | rc 0 |
| sqlite | rc 0 | rc 0 |
| redb | rc 0 | rc 0 |

Last cell: merged 2/2 on both sides, 0 hard, 0 unexplained, 0 payload diffs,
0 health failures introduced.
