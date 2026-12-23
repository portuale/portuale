# crates/portuale-agent/src/runner.rs
The FIFO job runner: one job at a time, each in its own PTY.

## struct Runner / struct Shared
- `Runner::views` is an `Arc<Views>` rather than a plain `Views` because the worker thread also needs the view table: pruning must know which jobs have an open view. The public `views()` accessor still hands out `&Views`.
- `Shared::retention` is the rule the worker applies. It is `None` for every constructor that predates `adopt_with_retention`, so the existing tests and `portuale-agent run` keep their behaviour with no pruning at all.

## fn adopt / fn adopt_with_retention
- `adopt` is now a thin `None` wrapper; the real constructor takes the optional rule. Startup order is: scan the job root, take the open-view guard (empty, because the socket server does not exist yet), take the state lock, install the scan's `known`/`finished`/queue, then prune.
- The view table is created before the scan so this block and the worker share one registry. Taking the view guard before the state lock is deliberate: `Views::produce` takes the registry lock and then asks the runner for the running emulator (state lock), so the only safe order anywhere in this file is registry → state.
- Pruning at startup can remove many directories while both locks are held. That is acceptable because no client exists yet; the notifying worker is not running.

## fn dispatch / fn prune_finished
- Pruning happens after `finished.insert`, inside the same state-lock block. Holding the state lock through `prune` means no job can start, end or be reattached between the live check and the removal; holding the `OpenJobs` guard means no view can open either.
- `live` is the open views plus the running job plus every queued `Work` entry. Terminal `known` jobs are deliberately not live: `prune` itself refuses to touch a record that is not terminal, and a finished job must be removable.
- Removed ids leave `known` and `finished` together, so `wait` and `cancel` stop answering for a job whose directory is gone instead of failing on a missing file.

## Locking summary
- `state` → nothing else. `registry` → `state` when a frame needs the live emulator. No path takes `state` and then `registry`; `prune_finished` is only ever reached with both already held in the registry → state order.

## fn lock_started / State.starting
- #1138. A job reads `running` as soon as the wrapper is spawned, before the command holds the terminal. A `^C` typed then reached the wrapper, which ignores it: `cancel` answered success and the job ran on. `kill` under `JobScope::None` had the same hole, since the command was still in the wrapper's process group, which the kill skips; it answered success and recorded `killed` for a job that finished normally.
- The sign that the command has started is `tcgetpgrp` on the master no longer naming the wrapper's pid (the wrapper leads the session made in `pty`; `systemd-run --scope` execs in place, so the pid holds there too). An error from the call counts as not started. No protocol with the wrapper is needed, so an older wrapper works the same.
- `State::starting` is cleared the first time the handover is seen, so a command that later gives the terminal back (an interactive shell exiting) is not waited for again. An adopted job has none.
- The wait is bounded by `START_DEADLINE`. After it `cancel` returns an I/O error and records nothing; `kill` goes on, so the escalation still works on a wrapper that hangs.
- `job_exec` restores `SIGINT` and `SIGQUIT` before `tcsetpgrp`, not after: the agent may send the interrupt as soon as the foreground group changes, and an ignored signal is discarded.
- #1140. `write_input` waits the same way (and fails with the same error after `START_DEADLINE`, writing nothing): a `^C` typed as raw input in the first milliseconds reached only the wrapper. All input waits, not just `^C`; the agent does not inspect the bytes.
- The regression tests (`*_before_the_command_has_the_terminal_is_not_lost` in `tests/runner.rs`) hold the wrapper back with a script that ignores `SIGINT`, sleeps, then execs the real binary.

