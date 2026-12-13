# 09.880 Task 1 — what the original `crossdev` does, and the three known bugs

S0 of [`../../09.880-sestante-crossdev.opus.md`](../../09.880-sestante-crossdev.opus.md):
read `sys-devel/crossdev`'s script, compare its build sequence with
`plan()`/`packages()` in `crates/sestante/src/applets/crossdev.rs`, and check
portuale for the three bugs recorded in
`3rdparty/portage-cli/todo/crossdev-target.md`. Read-only against the host: the
script refuses a non-`/` `ROOT` (`crossdev:10-14`), so it was read, never run.
No live-root write was made.

## Provenance (2026-12-05)

- Worktree `/home/vivo/repo/PORTUALE/portuale-880`, branch
  `backlog/880-crossdev`, HEAD `e1535a50` (`Close #978`); only
  `LLM/evidence/09.880/` was added.
- Distfile `/var/cache/distfiles/crossdev-20260623.tar.xz` (34448 bytes),
  unpacked to `/var/tmp/opencode/880-s0/crossdev-20260623/`; the script is
  `crossdev` (2076 lines). All scratch under `/var/tmp/opencode/880-s0/`,
  deleted after this note was written.
- Binary: `target/release/portuale` built from this worktree (`cargo build
  --release -p portuale`, 1m28s), brush pin
  `vivo75/brush@cf33d6cc49339225dff596de678cea963049beac`
  (`crates/portuale/Cargo.toml:85-86`).
- Host: Gentoo, 32 CPUs. `/usr/bin/ebuild` (Portage 3.0.83) was used only to
  read the same variables a `cross-*` ebuild receives, with `ROOT` unset and
  with `ROOT=/var/tmp/opencode/880-s0/fakeroot`; it ran `clean compile` of the
  probe ebuild below, no merge.
- The probe ebuild is [`probe.ebuild`](probe.ebuild); it appends with
  `export X+=" -Wno-foo"` and writes `SYSROOT`/`ESYSROOT`/`CATEGORY`/`CHOST`/
  `ROOT`/`EROOT` to a scratch file in `src_compile`.
- Note: `3rdparty/*/` is gitignored in this worktree (`.gitignore:31-33`), so
  `3rdparty/portage-cli/todo/crossdev-target.md` is absent here. It was read
  from the main checkout (`/home/vivo/repo/PORTUALE/portuale/3rdparty/...`),
  read-only.

## 1. What the original does before the first emerge

Every run (including `--init-target`) does this preflight
(`crossdev:658-729,1136-1790`):

1. `setup_portage_vars`: read `ARCH`/`CHOST`/`PORT_LOGDIR`/`PORTAGE_TMPDIR`
   from `portageq`; refuse the host's own `CHOST` (and every `HCHOSTS`
   multilib CHOST) as the target (`crossdev:1190-1203`); pick the output
   overlay from `-oO` or from `repos.conf` (a repo named `cross-<tuple>`,
   then `crossdev`, then the first non-main overlay), and error out when none
   is found (`crossdev:684-724,1184-1188`).
2. Read per-target user settings from `/etc/portage/crossdev/<tuple>/`
   (`MULTILIB_ABIS`, `USE`, versions, `STAGE`, `CFLAGS`, `LDFLAGS`, `ASFLAGS`,
   `env`) (`crossdev:1205-1217`).
3. Load `multilib_env` for host and target (`crossdev:1219-1285`).
4. Write the overlay skeleton, the `/etc/portage` per-target files, the
   `revdep-rebuild` mask, the `emerge-wrapper` helper links, the sysroot
   directory layout and the riscv osdir compat symlinks
   (`crossdev:1357-1790`). This happens whether or not anything is built.

## 2. The step sequence (`crossdev:1918-2074`)

With the default options (`-s4`, glibc target, no `-S`, no `-P`) and the
default `WITH_DEF_HEADERS="no"` (`crossdev:990-996,1122-1125`), the original
builds:

