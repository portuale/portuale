//! Opt-in progress events on an inherited file descriptor.
//!
//! With `PORTUALE_EVENT_FD` set, [`EventSink::from_env`] takes the descriptor
//! for the rest of the run: the variable is removed from this process,
//! `FD_CLOEXEC` keeps it out of every child, and [`EventSink::write_line`]
//! writes one JSON line per tick without ever blocking or failing the emerge.
//! [`ProgressCounters`] is the relaxed-atomic state the resolver updates and
//! [`format_progress_line`] renders it; nothing here reads a counter to make a
//! decision.

use std::os::fd::RawFd;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

/// The environment variable naming the descriptor.
const EVENT_FD_VAR: &str = "PORTUALE_EVENT_FD";

/// One opt-in event channel, owned for the life of the process.
///
/// Dropping it does not close the descriptor: it belongs to whoever passed it
/// in, and the parent may still be reading it.
#[derive(Debug)]
pub struct EventSink {
    fd: RawFd,
}

impl EventSink {
    /// Takes `PORTUALE_EVENT_FD` if it names a usable descriptor.
    ///
    /// The variable is removed in every case, valid or not, so no phase, hook
    /// or helper can see it. Must be called before any thread exists:
    /// `remove_var` is unsafe in edition 2024 for exactly that reason.
    ///
    /// Descriptor 0, 1 and 2 (and anything not open) are rejected. A valid
    /// descriptor gets `FD_CLOEXEC` so no child inherits it, and
    /// `O_NONBLOCK` so the first write already drops instead of blocking:
    /// `O_NONBLOCK` is a flag of the open file description, so setting it here
    /// is the same description the later tick writes through.
    pub fn from_env() -> Option<EventSink> {
        let raw = std::env::var_os(EVENT_FD_VAR);
        // SAFETY: the caller runs this first, before any thread is spawned.
        unsafe { std::env::remove_var(EVENT_FD_VAR) };
        let fd: RawFd = raw?.to_str()?.parse().ok()?;
        if fd <= 2 {
            return None;
        }
        // F_GETFD fails with EBADF for a closed descriptor; its flags also
        // carry the close-on-exec bit this sets.
        let fd_flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        if fd_flags < 0 {
            return None;
        }
        if unsafe { libc::fcntl(fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC) } != 0 {
            return None;
        }
        let status_flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if status_flags < 0
            || unsafe { libc::fcntl(fd, libc::F_SETFL, status_flags | libc::O_NONBLOCK) } != 0
        {
            return None;
        }
        Some(EventSink { fd })
    }

    /// Writes `line` and a newline with one `write`, without blocking.
    ///
    /// Returns `false` when the channel is gone (`EPIPE`/`EBADF`, and any
    /// other error) or when the write was short: a partial line would make the
    /// next one unparseable, so the timer stops instead. A full non-blocking
    /// pipe (`EAGAIN`) drops the line and keeps the channel alive. The
    /// supported channel is a pipe, where a line below `PIPE_BUF` is written
    /// whole or not at all; on any other descriptor the short-write branch is
    /// the safe reading.
    pub fn write_line(&self, line: &str) -> bool {
        let mut buf = Vec::with_capacity(line.len() + 1);
        buf.extend_from_slice(line.as_bytes());
        buf.push(b'\n');
        loop {
            let written = unsafe { libc::write(self.fd, buf.as_ptr().cast(), buf.len()) };
            if written < 0 {
                return match std::io::Error::last_os_error().raw_os_error() {
                    Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK => true,
                    Some(libc::EINTR) => continue,
                    _ => false,
                };
            }
            // A short write leaves a partial line behind: stop rather than
            // append a second line to it.
            return written as usize == buf.len();
        }
    }
}

/// The phase [`ProgressSnapshot`] reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Index = 0,
    #[default]
    Resolve = 1,
    Order = 2,
}

impl Phase {
    fn from_u8(value: u8) -> Phase {
        match value {
            0 => Phase::Index,
            2 => Phase::Order,
            _ => Phase::Resolve,
        }
    }

    /// The lowercase spelling of the JSON line.
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Index => "index",
            Phase::Resolve => "resolve",
            Phase::Order => "order",
        }
    }
}

/// The counters the resolver updates while it runs.
///
/// Every update is `Relaxed`: the counters are read only by the event writer,
/// never by the resolver, so they can neither steer a decision nor order work.
#[derive(Debug)]
pub struct ProgressCounters {
    nodes: AtomicU64,
    deps: AtomicU64,
    restarts: AtomicU64,
    max_restarts: AtomicU64,
    phase: AtomicU8,
}

