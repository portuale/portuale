# crates/sestante/src/applets/eclean.rs
`eclean-dist`/`eclean-pkg`: delete the distfiles and binary packages nothing needs, after gentoolkit's `eclean`; `-p` writes nothing.
## fn run_dist, fn run_pkg (the `eclean` dispatcher was removed in #866)
The separate applets `eclean-dist` (`run_dist`) and `eclean-pkg` (`run_pkg`) share
one engine in `go`, which takes a `Mode` instead of the old `Option<Mode>`:
there is no dispatcher and no action-less path. Behaviour follows gentoolkit's
`eclean` (read for behaviour only): without `-p` it deletes,
there is never a prompt; `-i` is refused with exit 2 for distfiles (in `eclean-pkg` `-i` is the original's
`--ignore-failure`, a missing PKGDIR then is exit 0). Exit codes: 0 done (nothing to clean included), 2 usage
error, missing directory, or a file that could not be removed. `-p` writes nothing (tests compare a byte
snapshot of the whole tree). `--json` rows: action, path, bytes, removed.
- Keep rules. distfiles: files named by `SRC_URI` of installed packages (the vdb `SRC_URI` file), and unless
  `-d/--deep` also of every tree ebuild (md5-cache). With `-d`: `-n` adds tree ebuilds of installed
  package names, `-f` adds tree ebuilds with `RESTRICT=fetch`. packages: cpv installed, and unless `-d` cpv
  in the tree; with `-d -n` same package name installed. Exclude files: see `eclean_exclude.md`.
- `-t` keeps files modified within the limit; `-s` (distfiles only) keeps files bigger than the size, both as the
  original does, not "stop when freed".
- Not done: `--changed-deps`, `--changed-subslot`, `--changed-iuse`, `--unreachable`, `--no-clean-invalid`,
  `-u`, `--skip-vcs` (refused as unknown options). SRC_URI conditionals are ignored (superset kept).

## fn distfiles (installed `SRC_URI`)
Portage records no `SRC_URI` file in the database (none of 2200 entries on the dev host), and gentoolkit's
`_unrestricted` asks the tree first. So an installed cpv is also read from its ebuild's md5-cache, or `-d`
would delete every installed distfile. Still not covered: an ebuild without md5-cache (gentoolkit generates
the metadata), and an installed version gone from the tree with no vdb `SRC_URI`.

## fn remove
Step 8 review of the delete sites. There are two, both through `remove`, and nothing else unlinks a file here.
1. distfiles: candidates come from `read_dir` of DISTDIR only (top level, no recursion); a candidate must be a
   regular file by `symlink_metadata` (symlinks, directories such as `git3-src`, dotfiles never listed).
2. packages: candidates are the files the `PKGDIR` index/scan names (`PATH`), regular files by `symlink_metadata`.
`remove` re-checks at the delete moment: the path is below the directory with only normal components
(no `..`), it is a regular file and not a link, and the canonical parent starts with the canonical directory,
so a symlinked category directory cannot lead outside. `remove_file` unlinks the name. `Packages` is never a
candidate (it is not a package), and in `-p` nothing is called.

## fn rewrite_index
After at least one package was deleted, and only if a `Packages` file existed: a fresh scan
(`populate_local_pkgdir(dir, false, false)`), missing index digests filled through
`fill_missing_index_digests` (Portage 3.0.84 `_pkgindex_hashes`; without SHA512 `emaint binhost`
reports the rewritten index stale), the old header kept, written through
`render_packages_index` to `Packages.eclean-tmp` with the old permissions, then one `rename`. A failed write
removes the temporary. `Packages.gz` is left as is, like `emaint binhost`.

## Deliberate differences
- DISTDIR comes from the config (`distdir_from_config`) below `--root`, not from the environment.
- Output is ` [ N KiB ] name` rows and a total line like `qpkg -c`; no colour, `-C` is accepted and ignored.
- `-D` is accepted as a synonym of `-d` (the brief named it); the original knows `-d/--deep`.

## fn run removed (#866)
The `eclean distfiles|packages` dispatcher is gone: the applet table holds only
`eclean-dist` (`run_dist`) and `eclean-pkg` (`run_pkg`), and `go` takes a `Mode`
instead of an `Option<Mode>`, so every run answers for one of the two kept
applets (`--help` included). The usage text now names the two kept applets.
`eclean` answers the front-end's `unknown applet` error with exit 2, pinned
by a test.
