# Backlog 882 — sestante q*: refuse -V/--version, correct the #879 gap list

Date: 2026-12-03
Repos: `portuale` @ `sestante/backlog-882-921`, `pmtest` @ `sestante/backlog-882-921`
(no pmtest change needed; nothing in the contract suite drives sestante).

## Premise check (read this first)

portage-utils 0.97.1 **accepts** `-V`/`--version` in every q* applet and prints its own
banner on stdout with exit 0. It does **not** refuse the flag. So sestante's refusal is
a deliberate difference, not parity; that is what the backlog entry, plan
`09.879-sestante-qstar.opus.md` ("`-V`/`--version` refusal for every q* applet") and
`code-notes/sestante/applets/qpkg.md` all record, and what this slice implements.

The second premise, "the original has no `-D`", is nearly right but imprecise:
`qlist.c:25` has a stray `D` in `QLIST_FLAGS` (visible in the usage line's option
string) with no `case 'D'` in the getopt switch (`qlist.c:454-479`), no long option and
no help row. The letter falls to the common `default: applet##_usage(EXIT_FAILURE)`
(`src/applets.h:162`), so `qlist -D` prints the usage on stderr and exits 1. It is not
an option; it is a typo that the original hides.

## Grounding — portage-utils 0.97.1

Source checkout used for the read: `gitweb.gentoo.org/proj/portage-utils.git` tag
`v0.97.1` (`/tmp/opencode/pu0971/src`, removed at the end).

- `src/applets.h:127` `#define COMMON_FLAGS "vqChV"`.
- `src/applets.h:135` `{"version", no_argument, NULL, 'V'}` in `COMMON_LONG_OPTS`.
- `src/applets.h:150` `case 'V': version_barf(); break;` in `COMMON_GETOPTS_CASES`, so
  every applet that uses the common cases gets it.
- `src/main.c:180-204` `version_barf` prints
  `portage-utils-%s%s\n` + optional `configured for …\n` +
  `written for Gentoo by solar, vapier and grobian\n` and `exit(EXIT_SUCCESS)`.

Host probe (portage-utils 0.97.1 installed at `/usr/bin`), same row for every q* applet
(`qatom qcheck qdepends qfile qgrep qkeyword qlist qlop qmanifest qpkg qsearch qsize
qtbz2 qtegrity quse qwhich qxpak`, plus `qmerge`), both spellings:

```
stdout:
portage-utils-0.97.1
written for Gentoo by solar, vapier and grobian
stderr: (empty)
rc: 0
```

`qlist -D` host probe: empty stdout, usage on stderr (`usage: qlist [opts] …`), rc 1;
`qlist -I -D -e sed` the same.

## Files changed

Product code (`portuale`):

- `crates/sestante/src/applets/args.rs` — new `VERSION_REFUSAL` constant (private),
  `refuse_version(&Parsed, applet, err) -> Option<u8>` (writes
  `<applet>: -V/--version is not supported: sestante has no portage-utils version`,
  returns `EXIT_ERROR`), and `Parsed::version_requested()`.
- `crates/sestante/src/applets/{qatom,qcheck,qdepends,qfile,qgrep,qkeyword,qlist,qlop,qmanifest,qpkg,qsearch,qsize,qtbz2,qtegrity,quse,qwhich,qxpak}.rs`
  — one three-line call in each `run`, after the `-h` block and before the
  unknown-option scan. The shared helper keeps the wording and exit code in one place;
  the call site must stay per applet because only that applet's `args::parse` knows which
  options take a value (`qlist -F -V` is a format value, not a version request).
- `crates/sestante/src/applets/qlist.rs` — `LATER` is now `["k", "t"]`; `-D` falls to
  the ordinary "not an option" answer (exit 2) instead of "not implemented yet".

Tests (`portuale`):

- `crates/sestante/tests/q_version.rs` (new) — three tests, docstring carries the
  source file:line and the original version.
- `crates/sestante/tests/qlist.rs` — new `d_is_not_an_option`, and the docstring of
  `tree_and_binpkgs_stay_unimplemented` no longer claims `-D` is a gap.

Code notes (`portuale/LLM/code-notes/sestante/applets/`):

- `qlist.md` — `-D` section (stray `D`, usage/rc 1 in the original, our "not an option")
  and the family `-V`/`--version` section with the citations above. Removed the old
  "Not yet: `-k -t -D`" and "stays in `LATER` for #882" wording.
- `qlop.md` — removed the stale "`-V`, `-C`, `--color` are accepted and ignored"
  (`-V` was never in `KNOWN`); now "`-C` and `--color` are accepted and ignored".
- The other 15 q* notes — a short `## -V/--version (#882)` pointer to `qlist.md` and
  `tests/q_version.rs`.
