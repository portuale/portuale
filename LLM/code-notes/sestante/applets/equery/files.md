# crates/sestante/src/applets/equery/files.rs
gentoolkit 0.8.2 `equery files`: the files a package installed, as its `CONTENTS` records them.
## fn run
Reads only `CONTENTS` of the installed package. Options: `-m`, `-s`, `-t`, `--tree`, `-f RULES`, `-e/--exact-name` (accepted and ignored: exact matching is already the default, as in the original).
Rules `dir obj sym dev path doc man info fifo cmd conf` all work.
Exit 1 when a query matches no package (the run stops there); gentoolkit also exits 1.

## struct ConfPaths / fn ConfPaths::under
`-f conf` is gentoolkit's `filter_by_conf` (`equery/files.py:195-208`): only `obj` rows whose path starts with a `CONFIG_PROTECT` entry and with no `CONFIG_PROTECT_MASK` entry, both lists `os.path.normpath`ed.
The lists come from `useflags::profile_config` (`portage_profile::resolve_config`): the embedded `make.globals` (`CONFIG_PROTECT="/etc"`, `CONFIG_PROTECT_MASK="/etc/env.d"`, `cnf/make.globals:134-135`), then the profile chain and `make.conf` (sourced as shell), then the calling environment as the last fold source (`Config::resolved_incremental`, Portage's `INCREMENTALS`): `-*` clears the stack, `-tok` removes one entry. `--root` is both the config root and `eroot`; nothing is written.
Matching is the original's `str.startswith` on raw prefixes, not a path-component check: `/etc` also matches `/etcfoo`, and a mask entry wins even when a protect entry is longer. Kept for parity.
`--tree` drops every filter (`files.py:308-310`), so `run` reads the configuration only when the conf rule can actually apply.

## fn normpath
POSIX `normpath` applied to each `CONFIG_PROTECT[_MASK]` entry before matching: collapses repeated slashes, drops `.`, folds `..` lexically, drops a trailing slash. The trailing slash matters because the lists are compared as string prefixes, so a `/srv/cfg/` entry must become `/srv/cfg`. A leading `//` is collapsed to `/` (Python preserves two; no config file uses one).

## fn tree_wins, struct Filters / fn fits
`tree_wins` is `--tree` in text output; JSON keeps the filters, as the original's tree mode is text-only. `Filters` carries the three things a rule reads besides the row: the `path` rule's holder dirs, `$PATH` for `cmd`, and the `ConfPaths` for `conf`.

## fn show
Rows are sorted by full path. Symlink targets print only in verbose mode, except in `--tree`.
Dir, sym, dev and fifo rows keep the blank `-s`/`-m` columns, like gentoolkit, so lines end in spaces.
`--tree` ignores filters: first-level dirs at one space, deeper dirs `> /name` with three spaces per
level, files `+ name`. Depth comes from the path, not from a running state.

## fn stamp
Intentional difference: the `-s` time is UTC, gentoolkit prints local time (same on a UTC host).
No time-zone database is read.

## Other differences from gentoolkit 0.8.2
* The header of a qualified query is ` * Searching for cat/name ...`, not `name in cat`.
* Between several queries one blank line is printed before each later query; gentoolkit prints
  its blank line in an odd place (after the last package).
* `-f cmd` uses `$PATH` as given; gentoolkit's quirk of an empty answer when `/bin` is missing
  is not copied.
* The error text is `equery files: no installed package matches 'x'` (no `!!!`).
* A configuration that cannot be read (no repository to anchor it) protects nothing, so `-f conf`
  prints no rows; gentoolkit always has `portage.settings` and would still use its defaults.
