//! The process-wide event sink and the resolver progress timer.
//!
//! [`install`] takes the [`EventSink`] `run()` reads first thing, and the
//! emerge flow reads it back here. The cell is process-wide because the
//! descriptor is inherited once per process, not because it caches anything:
//! the counters are one `Arc` per run and travel to the resolver in the
//! request, exactly as question 1 requires.
//!
//! [`start`] runs one thread that ticks every [`TICK`] and writes a line only
//! when the snapshot (the clock excluded) moved. A dead channel stops it and
//! never fails the emerge. Nothing here reads a counter to make a decision.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use portage_util::{EventSink, ProgressCounters, ProgressSnapshot, format_progress_line};

/// The interval between progress ticks.
const TICK: Duration = Duration::from_millis(250);

/// The sink `run()` installed, or `None` when the variable was absent.
///
/// `OnceLock` because one process has one inherited descriptor; a second
/// [`install`] (only reachable from a caller that runs twice in one process)
/// is ignored.
static SINK: OnceLock<Option<EventSink>> = OnceLock::new();

/// The number of timer threads started by this process. A unit test proves it
/// stays at zero without the variable; a `ps` scan could not.
#[cfg(test)]
static TIMER_THREADS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Serialises the tests that touch process-wide event state: the variable
/// `EventSink::from_env` consumes, and the formatting count the events tests
/// read.
#[cfg(test)]
pub(crate) static EVENT_TEST_LOCK: Mutex<()> = Mutex::new(());

/// Installs the run's event sink; called first thing in `run()`.
pub(crate) fn install(sink: Option<EventSink>) {
    let _ = SINK.set(sink);
}

/// The run's sink, when `PORTUALE_EVENT_FD` named a usable descriptor.
fn sink() -> Option<&'static EventSink> {
    SINK.get().and_then(Option::as_ref)
}

/// Whether this run has an event sink: the gate every event site checks
/// before it formats a line.
pub(crate) fn has_sink() -> bool {
    sink().is_some()
}

/// Writes one already-formatted event line, or nothing without a sink.
pub(crate) fn emit(line: &str) {
    if let Some(sink) = sink() {
        sink.write_line(line);
    }
}

/// One counter set for this run, only when the sink exists: a run without the
/// variable allocates nothing.
pub(crate) fn counters(max_restarts: u32) -> Option<Arc<ProgressCounters>> {
    sink().map(|_| Arc::new(ProgressCounters::new(u64::from(max_restarts))))
}

/// Starts the timer when the run has a sink; `None` spawns no thread.
pub(crate) fn start(counters: Arc<ProgressCounters>) -> Option<Emitter> {
    start_with(counters, sink(), TICK)
}

/// The injectable form of [`start`]: the sink and the interval are parameters,
/// so tests need neither the process-wide cell nor a 250 ms wait.
fn start_with(
    counters: Arc<ProgressCounters>,
    sink: Option<&'static EventSink>,
    interval: Duration,
) -> Option<Emitter> {
    let state = TimerState {
        counters,
        sink: sink?,
        start: Instant::now(),
        interval,
        ticker: Arc::new(Mutex::new(Ticker::default())),
        stop: Arc::new((Mutex::new(false), Condvar::new())),
        dead: Arc::new(AtomicBool::new(false)),
    };
    let thread = {
        let state = state.clone();
        std::thread::Builder::new()
            .name("portuale-progress".to_string())
            .spawn(move || tick_loop(state))
            .ok()?
    };
    #[cfg(test)]
    TIMER_THREADS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Some(Emitter {
        state,
        thread: Some(thread),
    })
}

/// Everything the timer thread and its owner share.
#[derive(Clone)]
struct TimerState {
    counters: Arc<ProgressCounters>,
    sink: &'static EventSink,
    start: Instant,
    interval: Duration,
    ticker: Arc<Mutex<Ticker>>,
    stop: Arc<(Mutex<bool>, Condvar)>,
    dead: Arc<AtomicBool>,
}

