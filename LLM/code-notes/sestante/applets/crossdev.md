# crates/sestante/src/applets/crossdev/mod.rs
Files: `mod.rs` (dispatch, options, constants), `tuple.rs` (`Libc`, `Target`, `gentoo_arch`, `parse_tuple`), `plan.rs` (`Step`, `Opts`, `packages`, `atom`, `plan`, `render`, `show_cfg`), `overlay.rs` (`init_overlay`, `inside`, `write_new`).
`crossdev`: validates a target tuple and plans a cross toolchain. Owner decision 2026-11-30: in scope, low priority, start with target validation and overlay set-up planning (dry run). crossdev is not installed on this host; the behaviour below was read from the `sys-devel/crossdev-20260623` script (read-only, recorded in `LLM/evidence/09.880/crossdev-findings.md`) and is our own implementation. Points marked UNSURE remain to be checked against the script or a real build.

## fn run
- Never builds, never fetches, never runs `emerge`. The default output is the plan. `-C`/`--clean` and `--execute` (our flag, to ask for a build) exit 2 with "not done". Exit 0 plan or finished `--init-overlay`, 1 an I/O failure while writing the overlay, 2 usage or refusal.
- Options: `-t/--target TUPLE` (required), `-S`, `-v`, `-P/--portage OPTS` (copied into the printed `emerge` lines), `-s0..-s4` and `--stage0..4` (default 4; `-s` alone is an error), `--init-target` (config and overlay only, no emerge steps; the original writes all config and builds nothing — Task 4), `--show-target-cfg`, `--ex-gcc`, `--ex-gdb`, `--binutils/--gcc/--libc/--kernel/--gdb VER` (`latest` means no selector), `-O/--ov-output DIR` (an absolute in-system path, default `/var/db/repos/crossdev`; `-oO DIR` also parses), `--init-overlay`. Anything else exits 2.
- `--json`: one object per step: `kind` (`overlay-file`, `overlay-link`, `config`, `emerge`), `stage` (emerge only), `path`, `text`. `--init-overlay` adds `{"kind":"init","result":"wrote|kept|linked","path"}` objects.
- The original builds by default; ours plans by default (a decided difference; Task 4 adds `--execute`).
- Stages follow the original: s0 binutils; s1 kernel headers (headers-only), libc headers (headers-only, `--nodeps`) and gcc stage 1; s2 kernel headers again; s3 libc; s4 final gcc (+ gdb with `--ex-gdb`).
- `--ex-gcc` in the original is a third gcc pass with the full `GUSE`; ours only drops the `-fortran -go -sanitize` USE line until Task 5.
- `-oO|--ov-output DIR` is the original's spelling; ours accepts `-O` and `-oO`.

## fn parse_tuple
- `arch-vendor-os[-libc]`, also `arch-linux-abi` and `arch-elf`. Lower-case words of `[a-z0-9_.]` only. Linux with a `gnu*` abi is glibc, `musl*` musl, `uclibc*` uclibc (`sys-libs/uclibc-ng`); linux without an abi is glibc (UNSURE). `elf`, `eabi`, `none`, `newlib` are bare metal with newlib and no kernel headers. Other OS words (mingw32, darwin, ...) exit 2: not supported.
- ARCH map: x86_64 amd64; i386..i686 x86; aarch64(_be) arm64; arm* arm; riscv32/64 riscv; powerpc(le) ppc; powerpc64(le) ppc64; mips* mips; s390/s390x s390; sparc/sparc64 sparc; hppa* hppa; sh* sh; alpha, ia64, m68k, loongarch64 (loong). UNSURE: the real tool's table is longer (e.g. openrisc, microblaze, nios2, avr) and may spell arm64/loong differently.
- No libc/arch compatibility check (musl on ia64, glibc with newlib-only archs, ...).

## fn show_cfg
`KEY=value` lines (or one JSON object): CTARGET, CATEGORY (`cross-<tuple>`), CPU, ARCH, LIBC, KERNEL_HEADERS (empty for bare metal), BINUTILS, GCC, LIBC_PACKAGE, OVERLAY. UNSURE: the real `--show-target-cfg` prints other keys (arch, flags, ...); the key names here are ours. Version selectors are not shown here.

## fn plan
- `packages()` is the package set (overlay links, keywords, masks, `--clean` atoms); the emerges are listed explicitly in `plan()` so the kernel and libc headers can appear at two stages without a second overlay link or a second keyword line. `--init-target` keeps the overlay/config steps and stops before the emerges.
- Overlay (`<root>` omitted): `metadata/layout.conf` (`masters = gentoo`, `thin-manifests = true`), `profiles/repo_name` (`crossdev`), `profiles/categories` (planned only), links `cross-<t>/<pn>` to `/var/db/repos/gentoo/<cat>/<pn>` (absolute in-system target), and `/etc/portage/repos.conf/crossdev.conf` (planned only).
- Config under `/etc/portage`, one file per target in `package.use`, `package.mask`, `package.accept_keywords`, named `cross-<t>`. UNSURE: the exact lines the real tool writes. Ours: use `cross-<t>/gcc -fortran -go -sanitize` (not with `--ex-gcc`); accept_keywords `cross-<t>/<pn> ~*` for each package unless `-S`; mask `>cross-<t>/<pn>-VER` for each version selector. The main tree is assumed at `/var/db/repos/gentoo` (not read from `repos.conf`), and a plain-file `package.use` (not a directory) is not handled.
- The emerges follow the original's stages: s0 binutils; s1 the kernel headers, the libc headers with `USE=headers-only` and `--nodeps`, and gcc stage 1 ("C compiler only, no libc yet"); s2 the kernel headers again; s3 the libc ("the C library"); s4 the final gcc ("final compiler with the libc"), then gdb with `--ex-gdb`. A bare-metal target has no kernel- or libc-headers step.
- Decided difference (owner question 5(a)): the original gates the s1 kernel- and libc-headers steps on `--with-headers`, off by default since 2019; the port always prints them. The s2 kernel headers and gcc stage 1 are unconditional in the original, as here.
- The s1 and s2 kernel-headers steps print a plain emerge for now; their `USE=headers-only` text and the per-step `USE`/`EOPTS` model are Task 5's.
- A version selector `VER` becomes the atom `=cross-<t>/<pn>-VER*`; the original writes `=<atom>-<ver>` (finding row 15 records the extra `*`).

## fn init_overlay
Step-8 review of the write sites (AGENTS.md rule 8):
- Only with `--init-overlay`; plan mode writes nothing (tested by a before/after snapshot). Writes only under `<root>/<overlay dir>`: `metadata/layout.conf` and `profiles/repo_name` through `write_new` (temp file `*.crossdev-tmp` made with `create_new`, one rename, removed on failure), and symlinks `cross-<t>/<pn>` (a symlink creation is one atomic step). `create_dir_all` for `metadata`, `profiles` and `cross-<t>`.
- Preflight before the first write, any problem exits 2 with nothing written: the deepest existing part of each directory must canonicalise inside the canonical root (a link that leaves it is refused); every link source must exist under `<root>/var/db/repos/gentoo`; an existing link must already have the expected target; a non-link at a link path, a directory at a file path, or a `repo_name` that differs from `crossdev` is refused. Existing files and right links are kept ("kept").
- Not written: `profiles/categories`, `repos.conf/crossdev.conf`, the `/etc/portage` config (owner scope for this slice: skeleton only). Without `categories` Portage may warn about the unknown category: UNSURE, check before extending.
- Not covered: a race between the preflight and the writes (a link swapped in between). Not in the merge path, no VDB lock, no glibc+bash gate.
