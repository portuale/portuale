# crates/portuale/src/portageq/repos.rs
Repository, eclass and license commands.

## module
- Backlog #862 S1, S4, S6. Reader: `portage_repo::find_repos_quiet`. Portage `portageq:744-768, 886-1045` as the hint for argument shapes and exit codes; the repo-name grammar is PMS `names.tex:34-36` (`[A-Za-z0-9_-]`, no leading hyphen, no dot; Portage `dep/__init__.py:249`).
- `get_repos` prints highest priority first (Portage `reversed(prepos_order)`): the reverse of `find_repos`' ascending `(priority, name)` order. `find_license_path` (resolver output) is left alone, its tie order differs.
- `get_repo_path` matches resolved names only (Portage `treemap` has no aliases); `master_repositories` and the eclass commands also accept an alias (`repositories[arg]`). `RepoConfig.masters` holds paths; they are mapped back to names.

## fn render_repos_conf
- Portuale's view of the parsed keys, not Portage's `config_string()` byte for byte. Backlog #924 (DONE 2026-12-02) closed this as a documented cut: S0 (`LLM/evidence/02.924/diff-line.txt`) shows every repo-identifying fact agrees and the delta is Portage-internal sync/volatile defaults, alphabetical-vs-priority ordering and empty `masters = ` lines; no caller needs byte parity, so no `render_repos_conf_exact` was added. Pinned by `repositories_configuration_names_every_repo`.

## fn available_eclasses
- Chain from `portage_repo::repo_eclass_chain`: the repo's direct masters, the repo, then its `eclass-overrides`, not transitive (Portage `repository/config.py:1266-1296`; owner-decided, PMS `tree-layout.tex:250-264` has no inheritance). The md5 validator (`md5_dict.rs`) keeps its own masters+location pair but shares the order through `repo_tree_chain_from_parts` (never the override chain).

## fn chain_file_paths
- Takes the chain as a function: the eclass command passes `repo_eclass_chain`, the license command `repo_tree_chain`, so `eclass-overrides` can never leak into license lookups. Last tree in the chain wins, matching Portage's appended-override order.

## fn portdir_overlay
- Deprecated; main repo excluded, other locations ascending priority.
