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
