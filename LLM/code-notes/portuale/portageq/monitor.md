# crates/portuale/src/portageq/monitor.rs
The observability writer: `emerge-<pid>.json` plus `emerge-<pid>.sock` under
`<EPREFIX>/run/portage`, served while a merge runs.

## module
- S1 of the observability-socket plan (S0: `LLM/evidence/02.929/S0-writer-absent.md`
  records that no writer existed, so file+sock ship together; `LLM/evidence/02.930/`
  pins the reader's newline-delimited framing the socket must speak). Portage
  `lib/_emerge/_observability.py` is the lifecycle hint; the charter's fifth
  property (something the operator can watch) is the reason.
- Reader contract: `jobs.rs` reads one line per socket connection (`read_line`
  + `parse_json`), so the socket serves the snapshot compacted to a single
  line, while the file keeps the indented form an operator can read. Both are
  rendered from one `jobs::Json` value, so the schema cannot drift between them.
- Lifecycle: `start` creates the dir (0755), unlinks a stale socket left by a
  crash, binds, narrows the socket to (0600), writes the initial snapshot
  (0644), and spawns the server thread; `close`/`Drop` stops the thread and
  removes both files. The accept
  loop is nonblocking with a shutdown flag, plus a wake-connect in `shutdown`
  for a blocking `accept`. Any failure warns process-wide once (`WARNED`) and
  returns a disabled monitor whose `update` is a silent no-op.
- Hook: `start_for_merge` gates on the merge's resolved `FEATURES`
  (`merge_options.features`, env fallback like the other folds) and is called
  from `pretend/merge_run.rs` (`run_source_merge_plan`, `run_binary_merge_plan`
  after the remote branch, so remote merges publish nothing locally). The
  monitor is a `let _monitor` local: `Drop` cleans up on every exit path, and
  the hook lines sit outside `run_build_scheduler` (see S1.3 below).

## struct JobCounts
- The counters the reader prints, plus `merge_wait`. They are the `StatusDisplay`
  counters field for field (`observed_counts` in `emerge_build/status.rs`);
  `max` is the `--jobs` limit (`set_max_jobs`, `true` for a bare `-j`, 1 by
  default) and `merges_pending` is always 0: merges run inline behind their build, so there
  is no merge queue (Portage's counts `_task_queues.merge`; the merge-wait
  queue is `merge_wait`).

## per-task wiring (#951)
- `Shared` holds the `State` (counters, `max_jobs`, tasks) and the file path;
  every report goes through `Shared::change`, which edits the state under the
  lock and rewrites file and socket line from it. `ACTIVE` is the one
  process-wide handle, set by `start_for_merge` (not by `start`, so unit tests
  stay independent) and cleared by `stop`; the free functions `task_started`,
  `task_phase`, `task_built`, `task_waiting`, `task_done`, `counts_changed`,
  `set_max_jobs` are no-ops without a monitor.
- Row schema is Portage's schema 3 (`_observability.py:build_snapshot`):
  `cpv category pf root operation binary kind phase merge_wait pid start_time
  phase_start_time elapsed build_elapsed`, plus `builddir` once the task knows
  its `PORTAGE_BUILDDIR` (omitted until then). `operation` is always `merge`,
  `pid` is `null` (portuale does not track the phase pid), no `resources` (the
  cgroup reader is not wired). `elapsed` freezes at build end while the task
  waits. `builddir` and `log_file` come from
  `task_paths(cpv, root, builddir, log_file)`:
  `ebuild_phases/commands.rs` reports the computed environment's builddir
  and `PORTAGE_LOG_FILE` before the first phase,
  `emerge_build/fetchonly.rs` reports the fetch environment's builddir
  (no log), and `ebuild_merge/from_binpkg.rs` reports the binary merge's
  builddir and build log; a report for a task not in flight is a no-op.
  Each field is omitted until the task has one. `package.env` can move
  `PORTAGE_TMPDIR`, and with `PORTAGE_LOGDIR` set the log lives there
  instead of `${T}/build.log` (possibly as a gzip stream under
  `compress-build-logs`), so the actual paths are published rather than
  derived by readers.
- Sorting follows `_PHASE_LIFECYCLE_ORDER` (scheduler states and fallback task
  kinds, including `clean`, with `nofetch` before `unpack`), then phase entry
  time, CPV and root. `phase_start_time` is the time the current phase was
  entered, or the build finish while waiting to merge; leaving merge-wait
  (`task_waiting(..., false)`) resets it to the merge start. `task_phase`
  ignores a `clean` notification unless the existing phase is absent or
  `pretend`, so a post-build clean cannot regress a visible package.
- Key: `(category/package-version, root)`. The scheduler computes the CPV from
  the entry and passes the entry's merge root (`observe_task_*` in
  `emerge_build/status.rs`); the phase runner computes
  `env.category/env.split.pf` and passes the same root (`ebuild_phases/commands.rs`,
  just before `run_one_phase`; `emerge_build/fetchonly.rs` passes its root too).
  The two agree because the entry's version carries the revision. The same CPV
  built for two ROOTs keeps two independent rows: a phase or completion report
  matches both CPV and root, so one root never overwrites or clears the other.
  Portage: `_pkg_key(cpv, root)` and the root argument on every
  `ObservabilityMonitor` method (`lib/_emerge/_observability.py`).