impl ProgressCounters {
    /// A fresh counter set at phase `resolve` with `max_restarts` fixed.
    pub fn new(max_restarts: u64) -> ProgressCounters {
        ProgressCounters {
            nodes: AtomicU64::new(0),
            deps: AtomicU64::new(0),
            restarts: AtomicU64::new(0),
            max_restarts: AtomicU64::new(max_restarts),
            phase: AtomicU8::new(Phase::Resolve as u8),
        }
    }

    /// One more graph entry.
    pub fn bump_nodes(&self) {
        self.nodes.fetch_add(1, Ordering::Relaxed);
    }

    /// One more walk-queue atom resolved.
    pub fn bump_deps(&self) {
        self.deps.fetch_add(1, Ordering::Relaxed);
    }

    /// Mirrors the resolver's own `restarts` variable, which already counts
    /// passes rather than increments; adding one per site would double-count.
    pub fn set_restarts(&self, restarts: u64) {
        self.restarts.store(restarts, Ordering::Relaxed);
    }

    /// Records the backtrack budget of the search now running, which the
    /// resolver knows only once it builds its context.
    pub fn set_max_restarts(&self, max_restarts: u64) {
        self.max_restarts.store(max_restarts, Ordering::Relaxed);
    }

    pub fn set_phase(&self, phase: Phase) {
        self.phase.store(phase as u8, Ordering::Relaxed);
    }

    /// The counters as one consistent-enough set of values.
    pub fn snapshot(&self) -> ProgressSnapshot {
        ProgressSnapshot {
            phase: Phase::from_u8(self.phase.load(Ordering::Relaxed)),
            nodes: self.nodes.load(Ordering::Relaxed),
            deps: self.deps.load(Ordering::Relaxed),
            restarts: self.restarts.load(Ordering::Relaxed),
            max_restarts: self.max_restarts.load(Ordering::Relaxed),
        }
    }
}

/// The values of one progress line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgressSnapshot {
    pub phase: Phase,
    pub nodes: u64,
    pub deps: u64,
    pub restarts: u64,
    pub max_restarts: u64,
}

