# Merge-path safety gate: branch backlog/atlas-1225-review (2026-12-28)

Tested: portuale `c9efb0b42`, pmtest `ddc1e4f`, a release binary with the
profile of `Cargo.toml`. The commit after it changes only documents.
The one after that (#1470) makes the build directory private at creation; the
gate was run again for it, see the end.

`l1-merge-from-binpkg.sh` with `atomlists/l1-merge-gate.txt` (`sys-libs/glibc`
and `app-shells/bash`), `L1_SKIP_BUILD=1`, for each database backend: first
merge, then `L1_CONSUME_REINSTALL=1` over the running pair.

| Backend | First merge | Merge again | Result |
|---|---|---|---|
| files | `l1-20261228T120516Z` | `l1-20261228T120947Z` | 0 hard, 0 unexplained, 0 health failures |
| sqlite | `l1-20261228T120523Z` | `l1-20261228T120951Z` | the same |
| redb | `l1-20261228T120530Z` | `l1-20261228T120952Z` | the same |

Other beds on the same binary, all with 0 unexplained differences:

| Bed | Run |
|---|---|
| L0, 120 probes, 0 violations of the plan checks | `l0-20261228T120537Z` |
| L1, the whole `l1-merge.txt` | `l1-20261228T121908Z` |
| L2, portuale builds `l1-porttest.txt` | `l2-20261228T122415Z` |
| L3, `l3-smoke.txt` built from source | `l3-20261228T122454Z` |
| L31, remote merge, candidate mode | `l31-20261228T123533Z` |

Not run: the VM variants, L32, L5 and L6.

## Again for #1470 (2026-12-28)

| Backend | First merge | Merge again | Result |
|---|---|---|---|
| files | `l1-20261228T132948Z` | `l1-20261228T133752Z` | 0 unexplained |
| sqlite | `l1-20261228T132955Z` | `l1-20261228T134257Z` | the same |
| redb | `l1-20261228T133002Z` | `l1-20261228T134307Z` | the same |

The run directory is named by the second it starts in: two cells once shared
`l1-20261228T133800Z`, so both were repeated. The other beds were not repeated.
