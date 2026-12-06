# crates/portage-util/src/event.rs
Opt-in structured events on an inherited descriptor: the one line formatter,
the counters that feed the progress line, and the writer that never fails a
run.

## module
- Backlog #977 / plan `LLM/02.977-resolver-progress-event.opus.md` for the
  progress line and the descriptor; #983 / plan
  `LLM/02.982-983-structured-events.opus.md` for the shared formatter and the
  long-line writer.
- The descriptor is opt-in so a run without `PORTUALE_EVENT_FD` keeps stdout
  and stderr byte-identical and starts no timer; only `portuale emerge` reads
  the variable, in `run()` before any thread.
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
- Not `Clone`: one owner per process is enough and every write goes through
  the same `lock: Mutex<()>`, which also keeps a long line's pieces contiguous
  while the timer and an emerge thread both write.
- `dead: AtomicBool` is set by the first terminal write error and read before
  taking the lock, so a run that lost its reader pays no lock per later event.
  `is_some` of the process-wide cell is a separate question (whether the run
  opted in at all): a dead sink keeps `has_sink()` true, and `write_line`
  simply returns `false`.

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
- Takes the sink lock for the whole line and checks `dead` both before and
  after, so a sink killed while a thread waited is not asked to write.
- A line that fits `PIPE_BUF` keeps the original single non-blocking write:
  `EAGAIN`/`EWOULDBLOCK` (full pipe) drops that line and returns `true`; a
  short write returns `false` and kills the sink, because appending a second
  line to a truncated one helps nobody.
- A longer line is written in pieces by `write_long`; see that note.
- `EPIPE`/`EBADF` (and any other error) kills the sink and returns `false`,
  which is the timer's signal to stop for the rest of the run. `EINTR` is
  retried; it is not a dropped line.
- Rust ignores `SIGPIPE` at startup, so a reader that closed the pipe gives
  `EPIPE` instead of killing the process.

## fn EventSink::write_long / wait_writable / kill
- Pieces: write as much as the non-blocking descriptor takes, then wait for
  `POLLOUT` with `poll`, then write again, until every byte is out.
- One deadline of `LONG_LINE_DEADLINE` (1 s) starts before the first write of
  the line and is shared by every piece. A per-piece timeout would let a
  reader that takes 4 KiB every 0.5 s stretch a 64 KiB line to 8 s while the
  other writer waits on the mutex; the whole line therefore gets 1 s.
- The timeout passed to `poll` is recomputed from the deadline on every loop,
  and `EINTR` restarts the loop instead of granting a fresh timeout.
- Timeout, a zero-length write or any error calls `kill`, which sets `dead`;
  every later `write_line` returns `false` immediately and writes nothing.
  A `POLLERR`/`POLLHUP` revents still counts as "ready" so the following
  `write` reports the real error and kills the sink in the same place.
- `write_line` returns `true` when the last piece went out, even if the
  deadline is reached just after; the deadline bounds waiting, not writing.

## enum Phase
- `index`/`resolve`/`order`, stored as `AtomicU8`. Unknown values read back
  as `Resolve`, the default and the phase every fixture run reports.

## enum EventValue / fn format_event / push_json_string
- One formatter for every structured event: `{"ev":"<verb>",<fields>}`, keys
  in the order the caller passes them, no newline (the writer adds it).
- `EventValue` covers the shapes ponte §5 uses: string, bare unsigned
  integer, boolean, `null` (an unknown fetch total), a string list (prompt
  choices) and `Raw` text already formatted as JSON (the `plan` entry objects,
  so the `--json` printer stays the one place that builds them).
- The escaping is hand-written because the crate has no runtime JSON
  dependency; `serde_json` is a dev-dependency only, to parse lines back in
  the tests. Quotes and backslashes are escaped because they end the string;
  `\n`, `\r`, `\t`, `\b`, `\f` and every other character below 0x20 get their
  JSON escape because a raw control character would break the one-line
  contract (a raw newline would split one event into two). Non-ASCII text is
  passed through as UTF-8, which JSON allows.
- Key names and the event verb go through the same escaping. They are
  ASCII in practice; doing it uniformly removes a class of bug at no cost.

## fn format_progress_line
- Reimplemented on top of `format_event` with the field order of ponte's §5.1
  draft: `ev`, `phase`, `nodes`, `deps`, `restarts`, `max_restarts`,
  `elapsed_ms`. No trailing space and no newline; `write_line` adds it.
- The literal is pinned by `format_matches_the_contract_literal`, and the
  pmtest end-to-end contract test parses the same shape; the shared formatter
  must produce those exact bytes.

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

## tests: format_event_orders_and_types_fields / strings_are_escaped_to_one_line
- One literal per verb of ponte §5 (`progress`, `plan`, `pkg_start`, `phase`,
  `fetch` twice, `pkg_done`, `prompt`, `elog`, `news`, `file_changed`),
  pinning key order, integer/boolean spelling, the string list and the
  `null` total.
- The escaping test feeds quotes, a backslash, a newline and non-ASCII text,
  proves no raw line break survived, and parses the line back with
  `serde_json` to prove it still means the original string.

## tests: concurrent_lines_never_interleave
- Two threads write 1,000 lines each through one sink; one line is 64 KiB, so
  it takes the piecewise path while the other thread keeps writing. A third
  thread drains the pipe, parses every complete line and checks it is one of
  the strings that was written. A torn long line would leave a partial line
  at EOF (asserted empty) or a line absent from the set.
- Short lines may still be dropped whole on `EAGAIN` by design, so the test
  checks every line that arrived, not that all 2,000 did.

## tests: a_stalled_reader_kills_the_sink_not_the_run / a_slow_reader_cannot_stretch_the_deadline
- A reader that never reads: a 128 KiB line cannot pass `PIPE_BUF` in one
  write, the 1 s deadline expires, `write_line` returns `false`, and the next
  call returns `false` without measurable work.
- A reader that takes 4 KiB every 0.5 s: a 64 KiB line still returns within
  1.5 s, which fails if the algorithm ever waits per piece instead of per
  line. The test is deliberately loose about success vs. failure; the
  deadline is the property under test.
