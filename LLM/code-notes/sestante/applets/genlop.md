# crates/sestante/src/applets/genlop.rs

Behaviour taken from genlop 0.30.12 (Perl, host `/usr/bin/genlop`), read for
behaviour only and compared on the real host `emerge.log` (299k lines).

## fn run

Options done: `-e -f -g -l -n -r -s -S -t -u -v -h --date` and the long
spellings genlop has (`--list --time --unmerge --search --gmt --rsync
--nocolor --version --help`). `-c -i -p -q` (and long forms) answer "not
implemented yet", exit 2: they need `/proc`, the installed-package tree,
`emerge -p` output or the network. Exit: 0 something shown, 1 nothing
matched, 2 usage or I/O error (genlop exits 0 for "no merge found" and 255 for
bad options). Messages for "no merge found" go to stderr, text kept.
No arguments prints the usage on stderr, exit 2 (genlop prints help, exit 0).
`--root` gives `<root>/var/log/emerge.log`; `EMERGE_LOG_DIR` is not read
(genlop asks `portageq`). `-f` may repeat; files are read oldest first by
their first timestamp; `using logfile FILE` is printed per `-f` (not in JSON).
No colour, `-n` is accepted and does nothing. No gzip/bzip2 logs.

## fn Matcher::new

Argument shapes as in genlop: `name` (any category, exact name, any version),
`cat/` , `cat/name`, `cat/name-ver` (version must be complete for a merge, a
prefix is enough for an unmerge line), `-s` raw regular expression (`=` prefix:
no version part). Case insensitive unless `-S` (which, as in genlop, works
without `-s`). Literal parts are regex-escaped (genlop only escapes `+`, so
`.` in a name matches anything there). Version split is at the first `-digit`
(genlop split at every one and dropped the tail after the second).
Matching is on `category/pf`, not on the whole log line.

## fn show_pass

Deliberate differences from genlop:
- `-u` alone lists the unmerges only; genlop also lists every merge under the
  heading "packages unmerged".
- `-l` and `-u` take package arguments as a filter; genlop ignores them.
- The heading is printed before the first row; genlop prints it with the first
  merge, so an unmerge earlier in time appeared above the heading.
- Merge time is end minus start of the same operation (counter pairing from
  `emergelog`); genlop uses the last start line matching the pattern, which is
  another package's start with `-s` or a category argument.
- A merge to any ROOT counts; genlop matches only `to /`.
- A completed line with no start line is not listed (genlop lists it, with a
  stale start time).
- A `Unmerging` line without its success line is not listed.
- Same-second rows: cleaning inside a merge first, then by start; genlop uses
  file order, so a few rows at one second can swap.
- Days in a duration are the real day count (genlop took days modulo 7).
- `--date` is ours: `now today yesterday tomorrow`, `N unit ago`,
  `YYYY-MM-DD`, `YYYY/MM/DD`, `YYYYMMDD`, `MM/DD/YYYY`, `Nov 15 2023`, with an
  optional `HH:MM[:SS]`; genlop takes any Date::Manip text. The filter is on the
  time the operation ended; genlop filters lines, which broke `-t` when the
  start line fell outside. Future date: error, exit 2 (genlop dies).
- An unreadable `-f` file is an error; genlop warns and falls back.
- `-v` prints one line of our own.
- `--json`: one object per row (`event` merge/unmerge/sync, `timestamp`,
  `time`, `package`, `merge_seconds` for merges); no headings.