| # | Stage gate | Atom (`doemerge` arg) | `USE` written to `package.use` | `EOPTS` | On-disk proof |
|---|---|---|---|---|---|
| 0 | `is_s0` (always) | `cross-<t>/binutils` | `${BUSE}` (empty) + `multilib` handling (masked when `MULTILIB_USE=no`) | `-u` | VDB `var/db/pkg/cross-<t>/binutils-<ver>/`; `usr/bin/<t>-ld`, `-as`, `-ar`, `-nm`, `-strip` |
| 1a | `is_s1` **only with `--with-headers`** | `cross-<t>/linux-headers` (log suffix `-quick`) | `${KUSE} ${USE} headers-only` | `-u` (`--buildpkg=n` when `is_s2`) | `usr/<t>/usr/include/linux/version.h` |
| 1b | `is_s1` **only with `--with-headers`** | `cross-<t>/glibc` (suffix `-headers`) | `${LUSE} ${USE} -libraries headers-only` | `-u --nodeps` (`--buildpkg=n` when `is_s3`) | `usr/<t>/usr/include/stdio.h` (headers only, no libs) |
| 1c | `is_s1` | `cross-<t>/gcc` (suffix `-stage1`) | `${GUSE} ${USE} ${GUSE_DISABLE_STAGE_1}` = `-sanitize -vtv -objc -objc++ -objc-gc -vtv -fortran -d -go -jit -cxx -openmp -sanitize -zstd -zlib` (for riscv64 glibc) | `-u` (`--buildpkg=n` when `is_s4`, so yes at default) | VDB `cross-<t>/gcc-<ver>/`; `usr/bin/<t>-gcc`, `<t>-cpp` |
| 2 | `is_s2` | `cross-<t>/linux-headers` (suffix `-stage1`) | `${KUSE} ${USE} headers-only` | `-u`, or no `-u` (forced rebuild) when the installed copy already has `headers-only` | same header path as 1a |
| 3 | `is_s3` | `cross-<t>/glibc` | `${LUSE} ${USE} -libraries` = ` static-libs -libraries` for glibc | `-u`, or forced rebuild as above | VDB `cross-<t>/glibc-<ver>/`; `usr/<t>/lib64/libc.so.6` (riscv64 lp64d), `usr/<t>/usr/include/stdio.h` |
| 4 | `is_s4` | `cross-<t>/gcc` (suffix `-stage2`) | `${GUSE} ${USE} ${GUSE_DISABLE_STAGE_2}` = `-sanitize -vtv -objc -objc++ -objc-gc -vtv -sanitize` | `-u --newuse` | `usr/bin/<t>-gcc`, `<t>-g++`, `<t>-c++`; VDB as 1c |
| extra | after the block, always | `cross-<t>/gcc` (suffix `-extra`), only with `--ex-gcc` | `${GUSE} ${USE}` (full language set) | `-u --newuse` | `usr/bin/<t>-gfortran`, `-gccgo` etc. if enabled |
| extra | after the block, always | `cross-<t>/gdb`, only with `--ex-gdb` | `${DUSE} ${USE}` (empty) | `-u --newuse` | `usr/bin/<t>-gdb`; VDB `cross-<t>/gdb-<ver>/` |

`doemerge` (`crossdev:1836-1882`) does not put `USE=` on the `emerge` command
line: it calls `set_use` first, which rewrites that package's line in
`/etc/portage/package.use/cross-<tuple>`; the emerge is
`emerge ${atom} ${EOPTS}`. Each step logs to
`${PORT_LOGDIR}/cross-<tuple>-<step>.log` and `die_logs` exits 1 on failure.

The default `EOPTS` is `-u` (`EOPTS_DEF="${UOPTS}"`,
`EOPTS_UP="${EOPTS_DEF} -u"`, `EOPTS=${EOPTS_UP}`,
`crossdev:1884-1891`); `-P/--portage OPTS` is folded into `UOPTS` and so into
every step. Deliberately **no `--oneshot`** (the comment says not to use it
any more), `EMERGE_DEFAULT_OPTS="--quiet-build=n"`,
`FEATURES="${FEATURES} -stricter"`, `USE="${USE} -selinux"`.

