# crates/portage-repo/src/license.rs
LICENSE parsing and ACCEPT_LICENSE acceptance.

## enum LicenseNode
- Verified directly against Portage's `portage.dep.use_reduce(..., opconvert=True)`: a `||` group's own members are flat (`['||', 'MIT', 'BSD']`, not double-nested), but a *plain* sub-group (or a conditional's resolved contents) sitting directly inside that same `||`'s member list stays a genuine nested unit (`['||', ['GPL-2', 'MIT'], 'BSD']` for `|| ( ( GPL-2 MIT ) BSD )` -- "GPL-2 AND MIT" is one whole alternative, not two independent ones) -- while the identical sub-group anywhere *else* (top level, or inside another plain/conditional group) flattens into its parent instead (opconvert's "AND of AND is just AND" collapse).
- This is why `use_reduce_flat` (which discards *all* group boundaries, a deliberate, already-documented simplification Portage DEPEND/RDEPEND recursion relies on) can't be reused for LICENSE at all -- the same reasoning that made `portage_required_use` its own separate algorithm rather than a mode of this function.
- PMS 7.3.2 grammar structure; the conditional/bundle distinction only matters once a `flag?` USE-conditional has been resolved.

## enum PendingBracket
- Mirrors `use_reduce_flat`'s `need_bracket`/conditional-pop dance.

## fn parse_license_tree
- Bracket/`need_bracket` handling is a direct structural port of `use_reduce_flat` (`portage-use-reduce`).

## fn unaccepted_names
- One walk replaces the former pairs `tree_has_masked_license`/`node_has_masked_license` (a bool) and `tree_masked_license_names`/`node_masked_license_names` (the names): the bool is "no names". Mirrors `LicenseManager._getMaskedLicenses`: a `||` group returns nothing the moment one alternative is clean ("if not tmp: return []"), else every masked name across every alternative ("We don't know which combination the user will unmask").
- A `||` group whose alternatives were all removed by USE conditionals asks for no license, so it is accepted.

## fn unaccepted_licenses
- Formerly `has_masked_license` plus the body of `missing_licenses`. The parse error is returned, not swallowed, so that the mask reason can show it (#1283). Sorted + deduped, the form `_display_autounmask`'s `license_msg` prints (`' '.join(sorted(missing_licenses))`).

## fn resolve_accept_tokens
- This candidate's own effective `ACCEPT_LICENSE`/`ACCEPT_PROPERTIES`/`ACCEPT_RESTRICT`-style symbolic token list: `global_accept`, with every matching `package_accept` entry's own tokens layered on top, in atom-specificity order.
- Mirrors Portage's `_getPkgAcceptLicense` `accept_license.extend(x)` loop over `ordered_by_atom_specificity` matches (and its `_getMissingProperties`/`_getMissingRestrict` siblings for their own accept lists). Unlike `package.use.mask`/`.force` (see `specificity_ordered_flags`), which must stay in profile-chain order so a child `-flag` can cancel a parent mask.

## fn all_mentioned_tokens
- Reuses `portage_use_reduce::use_reduce_flat` with `MatchMode::All` directly, unlike the masking check itself for `LICENSE` (see `unaccepted_licenses`).

## fn resolve_acceptable_tokens
- Portage's `getMissingLicenses`/`_getMissingProperties`/`_getMissingRestrict` all use this identical algorithm, just for a different metadata key.

## fn missing_licenses
- The one question behind `license_accepted` and every mask reason. `flag?` groups are decided by `use_flags_if_conditional`: a built candidate's recorded USE, an ebuild's configured USE, as `_getMissingLicenses` reads `metadata["USE"]`.

## fn installed_license_accepted
- Backlog #931 arm (a): whether an installed entry's recorded `LICENSE` is accepted against `ACCEPT_LICENSE`/`package.license`. Its `?` conditionals are decided by the entry's recorded `USE` — the built set — because Portage `_getMissingLicenses` takes `metadata["USE"]` (`config.py:2506-2526`), and `Package._eval_visibility` keeps `LICENSE` as an installed mask reason. The `package.license` match string is the installed record's `match_str` (slot and repo included) since it goes through `installed_masking_candidate`.
- Public because `license` is re-exported `pub(crate)`; `lib.rs` names this one item explicitly for `portuale`.
