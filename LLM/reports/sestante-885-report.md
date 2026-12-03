# Backlog 885 — sestante code notes: fill the missing entries

Date: 2026-12-03
Branch (both repos): `sestante/backlog-882-921`
Scope: documentation only. No product code, fixture, test, backlog file or plan
was edited, and no merge-path code was touched.

## 0. Inventory before the change

The notes are keyed by source file and carry a one-line summary on line 2
(the line `code_notes_index.py` puts after the `—` in `INDEX.md`). The brief
called these "`##` summaries"; mechanically they are the line-2 summary, and
the `##` sections below it were not empty. Exactly 22 sestante notes had that
line-2 summary blank, and these files had no note at all:

- `crates/sestante/src/common.rs`
- `crates/sestante/src/lib.rs`
- `crates/sestante/src/applets/args.rs`
- `crates/sestante/src/applets/pkgmatch.rs`
- `crates/sestante/src/applets/atom_split.rs`
- `crates/sestante/src/applets/emergelog.rs`
- `crates/sestante/src/applets/equery/mod.rs`
- `crates/sestante/src/applets/equery/query.rs`
- the `json` module (see §3)

The 22 blank summaries were in:

`applets/eclean.md`, `applets/emirrordist.md`,
`applets/equery/{belongs,check,depends,depgraph,files,has,hasuse,list,meta,size,uses,vis,which}.md`,
`applets/genlop.md`, `applets/qpkg.md`, `applets/qtbz2.md`,
`applets/qxpak.md`, `applets/useflags.md`, `host.md`, and
`test-scratch.md`.

## 1. Files added

All under `LLM/code-notes/sestante/`:

| File | Source |
|---|---|
| `common.md` | `crates/sestante/src/common.rs` |
| `lib.md` | `crates/sestante/src/lib.rs` |
| `json.md` | `crates/sestante/src/json.rs` |
| `applets/args.md` | `crates/sestante/src/applets/args.rs` |
| `applets/pkgmatch.md` | `crates/sestante/src/applets/pkgmatch.rs` |
| `applets/atom_split.md` | `crates/sestante/src/applets/atom_split.rs` |
| `applets/emergelog.md` | `crates/sestante/src/applets/emergelog.rs` |
| `applets/equery/mod.md` | `crates/sestante/src/applets/equery/mod.rs` |
| `applets/equery/query.md` | `crates/sestante/src/applets/equery/query.rs` |

Each note records what the module does, its key symbols, the behaviour source,
and the unit tests or integration tests that pin it. The `# <source path>`
first line of every new note was checked against an existing path.

The report itself is new: `LLM/reports/sestante-885-report.md`.

## 2. Files changed (the 22 summaries)

Exactly one line was added to each of the 22 files listed in §0: the summary
line between the `# <source path>` title and the first blank line. No section
body, heading or fact was changed. The new one-liners name the original tool and
version where the note already established it (`gentoolkit 0.8.2`, genlop
0.30.12, portage-utils), or say that the behaviour is sestante's own.

`LLM/code-notes/INDEX.md` was regenerated, so it now carries the nine new rows
and the 22 filled summaries. No other line of `INDEX.md` changed.

## 3. `equery json` in the brief

There is no `crates/sestante/src/applets/equery/json.rs` and there never was
(`git log --all --name-status` over the tree finds no such path). The only
`json` module is `crates/sestante/src/json.rs`; the equery modules call it
through `crate::json` (`belongs.rs`, `check.rs`, `depends.rs`, `files.rs`,
`list.rs`, `size.rs`, `uses.rs`, `which.rs`). The note was therefore written at
`LLM/code-notes/sestante/json.md`, and it states that there is no separate
equery JSON module. If the reviewer meant another file, it does not exist in
this tree.

## 4. Sources used, per note

- `common.md` — plan `09.857-sestante-multicall.opus.md` §1.3 (shared options)
  and §2 (JSON/exit contract); portage-utils 0.97.1 `applets.h:127-147` for the
  common `--root` long option and `main.c:782` for the `ROOT`-environment
  default; `ctx.md` for the read-only backend open.