- Call sites: `emerge_build/scheduler.rs` (dispatch, build end, merge-wait
  queue in/out, landing, failure), `emerge_build/source_merge.rs` (the
  serial-captured split), `emerge_getbinpkg.rs::run_merge_plan` (the serial
  and binary loop, which fires no `>>> Jobs:` events: it keeps its own counters
  and a binary task starts as a merge), `emerge_build/buildpkgonly.rs` and
  `emerge_build/fetchonly.rs` (real fetches only: a `--pretend` listing and a
  remote binary publish nothing). The three loops without `>>> Jobs:` events
  share `ObservedRun` (`emerge_build/status.rs`). A build-only or fetch-only
  run starts its own monitor in `pretend/mod.rs` (`start_for_merge` /
  `start_for_config`).
- Phases are only reported by `commands.rs` (the build chain); the merge half's
  `pkg_preinst`/`pkg_postinst` (`single_phase.rs`) leave the phase empty, so a
  merging task shows `null` there.
- Tests share the global: other merge tests running in the same binary write to
  the active monitor, so the end-to-end tests assert only their own package's row,
  and the two tests that register a monitor hold `TEST_ACTIVE` so they never
  receive each other's reports (`real_buildpkgonly_builds_a_real_binary_package_end_to_end`
  covers the build-only row).

## fn render_snapshot
- Returns `(pretty, line)`: the file bytes and the socket line. Structural
  newlines are the only raw ones (`Json::dumps` escapes newlines inside
  strings), so stripping them cannot corrupt a value.
- `State.resolve` is `Option<ProgressSnapshot>`. When `Some`, the snapshot
  gains one additive top-level object `resolve`
  (`deps`, `max_restarts`, `nodes`, `phase`, `restarts`, sorted by key);
  `schema` stays `1`. When `None` the snapshot is byte-identical to the
  earlier schema, so a merge-time reader never sees the key. The reader
  renders it as the `resolving:` line (`jobs.md`).

## resolve-time monitor
- `ResolveMonitor` wraps a `Monitor` started with `quiet = true`; `Monitor::start`
  never registers the process-wide `ACTIVE` handle (only `start_when`, the
  merge path, does), so the resolve monitor cannot displace the merge monitor
  that follows it.
- `start(config)` gates on the config's resolved `FEATURES` (env fallback) and
  returns `None` without `observability`; an unusable run dir disables the
  inner monitor silently and `start` then also returns `None`.
- `update` rewrites the snapshot with the resolver counters; `close` takes the
  inner monitor out of a `Mutex<Option<Monitor>>` and stops it, so both files
  are gone before the merge monitor binds the same pid-qualified names. A
  second `close` finds `None` and is a no-op; dropping the whole handle without
  `close` still cleans up through `Monitor::drop`.
- The process's running resolve monitor is also reachable through a private
  `Weak` cell (`ResolveMonitor::active`), which the progress timer reads to
  publish its ticks. It is weak on purpose: if the caller drops the handle
  without `close`, `Monitor::drop` still removes the files. Only the production
  `start` registers; the `#[cfg(test)] start_for_test(run_dir)` constructor
  used by the timer's test deliberately leaves the cell alone.
- The merge path's process-wide `ACTIVE` is a different cell: merge task
  reports never reach the resolve snapshot, and the resolve monitor never
  displaces the merge monitor that follows it.
- Divergences from Portage's snapshot, all deliberate: the `resolve` object
  is additive (`schema` stays `1`, a reader that does not know the key still
  parses the object); Portage's monitor lives inside the merge `Scheduler`, so
  a pretend run publishes nothing, while this one publishes during pretend
  (that is the point of the feature); and an unusable run directory is
  silent here, while Portage warns and disables its monitor (S0,
  `LLM/evidence/02.978/s0.md` lines 18-22).

## fn start
- Modes are Portage's (`lib/_emerge/_observability.py`, `_ensure_server` :622):
  the run directory is `0755`, the status file `0644`, the socket `0660`
  owned by the portage group when the chown succeeds, else `0600`. A bind
  gives the socket the umask's mode, so Portage `os.chown`s it to
  `portage_gid` and `os.chmod`s it (0660 on success, 0600 on OSError) after
  `bind` and before `listen`; portuale does the same right after the
  successful `bind`, and a failed chown leaves 0600 while a failed chmod is
  ignored like the directory's (the snapshot is still served). Group access
  rather than world access: every socket connection forces a republish past
  the rate limit.
