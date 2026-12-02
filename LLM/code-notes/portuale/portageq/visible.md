# crates/portuale/src/portageq/visible.rs
Visibility queries.

## module
- Backlog #862 S2. "Visible" is the resolver's `is_visible` over `list_candidates` (ebuild) or `list_binary_candidates` (binary); `[use]` deps of the atom are not evaluated.

## fn best_installed
- Portage `Package._eval_visibility` skips KEYWORDS/PROPERTIES/RESTRICT for an installed package but not `package.mask` and license. Both halves are done: `package.mask` (with `package.unmask`) and `LICENSE` through `portage_repo::installed_license_accepted` — the recorded `LICENSE` against `ACCEPT_LICENSE`/`package.license`, its `?` conditionals decided by the recorded `USE`, because Portage `_getMissingLicenses` takes `metadata["USE"]`. Backlog #931 arm (a); oracle `LLM/evidence/02.931/a-license.txt` (host Portage 3.0.83: a license-masked installed candidate gives the empty line and rc 1).
