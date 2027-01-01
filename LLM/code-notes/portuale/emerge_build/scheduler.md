# crates/portuale/src/emerge_build/scheduler.rs
The parallel build scheduler (`--jobs`): concurrent `install` builds, serialized vdb merges.

## fn build_one_source_entry
- Ports Portage's `_emerge/EbuildBuild` (+ `EbuildBinpkg`): the `install` phase chain and any `--buildpkg` binpkg for one source entry, WITHOUT the vdb merge. Returns the located ebuild path for `merge_one_built_entry` to reuse. Safe to run from a scheduler worker thread: every build gets its own `${PORTAGE_BUILDDIR}` (`<tmpdir>/portage/<cat>/<pkg>-<ver>`) and `run_commands` passes the environment explicitly (no `std::env::set_var`). The log tail goes to `${T}/build.log` (Portage's `PORTAGE_LOG_FILE`).
- The build half prints Portage's `MergeListItem._start` per-package line (backlog #177) when the build starts, exactly where Portage starts the `EbuildBuild` chain, and writes the `>>> emerge … to ROOT/` `emerge.log` line (`emerge_log.md`).
- Per-package `PORTAGE_TMPDIR` (backlog #99): log, pre-clean and phase chain all live under the matched value.
- `prepare_build_dirs` truncates a stale build.log; see `logs.rs` for why truncation (not deletion) matters with `PORTAGE_LOGDIR`.
- A captured parallel build runs through Portage's `bash` (not the embedded `brush`): Portage uses bash for builds regardless of portuale's default backend, and its stdout+stderr redirect to `build.log` cleanly at the OS level.
- Pre-clean ports Portage's `_emerge/EbuildBuild._start_pre_clean`: the `clean` phase runs before every build unconditionally (`noclean` only skips the post-merge clean). Backlog #42; see `merge_one_source_entry` for the full grounding.
- The binpkg `USE` field is Portage's `Package.use.enabled` as `_pkgindex_entry` writes it: not the ebuild's default, but the `use_flags_display`-derived `USE` env var `entry_build_env` already resolved for the phase, reused verbatim rather than re-derived.
- Per-package `FEATURES` (backlog #130): the shared run-wide `PackageOptions` does not see the entry's `package.env` `FEATURES` fold, so clone it and re-derive the binpkg-affecting tokens (`binpkg-multi-instance`/`buildpkg-live`/`binpkg-signing`) from the same per-entry folded list `entry_resolved_features` computes for the phase env.
- `BUILD_ID` gate ports Portage's `EbuildBinpkg._start` (backlog #147 S1 ruling (i)): the binpkg layout is run-wide-only (Portage's bintree binds its allocator once), while the `BUILD_ID` export follows the entry's own token (Portage `EbuildBinpkg.py:47-48`).
- Backlog numbers removed from the comment (original text): Same merge-path `EbuildExecuter` skip as the serial merge above (backlog #456); the background capture only decides where the phases that do run are logged. Portage: _emerge/EbuildExecuter.py, _can_skip_source_phases

## fn merge_one_built_entry
- Ports Portage's `_emerge/EbuildMerge` (always serialized; only the build runs in parallel). Checks the same `${PORTAGE_BUILDDIR}/.installed` marker `install` leaves behind; same-slot replace via `merge_after_install`.
- The `>>> Jobs:` `maxval` lives on the run's `StatusDisplay`, computed by the caller (backlog #197) -- see `run_source_merge`.
- Per-package `FEATURES` (backlog #98): the merge half's gates (`feature_enabled`, the vdb-environment regeneration) read the per-entry folded list; `set_resolved_features` re-derives the merge-time tokens from it.
- Prints Portage's `PackageMerge._start` per-package line (backlog #177) right before the serialized vdb merge, exactly where Portage starts `EbuildMerge`.
- Reusing the captured `install` log path (`MergeOptions::log_file`) is what keeps `pkg_preinst`/`pkg_postinst` output appended after `install`'s in one continuous per-package log; previously it leaked straight to the terminal under `-jN`/`--quiet-build`.
- Post-merge clean ports Portage's `dblink.merge()` tail (`dbapi/vartree.py:6183-6198`): the `clean` phase runs after a successful merge unless `FEATURES=noclean` (the postinst-failure gate collapses into `status != 0`). `run_qmerge` itself deliberately does not clean, because Portage's `doebuild qmerge` implies noclean. Backlog #42.
- Prints Portage's `PackageMerge._install_exit` `Completed (N of M) cpv::repo` line (backlog #177) where portuale used to print its own `merged.` line, and writes the matching `::: completed emerge …` `emerge.log` line (`emerge_log.md`).
- A postinst failure (#444) prints `Completed` anyway and returns the `postinst failed` marker (see `merge_one_source_entry`); the world record and the post-merge clean below are both skipped for it. Nothing is added to `world`, matching Portage 3.0.83 (`EbuildMerge._merge_exit` returns before `Scheduler._world_atom`; #990 owner decision 2026-12-05, capture `LLM/evidence/02.990/s0.md`). Post-merge clean ports Portage's `dblink.merge()` tail (`dbapi/vartree.py:6183-6198`) -- which also never cleans after a postinst failure (bug #704866 rule) -- so the clean gate reads `outcome.status == 0`, not the marker.

## fn scheduler_skip_dependents (#987)
- Ports Portage's `Scheduler._calc_resume_list` after a failed build under `--keep-going`. A dependent is skipped only when `met_by_installed_copy` finds no installed copy that meets the atom the dependent records on the failed cp (version, slot and sub-slot, USE deps with the implicit IUSE, repository); the old #986 rule compared the version only. See `failure.md`. A dependent with no recorded edge on the failed cp counts as unmet.
- It takes `SchedulerSkipDependentsArgs` (index, entries, cp map, the `FailReport`, the skip set and the skipped names) because the report carries the target root and the profile's implicit IUSE, so this call site and `run_merge_loop` ask the same matcher with the same inputs.

## fn dropped_rows
- Field case `/Portuale/2026-12-30T18:00:04-00:00/seed-lxc-mysql`: `glib` failed; it has `PDEPEND` on `shared-mime-info`, which depends on `glib`, so `scheduler_skip_dependents` put `glib` back in `skip`. The log said `glib dropped because it requires shared-mime-info`, listed it twice in the failed summary and counted 8 packages for 7. Rows in `gone` are left out. The serial loop (`replan_after_failures`) never had the defect.

## fn run_build_scheduler, fn system_loadavg_1min
- Ports Portage's `_emerge/Scheduler.py` core. Portage merges one package at a time to avoid `collision-protect` / `CONTENTS` races. Bare `--jobs`/`-j` maps to `usize::MAX` (Portage's `max_jobs is True`).
- The load gate is shared with `regen.rs`'s `--jobs` dispatch (Portage's `PollScheduler._can_add_job` gates `MetadataRegen` the same way). A non-Linux host or sandboxed `/proc` yields `0.0`.
- `RunBuildSchedulerArgs.policy` is the director's `SchedulerPolicy` trait: a capped (`LoadAwarePolicy`) or uncapped (`UnlimitedPolicy`) scheduler is one caller-side value, never a loop change here.
- Known, documented cuts (same "narrow v1" pattern as the rest of this module): builds used to inherit phase output straight to the terminal and interleave under `-j` > 1 (Portage captures per-package build logs).
- `deps` reconstruction: `d`'s `required_by` lists the cps that depend on `d`, so the edge is `d -> r` for every `r` in `d.required_by` — narrowed for bootstrap pairs only (backlog #753 review C1): when the dep's cp has a bootstrap-marked row, the owner waits on the latest same-cp instance before it (boot < middles < definitive, the placement invariant), and only when the owner's own `deps` names the dep. Every other cp keeps the old last-index mapping bit for bit (multi-slot rows never narrow), so a non-bootstrap same-cp plan cannot change order; without the narrowing the middle waits on the definitive while the definitive waits on the middle, stranding a `--jobs>=2` bootstrap with rc 0 after one merge.
- Per-run `Scheduler._pkg_count` (backlog #177): every build/merge half prints its entry's own snapshot. The worker closure is `move` and cannot borrow the map, so the snapshot is copied.
- Dispatch asks the policy's two halves in trait-contract order (`max_jobs`, then `should_start`); Portage's `Scheduler._run` never gates the first build, so the DAG cannot deadlock. Identical decisions to the old inline `in_flight < jobs` + load-average gate for `LoadAwarePolicy`.
- Display event order ports Portage's `_schedule_tasks_imp` (`running = self._jobs` -- the `>>> Jobs: 0 of N complete, R running` line): the `>>> Jobs:` line prints at dispatch, before the worker's `>>> Emerging` line. On the build-ok path the `running` drop (`_build_exit` tail) fires before the serialized merge; on the merge-failure path only `failed` rises (`_merge_exit` / `_do_merge_exit`, `Scheduler.py:1543-1561`; no `running` event fires there because the build slot is already free from the tail above, and the `Some` arm fires none either, so each failure prints exactly Portage's lines); on the build-failure path `failed` rises before the `running` drop (`_build_exit` failure arm, `Scheduler.py:1641-1658`). Portage also prints a `>>> Failed to emerge ...` tail between the two on build failure; portuale's source-build failure rendering is unchanged by that slice.
- A failure without `--keep-going` ports Portage's `_keep_scheduling` (`_emerge/Scheduler.py:2201`): `note_landed` sets `halted`, so the dispatch loop starts no new build, while workers already running finish and their merges land. `_terminate_tasks` belongs to the `terminate()` signal path (`PollScheduler.py:96,106`), not to package failures; portuale's signal watcher kills live phases itself. The failed entry joins `gone`, a failed uninstall is reported, and `ledger.has_failures()` suppresses the stuck-list error so the run ends with the failure report, not "merge list cannot proceed". The per-run child `registry` of the old kill path is gone.
- Resume-list shrink on success ports Portage's serial-loop behavior (`Scheduler.py:1595-1602`): order-free removal by value, so parallel completion order is fine. `_merge_exit`'s `curval += 1` becomes `display.merge_finished()`.
- A postinst failure (#444) ends the pass (`halted`, Portage's `_keep_scheduling` gate) without dropping dependents: the merge landed, so they stay dispatchable -- the failed entry joins `merged` for dispatch purposes (like `Scheduler._task_complete`) but the saved resume list keeps it (like `vartree`, which removes it only on a clean return). What never ran re-plans in a resumed pass (`ledger.resuming`, `display.reset_for_resume`, progress remap, `resave_resume_list`); the dropped-notice epilogue skips its own `resuming` banner when a resume pass already printed one.

## fn wait_is_over
- The dispatch gate of `run_scheduler_loop`. It asks `met_by_installed_copy`, the same matcher `scheduler_skip_dependents` uses, so a dependent kept after a failure is also released. Before, only a bridged edge was released: the kept dependent waited for ever on the failed row, the resumed pass dispatched nothing, and `ledger.has_failures()` suppressed the stuck-list message.
- Field case `/Portuale/2026-12-29T11:26:31-00:00/krnl`: `glib-2.90.3` failed, `glib-2.88.4-r1` stayed, and `desktop-file-utils`, `gtk-doc`, `dconf` and `qemu` were neither built nor named. The serial loop (`replan_after_failures`) never had the defect.
- Test: `run_build_scheduler_keep_going_builds_dependents_the_installed_copy_serves`.

## fn worker_panic_message (#376)
- The scheduler keeps its own `tx` clone alive for the whole loop, so `rx.recv()` never reports a closed channel. A worker thread that panicked therefore sent nothing and the run waited forever (seen 2026-10-17: five scheduler tests parked in `recv` with no worker thread alive, at 0 CPU; the panic text was hidden by the test harness's output capture). The worker closure now runs under `catch_unwind` and sends `Err("<cat>/<pkg>: build thread panicked: <payload>")`.
- Known trigger: the stale-binary guard in `self_exe.rs` panics inside a worker when `target/release/portuale` is older than the sources. A `/tmp` at 98% inode use (leaked `portuale-gpkg-build*` and `portuale-vdbview*` directories) is the other likely trigger: `tempdir` creation panics.
- Backlog numbers removed from the comment (original text): The failure a worker thread that panicked reports in place of its result. Without it the scheduler would wait forever on a result nobody sends (its own `tx` clone keeps the channel open), so a panic became a silent hang (backlog #376).

## fn land_built_entry, fn note_landed (#512)

The up-front pretend pass itself moved to `pretend_pass.md` (#577):
the shared generic runner over `SourcePretendEntry`, each entry's
`run_pretend` composing its `${T}` log from a clean-proof staging
capture. What stays here is the `stdout`-lock replay sink and the single
`finish_failed_pretend` call. The `>>> Running pre-merge checks for
<cpv>` line ports Portage's `_status_msg("Running pre-merge checks for
...")` (`Scheduler.py:1085`); the pass's `max_jobs` clamp is
`pretend_max_jobs` now.
- Pre-#577 shape (superseded by `pretend_pass.md`, kept for provenance).
  Ports Portage's up-front `_run_pkg_pretend` (commit `1c8b75d73`): every build-bound entry runs `clean` + the `pretend` chain (up to `max_jobs` threads, each captured to `pretend-<pid>-<idx>.log` under the run tmpdir), then the captures replay to the sink in merge-list order and are deleted — Portage's buffered-then-replayed shape, including unlinking. A failure aborts before any build starts (Portage returns `FAILURE` before `_add_packages`, regardless of `--keep-going`). The replay sink is `stdout` on a non-pretend run (`pkg_pretend` output bypasses `--quiet`/`--jobs`, like Portage) and an injectable `&mut dyn Write` otherwise, so the order pin does not need process-stdout capture. The build then starts at `setup` (`skip_pretend`, see `ebuild_phases/commands.md`); the serial merge loop keeps the whole chain (pre-3.0.83 serial divergence, out of scope). Binary entries never reach this scheduler (the mixed dispatcher routes them to `merge_binpkg`, whose own pretend stays as-is).
- `land_built_entry` is the old recv-arm merge extracted verbatim (slot-free `build_finished`, serialized `merge_one_built_entry`, `job_failed` only on merge failure). `note_landed` is the old success/failure bookkeeping extracted verbatim, plus clearing the merge-wait queue on a stopping failure: terminated runs never drain it (Portage `8ac550470`, bug 961044). SIGINT itself needs no queue handling — `ExitOnSignalGuard` exits the process, so no further merge can start; oracle shape `13-sigint`.
- `pkg_pretend` failures under `--keep-going` (#1408): the scheduler records them in the ledger, adds the failed rows (and every copy of the same cpv) to `gone`, marks dependents skipped with `scheduler_skip_dependents` and blocked orphans with `skip_left_blocked`, prints the `*** Resuming merge...` banner once, remaps progress over the remaining rows and re-saves the resume list, then dispatches the survivors. `skip_left_blocked` is the blocked-orphan loop extracted from `note_landed` so both paths share it. The dispatch finder now excludes `gone` rows: without it a pretend-failed row that never started would be built with `skip_pretend`.
- Merge-wait wiring in `run_build_scheduler`: the wait set comes from `merge_wait_set` over the resolved `@system` set plus `features_hold_all_merges` for default `FEATURES`; a finished gated build always queues (no in-flight condition, `Scheduler.py:1833-1836`) and the queue drains whole, FIFO, per idle episode, before any dispatch (`Scheduler.py:2245-2280` plus the `_merge_wait_scheduled` build gate at `:2471`, `_build_exit` commit `3b1fc4238`). Portage's breaks before/after a system package only serialize queue-to-queue moves and are no-ops under portuale's always-serial merges. `StatusDisplay::set_merge_wait` feeds the `N merge wait` arm of `>>> Jobs:` (the pure `jobs_line` already rendered it; the display hardcoded `0` before). Dispatch reads `blocking_deps`, so only cyclic post-merge edges differ from the old `deps`.
- `_unsatisfied_system_deps` gating (`Scheduler.py:1686-1730`, `:2472`) is now ported (see below); the paragraph that called it a deliberate cut is superseded but kept for provenance: it only blocks new builds while other jobs run with unmerged runtime deps of a started system merge, a shape no scheduler test had (fixture runs start from an empty vdb; the wait-set members under test have no dependencies). The discriminating shape is a wait-set member with an unmerged runtime dep plus an unrelated build under `--jobs 2`. Evidence `LLM/evidence/2026-10-25-review/t2/S0.md` §4.

## fn unsatisfied_system_runtime_deps, fn system_deps_hold_new_builds
- Ports Portage's `_system_merge_started` (`Scheduler.py:1686-1730`), the `:2472` build gate and the `:1872` drain. `note_landed` fills the per-run set when a `wait_set` member lands and drains the landed entry on every merge (postinst-failed merges land too, like `_task_complete`); the dispatch loop starts nothing new while the set is non-empty and a build runs. The set is function-local, so returning drops it the way `_main_loop_cleanup` (`:1988`) clears Portage's.
- Differences from Portage, all forced by the serial-merge shape: the fill runs when the system merge *lands* rather than on a start-listener (merges run one at a time on the main thread, so start and land are atomic — no concurrent merge can observe the difference); membership is the scheduler's own `wait_set` (the `_deep_system_deps` equivalent) rather than a separate flag; and merge-wait-off system merges are already queued by `merge_wait_set` (see `merge_wait.md`), so the fill sees them exactly as Portage's listener does. The `/`-only skip mirrors `:1699-1702` and reads the run's target root.
- The runtime child edges come from the scheduler's own `deps` (the `required_by` inversion) narrowed by the entry's `deps` priorities: `runtime || runtime_post` and not satisfied. The `satisfied` bit lives on the merge-order digraph's edge copies only, so the check asks `dep_edge_satisfied_by_installed` against the target root's vdb at fill time (equivalent outcome: a child merged mid-run is already in `merged`; an installed-but-replaced match reads the same either way). `required_by`-only fallback edges count as runtime, like the digraph's synthesized edge; non-build entries (`scheduler_needs_build` false) and the system entry itself never enter the set.

Test seam (#596): `MergeOptions.system_gate_forced` makes the gate act as on `/` while `root`
stays the merge target (and the installed-package check keeps reading that root), so a test can run
the real dispatch loop without merging into the host. Production never sets it.

## display slot on queue (#512)
- A queued build frees its `running` slot at build exit (`build_finished` in the recv arm, before the gate), not at merge time: Portage's `_build_exit` tail drops `running` unconditionally, and the `>>> Jobs:` line would otherwise claim two builders while one builds. `land_built_entry` therefore never touches `running`; the drain path lands without it (already freed at queue time).

## review follow-ups (read-only review of #512)
- M3: the pass filters only `scheduler_needs_build`, where Portage's `_pkg_needs_pretend` also requires a non-uninstall op, EAPI 4+ and `pretend` in `DEFINED_PHASES`. Benign today (an empty pretend succeeds and replays nothing), at the cost of one clean+phase spawn per entry; entries carry no EAPI/`DEFINED_PHASES`, so gating would need aux-metadata reads. Revisit if a pretend-strict ebuild ever false-fails a build Portage runs.
- M7: the postinst arm joins `merged` without `merge_finished` (no `curval` bump), exactly as before — moved verbatim, not an S12 change.

## fn pretend_needs_run, fn pretend_one_entry, `Running pre-merge checks` (#544-#546)
- `pretend_needs_run` (New/Upgrade/Downgrade/Reinstall, either source) is the shared filter for every up-front pass (scheduler `-jN`, serial `-j1`, `--buildpkgonly`, mixed plan); the EAPI/`DEFINED_PHASES` half stays with the phase run itself (no hook file = no-op), like Portage's `_pkg_needs_pretend` minus its EAPI gate (pre-existing narrowing, unchanged).
- `pretend_one_entry` (capture path) is what `SourcePretendEntry::run_pretend` stages; the mixed plan's source arm delegates to the same impl instead of duplicating it. On a successful pretend it calls `process_pretend_elog` to hand the pretend `${T}/logging` to the elog modules, like Portage's `_run_pkg_pretend_one` `finally` (`portage.elog.elog_process(x.cpv, settings)` before `clean`); without it the next build's `clean` wiped `${T}` and `pkg_pretend` elog lines never reached the end-of-run summary or saved logs (#1384). A failed pretend stays with `Ledger::flush_elog`, which already processes the failed entry's `${T}`, so it is not saved twice. `process_pretend_elog` builds the `ElogTarget` with `entry_cpv_slot` and `split-elog` from options; the binary mixed path does the same on success in `ebuild_merge::from_binpkg::pretend_binary_entry` (`process_pretend_binary_elog`).
- Each entry's capture log is composed by its own `run_pretend` after `clean` (status line first, then the staged `clean`+`pretend` output), so the line heads every block in the replayed output (task-8 ruling: the line is pass output this task owns; 3 lines, no pins broken).

## fn process_pretend_elog (#1384)
- `pretend_one_entry` calls the helper after a successful pretend phase run, before returning, so `pkg_pretend`'s `elog` output reaches modules before the build's `clean` deletes `${T}`. Portage `_emerge/Scheduler.py::_run_pkg_pretend_one` calls `elog_process(x.cpv, settings)` in its `finally`; `process_batch` then queues the block for the end-of-run flush. A failed pretend is left to `Ledger::flush_elog`'s failed-entry processing of the same `${T}`, avoiding a second save.

## fn entry_features, pretend tree check
- One derivation for the entry's resolved `FEATURES`: the last `FEATURES`
  pair in `build_env`, else the run-wide `options.features`. `build_env` is
  the resolved phase env, so its pair already folds the run-wide value and
  any per-package `package.env` list. The source-build funnel and
  `pretend_one_entry`'s digest gate share it, so the two can never read
  different lists; `--buildpkgonly`'s pretend options carry an empty
  `features` field, which is why reading `options.features` there is wrong.
- `pretend_one_entry` runs `check_tree_digests` before `run_clean` unless
  that list carries `digest`: with `digest` the build funnel refreshes the
  Manifest and checks it later, and the pretend pass must not write the
  tree. A tree failure returns `{cp}-{version}: ` plus the joined lines,
  the funnel's format. Every source pretend caller (scheduler pass,
  serial loop, `--buildpkgonly`, mixed plan) goes through this one call.
  The ebuild exposure and the eclass limit are in the `manifest_check` note.

## fn run_build_scheduler

- Split (pure move) into `scheduler_graph`, `run_upfront_pretend`, `apply_pretend_failures`, `run_scheduler_loop` (`drain_wait_queue`, `run_ready_uninstalls`, `handle_build_result`), `stuck_entries` and `report_dropped_dependents`, with `SchedulerContext` for fixed inputs and `SchedulerState` for mutable state. The `stdout` replay lock lives and drops inside `run_upfront_pretend`, before the loop runs.
- reconstructed from the reverse `required_by` edges. Only a cp with
  a bootstrap-marked row narrows: among the dep's instances, the
  owner waits on the latest one merged before it builds (the peer
  the placement invariant guarantees: boot < middles <
  definitive), and the owner's own `deps` must name the dep (a stale
  required_by copy names none of the boot's dropped arms). Every
  other cp keeps exactly the old last-index mapping bit for bit —
  including multi-slot rows, which never narrow — so a non-bootstrap
  same-cp plan cannot change order (the post-merge cycle test keeps
  its forward edge for the same reason). Without the narrowing the
  middle waits on the definitive while the definitive waits on the
  middle, stranding a `--jobs>=2` bootstrap with rc 0 after one merge.

## fn builddir_is_free
- Added with #1049. Two plan entries of one `cat/pkg-version` (the same
  package for two roots, e.g. the running root's build-time copy and the
  `ROOT` one) share `${PORTAGE_TMPDIR}/portage/<cat>/<pf>`. With `--jobs`
  the dispatcher started both at once and the second `clean` wiped the
  first's `${T}`; in the stage1 cell `sys-apps/sed` failed this way. The
  gate keeps an entry back while another entry of the same directory is
  started and not yet merged, skipped or gone: the built image waits in
  that directory until it merges, so the hold lasts until landing, as
  Portage's `EbuildBuildDir` lock does (`_emerge/EbuildBuildDir.py`,
  `async_lock`; `_emerge/Scheduler.py`). Entries with different
  directories still overlap. An entry with no key (no version, or no
  matched tmpdir) is never held; it fails on its own when it starts.
  The pretend pass has the same rule through `builddir_key`.
- Open question, not fixed here: both rows of the cell's sed pair print
  `for /tmp/stage1root/`; whether the plan holds the package twice for the
  same root or `entry_merge_root` hides the running-root row is not
  established.

## fn wait_edges
- Added with #1051 (it replaced the `edge_owners` helper of #1050, which
  chose the rows that name the dependency in their `deps`). The wait graph is
  built from `required_by`, by `cat/pkg`. A package held at the running root
  and at `ROOT` has two rows, and the row at the running root is the one that
  builds, but it can carry no `deps` of its own, so picking the row by its
  `deps` still missed it: in the stage1 cell `app-misc/pax-utils` ran
  `src_configure` before `dev-build/meson-format-array` was merged. Now every
  row of the owner waits; the rebuild-parent and self-name exclusions apply
  per row as before. A bootstrap cp is still resolved per row by the
  narrowing branch.

## fn add_build_dep_edges
- Added with #1052, reworked with #1053. `required_by` is not the only record of a build dependency: `prepare_atom` cuts a running-root soft edge into an already visited atom and writes no `required_by` entry for it, and the row at `ROOT` that builds carries no `deps` of its own. So each row waits on every `BDEPEND` (key 4) its sibling rows record, on the rows at the running root, unless the wait would close a ring.
- The stage1 plan does hold such a ring: `pax-utils` -> `meson-format-array` -> `python` -> `util-linux` -> `virtual/libcrypt` -> `libxcrypt` -> `glibc` -> `pax-utils`. The weak link is a runtime-only wait on a row later in the plan, which the merge order already cut. `forward_runtime` makes that wait not gate the build, in every run (#1054, owner 2026-12-16: Portage's `_serialize_tasks` first takes leaves under ever looser predicates, and only when none is left breaks the cycle with `ignore_medium`, which keeps only unsatisfied build dependencies; `find_smallest_cycle` tries the post-merge level (`MEDIUM_POST`) before the runtime one (`MEDIUM_SOFT`), see `docs/portage-serialize-tasks-cycles.md` sections 3-4 and 8; a runtime-only package does not stop a build and can install later). portuale does not port the smallest-closure group choice nor the PDEPEND asap step (sections 4-5); it only cuts the edges inside the ring. In the ring test of `gating_path` the wait is skipped; in `blocking`, `cut_forward_runtime_in_rings` drops it only for the rows that still form one ring once the post-merge waits are gone, so a runtime wait on a later row outside every ring stays. The pinned test `blocking_deps_ignores_post_edges_of_cyclic_owners` still holds: post edges go first.
- A build dependency merged into `ROOT` is not at the running root: a stage build needs `PORTUALE_ALLOW_RUNNING_ROOT_WRITES=1`, or `meson-format-array` lands in `/tmp/stage1root` and `gentoo-functions` still dies in `src_configure` (cell run 23).

## fn build_dep_on_other_root
- Added with #1055. A package that names another only as a `BDEPEND` (key 4) needs that package at the running root, where the seed already holds one; the row of it that builds for `ROOT` is a different instance. The wait graph from `required_by` does not tell the two apart, and in the stage1 plan `glibc` waited on the `ROOT` row of `gcc` while `gcc` waited on `glibc`: 99 of 103 packages built, then the merge list could not proceed (cell run 24). Under `STAGE_BUILD` the wait is dropped; a normal run keeps it (#1054).


## fn gating_path
- Found in a seed-desk `emerge -uDavN @world`: after the plan the process grew one Vec to 128 GB and was killed. The search records a parent for each row it reaches; when `from` sits on a ring it got a parent too, so rebuilding the path from `to` walked the ring forever. `from` never gets a parent now, which ends every chain at `from`. Pinned by `build_dep_edges_end_the_path_search_when_the_dependency_is_on_a_ring`.

## fn forward_met_by_installed, fn cut_forward_runtime_in_rings

- After the runtime-only cut, `cut_forward_runtime_in_rings` looks for rings again. In a ring that is left, a wait of row `i` on a later row `d` is dropped when `i` names `d` in its `deps` and `d` is an installed package being upgraded or rebuilt (`PretendOutcome` is not `New`): the installed copy meets the dependency, and the merge order already put `i` first.
- Case: `glibc` builds with the installed `gcc` while `gcc` builds against `glibc`; both are upgrades in one plan. Without the second cut each waits on the other and the merge list stops with no build failing.
- The match is by category and package name, not by edge kind, so a runtime edge also qualifies once the ring is still there. The wait of the later row on the earlier one stays, so the order is kept. Portage: `_serialize_tasks`, `ignore_medium`, which keeps only the unsatisfied build dependencies (see `docs/portage-serialize-tasks-cycles.md`).
- Test: `forward_build_wait_on_an_installed_row_is_cut_in_a_ring` (fails without the second cut).
- A `New` row counts too when an installed version meets every atom (`met_by_installed_copy`): a new slot. Found in the fs-test run `/Portuale/2026-12-29T11:26:31-00:00/seed-llvm-mta`: `glibc` (BDEPEND `>=sys-devel/gcc-6.2`, met by installed `gcc:15`) waited on the new `gcc:16`, which waits on `glibc`; 87 packages never started and the merge ended with rc 1. Test: `forward_build_wait_on_a_new_slot_is_cut_when_an_installed_slot_meets_it`.

## merge-wait running-root visibility
- Portage 3.0.84 (`dcb8fa95b`, corrected `09af75d2b`): `run_build_scheduler` builds `wait_roots` from `MergeOptions::running_root` vs its target `root` and passes `WaitRoots::All` when they coincide, `WaitRoots::RunningOnly` when they differ. `None` (Default, direct/test callers) treats the merge root as the running root, preserving single-root tests; `MergeOptions::from_env` reads `PORTAGE_RUNNING_ROOT` for `emerge`/`--resume`. `WaitRoots::RunningOnly` models source builds' `SYSROOT` as the running root (Portuale has no `--sysroot`) and excludes a separate target ROOT even under `--root-deps`. Only the `merge_wait_set` system seeds are filtered; the `FEATURES=merge-wait` hold and `unsatisfied_system_runtime_deps` wiring keep reading `wait_set`, so the system gate and barrier agree. The other 3.0.84 scheduler/merge-wait prompts in this wave had no Portuale counterpart: binary package jobs never enter `run_build_scheduler` (mixed/binary plans stay serial), so binary jobs cannot hold/reschedule merge-wait; `--jobs-tmpdir-require-free-gb`, ebuild locks, and a setup-phase task queue are unimplemented.

## `--cycle-break` merge handling (Portage 3.0.84)
- A transient row's `cycle_use_changes` makes `merge_one_built_entry` set `MergeOptions::cycle_break_transient` (skip world record), and `note_landed` removes its own resume record on merge, drops every copy of a failed cpv, and lets `wait_edges` target the exact transient/final instance named by `cycle_targets`/`required_by`. `PendingRebuilds` records completed transient merges and clears them on the final build (`Scheduler._pending_rebuilds`).

## `[uninstall]` rows in fn run_build_scheduler (#1073, #1189)
- 2026-12-27: the rows also run after a failure without `--keep-going`. A build that was running when another failed still merges (#1398), so the installed package it blocks must go too, or both stay installed. A row with no `required_by` has nothing that landed to justify it, so it stays undone once `halted`.
- The `-jN` scheduler counts an `Uninstall` row as merged from the start (`scheduler_needs_build` is false), so the wait graph ignores it; `uninstall_ran` tracks the rows actually run. Each dispatch-loop turn, after queued merges drain and before new builds start, every uninstall row whose `required_by` anchors have landed runs in plan order through `run_uninstall_entry`, skipping one whose anchor cp failed or was skipped (`uninstall_waits_on_gone`). This is Portage's order (`Scheduler._choose_pkg` prefers ready uninstalls, `_emerge/Scheduler.py:2098`): a removal runs as soon as its blocker owner/replacement merges, not after all builds. Its failure reports (`!!! Failed to unmerge` plus the summary row in `failure.md`) and, without `--keep-going`, sets `halted` before later builds dispatch; running builds still finish.

## fn add_blocker_edges
- #1176: the wait graph had no edge between a blocker owner and the package replacing the blocked version, so under `--jobs` the owner could merge before the replacement failed. The edge follows the plan's order only, so it adds no ordering the serial path lacks.
