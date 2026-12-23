# crates/sestante/src/applets/eclean_keep.rs
Which distfiles `eclean-dist` keeps (#1144, #1145). Rule: a file is deleted only when the program knows it is
not wanted (charter property 5). Oracle read for behaviour: gentoolkit `eclean/search.py`
(`_non_destructive`, `_destructive`, `_unrestricted`).

## fn distfiles
- Installed packages: the vdb `SRC_URI` file when there is one (Portage records none: 0 of 2200 entries on the
  dev host), else the tree ebuild. A version gone from every repository is read from `A` in its
  `environment.bz2` (#1145; 8 such packages on the dev host, 2026-12-23). `A` is what was fetched under the
  installed USE. gentoolkit asks the vdb `SRC_URI` there and so keeps nothing: this keeps more.
- A wanted ebuild with no current metadata: everything in its package directory's `Manifest` `DIST` lines,
  plus what an outdated md5-cache entry names. No `DIST` line: refuse. A live ebuild with no distfiles,
  no cache and no fresh depcache entry also refuses; telling it apart would mean running ebuild code.
  gentoolkit generates the metadata instead.
- With `-f` an ebuild with unknown `RESTRICT` counts as fetch restricted.
- A repository that `repos.conf` names but that is missing, empty, unused or holds a directory that cannot
  be read stops the run (#1146, `tree::Tree::ebuilds_of_all`; see `tree.md`).
- Not covered: an installed version whose ebuild in the tree now names other files than it was built from.

## fn current_metadata
An md5-cache entry whose `_md5_` is not the ebuild's is not believed; its eclass checksums are not checked
(an eclass change can change `SRC_URI`). An entry without `_md5_` is trusted, an empty one is not. The
depcache rung is `portage_repo::depcache_aux_metadata` (`$PORTAGE_DEPCACHEDIR`, default
`/var/cache/edb/dep`), which checks ebuild and eclass checksums and runs nothing. Its eclass master chain
comes from `PORTAGE_CONFIGROOT`, not `--root`, so under `--root` an entry with eclasses is usually rejected
and the `Manifest` answers.
