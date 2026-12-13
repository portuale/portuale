# 09.880 Task 9 — the first real run (host disposable root, 2026-12-05)

Owner go-ahead (2026-12-05): a disposable root on this host, never `/`.
Root `/var/tmp/opencode/880-root`, DISTDIR `/var/tmp/opencode/880-distfiles`
(symlinks to `/var/cache/distfiles`, so the fetch lock is writable),
`PORTAGE_TMPDIR=/var/tmp/opencode/880-tmp`, profile
`.gentoo/repos/gentoo/profiles/default/linux/amd64/23.0`,
`repos.conf` for the host's gentoo tree.

## Two product gaps the first attempt found (fixed before the second run)

1. **`repos.conf` named the in-system overlay.**
   `--execute` wrote `location = /var/db/repos/crossdev` while the overlay
   lives under the root. A repo `location` is a host-absolute path
   (`config_root.join` keeps an absolute path), so the child never saw the
   overlay: `no ebuilds to satisfy cross-.../binutils`. Fixed in `write_config`
   (the location now names `<root>/var/db/repos/crossdev`); `--clean` matches
   the same text. Commit `400b7b5f`.
2. **A non-`/` root pulled the host's build-dependency tree into it.**
   The first run resolved 36 packages (virtual/libiconv, ncurses, …) into the
   empty root and died on `/var/cache/distfiles/...lockfile: Permission
   denied`. `run_steps` now passes `--nodeps` on every step when the root is
   not the live system: a disposable root's build deps are the host's, as in
   the original's `/` model. Recorded as a decided difference. Same commit.

## The second run

Log: `/var/tmp/opencode/880-build3.log`. Command (through `scoperun`):

```
sestante crossdev -t riscv64-unknown-linux-gnu --init-overlay --execute \
    --root /var/tmp/opencode/880-root
```

With `--nodeps` only one package was resolved. The merge selected
`cross-riscv64-unknown-linux-gnu/binutils-2.47::crossdev` and then:

```
>>> Unpacking ... to /var/tmp/opencode/880-tmp/portage/sys-devel/binutils-2.47/work
configure ... --build=x86_64-pc-linux-gnu --host=x86_64-pc-linux-gnu --target=x86_64-pc-linux-gnu
>>> Installing (1 of 1) cross-riscv64-unknown-linux-gnu/binutils-2.47::crossdev
...
crossdev: step binutils failed: /var/tmp/opencode/880-root/usr/bin/riscv64-unknown-linux-gnu-ld: missing after cross-riscv64-unknown-linux-gnu/binutils; fix it and run --execute again
```

The VDB under the root proves the category was lost:

```
/var/tmp/opencode/880-root/var/db/pkg/sys-devel/binutils-2.47/
```

(and its `CONTENTS`/files are the host-target binutils under
`/usr/x86_64-pc-linux-gnu/binutils-bin/2.47`), not
`var/db/pkg/cross-riscv64-unknown-linux-gnu/binutils-2.47`.

## Diagnosis

`init_overlay` writes the crossdev layout: `cross-<tuple>/<pn>` is a
**symlink** to `/var/db/repos/gentoo/<cat>/<pn>`. Portuale selects the
package under the overlay category, but the build, the work directory and the
VDB entry use the resolved main-tree package (`sys-devel/binutils-2.47`).
`toolchain.eclass` sets `CTARGET` from `CATEGORY` only when
`CATEGORY == cross-*` (`/var/db/repos/gentoo/eclass/toolchain.eclass:60-65`),
so it builds a native binutils and no `riscv64-…-ld` is produced. Portage
keeps the overlay's category for the symlinked package directory.

This is a **portuale** bug, not a sestante gap: the category/work dir/VDB key
must come from the package's repository path (the symlink's parent), not
from the resolved ebuild path. Filed as backlog **#1010** (Tier 1), which
blocks 880 T9. The 880 plan is otherwise complete through T8; T9 stays
open behind #1010.

## Reproduce

```
R=/var/tmp/opencode/880-root
# as in 880-run.sh: root, DISTDIR, profile, repos.conf, make.conf
sestante crossdev -t riscv64-unknown-linux-gnu --init-overlay --execute --root "$R"
ls "$R/var/db/pkg"            # sys-devel/binutils-2.47, not cross-*/binutils
ls "$R/usr/bin/riscv64-unknown-linux-gnu-ld"   # missing
```