- `lib.md` — plan §1.1 (multicall dispatch), §2 (exit 2 and the applet table);
  `host.md` and `common.md` for the two strips; the named tests in
  `crates/sestante/tests/applets.rs`.
- `json.md` — plan §2 (`--json` is sestante's own; JSON Lines); the #883 report
  `LLM/reports/sestante-883-report.md` for the check that gentoolkit 0.8.2 has
  no JSON mode, plus the module's own three unit tests.
- `applets/args.md` — portage-utils 0.97.1 `applets.h:127-147` and `main.h:116`
  (`GETOPT_LONG`) for the grammar, `applets.h:150` and `main.c:180-204` for the
  original's version banner; plan §2 for exit 2; `qlist.md`'s `-V` section and
  `crates/sestante/tests/q_version.rs` for the refusal.
- `applets/pkgmatch.md` — PMS §8.3 (package dependency specifications) and
  §7.2 (the `SLOT` variable's sub-slot); the two
  `portage_dep` entry points (`match_from_list`, `extended_cp_match`); the
  owner decision of 2026-11-29 recorded in `qlist.md`; `qfile.md`, `qgrep.md`,
  `qwhich.md`, `qpkg.md` and `query.md` for the per-caller use.
- `applets/atom_split.md` — PMS §8.3 (package dependency specifications,
  including §8.3.3 slot dependencies), §3.2 (version specifications) and §7.2
  (the `SLOT` variable's sub-slot); portage-utils 0.97.1
  `libq/atom.c:46-367` (`atom_explode_cat`) and `:222` (the PMS 7.2 sub-slot
  default); `qatom.md` for the visible `<unset>` consequence.
- `applets/emergelog.md` — portage-utils 0.97.1 `qlop.c:409-1366`
  (`do_emerge_log`), with the prefix checks at `:473`, `:489`, `:551`, `:682`
  and `:731`; genlop 0.30.12 and the real host `emerge.log` already recorded in
  `qlop.md` and `genlop.md`; the module's own unit test.
- `applets/equery/mod.md` — gentoolkit 0.8.2
  `equery/__init__.py:38-52` (`NAME_MAP`), `:263-292`
  (`parse_global_options`), `:295-298` (`print_version`), `:326-331`
  (verbose/pipe rule) and `:307-349` (global parsing and unknown module);
  plan `09.872-sestante-equery.opus.md` §0, §3 and §4 R6 for the kept
  difference (`equery -h <module>`).
- `applets/equery/query.md` — gentoolkit 0.8.2 `query.py:130-195`
  (`smart_find`), `:196-236` (`find`/`find_installed`), `:326-360` (regex in
  `category/name`) and `:410-417` (`_get_query_type`); `list_.py:142-145`
  (exact-name default) and `:207` (`smart_find`); plan `09.857` "Global
  Constraints" for the deterministic sort that gentoolkit does not promise.

No fact is marked "source unconfirmed": every note was settled from the source
module, its tests, the plan that introduced it, or the named original source.

## 5. Commands and results

```
python3 LLM/tools/code_notes_index.py          # regenerated (no output)
python3 LLM/tools/code_notes_index.py --check  # "up to date", rc 0
python3 LLM/tools/check_links.py               # "0 broken link(s)", rc 0
cargo fmt --check                              # rc 0
git diff --check -- LLM/code-notes             # rc 0
```

Inventory script: 22 blank line-2 summaries before, 0 after; 9 new note files;
73 sestante note files total. No `cargo test` was run: no product code or test
changed. No `PORTUALE_CORPUS_BLESS` was set.

The portage-utils 0.97.1 extraction used for the `atom.c`/`qlop.c` citations
(`/tmp/opencode/s885-pu`) was removed after the run.

## 6. Notes left incomplete

None. All nine missing notes were written and all 22 summaries filled; there
is no OWNER QUESTION.

## 7. Inconsistencies found

- The brief says the 22 blank entries are `##` summaries. In this tree the
  blank line is line 2, the one-line summary used by `INDEX.md`; the `##`
  sections themselves were not empty.
- The brief names an `equery json` module. No such file exists; the shared
  `crates/sestante/src/json.rs` is the module the equery rows use (§3).

Status: DONE
