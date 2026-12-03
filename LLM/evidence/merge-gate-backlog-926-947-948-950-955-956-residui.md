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

## Full gate and L0 bed (same batch)

- `sh LLM/tools/gate.sh /var/tmp/gate-926-956-3`: doc-status 39 pre-existing
  violations (none from this batch), skills/cut-registry/pair-check OK,
  `cargo fmt --check` clean, clippy 0 warnings, release build OK,
  `cargo test --release` 4520 passed / 0 failed in 83 suites,
  contract suite 5206 passed / 4 skipped-xfail-xpass / 0 failed.
- L0 resolver bed `differential-test-bed/logs/l0-20261203T022840Z`:
  120 probes, 91 clean, 104 explained, **0 UNEXPLAINED**, 0 invariants on
  both sides, rc 0 — identical to the #927 baseline
  (`l0-20261202T165023Z`), so the depclean live-overlay change adds no
  resolver divergence.
- Environment note: the worktrees symlink `3rdparty/portage` to the pinned
  main checkouts (gitignored) so the Python reference harness and the
  embedded `make.globals` test can run.