For a target that is not `*-gnu*` or on a non-whitelisted arch, `GUSE` gains
`-sanitize`/`-vtv` and the mask files gain `cet` (`crossdev:484-595`); the
table above is the riscv64-linux-gnu case.

### 2.1 Overlay files (`crossdev:1424-1660`)

Written into `CROSSDEV_OVERLAY` (the repo discovered above, or `-oO`):

- `profiles/categories`: append `cross-<tuple>` if absent.
- `cross-<tuple>/<pn>`: symlinks to `<main-tree>/<cat>/<pn>` for `K K2 K3 L`
  and `B G D` (gdb is linked even without `--ex-gdb`).
- `metadata/layout.conf`: `# Autogenerated and managed by crossdev`, a
  "delete this line" comment, `masters = <masters>`, `repo-name = <name>`,
  and `use-manifests = true`/`thin-manifests = true` when a master uses thin
  manifests. An existing file without the tag is left alone.
- `profiles/repo_name` and `profiles/eapi` (`8`) when absent.
- `<configroot>/repos.conf/<name>.conf` (or `<name><N>.conf`) only when the
  overlay had no `repos.conf` entry: the tag, `[<name>]`, `location =`,
  `masters =`, `auto-sync = no`.

### 2.2 `/etc/portage` files (`crossdev:1367-1521,1668-1689`)

Per target, as directory entries under `${PORTAGE_CONFIGROOT}/etc/portage`:

- `package.accept_keywords/cross-<tuple>`: per package
  `<TARCH> ~<TARCH> -<HARCH> -~<HARCH>` (`[stable]` → `<TARCH>` only); an
  explicit version writes `-*` then `=<atom>-<ver> * ~* **`, plus a
  `>=<atom>-9999` mask unless the version is `9999`.
- `package.mask/cross-<tuple>`: `><atom>-<ver>` for an explicit version.
- `package.use/cross-<tuple>`: the per-step `USE` line, rewritten by
  `set_use` before each `doemerge`.
- `package.env/cross-<tuple>`: `<atom> cross-<tuple>/<pkg>.conf` (and
  `llvm.conf` for `--llvm`).
- `env/cross-<tuple>/<pkg>.conf`: `SYMLINK_LIB=no`,
  `COLLISION_IGNORE="... /usr/lib/debug/.build-id"`, `ABI`/
  `TARGET_ABI`/`TARGET_MULTILIB_ABIS`/`TARGET_DEFAULT_ABI`, and the
  `CFLAGS_*`, `CHOST_*`, `CTARGET_*`, `LDFLAGS_*`, `LIBDIR_*`, `ABI`,
  `MULTILIB_ABIS`, `DEFAULT_ABI` values from `multilib_env`.
- `profile/package.use.force/cross-<tuple>` and
  `profile/package.use.mask/cross-<tuple>`: the multilib/cet force/mask
  lines.

Also `etc/revdep-rebuild/05cross-<tuple>` (`SEARCH_DIRS_MASK=.../usr/<tuple>`),
the `emerge-wrapper` links under `/usr/<tuple>` and `/usr/bin`
(`<tuple>-emerge`, `<tuple>-ebuild`, `emerge-<tuple>`, …), and the sysroot
layout under `/usr/<tuple>` (`lib`, `usr/lib`, riscv `lib64/{lp64,lp64d}`,
`usr/lib64/...`, `lib32/...`; for riscv64 `lib64/<DEFAULT_ABI> -> .` and
`usr/lib64/<DEFAULT_ABI> -> .`; for riscv32 `-> ../lib`).

### 2.3 `--init-target`

`--init-target` sets `INIT_TARGET_ONLY=yes` (`crossdev:1081`); the whole
preflight and all of 2.1/2.2 still run, and `doemerge` returns before its
`emerge` (`crossdev:1845`). It is "write all config, overlay, sysroot layout
and osdir symlinks, build nothing".

### 2.4 `-C TUPLE` (`uninstall`, `crossdev:731-857`)

`-C|--clean` consumes the **next argument as the tuple** (`crossdev:1068`),
then `uninstall` runs in this order:

