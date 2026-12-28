# crates/sestante/src/applets/quickpkg.rs

## fn expand_sets
2026-12-28: a set that cannot be expanded is named and left out; the other arguments are still built and the exit status is 1. Portage's `quickpkg_set` does the same with its `missing` list.
