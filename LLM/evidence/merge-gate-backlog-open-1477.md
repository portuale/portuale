# Merge-gate evidence: backlog/open-1477

The branch changed `crates/portuale/src/emerge_build/`: new log and work
directories are now created closed to other users. That is a merge-path file,
so the merge-path safety gate applies. No unmerge or VDB write logic changed.

Run from `../pmtest` (b128c8c) with
`differential-test-bed/atomlists/l1-merge-gate.txt` (sys-libs/glibc and
app-shells/bash), once per portuale VDB backend (`L1_PORTUALE_VDB`), first an
install and then `L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1`. In this worktree
`3rdparty/portage` is a link that does not resolve inside the container, so
portuale merged with no Portage checkout.

Every run: rc 0, merged_count 2, hard 0, unexplained 0, health 0 failures
introduced.

| backend | install | reinstall |
|---|---|---|
| files | `l1-20261229T143838Z` | `l1-20261229T153144Z` |
| sqlite | `l1-20261229T153349Z` | `l1-20261229T153944Z` |
| redb | `l1-20261229T154526Z` | `l1-20261229T155050Z` |
