# crates/portuale/src/ebuild_phases/brush_launcher.rs
The brush `ProcessLauncher` of a phase shell.

## struct PhaseLauncher
- Each phase has its own shell and launcher, so parallel builds keep separate
  leaf cgroups. The pid is written to `cgroup.procs` after the spawn: brush
  builds the `Command` privately, so there is no `pre_exec` to join before the
  exec, as the bash path and Portage's `_exec_wrapper` do. A command that forks
  in that window leaves the first child in `emerge`'s cgroup.
- `exec` is forwarded to the default launcher, unchanged behaviour.
