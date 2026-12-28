# crates/portuale/src/portageq/installed.rs
Installed-database commands.

## module
- Backlog #862 S2, S3. All read through `portage_vdb::for_root`, so files, sqlite and redb agree. Backlog #926 S2b: under a running `mrg` the redb file answers over the parent socket through the `IpcDb` registered for its root, so every command runs its normal code unchanged (the pre-S2b exit 4 for a held redb stays only for a missing socket and an old server). Backlog #926 S3: an operator shell outside `mrg` (no `PORTUALE_VDB_IPC`) finds the same socket through the `<redb path>.ipc` pointer under the trust rules (`open_redb_readonly`'s `Busy` arm in `portageq.rs`); with no pointer file the old exit 4 stays byte-identical.
- Portage `portageq:206-388, 1047-1085` as the hint.

## fn open_for_query
- Backlog #926 S2b (owner decision 2026-12-02: the wiring serves BOTH settings with the same `IpcDb`; no setting-1 pmtest pin, the probe capture `LLM/evidence/02.926/before-child.txt` stays the evidence). `setup_backend` registers `IpcDb` for `Lookup::Parent`; this function probes it with one `generation` round trip: old servers predate the `v2` tag and keep exit 4 with their message, never a hang (`CLIENT_IO_TIMEOUT` bounds the wait, and the stub test proves a refusal answers at once). `has_version`/`best_version` keep the v1 `match` request and never touch this probe.

## fn open_redb_readonly
- Backlog #926 S3 (plan `LLM/02.926-redb-ipc-installed.opus.md`; the operator-shell setting: no `PORTUALE_VDB_IPC`). Lives in `portageq.rs`, next to `setup_backend`. The `Busy` arm follows the `<redb path>.ipc` pointer through `vdb_ipc::follow_pointer`: a trusted pointer naming a live socket registers the same `IpcDb` the setting-1 path uses, so every command runs its normal code unchanged. No pointer file keeps the old exit-4 message byte-identical (pinned by `redb_is_read_when_free_and_exit_4_when_held`); a refused or stale pointer appends one line naming the pointer and why. The probe is one `generation` round trip bounded by `CLIENT_IO_TIMEOUT`: an old server cannot occur here (only the new `mrg` writes pointers), so any probe failure reads as a stale pointer, never a hang.

## fn match_cmd
- Backlog #862 S2: `portage_repo::installed_matches` gives the version/slot matches and is USE-blind by design. Backlog #931 arm (b) adds Portage `dbapi._iter_match_use`: for an atom with `[use]` deps, each `cat/pkg-version` is filtered by `installed_entry_satisfies_use` against the entry's own recorded `USE` (not the profile's — the S0 capture changed the vdb `USE` to flip the answer, `LLM/evidence/02.931/b-usedep.txt`). `IUSE_EFFECTIVE` is loaded lazily, only when the atom has use-deps, so a plain `match` reads no config.
- `cpv_admits_use` splits `cat/pf` back into the `(category, package, version)` the reader needs; an unparsable `cpv` admits nothing.

## fn expand_virtual
- Not `expand_new_virt` of `info_pkgs.rs` (one level, flattens every `||` branch). This follows Portage `dbapi/_expand_new_virt.py`: recursive, the satisfied `||` branch (else the first), blockers dropped, an unsatisfied virtual left unexpanded, cycle guard, sorted by atom string. Portage 3.0.83 crashes (`results.sort()` on `Atom`) when the expansion has two or more atoms; not copied.

## fn owners
- Symlinked-directory spellings come from `portage_vdb::spellings` (lifted out of sestante `qfile`). The bare-basename scan stays here over `CONTENTS`; sestante's `by_name` is bound to its own package type and exclusion filter.

## fn metadata
- Unknown pkgtype is rc 1 here but rc 2 for `best_visible` (Portage differs between the two). `::repo` and `:slot` are dropped from the spec.
- Backlog #1352: the installed branch moved to `installed_values`. Portage's `vartree._aux_get` (`lib/portage/dbapi/vartree.py:1037-1110`) reads the 23 snapshot fields, then any same-named individual file (`CATEGORY`, `PF`, `SRC_URI`, ...), collapsing whitespace except `CONTENTS`/`NEEDED.*`, and finally searches `environment.bz2` (`_aux_env_search`, `vartree.py:1113-1195`) for a variable assignment (`MYVAR`). Expected output pinned by atlas `g20_auxget` (`SLOT EAPI HOMEPAGE DESCRIPTION MYVAR CATEGORY PF repository NOPE COUNTER`).

## fn installed_values
- Backlog #1352. Non-snapshot keys go through `InstalledDb::read_file`, so files/sqlite/redb agree; `environment.bz2` is decoded lazily only when a key reaches the environment search.

## fn env_search
- Backlog #1352. Ports Portage `_aux_env_search`'s line patterns: optional `declare -x`/`declare`/`export` prefix, `=` assignment, optional quote with multi-line continuation, and the `have_end_quote` rule. It keeps the raw value (bash's `$'...'` spelling included), which the caller then collapses like any single-line field.

## fn match_cmd / match_atom
- Backlog #1411: `match` first accepts a wildcard/repo atom as before; otherwise it runs `dep_expand_with` over the installed categories, matching `bin/portageq`'s `Atom` -> `dep_expand` fallback and `dbapi.match` expansion. The `ERROR: Invalid atom` line still quotes the original argument.
