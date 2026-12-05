# crates/portuale/src/progress.rs
The process-wide event sink cell and the resolver progress timer thread.

## module
- Backlog #977 / plan `LLM/02.977-resolver-progress-event.opus.md`. S1
  (`portage-util/event.rs`) owns the sink, the counters and the line format;
  this module is the binary side that owns the thread and the wiring, because
  the descriptor is read by the binary and the timer must not live in the
  resolver library.
- The `OnceLock` cell is process-wide because one descriptor is inherited
  once per process, not because it caches counters. `run()` is the only
  writer, first statement, before any thread; the emerge flow is the only
  reader. Q1 forbids a second counter cache and none was added: the counters
  still travel to the resolver inside `ResolveRequest`.
- Layout matters for S0's cost gate: without `PORTUALE_EVENT_FD` the emerge
  flow takes the `None` branch (`counters()` returns `None`), allocates no
  `Arc`, starts no thread and writes nothing, so stdout/stderr stay
  byte-identical.

## fn install / fn sink
- `install` takes the `EventSink` that `run()` already read (S1's `from_env`
  removes the variable and sets `FD_CLOEXEC`); keeping the sink in a local
  would lose it when `run()` dispatches into the applet. `OnceLock::set` is
  ignored on a second call: a process has one inherited descriptor, and a
  second `portuale::run()` in the same process keeps the first sink on
  purpose.
- `sink()` only exposes it: no counter is read here, and nothing in this
  module fetches state to make a resolver decision.

## fn has_sink / fn emit
- `has_sink` is the gate every event site checks before it formats a line:
  without `PORTUALE_EVENT_FD` an event costs no allocation and produces no
  string, which is what keeps stdout/stderr byte-identical and a run without
  the variable free of event work.
- `emit` writes one already-formatted line through the same sink the timer
  uses, so both paths share `write_line`'s lock, dead flag and long-line
  deadline. It reports nothing: a dead or absent channel is not an emerge
  error, and the caller has no recovery to attempt.
- Both are unwired until the first per-event call site lands; the
  `allow(dead_code)` goes away with it.

## fn counters
- One `Arc<ProgressCounters>` per run, built only when the sink exists. The
  `max_restarts` seed comes from the parsed CLI (`opts.backtrack_max`) so a
  line written before the resolver knows its budget still reports the user's
  value; the resolver's `set_max_restarts` corrects it as soon as it builds
  its context (S2), which is why this is a seed and not a second source of
  truth.
- Returns `Option`: the absence of a sink is the whole opt-in gate. A run
  without the variable must not pay an allocation, which is also what keeps
  S0's "no timer, no extra work" promise.

## struct Ticker
- Holds only the last snapshot it wrote and answers "should this tick be
  written?". Comparing `ProgressSnapshot` (which has no `elapsed_ms` field)
  is what implements "only when something other than `elapsed_ms` changed":
  the clock cannot make a line, and a phase change or any counter bump can.
- The clock is a parameter of `should_write` rather than read inside, so
  every case is provable without sleeping; `start_with` passes the real
  elapsed time and the unit test passes arbitrary values.
- Updating `last` on every `true` is deliberate: an `EAGAIN`-dropped write
  also counts as written, because the next tick is close enough and a retry
  would only delay it.

## struct Emitter / fn finish / fn Drop
- `finish(self)` stops and joins the thread first, then takes a fresh
  snapshot and writes one final line only if `Ticker` says it is new. A fast
  fixture run therefore still yields one line, while a run whose last tick
  already wrote the final state yields none (no duplicate).
- On a dead channel (`dead` set by the thread) `finish` does not try again:
  `write_line == false` means the reader is gone for the rest of the run, and
  the timer must never fail the emerge.
- `Drop` stops the thread too, without a final line, so an early return from
  `run_resolve_phases` (an abort) cannot leave a thread writing into a
  half-torn-down process. `finish` is the only path that flushes.
- Joining a panicked thread is ignored: a bug in the timer must not become a
  resolver failure.

## fn start / fn start_with / struct TimerState
- `start` is the product entry: it takes the process-wide `sink()` and passes
  the 250 ms tick. `start_with` is the same function with the sink and the
  interval as parameters, so tests use a leaked pipe sink and a 1 ms or 60 s
  interval without touching the `OnceLock` (whose first `set` is permanent
  and would make the "no sink" case untestable in the same binary).
- `TimerState` bundles what the thread and its owner share so the thread body
  does not need seven arguments (clippy's limit): counters, sink, start
  instant, interval, `Ticker`, the stop pair and the dead flag.
- The thread is named `portuale-progress` so a stray stack or a debugger
  names it; no other part of the product depends on the name.

## fn tick_loop
- A `Condvar` with `wait_timeout(interval)` rather than `sleep`: `finish`
  must wake the thread at once. The stop flag is checked under the mutex
  *before* waiting as well as after, because `finish` can land between the
  spawn and the first wait; without that check the notification was missed
  and the join slept a whole interval. The 60 s-interval unit test caught
  this; it now finishes in 0.01 s.
- Spurious wakeups are harmless: the loop takes a snapshot and lets `Ticker`
  drop an unchanged one.
- `elapsed_ms` saturates at `u64::MAX` instead of wrapping (a run would have
  to last ~584 million years, but the type conversion should not lie).

## static TIMER_THREADS
- `#[cfg(test)]`-only counter of spawned timer threads. The plan asks for
  "no extra thread without the variable, asserted via a test hook, not
  `ps`"; a `ps` scan cannot be a unit test. The one test that starts emitters
  owns the assertion, so parallel tests in the same binary cannot move it.
- Only a *successful* `spawn` increments it: a failed spawn returns `None`
  and starts nothing, which is the behavior the test should see.

## phases (Q4 escape)
- The three phases are set by S2 inside the resolver, not here: `Index`
  before the resolve context is built (installed reachability index, repo
  list, category allow-list), `Resolve` for the walk, `Order` before the
  merge-order sort, plus the authoritative final store in
  `run_resolve_phases`. S3a only starts the emitter before that call and
  finishes it after.
- The binhost `Packages` refresh happens earlier, in `plan_resolve`, before
  the counters exist. A `--getbinpkg` run whose index refresh spans a tick
  therefore reports `resolve` first, not `index`: this is exactly the Q4
  escape ("if `index` loading happens before the timer can start, the first
  line simply says `resolve`"). The resolver's own context load still shows
  `index` when it lasts long enough.

## tests
- `a_tick_writes_only_when_a_field_other_than_elapsed_moved`: the pure
  decision cases — several changed snapshots give several lines, only the
  clock moving gives none, each counter bump and the phase change gives one,
  and the final state is written once.
- `only_a_sink_starts_one_thread_and_finish_writes_the_final_line`: one test
  so the thread counter has a single observer. Proves `start_with(None)`
  spawns nothing, a live pipe spawns exactly one thread and the final line's
  bytes equal `format_progress_line(snapshot, elapsed)` plus one `\n`, and a
  closed reader stops the thread while `finish` does not panic. The sink is
  leaked from `EventSink::from_env` because S1 keeps the fd field private;
  the portuale test binary has no other reader of `PORTUALE_EVENT_FD`.
