# crates/sestante/src/applets/elogv.rs
`elogv`: a plain listing, or the interactive (ratatui) viewer on a terminal. Nothing writes. Uses `elog.rs` (see the `eread` note) and the crate-level `elog_viewer` module.

## fn run
- One line per elog file: cpv, date, `INFO=n WARN=n ERROR=n LOG=n QA=n` (counts of `CLASS: phase` header lines). `--json` gives one object each with a `counts` object.
- `-f TEXT` keeps files whose name or cpv contains TEXT. Exit 1 when nothing is listed.
- The viewer starts only when stdin and stdout are terminals, `--json` is absent and `-f` is absent; every other use keeps the listing above (unchanged). Another option is still exit 2, with a message that says the interactive viewer has its own keys.

## Gap table for the interactive viewer (2026-11-30)

Behaviour sources, read for behaviour only (GPL; nothing is copied):
- `app-portage/elogv` **0.8.4**, upstream `gentoo/elogv` at `master`, file
  `elogv` (GPL-2.0-or-later). Not installed here (`which elogv` fails) and no
  longer shipped by gentoolkit: gentoolkit **0.8.2** at
  `/usr/lib/python3.14/site-packages/gentoolkit` has no `elogv` entry, and
  `/var/db/pkg/app-portage/gentoolkit-0.8.2/CONTENTS` lists no
  `/usr/bin/elogv`. So the source was read upstream, not from this host.
- `app-portage/elogviewer` **3.4**, upstream `Synss/elogviewer` tag `v3.4`,
  `src/elogviewer/{uiview,uimodel,uicontroller,elog,model,eclass}.py`
  (GPL-2.0-only). Not installed (`which elogviewer` fails).
- User spec 2026-11-30 (the binding TUI list: search box, four sortable
  columns, log below, status line with the file count, world bold, Date
  descending at start, no persistence, live refresh).

| original feature | in scope per user spec | key / widget |
|---|---|---|
| elogv list of `Category/Package - Date` with a class marker; elogviewer table | yes: four columns `Category`, `Package`, `Type`, `Date` | `Table` |
| elogviewer `Important` and `Read` columns | no: read-only and no memory (user spec 5, 7) | — |
| sort by date, newest first (elogv `t`; elogviewer default) | yes: default sort (user spec 6) | `t` |
| sort by category (elogv `a`, first press) | yes: every column sortable (user spec 2) | `a` |
| sort by package (elogv `a`, second press) | yes | `p` |
| sort by class (elogv `c`) | yes, on `Type` | `c` |
| reverse the order (elogv `r`) | yes | `r` |
| move the selection (elogv arrows/`j`/`k`, PgUp/PgDn/`f`/`b`, Home/End/`g`/`G`) | yes | same keys |
| selected log in the lower half (elogv log window; elogviewer text browser) | yes (user spec 3) | `Paragraph` |
| Space scrolls the selected log, wrapping at the end (elogv `show_log`) | yes | `Space` |
| search prompt (elogv `/`, incremental; elogviewer `QLineEdit` filter) | yes: a search textedit at the top (user spec 1) | `/` to edit, `Enter`/`Esc` to leave, `Ctrl-U` clears |
| status bar `N of M elogs` (elogviewer) | yes: selection, shown/total, sort, filter (user spec 4) | last line |
| unread count and window title (elogviewer) | no: no read state (no memory) | — |
| in-TUI help screen (elogv `h`/`F1`) | no: the keys are in `--help` and this note | — |
| delete files (elogv `d`; elogviewer Delete) | no: read-only (user spec) | — |
| refresh action (elogviewer toolbar/Ctrl-R) | yes, automatic: poll the directory every 500 ms (user spec 8) | `tick()` |
| `.gz`, `.bz2`, `.xz` elog files (both originals) | no in this item: `elog.rs` lists `.log` only and the user spec says reuse it | — |
| `split-elog` per-category subdirectories (both originals) | yes, through `elog::list` | — |
| `PORTAGE_LOGDIR`/`PORT_LOGDIR` and root-relative path (both) | yes, through `elog::elog_dir` (`--root` honoured) | — |
| elogviewer `-p/--elogpath` | no: `--root`/`PORTAGE_LOGDIR` only (user spec) | — |
| locale date (`%x`) | no: `elog.rs` `date()` (`YYYY-MM-DD HH:MM:SS`) per user spec | — |
| world packages in bold | yes (user spec 5) | Package cell `Modifier::BOLD` |

