# crates/portuale/src/portageq/installed.rs
Installed-database commands.

## module
- Backlog #862 S2, S3. All read through `portage_vdb::for_root`, so files, sqlite and redb agree. Backlog #926 S2b: under a running `mrg` the redb file answers over the parent socket through the `IpcDb` registered for its root, so every command runs its normal code unchanged (the pre-S2b exit 4 for a held redb stays only for a missing socket and an old server).
- Portage `portageq:206-388, 1047-1085` as the hint.

## fn open_for_query
- Backlog #926 S2b (owner decision 2026-12-02: the wiring serves BOTH settings with the same `IpcDb`; no setting-1 pmtest pin, the probe capture `LLM/evidence/02.926/before-child.txt` stays the evidence). `setup_backend` registers `IpcDb` for `Lookup::Parent`; this function probes it with one `generation` round trip: old servers predate the `v2` tag and keep exit 4 with their message, never a hang (`CLIENT_IO_TIMEOUT` bounds the wait, and the stub test proves a refusal answers at once). `has_version`/`best_version` keep the v1 `match` request and never touch this probe.

## fn match_cmd
- Backlog #862 S2: `portage_repo::installed_matches` gives the version/slot matches and is USE-blind by design. Backlog #931 arm (b) adds Portage `dbapi._iter_match_use`: for an atom with `[use]` deps, each `cat/pkg-version` is filtered by `installed_entry_satisfies_use` against the entry's own recorded `USE` (not the profile's — the S0 capture changed the vdb `USE` to flip the answer, `LLM/evidence/02.931/b-usedep.txt`). `IUSE_EFFECTIVE` is loaded lazily, only when the atom has use-deps, so a plain `match` reads no config.
- `cpv_admits_use` splits `cat/pf` back into the `(category, package, version)` the reader needs; an unparsable `cpv` admits nothing.

## fn expand_virtual
- Not `expand_new_virt` of `info_pkgs.rs` (one level, flattens every `||` branch). This follows Portage `dbapi/_expand_new_virt.py`: recursive, the satisfied `||` branch (else the first), blockers dropped, an unsatisfied virtual left unexpanded, cycle guard, sorted by atom string. Portage 3.0.83 crashes (`results.sort()` on `Atom`) when the expansion has two or more atoms; not copied.

## fn owners
- Symlinked-directory spellings come from `portage_vdb::spellings` (lifted out of sestante `qfile`). The bare-basename scan stays here over `CONTENTS`; sestante's `by_name` is bound to its own package type and exclusion filter.

## fn metadata
- Unknown pkgtype is rc 1 here but rc 2 for `best_visible` (Portage differs between the two). `::repo` and `:slot` are dropped from the spec.
