# crates/portuale/src/emerge_build/source_merge.rs
The source-merge loop: build, then merge, one entry at a time (serial), or via the parallel scheduler.

## struct RunSourceMergeArgs, fields capture_log / mode
- `capture_log` ports Portage's `Scheduler._background_mode`: redirect each package's build output to `${T}/build.log` instead of the terminal. Always true for `jobs` > 1 (a `-j` run must not interleave); otherwise driven by `--quiet-build=y` / `-q`. When set, the single-job path runs the same captured-build-then-serialized-merge split the scheduler uses.
- `mode` is backlog #197's scheduler-display mode (background + Jobs visibility). A serial captured run (`capture_log`) is always background (see `scheduler_status_mode`).

## fn run_source_merge
- Portuale's first source build-and-merge path for `emerge` itself. Runs the full `install` phase chain via `ebuild_merge::run_merge` (`pretend`→`setup`→…→`install` via embedded `brush` + `SRC_URI` fetch, then `merge_tree` + `pkg_preinst`/`pkg_postinst` + `env_update()`).
- `Upgrade`/`Downgrade`/`Reinstall`: `run_merge` merges the new version, then `ebuild_merge::unmerge_replaced_same_slot` (inside `merge_after_install`) unmerges the replaced same-slot version. That is Portage's `dblink.treewalk()` merge-then-unmerge order, with that version's own `pkg_prerm`/`pkg_postrm` run from its saved vdb environment.
- A `Binary` entry (only reachable with `--usepkg` without `--getbinpkg`) is a hard error; pass `--getbinpkg` for the mixed path (`emerge_getbinpkg::run_merge_plan`).
- One `JobStatusDisplay` per merge run (backlog #197); see `StatusDisplay` for the installed-noop narrowing of `maxval`.
- The `-jN` dispatch policy is one of the director's two `SchedulerPolicy` implementations: a bare `-j` runs uncapped (Portage's `max_jobs is True`), a numbered `--jobs=N` runs capped.
- The serial loop merges through the director's source engine (the same `SourceEngine::merge_entry` the mixed dispatcher runs per source unit) rather than calling `merge_one_source_entry` directly, so the merge-engine slot carries the production source-merge traffic.
- Per-run `Scheduler._pkg_count` (backlog #177): every entry prints its own positional snapshot.
- The captured serial split fires Portage's serial-background `>>> Jobs:` events (start, build-end, merge-land) around the same halves the `-jN` scheduler runs; on failure, Portage's `_build_exit` / `_merge_exit` failure arms (`Scheduler.py:1641-1658` / `:1543-1561`), each fired exactly once like the `-jN` scheduler.

## fn run_merge_loop
- Ports Portage's `Scheduler._calc_resume_list` for the `--keep-going` dependent-drop. Without `keep_going` stops at the first failure (`merge_one`'s `Err`), portuale's long-standing default. Portage's `emerge` also exits non-zero when anything failed under `--keep-going`.
- The drop test is `met_by_installed_copy(dep, &x, report.root, &report.implicit_iuse)`: the dependent stays when every atom it records on the failed cp has an installed match — version, slot and sub-slot, USE deps with the implicit IUSE, repository. Since #987 the atom is matched against the VDB, not the failed entry's version (the #986 rule), and a dependent with no recorded edge is unmet. See `failure.md`.
- Each successful merge removes its own package (Portage `Scheduler.py:1595-1602`) from the up-front-saved resume list (and commits), so a SIGKILL leaves exactly the tail for `--resume`. A no-op "merge" (already installed) was never saved, so its removal is a silent no-op.
- A postinst failure (#444) drops nothing: the merge landed, so dependents stay satisfiable through the live vdb entry. The pass still re-plans (`resuming` banner, restarted counters, resume-list re-save via `resave_resume_list`, `Scheduler._save_resume_list`), and the failed entry is recorded in the pass report (world/resume exclusion downstream) but never in `gone` (so a later drop notice never cites it as a requirement).
- `Uninstall` rows (#1073): the closures of `run_source_merge` and `emerge_getbinpkg::run_merge_plan` hand them to `run_uninstall_entry`, so the serial and mixed paths unmerge at the row's place in the plan (after its blocker owner, Portage `depgraph._serialize_tasks`). The loop skips a row whose anchor (`required_by`) is in `gone` (`uninstall_waits_on_gone`), and a failed unmerge is recorded but drops nothing, since nothing in the plan depends on a removal.
- `merge_one_source_entry` is also the `Source`-entry arm of `emerge_getbinpkg::run_merge_plan` (`emerge --getbinpkg`'s mixed source+binary merge); the mixed dispatcher routes `Binary` entries to `merge_binpkg` before ever calling it.

## fn run_merge_loop_after_pretend, fn replan_after_failures (#1408)
- `run_merge_loop` keeps its signature for the mixed merger and delegates to
  `run_merge_loop_with_pretend`. Under `--keep-going` the up-front
  `pkg_pretend` failures are recorded once (`Ledger::failed`) before the
  loop, the failed cps join `gone`, their transitive dependents (and
  blocked orphans) are dropped through the extracted
  `replan_after_failures`, the `*** Resuming merge...` banner prints once,
  and the survivors merge. Without `--keep-going` `finish_failed_pretend`
  still stops before anything builds.
- `replan_after_failures` is the old in-loop drop block parameterised over a
  list of failed cps: empty for a postinst failure (nothing drops, survivors
  continue under restarted counters), one cp for a normal build failure,
  and every pretend-failed cp for the pre-loop batch. The pre-loop batch is
  Portage's outer keep-going loop over a saved resume list
  (`Scheduler.merge()` `_calc_resume_list` after `_merge()` returned
  FAILURE from `_run_pkg_pretend`).

## fn resave_resume_list (#444)
- Re-saves the resume list for a resumed `--keep-going` pass (favorites and options read back, mergelist replaced by the survivors), Portage's `_save_resume_list` after `_calc_resume_list`. A pass with nothing left keeps the per-merge shrink's tail (a lone or non-keep-going failure never re-saves, so the failed entry stays replayable, matching the pinned `--resume` shape).

## fn merge_one_source_entry
- A blocker-removal task is not a merge (backlog #72 B3); it returns early here. Since #1073 the callers run it through `run_uninstall_entry` before they reach this function.
- Prints Portage's `MergeListItem._start` per-package line (backlog #177) and writes the matching `>>> emerge … to ROOT/` / `::: completed emerge …` `emerge.log` lines through `emerge_log` (`emerge_log.md`).
- The resolved `USE` for the entry lets `bin/ebuild.sh`'s `use()` (and every USE-conditional in the phases) see the flags; `phase_env_vars` would otherwise leave `USE=""`. Narrowing: the IUSE-declared enabled flags only (`GraphEntry::use_flags_display`), not the implicit/arch part of the effective set.
- Per-package `FEATURES` (backlog #98): this entry's gates (Rust-side `feature_enabled` and the vdb-environment regeneration) read the per-entry folded list; `set_resolved_features` re-derives the merge-time tokens.
- Per-package `PORTAGE_TMPDIR` (backlog #99).
- Pre-clean ports Portage's `_emerge/EbuildBuild._start_pre_clean` (`EbuildBuild.py:207-229`) and `Scheduler.py:969-981`/`:1119-1139`: the `clean` phase runs before every build, unconditionally (`noclean` only skips the *post*-merge clean). Without it a stale `.installed` marker or an already-`instprep`ped image from an earlier build in the same `${PORTAGE_BUILDDIR}` silently skips `install` (backlog #42, found in #38 S4).
- `Installing` ports Portage's `PackageMerge._start` per-package line (backlog #177), printed from `run_merge`'s pre-merge hook: Portage wraps the finished `EbuildBuild` in a `PackageMerge` (`Scheduler._build_exit`, `Scheduler.py:1615-1621`), so `Installing` lands after the build phase output (and the `--buildpkg` packaging) and before the `EbuildMerge` vdb merge, the same point the `-jN` scheduler's build/merge split prints it (before the serialized `run_qmerge`). A failed build never reaches the hook, so no `Installing` prints for it, exactly like Portage queuing no merge for a failed build.
- Prints Portage's `PackageMerge._install_exit` `Completed (N of M) cpv::repo` line (backlog #177) where portuale used to print its own `merged.` line.
- A postinst failure (#444) prints `Completed` anyway (Portage's `_install_exit` runs because `EbuildMerge` returns before setting `postinst_failure`) and returns the `postinst failed` marker instead of `merge failed`, skipping the world record below. That keeps `world` untouched, as Portage 3.0.83 does (`EbuildMerge._merge_exit` returns before `Scheduler._world_atom`; #990 owner decision 2026-12-05, capture `LLM/evidence/02.990/s0.md`). The post-merge clean was already skipped by the merge itself (never after a postinst failure).

## serial `-j1` up-front pretend pass (#545, #577)
- `run_source_merge` with `jobs == 1` runs the shared pass with
  `jobs = 1` before `run_merge_loop` and threads `skip_pretend: true`
  through both serial branches (`build_one_source_entry` captured split
  and `SourceEngine::merge_entry`, the latter via the
  `SourceEngine::skip_pretend` field into `merge_one_source_entry` ->
  `run_merge_with_hook` -> `run_commands`). A pretend failure aborts via
  `finish_failed_pretend` (already-reported failure, nothing builds).
  Portage: `Scheduler._run_pkg_pretend` with `max_jobs=1`, whose
  `buffered = max_jobs > 1` gate takes the unbuffered path -- since #577
  each entry's block replays before the next starts (the phases still
  capture to a file; only the replay timing is live).
  Same bytes either way; see `pretend_pass.md`.
- `MergeOneSourceEntryArgs::skip_pretend` and `RunMergeWithHookArgs::skip_pretend` (new) thread into `RunCommandsArgs::skip_pretend` (new; every other caller passes `false`, preserving `doebuild()` full-chain behavior). `run_merge` (the direct path) passes `false`.
- `MergeOneSourceEntryArgs::skip_pretend` and `RunMergeWithHookArgs::skip_pretend` (new) thread into `RunCommandsArgs::skip_pretend` (new; every other caller passes `false`, preserving `doebuild()` full-chain behavior). `run_merge` (the direct path) passes `false`.


## `--cycle-break` serial merge (Portage 3.0.84)
- `run_source_merge` unions `required_by` across duplicate cpv rows, marks the per-entry options transient (skip world), removes the merged transient's resume record with `remove_merged_entry_with_cycle_break`, re-saves `cycle_break` marks for survivors, and feeds `PendingRebuilds` so a failed final build prints the reduced-USE warning.
