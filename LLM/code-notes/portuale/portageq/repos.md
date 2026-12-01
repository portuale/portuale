# crates/portuale/src/portageq/repos.rs
Repository, eclass and license commands.

## module
- Backlog #862 S1, S4, S6. Reader: `portage_repo::find_repos_quiet`. Portage `portageq:744-768, 886-1045` as the hint for argument shapes and exit codes; the repo-name grammar is PMS `names.tex:34-36` (`[A-Za-z0-9_-]`, no leading hyphen, no dot; Portage `dep/__init__.py:249`).
- `get_repos` prints highest priority first (Portage `reversed(prepos_order)`): the reverse of `find_repos`' ascending `(priority, name)` order. `find_license_path` (resolver output) is left alone, its tie order differs.
- `get_repo_path` matches resolved names only (Portage `treemap` has no aliases); `master_repositories` and the eclass commands also accept an alias (`repositories[arg]`). `RepoConfig.masters` holds paths; they are mapped back to names.

## fn render_repos_conf
- Portuale's view of the parsed keys, not Portage's `config_string()` byte for byte (residue: parity if a caller needs it).

## fn available_eclasses
- Chain from `portage_repo::repo_tree_chain`: the repo's direct masters then the repo, not transitive (Portage `repository/config.py:1266-1296`; owner-decided, PMS `tree-layout.tex:250-264` has no inheritance). `eclass-overrides` of repos.conf is not modelled (residue). The md5 validator (`md5_dict.rs`) keeps its own copy of the chain on purpose: sharing it touches resolver metadata validation and needs the L0 bed.

## fn portdir_overlay
- Deprecated; main repo excluded, other locations ascending priority.