/// The one-line JSON body, without the newline [`EventSink::write_line`] adds.
pub fn format_progress_line(snapshot: &ProgressSnapshot, elapsed_ms: u64) -> String {
    format!(
        "{{\"ev\":\"progress\",\"phase\":\"{}\",\"nodes\":{},\"deps\":{},\"restarts\":{},\"max_restarts\":{},\"elapsed_ms\":{}}}",
        snapshot.phase.as_str(),
        snapshot.nodes,
        snapshot.deps,
        snapshot.restarts,
        snapshot.max_restarts,
        elapsed_ms
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pipe pair, or a panic; the caller closes both ends.
    fn pipe() -> (RawFd, RawFd) {
        let mut fds = [0 as RawFd; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        (fds[0], fds[1])
    }

    fn close(fd: RawFd) {
        assert_eq!(unsafe { libc::close(fd) }, 0);
    }

    fn set_event_fd(value: &str) {
        // SAFETY: every test that touches the variable goes through this one
        // test function, and `from_env` removes it again.
        unsafe { std::env::set_var(EVENT_FD_VAR, value) };
    }

    fn event_fd_env() -> Option<std::ffi::OsString> {
        std::env::var_os(EVENT_FD_VAR)
    }

    #[test]
    fn format_matches_the_contract_literal() {
        let snapshot = ProgressSnapshot {
            phase: Phase::Resolve,
            nodes: 1240,
            deps: 3870,
            restarts: 2,
            max_restarts: 20,
        };
        assert_eq!(
            format_progress_line(&snapshot, 8200),
            "{\"ev\":\"progress\",\"phase\":\"resolve\",\"nodes\":1240,\"deps\":3870,\"restarts\":2,\"max_restarts\":20,\"elapsed_ms\":8200}"
        );
        let phases = [Phase::Index, Phase::Resolve, Phase::Order];
        assert_eq!(phases.map(Phase::as_str), ["index", "resolve", "order"]);
        assert_eq!(Phase::default(), Phase::Resolve);
    }

    #[test]
    fn counters_start_at_defaults_and_mirror_restarts() {
        let counters = ProgressCounters::new(20);
        assert_eq!(
            counters.snapshot(),
            ProgressSnapshot {
                phase: Phase::Resolve,
                nodes: 0,
                deps: 0,
                restarts: 0,
                max_restarts: 20,
            }
        );
        counters.bump_nodes();
        counters.bump_nodes();
        counters.bump_deps();
        counters.set_restarts(3);
        // Mirrors the variable: a second call replaces, it does not add.
        counters.set_restarts(3);
        counters.set_max_restarts(5);
        counters.set_phase(Phase::Order);
        let snapshot = counters.snapshot();
        assert_eq!(snapshot.nodes, 2);
        assert_eq!(snapshot.deps, 1);
        assert_eq!(snapshot.restarts, 3);
        assert_eq!(snapshot.max_restarts, 5);
        assert_eq!(snapshot.phase, Phase::Order);
    }

    /// One test for every `from_env` case, because the environment is
    /// process-global and Cargo runs a binary's tests in parallel.
    #[test]
    fn from_env_reads_validates_and_always_removes_the_variable() {
        assert_eq!(
            event_fd_env(),
            None,
            "the harness must not preset the variable"
        );

        // A valid descriptor: accepted, marked close-on-exec and non-blocking.
        let (read_fd, write_fd) = pipe();
        assert!(write_fd > 2);
        set_event_fd(&write_fd.to_string());
        {
            let sink = EventSink::from_env().expect("an open pipe end is a valid sink");
            assert_eq!(event_fd_env(), None, "the variable is always removed");
            let fd_flags = unsafe { libc::fcntl(write_fd, libc::F_GETFD) };
            assert!(fd_flags >= 0);
            assert_ne!(fd_flags & libc::FD_CLOEXEC, 0, "FD_CLOEXEC must be set");
            let status_flags = unsafe { libc::fcntl(write_fd, libc::F_GETFL) };
            assert!(status_flags >= 0);
            assert_ne!(status_flags & libc::O_NONBLOCK, 0, "O_NONBLOCK must be set");
            assert!(sink.write_line("hello"));
            let mut buf = [0u8; 16];
            let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
            assert_eq!(&buf[..n as usize], b"hello\n");
        }
        // The sink went out of scope and never closed its descriptor.
        assert!(unsafe { libc::fcntl(write_fd, libc::F_GETFD) } >= 0);
        close(read_fd);
        close(write_fd);

        // Values that can never be a sink, all removed all the same.
        for value in ["abc", "-1", "0", "1", "2"] {
            set_event_fd(value);
            assert!(
                EventSink::from_env().is_none(),
                "{value:?} must not give a sink"
            );
            assert_eq!(event_fd_env(), None, "{value:?}: variable must be removed");
        }
        // A number above RLIMIT_NOFILE cannot be open and cannot be reused by
        // a concurrent test's pipe.
        set_event_fd("1048576");
        assert!(
            EventSink::from_env().is_none(),
            "a closed descriptor must not give a sink"
        );
        assert_eq!(event_fd_env(), None, "closed fd: variable must be removed");

        // The variable is already gone; unset is not an error either.
        assert!(EventSink::from_env().is_none());
    }

    #[test]
    fn write_line_writes_exactly_line_and_newline() {
        let (read_fd, write_fd) = pipe();
        let sink = EventSink { fd: write_fd };
        assert!(sink.write_line("{\"ev\":\"progress\"}"));
        let mut buf = [0u8; 64];
        let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
        assert_eq!(&buf[..n as usize], b"{\"ev\":\"progress\"}\n");
        close(read_fd);
        close(write_fd);
    }

    #[test]
    fn write_line_drops_on_a_full_pipe_without_blocking() {
        let (read_fd, write_fd) = pipe();
        assert_eq!(
            unsafe { libc::fcntl(write_fd, libc::F_SETFL, libc::O_NONBLOCK) },
            0
        );
        let chunk = [0u8; 4096];
        loop {
            let n = unsafe { libc::write(write_fd, chunk.as_ptr().cast(), chunk.len()) };
            if n < 0 {
                assert_eq!(
                    std::io::Error::last_os_error().raw_os_error(),
                    Some(libc::EAGAIN),
                    "filling the pipe must stop at EAGAIN"
                );
                break;
            }
        }
        let sink = EventSink { fd: write_fd };
        assert!(sink.write_line("dropped"), "a full pipe drops the line");
        close(read_fd);
        close(write_fd);
    }

    #[test]
    fn write_line_reports_a_closed_channel() {
        let (read_fd, write_fd) = pipe();
        close(read_fd);
        let sink = EventSink { fd: write_fd };
        // Rust ignores SIGPIPE at startup, so the write returns EPIPE.
        assert!(
            !sink.write_line("gone"),
            "a closed reader must stop the sink"
        );
        close(write_fd);
    }
}
