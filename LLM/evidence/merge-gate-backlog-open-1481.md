# Merge-gate evidence: backlog/open-1481

The branch merges `backlog/open-1477` (new log and work directories closed to
other users) with `main`, which holds the build-ring cut through a new slot.
Both are merge-path changes.

Run from `../pmtest` with
`differential-test-bed/atomlists/l1-merge-gate.txt` (sys-libs/glibc and
app-shells/bash), once per portuale VDB backend (`L1_PORTUALE_VDB`), an
install and then `L1_CONSUME_REINSTALL=1`, on portuale 1a78dd887 (tree dirty
in documents only). `L1_SKIP_BUILD=1`: the binpkgs are those built for the
`backlog/open-1477` gate. In this worktree `3rdparty/portage` is a link that
does not resolve inside the container, so portuale merged with no Portage
checkout.

Every run: rc 0, merged_count 2, hard 0, unexplained 0, health 0 failures
introduced.

| backend | install | reinstall |
|---|---|---|
| files | `l1-20261229T214400Z` | `l1-20261229T214626Z` |
| sqlite | `l1-20261229T214856Z` | `l1-20261229T215121Z` |
| redb | `l1-20261229T215349Z` | `l1-20261229T215612Z` |

L0 resolver (`l0-20261229T215832Z`, default solver): 120 probes, unexplained 0,
invariant violations 0.

The full gate on the same commit passed format, clippy (no warnings) and build.
It failed three steps, each dealt with: `pair_check` wanted this file; one unit
test read the wrong Portage checkout through a worktree link; four cases of
`test_1408` depended on where a note wraps. The unit test and `test_1408` pass
when run again after the fixes; the whole gate was not repeated.
