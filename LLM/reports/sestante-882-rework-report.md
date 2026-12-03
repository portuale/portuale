# Backlog 882 rework — q* `-V`/`--version` answers the sestante banner

Date: 2026-12-03
Repos: `portuale` @ `sestante/backlog-882-921` (worktree). `pmtest` @ same branch,
untouched: nothing in the contract suite drives sestante.
Owner decision implemented: q* applets accept `-V`/`--version` and report it as
part of sestante. The #882 refusal (exit 2, one stderr line) is superseded.

## Convention found (step 1, verified in code)

The form `<applet> (sestante) <version>` is already used by three applets, each
printing `env!("CARGO_PKG_VERSION")` on stdout and returning 0:

- `crates/sestante/src/applets/etc_update.rs:59-61` —
  `etc-update (sestante) {version}`
- `crates/sestante/src/applets/dispatch_conf.rs:156-162` —
  `dispatch-conf (sestante) {version}`
- `crates/sestante/src/applets/eix.rs:191-193` — `eix (sestante) {version}`

There is **no shared helper**: the same three lines are repeated per applet. The
rest of the older family is looser — `enalyze.rs:52-53`, `euse.rs:57-58`,
`imlate.rs:82-83` print `<applet> (sestante)` with no version, `equery/mod.rs:63-65`
adds a description (`equery (sestante) - Gentoo package query tool`),
`genlop.rs:21` is a sentence and `catalyst.rs:134` is a descriptive line. The
chosen form is the three-applet one, because the owner decision is to report the
sestante version.

Original (portage-utils 0.97.1, from `LLM/reports/sestante-882-report.md`):
`src/applets.h:127-128` (`COMMON_FLAGS`/`COMMON_LONG_OPTS`), `src/applets.h:150`
(`case 'V': version_barf(); break;`), `src/main.c:180-204` (`version_barf`
prints `portage-utils-0.97.1` + `written for Gentoo by solar, vapier and
grobian`, exit 0; host probes 2026-12-03). Reporting our own name and version
instead is the deliberate difference.

## Files changed

Product code:

- `crates/sestante/src/applets/args.rs` — `VERSION_REFUSAL` and `refuse_version`
  removed; new `write_version(p, applet, out) -> Option<u8>` writes
  `{applet} (sestante) {CARGO_PKG_VERSION}` to stdout and returns `Some(0)`.
  `Parsed::version_requested` kept (its doc points at `write_version` now), so
  option parsing, `-Vq` and `qlist -F -V` are unchanged.
- `crates/sestante/src/applets/{qatom,qcheck,qdepends,qfile,qgrep,qkeyword,qlist,qlop,qmanifest,qpkg,qsearch,qsize,qtbz2,qtegrity,quse,qwhich,qxpak}.rs`
  — the same call shape as before, one line per `run`:
  `if let Some(rc) = args::write_version(&p, "<applet>", out) { return rc; }`,
  still after `-h` and before the unknown-option scan. The per-applet call stays
  because only that applet's `parse` knows which options take a value
  (`qlist -F -V` is a format value).
- `qlist.rs` `LATER` (`k`, `t`) and `-D` handling untouched: `qlist -D` is still
  "not an option", exit 2.

Tests:

- `crates/sestante/tests/q_version.rs` — rewritten (was the refusal pin).

Code notes:

- `LLM/code-notes/sestante/applets/qlist.md` — the family `-V`/`--version`
  section now records the owner decision, the convention with the three
  `file:line` citations, the shared `args::write_version`, and the original's
  banner as the deliberate difference; the `fn run` line that said "refused by
  name" now says "prints the sestante banner".
- `LLM/code-notes/sestante/applets/{qlop,qatom,qcheck,qdepends,qfile,qgrep,qkeyword,qmanifest,qpkg,qsearch,qsize,qtbz2,qtegrity,quse,qwhich,qxpak}.md`
  — each `-V`/`--version` section: banner + convention citation + deliberate
  difference.
