# 01.1012 T9 after the change (2026-12-07)

Root `/var/tmp/opencode/1012-t9` (profile `default/linux/amd64/23.0`, host gentoo tree
symlinked in), run through `scoperun.sh` with
`sestante crossdev -t riscv64-unknown-linux-gnu --init-overlay --execute --root <root>`
(no `--with-headers`: the flag is implied for a scratch root). Logs:
[`t9-after-run1.log.gz`](t9-after-run1.log.gz), [`t9-after-run3.log.gz`](t9-after-run3.log.gz).

## Fixed by the change (run 1)

- binutils, linux-headers and libc-headers built and merged into the root.
- glibc configured for the target, inside the root (the premise failure was
  `--host=i686-pc-linux-gnu --with-headers=/usr/riscv64-unknown-linux-gnu/usr/include`):
  `--host=riscv64-unknown-linux-gnu --with-headers=/var/tmp/opencode/1012-t9/usr/riscv64-unknown-linux-gnu/usr/include`.
- `ESYSROOT` from `package.env` reached the real src phases (visible in the gcc phase environment too).

## Found and fixed during T9 (run 2)

`gcc-stage1` failed in libgcc with `stdio.h: No such file or directory`: for a
cross compiler the eclass sets `--with-sysroot=/usr/<tuple>` (a host path) and no
build sysroot. The gcc env file now carries
`EXTRA_ECONF='--with-build-sysroot=<root>/usr/<tuple>'` for a scratch root (unit test
`a_scratch_root_points_the_compiler_at_its_own_sysroot`). After it the `stdio.h` error is gone.

## Still failing (runs 2 and 3): backlog #1020

`gcc-stage1` now stops at `libgcc` configure: `gcc/as: $original is unset ... there is no 'as' for the target`.
`checking for riscv64-unknown-linux-gnu-as ... no` although binutils is merged in the root,
because its `<root>/usr/bin/riscv64-unknown-linux-gnu-as` is a link with an absolute
target (`/usr/libexec/gcc/riscv64-unknown-linux-gnu/as`, and below it
`/usr/x86_64-pc-linux-gnu/.../binutils-bin/2.47/as`) that names a host path.
Appending `<root>/usr/bin` to `PATH` did not help (tried in run 3, reverted). A
disposable root without a chroot cannot follow root-absolute links, so the
original's "install into `/`" model does not carry over to the later stages.
The full toolchain, `--check` and the hello-world compile were therefore not reached.
