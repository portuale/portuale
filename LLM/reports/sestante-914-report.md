# Backlog 914 — sestante `equery -h <module>` prints module help

Date: 2026-12-03
Repos: `portuale` @ `sestante/backlog-882-921` (worktree
`.worktrees/sestante/backlog-882-921/portuale`, HEAD `df212604`), `pmtest` @
same branch (HEAD `c989fdc`, clean; the contract suite does not drive sestante
`equery`, so nothing changed there).
No commit made, per the task brief. Built on top of the other workers'
uncommitted changes in the worktree.

## Premise check

Backlog 914 and plan `09.872-sestante-equery.opus.md` §4 R6 both say the
original prints the module's help for `equery -h <module>` and that sestante
prints the global usage today. Confirmed on the host before the change:

```
$ ./target/release/sestante equery -h belongs      # pre-change binary
usage: equery [-q] [-N] [-C] [-V] <module> [options] <query>...
modules: belongs(b) check(k) depends(d) depgraph(g) files(f) has(a) hasuse(h) keywords(y) list(l) meta(m) size(s) uses(u) which(w)
rc=0
```

The `-h` arm returned the global `USAGE` immediately, so this is a decision
slice: adopting the original's rule changes that output.

## Grounding — gentoolkit 0.8.2

Installed source read, not guessed:
`/usr/lib/python3.14/site-packages/gentoolkit/equery/__init__.py`, host package
`app-portage/gentoolkit-0.8.2` (`equery --version` → `equery (0.8.2) - Gentoo
package query tool`). The vendored copy
(`3rdparty/gentoo/proj/gentoolkit/pym/gentoolkit/equery/__init__.py`) differs
only in the `@VERSION@` placeholder (checked with `diff`), so the line numbers
below apply to both.

- `parse_global_options` `:263-292` — the trigger:
  - `need_help = False`, `do_help = False` (`:268-269`);
  - for each global option, on `-h`/`--help` (`:272-276`): if `args` (the
    non-option arguments left after `getopt`) is non-empty, `need_help = True`;
    otherwise `do_help = True`;
  - `if do_help: print_help(); sys.exit(0)` (`:289-291`);
  - `return need_help` (`:292`).
- `main` `:335-342` — the dispatch:
  - `split_arguments(args)` pops the module name (`:301-304`, `:335-336`);
  - `if need_help: module_args.append("--help")` (`:341-342`);
  - then `expand_module_name` and `loaded_module.main(module_args)`
    (`:344-353`).
- So the trigger is `-h`/`--help` **as a global option, before the module
  name**, with a module name following. Python `getopt` stops at the first
  non-option, so a `-h` after the module name belongs to the module's own
  parser, not this path. The output is the module's own help (its
  optparse/argparse help), and the exit code is 0.
- Verified on the host for every module: `equery -h <module>` exits 0 for all
  13 (`belongs check depends depgraph files has hasuse keywords list meta size
  uses which`), and `equery -h` with no module prints the global help and exits
  0. `equery -h keywords` prints the shared `gentoolkit.eshowkw` usage, because
  `equery/keywords.py` delegates to `eshowkw.main` — the same usage
  `equery keywords --help` gives.
- Separate quirk, not this slice's path: `equery belongs -h` (module-level)
  exits 2 with `!!! Module option -h requires argument` in the original. The
  global-before-module path is the one backlog 914 names.

## Decision

Adopt the original's dispatch rule but keep sestante's own module usage text:

- `equery -h <module>` and `equery --help <module>` now forward `--help` to the
  module, which prints its own `USAGE` and exits 0 — the same text
  `equery <module> -h` prints. It is not gentoolkit's longer per-module help.
- `equery -h` / `--help` alone still prints the global usage and exits 0, so
  nothing that was reachable before is lost.
- Aliases resolve first (`equery -h b` shows `belongs`).
- Other global flags may sit around the `-h` (`-q -h belongs`, `-h -N b`).
- `equery -h <unknown>` still exits 2 with `equery: NAME is not a module of
  equery` (unchanged; the original says `Unknown module` and also exits 2).

Rationale: a user asking for help on a named module gets that module's help,
matching the original and removing the documented residue, while keeping
sestante's existing help wording instead of importing gentoolkit's verbose text.

## Pins that moved

- No test pinned the old global-`-h` behaviour. A repo-wide search for the
  global usage literal and for `equery` + `-h` found only the module-level
  `equery belongs -h` test (`crates/sestante/tests/equery_files.rs:234`), which
  is a different path and still passes.
- The only recorded pin was the prose in
  `LLM/code-notes/sestante/applets/equery/mod.md` ("today the global usage is
  printed"). It was updated deliberately with the decision above, not silently.
- The new pin is `crates/sestante/tests/equery_help.rs`.

## Files changed

| File | Change |
|---|---|
| `crates/sestante/src/applets/equery/mod.rs` | `-h`/`--help` is deferred; a following module is dispatched with `--help` appended; no module still prints the global usage |
| `crates/sestante/tests/equery_help.rs` (new) | 7 tests: per-module help (short and long flag), help alone, flags around `-h`, alias, unknown module, and `-h <module>` == `<module> -h` |
| `LLM/code-notes/sestante/applets/equery/mod.md` | decision recorded; residue claim removed |

No backlog file, plan, fixture or `pmtest` file was edited.

## Red / green

- Red: temporarily reverted the `mod.rs` help change and ran the new test —
  6 of 7 failed; the only pass was `help_alone_keeps_the_global_usage` (the
  unchanged path). Verbatim failure for `["-q", "-h", "belongs"]` was the
  global usage string.
- Green: restored the change; 7 of 7 pass.

## Verification

```
cargo fmt --check                       # clean
cargo clippy --release --all-targets    # Finished, zero warnings
cargo test --release -p sestante \
  --test equery_help --test equery_files --test equery_depends \
  --test equery_list --test equery_tree
  # 7 + 14 + 8 + 10 + 9 passed, 0 failed
cargo build --release -p sestante
python3 LLM/tools/code_notes_index.py --check   # up to date
```

End-to-end on the rebuilt binary: `equery -h belongs` and `equery -h b` print
`usage: equery belongs ...` rc 0; `equery -h keywords` prints `usage: eshowkw
...` rc 0; `equery -h` prints the global usage rc 0; `equery -h nosuch` prints
`equery: nosuch is not a module of equery` rc 2. Disk space checked with
`LLM/tools/check-work-space.sh` before the release build. No merge-path code was
touched, so the glibc/bash merge gate does not apply.

## Notes / concerns

- The module help shown is sestante's terse `USAGE`, not gentoolkit's verbose
  help. This is the deliberate decision of the slice and is documented in the
  code note.
- `equery keywords -h` and `equery -h keywords` both show the `eshowkw` usage,
  matching the original's delegation.
- Pre-existing differences left untouched: the `-V` banner, unknown-module
  wording, `--` handling in the global scan, and the module-level `-h` exit
  code (the original exits 2 for `belongs -h`, sestante exits 0).

Status: DONE
