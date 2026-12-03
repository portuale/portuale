# 02.955 S0 — Portage's and portuale's `PKGUSE`, captured

Premise under test: a source-built package gets `build-info/PKGUSE`
(and so `/var/db/pkg/<cpv>/PKGUSE`, plus the binpkg metadata) holding the
user `package.use` tokens that matched it. S0 pins Portage's exact token
text and order; portuale (main `2da5f278`, frozen binary, see Provenance)
is the "before".

## Scratch setup (shared `fixtures/` tree untouched)

- `$S` = `/var/tmp/opencode/955a` (removed after the capture).
- `$S/pg`, `$S/pt`: full copies (`cp -a`) of the pmtest `fixtures/` tree,
  used as **both** `PORTAGE_CONFIGROOT` and `ROOT` (the same pairing the
  contract suite's `fixture_env` uses). `var/db/pkg` emptied,
  `var/lib/portage/world` truncated to empty in both copies.
- All runs with CWD set to the respective copy (the copied
  `etc/portage/repos.conf` uses relative `location = repo`, which Portage
  resolves against CWD).
- One scratch ebuild, identical in both copies,
  `repo/app-misc/s0pkg/s0pkg-1.ebuild` (+ `Manifest`, generated with host
  `ebuild ... manifest`, rc 0, synced `pg` → `pt`):

```ebuild
EAPI=8
DESCRIPTION="S0 scratch package: PKGUSE capture (backlog #955)"
SLOT="1"
KEYWORDS="amd64"
IUSE="aflag beta gamma delta python_targets_python3_13"
S="${WORKDIR}"

src_compile() { :; }

src_install() {
	dodir /usr/share/s0pkg
	echo "s0pkg payload" > "${ED}/usr/share/s0pkg/payload.txt" || die
}
```

- Six lines appended to `etc/portage/package.use` in both copies
  (file is otherwise the committed fixture content):

```
app-misc/s0pkg aflag
app-misc/s0pkg -beta
app-misc/s0pkg:1 gamma
app-misc/s0pkg PYTHON_TARGETS: python3_13
*/* delta
app-misc/nomatchpkg aflag
```

- The plain flag was first `alpha`; after the first Portage build it was
  renamed to `aflag` because `alpha` is a Gentoo ARCH name
  (`PORTAGE_ARCHLIST` entry 1) and gentoolkit's `filter_flags`
  (`flag.py`) strips arch names from the IUSE side, so `+alpha` can never
  appear in the `enalyze analyze pkguse` report even though `PKGUSE`
  records it. Same rename in both copies, re-manifested, Portage side
  rebuilt from a manually emptied VDB (see Commands). No fetch was ever
  needed (`SRC_URI=""`), so no distfiles mirror was used.

## Portage result (root `$S/pg`)

`emerge --oneshot --buildpkg app-misc/s0pkg`, rc 0.

`var/db/pkg/app-misc/s0pkg-1/PKGUSE`, verbatim (36 bytes + newline):

```
aflag -beta python_targets_python3_13 gamma
```

- The `-beta` token is kept verbatim (with the minus).
- The `PYTHON_TARGETS: python3_13` line is recorded **expanded** as
  `python_targets_python3_13`, not as raw `package.use` text.
- The slot-atom token `gamma` sorts **after** the USE_EXPAND token even
  though the `app-misc/s0pkg:1 gamma` line precedes the `PYTHON_TARGETS`
  line in `package.use`. S1 reproduces this order as-is.
- The `*/* delta` line contributes nothing here (Portage folds it into
  global USE); the non-matching `app-misc/nomatchpkg` line nothing.
- No `build-info/` subdirectory exists in Portage's VDB entry; `PKGUSE`
  is a top-level VDB file alongside `USE` etc.

Context from the same VDB entry, verbatim:

```
USE: aflag delta elibc_glibc gamma python_targets_python3_13
IUSE_EFFECTIVE: aflag beta delta elibc_glibc elibc_musl gamma python_targets_python3_13
```

`enalyze analyze -v pkguse` on the Portage root, rc 0 (stderr is only the
pre-existing missing-`masters`/`repo_name` warnings the fixture repos
always emit; the quiet form is the same table minus the `cat/pkg-ver`
column):

```
 Flag                                 System  #pkgs   cat/pkg-ver
+aflag .............................. .......     1 app-misc/s0pkg-1
-delta .............................. .......     1 app-misc/s0pkg-1
+gamma .............................. .......     1 app-misc/s0pkg-1
+python_targets_python3_13 .......... .......     1 app-misc/s0pkg-1
===================================================
Total number of flags in report = 4
Total number of installed ebuilds = 1
```

Portage binpkg `pkgdir/app-misc/s0pkg-1.gpkg.tar` **carries** the file:
`metadata/PKGUSE` is byte-identical to the VDB `PKGUSE` above, and
`metadata/USE` is byte-identical to the VDB `USE` above.

## portuale result (root `$S/pt`, frozen binary)

`portuale emerge --oneshot --buildpkg app-misc/s0pkg`, rc 0.
`USE` in the VDB entry is byte-identical to Portage's
(`aflag delta elibc_glibc gamma python_targets_python3_13`).

`var/db/pkg/app-misc/s0pkg-1/PKGUSE`: **absent** (no such file; the VDB
dir holds `BINPKGMD5 BUILD_TIME CATEGORY CONTENTS COUNTER DEFINED_PHASES
DESCRIPTION EAPI FEATURES IUSE IUSE_EFFECTIVE KEYWORDS PF REPO_REVISIONS
SIZE SLOT USE environment.bz2 metadata repository s0pkg-1.ebuild` — no
`PKGUSE`, no `build-info/` subdir). `find` for `PKGUSE` under the whole
VDB entry and under the build dir returns nothing.

`enalyze analyze -v pkguse` on the portuale root, rc 0 (same benign
stderr warnings):

```
 Flag                                 System  #pkgs   cat/pkg-ver
-delta .............................. .......     1 app-misc/s0pkg-1
===================================================
Total number of flags in report = 1
Total number of installed ebuilds = 1
```

Only the `-delta` row (a system-USE default absent from the empty
per-package record) survives. The three `+` rows Portage reports are
missing — the backlog premise holds.

portuale's own binpkg `pkgdir/app-misc/s0pkg-1.gpkg.tar` carries **no**
`PKGUSE` member (`metadata/USE` matches Portage's byte-for-byte).

## Standalone `portuale ebuild <file> install`

`portuale ebuild $S/pt/repo/app-misc/s0pkg/s0pkg-1.ebuild install`,
rc 0. `build-info/` is written (15 members:
`BUILD_TIME CATEGORY DEFINED_PHASES DESCRIPTION EAPI FEATURES IUSE
KEYWORDS PF SIZE SLOT USE environment.bz2 repository s0pkg-1.ebuild`)
with **no `PKGUSE`** member. `find` for `PKGUSE` under the whole
`tmp-sa/portage/app-misc/s0pkg-1/` tree returns nothing.

## What this decides for S1

- Expected file text: `aflag -beta python_targets_python3_13 gamma`
  (that order).
- portuale writes no `PKGUSE` on any of the three paths (merge VDB,
  merge binpkg, standalone `build-info`), so no narrowing is needed.
- No residue found; no new backlog number proposed (scan 2026-12-02:
  max in use across `LLM/backlog-tasks.md` + `LLM/backlog-tasks-sestante.md`
  is 956, next free 957).

## Provenance

- portuale binary: `/home/vivo/repo/PORTUALE/portuale/target/release/portuale`,
  mtime `2026-12-02 20:08:26`, main-checkout `git rev-parse HEAD` =
  `2da5f27876a7528aee8f75ce867b566c6770ee43` (tree clean), used for every
  portuale run in this capture. Nothing was built in the worktree.
- Host Portage: `Portage 3.0.83 (python 3.14.10-final-0, ...)`.
- gentoolkit installed: `command -v enalyze` = `/usr/bin/enalyze`.
