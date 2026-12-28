# crates/portuale/src/emerge_build/emerge_log.rs
Appends merge and removal lines to `emerge.log` (backlog #1431).

## module
- Portage writes `emerge.log` from `_emerge/emergelog.py::emergelog` under the
  target's `EMERGE_LOG_DIR` or `<BROOT>/var/log` (`_emerge/actions.py:4318-4382`).
  Portuale reads `EMERGE_LOG_DIR` from the calling environment, else the
  resolved configuration (`other_vars`, so `make.conf` works), else `/var/log`.
- Writes are enabled only by `configure_emerge_log`, called from
  `pretend::run` next to `elog::set_configured`; standalone `ebuild` commands
  leave the process-wide `LOG_DIR` as `None` and write nothing, matching
  Portage's `emergelog._disable = True` default for non-`emerge` callers
  (`_emerge/emergelog.py:13-14`, `_emerge/actions.py:4318-4355`).
- The file is appended with one `write_all` per line and no error surfaced,
  like Portage's best-effort logger (an unreadable or unwritable log never
  fails the merge). The directory is created on demand.
- Deliberately not written: `Started emerge on`, `*** emerge`, `=== Finished`,
  `*** exiting` and `*** terminating`. The task covers merge and removal
  operations; the sestante reader (`crates/sestante/src/applets/emergelog.rs`)
  parses those plus sync and invocations, and global applets read the
  operation lines.

## line format
- `merge_started` writes `" >>> emerge (X of Y) CAT/PF to ROOT/"`; exactly the
  prefix `emergelog.rs::parse` strips (` _emerge/MergeListItem.py:82-84`).
- `merge_completed` writes `" ::: completed emerge (X of Y) CAT/PF to ROOT/"`;
  `emergelog.rs::parse` pairs it with the open merge by the full
  `(X of Y) …` id (`_emerge/EbuildMerge.py:78-81`).
- `unmerge_started` writes `"=== Unmerging... (CAT/PF)"` for a user-requested
  removal (`Kind::Unmerge`) and `" === Unmerging... (CAT/PF)"` for a
  replacement removal (`Kind::Autoclean`), matching
  `_emerge/unmerge.py:688` and `dbapi/vartree.py:5156-5164`. The one-space
  difference is what the reader switches on.
- `unmerge_finished` writes `" >>> unmerge success: CAT/PF"` or
  `" !!! unmerge FAILURE: CAT/PF"` (`_emerge/unmerge.py:709-715`,
  `_emerge/PackageUninstall.py:124-126`).
- The timestamp is whole Unix seconds prefixed `"{secs}: "`, the same line
  shape Portage writes (`_emerge/emergelog.py:42`). `root_with_trailing_slash`
  gives the normalised `ROOT/` in the merge lines.
- The wording is pinned by pmtest `test_1431_*`, verbatim and through sestante's own reader.

## call sites
- Source merges: `emerge_build::merge_one_source_entry`
  (`source_merge.rs`), and the scheduler halves
  `build_one_source_entry` / `merge_one_built_entry` (`scheduler.rs`).
- Binary merges: `emerge_getbinpkg::merge_one_binary_entry`.
- Removals: every path goes through `ebuild_merge::unmerge_one_installed`
  (`after_install.rs`), whose wrapper logs start/finish around the body;
  `is_replacement` selects the autoclean line shape. That covers `-C`,
  `--depclean`/`--prune`/`--clean`, `[uninstall]` rows and same-slot
  replacement unmerges.
- The cgroup resource summaries (`cgroup.rs`, `finish_action`) go through the same `append_emerge_log`. They had their own writer with a fixed `/var/log/emerge.log`, so they ignored `EMERGE_LOG_DIR` and unit tests wrote `dev-libs/foo-1.2` rows into the host's log (322 of them here by 2026-12-27).
