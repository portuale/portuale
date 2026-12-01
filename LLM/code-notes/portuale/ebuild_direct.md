# crates/portuale/src/ebuild_direct.rs
The `ebuild` commands that are not phases of the build chain (#863 S2-S4).

## module
- Every handler takes one `DirectCtx`; `ebuild.rs` builds it once per invocation.
- Tests drive the built binary with scratch `PORTAGE_TMPDIR`/`DISTDIR` and `GENTOO_MIRRORS` pointing at `fixtures/distfiles` (no network).

## fn run_clean
- Skips the phase when the build directory is missing: `__dyn_clean` returns early the same way (vendored `bin/phase-functions.sh:402-404`), and `run_single_phase` would create the tree just to remove it. Done here, not in `RunCleanArgs`, because six merge-path call sites build that struct.
- Removing `${PORTAGE_TMPDIR}/portage` is a portuale choice; Portage removes only the empty category (`_emerge/EbuildBuildDir.py:139-147`).

## fn run_help
- Portage makes no build directory for `help` (`doebuild.py:1279`); the scratch `run_single_phase` creates is removed with `remove_nofetch_scratch`.

## fn run_nofetch
- `pkg_nofetch` output goes to stderr (`einfo`/`elog`, vendored `isolated-functions.sh`).

## fn run_instprep
- Portage: `actionmap_deps["instprep"] = ["install"]` (`doebuild.py:900`), so the install chain runs first.

## fn run_fetch
- `fetch_sources` already prints the RESTRICT=fetch notice and runs `pkg_nofetch` on failure; this only adds the `!!! Couldn't download` line (as `emerge --fetchonly` does) and the scratch cleanup.
- `fetchall` sets `FetchOptions.all_uri`. Not done yet: `--skip-manifest` for `fetch` (needs a no-digest fetch mode inside `fetch_src_uri`, whose digest handling is woven through the whole per-file loop).
