# crates/portuale/src/ebuild_phases/scheduler_registry.rs
Subprocess placement and signal-watcher registration for ebuild phases.

## fn spawn_trackable_pid
- `NewSession` phases get `setsid` in `pre_exec` (so the pid is the process group id and the signal watcher can kill the whole tree by group); `ParentGroup` phases stay in portuale's group and get no hook. The live child is registered with `signal_exit::note_spawned` and removed with `note_exited` when reaped, which is what `terminate_and_exit` signals.
- The former per-run child registry and `kill_registered_children` were removed with #1398: a package failure without `--keep-going` stops scheduling rather than killing running builds (`_emerge/Scheduler.py`, `_keep_scheduling`), and `_terminate_tasks` is the signal path. The signal watcher's `LiveMap` is the remaining live-child truth.

### Removed registry history (facts kept for fact coverage)
- The old module doc cited `PollScheduler.py, _terminate_tasks; Scheduler.py, _terminate_tasks`, one registry per `run_build_scheduler` call shared with its worker threads, and the safety argument that no phase body `tokio::spawn`s an inner task so `block_on` drives it on the calling thread. It also mentioned `_terminated_tasks`, `PhasePlacement::ParentGroup`, `SIGTERM`, `ESRCH`, Portage's non-blocking "return without waiting" semantics, and `AsynchronousTask.py, cancel`.

## enum PhasePlacement (#408)

Backlog #408: phases used to be spawned with `process_group(0)` while the terminal's foreground group stayed portuale's. Any `bash -i` inside a phase (`app-shells/bash`'s `make check`) then did `kill(0, SIGTTIN)` and stopped the whole group for good. Stdin was irrelevant: `bash -i` opens `/dev/tty` or uses stderr (probe, `LLM/evidence/2026-10-18-408-s0/` and `LLM/2026-10-18-batch-plan.review.md`, cases A/C/J/K). Portage never makes a process group: pid-sandbox phases run under `bin/pid-ns-init:96` (`os.setsid()`), and `_global_pid_phases = {config, preinst, prerm, postinst, postrm}` (`doebuild.py:141`) stay in emerge's foreground group. portuale: `NewSession` (`setsid` in `pre_exec`, pgid == pid, so `kill(-pgid)` still reaches the tree) for every phase script except those five, which are `ParentGroup`. Known deltas, both deliberate: a build phase gets a session even when `pid-sandbox` is off (Portage leaves it in emerge's group; kept so the signal watcher's group kill still reaches `make`'s children), and Ctrl-C reaches only portuale (backlog #411: no signal forwarding, as before the change).
