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
- Layout matters for S0's cost gate: without `PORTUALE_EVENT_FD` and without
  `FEATURES=observability` the emerge flow takes the `None` branch
  (`counters()` returns `None`), allocates no `Arc`, starts no thread and
  writes nothing, so stdout/stderr stay byte-identical. With `observability`
  alone the counters and the timer exist and feed the resolve monitor; no
  event line is formatted because there is no sink.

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
- One `Arc<ProgressCounters>` per run, built when the sink exists or the
  resolved `FEATURES` carries `observability` (#978): the observability
  snapshot needs the resolver's numbers without an event fd, and a run with
  neither opt-in must still pay no allocation. The `max_restarts` seed comes
  from the parsed CLI (`opts.backtrack_max`) so a line written before the
  resolver knows its budget still reports the user's value; the resolver's
  `set_max_restarts` corrects it as soon as it builds its context (S2), which
  is why this is a seed and not a second source of truth.
- Returns `Option`: `None` means neither the event fd nor `observability`
  asked, so no counter, no timer and no monitor exist (S0's cost gate).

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
  snapshot. It publishes that snapshot to the resolve monitor once, changed
  or not: the monitor's `resolve` object must be there at the counters' final
  values. With a sink it then writes one final line only if `Ticker` says it
  is new, so a fast fixture run still yields one line while a run whose last
  tick already wrote the final state yields none (no duplicate).
- An observability-only run has no sink: `finish` updates the monitor and
  formats nothing, so stdout/stderr stay byte-identical.
- On a dead channel (`dead` set by the thread) `finish` does not write
  again, but it still ships the last monitor snapshot: `write_line == false`
  means the event reader is gone, not that the observability file is.
- `Drop` stops the thread too, without a final line, so an early return from
  `run_resolve_phases` (an abort) cannot leave a thread writing into a
  half-torn-down process. `finish` is the only path that flushes.
- Joining a panicked thread is ignored: a bug in the timer must not become a
  resolver failure.

## fn start / fn start_with / struct TimerState
- `start` is the product entry: it takes the process-wide `sink()`, the
  `observability` flag and, when that flag is on, the process's
  `ResolveMonitor::active()` handle. `start_with` is the same function with
  the opt-ins, the sink, the monitor and the interval as parameters, so tests
  use a leaked pipe sink and a 1 ms or 60 s interval without touching the
  `OnceLock` (whose first `set` is permanent and would make the "no sink" case
  untestable in the same binary).
- `start_with` returns `None` only when both opt-ins are absent. An
  observability-only run with no usable run dir still spawns the thread (the
  contract test pins that), it just has no monitor to update.
- `TimerState` bundles what the thread and its owner share so the thread body
  does not need many arguments (clippy's limit): counters, optional sink,
  optional monitor, start instant, interval, `Ticker`, the stop pair and the
  dead flag.
- The thread is named `portuale-progress` so a stray stack or a debugger
  names it; no other part of the product depends on the name.

## resolve monitor wiring (#978)
- The emerge flow computes `observability` from the resolved `FEATURES`
  (process environment fallback, the same rule as `Monitor::start_for_config`),
  starts a `ResolveMonitor` before the counters and closes it after
  `run_resolve_phases` returns. The final `Emitter::finish` runs first so the
  last snapshot reaches the monitor before the files go away.
- The monitor travels to the timer through a `Weak` process-wide handle inside
  `portageq::ResolveMonitor` (`active`), not through `start`'s arguments: the
  interface keeps `start(counters, observability)`, and a weak handle means an
  early drop still runs `Monitor::drop` and removes the files. Only the
  production `ResolveMonitor::start` registers; the test constructor used by
  this module's test does not touch the cell.

## fn tick_loop
- A `Condvar` with `wait_timeout(interval)` rather than `sleep`: `finish`
  must wake the thread at once. The stop flag is checked under the mutex
  *before* waiting as well as after, because `finish` can land between the
  spawn and the first wait; without that check the notification was missed
  and the join slept a whole interval. The 60 s-interval unit test caught
  this; it now finishes in 0.01 s.
- Spurious wakeups are harmless: the loop takes a snapshot and lets `Ticker`
  drop an unchanged one, so a tick never rewrites the observability file for
  the clock alone.
- On a changed snapshot the loop updates the resolve monitor first and then
  writes the event line when a sink exists; the monitor is never touched from
  the resolver, only from this timer thread.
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
  so the thread counter has a single observer. Proves `start_with` without
  either opt-in spawns nothing, a live pipe spawns exactly one thread and the
  final line's bytes equal `format_progress_line(snapshot, elapsed)` plus one
  `\n`, and a closed reader stops the thread while `finish` does not panic.
  The sink is leaked from `EventSink::from_env` because S1 keeps the fd field
  private; the portuale test binary has no other reader of
  `PORTUALE_EVENT_FD`.
- `observability_alone_creates_counters`: no sink, `observability = true`;
  `counters` is `Some`, `start` spawns exactly one thread and `finish` joins
  it.
- `no_sink_no_observability_creates_nothing`: both absent; no counters and
  `TIMER_THREADS` stays put.
- `a_changed_tick_updates_the_monitor`: a test `ResolveMonitor` on a scratch
  dir, a 5 ms interval and no sink. The first snapshot has no `resolve` key;
  a `bump_nodes` tick makes the file carry the resolve object with `nodes` 1;
  the identical bytes after several more intervals prove an unchanged tick
  rewrites nothing (a rewrite would move the timestamp).