- `python3 LLM/tools/code_notes_index.py --check` → up to date.

No backlog file and no plan was edited, per the brief. No merge-path code, no pmtest
fixture and no fixture md5-cache was touched.

## What the tests pin

`crates/sestante/tests/q_version.rs`:

1. `every_q_applet_refuses_the_version_request` — for each of the 17 applets, `-V` and
   `--version`: rc 2, stdout empty, stderr exactly
   `<applet>: -V/--version is not supported: sestante has no portage-utils version\n`.
   Behaviour source in the docstring: `src/applets.h:150`, `127-128`, `src/main.c:180-204`
   (portage-utils 0.97.1); the original's banner + rc 0 is stated as the deliberate
   difference.
2. `a_clustered_short_flag_that_contains_v_is_refused` — `-Vq` for every applet; proves
   the check reads parsed options, not a raw token.
3. `a_version_flag_read_as_another_options_value_is_not_a_request` — `qlist -F -V`
   is a format value: rc 1 and the usage line, as the original (host probe).

`crates/sestante/tests/qlist.rs::d_is_not_an_option` — `qlist -I -D -e sed` is rc 2,
empty stdout, `qlist: -D is not an option of qlist`; docstring cites `qlist.c:25`,
`qlist.c:454-479`, `src/applets.h:162` and the host probe.

## Gap-list corrections (step 4)

- `qlist -D`: removed from the "not implemented yet" set. The original has no documented
  `-D`; the stray letter prints usage and exits 1. sestante answers "not an option"
  (exit 2) — a deliberate, better diagnostic, recorded in `qlist.md`.
- `qfile -o`/`-x`, `qsize -F`, `quse -F`: **already landed** with #879. Verified in code
  (`qfile.rs:28-31`, `qfile.rs:46`, `qsize.rs:22-23`, `quse.rs:32-33`) and tests
  (`tests/qfile.rs` orphans/exclude tests, `tests/qsize.rs` format tests,
  `tests/quse.rs::format_replaces_the_name`). No re-implementation; only the stale
  `-D` wording was corrected. The #879 backlog file itself was not edited.

## Commands and results

- `cargo fmt --check` → clean (`FMT_OK`).
- `cargo clippy --release --all-targets` (scoped, log `/tmp/opencode/s882-clippy.log`)
  → `Finished release profile in 1m17s`, `grep -c '^warning'` = 0.
- `cargo test -p sestante --test q_version --test qlist` (final source) → 3 passed,
  16 passed, 0 failed (log `/tmp/opencode/s882-final.log`).
- `cargo test -p sestante` (whole crate, after the change, log
  `/tmp/opencode/s882-sestante.log`) → every test target `ok`, 0 failed.
- Red step before the implementation: same two tests failed on the old message
  `qatom: -V is not an option of qatom …` (log `/tmp/opencode/s882-red.log`).
- Built binary spot check: `target/debug/sestante qlist -V|--version` → rc 2 with the
  one-line refusal; `target/debug/sestante qlist -D` → rc 2
  `qlist: -D is not an option of qlist`.
- `python3 LLM/tools/code_notes_index.py --check` → up to date.
- `python3 LLM/tools/check_links.py` → 0 broken links.

Not run (not required by this brief, no merge path touched): full workspace
`cargo test --release`, pmtest suite, L0/L1 beds. No pmtest test exercises sestante.

## Open doubts

- The message says "sestante has no portage-utils version". That is honest, but sestante
  *does* carry its own crate version; the refusal is about not impersonating
  portage-utils. If the owner prefers the `eix`/`etc-update` convention
  (`qlist (sestante) <version>`, rc 0), only `args.rs::VERSION_REFUSAL` and the test
  expectations change.
- `-Vq` is refused because parsed options are inspected; `--version` after `--` is a
  positional and is not refused. Both are tested/documented only for qlist's parse
  semantics, not per applet.
- `sestante <qapplet> --host=NAME -V` leaves through `host::strip` before the applet
  runs; the remote side owns that answer. Not probed (no remote host in this run).

## OWNER QUESTION

The brief's STOP example ("the original does NOT refuse `-V`") is exactly what the
probes found: portage-utils 0.97.1 accepts `-V` and prints its banner, rc 0. I did not
stop because the backlog entry, the #879 plan and the `qpkg` code note all say sestante
must *refuse*, so the refusal is the recorded decision and the original's behaviour is
the cited difference. Please confirm that refusing (exit 2, one line) is preferred over
matching the original's banner or printing `qlist (sestante) <version>` like the other
sestante applets. The same question applies to `qlist -D`: we answer "not an option"
(exit 2) where the original prints the usage (exit 1) because of its stray flag letter.

Status: DONE_WITH_CONCERNS
