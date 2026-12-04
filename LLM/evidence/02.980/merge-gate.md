# 02.980 — merge-path safety gate

Recorded at the repository-wide location the gate checker requires:
[`../merge-gate-backlog-980-merge-signal.md`](../merge-gate-backlog-980-merge-signal.md).

`sys-libs/glibc` and `app-shells/bash` merged 2/2 with rc 0, hard 0 and
unexplained 0 on a fresh binpkg set (`l1-20261204T141725Z`) and on the
re-merge over the installed pair with `L1_CONSUME_REINSTALL=1`
(`l1-20261204T145158Z`); health reported 0 failures introduced in both.

Task 5 (world entry inside the section) re-ran the same pair on the
Task 5 binary: `sys-libs/glibc-2.43-r4` and `app-shells/bash-5.3_p20-r1`
merged 2/2 with rc 0, hard 0 and unexplained 0 on the fresh build
(`l1-20261204T174203Z`) and on the re-merge over the installed pair with
`L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1` (`l1-20261204T181622Z`); health
reported 0 failures introduced in both.
