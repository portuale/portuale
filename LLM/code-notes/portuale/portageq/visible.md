# crates/portuale/src/portageq/visible.rs
Visibility queries.

## module
- Backlog #862 S2. "Visible" is the resolver's `is_visible` over `list_candidates` (ebuild) or `list_binary_candidates` (binary); `[use]` deps of the atom are not evaluated.

## fn best_installed
- Portage `Package._eval_visibility` skips KEYWORDS/PROPERTIES/RESTRICT for an installed package but not `package.mask` and license. Only the `package.mask` half (with `package.unmask`) is done; the license half is a residue.
