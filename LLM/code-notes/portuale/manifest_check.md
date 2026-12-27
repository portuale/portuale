# crates/portuale/src/manifest_check.rs
GLEP 74 tree verification before a phase (#947 S1, standalone path).

## module
- One function, `check_tree_digests(pkg_dir, manifest)`, implementing GLEP 74
  "File verification" rules 1-3 for the package directory: every on-disk
  tree file must be listed with matching size and checksums, every listed
  `EBUILD`/`MISC`/`AUX` entry must exist, `IGNORE` and dot names always
  succeed, a thick directory with no Manifest at all fails. `DIST` stays in
  the fetch path. Portage hints only: `digestcheck.py`, `manifest.py:669-689`
  (`checkFileHashes`), `doebuild.py:1001-1040`.
- Owner decision (02.947): GLEP 74 always, no strict opt-out. Portage lets an
  unlisted `metadata.xml` pass even under strict and only warns about unlisted
  EBUILD/AUX files without strict; both differences are recorded quirks (part
  B writes them to `LLM/portage-quirks.md`), and `strict_off_still_checks`
  pins the unconditional behavior.
- Skips: outside any repository (no `profiles/repo_name` ancestor), thin
  repos, and `use-manifests = false` — GLEP 74 rule 3 applies to the Manifest
  that is supposed to list the file. GLEP 82 says `use-manifests = true`
  means "created but mismatches ignored"; the code verifies it anyway (owner
  decision "GLEP 74 always" wins over GLEP 82's leniency), and only `false`
  skips.
- `AUX` names are the `files/`-relative form Portage writes (bare `p.patch`,
  never `files/p.patch`; see `digest-expected/thick.Manifest`); `IGNORE`
  paths are Manifest-dir-relative per GLEP 74 (`IGNORE files/extra.patch`),
  with the bare `AUX` form also honored.
- The on-disk enumeration mirrors the digest writer (`package_files`,
  `walk_aux`: dot/`Manifest`/`CVS`/`digest-` skips) so what `digest` writes is
  exactly what the check accepts; `ebuild_digest` green confirms it.
- `verify_digests` does the content re-hash (size first, then the ten-hash
  table, unknown names skipped), so the check shares the Manifest hasher and
  adds no second one. Signed Manifests parse like the digest keep-path
  (armor dropped); unsigned ones refuse a foreign tag naming the line.

## fn route_needs_tree_check
- Checked: `Phase`, `Standalone`, `Merge`, `Package`, `Instprep`,
  `Fetch`/`Fetchall`, `Nofetch` (they read the package directory). Skipped:
  `Digest` (writes the Manifest), `Help`, `Clean` (read no tree file),
  `Qmerge` (image already built), `Unmerge` (installed package), `Refused`.
  `--skip-manifest` skips the whole check at the `ebuild.rs` call site.
- Four lexical `check_tree_digests` sites, never the shared lower
  function: `ebuild.rs` before the command loop (this slice), the
  `check_source_build` helper in this module, `pretend_one_entry`
  (`emerge_build/scheduler.rs`) before `run_clean`, and
  `emerge_build::verify_source_manifests` (#1400) once per source merge plan
  before the first merge. The build-time helper is called from
  every source-build funnel — `build_one_source_entry` (the `-jN` and
  captured-serial path, `scheduler.rs:96`), `merge_one_source_entry` (the
  foreground serial loop; S0d named only the first, but the default `-j1`
  run takes the second), and `run_buildpkgonly` (the image is built from
  the package tree too) — after the pre-build `clean`, before the `install`
  chain. `run_qmerge` never passes through these funnels, so binary/image
  merges are unchecked. The up-front `pkg_pretend` pass runs its own check
  before `clean` (see below), so a failing tree is refused before the
  ebuild is sourced. The plan-wide gate runs at the top of
  `run_source_merge`, before `run_binary_merge_plan`'s resume save, and in
  the mixed resume branch; it skips `digest` entries, filters out
  `Unlisted` (left to the build's own tree check) and reports every other
  failing package before any merge, so the first package is never installed
  ahead of a tampered later one (atlas `g26_pretend` `manifest_later`).

## enum TreeDigestError::Unreadable
- `Missing` is reserved for `symlink_metadata` returning `NotFound` (a truly
  absent listed file). An `EBUILD` that is a symlink to `/proc/self/mem` is a
  regular file by `is_file()` and reaches `disk_files`, but reading it fails
  with `EIO`; `verify_digests`' `Error::Io` (and any other variant) now maps to
  `Unreadable`, displayed as `!!! {file}: cannot be read: {error}
  ({manifest})`. The `Io` variant embeds the path in its own message, so the
  stored text is `source.to_string()` and the path is not printed twice.
- A listed name that is a directory or a dangling symlink loop is dropped by
  `disk_files`' `is_file()` and surfaces from the listed-entry loop; there
  `symlink_metadata` distinguishes `NotFound` (`Missing`) from
  exists-but-not-a-regular-file (`Unreadable`, `not a regular file`) and a
  stat error (its text). A regular file the scan missed (a swallowed
  `read_dir` error) is `Unreadable` with `not seen in the package directory
  listing`; the entries exist, so they no longer print as missing.
- Tests: `an_unreadable_tree_file_is_not_reported_as_missing` (red before the
  split, when the I/O error printed as "missing"; `/proc/self/mem` keeps it
  non-vacuous as root),
  `a_listed_name_that_is_not_a_regular_file_is_not_reported_as_missing`
  (directory plus an `ELOOP` symlink loop), and
  `a_truly_absent_listed_file_is_still_reported_as_missing` (the guard).

## fn check_source_build / pkg_pretend tree check
- `pkg_pretend` is a function of the `.ebuild`, which the Manifest lists as
  an `EBUILD` entry: before this move a tampered ebuild was *executed*
  before the build funnel refused it (S0 capture,
  `LLM/evidence/02.957-958-966/pretend-exposure.md`). `pretend_one_entry`
  calls `check_tree_digests(pkg_dir, Manifest)` before `run_clean`, so every
  source pretend path (scheduler `-jN`, serial `-j1`, `--buildpkgonly`, the
  mixed plan's source arm) is covered without a second caller-side call.
  `clean` never sources the ebuild, so the check's position changes nothing
  for it.
- Limit, outside this change: the package Manifest lists the ebuild but not
  the eclasses it inherits, so a tampered eclass can still run in
  `pkg_pretend`.
- `digest` decision: with `digest` in the entry's resolved `FEATURES` the
  build funnel refreshes the Manifest and then checks it, and a pretend pass
  must not write the tree. The pretend skips the check in that case and
  leaves the package to the build; after a refresh the check passes by
  construction, so nothing is lost. `entry_features` (`scheduler.rs`) is the
  single derivation: the last `FEATURES` in the entry `build_env`, else the
  run-wide `options.features`. `--buildpkgonly`'s pretend options carry an
  empty `features` field, so reading `options.features` alone would check a
  digest entry and refuse a tree the build would have refreshed
  (mutation-pinned by `pretend_leaves_a_digest_feature_package_to_the_build`).
- Binary entries are structurally out: they pretend through
  `pretend_binary_entry_from_path` (`emerge_getbinpkg.rs`) and never reach
  `pretend_one_entry`; no repository package directory is read, so the tree
  check does not apply.

## tests
- Tests on scratch thick repos, each grounded in the S0 predicate
  (`LLM/evidence/02.947/README.md`) plus the owner decision; the unlisted
  `metadata.xml` case records the Portage difference inline.

## fn features_has_digest / fn check_source_build (digest refresh)
- #948 S1: the pre-phase step at #947's two seams. `features_has_digest`
  is the plain `digest`-token check on a resolved `FEATURES` string.
  `check_source_build` now takes `ebuild_digest::DigestArgs` (one struct
  for both seams) and, when the token is present, runs
  `digest_package(args, false)` before the tree check; the rewrite's
  return is ignored (a failure leaves the old Manifest and the check
  reports). The three funnels build those args from what they have:
  `build_one_source_entry` and `run_buildpkgonly` read the folded
  `FEATURES` out of the entry `build_env` (falling back to the run-wide
  value, or nothing for `--buildpkgonly`, which carries no feature
  string), `merge_one_source_entry` uses its per-entry resolved list.
  No third call site: the refresh lives in this helper plus `ebuild.rs`.
- Seven tests in this module's test suite: stale-EBUILD refresh and
  new-AUX pickup end-to-end through the `ebuild` binary (red before the
  step), same-size-DIST keep, feature-off byte-identity, once-per-command-list,
  `--skip-manifest` skip, and the scheduler entry (`check_source_build`
  with and without the token).

## fn check_source_build / --buildpkgonly digest refresh
- `--buildpkgonly` reads the entry's resolved `FEATURES` once per entry:
  `build_env` already layers the run-wide value under the per-entry
  `package.env` fold, so its last `FEATURES` pair is the resolved list
  (the S0 probe `LLM/evidence/02.959/t5-run-wide.txt` shows `run_wide`
  always exports it, so no empty fallback fires). The digest check reuses
  that single binding.
- `PackageOptions::set_resolved_features` (`ebuild_package.rs`) keeps no
  `FEATURES` string: it only re-derives the binpkg-affecting tokens
  (`buildpkg_live`, `binpkg_signing`). Only `MergeOptions` stores the
  list (`ebuild_merge/options.rs`). So there is no
  `per_entry_options.features` to hand the digest check on this path;
  the single `build_env` lookup serves both uses.
- A failed refresh is a warning, not an abort: `check_source_build` and
  the `ebuild` applet print `warning: Manifest refresh failed: {e}` and
  the tree check still decides pass or fail (when both fail, the warning
  leads the returned error). A checkout the refresh cannot write may
  still verify against its existing Manifest, so failing the build there
  would block sound builds; dropping the error instead hid real
  staleness. Pinned by
  `features_digest_reports_an_unwritable_manifest_refresh` (Manifest path
  occupied by a directory, which even root cannot write through).
