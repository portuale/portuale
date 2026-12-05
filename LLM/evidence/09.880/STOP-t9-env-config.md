# STOP — 880 Task 9: the per-package env file is not generated

Date: 2026-12-05 (second T9 STOP; the first, the symlinked-package
category, was fixed by #1010).

With #1010 merged, the cross binutils, the kernel headers and the libc
headers install under `cross-riscv64-unknown-linux-gnu`; the glibc
headers-only configure then runs as
`--host=i686-pc-linux-gnu --with-headers=/usr/riscv64-unknown-linux-gnu/usr/include`.
The original writes `env/cross-<tuple>/<pkg>.conf` plus `package.env`
(`SYMLINK_LIB=no`, `TARGET_ABI`, `CHOST_<abi>`/`CTARGET_<abi>`, `ABI`, …)
so `toolchain.eclass` targets the cross tuple; the port's `--execute`
writes neither file, so `toolchain.eclass` keeps the host `CHOST`/`ABI`.
Evidence and attempts: [`t9-run.md`](t9-run.md). Backlog: **#1012**.

Blocked: T9's real build, `--check` on a built toolchain, hello-world and
the close of #880. Not blocked: everything else in the batch. #880 stays
open, Tasks 1-8 done.
