# Merge-path safety gate — `backlog/980-merge-signal`

Date: 2026-12-04. Code under test: the Task 3 working tree on top of
`d1d93a1a` — the merge critical section around the copy in
`merge_after_install` and `merge_binpkg`, the `ExitOnSignalGuard` install in
`run_merge_plan`, and `SA_RESTART` on the handler. Release binary built at
14:11.

Commands, from `../pmtest`:

```
differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
    differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
```

| Run | Cell | Result |
|---|---|---|
| `l1-20261204T141725Z` | fresh binpkgs | merged 2/2, `merge_rc=0`; hard 0, unexplained 0, payload 0, mtime-only 1418; health 0 failures introduced |
| `l1-20261204T145158Z` | `L1_CONSUME_REINSTALL=1` (re-merge over the installed pair) | merged 2/2, `merge_rc=0`; hard 0, unexplained 0, payload 0, mtime-only 1418; health 0 failures introduced |

`sys-libs/glibc` (2.43-r4) and `app-shells/bash` merged with rc 0 on both
sides, into two identical containers; 4005 files on each side. Portage
3.0.83, glibc-2.43-r4. Reports:
`differential-test-bed/logs/l1-20261204T141725Z/l1-report.txt` and
`.../l1-20261204T145158Z/l1-report.txt`.
