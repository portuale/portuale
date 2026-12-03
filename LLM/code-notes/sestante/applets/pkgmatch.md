# crates/sestante/src/applets/pkgmatch.rs
Which installed packages a command-line name stands for, shared by the applets that take package names (#857, #879).

## struct Pkg / fn load / fn all
- `Pkg` is one installed entry: `EntryKey` (`category/pf`), `pn`, `pv` (revision included when written) and the raw `SLOT`. `Pkg::load` returns `None` when the entry's `pf` is not `name-version`; `Pkg::all` walks `ReadDb::entries` in database order. `slot_only` is the part before `/`, `cpv` is `category/pf`, and `name(verbose)` is `category/name` or `category/pf`.
- Unit test helper `pkg` builds one without a database; the tests use it for the matching rules below.

## fn matches
- An argument starting with an operator (`<`, `>`, `=`, `~`, `!`) is matched by `portage_dep::match_from_list` against `cat/pf:slot`, so PMS atom semantics apply. A `*` argument is a glob through `portage_dep::extended_cp_match`; a name without a category is prefixed with `*/`.
- Otherwise `Split::parse` splits the argument. A written `:slot` must equal the slot part of `SLOT`; a versioned name must equal the package name, an optional category, and the full `pvr` (revision included); without a version the rule is `qlist`'s owner decision of 2026-11-29 (recorded in `qlist.md`): a substring of `category/name`, or `-e`/exact for the whole name or `category/name`.
- `::repo` is not compared: the candidate handed to `match_from_list` has no repository, as `qfile.md` records for the original's atom matcher too.
- The per-applet behaviour built on this matcher is in `qfile.md`, `qgrep.md`, `qwhich.md` and `qpkg.md`; the `equery` side uses it through `query.md`.
- Unit tests: `bare_name_is_a_substring_unless_exact`, `versions_slots_operators_and_globs_follow_the_pms`.