/// The timer body: wait for the next tick or a stop, then write one line when
/// the snapshot changed.
fn tick_loop(state: TimerState) {
    let TimerState {
        counters,
        sink,
        start,
        interval,
        ticker,
        stop,
        dead,
    } = state;
    let (lock, condvar) = &*stop;
    loop {
        // Check before waiting: a `finish` that lands between the spawn and
        // this wait would otherwise miss the notification and sleep a whole
        // interval.
        let guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *guard {
            return;
        }
        let (guard, _) = condvar
            .wait_timeout(guard, interval)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *guard {
            return;
        }
        drop(guard);
        let snapshot = counters.snapshot();
        let elapsed_ms = elapsed_ms(start);
        let due = ticker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .should_write(snapshot, elapsed_ms);
        if due && !sink.write_line(&format_progress_line(&snapshot, elapsed_ms)) {
            // The reader is gone: stop for the rest of the run and never fail
            // the emerge.
            dead.store(true, std::sync::atomic::Ordering::Relaxed);
            return;
        }
    }
}

/// Milliseconds since the timer started, saturating instead of wrapping.
fn elapsed_ms(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The "should this tick be written?" decision, with the clock supplied by the
/// caller: what makes it testable without sleeping.
#[derive(Debug, Default)]
struct Ticker {
    /// The last snapshot a line was written for.
    last: Option<ProgressSnapshot>,
}

impl Ticker {
    /// `true` when `snapshot` differs from the last one written. `elapsed_ms`
    /// is not part of `ProgressSnapshot` and never affects the decision: a run
    /// that only moves the clock writes nothing.
    fn should_write(&mut self, snapshot: ProgressSnapshot, _elapsed_ms: u64) -> bool {
        if self.last == Some(snapshot) {
            return false;
        }
        self.last = Some(snapshot);
        true
    }
}

/// The running timer thread; [`Emitter::finish`] flushes the last line.
pub(crate) struct Emitter {
    state: TimerState,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Emitter {
    /// Stops the thread and writes one final line when the last written
    /// snapshot is not the current one.
    pub(crate) fn finish(mut self) {
        self.stop_thread();
        // A dead channel already ended the run's events; do not try again.
        if self.state.dead.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let snapshot = self.state.counters.snapshot();
        let elapsed_ms = elapsed_ms(self.state.start);
        let due = self
            .state
            .ticker
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .should_write(snapshot, elapsed_ms);
        if due {
            self.state
                .sink
                .write_line(&format_progress_line(&snapshot, elapsed_ms));
        }
    }

    fn stop_thread(&mut self) {
        let (lock, condvar) = &*self.state.stop;
        *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        condvar.notify_all();
        if let Some(thread) = self.thread.take() {
            // A panic in the timer must not reach the emerge.
            let _ = thread.join();
        }
    }

    #[cfg(test)]
    fn died_on_dead_channel(&self) -> bool {
        self.state.dead.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for Emitter {
    /// An early return (an aborted resolve) must not leave the thread behind.
    fn drop(&mut self) {
        self.stop_thread();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::RawFd;

    fn snap(phase: portage_util::Phase, nodes: u64, deps: u64, restarts: u64) -> ProgressSnapshot {
        ProgressSnapshot {
            phase,
            nodes,
            deps,
            restarts,
            max_restarts: 20,
        }
    }

    fn timer_threads() -> usize {
        TIMER_THREADS.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn pipe() -> (RawFd, RawFd) {
        let mut fds = [0 as RawFd; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        (fds[0], fds[1])
    }

    fn close(fd: RawFd) {
        assert_eq!(unsafe { libc::close(fd) }, 0);
    }

    /// A leaked sink writing to `write_fd`, so the emitter can hold it for
    /// `'static` the way the process-wide cell does.
    fn sink_on(write_fd: RawFd) -> &'static EventSink {
        // SAFETY: the portuale test binary has no other reader of this
        // variable; `from_env` removes it again immediately.
        unsafe { std::env::set_var("PORTUALE_EVENT_FD", write_fd.to_string()) };
        let sink = EventSink::from_env().expect("an open pipe end is a usable sink");
        Box::leak(Box::new(sink))
    }

    fn read_line(read_fd: RawFd) -> String {
        let mut buf = vec![0u8; 64 * 1024];
        let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
        assert!(n > 0, "the timer must have written at least one line");
        String::from_utf8(buf[..n as usize].to_vec()).expect("lines are UTF-8")
    }

    #[test]
    fn a_tick_writes_only_when_a_field_other_than_elapsed_moved() {
        let mut ticker = Ticker::default();
        let base = snap(portage_util::Phase::Resolve, 1, 2, 0);
        // Several snapshots give several lines, each on its own tick.
        assert!(ticker.should_write(base, 250));
        // The same snapshot with only the clock moved writes nothing.
        assert!(
            !ticker.should_write(base, 500),
            "elapsed alone must not write"
        );
        assert!(!ticker.should_write(base, 750));
        // Each counter bump is a change.
        assert!(ticker.should_write(snap(base.phase, 2, 2, 0), 1000));
        assert!(ticker.should_write(snap(base.phase, 2, 3, 0), 1250));
        assert!(ticker.should_write(snap(base.phase, 2, 3, 1), 1500));
        // So is the phase change.
        let ordered = snap(portage_util::Phase::Order, 2, 3, 1);
        assert!(ticker.should_write(ordered, 1750));
        // The final line is written once, not on every later call.
        assert!(!ticker.should_write(ordered, 1750));
    }

    /// One test, so the thread counter has a single observer.
    #[test]
    fn only_a_sink_starts_one_thread_and_finish_writes_the_final_line() {
        let _guard = EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // No sink: no thread, and nothing to finish.
        let before = timer_threads();
        let counters = Arc::new(ProgressCounters::new(20));
        assert!(
            start_with(Arc::clone(&counters), None, TICK).is_none(),
            "no sink must not start a timer"
        );
        assert_eq!(timer_threads(), before, "no sink spawns no thread");

        // A live pipe: exactly one thread, and a fast run yields the final
        // line alone. The long interval keeps the periodic tick out of it.
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        let counters = Arc::new(ProgressCounters::new(20));
        let emitter = start_with(Arc::clone(&counters), Some(sink), Duration::from_secs(60))
            .expect("a sink starts the timer");
        assert_eq!(timer_threads(), before + 1, "exactly one timer thread");
        emitter.finish();
        let text = read_line(read_fd);
        close(read_fd);
        close(write_fd);

        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        assert_eq!(lines.len(), 1, "only the final line: {text:?}");
        let body = lines[0]
            .strip_suffix('\n')
            .expect("every line ends in one newline");
        // The elapsed value is the only field the test cannot predict; every
        // other byte must equal the pinned formatter's output.
        let elapsed: u64 = body
            .split_once("\"elapsed_ms\":")
            .expect("the line carries elapsed_ms")
            .1
            .strip_suffix('}')
            .expect("the line ends in a closing brace")
            .parse()
            .expect("elapsed_ms is a decimal number");
        assert_eq!(
            body,
            portage_util::format_progress_line(&counters.snapshot(), elapsed)
        );

        // A closed reader stops the timer for the rest of the run, and
        // `finish` must not panic on it.
        let (read_fd, write_fd) = pipe();
        close(read_fd);
        let sink = sink_on(write_fd);
        let counters = Arc::new(ProgressCounters::new(20));
        let emitter = start_with(Arc::clone(&counters), Some(sink), Duration::from_millis(1))
            .expect("a sink starts the timer");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !emitter.died_on_dead_channel() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            emitter.died_on_dead_channel(),
            "a closed reader must stop the timer"
        );
        emitter.finish();
        close(write_fd);
    }
}
