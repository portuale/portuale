# crates/sestante/src/applets/qpkg.rs
Both halves of portage-utils `qpkg`: the binary packages in `$PKGDIR`, which nothing needs (`-c`/`-E`), and building one (or `world`) from the installed files through portuale's `quickpkg` build.
## fn run
Routes the two halves. `-c`, `-E` and `-l` keep the read/delete path in `go`; anything else with atoms is the build half (`BuildOpts` + `build`), and `-p` there prints the plan rows only. A build with no atom is the usage error. `-h`/`-V` and the unknown-option scan stay in front, so `-V` answers with the sestante banner like every applet.
## fn go
`-c -p`: binpkgs whose `cat/pf` is not installed; `-E -p`: not in any
repository; same ` [ N KiB ] cat/pf` rows and total line as the original.
`-c`/`-E` without `-p` delete only the file each listed package was found as,
only a plain file or symlink below the packages directory (a PATH leaving it is
an error), and the `Packages` index is not rewritten (the original does not
either). `--json` rows of `-c`/`-E` gain `removed`.

## struct BuildOpts
What the build half takes from the front end: the resolved `pkgdir`, the two
`CONFIG_PROTECT` modes (`--include-config`, `--include-unmodified-config`),
`umask` (Portage's `quickpkg` defaults to `0077`; `qpkg` passes `None`) and
`pretend`.

## fn build
One build for both front ends. `select` picks the atoms (or every installed
package for `world`); nothing matched is `<arg>` reported and rc 1 with no
`$PKGDIR` created. Otherwise `$PKGDIR` is created and its write access checked
before any package is built (`writable_pkgdir`, message shaped like
`qpkg.c:338-343`: `<dir>: <strerror>`). Each selected package then goes through
`portuale::quickpkg_from_vdb` with `PackageOptions` from
`package_options_from_env` (format, compressor, signing and features resolved
from the `--root` config chain), a scratch ebuild tree and `PORTAGE_TMPDIR`
both under `--root`, so a `--root` run writes nothing outside it.
`CONFIG_PROTECT`/`CONFIG_PROTECT_MASK` come from the resolved config;
`--include-config` passes no protection at all, and
`--include-unmodified-config` adds the protected `obj` entries whose recorded
md5 still matches to the mask (`unmodified_protected`), which keeps them in the
image while a modified file stays excluded. The actual exclusion remains
portuale's `is_protected`; the local copy of the prefix rule only chooses that
mask.

Rows follow the original: ` - CAT/PF: N KiB` for each archive written and one
` * Packages can be found in PKGDIR` at the end. `pretend` prints the
` - CAT/PF:` plan rows and the same closing line, writes nothing. A package
whose build fails is reported as `CAT/PF: <error>` and skipped; the other
selected packages still build. `Ok(None)` (an archive already there, which
`quickpkg_from_vdb` leaves alone) counts as success without a row. Exit is 0
when everything selected was built and no argument was unmatched, 1 when an
atom matched nothing (even after building the others; backlog #1358) or a
package failed, 2 when the database or `$PKGDIR` cannot be used.

## fn select
Atom order, as the original iterates its arguments; `world` selects every
installed package and ignores the rest (`qpkg.c:416-421`). Matching is the
shared `pkgmatch::matches`, the same as `-p` used before.

## quickpkg front end (`crates/sestante/src/applets/quickpkg.rs`)
Portage's `bin/quickpkg` command line over the same `build` (D7): `PKGDIR`
from the config chain (no `-P`), `--include-config`, `--include-unmodified-config`,
`--umask` (default `0077`), `--ignore-default-opts` and
`QUICKPKG_DEFAULT_OPTS` (calling env over `make.conf`; command line wins).
`--help`/`--version` answer as everywhere; an invalid `y`/`n` choice, a bad
octal `--umask`, no atom and an unknown option are usage errors (rc 2).

`expand_sets` expands every `@set` argument before `build` (backlog #1348):
`@world` is `@profile` + `@selected` + `@system`, `@selected` is the world
file plus the sets in `world_sets`, `@installed` is every installed package
as `cat/pkg:slot`, `@preserved-rebuild` comes from the preserved-libs
registry, and any other `@name` is read from `etc/portage/sets/<name>`
(following nested `@sets` once). It reads the same root-scoped profile and
world files the front end already uses. A set with no definition or no
members is left as typed, so `build` reports it unmatched and returns 1.
Portage: bin/quickpkg, quickpkg_set; _sets/__init__.py, files.py.

## fn binpkgs
Uses `crate::binpkgs::read` (one reader shared with `qwhich`, `qlist -k` and
`equery list -b`), which wraps `portage_binpkg::populate_local_pkgdir` (the
`Packages` index, then the directory scan), so gpkg and xpak both work; the
original only sees `.tbz2` names. A missing SLOT is read as `0`. `pkgdir` is
the shared `crate::binpkgs::pkgdir(common, -P value)`.

## Deliberate differences
- `-l/--list [atom]` is an addition: plain list of binpkgs, `--json` rows.
- Atoms match by substring like the other applets (`pkgmatch::matches`).
- PKGDIR comes from make.conf via `profile_config`, below `--root`.
- On an empty `--root` the original prints nothing (no vdb); this lists all.
- Building is Portage-`quickpkg`-faithful (D7), not portage-utils-faithful:
  the `Packages` index is written, `CONFIG_PROTECT` files are excluded by
  default, and `BINPKG_FORMAT`/`BINPKG_COMPRESS` choose xpak or gpkg. The
  original always writes a plain `.tbz2` and no index
  (`qpkg.c:238-295`), so its binpkg is invisible to `emerge -k` until
  something else indexes it.
- A missing installed file is reported (`Missing file from local system:
  "<path>"`) and skipped, and the rest of the package is still written
  (backlog #1345, #1347; Portage's `gpkg._quickpkg` / `tar_contents`); the
  original's `tar` drops the missing file without a word and still writes
  the archive (`qpkg.c:238-243`, host probe 2026-12-03).
- The build's diagnostics come from the shared `build` and carry no `qpkg:`
  program prefix; option errors still do. The original prefixes `errp`/
  `warn` with the program name.
- `quickpkg` prints the same ` - CAT/PF: N KiB` build rows as `qpkg` (it is the
  same build); Portage's own `Building package for ...`/`Packages now in ...`
  rows are not reproduced.

## Plan `#879`: `qpkg ATOM` / `quickpkg` / `qmerge` — proposed 2026-12-01, planning only

**The build slice is implemented** (`qpkg ATOM`/`world` and the `quickpkg`
front end, D7) -- see `## fn build` above; the `qmerge` slices below are still
planning only. This section remains the source text for the
qpkg/qmerge part of `09.879-*.opus.md` (the closer assembles the plan). Two
of the three forms write **outside** the live root and need no merge gate
(`qpkg ATOM`/`quickpkg` write only `$PKGDIR`); `qmerge` writes the live root
and the VDB through portuale's merge code, so every `qmerge` slice is
owner-gated (`#859`) and carries the `AGENTS.md` step-8 merge-path gate.

Grounding: portage-utils 0.97.1 source read in full (`qpkg.c`, `qmerge.c`,
`applets.h`, `man/qpkg.1`, `man/qmerge.1`) at
`/tmp/opencode/pu0971/portage-utils-0.97.1`, plus probes of the host's
`/usr/bin/qpkg`/`/usr/bin/qmerge` (0.97.1) on a throwaway `--root` under
`/tmp` (§4). Portuale side: this tree at `421ee774`.

### 1. The three names are two features

- `quickpkg` is not a program of its own in portage-utils: `applets.h:110-111`
  maps the applet name `uickpkg` onto `qpkg_main`, and the dispatcher strips a
  leading `q` from the invoked name before matching (`q.c:45-67`, which is why
  the alias is declared without it), so `quickpkg atom` **is** `qpkg atom`.
  The package installs only `q` plus `qX` symlinks (0.97.1's `CONTENTS`), so
  `quickpkg` on this host is **Portage's Python `bin/quickpkg`**, which shadows
  the alias in `PATH` (`/usr/bin/quickpkg -> ../lib/python-exec/python-exec2`).
- `qmerge` is a separate program (`qmerge.c`, `man/qmerge.1`).
- So `#879`'s "`qpkg ATOM`, `qmerge`, `quickpkg`" is **two** features, not
  three. The plan keeps one build slice and three `qmerge` slices.
- **Correction to `#859`'s wording**, which says quickpkg and qmerge "both
  write into the live system": the build reads the live root and writes only
  `$PKGDIR` (probe §4 shows the root unchanged); only `qmerge` writes the live
  root and the VDB.

### 2. `qpkg ATOM` (== `quickpkg`) — the original, step by step

`qpkg.c:321-439` (`qpkg_main` build half) and `qpkg.c:172-308`
(`qpkg_make`):

1. `qpkg_bindir = pkgdir` (`:332`). `-P` requires the path to be writable
   (`access(W_OK)`, `:338-343`); without `-P` the path is coerced into a
   directory — a non-directory is **unlinked** (`:353-364`) and the result
   `fchmod(0750)` (`:365-371`).
2. `xchdir(portroot)` (`:373-375`), then the VDB is opened (`:377-379`).
3. Arguments: a trailing-`/` path under `portvdb` is accepted as an atom
   (`:381-410`); the literal `world` builds **every installed package**
   (`:416-421`); anything else is `atom_explode`d and matched against the VDB;
   no match prints `no match for '<arg>'` (`:422-430`).
4. Per package (`qpkg_make`): read `CONTENTS` from the VDB entry (`:195`);
   every non-`dir` line whose name does not match `PKG_INSTALL_MASK`
   (`main.c:785`, matched with `fnmatch` on the leading-`/` path,
   `qpkg.c:148-169`) is written to a `filelist` without its leading `/`
   (`:214-232`). With `-v` each `obj`'s MD5 is recomputed and a mismatch is
   warned (`:222-229`).
5. `tar jcf <tmp>/bin.tbz2 --files-from=filelist --no-recursion` run from
   `portroot` with `>/dev/null 2>&1` and the exit status **ignored**
   (`:238-243`) — missing files silently vanish from the archive.
6. `xpak_create` packs the **whole VDB entry directory**
   (`${portroot}${portvdb}/CAT/PF`) onto the tarball (`:258-262`), then a
   4-byte big-endian xpak length and `STOP` are appended (`:272-282`).
7. `mkdir -p $PKGDIR/CATEGORY` and `rename` to `$PKGDIR/CATEGORY/PF.tbz2`
   (`:286-295`) — **always `.tbz2`/bzip2, never gpkg**. The `Packages` index
   is **never written**: a binpkg the index does not list is invisible to
   `emerge -k`/`qmerge` until something else rebuilds it.
8. `umask(0077)` covers only the temp dir (`:200-208`); the final archive gets
   the caller's umask (probe: `0644`).
9. Output: ` - CAT/PF: <size> KiB` (`:234-236`, `:304-305`) and
   ` * Packages can be found in <PKGDIR>` (`:434-438`); exit 0 when at least
   one archive was made, else 1. `-p` prints the plan rows only (`:189-193`).

Not in portage-utils, only in Portage's `bin/quickpkg`: `--include-config`,
`--include-unmodified-config`, `--umask`, `--ignore-default-opts`,
`QUICKPKG_DEFAULT_OPTS`. The index write and the CONFIG_PROTECT exclusion are
the two semantics portuale already implements (`ebuild_package.rs:1288`: the
`Packages` entry is written from the VDB's own metadata and a CONFIG_PROTECT'd
file is left out); the rest of that option surface exists nowhere yet.

### 3. `qmerge` — the original

Options (`qmerge.c:147-173`): `-f/--fetch`, `-F/--force`, `-s/--search`,
`-K/--install`, `-U/--unmerge`, `-p/--pretend`, `-u/--update`,
`-y/--yes`, `-O/--nodeps`, `--debug`, plus the common flags. Default action
is **install** (`:2118-2120`). Sets: `world`/`@world` (reads
`/var/lib/portage/world`), `all` (all installed), `system`/`@system` (walks
`profiles/*/packages`), `@set` (reads `/etc/portage/sets/<set>`) or a plain
atom (`:1968-2052`).

Flow: expand the set (`:2134-2137`) → if installing and `-p` is absent,
**refuse** unless `QMERGE=1` is exported (`:2125-2132`, message quoted in
§4) → interactive (not `-y`/`-s`) prints the plan first, prompts
`OK to merge these packages? [Y/n]`, then runs again (`:2148-2171`) →
per atom `best_version(VDB|BINPKG)` (`:297-364`) → fetch → verify → merge
(`:2054-2089`, `:1859-1917`).

Per-package merge (`pkg_merge`, `:1057-1591`):

- the replaced version is found by `CAT/PN:SLOT` (no sub-slot, no repo,
  `:1096-1113`); `RDEPEND` is walked **one token at a time**, skipping any
  token that starts with `|`, `!`, `<`, `>`, `=` (`:1117-1171`) — so `||`
  groups, blockers and version bounds are dropped, and there is **no
  visited set**, so a dependency cycle recurses forever;
- the xpak is extracted to a temp `vdb/` dir and the image unpacked after
  sniffing the compressor from magic bytes (bzip2/gzip/xz/plain tar/lz4/
  zstd/lzip/lzop, brotli as the fallback, `:1226-1387`); the temp tree is
  built even under `-p` (`:1209-1233`);
- `EAPI`/`DEFINED_PHASES`/`EPREFIX` come from the extracted VDB metadata;
  `pkg_pretend`/`pkg_setup`/`pkg_preinst` run from the binpkg's own
  `environment.bz2` (`:698-849`, `:1392-1402`) with `MERGE_TYPE=binary`,
  `ROOT`/`EROOT`/`SYSROOT`/`ESYSROOT`/`BROOT`/`D`/`ED`/`T` and
  `REPLACING_VERSIONS` — and `FEATURES` with **`preserve-libs` stripped**
  (`:827-829`);
- `INSTALL_MASK` plus `FEATURES=noinfo`/`noman`/`nodoc` prune the image
  (`:1404-1448`); `CONFIG_PROTECT`/`CONFIG_PROTECT_MASK` renames a colliding
  file to `._cfg####_` (`:948-967`); `pkg_prerm` of the replaced version runs
  **before** the files are copied (`:1450-1467`); the tree is copied and
  `CONTENTS` written (`:852-1028`, `:1469-1492`); the replaced version's
  stale files are unmerged (`:1494-1510`, `:1593-1779`); `pkg_postinst`, then
  the extracted `vdb/` dir is moved to `${ROOT}${PORTVDB}/CAT/PF/` with
  `COUNTER=0` (`:1512-1578`);
- **absent**: collision detection (an existing file is silently overwritten),
  `preserve-libs`, `env_update`/`ldconfig`, binpkg signature/manifest
  verification, `UNINSTALL_IGNORE`, `protect-owned`, blockers and any USE/slot
  dependency. Upstream's own comment (`:126-142`) calls the result "likely to
  break your system", which is what the `QMERGE=1` gate is about.

`-U` unmerges installed packages that match the atom (exact match through
`qlist_match`, no dependency handling, `:1929-1966`), using the same
`pkg_unmerge` (`pkg_prerm`, `CONTENTS` removal honouring
`FEATURES=config-protect-if-modified`, dirs last, `pkg_postrm`, VDB entry
removed, empty category pruned).

`-f`/`-F` fetch only: `-f` deletes and re-downloads `Packages` from
`$BINHOST` into `$PORTAGE_TMPDIR/portage/` (`:282-285`), with `wget -c -P`
and `FETCHCOMMAND` **ignored** (`:213-249`); `-F` skips the index and
re-verifies an already-downloaded file, unlinking it when the digest is bad
and `QMERGE` is unset (`:1880-1886`). Checksums verified are `SIZE`, `MD5`
and `SHA1` from the index only (`:1799-1857`); `features=strict` makes a
mismatch fatal; missing checksum data warns and skips the merge.

Two quirks to decide about, both verified in the source:

- `-u/--update` is **display-only**: `qprint_tree_node` returns early unless
  pretending (`:639-640`) and its return value is discarded (`:1115`), so the
  merge is never filtered by it. Under `-p -u` a reinstall row is *not*
  printed but its `*** unmerging` line is (probe §4).
- `-s/--search` is a stub: it prints `please use qlist -kIv` and exits 0
  (`:2054-2063`).

### 4. Probes (host 0.97.1, throwaway `--root`, no live write)

Synthetic VDB entry `app-misc/a-1` with one `usr/bin/hello`, copy in
`/tmp/opencode/qprobe`:

```text
$ qpkg -p --root /tmp/opencode/qprobe/root -P .../pk a
 - app-misc/a-1:
 * Packages can be found in /tmp/opencode/qprobe/pk            # rc 0, nothing written
$ qpkg --root .../root -P .../pk a
 - app-misc/a-1: 0 KiB
 * Packages can be found in /tmp/opencode/qprobe/pk            # rc 0
$ ls .../pk            → app-misc/a-1.tbz2 (0644); no Packages file at all
$ qxpak -l app-misc/a-1.tbz2 → CATEGORY CONTENTS DEFINED_PHASES DEPEND
                                EAPI PF PN PV RDEPEND SLOT
$ tar tjf app-misc/a-1.tbz2  → usr/bin/hello
```

Deleting the installed file and rebuilding still exits 0 and writes an
archive with **no members** (`-v` then also lists the xpak members, because
`-v` is passed to `xpak_create`). A non-matching atom:
`qpkg: no match for 'zzz'`, rc 1.

`qmerge -p` on the same tree (binpkg of the installed version):

```text
[R] app-misc/a-1              # reinstall of the same version
*** unmerging app-misc/a-1
>>> app-misc/a-1              # rc 0, root unchanged
```

`qmerge -p -u` prints the same `*** unmerging`/`>>>` pair **without** the
`[R]` row. A real merge (`QMERGE=1 qmerge -y`), on the same throwaway root:

```text
SHA1: [OK] 4c835bde… app-misc/a-1:0
--- pkg_pretend
--- pkg_setup
--- pkg_preinst
--- pkg_prerm
--- /usr/
--- /usr/bin/
>>> /usr/bin/hello
*** unmerging app-misc/a-1
--- /usr/bin/hello
--- pkg_postrm
--- pkg_postinst
>>> app-misc/a-1
```

The VDB entry afterwards holds the xpak members plus `COUNTER` — no
regenerated `environment.bz2`, no `BUILD_TIME`, no `Packages` index touched.
Without `QMERGE=1`, the run warns, verifies the checksum, installs nothing
and **exits 0**. An unmatched atom: `qmerge: nothing found for zzz`, rc 1.

### 5. What portuale already has (the reuse surface)

| Portuale item | What it is | Used here for |
|---|---|---|
| `ebuild_merge::merge_binpkg` (`ebuild_merge/from_binpkg.rs:143`) | merge one `.tbz2`/`.gpkg.tar` into a root: extract, `merge_tree`, VDB entry, all four `pkg_*` hooks from the binpkg's saved env, `collision-protect`/`protect-owned`, blocker exclusion, `preserve-libs`, `env_update`/`ldconfig` | `qmerge -K` (replaces `pkg_merge`) |
| `emerge_getbinpkg::merge_one_binary_entry` (`emerge_getbinpkg.rs:1433`) → `merge_binpkg` (`:1711`) | the existing caller: builds the per-entry `MergeOptions`/tmpdir and reports the status rows | the wiring pattern to copy, not the code |
| `merge_engines::BinaryEngine` (`merge_engines.rs:169-205`) | the director adapter for a resolved binary entry | shows the unit → entry mapping a `qmerge` would not need (it has explicit atoms) |
| `ebuild_package::quickpkg_from_vdb` (`ebuild_package.rs:1288`) + `stage_contents_for_quickpkg` (`:1511`) | Portage `dblink.quickpkg`: stage `CONTENTS` from the installed tree, skip CONFIG_PROTECT'd files, run the real `__dyn_package`, write the `Packages` entry | `qpkg ATOM`/`quickpkg` (replaces `qpkg_make`) |
| `ebuild_package::write_packages_index_entry` (`:545`) | Portage's locked read-modify-write of one `Packages` stanza | the index the original never writes |
| `ebuild_unmerge::unmerge_pkgfiles` (`ebuild_unmerge.rs:967`) / `retire_entry` (`:1200`) | Portage `unmerge`/`_unmerge_display` (protect-owned, `UNINSTALL_IGNORE`, config-protect-if-modified) | `qmerge -U` |
| `MergeOptions::from_env` + `apply_config_protect` + `apply_uninstall_ignore` + `set_resolved_features` (`ebuild_merge/options.rs:143`, `:233`, `:247`, `:215`) | the option surface assembled from the config chain | what a `qmerge` needs to build instead of `qmerge`'s four globals |
| `portage-binpkg` (`xpak_write.rs:6`/`:30`, `index_write.rs:45`, `local_index.rs:80`) | writers/readers sestante **already depends on** | an alternative for the build slice only, and `extract_binpkg`/`verify_binpkg_against_index` for `qmerge` |
| `portage-fetch` | the non-network half of fetching (Manifests/digests); `portuale/src/fetch.rs` holds the `wget` half | `qmerge -f/-F` if it should not be a bare `wget` |

**The blocker: `portuale` is a binary crate.** There is no `src/lib.rs`; the
merge modules are declared `mod x;` in `crates/portuale/src/main.rs:10-48`
and most entry points are `pub(crate)`. `crates/sestante/Cargo.toml` depends
on `portage-vdb`, `portage-dep`, `portage-versions`, `portage-repo`,
`portage-profile` and `portage-binpkg` — **not** on `portuale`. So "reuse the
portuale merge code, do not copy it" (`#859`) needs a seam first:

- **A — link it**: add `src/lib.rs` to `portuale` (the same `mod`s, now `pub`),
  keep `main.rs` as a thin binary, promote the few `pub(crate)` entry points
  (`merge_binpkg`, `quickpkg_from_vdb`, `MergeOptions`, `unmerge_pkgfiles`)
  and add `portuale = { path = "../portuale" }` to sestante. No behaviour
  change, but sestante then compiles the whole crate (brush/tokio included)
  and its binary grows.
- **B — extract**: move `ebuild_phases` + `ebuild_merge` + `ebuild_package` +
  `ebuild_unmerge` (~33k lines) into a `portage-emerge` lib crate that both
  binaries use. Cleanest long term, a multi-slice epic on its own; it touches
  every merge-path file, so the gate runs for it.
- **C — shell out**: sestante execs the `portuale` binary (`emerge
  --usepkgonly <atom>` / `-C <atom>`). No new dependency and the merge path
  stays in one place, but `qpkg ATOM` has no portuale verb to call, the CLI
  semantics (output rows, exit codes, plan format) are portuale's rather than
  qmerge's, and it needs the binary located at runtime.
- **D — reimplement** in sestante: rejected. A second merge implementation is
  exactly what the gate exists to prevent, and `#859` forbids the copy.

Recommendation: **A for the first slice**, B if the crate split is wanted
anyway; C only if the owner decides `qmerge` should really be "portuale with
qmerge's name".

### 6. Gap table

`Gate` = needs the `AGENTS.md` step-8 merge-path gate. "—" means the work
writes only `$PKGDIR`/a scratch root.

**`qpkg ATOM` / `quickpkg` (build)**

| Capability | Original (0.97.1) | sestante today | Reuse | Gate |
|---|---|---|---|---|
| Build one installed package by atom | `qpkg.c:413-431`, `:172-308` | implemented through `build` (Portage-`quickpkg` semantics) | `quickpkg_from_vdb` | — |
| `world` = every installed package | `qpkg.c:416-421` | implemented (`select`) | atom list from the VDB, as `-E` already does (`qpkg.rs:110-121`) | — |
| File list from `CONTENTS`, dirs skipped | `qpkg.c:195-232` | implemented (`stage_contents_for_quickpkg`) | `stage_contents_for_quickpkg` | — |
| `PKG_INSTALL_MASK` filter | `qpkg.c:148-169`, `:219` | — | not in `quickpkg_from_vdb`; needs an explicit filter or CONFIG_PROTECT semantics instead | — |
| tar + xpak + `STOP` trailer | `qpkg.c:238-282` | implemented (`__dyn_package`) | `quickpkg_from_vdb`'s `__dyn_package` (xpak/gpkg per `BINPKG_FORMAT`) | — |
| `.tbz2` only, never gpkg | `qpkg.c:290-291` | gpkg/xpak per `BINPKG_FORMAT` (deliberate difference) | portuale honours `BINPKG_FORMAT` (default `gpkg`) | — |
| `Packages` index | **not written** | written from the vdb metadata | portuale writes it (`:545`) | — |
| `-v` MD5 verify + xpak member list | `qpkg.c:222-229`, `:262` | — | none; optional addition | — |
| `-P` writable check, dir coercion, `fchmod 0750` | `qpkg.c:338-343`, `:353-371` | writable check only; no coercion/`fchmod` | — | — |
| Plan rows and exit codes | `qpkg.c:234-236`, `:304-305`, `:434-438` | `-p` rows unchanged; build row and closing line implemented | — | — |

**`qmerge` — plan/fetch half (no live write)**

| Capability | Original | sestante today | Reuse | Gate |
|---|---|---|---|---|
| Atom/set expansion (`world`, `system`, `all`, `@set`) | `qmerge.c:1968-2052` | no applet | `crate::tree` for repos; no `profiles/*/packages` walker and no `@set` reader exist yet | — |
| `best_version` VDB vs binpkg (latest/first) | `qmerge.c:297-364` | no applet | `portage-vdb` + `portage-binpkg::populate_local_pkgdir` | — |
| Plan rows `[N/U/D/R/?]`, `-v`, prompt | `qmerge.c:627-696`, `:2148-2171` | no applet | — | — |
| `-p` still unpacks into `$PORTAGE_TMPDIR` | `qmerge.c:1209-1233` | no applet | `portage-binpkg` extract (or `merge_binpkg`'s dry path: none exists) | — |
| `-u` is display-only | `qmerge.c:639-640`, `:659-661`, `:1115` | no applet | — | — |
| `-s` prints `please use qlist -kIv`, exit 0 | `qmerge.c:2054-2063` | no applet | nothing: `qlist -k` is itself still a gap (`qlist.rs:49`, `LATER`), so the message has to name a form that exists | — |
| `-f`/`-F` fetch `Packages`/the package with `wget` | `qmerge.c:213-256`, `:282-285`, `:1880-1906` | no applet | `portage-fetch` + `portuale/src/fetch.rs`'s `wget` half | — |

**`qmerge` — write half (live system)**

| Capability | Original | sestante today | Reuse | Gate |
|---|---|---|---|---|
| Install one binpkg (`-K`, default) | `qmerge.c:1057-1591` | no applet | `merge_binpkg` | **yes** |
| `QMERGE=1` refusal before a real merge | `qmerge.c:2125-2132` | — | decide: keep, or drop because the port is safe | **yes** |
| Checksums `SIZE`/`MD5`/`SHA1`, `features=strict` | `qmerge.c:1799-1857` | — | `portage_binpkg::verify_binpkg_against_index` | **yes** |
| Compressor sniffing on unpack | `qmerge.c:1241-1324` | — | `portage_binpkg::extract_binpkg` | **yes** |
| `pkg_pretend/setup/preinst/prerm/postinst` from the binpkg env | `qmerge.c:698-849`, `:1392-1402`, `:1450-1467`, `:1512-1514` | — | `merge_binpkg`'s hooks | **yes** |
| `INSTALL_MASK` + `noinfo`/`noman`/`nodoc` | `qmerge.c:1404-1448` | — | `MergeOptions`/`install_mask` | **yes** |
| `CONFIG_PROTECT` → `._cfg####_` | `qmerge.c:948-967` | — | `ebuild_merge/protect.rs`, called from `merge_tree` | **yes** |
| Tree copy + `CONTENTS` | `qmerge.c:852-1028`, `:1469-1492` | — | `merge_tree` (`ebuild_merge/tree.rs:90`), inside `merge_binpkg` | **yes** |
| Replace: `pkg_prerm`, stale files, `pkg_postrm` | `qmerge.c:1494-1510`, `:1593-1779` | — | `merge_binpkg`'s replace loop | **yes** |
| VDB entry + `COUNTER` | `qmerge.c:1534-1578` | — | `merge_binpkg`/`portage-vdb` | **yes** |
| `collision-protect`, `protect-owned`, `preserve-libs`, `env_update`/`ldconfig`, signatures, `UNINSTALL_IGNORE` | **absent upstream** | — | all of it in `merge_binpkg` (deliberate improvement; see charter properties 1 and 4) | **yes** |
| `-U` unmerge installed | `qmerge.c:1929-1966` | — | `ebuild_unmerge::unmerge_pkgfiles`/`retire_entry` | **yes** |
| `RDEPEND` walk / `-O` | `qmerge.c:1117-1171` | — | none (upstream's holes: `\|\|` groups, blockers, bounds, cycles) | **yes** |

### 7. Slices (numbers are proposals; the closer must re-scan)

Free numbers on 2026-12-01 were **892+** (max in
`LLM/backlog-tasks*.md` = 891). Eleven slices were planned in parallel from
that same pool, so before filing run
`grep -hE '^[0-9]+\.' LLM/backlog-tasks*.md` again and renumber.

| # | Slice | Content | Test | Gate |
|---|---|---|---|---|
| 892 | S0 the seam (portuale) | Option A: `portuale/src/lib.rs`, `pub` modules, the four promoted entry points, `sestante` dependency; no behaviour change | workspace `cargo test --release` unchanged; `cargo build --release` binary still runs `--version` | **yes** (files in `ebuild_merge/`) |
| 893 | S1 `qpkg ATOM` / `quickpkg` | Build a binpkg from the VDB through `quickpkg_from_vdb`; `world`; `-P` rules; index written; decide §8.3 | scratch `--root` + scratch `$PKGDIR`: archive exists, `Packages` lists it, CONFIG_PROTECT file excluded, missing file handling, `-p` rows unchanged | — |
| 894 | S2 `qmerge` plan | Sets, `best_version`, `[N/U/D/R/?]` rows, prompt, `-p`, `-s`, `-u` decision, `-f`/`-F` | scratch `--root`: rows/exit pinned; a `file://` binhost for `-f`; no write outside the scratch root | — |
| 895 | S3 `qmerge -K` install | `merge_binpkg` with `MergeOptions` from the config chain; checksums; hooks; replace; index untouched | scratch root: files + VDB entry + `CONTENTS`, hooks run only when `DEFINED_PHASES` names them, `collision-protect` abort, `env_update`/`ldconfig` invoked | **yes** |
| 896 | S4 `qmerge -U` unmerge | `unmerge_pkgfiles`/`retire_entry` per matched installed entry | scratch root: files removed, VDB entry gone, `config-protect-if-modified` keeps a modified file | **yes** |

`mod.rs` gains two entries (`qmerge`; `quickpkg` as a second name for
`qpkg::run`'s build half) — a shared file, so the closer sequences it with
the other `#879` slices. Every applet also answers `-V`/`--version` with the
sestante version banner (owner decision 2026-12-03, rework of `#882`).

### 8. Owner decisions this plan needs

1. **Is `qmerge` wanted at all?** portuale already merges binpkgs through
   `emerge --usepkgonly`/`--getbinpkg` with a real resolver, the safety
   steps qmerge lacks and the same `merge_binpkg`. Closing `qmerge` as "use
   portuale" is a legitimate outcome (the charter prefers removing code); if
   it is wanted, decision 2 picks the seam.
2. **The seam**: A (lib split), B (extract a crate), C (exec the binary) —
   §5. `qpkg ATOM` needs A or B; C only serves `qmerge`.
3. **Build semantics**: portage-utils-faithful (no index, config-protected
   files included, `.tbz2` only) or Portage-`quickpkg`-faithful (index
   written, CONFIG_PROTECT excluded, `BINPKG_FORMAT` honoured) — the latter
   is what `quickpkg_from_vdb` does and is recommended, recorded as a
   deliberate difference.
4. **`qmerge`'s RDEPEND walk**: keep it verbatim (with a visited set against
   cycles), drop it (merge exactly the named atoms), or delegate the graph to
   portuale's resolver.
5. **`-u`**: reproduce the display-only quirk, implement a real
   update filter (a deliberate difference), or refuse `-u` with a message.
6. **`QMERGE=1`**: keep upstream's brake (muscle memory for existing users)
   or drop it, since the port runs portuale's safe merge.
7. **The name `quickpkg`**: ship the alias (it shadows nothing — Portage's
   `quickpkg` lives at the same path, so a sestante symlink would win or
   lose by install order) or document `sestante qpkg <atom>` only.

### 9. Merge-path safety gate (`AGENTS.md` step 8)

For 892, 895 and 896 — anything touching `ebuild_merge/`,
`emerge_getbinpkg.rs`, `ebuild_unmerge.rs` or a new consumer of them — in
addition to the normal pass (`cargo fmt --check`, `cargo clippy --release
--all-targets`, workspace `cargo test --release`, `../pmtest`
`scripts/pytest-parallel.sh`), from the pmtest checkout:

```sh
differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
  differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
# unmerge half (895/896 touch the replace loop):
L1_SKIP_BUILD=1 L1_CONSUME_REINSTALL=1 \
  L1_CONSUME_INSTALL_MASK="/usr/share/doc /usr/share/info /usr/share/man" \
  differential-test-bed/run/l1-merge-from-binpkg.sh differential-test-bed/atomlists/l1-merge-gate.txt
```

The result goes in `LLM/evidence/merge-gate-sestante-857-closeout.md`
(`LLM/tools/pair_check.sh`, run by `gate.sh`, fails a merge-path diff
without it). A `qmerge` test must never write the live root: every test uses
a scratch `--root` (the existing `support::on` harness) and a synthetic
binpkg built with `portage-binpkg`'s writers.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