## Attempts after #1010 (2026-12-05, same design as 02.1010)

With #1010 merged (`20dd1cb5`), the cross binutils installs as
`cross-riscv64-unknown-linux-gnu/binutils-2.47` with the riscv target and
`usr/bin/riscv64-unknown-linux-gnu-ld` exists (a root-absolute symlink;
`verify`/`--check` now resolve it inside the root, `bb71f6b7`). Without
`--with-headers` the s1 gcc stage 1 fails in `libgcc` configure
(`cannot compute suffix of object files: cannot compile`): there are no
target libc headers.

With `--with-headers` (the original's six-step run), binutils, the s1
kernel headers and the s1 libc headers are attempted; glibc's
headers-only configure fails:

```
--host=i686-pc-linux-gnu
--with-headers=/usr/riscv64-unknown-linux-gnu/usr/include
```

The host and header prefix are the host's, and the root's
`usr/riscv64-unknown-linux-gnu/usr/include` is invisible: `--execute`
never writes the per-package `package.env` / `env/cross-<tuple>/<pkg>.conf`
file the original generates (evidence `crossdev-findings.md` §2.2:
`SYMLINK_LIB=no`, `TARGET_ABI`, `TARGET_MULTILIB_ABIS`,
`CHOST_<abi>`/`CTARGET_<abi>`, `ABI`, `DEFAULT_ABI`). `toolchain.eclass`
then keeps the host `CHOST`/`ABI` and the glibc/gcc configure step targets
the host. That is the next gap, filed as **#1012** (Tier 1); T9 and #880
stay open behind it. Not attempted: putting the ebuild in a chroot or
pre-seeding the env files by hand (that would mask the product gap).

#1010 itself is proven by this run: the VDB key, the work directory and
the phase category are `cross-…` and the riscv toolchain binaries are
produced.

## After #1012 (2026-12-07)

glibc now configures for riscv64 inside the scratch root; `gcc-stage1` is the new
stopping point (residue #1020). See `LLM/evidence/01.1012/t9-after.md`.

## Re-run from an empty root (2026-12-13)

Plan Task 9 Steps 3-4, after #1010, #1012 and #1020 closed and the tool-link write sites got their root-confinement check
(commit "sestante crossdev: refuse tool links when usr leaves the root"). Binary: `target/release/sestante` built from the
tree at rebased main `39e9cc8f`.

Root `/var/tmp/clean880`, empty at the start: `etc/portage/make.profile` -> host `default/linux/amd64/23.0`,
`repos.conf/gentoo.conf` for `/var/db/repos/gentoo`, `make.conf` with `DISTDIR`, `PORTAGE_TMPDIR` inside the root and no sandboxes.
Command, through `scoperun.sh` and `sudo` (the gcc install does `chown -R 0:0`, so a scratch root of this kind is built as root):

```
sestante crossdev -t riscv64-unknown-linux-gnu --init-overlay --execute --root /var/tmp/clean880
```

One run, all six steps, rc 0 ([`t9-rerun.log.gz`](t9-rerun.log.gz)). No resume was needed.

- glibc configure: `--host=riscv64-unknown-linux-gnu` twice and `--with-headers=/var/tmp/clean880/usr/riscv64-unknown-linux-gnu/usr/include`
  (inside the root). The four `--host=x86_64-pc-linux-gnu` lines are the host-role packages.
- `sestante crossdev -t riscv64-unknown-linux-gnu --check --root /var/tmp/clean880`: rc 0, every line `ok` (binutils-2.47,
  linux-headers-7.1, gcc-16.2.1_p20260926, glibc-2.44-r4, both `lp64d` links, the gcc binary, `-dumpmachine` = `riscv64-unknown-linux-gnu`).
- Hello-world with `--sysroot=<root>/usr/riscv64-unknown-linux-gnu`, `PATH=<root>/usr/bin:$PATH` and
  `LD_LIBRARY_PATH=<root>/usr/lib64/binutils/riscv64-unknown-linux-gnu/2.47`: `ELF 64-bit LSB pie executable, UCB RISC-V, RVC,
  double-float ABI, ... interpreter /lib/ld-linux-riscv64-lp64d.so.1`.
- Not done: a run as a normal user (the chown needs root), other tuples than riscv64.
- Noise, not a failure: the log has `declare: UID: readonly variable` from an ebuild-side script; the merge went on and finished.