- `LLM/code-notes/sestante/applets/args.md` — heading renamed to
  `## fn write_version / Parsed::version_requested`, both bullets rewritten.
  This file is outside the literal `q*.md` boundary; it was changed because it
  documents the exact symbol that moved from refusal to banner (the repo rule is
  to read and keep a symbol's note true). `INDEX.md` was **not** written.

Stale text left alone (outside the boundary, plans/backlog):

- `LLM/code-notes/sestante/applets/qpkg.md:335` (plan excerpt) still says "Every
  applet must also refuse `-V`/`--version`".
- `LLM/09.879-sestante-qstar.opus.md:127` and the backlog entry `882. …refuse
  -V/--version…` describe the superseded refusal.
- `LLM/code-notes/sestante/applets/args.md:2` and the generated INDEX summary
  still say "the shared `-V`/`--version` refusal" (the index tool reads only the
  first two lines; changing that line would make `--index --check` fail until
  the batch regenerates `INDEX.md`, which this brief forbids).

## Tests pinned

1. `every_q_applet_answers_the_version_request` — for each of the 17 applets,
   `-V` and `--version`: rc 0, stdout exactly `<applet> (sestante) <version>\n`,
   stderr empty, and stdout does not contain `portage-utils`. Docstring cites
   `etc_update.rs:59-61`, `dispatch_conf.rs:156-162`, `eix.rs:191-193` as the
   sestante convention and `applets.h:127-128`, `applets.h:150`,
   `main.c:180-204` for the original banner it deliberately does not print.
2. `a_clustered_short_flag_that_contains_v_answers_the_version_request` — `-Vq`
   for all 17: rc 0, the same banner, empty stderr (proves the check reads parsed
   options; `src/applets.h:148-150` dispatches `V` first).
3. `a_version_flag_read_as_another_options_value_is_not_a_request` — `qlist -F
   -V` stays a format value: rc 1, empty stdout, `usage: qlist` on stderr
   (`qlist.c:470`; host probe).

## Commands and results

- Red before the change: `cargo test -p sestante --test q_version` → 2 failed on
  `qatom: -V/--version is not supported: …`, rc 2.
- Green after: same command → 3 passed, 0 failed.
- `cargo test -p sestante` → 49 test targets, every one `ok`, 0 failed
  (log `/tmp/opencode/s882r-test.log`).
- `cargo fmt --check` → clean (`FMT_OK`).
- `cargo clippy --release --all-targets` (scope `s882r-clippy`, log
  `/tmp/opencode/s882r-clippy.log`) → `Finished release profile in 6m52s`. One
  warning, `crates/sestante/src/applets/equery/has.rs:92` too many arguments
  (6/5): that file is another worker's uncommitted equery work, outside this
  boundary and untouched here. No warning from the files this slice changed.
- `cargo build -p sestante` and binary spot checks (`target/debug/sestante`):
  `qlist -V` → rc 0 `qlist (sestante) 300.83.0`; `qatom --version` → rc 0;
  `qlist -Vq` → rc 0 banner; `qxpak --version` → rc 0 banner;
  `qlist -F -V` → rc 1 usage; `qlist -D` → rc 2 `qlist: -D is not an option`.
- `python3 LLM/tools/code_notes_index.py --check` → up to date.
- `python3 LLM/tools/check_links.py` → 0 broken links.

Not run (not required by this brief): full workspace `cargo test --release`, the
pmtest suite and the L0/L1 beds. No merge-path code was touched and no pmtest
file changes (the suite has no sestante coverage).

## Open points

- Two naming styles now coexist in sestante: `<applet> (sestante) <version>`
  (this slice, `etc-update`, `dispatch-conf`, `eix`) and `<applet> (sestante)`
  without a version (`enalyze`, `euse`, `imlate`, `equery`). A later cleanup
  slice could unify them; changing them now is outside this brief.
- The three stale notes/plan lines listed above are for the closer or the owner
  of the plan files to fix; the backlog title for 882 still says "refuse".

Status: DONE
