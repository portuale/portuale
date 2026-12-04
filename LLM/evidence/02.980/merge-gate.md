# 02.980 — merge-path safety gate

Recorded at the repository-wide location the gate checker requires:
[`../merge-gate-backlog-980-merge-signal.md`](../merge-gate-backlog-980-merge-signal.md).

`sys-libs/glibc` and `app-shells/bash` merged 2/2 with rc 0, hard 0 and
unexplained 0 on a fresh binpkg set (`l1-20261204T141725Z`) and on the
re-merge over the installed pair with `L1_CONSUME_REINSTALL=1`
(`l1-20261204T145158Z`); health reported 0 failures introduced in both.
