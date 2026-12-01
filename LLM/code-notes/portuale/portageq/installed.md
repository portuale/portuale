# crates/portuale/src/portageq/installed.rs
Installed-database commands.

## module
- Backlog #862 S2, S3. All read through `portage_vdb::for_root`, so files, sqlite and redb agree. A redb file held by `mrg` is exit 4 for every command here (the IPC of `vdb_ipc.rs` answers `match` and `categories` only; residue).
- Portage `portageq:206-388, 1047-1085` as the hint.

## fn expand_virtual
- Not `expand_new_virt` of `info_pkgs.rs` (one level, flattens every `||` branch). This follows Portage `dbapi/_expand_new_virt.py`: recursive, the satisfied `||` branch (else the first), blockers dropped, an unsatisfied virtual left unexpanded, cycle guard, sorted by atom string. Portage 3.0.83 crashes (`results.sort()` on `Atom`) when the expansion has two or more atoms; not copied.

## fn owners
- Symlinked-directory spellings come from `portage_vdb::spellings` (lifted out of sestante `qfile`). The bare-basename scan stays here over `CONTENTS`; sestante's `by_name` is bound to its own package type and exclusion filter.

## fn metadata
- Unknown pkgtype is rc 1 here but rc 2 for `best_visible` (Portage differs between the two). `::repo` and `:slot` are dropped from the spec.