- Only the socket changes group. The earlier answer (a) to the owner question
  was to leave the writer's privileges alone and `chown` every created file to
  `portage` when running as root. It was dropped because a group-writable
  `/run/portage` lets any phase-uid process (`FEATURES=userpriv`) plant a
  symlink at `emerge-<pid>.json`, and a root write that follows it
  (`std::fs::write` plus `set_permissions` plus `chown`) would rewrite,
  re-mode and re-own the target, for example `/etc/shadow`. Keeping the
  directory root-owned `0755` means a non-root run cannot publish at all;
  that is the accepted behaviour. The socket chown is to the portage group
  only and is best-effort (`PORTAGE_GRPNAME`, default `portage`, fallback 0
  like `portage.data.portage_gid`).

## fn start_for_merge
- Disabled (no warning) when `observability` is absent: the default when the
  feature is off is silence, matching the reader's hint behaviour.

## S1.3 merge-path justification
- Hook call sites (`grep -n "Monitor::start_for_merge" crates/portuale/src`):
  `pretend/merge_run.rs:114` (inside `run_source_merge_plan`, :65) and `:282`
  (inside `run_binary_merge_plan`, :188). Both are callers of the merge engines,
  never callees of `run_build_scheduler` (`emerge_build/scheduler.rs:800`;
  :798 in the plan predates #951's inserted lines): `run_source_merge` calls
  the scheduler for `-jN` only, and
  `emerge_getbinpkg::run_merge_plan` owns its own path. No touched line is
  scheduler-reached, so the scheduler end-to-end test (the workspace suite)
  is the sufficient gate; the full L1 + glibc+bash gate belongs to a slice
  that touches scheduler-reached lines.

## tests
- `sock_serves_one_snapshot_per_connection`: two connections get the same
  snapshot the file carries (parse-equal, socket exactly one line), an update
  moves both, dir 0755 / file 0644 asserted.
- `sock_removed_at_close`: a planted stale socket is replaced, close removes
  both files.
- `unwritable_run_path_disables_once`: an ENOTDIR run path (a file standing
  where the directory goes, so the failure is uid-independent) disables the
  monitor; updates are silent no-ops.
- `jobs_reads_the_socket_row_while_the_file_is_missing`: the S1.2 live shape
  without a merge — file deleted mid-run, the real reader (`read_snapshots`)
  still returns the socket row.
- `a_task_row_follows_build_then_merge_then_goes`: build with phase, merge,
  merge-wait, gone.
- `same_cpv_in_two_roots_keeps_two_independent_tasks`: the same CPV in `/`
  and `/prefix/` keeps two rows with independent phases and `phase_start_time`;
  the compile row sorts before the install row, and finishing the root row
  leaves the prefix row's clock untouched.
- `task_phase_sort_key_follows_lifecycle_order`,
  `task_phase_sort_key_breaks_ties_by_phase_start`,
  `task_phase_sort_key_falls_back_to_start_and_cpv_then_root`,
  `snapshot_merge_wait_phase_start_is_build_finished`,
  `snapshot_phase_start_time_follows_phase_and_merge_wait`,
  `note_phase_ignores_post_build_clean`,
  `task_built_clears_the_build_phase`,
  `build_snapshot_sorts_by_lifecycle_and_phase_entry`: the sort key, phase
  clock, clean-ignore and ordering rules above.
- `resolve_object_rendered_only_while_resolving`: exact pretty and one-line
  `resolve` blocks with all five fields; with `None` the key is absent and
  every other value (clock aside) is unchanged.
- `resolve_monitor_rebinds_a_stale_socket`: a planted `emerge-<pid>.sock`
  file is unlinked and rebound.
- `resolve_monitor_closes_before_merge_monitor_starts`: close removes both
  files, then a plain `Monitor` binds the same names and its snapshot has no
  `resolve` key.
- `quiet_start_prints_nothing_on_an_unwritable_dir`: `warn_once` is
  process-global, so each half re-executes the test binary (`--exact`,
  `--nocapture`); the quiet child's stderr is empty, the loud child prints
  exactly one warning.
- `socket_mode_matches_its_portage_group_access`: the socket is `0660` when
  group-owned by portage, else `0600`.
- `socket_is_open_to_the_portage_group`: whenever this process may chown the
  socket to the portage gid, it is portage-group-owned and `0660`.
- `json_mode_is_0644_and_dir_0755`: the run directory is `0755` and the
  status file `0644`.
- `resolve_monitor_uses_the_same_modes`: the resolve-time monitor produces
  the same three modes.
- `snapshot_includes_paths`: schema 3, `builddir` and `log_file` omitted
  before a task has them, then published from `task_paths` for the matching
  task while a task with no path keeps both keys absent.
- `only_the_socket_group_may_change`: the directory, `.json` and `.sock` keep
  the writer's uid; the directory and `.json` keep the writer's gid, while
  the socket keeps it or takes the portage group.

## gate test
- `emerge_build::tests::source_merge::source_merge_plan_publishes_a_socket_row_and_cleans_up`
  drives the hook through the real path: two fixture entries through
  `run_source_merge_plan` with `observability` in the resolved `FEATURES`,
  a scratch EPREFIX under `/tmp/opencode`, the real `portageq jobs` binary
  reading mid-run with the file deleted (so the row must come from the
  socket), and both files asserted gone after the plan returns.
