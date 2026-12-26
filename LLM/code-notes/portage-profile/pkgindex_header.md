# crates/portage-profile/src/pkgindex_header.rs
`<pkgdir>/Packages` index header snapshots: the full Portage settings-derived key set for both writers.

## module
- `packages` header writers: parent is the in-process `--buildpkg` inject (`bintree.inject` reads `self.settings`), child is the `quickpkg`/unmerge-backup subprocess re-fold (inherits parent resolved settings as environment and stacks them over files again). Portage `dbapi/bintree.py, _update_pkgindex_header`, `getbinpkg.py, PackageIndex.write`, `_config/helper.py, prune_incremental`.
- `FEATURES` env negation resurrects in child; `ACCEPT_LICENSE` child duplicates inherited tokens (`@FREE @FREE`) as Portage's quickpkg child does.

## fn wildcard_accept_tokens / accept_file_layers / accept_parent_value / pkgindex_header
- A `package.*` `*/*` entry contributes tokens on Portage's `conf` layer like `LicenseManager.extract_global_changes` / `conf[...] += ...`; the header appends them after the file layers for both `ACCEPT_LICENSE` and its two siblings.
- `accept_file_layers` gathers the raw `Globals`, `Defaults`, `Conf` layers through `accept_value_layers` plus the wildcard tokens; `accept_parent_value` adds `EnvD` before and `Env` after the file layers and calls `stack_accept_token_layers`.
- The child re-fold stacks the raw file layers plus the parent snapshot value through the same `stack_accept_token_layers`, preserving order and duplicates after `prune_incremental`.
