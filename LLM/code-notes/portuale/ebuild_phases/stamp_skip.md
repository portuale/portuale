# crates/portuale/src/ebuild_phases/stamp_skip.rs
Portage's short-circuit lines around the phase chain (S5, #351 351-STAMP).

## module stamp_skip
- Stamp rule: `doebuild.py` `spawnebuild` checks
  `os.path.join(mysettings["PORTAGE_BUILDDIR"], f".{mydo.rstrip('e')}ed")`
  and skips unless `mydo == "install"` with `noauto` in features. The two
  lines go through `writemsg_stdout` (stdout). The check sits inside
  `spawnebuild`, which recurses through `actionmap[...]["dep"]`, so one
  pair prints per chain phase in chain order — the Rust check lives in the
  per-command phase loop in `commands.rs`, not around it.
- `install` is the only noauto-exempt phase; every other stamped phase
  still skips under `noauto` (S0 cell `s06`).
- The vendored bash's own skip texts (`bin/phase-functions.sh`
  `__dyn_pretend`/`__dyn_setup`/…: `>>> It appears that '${PF}' is already
  pretended; skipping.`) are unreachable once the Rust side skips first;
  they stay as dead fallback under `PORTAGE_QUIET=1`. The S5-before-S6
  ordering (plan risk 6) is what keeps them silent after un-quieting.
- WORKDIR block (`doebuild.py`, around the `>>> Not marked as unpacked`
  / `>>> WORKDIR is up-to-date` lines): gated on `tree == "porttree"`
  and `"unpack" in phases_to_run` (the full dep chain, so `compile`
  prints it too — S0 `s03`). Checked before `prepare_build_dirs`
  creates anything, which is why a fresh build is silent (S0 `s01`)
  while `setup unpack` is not (setup's `prepare_build_dirs` creates
  `WORKDIR`; S0 `s07a`). `create_directories` therefore also creates
  `WORKDIR` (mirrors `_prepare_workdir` in `prepare_build_dirs.py`).
- `alist` for the mtime loop is config `A` (USE-filtered); here
  `package_a(&env, &use_flags)`, the same list the fake distdir uses. A
  deleted distfile (`x_st is None`) does not recreate; only a strictly
  newer one does. No S0 cell covers the `Checking`/`Timestamp` lines
  (the S fixture has no `SRC_URI`); they are ported from source and
  pinned by a direct unit test of `check_workdir`.
- Stale-env notice (`bin/ebuild:363-389` `stale_env_warning`): once per
  invocation before the first non-`digest`/`manifest` arg, when `clean`
  is absent, `noauto` is off, a `build_dir_phases` member
  (`bin/ebuild:254-265`: setup/unpack/prepare/configure/compile/test/
  install/package/rpm/merge/qmerge — notably no `pretend`) is requested,
  and `${T}/environment` exists. `portage.writemsg` defaults to stderr
  (`util/__init__.py:88-99`) — hence stderr, unlike the stamp/WORKDIR
  lines — and the `${T}` stays literal. The `.ebuild_changed` touch in
  the same function is not ported (no valid-cache tracking on the
  direct path).
- `emit_phase_line` (`commands.rs`): stdout on the direct path, appended
  to `log_file` when the merge Scheduler owns the run (Portage's child
  stdout is the build log there); the `.gz` member case reuses
  `open_log_file`.

## residue: the Manifest/digest check (not in S5)
- portuale verifies no Manifest on the direct path, so there is no honest
  `* checking ebuild checksums ;-) ... [ ok ]` to print and no
  `* Manifest not found for '...'` refusal (S0 `s08`/`s09`) — filed for
  Z, not faked.
- No such gap for the notice's trigger: `${T}/environment` is saved by
  every phase run through the vendored `bin/save-ebuild-env.sh`
  (`phase-functions.sh:298`), exactly as in Portage, so the second run
  of any builddir sees the file and warns (live-verified 2026-10-17).

## fn build_inputs_value
- Backlog #1364/#1365. The marker content for one build is the ebuild
  MD5 (same content hash as the md5-cache `_md5_`) and the effective `USE`
  string. Atlas `g23_resume` (row 159) and `g23_edit` (row 160) show the
  failure: with `FEATURES=keepwork` the kept `${T}/environment` carries
  the old `USE` and old ebuild functions, so a USE change records the old
  USE in the VDB and an edited ebuild still runs the old `src_install`.
  Portage 327efffc9 avoids the stale environment in `prepare_build_dirs
  (cleanup=1)` (`_emerge/EbuildBuild.py`) and the direct `bin/ebuild`
  `.ebuild_changed` re-source; the task's rule is stronger and explicit:
  a changed ebuild or USE invalidates the kept phase stamps.

## fn reset_stale_kept_state
- Called once at the start of `run_commands_async`, before any phase.
  Compares the current ebuild MD5 + effective `USE` with the marker in
  `${T}/.portuale-build-inputs`. Marker absent beside existing kept stamp
  files is also stale (older builddirs). `.logid` and `build-info` alone
  are not treated as kept progress: `build_log_path` creates `.logid`
  before the first phase, and the pre-clean `clean` step creates
  `build-info/<pf>.ebuild` even when no phase has run yet; counting
  either would make every first build look stale and wipe `${T}` with
  the fresh `${T}/build.log` symlink. Standalone `ebuild` runs have no `USE`
  threaded in `extra_env`, so the fingerprint takes the config-derived
  `phase_standalone_base_env("install")` value; merge builds use the
  threaded `USE`. Returns the marker text for the caller to write after
  `create_directories` has made `${T}`.
- Removing the kept state is what makes `configure`/`compile`/`install`
  run again with the new USE and edited ebuild instead of skipping via
  `.configured`/`.compiled`; removing `${T}/environment` is what stops
  `bin/ebuild.sh` from sourcing the old saved shell functions and `USE`
  for the phases that do run. `WORKDIR`/`D`/`build-info` go with it so no
  stale object, image, or metadata key survives the rebuild.

## fn invalidate_kept_state / fn remove_kept_path / fn write_build_inputs_marker
- Stamp list follows the keepable state in `bin/phase-functions.sh`
  `__dyn_clean`'s `keepwork` skip block, plus `.installed` (removed by
  clean but kept across a direct `ebuild` sequence). The marker lives
  under `${T}` so the normal `clean` phase removes it with `${T}`, while
  `keepwork`/`keeptemp` preserves it with the stamps it describes.
- Unit pins: `build_inputs_value_tracks_ebuild_and_use` and
  `changed_inputs_drop_the_kept_build_state` (same inputs keep state;
  USE or ebuild change drops stamps/T/build-info/image/workdir).

## fn invalidate_kept_state
- A failed removal was ignored, and the marker of the new inputs was then written over the stale `WORKDIR`. It is now an error. `${T}` is removed last because it holds the inputs marker: with `${T}` gone first, a failure on `WORKDIR` left a stale tree that the next run took for its own.
