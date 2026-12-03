# crates/sestante/src/applets/equery/mod.rs
The `equery` front end: global flags, the 13 module aliases and the quiet/pipe rule, after gentoolkit 0.8.2.

## struct Eq
- Carries `Common` and `quiet`. `quiet` is `-q`, or stdout is not a terminal and `-N` was not given; the original derives its verbose mode the same way (`gentoolkit/equery/__init__.py:326-331`, with pipe detection off under `-N`, `:282-283`). Quiet output has bare rows and no headings.
- `verbose()` is `!quiet && output == Text`: headings and blank separators are drawn only in text. JSON rows never depend on the pipe/`-q` layout rule.

## static MODULES / fn run
- The table has the original's 13 aliases: `belongs(b) check(k) depends(d) depgraph(g) files(f) has(a) hasuse(h) keywords(y) list(l) meta(m) size(s) uses(u) which(w)` (`__init__.py:38-52`). `list_tree` is an internal helper for `list -p/-o`, not a sub-command.
- Global flags follow `__init__.py:307-339`: `-q/--quiet`, `-N/--no-pipe`, `-C/--no-color/--nocolor/--debug` (accepted and ignored here; sestante has no colour path), `-h/--help`, `-V/--version`. `-V` prints `equery (sestante) - Gentoo package query tool` and exits 0; gentoolkit's `print_version` prints its own product name and version (`:295-298`), so only the shape is shared.
- `-h`/`--help` alone prints the global usage and exits 0. With a module name it is deferred: the module is dispatched with `--help` appended, so it prints its own usage and exits 0, as the original does (`__init__.py:263-292` `parse_global_options` sets `need_help` when a module name follows; `main` `:335-342` appends `--help`). `equery -h b` and `equery -h belongs` both show the `belongs` help; `equery -h keywords` shows the shared `eshowkw` usage, as `equery keywords --help` does.
  - Decision (plan `09.872-sestante-equery.opus.md` §4 R6, the slice that removed the residue): adopt the original's dispatch rule, but keep sestante's own module usage text. The text is the same as `equery <module> -h`; it is not gentoolkit's longer per-module help. Pinned by `crates/sestante/tests/equery_help.rs`.
- An unknown module says `equery: NAME is not a module of equery` on stderr and exits 2; the original says `Unknown module` plus usage and exits 2 (`:341-349`). A known module's exit status is returned unchanged.
