# Merge-path safety gate — `backlog/859-864-1042`

Date: 2026-12-14. Code under test: `6046d453` plus the build-directory hold in
the build scheduler (`emerge_build/scheduler.rs`, `pretend_pass.rs`); the third
run also has `edge_owners`, the fourth `wait_edges` in its place (a dependency
edge reaches every row of a package held at two roots). Release
binary built from that tree.

Commands, from `../pmtest`:

```
differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
    differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
```

| Run | Cell | Result |
|---|---|---|
| `l1-20261214T170352Z` | fresh build of the pair | merged 2/2, `merge_rc=0`; hard 0, unexplained 0, payload 0, mtime-only 1418; health 0 failures introduced |
| `l1-20261214T180608Z` | `L1_CONSUME_REINSTALL=1` (re-merge over the installed pair) | merged 2/2, `merge_rc=0`; hard 0, unexplained 0, payload 0, mtime-only 1418; health 0 failures introduced |
| `l1-20261214T192715Z` | re-merge again, binary with `edge_owners` | merged 2/2, `merge_rc=0`; hard 0, unexplained 0, payload 0, mtime-only 1418; health 0 failures introduced |
| `l1-20261214T205125Z` | re-merge again, binary with `wait_edges` (replaces `edge_owners`) | merged 2/2, `merge_rc=0`; hard 0, unexplained 0, payload 0, mtime-only 1418; health 0 failures introduced |
| `l1-20261214T213147Z` | re-merge again, binary with `add_build_dep_edges` | merged 2/2, `merge_rc=0`; hard 0, unexplained 0, payload 0, mtime-only 1418; health 0 failures introduced |
| `l1-20261214T233927Z` | re-merge again, binary with `STAGE_BUILD` and `forward_runtime` | merged 2/2, `merge_rc=0`; hard 0, unexplained 0; health 0 failures introduced |
| `l1-20261215T012109Z` | re-merge again, binary with `build_dep_on_other_root` | merged 2/2, `merge_rc=0`; hard 0, unexplained 0; health 0 failures introduced |

`sys-libs/glibc` (2.43-r4) and `app-shells/bash` merged with rc 0 on both
sides. Portage 3.0.83. Reports:
`differential-test-bed/logs/l1-20261214T170352Z/l1-report.txt` and
`.../l1-20261214T180608Z/l1-report.txt`.
