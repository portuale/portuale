# Merge-path safety gate: branch 1061-brush-cgroup (2026-12-22)

The branch changes `emerge_build/cgroup.rs` (a test seam only), so the
merge-path gate applies.

Run on portuale `2253ac58`, pmtest `755c2dc`, with
`differential-test-bed/run/l1-merge-from-binpkg.sh
differential-test-bed/atomlists/l1-merge-gate.txt`.
It test-merges `sys-libs/glibc-2.43-r8` and `app-shells/bash-5.3_p20-r1`.
Reference: Portage 3.0.84.

Those two commits are from before the rebase onto portuale `48642096` and
pmtest `2a0a27b` (now pmtest `c51890f`). The gate was not run again after it.

| step | merged | hard | unexplained | mtime-only | health failures | rc |
|---|---|---|---|---|---|---|
| files, first merge | 2/2 | 0 | 0 | 1425 | 0 | 0 |
| files, re-merge (`L1_CONSUME_REINSTALL=1`) | 2/2 | 0 | 0 | 1425 | 0 | 0 |
| sqlite (`L1_PORTUALE_VDB=sqlite`) | 2/2 | 0 | 0 | 1425 | 0 | 0 |
| redb (`L1_PORTUALE_VDB=redb`) | 2/2 | 0 | 0 | 1425 | 0 | 0 |

`portuale.vdb-status.log` of the last two steps names the backend used
(`sqlite`, `redb`).

This gate merges binary packages. It does not run a source phase in brush.

## Run again on the merged tree (2026-12-22)

The same gate, on the tree that merges this branch into portuale `8c825881`
and pmtest `4ede8db`: files (first merge and re-merge), sqlite and redb. All
four steps exit 0, merge 2 of 2 packages on both sides, with 0 hard findings
and 0 health failures introduced by the merge.