1. `setup_portage_vars`; refuse the host's own tuple(s) and exit 1
   (`crossdev:736-743`).
2. Remove `<overlay>/cross-<tuple>/` (the package links) and the
   `cross-<tuple>` line from `profiles/categories`; remove the whole overlay
   when `profiles/categories` is empty, `layout.conf` is crossdev-managed and
   only `layout.conf`+`categories` remain.
3. If the overlay is gone, scan `repos.conf` for the managed tag and the
   `[<name>]` section and remove that file.
4. Remove `package.{accept_keywords,env,mask,keywords,use}/cross-<tuple>`,
   `profile/package.use.{force,mask}/cross-<tuple>`, `env/cross-<tuple>/`,
   `etc/revdep-rebuild/05cross-<tuple>`, and the clang cross cfg for `--llvm`.
5. `emerge -q --rage-clean "cross-<tuple>/*"` (the packages are unmerged by
   emerge, not by hand).
6. Remove the known toolchain files: the `<tuple>-<tool>` list in
   `/usr/bin`, `/usr/<tuple>/{sys-include,usr}`, `<tuple>-{gcc,g++,cpp,…}`,
   `/etc/env.d/{binutils,gcc}/config-<tuple>`.
7. Remove `/var/db/pkg/cross-<tuple>` (rmdir) and the crossdev helper
   wrappers in `/usr/bin`.
8. Remove crossdev-managed `make.{conf,globals,profile}` symlinks under
   `/usr/<tuple>/etc[/portage]`, and any target copy under
   `/usr/share/crossdev/etc` whose md5 matches.
9. Remove the sysroot trees `/usr/lib/gcc{,-lib}/<tuple>` and `/usr/<tuple>`:
   try `rmdir` bottom-up first; when a directory survives, prompt `[y/N]`
   unless `-f/--force`, in which case `rm -rf`.

## 3. Diff against `plan()` (`crossdev.rs:395`) and `packages()` (`:360`)

Verdicts: **accept** (intentional, harmless), **align** (Task 3–6 must change
it, with the plan's owner decision), **record** (a real difference this plan
does not close; goes to the code note or a later item).

