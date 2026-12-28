# crates/portuale/src/portageq/visible.rs
Visibility queries.

## module
- Backlog #862 S2. "Visible" is the resolver's `is_visible` over `list_candidates` (ebuild) or `list_binary_candidates` (binary). Backlog #931 arm (b): the atom's `[use]` deps are then checked against each candidate's resolved USE through `portage_repo::candidate_use_deps_satisfied` (the resolver's own `candidate_iuse_and_use` plus `IUSE_EFFECTIVE`, no second evaluator); an atom with no use-deps short-circuits before any config is read.

## fn Ctx::expand_atom / Ctx::best
- Backlog #1411: `best_visible` / `mass_best_visible` call Portage's `dep_expand` (`bin/portageq:526-537`) before matching; a bare name expands against the selected pkgtype's categories (installed vardb, repo candidates for ebuild, local binary index), and an ambiguous name reports Portage's list with exit 1. `BestError` carries the three outcomes to `print_best`.

## fn best_installed
- Portage `Package._eval_visibility` skips KEYWORDS/PROPERTIES/RESTRICT for an installed package but not `package.mask` and license. Both halves are done: `package.mask` (with `package.unmask`) and `LICENSE` through `portage_repo::installed_license_accepted` — the recorded `LICENSE` against `ACCEPT_LICENSE`/`package.license`, its `?` conditionals decided by the recorded `USE`, because Portage `_getMissingLicenses` takes `metadata["USE"]`. Backlog #931 arm (a); oracle `LLM/evidence/02.931/a-license.txt` (host Portage 3.0.83: a license-masked installed candidate gives the empty line and rc 1).
- Backlog #931 arm (b): the atom's `[use]` deps apply here too, through `portage_repo::installed_entry_satisfies_use` (the recorded `USE`, `IUSE` and `IUSE_EFFECTIVE`). `IUSE_EFFECTIVE` is read lazily only when the atom has use-deps. Oracle `LLM/evidence/02.931/b-usedep.txt`.
- The first spelling of the atom's `[use]`-dep check lives in `best_installed_match`'s note (`LLM/code-notes/portage-repo/resolve/graph_lookup.md`); this slice exports that rule instead of copying it.