## fn kill / struct Wrapper
- The merge check happens under the state lock after the `cancel`-style `known`/`running` checks, so a job that is not the running one answers `JobNotRunning` before any refusal. Under `JobScope::None` the wrapper's liveness is checked through its pidfd with `pidfd_send_signal(fd, 0)`: a pidfd keeps the identity across a pid recycle, where `kill(pid, 0)` does not. Only then is `kill_requested` set, so a refusal or a wrapper that already ended signals nothing and records no kill.
- The systemd path signals the scope by name, so it needs no pid and works for an adopted job too. A `systemctl` that cannot be spawned clears `kill_requested` again, because no signal was sent.
- Under `JobScope::None` every process group whose session is the wrapper's is killed except the wrapper's own group. The wrapper is the session leader and stays in its own group, so it survives to write `status.json`; `job_exec` gives the command a different group. A process that called `setsid` has left the session and is not reached.
- An adopted job under `JobScope::None` gets its wrapper back from `adopted_wrapper` (#1015): the recorded `wrapper_pid` is accepted only when `/proc/<pid>/cmdline` begins `<executable> job-exec <job dir>` (the wrapper's argv is `[exe, job-exec, dir, --, argv…]`, so a prefix match), after the pidfd is open and with a liveness check afterwards, so a recycled pid fails and the kill stays `JobNotRunning` (`an_adopted_kill_refuses_a_foreign_pid`). Under a systemd scope nothing changes. The in-merge refusal still applies to adopted jobs: their event pipe is gone, so the merge state is `Unknown` for good and a job whose argv merges packages stays unkillable, by design.

## struct MergeWatch / fn read_events / fn attempt
- One `pipe2(O_CLOEXEC)` per job, created in `attempt`. The write end is duplicated to `pty::EVENT_FD` in the child's `pre_exec` (clearing close-on-exec explicitly, since `dup2(fd, fd)` is a no-op that would leave it set) and named in the child's `PORTUALE_EVENT_FD`. The parent drops its write end after the spawn, so the pipe reaches end-of-file when the job tree ends. `portuale` takes the descriptor and sets it close-on-exec for its own children, so no build phase inherits it.
- The reader thread parses NDJSON lines into `MergeWatch` under its own lock; it never touches the runner lock. `InMerge` means a cpv has an open `merge_start`; `NotInMerge` means at least one event line was parsed and no bracket is open; `Unknown` means no pipe (an adopted job) or no line ever parsed (an unmerge/depclean, a pretend run, a silent program). A line that is not a JSON event, and an event outside the merge vocabulary, leave the state as it was. A closed pipe leaves the last state. If the watcher thread cannot start, the pipe is closed whole and the state stays unknown, so the job still runs.
- The Unknown rule is `merges_packages`: a job whose program is `portuale`, `mrg`, `emerge` or `sestante` is refused, because it may be merging without saying so; any other program cannot write `$ROOT`, so it is allowed. `revdep-rebuild` is not in that list yet; it runs emerge and can install packages, so adding it is the next widening.
- Known gap: a replaced same-slot instance is unmerged without a `merge_start` of its own, because a bracket for a same-version reinstall would nest for the same cpv. `unmerge_one_installed` skips its bracket for the replace loop, so the protection during the merge comes from the new package's open bracket, not from the old cpv. A path that unmerges outside a merge bracket (a cleanup after a failed merge, or a future reordering) is therefore not covered by the event stream. The replace loop itself is a short window inside the new bracket.

## fn finish (the killed outcome)
- A job that ends after `kill_requested` is `Cancelled` with `last_event` `killed` whatever the wrapper reported, and keeps the wrapper's error (or the signal-derived reason) in `reason`. This covers the systemd scope, where the wrapper dies before writing `status.json`. A cancel still needs an actual `SIGINT` or exit 130, or the job is recorded by its own outcome.

## fn write_input / fn resize
- `write_input` takes the `cancel`-style checks under the state lock taken by `lock_started`, clones the master `Arc`, and writes outside it: a full terminal input queue must not block the runner queue. The master is non-blocking, so `WouldBlock` is retried until a one-second deadline; `EIO` means the slave closed and answers `JobNotRunning` as in `cancel`.
- `resize` sets the kernel size first (`tcsetwinsize` sends `SIGWINCH` to the foreground group), then, under the emulator lock, sets the same size on the parser and records `processed_bytes` as `at_byte`. The two calls are adjacent under the lock, so the record names exactly the byte the new width begins at.
- The record is loaded and saved under the state lock, and `run_job` merges the on-disk `resizes` back into its in-memory record under the same lock before saving the final state: the runner loaded that record before the job started, and a routine final save must not erase a resize or resurrect `running` after the job ended.
- An adopted job rebuilds the emulator with `replay_with_resizes`, so the recorded sizes apply at their bytes; `settle_resizes` covers a size recorded at the end of `pty.raw`.

## fn subscribe / the publish points
- `Shared::publishers` is the connection-facing fan-out. `Runner::subscribe` only adds a subscription; publishing is done by the threads that already change a job's state, so no poller and no extra thread exists.
- Every publish happens while the state lock is held. The publisher takes only its own lock and does `try_send`, so there is no lock-order path back into the runner and the event order follows the state order: `queued` in `submit`, `running` after the record says so in `attempt` (and when an adopted job is reattached), the final state after `finished.insert` in `dispatch` and in `close_orphan`, and `orphaned` in `mark_orphaned`.
- Publishing `orphaned` in `mark_orphaned` and then the returned state in `dispatch` can report `orphaned` twice on the adopted-job path where the terminal could not be reopened. The event is idempotent and the second one is what `dispatch` reports for every job; the duplicate is accepted rather than adding tracking state for one rare path.
- A `Sender::try_send` on a full queue removes the subscription and sets its lagged flag; the runner never retries, so an event lost to a slow subscriber is reported as `Lagged` and the client resyncs with `list`.

## struct Attachment / enum AttachEvent / struct AttachFeed
- One attachment per job, because the PTY master already has a single reader and a second writer would let two clients race on the line discipline. `AttachFeed` is the per-job hand-off: `State.attach` holds it, `pump_bytes` pushes into it, and a dropped `Attachment` releases it by generation, so a detach racing with a new attach cannot clear the newcomer's sender.
- `pump_bytes` takes the emulator lock around `process` and `push`. An attach takes the same lock while it snapshots `screen_contents_formatted` and installs its sender, so the screen holds exactly the bytes before the first queued chunk: no gap and no repeated chunk. That is why the push sits under the emulator lock rather than after it.
- `try_send` never blocks the pump. A full queue (256 chunks) or a closed receiver drops the sender and sets the feed's dropped flag; the receiver drains what it has and then reports `Dropped` once. Each chunk is at most one 64 KiB read, and its base64 fits one frame.
- `End(state)` is sent by the worker's cleanup in `dispatch`, not by `attempt`, because only there is the record final (`finish` runs in `run_job`). The pump has joined by then, so the end is queued after every data chunk.
- `Runner::attach` on a job that is not running returns an `Attachment` with an `End` already queued and no screen; `is_attached` then says false and the server answers `attach_end` alone. A finished job has no emulator left (only `screen.dat`), which `view` serves.
