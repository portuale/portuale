# crates/portage-util/src/event.rs
Opt-in resolver progress events on an inherited descriptor, plus the counters
that feed them.

## module
- Backlog #977 / plan `LLM/02.977-resolver-progress-event.opus.md`. The
  descriptor is opt-in so a run without `PORTUALE_EVENT_FD` keeps stdout and
  stderr byte-identical and starts no timer; only `portuale emerge` reads the
  variable, in `run()` before any thread.
- The counters live here rather than in `portage-repo` so both the resolver
  (which updates them) and the binary (which owns the timer) can use one type
  without a new global cache. The resolver request carries an
  `Option<Arc<ProgressCounters>>`.
- S0 (`LLM/evidence/02.977/s0.md`) measured 206,720 increments per
  `emerge -puDN @world`: +0.21% instructions at worst, well inside the 1%
  gate, all on the single-threaded walk loop. Phase 2.977 S0 kept the
  counters unaligned; no cache-line contention showed up.
- `restarts` is a mirror of the resolver's own variable, not an increment
  count. S2 measured the S0 anomaly (10 increments for a `backtrack: 5/20`
  line): it is the run resolving twice, not two arms per restart. `-puDN
  @world` is deep, so `run_resolve_phases` starts its speculative seeded
  duplicate of phase 1; each walk's variable stops at 5 and the scratch
  counter summed both (two `restart 1..5` sequences under
  `PORTUALE_TRACE_RESTARTS`). S2 therefore stores the variable
  (`set_restarts`) and the budget (`set_max_restarts`), once per search plus
  once from the returned `GraphResult`, and gives the speculative walk no
  counters so it cannot reset the shared value mid-run.

## struct ProgressCounters
- `nodes` counts graph-entry pushes (`resolve/pass/graph_entry.rs`,
  `resolve/pass/unresolved_dep.rs`), `deps` counts walk-queue pops
  (`resolve/pass/pop_queue_item.rs`). Both are cumulative over the whole run:
  a backtracking pass adds to them, never resets them.
- `restarts`/`max_restarts` belong to the *search* that just ran: the
  resolver resets them at every search start and re-stores them from the
  returned `GraphResult`, because the printed `backtrack: N/M` is one walk's
  value, and a run can walk more than once. `restarts` is therefore not
  monotonic across the walks of one run.
- Every update is `Relaxed` and no resolver decision ever reads a counter.

## struct EventSink
- Never closes the descriptor on drop: the parent owns the write end and may
  still be reading it after this process exits.
- Not `Clone`: one owner per process is enough and prevents two writers
  interleaving partial lines.

## fn EventSink::from_env
- Removes `PORTUALE_EVENT_FD` unconditionally, including invalid values, so
  no phase, hook or helper can see it. `remove_var` is `unsafe` in edition
  2024 because it races with other threads; the documented call site is the
  first statement of `portuale::run`, before any thread exists.
- Rejects 0, 1 and 2 before any `fcntl`: a caller mistake must not put
  progress JSON on stdout/stderr or flip their blocking mode.
- `F_GETFD` doubles as the "is this descriptor open" check (`EBADF`).
- `FD_CLOEXEC` is set here because S0's scratch timer showed `wget`/`gzip`
  children inheriting the descriptor; children must never see it.
- `O_NONBLOCK` is also set here. The plan gives it to the timer; it is a flag
  of the open file description, so doing it once at startup is equivalent and
  makes the first write drop instead of block.
- A failure to set either flag yields `None` rather than a half-configured
  sink.

## fn EventSink::write_line
- One `write` for the line plus newline, so a consumer never sees a partial
  line from two writes.
- `EAGAIN`/`EWOULDBLOCK` (full non-blocking pipe) drops the tick and returns
  `true`; a short write returns `false` so the timer stops instead of
  appending a second line to a truncated one. The supported channel is a pipe,
  where a line below `PIPE_BUF` is written whole or not at all.
- `EPIPE`/`EBADF` (and any other error) returns `false`, which is the timer's
  signal to stop for the rest of the run. `EINTR` is retried; it is not a
  dropped line.
- Rust ignores `SIGPIPE` at startup, so a reader that closed the pipe gives
  `EPIPE` instead of killing the process.

## enum Phase
- `index`/`resolve`/`order`, stored as `AtomicU8`. Unknown values read back
  as `Resolve`, the default and the phase every fixture run reports.

## fn format_progress_line
- Hand-written JSON in the exact field order of ponte's §5.1 draft:
  `ev`, `phase`, `nodes`, `deps`, `restarts`, `max_restarts`, `elapsed_ms`.
  No trailing space and no newline; `write_line` adds the newline.
- The literal is pinned by `format_matches_the_contract_literal`, and the
  pmtest end-to-end contract test parses the same shape.

## tests: from_env_reads_validates_and_always_removes_the_variable
- One test for every environment case on purpose: the environment is
  process-global and Cargo runs a binary's tests in parallel. Every path
  calls `from_env`, which removes the variable, so a failed assertion cannot
  leak it into a sibling test.
- Covers a valid pipe end (accepted, `FD_CLOEXEC` and `O_NONBLOCK` set,
  descriptor left open on drop), `abc`, `-1`, `0`, `1`, `2`, a closed
  descriptor, and unset.

## tests: write_line_*
- Directly construct the sink for the wire tests so they touch no
  environment variable: exact bytes, a completely full non-blocking pipe
  (`EAGAIN` drop), and a pipe whose read end is closed (`EPIPE`).
