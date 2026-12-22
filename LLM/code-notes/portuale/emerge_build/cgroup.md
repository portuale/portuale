# crates/portuale/src/emerge_build/cgroup.rs
Per-emerge cgroup manager and resource-summary emission for `FEATURES=cgroup`.

## module
- Portage 3.0.84 `Scheduler._cgroup_finish` (`lib/_emerge/Scheduler.py:427-457`),
  `CgroupManager` (`lib/portage/util/cgroup.py`), `SchedulerInterface.output`
  (`lib/portage/util/_async/SchedulerInterface.py:90-134`) and prompts 1067 /
  1069. One `CgroupGuard` is started per emerge merge/build run
  (`run_source_merge`, `run_merge_plan`, `run_buildpkgonly`) from a resolved
  `FEATURES` list and `PORTAGE_CGROUP_ROOT` (env/config, else
  `portageq::cgroup::detect_portage_root`). No manager is started without the
  `cgroup` token or when cgroupfs is unavailable/unwritable (not root):
  everything is then a silent no-op, matching Portage's degraded oracle.
- Bash phase spawns are placed in the package's leaf cgroup by
  `spawn_bash_script` (`write_self_to_cgroup` in `ebuild_phases/commands.rs`,
  raw `open`/`write` in `pre_exec` before namespaces/demotion, matching
  Portage's `_exec_wrapper`). The embedded `--shell brush` backend has no child
  process of its own, so it is not accounted yet (open: #1061, a brush
  `ProcessLauncher` for its external commands). Phases that isolation or
  `userpriv` sends back to bash are accounted. `pretend::cgroup_shell_notice`
  overstates this until #1061 lands.

## CgroupGuard / Runtime
- `ACTIVE` is the process-wide handle the scheduler, build/merge callers and
  phase spawn consult; the guard sets it on setup and clears it (then closes
  the manager) on drop. `Runtime` carries `background` and the merged
  `verbose_level` so the summary emitter applies the prompt 1069 rule
  (`>= 2`) and prompt 1067 missing-log rule without threading options through
  every merge function. Tests that need the global hold
  `portageq::TEST_ACTIVE`.

## CgroupManager
- `setup` checks `portageq::cgroup::ensure_base` (root on cgroup v2), sweeps
  stale `emerge-<pid>` hierarchies (`cleanup_stale`), creates
  `root/emerge-<pid>`, and enables subtree controllers on it. Leaves are
  `root/emerge-<pid>/<sanitized cpv>`, the same two-level shape as Portage.
  `read_stats` reuses `portageq::cgroup::read_dir`; `Resources::freeze` drops
  live gauges; `destroy` removes the leaf (`remove_tree` kills and recursively
  rmds); `close` removes the emerge hierarchy and tries to remove the base.
  Started build times are stored per cpv for the build summary's CPU
  parallelism, independent of `FEATURES=observability`.

## finish_build / finish_install
- `finish_build` reads and freezes the leaf, computes `build_elapsed` from
  the recorded start, formats the summary with the monitor's shared
  `format_resources` renderer, emits it and destroys the leaf.
  `finish_install` passes `record_timing = false`, so its CPU figure has no
  `(Nx)` suffix, matching Portage's `_cgroup_finish(..., record=False)`.
- Call sites: parallel scheduler after each worker result and
  `merge_one_built_entry` after the merge/clean; serial captured split after
  `build_one_source_entry` and `merge_one_built_entry`; serial fused path's
  pre-merge hook (`finish_build`) and after `run_merge_with_hook`
  (`finish_install`); `--buildpkgonly` after `run_package`;
  `merge_one_binary_entry` after `merge_binpkg`. No manager active means
  these are no-ops.

## fn emit_summary
- Implements Portage's `SchedulerInterface.output` + `_logger.log` +
  `_status_display.displayMessage(msg, raw=True)` combination:
  foreground prints the raw line to stdout; an existing build log gets the
  line appended (a `.gz` path gets a new gzip member); the logger callback
  always receives `" {msg}"` (`append_emerge_log` writes
  `/var/log/emerge.log`, best effort); background mode echoes through
  `StatusDisplay::display_message_raw` only at `verbose_level >= 2`.
  A missing log path is filtered out before opening (prompt 1067), so
  background mode never falls back to stdout; the ENOENT/ESTALE fallback of
  `SchedulerInterface.output` remains for a foreground/racing log.

## tests
- `summary_message_matches_observability_rendering`,
  `summary_message_is_absent_without_counters`: exact summary text, freeze
  dropping `mem_current`, absent without counters.
- `emit_summary_foreground_prints_and_appends_log`: raw stdout line, log
  append, logger callback.
- `emit_summary_background_with_missing_log_keeps_stdout_empty`: prompt 1067
  (empty stdout, logger + `-vv` echo).
- `emit_summary_background_echo_requires_double_verbose`: prompt 1069
  (`0/1` silent, `2/3` echo, log written at all levels).
- `emit_summary_appends_gzip_member_to_compressed_log`: `.gz` member append.
- `cleanup_stale_reaps_dead_cgroups_and_spares_live_ones`: stale hierarchy
  removal and live-pid preservation on a plain temp tree.
- `manager_tracks_leaf_stats_and_closes_cleanly`: sanitize/leaf, start/elapsed,
  fixture read, freeze/format, destroy and close.
- `guard_is_none_when_feature_off_or_cgroupfs_unavailable`: degraded mode is
  silent and creates nothing.
- `active_manager_ensures_phase_leaf_and_clears_on_drop` and
  `finish_build_logs_summary_and_destroys_leaf`: active-handle leaf creation,
  finish path appending to the log and destroying the leaf.
