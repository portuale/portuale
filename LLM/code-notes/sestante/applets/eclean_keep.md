# crates/sestante/src/applets/eclean_keep.rs
Which distfiles `eclean-dist` keeps (#1144, #1145). Rule: a file is deleted only when the program knows it is
not wanted (charter property 5). Oracle read for behaviour: gentoolkit `eclean/search.py`
(`_non_destructive`, `_destructive`, `_unrestricted`).

## fn distfiles
- Installed packages: the vdb `SRC_URI` file when there is one (Portage records none: 0 of 2200 entries on the
  dev host), else the tree ebuild. A version gone from every repository is read from `A` in its
  `environment.bz2` (#1145; 8 such packages on the dev host, 2026-12-23). `A` is what was fetched under the
  installed USE. gentoolkit asks the vdb `SRC_URI` there and so keeps nothing: this keeps more.
- Installed versions whose ebuild is in the tree also keep `A` from their `environment.bz2` when the vdb has
  no `SRC_URI` (#1162): an ebuild edited to name other distfiles must not lose the old ones. When `A` is
  absent the tree ebuild still answers, so an in-tree version is not refused for a missing environment.
- A wanted ebuild with no current metadata: everything in its package directory's `Manifest` `DIST` lines,
  plus what an outdated md5-cache entry names. No `DIST` line: refuse, unless there is neither an md5-cache
  entry nor a `Manifest` (see `fn nothing_recorded`). gentoolkit generates the metadata instead.
- With `-f` an ebuild with unknown `RESTRICT` counts as fetch restricted.
- A repository that `repos.conf` names but that is missing, empty, unused or holds a directory that cannot
  be read stops the run (#1146, `tree::Tree::ebuilds_of_all`; see `tree.md`).

## fn current_metadata, fn fresh
An md5-cache entry whose `_md5_` is not the ebuild's is not believed. Its `_eclasses_` list is checked too
against the eclass files of the repository chain: the shared validator (`portage_repo::md5_dict::entry_is_valid`,
the same check as the depend-phase rung) is run on the current ebuild checksum plus the cached `_eclasses_`,
so an eclass change invalidates the entry (#1162; Portage 327efffc9 `cache/template.py` `validate_entry`).
An entry without `_md5_` is trusted, an empty one is not; an entry without `_eclasses_` needs no eclass
check. The depcache rung is `portage_repo::depcache_aux_metadata` (`$PORTAGE_DEPCACHEDIR`, default
`/var/cache/edb/dep`), which checks ebuild and eclass checksums and runs nothing. Its eclass master chain
comes from `PORTAGE_CONFIGROOT`, not `--root`, so under `--root` an entry with eclasses is usually rejected
and the `Manifest` answers.

## fn nothing_recorded
#1147, owner decision 2026-12-23: an ebuild with no cache entry and no `Manifest` uses no distfiles (a live
ebuild in an uncached overlay, such as `sys-fs/9mount-9999`). "No" means `symlink_metadata` says `NotFound`:
an unreadable, dangling or otherwise broken file still refuses. A `Manifest` without `DIST` lines and a stale
or empty cache entry without a `Manifest` still refuse.
An installed version whose ebuild is in this state (and has no depcache entry) is read like one that left the
tree: vdb `SRC_URI`, else `A` of its `environment.bz2`, else refuse.