| # | Original | `plan()` / `packages()` today | Verdict |
|---|---|---|---|
| 1 | binutils at **s0**; headers+gcc1 at s1; kernel headers at s2; libc at s3; gcc2 at s4 | binutils+linux-headers at s1, gcc at s2, libc at s3, gcc again at s4 | **align** — owner question 5(a); Task 3 |
| 2 | libc-headers (headers-only, `--nodeps`) before gcc1, **only with `--with-headers`** | no libc-headers step at all | **align** — the step is added by decision 5(a); the "only with `--with-headers`" condition has no port flag (see §6, inconsistency 1) |
| 3 | kernel headers installed twice: `-quick` headers-only at s1 (with `--with-headers`), then headers-only at s2 | one `linux-headers` step at s1, plain emerge (no `USE=headers-only`) | **align** — Task 3/5 add the s2 headers-only step; the port must pass `USE=headers-only` |
| 4 | `EOPTS` default `-u`; `--buildpkg=n` per step; `--newuse` for gcc2/extras; no `--oneshot` | `emerge --oneshot <atom>` plus `-P` text and `--verbose`; no `-u`/`--newuse`/`--buildpkg=n` | **accept** — `--oneshot` keeps the world file clean and the plan drives each atom explicitly; Task 4 records the difference in the code note |
| 5 | per-step `USE` rewritten into `package.use` (stage1: `-cxx -openmp -zstd -zlib -fortran -go -jit …`; libc: `-libraries`; glibc: `static-libs`) | one `gcc -fortran -go -sanitize` line, nothing for libc/other packages | **align** — Task 5 must model `GUSE_DISABLE_STAGE_1/2`, `LUSE_DISABLE`, `static-libs`; otherwise stage1 tries `cxx`/`openmp` |
| 6 | `-C/--clean` takes the tuple as its value (`crossdev:1068`) | `-C`/`--clean` is a flag and exits 2 | **align** — Task 6 |
| 7 | `--nodeps` used only for the libc-headers step; explicitly avoided elsewhere (`crossdev:1884-1887`) | no `--nodeps` anywhere | **align** — Task 4 passes it only on the libc-headers step |
| 8 | `--init-target` writes all config/overlay/sysroot and emerges nothing | `--init-target` only forces stage 0; writes nothing without `--init-overlay` | **align** — Task 4 `write_config`; the name means the config action in the original |
| 9 | refuses `ROOT != /` (`crossdev:10-14`) | takes `--root`/`ROOT` | **accept** — owner question 1(a) deliberately changes this |
| 10 | overlay discovered from `repos.conf` (repo `cross-<tuple>`/`crossdev`, else first non-main), error when none | fixed default `/var/db/repos/crossdev`, repo name `crossdev` | **record** — a configured `crossdev` repo elsewhere is ignored; low risk, note it |
| 11 | `metadata/layout.conf` has the autogen tag, `repo-name`, masters, conditional thin-manifests; writes `profiles/eapi=8` | `masters = gentoo`, `thin-manifests = true`, no tag/`repo-name`/`eapi` | **record** — fine for the Gentoo main tree; add `repo-name`/`eapi` when the overlay skeleton is extended |
| 12 | `profiles/categories` always written | planned only, not written by `--init-overlay` | **align** — Task 4 `write_config` (Review Focus 6); without it Portage warns about the unknown category |
| 13 | package links for `K K2 K3 L B G D` (gdb linked even without `--ex-gdb`) | links for the packages `packages()` returns (gdb only with `--ex-gdb`) | **accept** — the gdb link without gdb being installed is not useful |
| 14 | `package.accept_keywords`: `<TARCH> ~<TARCH> -<HARCH> -~<HARCH>` | `cross-<t>/<pn> ~*` | **record** — `~*` is permissive and works, but it does not express the target arch or reject the host arch; revisit if a target package with only host keywords appears |
| 15 | explicit version: `-*` + `=atom-ver * ~* **` + `>=atom-9999` mask | `=cat/pn-ver*` + `>cat/pn-ver` mask | **record** — the port also refuses version operators (`>=`, `<`) that the original accepts; the selectors this plan needs are plain versions |
| 16 | `--ex-gcc` = a third gcc pass (`gcc-extra`) with the full `GUSE` | `--ex-gcc` only drops the `-fortran -go -sanitize` use line | **align** — this is the code note's UNSURE; Task 5 should add the `gcc-extra` step |
| 17 | `--ex-gdb` = extra gdb step after s4 with `DUSE` | gdb in `packages()` at stage 4 | **accept** — same effect; keep it after gcc2 in the step order |
| 18 | `--show-target-cfg` prints `arch=`, `target=`, `category=`, `<pkg>_category=`, `<pkg>_pn=`, `crosspkgs=`, `extrapkgs=` | prints `CTARGET`, `CATEGORY`, `CPU`, `ARCH`, `LIBC`, `KERNEL_HEADERS`, `BINUTILS`, `GCC`, `LIBC_PACKAGE`, `OVERLAY` | **record** — the code note's UNSURE is settled: the key names differ; no consumer in this plan depends on them |
| 19 | `-S/--stable` changes the version selector to stable (`[stable]` keywords) | `-S` skips `package.accept_keywords` entirely | **record** — different meaning; `-S` should write the stable keywords instead of omitting the file |
| 20 | `-P/--portage OPTS` goes into every `EOPTS` | copied into the printed `emerge` lines | **accept** — same intent |
| 21 | bare `arch-vendor-linux` (no libc) dies at s3 "unknown libc" (`crossdev:2026`) | parsed as glibc | **accept** — more permissive; no harm for the plan's tuples |
| 22 | arch table: x86 family, arm/armeb/aarch64, hppa, ia64, loongarch64, m68k, mips*, or1k, powerpc*, riscv*, sparc*, s390*, sh*, x86_64, plus special targets (avr, bfin, h8300, mingw64, mmix, msp430, nds32, nios2, xc16x, spu/ppu) and softfloat vendors | subset: x86, arm, arm64, alpha, ia64, m68k, s390, sparc, ppc, ppc64, riscv, loong, hppa, mips, sh, x86_64 (no or1k, avr, nios2, …) | **record** — out of scope; the plan's target is riscv64 |
| 23 | host-tuple refusal for install and uninstall | no host-tuple check | **record** — Task 6 adds it for `--clean`; `--execute` should also refuse the host tuple |
| 24 | writes `SYMLINK_LIB=no` in the per-package env conf | not modelled | **align** — Task 4/5 must write it, or glibc creates `lib`-style symlinks in the sysroot |
| 25 | creates the sysroot dirs + riscv osdir symlinks in the preflight | neither the plan nor `init_overlay` creates them | **align** — Task 5 (see bug 3) |
| 26 | writes `revdep-rebuild`, `emerge-wrapper` links, `/usr/bin/<tuple>-{emerge,ebuild,fix-root,pkg-config}` | none | **record** — not needed for a direct `<root>/usr/bin/<tuple>-gcc` test; a later item if the wrappers are wanted |
| 27 | `--init-target` writes the per-target user settings read at `1205-1217` | no `--init-target` config file handling | **record** — no owner ask; note it |