**Type column.** Both originals show the highest elog class of the file.
elogv 0.8.4 `get_class()` tests ERROR, WARN, LOG, QA, then INFO; elogviewer
3.4 `Elog.getClass()` walks `EClass` as ERROR, WARN, LOG, INFO, QA. They differ
only in the QA/INFO order, so the definition is the originals' *highest class
present*, never a dominant class. This port uses elogv's order, **ERROR > WARN
> LOG > QA > INFO**, because elogv is the curses original being replaced and it
treats QA as a warning class. A file with no class header shows `INFO`, which
is elogv's `else` branch. `summary.log` is not a package log; both originals
glob `*:*:*.log*` and `*/*:*.log*`, which excludes it, so the table excludes it
too (the plain listing keeps it, as before).

**World membership.** The bold rule reads `var/lib/portage/world` below
`--root`. `portage-world` reads the same store in `SetResolver::lookup`
(`SetDef::Selected`) through `portage_vdb::for_root(root).world()`; the viewer
calls that store directly because it needs neither repositories nor the
`@system`/`@profile`/set expansion, and loading the resolver would require a
repository configuration. Versioned, slotted and USE-dependency world atoms are
reduced with `portage_dep::parse_atom` to `category/package`; `@set` lines are
skipped. A missing world file means an empty set, so nothing is bold.

## The viewer (`crates/sestante/src/elog_viewer.rs`, 2026-11-30)

- Dependency: `ratatui` 0.30.2 with `crossterm` 0.29, both pure Rust, added to
  `crates/sestante/Cargo.toml`. `THIRD-PARTY.md` tracks only portage-cli and
  asks for no entry for these, so none was added.
- Screen: one-line search, a table in the upper half, the selected log in the
  lower half, one status line. Column widths are 25/35/12/28 % and the table
  shows `Category | Package | Type | Date`; the Package cell of a world
  package carries `Modifier::BOLD` and no other cell is bold.
- `App` keeps the catalog (every file), the indices the filter keeps, the
  selection, the sort, the log text and a per-path cache of the `Type`; it
  reads no configuration and keeps no state across runs.
- Keys: `/` edits the search (`Enter`/`Esc` leave it, `Ctrl-U` clears it);
  `j`/`k`/arrows move the selection, `f`/`b`/PgDn/PgUp by ten, `g`/`G`/Home/End
  to the ends; `a`, `p`, `c`, `t` sort by Category, Package, Type, Date and a
  second press reverses; `r` reverses the current order; `Space` pages the log
  and wraps at the end; `q`/`Esc`/`Ctrl-C` quit. These are elogv 0.8.4's keys
  (`a` and `p` split elogv's alternating `a`; `c` keeps its class meaning).
- Starting order is `Date` descending (user spec 6; elogviewer 3.4's
  `_restoreWindowState` fallback). Changing to another column starts
  ascending, except `Date`, which starts newest first again. Category and
  Package compare case-insensitively and tie-break on the stamp, like
  elogviewer's `SortRole`; Type compares elogv's severity order, not elogv's
  `c` colour-pair integers (which put QA first).
- `tick()` re-runs the scanner every `POLL` (500 ms), rebuilds the catalog,
  reloads the world set, keeps the selected path when it is still shown and
  otherwise clamps the index. `Type` is read from a file once and cached,
  because an elog file's name is its timestamp.
- Test seam: the applet passes `elog::list` and `elog::class_counts` as the
  `ScanFn`/`CountsFn` function pointers, so the viewer module (crate-level, for
  the integration test) never names an applet-private module. `App` and its
  rows are `#[doc(hidden)]` public only for `tests/elogv.rs`.
- TestBackend evidence (`crates/sestante/tests/elogv.rs`):
  `viewer_shows_four_columns_with_the_newest_log_first` (headers, Date order,
  summary excluded, status count), `viewer_type_is_the_highest_class_present`,
  `viewer_sorts_by_every_column_and_reverses`,
  `viewer_search_filters_the_table`,
  `viewer_bolds_world_packages_and_nothing_without_a_world_file`,
  `viewer_starts_fresh_on_every_restart_and_writes_nothing` (root and HOME
  snapshots, default sort/filter/selection after a restart),
  `viewer_tick_adds_new_logs_and_keeps_the_selection`, plus the listing path
  (`help_documents_the_viewer_keys_and_the_terminal_rule`,
  `piped_use_keeps_the_listing`, `empty_directory_is_exit_1`).
- `elog.rs` change is visibility only: `pub(super)` -> `pub(crate)` so the
  crate-level viewer can call `list`/`class_counts`/`date`. No helper was
  added, so there is no `elog.md`; the scanner stays documented in `eread.md`.
- Not done, from the gap table: compressed elog files (`.gz`, `.bz2`, `.xz`),
  delete, read/important flags, in-TUI help, and elogviewer's `-p`.
