# crates/portuale/src/ebuild_phases/phase_hooks.rs
Hook files `ebuild.sh` sources, and the phases that can run code for a package.

## module
- Portage 3.0.84 1057/1090 moved the hook-file list and phase scan out of
  `dblink._unmerge_phases_to_run` into `doebuild._phase_hook_files` /
  `_phases_to_run` so `EbuildPhase` can share it. Portuale has no `dblink`
  class or Python EbuildPhase; these helpers live in `ebuild_phases`, the
  Rust counterpart of `doebuild.py`, and `ebuild_merge::unmerge_phases`
  supplies the installed-package inputs.

## fn phase_hook_files
- Mirrors `doebuild._phase_hook_files`: profile/package bashrcs already narrowed
  to the package, `PORTAGE_BASHRC`, then `PM_EBUILD_HOOK_DIR/<category>/` names
  `${PN}`, `${PN}:${SLOT-main}`, `${PN}-${PV}` (no revision) and `${PF}`.
  Derived from Portage `bin/phase-functions.sh` `__source_all_bashrcs`, which
  Portage's `doebuild._phase_hook_files` documents.

## fn phases_to_run
- Saved-environment functions matched by
  `^(?:pre_|post_)?pkg_(\w+)\s*\(\)` (multiline), intersected with the requested
  phases; `xdg_pkg_postrm` does not match because of the anchor. Hook files add
  a phase whose name appears in their text; any non-comment line matching a
  `source`/`.` command returns every requested phase because the sourced file is
  not followed. Comments whose first non-space character is `#` are ignored.
- Called by `ebuild_merge::unmerge_phases_to_run` for `prerm`/`postrm`; the
  function is generic in `phases` so a future EbuildPhase ebuild-locks check can
  reuse it.

## fn package_hook_files / fn defined_or_hooked (#1461)
One rule for the unmerge, the merge of a binary package and the files shipped to a client. `DEFINED_PHASES` alone hid a user's `post_pkg_postinst` in `/etc/portage/bashrc` from every binary package whose ebuild lacks the phase, while the same package built from source ran it. `pretend` is left out: its pass decides from the index before the package is fetched.