## 4. The three `crossdev-target.md` bugs

The three bugs in its header (lines 4-8) are from `em` (portage-cli), not from
portuale: the brush `export +=` append, `em`'s prefix-only wrong `ESYSROOT`
for `cross-*`, and the missing `lib64/<abi> -> .` osdir symlink. Each was
checked against portuale without touching the live root.

### Bug 1 — `export +=` append in the embedded brush: **not reproduced**

Raw: [`bug1-export-append-brush.out`](bug1-export-append-brush.out) and
[`bug1-export-append-bash.out`](bug1-export-append-bash.out).

```
$ PORTAGE_TMPDIR=/var/tmp/opencode/880-s0/tmp portuale ebuild --shell brush \
    .../repo/dev-libs/probe/probe-1.ebuild clean compile
>>> Source compiled.
exit=0
X=[-O3 -pipe -Wno-foo]
```

The probe does `X="-O3 -pipe"; export X+=" -Wno-foo"` and dies unless the
result is `-O3 -pipe -Wno-foo`; brush keeps the prior value, same as bash.
The pinned brush already honours the append on the parsed-`Assignment`
branch (`brush-builtins/src/export.rs:148`, `assignment.append`), so the
`em` fix is present in portuale's pin. No backlog item.

### Bug 2 — `ESYSROOT` for `cross-*`: **not reproduced as written**

Raw: [`bug2-cross-env-brush.out`](bug2-cross-env-brush.out),
[`portage-cross-env.out`](portage-cross-env.out),
[`portage-cross-env-root.out`](portage-cross-env-root.out),
[`portuale-cross-env-root.out`](portuale-cross-env-root.out).

A `cross-riscv64-unknown-linux-gnu/gcc` build gets `SYSROOT=""` and
`ESYSROOT=""` in `src_*` phases:

- portuale: `crates/portuale/src/ebuild_phases/phase_env.rs:544-553` pushes
  `SYSROOT=""`, and `ESYSROOT=""` for setup/`src_*` only; nothing derives
  either from `CATEGORY` (the whole tree has 27 hits for `SYSROOT`, none a
  category rule), and `EPREFIX` is always `""` (`phase_env.rs:91,184`).
  `crates/portage-repo/src/env_roots.rs` only supplies `ROOT`/
  `PORTAGE_CONFIGROOT` from the environment (lines 5-15) and has no
  `SYSROOT`.
- Real Portage 3.0.83 `ebuild` on the same ebuild exports exactly the same
  pair, both with `ROOT` unset and with `ROOT=/var/tmp/.../fakeroot`. Portage
  keeps `SYSROOT=/` internally but the `EAPI 7+` export strips `/` to `""`
  (`SYSROOT` is in the always-stripped set), so the observable value matches.

