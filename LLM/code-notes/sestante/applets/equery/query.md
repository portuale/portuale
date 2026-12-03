# crates/sestante/src/applets/equery/query.rs
Which installed packages an `equery` query names: a bare name is the exact package name, an atom follows `pkgmatch`, a regex is searched in `category/name`.

## fn select
- A regex (`regex = true`, from the `-f/--full-regex` modules) is compiled once and searched in `category/name` for every entry; a bad pattern is an error. Without a regex, `pkgmatch::matches(arg, pkg, true)` handles atoms, versions, slots and globs, and makes a bare name exact.
- `Pkg::all` supplies the entries; results are sorted by category, name, then version (`portage_versions::vercmp`). The sort is sestante's deterministic order (plan `09.857-sestante-multicall.opus.md` "Global Constraints"); gentoolkit returns a set.
- Grounding: gentoolkit 0.8.2 `query.py:130-195` (`smart_find`), `:196-236` (`find`/`find_installed`), `:410-417` (`_get_query_type`) and `:326-360` (regex lookup in `category/name`); `list_.py:142-145` records that exact-name is the default, and `list_.py:207` calls `smart_find` for the installed query. The engine's row/option behaviour is in `list.md`, `files.md`, `check.md`, `depends.md`, `size.md` and `which.md`.
