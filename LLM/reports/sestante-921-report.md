# sestante #921 — `format.rs` edge: bad variables, unterminated `%{`, lone `%`

Date: 2026-12-03
Branch: `sestante/backlog-882-921` (portuale + pmtest)
Status: `DONE_WITH_CONCERNS` (see the end)

## Grounding

Source read from the released portage-utils tarball, not guessed: `/var/cache/distfiles/portage-utils-0.97.1.tar.xz`,
extracted to `/tmp/opencode/pu0971`. The host's `q --version` also answers `portage-utils-0.97.1`.

`libq/atom.c`, `atom_format_r` (function starts at line 1069, ends 1224) of portage-utils 0.97.1:

| site | lines | behaviour |
|---|---|---|
| loop / literal / `connected` | 1096-1106 | text before a `%` is emitted and `connected` cleared; a `%` at the cursor sets `connected` |
| `%{`/`%[` opener | 1108-1113 | reads up to the closing `}`/`]`; the brace form shows the value, the bracket form only a set value |
| unknown keyword | 1210-1211 | `append_buf(..., "<BAD:%.*s>", len, fmt)` — the written variable text |
| unterminated opener | 1214-1216 | `p = fmt + 1`: the opener is dropped **and one keyword character with it**, then the rest is literal |
| lone `%` | 1217-1219 | `p++`: the `%` is dropped; `p` still points at the literal segment, so that segment is re-emitted once per character |
| empty keyword | 1116 | `strncmp("CATEGORY", fmt, 0) == 0`, so `%{}` is `CATEGORY` |

Exact host output, probed 2026-12-03 with `ROOT` pointed at the test fixtures
(and `qatom -F` for the shared expander). Every row below exits **0**:

| format | host 0.97.1 | sestante now |
|---|---|---|
| `%{NOPE}` | `<BAD:NOPE>` (all five applets) | same |
| `%[NOPE]` | `<BAD:NOPE>` (all five applets) | same |
| `a%b` | `ab` | same |
| `%{}` | category (`sys-apps`) | same |
| `%{USE}` | `<unset>` | same |
| `%%` | empty | same |
| `abc%` | `abcbcc` (literal repeated per character) | `abc` |
| `%{PN`, `%[PN` | `N` (first keyword letter eaten) | `PN` |

The last two are deliberate differences, not accidents: `atom.c:1218` leaves
`p` on the literal segment instead of `fmt`, and `atom.c:1215` advances one
byte too far. The repo already refused to copy both in `qlist` (`qlist.md`);
the charter says a Portage difference matters only when the user is worse off,
and repeating output text is worse than dropping the stray `%` once. The
keyword text stays visible instead of losing its first letter. Both are
recorded in `format.md` `## fn expand (#857, #921)`.

## What changed

One shared implementation, as the entry asked, and less per-applet code:

- `crates/sestante/src/applets/format.rs`
  - `value` returns `Option<String>` instead of `Result`; an unknown name is
    `Some("<BAD:name>")` (both bracket forms), an empty name is `CATEGORY`,
    `USE` is `None` (`<unset>` under braces, nothing under brackets).
  - `expand` returns `String`; a lone `%` is dropped, an unterminated opener
    (and only the opener) is dropped and the rest is copied literally.
- Call sites updated for the infallible return: `qatom`, `qsearch`, `qkeyword`,
  `qfile`, `qsize`, `qdepends`, `qlop`.
- `qlist`'s local `expand_format` and its whole second expander were deleted.
  It now builds the `Split` for `category/pf:slot::repo` from the installed
  package and calls the shared `expand`; the sub-slot repeats the slot when the
  VDB has no `/`, preserving the existing grounded `%{SUBSLOT}` row. `qlist`
  also gains `%[X]`, which upstream supports.
- `quse` keeps its local expander: it implements the `connected`
  `%[REPO]`/`%[SLOT]`/`%[SUBSLOT]` separators and prefix matching, and its note
  already records why unifying it is a separate decision.

## Tests

Per-applet integration pins, all grounded in the host probes above. Each one
targets a row the previous implementation did not produce (qsize/qfile/
qdepends answered exit 2; qlist printed `%[NOPE]` and `%{PN` literally):

- `crates/sestante/tests/qsize.rs` — `format_edges_print_inline` replaces the
  old `unknown_format_variable_is_an_error` (exit 2). Rows: `%{NOPE}`,
  `%[NOPE]`, `a%b`, `abc%`, `%{PN`; rc 0, empty stderr.
- `crates/sestante/tests/qfile.rs` — `format_edges_print_inline`, same rows
  with `: /bin/sed` appended.
- `crates/sestante/tests/qdepends.rs` — `format_edges_print_inline`, same rows
  with `: sys-apps/sed` appended.
- `crates/sestante/tests/qlist.rs` — `format_handles_brackets_and_malformed_text`:
  `%[CATEGORY]%[PN]`, `%[NOPE]`, `%{PN`, `abc%`. The existing
  `format_marks_unsupported_and_unknown_variables` (`%{NOPE}`, `%{USE}`,
  `%{}`) is unchanged and still passes.
- `crates/sestante/src/applets/format.rs` unit tests — replaced the old
  `unknown_variable_is_an_error` with `unknown_variables_print_bad_inline`,
  `a_lone_percent_is_dropped`, `an_unterminated_placeholder_loses_its_opener`,
  `an_empty_name_is_the_category`.
- The old exit-2 pin was updated deliberately: the entry asked for the inline
  rc-0 behaviour, so the test now asserts rc 0 and the exact row, with the
  deliberate-difference rationale in the doc comment.

## Verification

- `cargo fmt --check` → 0.
- `cargo clippy --release --all-targets` → 0 warnings.
- `cargo test --release -p sestante` → all unit and integration tests pass
  (including `qatom`, `qsearch`, `qkeyword`, `qlop`, `quse`, `qlist`, `qfile`,
  `qsize`, `qdepends`).
- Host probes 2026-12-03 of `qatom`, `qlist`, `qfile`, `qsize`, `qdepends`
  0.97.1 over the same fixture roots, producing the table above.
- `grep` in `../pmtest/pytests-contract-suite` found no `qlist`/`qfile`/`qsize`/
  `qdepends`/`qatom` references, so no contract-suite pin covers this slice and
  the full pytest suite was not run.

## Concerns

1. `python3 LLM/tools/code_notes_index.py --check` reports
   `LLM/code-notes/INDEX.md: stale, re-run code_notes_index.py`. The INDEX was
   already modified/stale in this worktree before this slice (many note files
   are uncommitted); per the brief, INDEX is left for the coordinator to
   regenerate.
2. The worktree had many uncommitted changes from earlier slices; this work
   builds on top and reverts nothing.
3. Remaining residue, recorded in `format.md`: upstream matches keywords by
   prefix (`%{SL}` → `SLOT`, `%{C}` → `CATEGORY`) and supports `BUILDID`; this
   expander still accepts only the full names plus `CAT`. Before this slice
   those were an error; they are now `<BAD:X>` inline. Not part of the three
   edges assigned here.
4. The two deliberate divergences on malformed text (`abc%`, `%{PN`) mean the
   output is not byte-identical to the host for nonsense formats; normal
   formats are unchanged, and the difference avoids reproducing the original's
   duplicated text and eaten letter.