The `em` bug was that `em`, running in a non-empty prefix, computed
`ESYSROOT = SYSROOT+EPREFIX` and so passed the wrong non-empty
`--with-build-sysroot`. Portuale has no prefix model (`phase_env.rs:91`), so
it cannot produce that wrong value. Verdict: no portuale bug, no STOP item.
Concern to carry to Task 9: a cross build in a prefix (or one that needs a
non-empty `--with-build-sysroot`) is not supported at all; that is a feature
gap, not this bug.

### Bug 3 — `lib64/<abi> -> .` compat symlink: **not created by the merge or the plan**

Raw: [`bug3-symlink-search.out`](bug3-symlink-search.out).

`grep -rn "lib64\|osdir\|DEFAULT_ABI" crates/portuale/src/ebuild_merge
crates/portuale/src/ebuild_phases` finds nothing outside tests: the merge
copy (`ebuild_merge/mod.rs`'s `${D}` tree walk) only reproduces the image.
`crates/sestante/src/applets/crossdev.rs` creates symlinks only for the
overlay links (`:671`); `plan()` has no such step. So neither creates
`<root>/usr/<tuple>/lib64/<abi> -> .` or `.../usr/lib64/<abi> -> .`.

The original crossdev does create them, in its pre-emerge setup
(`crossdev:1763-1783`), not in the merge and not in gcc/glibc. Portuale has no
crossdev setup code of its own; the plan assigns the creation to sestante
(Task 5: "if Task 1 found that portuale does not create the … symlink,
sestante creates it after the libc step"), so this is **not** a portuale
backlog item and not a STOP. Task 5 should create both links (riscv64) or the
`../lib` form (riscv32); the original creates them before the first emerge,
which also works because the link target is the directory itself.

## 5. Verdict summary

| Bug | In portuale? | Action |
|---|---|---|
| brush `export +=` | no (pinned brush honours append) | none |
| wrong non-empty `ESYSROOT` for `cross-*` | no (no prefix model; `""` matches Portage) | Task 9 watches a prefix build |
| `lib64/<abi> -> .` | absent by design | Task 5 creates it in sestante |

No backlog item was filed and the Task 1 STOP rule does not fire, so the plan
continues to Task 2. The brief's blanket "any of the three → file an item" is
resolved against the plan's explicit assignment of bug 3 to Task 5 (and bug 2
is not a portuale bug).

## 6. UNSURE points of the code note, settled

- "the real tool executes by default; ours plans by default" — **yes**: every
  run merges unless `--init-target` is given.
- "the real `-s0..-s4` meaning" — **settled** in §2: s0 binutils, s1
  headers+gcc1, s2 kernel headers, s3 libc, s4 gcc2. The port's current
  numbering is off by one and missed the libc-headers and s2 headers steps
  (owner 5(a), Task 3).
- "`--ex-gcc` meaning" — **settled**: an extra full-language gcc pass
  (`gcc-extra`), not a `USE`-line toggle. The port's meaning is wrong
  (row 16).
- "`-oO` spelling" — **settled**: `-oO|--ov-output DIR` (`crossdev:1071`);
  the port's `-O/--ov-output` also accepts `-oO` via the short bundle.
- "linux without an abi is glibc" — **no**: the original leaves `LPKG=[none]`
  and dies "unknown libc" at s3 (`crossdev:2026`); only `*-linux*gnu*` is
  glibc. The port's guess is more permissive (row 21).
- "the real arch table is longer" — **yes** (row 22), plus special targets and
  softfloat vendors.
- "the real `--show-target-cfg` prints other keys" — **yes** (row 18).
- "the exact lines the real tool writes" — recorded in §2.1/2.2.
- "`--init-overlay` writes only the skeleton; categories/repos.conf/config are
  planned only" — **confirmed** for the port; the original writes all of
  them. The "Portage may warn about the unknown category" risk is real until
  Task 4 writes `profiles/categories` (Review Focus 6).

## 7. `crossdev-stages` behaviours worth keeping

Recorded only (owner question 3(a): not in this plan; Task 8 for the spec):

- **Rootless sandbox**: build the toolchain in a user-namespace sandbox so no
  root is needed and files stay user-owned; a later item, not this plan.
- **`board.conf`**: a per-board toolchain spec file (target, binutils, gcc,
  libc, kernel, gdb, stage). This is the shape of Task 8's `--spec`; read its
  behaviour only (GPL-2.0, and it is not in `3rdparty/`).

## 8. Doc/code inconsistencies found

1. The plan and brief say the original's s1 always includes kernel headers
   (headers-only), libc headers (headers-only, `--nodeps`) and gcc stage 1.
   The script gates both header steps of s1 on `with_headers`
   (`crossdev:1960-1976`), and `WITH_DEF_HEADERS="no"` since 2019
   (`crossdev:990-996,1122-1125`). So the **default** `-s4` run has no libc
   headers at all and installs kernel headers only at s2. The owner's
   decision 5(a) still adds the step; the premise in `09.880...:21` and
   Task 3 is conditional, not unconditional.
2. The brief says `3rdparty/portage-cli/todo/crossdev-target.md` is in the
   worktree; it is not (`3rdparty/*/` is gitignored, `.gitignore:31-33`).
   Read from the main checkout.
3. The plan's Task 4 `verify` defaults (`<root>/usr/bin/<tuple>-ld`,
   `<root>/usr/<tuple>/usr/include/linux/version.h`,
   `<root>/usr/<tuple>/usr/include/stdio.h`) are consistent with the
   script's sysroot layout (`crossdev:1703-1790`); no correction needed, but
   they are not yet proven by a build (Task 9).
