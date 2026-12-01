# crates/sestante/src/applets/equery/files.rs

## fn run
Reads only `CONTENTS` of the installed package. Options: `-m`, `-s`, `-t`, `--tree`, `-f RULES`, `-e/--exact-name` (accepted and ignored: exact matching is already the default, as in the original).
Rules `dir obj sym dev path doc man info fifo cmd` work; `-f conf` answers "not implemented yet"
(exit 2) because it needs `CONFIG_PROTECT` from make.conf and the profile.
Exit 1 when a query matches no package (the run stops there); gentoolkit also exits 1.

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
