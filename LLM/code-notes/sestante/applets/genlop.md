# crates/sestante/src/applets/genlop.rs
`genlop`: merge, unmerge and sync history from `emerge.log`, after genlop 0.30.12, plus `-c`, `-i` and `-p`.
Behaviour taken from genlop 0.30.12 (Perl, host `/usr/bin/genlop`), read for
behaviour only and compared on the real host `emerge.log` (299k lines).

## fn run

Options done: `-c -e -f -g -i -l -p -q -r -s -S -t -u -v -h --date` and the
long spellings genlop has (`--current --info --pretend --list --time
--unmerge --search --gmt --rsync --nocolor --version --help`). `-p` wins over
`-c`, and both win over the listing, as in the original (its loop checks
pretend before current, and both reset the targets). Exit: 0 something shown,
1 nothing matched, 2 usage or I/O error (genlop exits 0 for "no merge found"
and 255 for bad options). Messages for "no merge found" go to stderr, text
kept. No arguments prints the usage on stderr, exit 2 (genlop prints help,
exit 0). `--root` gives `<root>/var/log/emerge.log`; `EMERGE_LOG_DIR` is not
read (genlop asks `portageq`). `-f` may repeat; files are read oldest first by
their first timestamp; `using logfile FILE` is printed per `-f` (not in JSON).
`-q` is obsolete: parsed (also bundled) and ignored. No colour, `-n` is
accepted and does nothing. No gzip/bzip2 logs.
#876 (slices: show_current, show_pretend, show_info; tests in
`crates/sestante/tests/genlop.rs` over a hand-written `emerge.log`, a fixture
`/proc` tree and a fixture VDB, all under `--root`).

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

`rows` comes from `Opts`: with `-i` and none of `-t -l -e` only the header is
shown, as the original prints no merge rows for `-i` alone. Returns whether
anything matched (not whether rows were written), so `-i` can append its
section after a rowless header.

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

## fn show_current (#876, `-c`)

The running merges: sandbox processes under `<root>/proc` (pid-sorted
`cmdline` files containing `sandbox` with a `[category/name-version]` token,
what the original greps out of `ps`) joined to the unfinished merge starts in
the log. Output per target keeps the original's words and order (`Currently
merging X out of Y`, the package, `current merge time`, `ETA`), colours and
the trailing space dropped. The history average is the newest-ten mean with
the best and worst of ten dropped (`trimmed_mean`); `any time now.` once the
elapsed time reaches it, `unknown.` with no history. The elapsed time needs
the clock, so it is real time like the original and the `-c` tests pin it by
shape only; everything else is fixture-pinned. Exit 1 with the original's
`no working merge found` text (stderr here) when no sandbox process runs.
`--date` is parsed but ignored by `-c`, as the original scans the whole log.
JSON: `event` current with `package position of elapsed prediction`
(`prediction` null with no history).
Deliberate differences: the sandbox list comes from `<root>/proc`, never the
host `/proc`; a target with no log start is skipped with `no merge found`
(the original reads an unrelated start); no network (`-q` never fires the
linuxhowtos query); position counters that do not parse print `?`.

The sandbox scan stays local (`sandbox_targets`/`sandbox_pkg`), not the
qlop `-r` probe in `crate::running` (decided 2026-12-03, plan `09.889` T14):
genlop's fixture and its own behaviour are the lenient shape — any `[cat/pf]`
token in a `cmdline` that merely contains `sandbox`, matched by name only —
while the qlop probe requires the `[cat/pf] sandbox` title at the start or a
build-log link and keeps the version. Sharing the stricter probe would change
`-c` without a user-visible gain, so the two stay separate; the qlop path is
covered by `crates/sestante/tests/qlop.rs`.

## fn show_pretend (#876, `-p`)

One history average per pending package, summed to `Estimated update time`.
Targets are the arguments, or the piped `emerge -p` lines on stdin when there
are none (only read when stdin is not a terminal, so this never blocks); the
`[e...] cat/pkg-ver` line shape mirrors the original's match, and stdin lines
are echoed as the original echoes them. History is every finished merge of
the package, versions included. Only the last package decides between the
estimate and the `never merged` error, as in the original; both error texts
are kept, on stderr here, exit 1. No stdin and no arguments is the original's
`no pretended packages found`. Sub-minute totals word as `less than a minute`.
JSON: one `prediction` object per package with history, plus a
`pretend_total` object; no header line.
Deliberate differences: package arguments are ours (the original reads stdin
only, which an in-process test cannot feed); no network (`-q` never fires the
linuxhowtos query).

## fn show_info (#876, `-i`)

Totals and average over the matching finished merges (`Total builds`,
`Global build time`, `Average merge time`; the original's quirky `Global
build time of M merges.` suffix when some merges have no time; `Total merge
time unknown.` when none has), then the installed ebuilds (`show_installed`:
last `completed` line as `Install date`, `USE` with the enabled flags plain
and the rest negated, `CFLAGS`/`CXXFLAGS`/`LDFLAGS` from the VDB files; `none
installed.` when the package is not installed). The head and the install scan
use the last match, as the original uses the last start line. VDB and log
both live under `--root`; an unreadable VDB counts as not installed (the
original dies). `Install date: unknown` when the log never completed that
exact version (the original prints empty). USE/IUSE split on whitespace (the
original splits on single spaces). JSON: an `info` object (`average` null
unless several timed merges) and one `installed` object per ebuild.
Deliberate differences: rows hidden without `-t -l -e` only (the original's
row rule); `-l -i` with no package argument lists without an info section
(the original's degenerate `-l` target is not repeated); merge-time rows of an
unmerge-only selection stay hidden as they are without `-i`.
