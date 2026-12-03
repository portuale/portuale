# crates/sestante/src/applets/qwhich.rs
`qwhich`: where a package's files are kept. `-I` (#857, S1) reads the installed
database; `-t` and `-b` (#879) read the tree and `$PKGDIR`.

## fn run (#857)
- Prints `<vdb>/cat/pf/pf.ebuild`, the directory with `-d`, `cat/pn` with `-p`; byte-identical to the host's `qwhich -I` for those (2026-11-29). The arguments are atoms matched exactly.
- Only the `files` backend has paths; on `sqlite` and `redb` it exits 2 saying so.

## fn run (#879)
- Selectors combine, and the sources are read in the original's order: VDB, then
  binpkgs, then the tree (portage-utils 0.97.1 `qwhich.c`, `qwhich_main`: the
  `trees` array is filled `do_vdb`, `do_binpkg`, `do_tree`). The tree was
  tracked as #858 and the binpkg code as #859 before they landed here.
- With no selector the original reads the tree, and in *that* case only it also
  asks for the latest version of each package (`qwhich.c`, `qwhich_main`, the
  `!do_vdb && !do_binpkg && !do_tree` block). sestante refuses instead — exit 2,
  "no search location: use -I, -t or -b" — because neither `-l` nor that
  default exists yet and `tests/applets.rs` (`qwhich_prints_where_the_installed_entry_is`)
  pins exit 2 for a bare name.
- Exit status is the applet's own: 0 when a package matched, 1 when none did.
  The original returns `EXIT_SUCCESS` from `qwhich_main` whatever happened
  (`qwhich -t nosuch` on the host: rc 0).

## fn tree (#879)
- Every ebuild of every configured repository, through `crate::tree::Tree::open`
  (repos.conf) + `Tree::ebuilds()`, which sorts by category, name, version
  (`portage_versions::vercmp`) and repository, so versions come oldest first.
  Host probes (2026-12-01): `qwhich -t at-spi2-core` prints 2.58.8, 2.60.6,
  2.60.7 in that order.
- The line is `Ebuild::path()`: `<repo location>/<cat>/<pn>/<pf>.ebuild`. The
  original rebuilds the same string from the tree path and the matched atom
  (`qwhich.c`, lines 213-224), so an ebuild tree always prints `.ebuild`.
- `-p` prints `cat/pn`, or `cat/pf` with `-v` (`qwhich.c`: `m.fmt` is
  `%[CATEGORY]%[PN]`, or `%[CATEGORY]%[PF]` when verbose). The host prints the
  pretty atom once per version (3 lines for `-tp at-spi2-core`), so nothing is
  deduplicated for `-p`.
- `-d` prints the ebuild's directory once per repository: the original makes
  `-d` imply `-l` (`qwhich.c`: `if (m.print_path || m.match_first) m.match_latest
  = true;`), so only the newest version is matched. Deduplicating on
  `repo::cat/pn` reproduces that without `-l`; `-l` and `-f` stay unimplemented.
  Host probe: `qwhich -td at-spi2-core` prints one line.
- `-p` wins when both `-p` and `-d` are given (`qwhich.c` checks `m.print_atom`
  first). Host probe: `qwhich -Ipd sed` prints `sys-apps/sed`.
- Live check (2026-12-01, host tree): `sestante qwhich --root / -t at-spi2-core`
  and the host's `qwhich -t` are byte-identical, and so are `-td`, `-tp` and
  `-tvp`, overlay tree included.

## fn binpkgs (#879)
- `$PKGDIR` is the shared `crate::binpkgs::pkgdir(common, None)` (the
  `PKGDIR` scalar below `--root`, default `var/cache/binpkgs`), and the
  packages come from `crate::binpkgs::read` — the one reader `qpkg`,
  `qlist -k` and `equery list -b` use too (it wraps
  `portage_binpkg::populate_local_pkgdir(dir, true, false)`): the `Packages`
  index plus the directory walk, with stale stanzas whose file is gone
  re-injected. `qwhich` keeps its own sort (category, name, version, file) and
  its `.tbz2` fallback for a stanza without `PATH`.
- The line is the file the package really is: `dir.join(PATH)`, or
  `cat/pf.tbz2` for a stanza without `PATH` (portage-utils 0.97.1 `libq/tree.c`,
  the `Q_PATH` arm of the `Packages` parser, lines 2529-2564).
- 0.97.1's `qwhich.c` prints `<pkgdir>/<CATEGORY>/<PN>/<PF>.tbz2` instead,
  rebuilding the name from the atom and a hardcoded `ext = "tbz2"` (lines
  213-224). On a gpkg `$PKGDIR` that names no file, so it is not copied
  (charter: do not copy a confirmed Portage/portage-utils bug). On the host its
  `-b` prints nothing for a real package and dies (`free(): invalid pointer`,
  then a segfault with a `cat/name` atom) — a quirk, not behaviour to match.
- A missing `$PKGDIR` is no match: the original opens no tree when the path is
  absent and prints nothing, and the run is not an error.
- Live check (2026-12-01): `sestante qwhich --root / -b libspectre` prints
  `/.gentoo/cache/binpkgs/app-text/libspectre/libspectre-0.2.12-7.gpkg.tar`,
  the file that is there; the host's `qwhich -b libspectre` prints nothing.
- Order is category, name, `vercmp` version, then file, so the versions are
  ascending like the tree's; several `BUILD_ID`s of one `PF` all print.

## matching (#879)
- Every hit goes through `pkgmatch::matches` with the entry's own `SLOT` (tree:
  `metadata/md5-cache` via `treekw::slot_of`; binpkg: the stanza's `SLOT`), so
  `cat/pn:slot` selects the right ebuild (`qwhich -t python:3.12`).
- The cheap `names()` pre-check (`Split::parse`: category and name only) keeps
  the md5-cache read to the ebuilds whose category and name already fit; an atom
  with `*` skips it, as the shared matcher handles globs.
- A bare name is a package name, not a substring: `sed` does not match
  `app-text/flpsed` (the original compares `PN` exactly, `libq/atom.c`,
  `atom_compare`).
- Slot operators (`:0*`, `:=`) are not expanded — the shared matcher compares
  the slot text, as it does for `-I`.
- JSON stays `{"cpv":…,"path":…}`; `path` is whatever text mode would print
  (the directory with `-d`, the atom with `-p`).

## Still out of scope
- `-R`, `-f`, `-l`, `-T`, `-A` and `-F` are rejected with "is not implemented
  yet", exit 2 (they were in the `LATER` list before `-t`/`-b` landed too).
- The no-selector default (the tree) waits for `-l`, since the original pairs
  them.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
