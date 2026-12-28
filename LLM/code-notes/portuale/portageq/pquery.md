# crates/portuale/src/portageq/pquery.rs
Portage's `pquery` package query: candidate lookup, maintainer/orphaned filters and CPV output.

## module
- Backlog #923 S2. The behaviour source is the S0 capture `LLM/evidence/02.923/before.txt` (9 byte-exact legs) and `LLM/evidence/02.923/decision.txt`. Portage 3.0.83: `bin/portageq` `def pquery` (`:1089-1270`) and `add_pquery_arguments` (`:1295-1344`).
- Backlog #953. The `--repo` behaviour source is the S0 capture `LLM/evidence/02.953/` (10 byte-exact legs): the filter searches that repo only, a miss there is the silent rc-0 shape, and a conflicting atom `::repo` is a miss, not an error. An unknown `--repo` is rc 1 with empty stdout; S0 leg 4 shows Portage 3.0.83 has no designed text there (unhandled `KeyError` traceback), so the stderr line follows the charter's error-message property instead of copying the crash.
- Output: one `cat/pkg-ver` per visible version, oldest first ascending; `-n`/`--no-version` prints one `cat/pkg` per cp; a miss prints 0 bytes and exits 0; an invalid atom prints `ERROR: Invalid atom: '<arg>'` on stderr and exits 2 (all atoms are validated before any output).
- No herd search: S0 refuted the original premise. There is no herd option; a positional herd name becomes a package-name atom (`*/testherd`).
- Candidate discovery and visibility reuse `portage_repo::list_candidates` and `portage_repo::is_visible` (the resolver's own readers); there is no second matcher.
- The root comes from `ROOT` through `portage_repo::root_from_env` because Portage's `pquery` has no `<eroot>` argument; the config root is `PORTAGE_CONFIGROOT`.
- `metadata.xml` is read through the shared S1 reader in `portage_repo::maintainers`, after `without_upstream`, because Portage's `MetaDataXML.maintainers()` is `findall("maintainer")` on the root element and does not descend into `<upstream>`.

## fn is_atom
- Bare-first-word dispatch in `portageq.rs`: a first word that parses as an atom (wildcard and `::repo` allowed) runs `pquery`. A word without a category does not, so the existing unknown-command error is kept (task decision; Portage routes every non-command first word to pquery).

## fn insert_category
- Portage `insert_category_into_atom` (`_emerge/is_valid_package_atom.py`): insert `category/` before the first `*` or ASCII word character (`re.ASCII`), `None` when the string has neither.

## fn normalized_atom
- Portage's per-argument normalization: a missing category becomes `*` through `insert_category`, then the string must parse with `allow_wildcard=True, allow_repo=True`. The original raw argument is what the error line quotes.

## fn parse_args
- `--maintainer-email` appends one comma-separated list per occurrence; `--orphaned`, `--no-regex`, `--no-filters`, `-n`/`--no-version`. `--repo` takes the next word (or `--repo=`), and a missing value exits 2 like `--maintainer-email`'s. An unknown `--...` word falls through as a positional atom, like argparse's `parse_known_args` followed by pquery's atom loop.

## fn email_matcher
- Portage `MaintainerEmailMatcher`: one anchored, case-insensitive alternation `^(a|b)$` over the comma-separated addresses; `--no-regex` escapes each address for an exact match. Only `<maintainer>` e-mails are matched (`m.email is not None`).

## fn xml_matches
- The two XML matchers are ANDed. A missing/unreadable `metadata.xml` fails them all (Portage's `OSError -> match = False`); an empty `<pkgmetadata/>` has no maintainers and is therefore orphaned. `--orphaned` is `not maintainers()`, so a block without an e-mail still counts as maintained.

## fn sort_matches
- Portage `_cpv_sort_ascending`: `vercmp` on the version half, oldest first; duplicates across repositories are removed after sorting.

## fn atom_matches
- Backlog #1436: an atom's USE deps are checked against the candidate's resolved USE through `portage_repo::candidate_use_deps_satisfied`, the same resolver rule `best_visible` uses (Portage's `match_from_list(atom, [pkg])` second pass, `bin/portageq:1205-1218`). The check applies even with `--no-filters`: a USE dependency is part of atom matching, not a visibility filter.

## fn pquery
- Portage's category/name widening: any `*` in an atom's category widens categories to the repo allow-list, any `*` in a package widens names to every package; otherwise the atoms' categories/packages are used, both sorted.
- `--repo` (backlog #953) filters the repo list to the named repo right after loading it, so every later step (categories, candidates, XML filters, visibility) is scoped; the resolved config still comes from the full set, like Portage's `RootConfig` built before the filter. Lookup is by resolved repo name only, matching `repositories[opts.repo]` (`prepos` is keyed by section name, not alias).
- Per `(category, package)` the candidates are split by repository location (Portage's `cp_list(mytree=[repo.location])`). The XML filters run once per repository; visibility is skipped only by `--no-filters`; matching uses `portage_dep::match_from_list` on `Candidate::match_str` so slot and repo qualifiers filter like Portage's strict second pass.
- `-n` stops at the first matching repository and prints one cp line (Portage's `no_version` breaks).
