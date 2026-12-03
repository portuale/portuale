# crates/sestante/src/applets/emergelog.rs
Reads `emerge.log` into the merge, unmerge and sync operations the log applets use (#857, slice S4).

## enum Kind / struct Op / struct Invocation / struct Log
- `Kind` distinguishes a user merge, a user unmerge, an autoclean unmerge and a sync. `Op` keeps the start and optional end timestamps, the `category/pf` (or repository for a sync) and the merge counter; `elapsed` is the difference. `Invocation` is one `*** emerge` line with its time. `Log` keeps both lists in file order, unknown lines dropped.

## fn parse
- Each line must start with an integer timestamp and `:`; a line without one is skipped. The recognised prefixes are portage-utils' (`qlop.c:409-1366`, `do_emerge_log`; the prefix checks are at `:473`, `:489`, `:551`, `:682`, `:731`):
  - `  >>> emerge (X of Y) CAT/PF to ROOT` opens a merge, `  ::: completed emerge (X of Y) …` closes the open merge with the same full id (counter and tail), using the last one opened.
  - ` === Unmerging... (CAT/PF)` (one leading space) is a user unmerge, `  === Unmerging... (CAT/PF)` (two) an autoclean; `  >>> unmerge success: CAT/PF` closes the last open one with that name.
  - `  === sync` opens a sync and ` === Sync completed for|with REPO` closes it and names the repository; these are the prefixes portage-utils tests (`qlop.c:681-683`).
  - `  *** emerge …` is recorded as an invocation, not an operation.
- Only a start with no matching end is left open (`end == None`); qlop's "finished operations only" and genlop's different pairing are their own notes' subjects (`qlop.md`, `genlop.md`).
- The real host `emerge.log` (299k lines, 2026-11-29/30) is the comparison source; genlop 0.30.12 and portage-utils 0.97.1 agree on these prefixes.
- Unit test: `pairs_starts_with_their_ends` covers a merge with an end, an autoclean with an end and a merge left open.

## fn local_stamp
- `%Y-%m-%dT%H:%M:%S` in the local time zone, falling back to the raw timestamp when chrono cannot represent it. Shared by `qlop` and `genlop` for their human-readable times.
