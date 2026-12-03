# crates/sestante/src/applets/qlop.rs
`qlop` over `emerge.log` (#857, slice S4). Parsing is in `emergelog.rs`. Output checked against the host's portage-utils `qlop` on a 300k-line log: byte-identical for `-l -t -tv -tH -tM -te -tq -a -av -c -cH -p -pv -E -Ev -q -E -u -U -s -d ...` (2026-11-29).

## fn run
- Only finished operations are listed (a merge with no `::: completed` is absent), like the original.
- Deliberate differences: a missing log or `-w` file exits 2 (the original exits 0 with a message); `-r` (running merges) exits 2 "not implemented" because it needs `/proc` and the clock; names with globs (`gc*`) are an invalid atom; an empty `-w` file means "atoms given, none match"; the original's rule that a line with an older timestamp than the one before it is ignored is not applied; `-C` and `--color` are accepted and ignored.
- `-l` with no `*** emerge` line at all shows nothing.
- `-F` applies to merge, unmerge and prediction labels; `-E` always shows `cat/pf`.

## fn settle
Defaults and conflicts in the order of the original: no mode flag gives merge, unmerge and time (sync when no atoms, last run when no `-d`); `-c` implies `-a`; `-a`/`-p`/`-c` drop `-t`; `-H` drops `-M`; `-s` is dropped with atoms; `-l` is dropped with `-d` (silently under `-E`). Warning texts match the original except `-H`/`-M`, which omits its joke suffix. `-q` silences warnings.

## fn averages
Order: merges, then unmerges, then syncs; names without regard to case; for one name, newer versions first. Ties between equal versions are not ordered like the original (seen on `-cv`, one pair of rows).

## fn predict
History is the average per full version. A versioned atom with a history entry of that version gives that average. Otherwise the two newest entries not above the atom give `newest + (newest - previous)`, and one entry gives itself. The original treats "same version, other revision" and "different versions" in two branches; both are one rule here. No clamp, so a result can be below zero like the original.

## fn rows
`-d` bounds the start of an operation with the first date and its end with the second date (matches the original: an operation must end inside the window).

## fn merge_status
`-E` status: the old version is the autoclean unmerge of the same `cat/pn` that starts while the merge runs; same version is `R`, newer is `U`, older is `UD`; no autoclean is `N`; an explicit unmerge is `D`.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
