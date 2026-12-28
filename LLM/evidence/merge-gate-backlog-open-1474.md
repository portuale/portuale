# Merge-gate evidence: backlog/open-1474

Factual record of the glibc + bash merge gate and the bed runs made before
`LLM/tools/gate.sh` on this branch. Portuale HEAD `13ae57c9`, pmtest HEAD
`7488da18`. Release binary built with `cargo build --release` before the runs.
Runs made from `../pmtest` with `GENTOO_MIRRORS` set to the owner's mirror.

## Test merge of sys-libs/glibc and app-shells/bash

Atom list: `differential-test-bed/atomlists/l1-merge-gate.txt`
(`sys-libs/glibc`, `app-shells/bash`).

| VDB backend | Run | Command (VDB via `L1_PORTUALE_VDB`) | rc | merged (Portage / portuale) | hard / explained / unexplained | Log directory |
|---|---|---|---|---|---|---|
| files | first merge (builds the pair) | `l1-merge-from-binpkg.sh l1-merge-gate.txt` | 0 | 2 / 2 | 0 / 0 / 0 | `logs/l1-20261228T213841Z` |
| files | re-merge over the running pair | `L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1` | 0 | 2 / 2 | 0 / 0 / 0 | `logs/l1-20261228T221205Z` |
| sqlite | first merge | `L1_SKIP_BUILD=1 L1_PORTUALE_VDB=sqlite` | 0 | 2 / 2 | 0 / 0 / 0 | `logs/l1-20261228T221358Z` |
| sqlite | re-merge | `L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 L1_PORTUALE_VDB=sqlite` | 0 | 2 / 2 | 0 / 0 / 0 | `logs/l1-20261228T221553Z` |
| redb | first merge | `L1_SKIP_BUILD=1 L1_PORTUALE_VDB=redb` | 0 | 2 / 2 | 0 / 0 / 0 | `logs/l1-20261228T221747Z` |
| redb | re-merge | `L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 L1_PORTUALE_VDB=redb` | 0 | 2 / 2 | 0 / 0 / 0 | `logs/l1-20261228T221942Z` |

Every run: `health of the installed state: 0 failure(s) introduced by the merge`;
mtime-only diffs 1425 (non-fatal, same in every run); payload diffs 0.
All log directories are under `differential-test-bed/logs/` in the pmtest
checkout of this branch.

## Other beds run in the same batch

- `l0-resolver.sh` (default list `l0-resolve.txt`): rc 0, 120 probes,
  83 clean, 673 explained, 0 unexplained. Report `logs/l0-20261228T211903Z`.
- `l1-merge-from-binpkg.sh` (default list `l1-merge.txt`): rc 0, 18 merged,
  0 hard, 0 explained, 0 unexplained. Report `logs/l1-20261228T213001Z`.

## gate.sh

First run: red only because the worktrees had no `3rdparty/portage`. With it
linked in the portuale worktree: work-space, doc-status, skills,
cut-registry, pair-check, fmt, clippy (0 warnings), build and tests
(5767 passed, 0 failed) green. Contract suite, rerun with
`PORTUALE_PORTAGE_CHECKOUT`: 6860 passed, 2 failed; the two signed-gpkg
tests need `3rdparty/portage` inside the pmtest checkout and pass once it is
linked there (2 passed).
