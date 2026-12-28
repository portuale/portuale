# crates/portuale/src/ebuild_merge/tests/unmerge_phases.rs
Tests for unmerge hook phase selection and the postrm saved-environment rules.

## module
- Portage 3.0.84 1056/1057 test shapes: saved `environment.bz2` function scan
  (with `xdg_pkg_postrm` non-match), missing environment -> both phases, hook
  file phase mentions/sourcing/comment handling, profile.bashrc, prerm-exported
  variable visible to postrm, and stale `${T}/environment` ignored when prerm is
  skipped. The stale file lives under `portage/._unmerge_/.../temp`, the
  unmerge hooks' own build directory (backlog #1360).

## empty and rejected saved environments
- An empty `environment.bz2` parses as an empty environment (`bz2.decompress(b"")`), so no phase runs; a rejected stream keeps the conservative both-phases answer and the caller skips the failed seed.
