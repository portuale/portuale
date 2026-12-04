# 02.977 S3a — the timer thread

S3a only: the process-wide sink cell, the tick thread, its unit tests and the
emerge wiring. No pmtest change (S3b adds the contract tests).

Plan: [`../../02.977-resolver-progress-event.opus.md`](../../02.977-resolver-progress-event.opus.md),
Goal, "Children never see it", Q4/Q5, S3; S0 [`s0.md`](s0.md) ("Event stream",
"Notes for the later slices"); S1 `../../../../crates/portage-util/src/event.rs`;
S2 [`s2.md`](s2.md).

## What was built

### 1. The sink cell (`crates/portuale/src/progress.rs`, new)

`run()` (`crates/portuale/src/lib.rs`) still takes `EventSink::from_env()` as
its first statement, before any thread exists; it now hands it to
`progress::install`, a `OnceLock<Option<EventSink>>`. The emerge flow reads it
back through `progress::counters()`/`progress::start()`.

The cell is process-wide because the descriptor is inherited once per process.
It caches no counter: `counters(max_restarts)` builds the one
`Arc<ProgressCounters>` per run only when the sink is `Some`, and that `Arc`
travels into the resolver in `ResolveRequest::progress` (Q1/Q6). A run without
`PORTUALE_EVENT_FD` allocates nothing and starts no thread.

### 2. The ticker (`Ticker`)

`Ticker::should_write(snapshot, elapsed_ms)` holds only the last snapshot it
wrote and compares the snapshot, not the clock: `ProgressSnapshot` has no
`elapsed_ms` field, so the clock can never make a line. The clock is a
parameter of the decision (the thread passes `start.elapsed()`), which is what
makes every case testable without sleeping.

### 3. The thread (`Emitter`)

`start(counters)` returns `None` with no sink. With a sink it spawns one
thread on a `Condvar` with a 250 ms timeout, so `finish()` wakes it at once
instead of waiting out the interval. Each tick takes `counters.snapshot()` and
writes `format_progress_line` only when `Ticker` says the snapshot moved.
`write_line == false` (dead channel: `EPIPE`/`EBADF`) sets the shared `dead`
flag and returns; the rest of the run is silent and the emerge is unaffected.
`finish(self)` stops and joins the thread, then writes one final line when the
last written snapshot differs from the current one (skipped on a dead
channel). `Drop` stops the thread too, so an early return cannot leak it.

A lost-wakeup race was found by the 60 s-interval test: `finish` landing
between the spawn and the thread's first `wait_timeout` was missed and the
join waited the whole interval. The loop now checks the stop flag under the
lock before waiting; the same test then finished in 0.01 s.

### 4. Wiring (`crates/portuale/src/pretend/mod.rs`)

After `plan_resolve` and before `run_resolve_phases` the flow creates
`progress = crate::progress::counters(opts.backtrack_max)` and starts the
emitter from it, passing `progress.clone()` in `RunResolvePhasesArgs`. The
engine already sets the phases (S2): `Index` before the resolve context is
built (the installed reachability index, repo list and category allow-list),
`Resolve` for the walk, `Order` before the merge-order sort. The emitter is
finished right after `run_resolve_phases` returns (the merge order is built),
on the abort path too, then the result is unwrapped.

## Tests (`crates/portuale`, unit)

- `progress::tests::a_tick_writes_only_when_a_field_other_than_elapsed_moved`:
  several changed snapshots give several lines; the same snapshot with only
  the clock moved gives none; each counter bump and the phase change give a
  line; the final snapshot is written once.
- `progress::tests::only_a_sink_starts_one_thread_and_finish_writes_the_final_line`:
  `start_with(..., None)` returns `None` and the `#[cfg(test)]` thread counter
  stays put; a live pipe spawns exactly one thread, `finish` writes the one
  final line, and its bytes equal `format_progress_line(snapshot, elapsed)`;
  a closed reader sets the dead flag, stops the thread and `finish` does not
  panic.

## Manual check on the fixture tree

`PORTAGE_CONFIGROOT=$PWD/fixtures ROOT=<scratch> emerge -p app-misc/rqu1p`
(aborts on REQUIRED_USE, exit 1) twice without the variable and once with
`PORTUALE_EVENT_FD=3` on a file: stdout and stderr byte-identical, and the
event file held one line,
`{"ev":"progress","phase":"resolve","nodes":2,"deps":2,"restarts":0,"max_restarts":20,"elapsed_ms":15}`.
`emerge -p app-misc/Cor` (exit 0) ends at `"phase":"order"`.

## Gates

All run alone in the worktree after the concurrent 976 builds finished.

| gate | command | result |
|---|---|---|
| fmt | `cargo fmt --check` | ok, no diff |
| build | `cargo build --release` | ok, `target/release/portuale` fresh |
| clippy | `cargo clippy --release --all-targets` | exit 0, zero warnings |
| tests | `cargo test --release` | exit 0, every `test result: ok`, 0 failed |

The first full-suite attempt overlapped with the three 976 slice builds that
were replacing `target/release/portuale` in the same worktree. Several
`plan_world` and `emerge_build` tests (the ones that spawn the built binary)
failed or hung under that contention; run alone, the suite is green and none
of those tests failed. No pmtest run in this part.

## Note for S3b

The fd is closed-on-exec and the variable removed by S1; this slice adds no
child-visible state. The contract test can set `PORTUALE_EVENT_FD` and read a
pipe; nothing else is required from S3a.
