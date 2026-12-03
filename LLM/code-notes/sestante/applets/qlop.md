# crates/sestante/src/applets/qlop.rs
`qlop` over `emerge.log` (#857, slice S4). Parsing is in `emergelog.rs`. Output checked against the host's portage-utils `qlop` on a 300k-line log: byte-identical for `-l -t -tv -tH -tM -te -tq -a -av -c -cH -p -pv -E -Ev -q -E -u -U -s -d ...` (2026-11-29).

## fn run
- Only finished operations are listed (a merge with no `::: completed` is absent), like the original.
- `-r` (running merges) reads `<root>/proc` and the unfinished merge starts; see `fn running_view, running_atoms`.
- Deliberate differences: a missing log or `-w` file exits 2 (the original exits 0 with a message); names with globs (`gc*`) are an invalid atom; an empty `-w` file means "atoms given, none match"; the original's rule that a line with an older timestamp than the one before it is ignored is not applied; `-C` and `--color` are accepted and ignored.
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

## fn running_view, crate::running::running_atoms (#920)
Grounding: portage-utils 0.97.1 `qlop.c` `probe_proc` (`:1368-1520`) and the running block (`:1018-1145`); host probes in `LLM/evidence/09.889/t14-capture.txt` (fake `emerge.log` + `exec -a "[sys-apps/sed-4.10] sandbox" sleep`), read 2026-12-03.
- `running_atoms(root) -> Option<Vec<(String, String)>>` reads `<root>/proc` only, never the host `/proc`. Pids are numeric and oldest first. Two probes per pid: a `cmdline` whose first byte is `[` and where `] sandbox` follows the closing bracket (the sandbox process title; the atom keeps its version), else the numeric links under `<pid>/path` (when that directory exists) or `<pid>/fd`: a target ending `/temp/build.log` under `/portage/`, or `<cat>:<pf>:YYYYMMDD-HHMMSS.log`, after stripping a `.log.<suffix>` compression suffix (`:1436-1470`). `None` means `<root>/proc` does not exist.
- `-r` joins the probe atoms to the log's unfinished merges (`Kind::Merge`, `end` none), by category and name (the original clears the version on probe atoms, `:1544-1551`), keeps only starts younger than 10 days (`:1026-1029`), and prints newest start first, one row per `category/name` (dedup, bug #701392). Row: `<date> >>> <cat/PN|PF with -v>[: <elapsed> with -t]... [(X of Y) ]ETA: unknown`; `-M` makes the date epoch seconds (`fmt_date`, `:210-223`), `-H` human/`-M` machine elapsed (`fmt_elapsedtime`, `:226-301`). Exit is always 0 for `-r`, even with no rows (`qlop_main` returns `EXIT_SUCCESS`).
- Probes absent: `None` warns `/proc doesn't exist, running merges are based on heuristics`; `Some(empty)` warns `insufficient privileges for full /proc access, running merges are based on heuristics` only when `geteuid() != 0`. In both cases the rows come from the log alone, as the host does. `-q` silences both.
- Hidden `--now=EPOCH` (the shared `args::now`) pins the clock for the cut-off, the `-t` elapsed and the default date; `args::now` is the one clock seam.
- `-r` skips the default `-slumt` block (`qlop.c:1671-1692`) and drops `-a`/`-p` (or `-c`) with the original's warning; `-H`+`-M` still drops `-M`.
- Deliberate differences: the ETA is always `unknown` (the original weighs the running row against the completed-merge averages and can print a real ETA plus `(longest run)`/`(average run)`); the 10-day cut-off is measured from `--now` (the original's `-d` start when given); a `path`-less pid directory is skipped like any unreadable one.
- Pinned by `r_lists_the_running_merge_from_proc`, `r_finds_a_merge_by_its_build_log_fd`, `r_ignores_a_bracket_token_not_at_the_start`, `r_ignores_a_pid_without_cmdline`, `r_with_nothing_running`, `r_without_proc_falls_back_to_the_log` and `missing_log_is_exit_2`.
- `genlop -c` keeps its own `sandbox_targets`/`sandbox_pkg` (see its note): its fixture is the lenient `sandbox\0[cat/pf]\0` shape and it matches by name only, which the strict qlop probe rejects; sharing it would change genlop's tests without a user-visible gain.

## fn merge_status
`-E` status: the old version is the autoclean unmerge of the same `cat/pn` that starts while the merge runs; same version is `R`, newer is `U`, older is `UD`; no autoclean is `N`; an explicit unmerge is `D`.

## `-V`/`--version` (#882)
- Answered with the sestante banner: `<applet> (sestante) <version>` on stdout, exit 0, stderr empty. The wording follows the convention `etc-update`, `dispatch-conf` and `eix` already use (`src/applets/etc_update.rs:59-61`, `src/applets/dispatch_conf.rs:156-162`, `src/applets/eix.rs:191-193`); the shared half is `args::write_version`, called after `-h` and before the unknown-option scan.
- Deliberate difference: portage-utils 0.97.1 prints its own `portage-utils-0.97.1` banner instead (`src/applets.h:150`, `src/main.c:180-204`, host probes 2026-12-03). sestante names itself and its own version rather than impersonating the original. Grounding and pinned rows: `qlist.md` `## -V/--version (all q* applets, #882)` and `crates/sestante/tests/q_version.rs`.