4. The plan's `Architecture` says portuale's `--root`/`--sysroot` options are
   not implemented; unchanged, and this note does not rely on them (the
   probe used `ROOT` in the environment, which `env_roots.rs` reads).
5. `crossdev.rs`'s `--init-target` is documented in the code note as "plan
   for stage 0", while the original's `--init-target` is the config-writing
   action. Follow the code's meaning for now; Task 4 changes the behaviour
   (row 8).
6. The brief says `cargo fmt --check` is the only check because the evidence
   note is the only tracked file — true here: no Rust file changed.

## 9. What this hands to Tasks 3–6

- Task 3: stage numbers and the libc-headers step per §2; keep the s1
  `--with-headers` condition in the code note as a decided difference if the
  port always writes it.
- Task 4: write `profiles/categories`, `repos.conf/crossdev.conf`,
  `package.{accept_keywords,use,mask,env}`, `env/cross-<t>/*.conf` (with
  `SYMLINK_LIB=no`), and `metadata/layout.conf` (`repo-name`, `profiles/eapi`)
  under the root before the first emerge; pass `--nodeps` only to the
  libc-headers step.
- Task 5: per-step `USE` (`GUSE_DISABLE_STAGE_1/2`, `LUSE_DISABLE`,
  `static-libs`), kernel headers twice (or a decided simplification), the
  `gcc-extra` step for `--ex-gcc`, and the sysroot dirs + `lib64/<abi>` osdir
  symlinks.
- Task 6: `-C TUPLE`, the removal order of §2.4, the host-tuple refusal, and
  `emerge --unmerge` per atom (the original uses `emerge --rage-clean`).
- Task 9: the real run is the first proof of the `verify` paths, the sysroot
  layout, and whether an empty `ESYSROOT` is enough for `toolchain.eclass`'s
  `--with-build-sysroot` check.

## Task 9 result (2026-12-13)

The real run is done: `LLM/evidence/09.880/t9-run.md`, section "Re-run from an empty root". Verdicts on the open points above:

- The `verify` paths, the sysroot layout and the `lib64/<abi>` links hold on a real build: `--check` is all `ok`.
- An empty-prefix `ESYSROOT` from `package.env` is enough: glibc gets `--with-headers` inside the root and `--host=riscv64-unknown-linux-gnu`.
- Write-site review of the whole diff: every write site calls `inside` on its directory before touching it; the last two found
  (`link_tools_into_target_bin`, `relink_absolute_tools`) were fixed with a red test, see the code note "Write sites, tool links".
- Left over: the rootless sandbox idea of `crossdev-stages` (owner question 3), a build as a normal user, tuples other than riscv64.
