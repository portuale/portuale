# Backlog 891 — sestante `dispatch-conf` `cvs_only` parity

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (both repos; no commit made)
Scope: `crates/sestante/src/applets/dispatch_conf.rs`, `crates/sestante/tests/etc_update.rs`,
`LLM/code-notes/sestante/applets/dispatch_conf.md`.

## Grounding: the original predicate

Source of truth: Portage 3.0.83, installed `dispatch-conf`
(`/usr/lib/python-exec/python3.14/dispatch-conf`), read 2026-12-03. Version confirmed with
`python3 -c 'import portage; print(portage.VERSION)'` → `3.0.83`.

In `f` (the per-target auto rule), lines 266–292:

- line 266: `mystatus, myoutput = diff(conf["current"], newconf)` — a unified diff.
- lines 274–275:
  `mylines = re.findall("^[+-][^\n+-].*$", myoutput, re.MULTILINE)`.
  Only lines beginning with `+` or `-` count, and the *second* character must be neither a
  newline nor `+`/`-`. So `+++`/`---` headers are excluded, as are bare `+`/`-` (empty) lines,
  and changed content whose own text starts with `+` or `-`.
- lines 277–280:
  `cvs_header = re.compile("# [$]Header:")`;
  `cvs_lines = list(filter(cvs_header.search, mylines))`;
  `same_cvs = len(mylines) == len(cvs_lines)`.
  The match is the literal substring `# $Header:`; `$Id:` is never matched.
- line 290: `same_cvs = same_cvs and self.options["replace-cvs"] == "yes"`.

So the exact original predicate is: **every counted `+`/`-` diff line contains `# $Header:`**.
The admin-facing config comment (`/etc/dispatch-conf.conf` line 45, from `sys-apps/portage`)
says "Automerge files comprising only CVS interpolations (e.g. Header or Id)", so `Id` is
documented but not implemented in 3.0.83.

The port's diff (`line_diff`) is an LCS content diff: it emits only ` `, `+`, `-` lines and no
`+++`/`---` headers. It also emits a bare `+`/`-` for an added/removed empty line.

## Decision (parity with a documented safety tightening)

Adopt the comment form; keep `$Id:` as the already-recorded deliberate difference.

1. **Require the `# ` comment prefix.** A changed line counts only when, after its `+`/`-`
   marker and leading whitespace, it begins with `# $Header:` or `# $Id:`. A config value that
   merely contains the keyword (e.g. `key=$Header: v$` or `other=1 # $Header: v`) no longer
   counts. This closes the reported laxness (`contains` anywhere) and matches the original's
   requirement that the line carry the CVS comment.
2. **`# $Id:` stays accepted** — deliberate, documented difference. The source implementation
   only matches `$Header`, but the shipped config explicitly names `Id`, and an `$Id`
   interpolation is the same kind of revision churn. Users are not worse off: the rule exists to
   auto-apply exactly this class of change. This was already recorded in the code note before
   this slice; it is not changed here.
3. **No header filter is added, and header-like content lines are *not* treated as headers.**
   Because `line_diff` has no `+++`/`---` headers, there is nothing to exclude. A genuine changed
   content line whose text begins with `++`/`--` renders as a header-looking `+++`/`---` line;
   the original's second-character regex silently drops it from `mylines`, so Portage can
   auto-install a change it never inspected. Here it makes `cvs_only` false and leaves the target
   pending. The same applies to a changed empty line (bare `+`/`-`), which the original ignores.
   Rationale: silently installing an uninspected change is the one outcome a config-protect tool
   must avoid; a pending prompt is the safe alternative. This is a deliberate difference.

No undecidable point remained, so `NEEDS_CONTEXT` was not needed.

## Red

A new integration test, `dispatch_auto_requires_the_cvs_comment_prefix`, builds a target whose
only differences are a keyword in a value (`key=$Header:`) and a keyword after a mid-line `#`
(`other=1 # $Header:`), with `auto-merge=no` so only the `replace-cvs` rule can act. Against the
old `contains` predicate the test fails: the applet merges and archives the target (observed
failure output showed the installed bytes and `config-archive/…/pkg` + `pkg.dist`). The temporary
revert used to prove this was undone; the file now holds the new predicate.

## Green

`fn cvs_only` now uses `let text = rest.trim_start();` and accepts only
`text.starts_with("# $Header:") || text.starts_with("# $Id:")`; every other changed line returns
false, and `changed > 0` still requires at least one match. The rest of the function (UTF-8 gate,
marker strip, shared `line_diff`) is unchanged, and the merge path is untouched.

Tests added in `crates/sestante/tests/etc_update.rs`, each with a source/version docstring:

- `dispatch_auto_requires_the_cvs_comment_prefix` — value keyword and mid-line `#` stay pending;
  snapshot unchanged. (The red test.)
- `dispatch_auto_merges_a_header_comment` — a `# $Header:`-only refresh merges.
- `dispatch_auto_merges_an_id_comment` — a `# $Id:`-only refresh merges (deliberate difference).
- `dispatch_auto_does_not_read_header_like_lines_as_cvs` — a `--`/`++` content change beside a
  `# $Header:` refresh stays pending, i.e. it is not skipped as a header.

## Verification

- `cargo fmt --check` → clean.
- `cargo clippy --release --all-targets` (whole workspace) → finished with zero warnings.
- `cargo test --release -p sestante --test etc_update` → 59 passed, 0 failed (includes all 15
  `dispatch_auto_*` tests).
- No L0/L1 bed run: config-file applet, not the package merge path; no merge-path change.
- No live-system writes; only scratch `--root` trees under `target/tmp`.
- `python3 LLM/tools/code_notes_index.py` run after the note edit.

## Code note

`LLM/code-notes/sestante/applets/dispatch_conf.md` gains `## fn cvs_only: the # $Header: comment
form (#891)` with the file:line grounding, the three decisions above and the pinning tests. The
older `## fn process (#865)` sentence that described the lax predicate was corrected to point at
the new section.

## Files changed

- `crates/sestante/src/applets/dispatch_conf.rs` — `fn cvs_only` predicate and doc comment.
- `crates/sestante/tests/etc_update.rs` — four tests.
- `LLM/code-notes/sestante/applets/dispatch_conf.md` — new section, one stale sentence fixed.
- `LLM/code-notes/INDEX.md` — regenerated by the indexer.

Status: DONE
