# crates/portuale/src/ebuild_merge/unmerge_phases.rs
Deciding which unmerge hooks an installed package can run, from its saved environment and hooks.

## module
- Portage 3.0.84 1057 replaces `dblink.unmerge`'s `DEFINED_PHASES` check with
  `_unmerge_phases_to_run()`: the saved `environment.bz2` defines every function
  the ebuild and its eclasses define, while bashrc/hook files are not in it and
  must be scanned separately. Portuale reads the entry through
  `portage_vdb::InstalledDb::read_file` so files/sqlite/redb behave alike.

## fn decode_saved_environment
- Decodes a saved `environment.bz2`; an empty file reads as an empty environment, like Python's `bz2.decompress(b"") == b""`. `None` for a rejected stream. Used by `unmerge_phases_to_run` and `run_vdb_saved_env_phase`.

## fn unmerge_phases_to_run
- Mirrors `dblink._unmerge_phases_to_run` (via `doebuild._phases_to_run`):
  missing/unreadable/corrupt `environment.bz2` returns both phases, with
  `warn_invalid_db_entry` naming the entry for an empty or rejected file (the
  empty file itself still parses as an empty environment for phase selection,
  so no hook runs); otherwise
  `PV` strips `-r<digits>` for the `${PN}-${PV}` hook name, `SLOT` comes from the
  vdb entry (main part before `/` for `${PN}:${slot}`), profile/package bashrcs
  come from `MergeOptions.resolved_config` when present, and
  `PORTAGE_BASHRC`/`PM_EBUILD_HOOK_DIR` follow `phase_env_vars` under
  `config_root`.

## tests (ebuild_merge/tests/unmerge_phases.rs)
- `phases_follow_the_saved_environment_and_default_to_both_when_missing`:
  upstream `test_unmerge_phase_skip.py` shape (A `xdg_pkg_postrm` skips, B
  `pkg_prerm`, C `post_pkg_postrm`, D missing env runs both).
- `hook_files_and_profile_bashrc_make_a_phase_run`: hook file mention,
  non-comment `source` forcing both, commented source ignored, profile.bashrc.
- `postrm_sees_variables_set_by_prerm`: 1056 — `postrm` keeps the
  `${T}/environment` prerm wrote so a variable it exported is visible.
- `postrm_without_prerm_uses_the_saved_environment_and_ignores_a_stale_temp_env`:
  1057 — when prerm is skipped, a stale `${T}/environment` (keeptemp) is
  removed first and postrm extracts the saved environment.
- Empty `environment.bz2` selects no phase; a rejected stream still returns the
  conservative both-phases set, and `run_vdb_saved_env_phase` turns the failed
  seed into a skipped (failed) hook so removal and upgrade continue.
