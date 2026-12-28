# crates/portuale/src/pretend/search.rs
`--list-sets` and `--search`.

## fn run_list_sets
- Ports Portage's `emerge --list-sets` (`_emerge/actions.py:3839` -- `writemsg_stdout("".join(f"{s}\n" for s in sorted(...sets)))`). The names come from the one set registry in `portage_world::defined_set_names_with_default` (same loader as argument expansion): `cnf/sets/portage.conf`'s `[section]` headers skipping the `multiset = true` `[usersets]` section (its files are the set names), every file under `<EPREFIX>/usr/share/portage/config/sets` (package-provided sets such as `nginx-modules-rebuild` and `ocaml-rebuild`, #1427), user `sets.conf` sections and every file under `<config_root>/etc/portage/sets/`.

## fn defined_set_names
- See `run_list_sets`. Also used by `run_search`'s own set-name matching. Passes `package_sets_conf()` as the built-in default text so the relocated binary keeps the bundled `portage.conf`.

## fn run_search
- Ports Portage's `emerge --search`/`-s` (`_emerge/actions.py::action_search` -> `_emerge/search.py`).
- Output shape is Portage's `search.output()`: `Searching...\n\n`, the `[ Results for search key : KEY ]` header (with Portage's own `\b\b  \n` spinner-erase prefix), one `*  cat/pkg` line per hit (with the verbose `Latest version` / installed-status / `Homepage` / `Description` / `License` block under `-v`), and the `[ Applications found : N ]` footer.
- `--fuzzy-search` (default on): a hit also lands when `difflib::ratio` (a faithful `difflib.SequenceMatcher.ratio()` port) between the key and a package/set name reaches `search_similarity`% (default 80) -- Portage's `search.py` `fuzzy_search_part`. For a `cat/pkg` key the two halves are scored independently and both must pass (Portage's `part_matchers` split). `--regex-search-auto` (default on): a key containing a regex metacharacter (`^ $ * [ ] { } | ?` or `.+`) that compiles is matched as a case-insensitive regex instead of a literal substring (fuzzy is then off, matching Portage's `search.py`); a leading `%` forces regex mode. Regex detection: Portage's `search.py:265-280`; literal fallback is `re.compile(re.escape(key), re.IGNORECASE)`.
- **v1 cuts:** the search index (`--search-index`); `--usepkg` binary-package results; `Size of files`.
- A case-insensitive substring search of every `category/package` in the configured repos (the package-name half only, unless the key contains `/`), plus defined set names. `-S` / `--searchdesc` also matches each package's `DESCRIPTION`.
- Set names (`search.py:349-357`) are matched with the same `searchre` (never fuzzy), against the last `/` component unless matching categories.

## fn best_candidate
- The highest version, a tie broken toward the higher-priority repo (Portage `portdbapi.xmatch` repo ordering). Formerly `search_best_candidate`.

## struct SearchHit (#1424, #1425)
- `find` prefers the best version `portage_repo::is_visible` accepts, as Portage's `bestmatch-visible`, and only without one takes the best of all and marks it `[ Masked ]`. The old `search_candidate_visible` looked for `amd64`, `~amd64`, `*`, `~*` or `**` in `KEYWORDS`: it called keyword-masked, `package.mask`ed and licence-masked packages available, and every package of another architecture masked. The `-S` description is the one of the version shown.
- One renderer for `run_search` and `render_ambiguous_search_output`, which each had a copy of the metadata block.

## struct SearchTerm (#1426)
- `%` forces a regular expression and `@` a match against `category/package` (`--search @dev-libs/`, `--search @misc`); `%@...` does both, in Portage's order (`search.py`, `execute`). Only one `%` is a marker.

## fn render_ambiguous_search_output
- Ports Portage's `ambiguous_package_name` non-`--quiet` branch (`depgraph.py:12063-12083`): builds a `search` object seeded via `addCP(cp)` for each ambiguous `cp` (not a free-text query -- so, per Portage's `_results_specified`, `output()` skips straight to rendering the given list, no `_iter_search()`/`"Searching...\n\n"` line at all), then calls `s.output()`. Portage's own `verbose` here is always `True` (`search(..., "--quiet" not in myopts, ...)`, and this branch is only reached when `"--quiet" not in myopts` already) -- so the full metadata block always renders, unlike `run_search`'s own `--quiet`-gated `verbose` toggle. Shares `SearchHit` with `run_search`: this is the identical renderer Portage's own single `search.output()` is, just fed a `addCP`-built list instead of a query match.

## fn run_search (allow-list, #571)
- Takes the run-shared `Categories` and walks `all_cp(repos, &categories.set)`: unlisted categories are invisible to `--search` (Portage `cp_all(categories=settings.categories)`), with no `!!!` anywhere on this path.
