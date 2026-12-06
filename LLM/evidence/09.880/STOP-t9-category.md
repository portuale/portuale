# STOP — 880 Task 9: the symlinked-package category

Date: 2026-12-05. Rule: a portuale bug found by the real run stops the task
that depends on it (the plan's Task 1 rule, applied to T9).

The first real run into a disposable root (owner go-ahead 2026-12-05) selected
`cross-riscv64-unknown-linux-gnu/binutils` but built and installed
`sys-devel/binutils-2.47` (host target), so `toolchain.eclass` never saw
`CATEGORY=cross-*` and no `riscv64-…-ld` was produced. Portuale loses the
overlay category when the overlay's package directory is a symlink (the
crossdev layout). Evidence, log lines, VDB proof and reproduce steps:
[`t9-run.md`](t9-run.md). Backlog: **#1010**.

Blocked: 880 T9 (real build, `--check` on the toolchain, hello-world,
write-site review of the run, close of #880). Not blocked: Tasks 1-8 and the
batch tail; #880 stays open and is not flipped to DONE.
