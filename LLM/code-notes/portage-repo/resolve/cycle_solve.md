# crates/portage-repo/src/resolve/cycle_solve.rs
Breaking an unresolved dependency cycle without a backtracking mask.

## fn solve_cycle_with_use_changes
- 3.0.84 prompt 1017 (bug 175808): when adjusting `||` preferences did not
  solve a cycle, apply the smallest computed USE change through the normal
  autounmask path. Portage `depgraph.py::_solve_cycle_with_use_changes`:
  candidates sorted by (changed flags, enabled flags, sorted changes, cpv);
  a flag explicitly requested by the user is never changed (user package.use,
  make.conf/env USE, FEATURES=test, package.env). A change rejected by
  use.mask/use.force or already applied leaves the old USE and skips that
  candidate. Applied by recording the autounmask tier and change record;
  with `--autounmask-backtrack` off the cycle is reported solved-with-change
  so no cycle error is shown (Portage stops on `need_config_change`).
- `cycle_solved_by_use` on `PassResult` suppresses `build_cycle_display`'s
  hard-cycle report and restart-cycle block for that pass only.

## fn user_requested_use_flags
- Portage `_user_requested_use_flags`: `getPUSE` (user package.use) plus
  configdict `conf`/`env`/`features` USE tokens, with leading `-` stripped.

## fn solve_cycle_with_older_version
- 3.0.84 prompt 1018 (bug 407351): after USE changes fail, mask a newer
  cycle member so an older visible version that does not depend on the next
  cycle member is selected. Candidate sources are repo ebuilds plus binary
  packages when binary candidates are enabled; a binary's build-time deps
  are ignored (`_depends_on` keys IDEPEND/RDEPEND only). Must not downgrade
  below an installed version in the same slot, must match every parent atom,
  and must not itself be masked. The mask reason `CircularDependency` stores
  the masked package and the other cycle members for the missed-update
  warning; `assemble_result` reports the highest missed version per slot.

## `--cycle-break` hint capture (Portage 3.0.84)
- Before applying a cycle USE change, `solve_cycle_with_use_changes` computes `cycle_break_candidates` when `--cycle-break=y` is not active; a matching candidate is stored in `ResolveCtx::cycle_break_autounmask_hints` (Portage's `_frozen_depgraph_config._cycle_break_hints`), surviving backtracking passes until `assemble_result` matches it against the final `autounmask_use_changes`.
