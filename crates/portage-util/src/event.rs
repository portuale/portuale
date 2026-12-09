//! Opt-in events on an inherited file descriptor.
//!
//! With `PORTUALE_EVENT_FD` set, [`EventSink::from_env`] takes the descriptor
//! for the rest of the run: the variable is removed from this process,
//! `FD_CLOEXEC` keeps it out of every child, and [`EventSink::write_line`]
//! writes one JSON line per event without ever blocking past one deadline or
//! failing the emerge. [`format_event`] is the one line formatter; the
//! resolver's [`ProgressCounters`] and [`format_progress_line`] are one use of
//! it. Nothing here reads a counter to make a decision.
//!
//! Remote run events (`mrg --remote-*`) share the same line format, one JSON
//! object per line. The four schemas:
//!
//! - `remote_preflight`: one line per preflight gate, beside the text
//!   report. `name` is the gate (`bash-version`, `tool-floor`,
//!   `root-writable`, `workdir-usable`, `vdb-present`, `clock-skew`), `ok`
//!   whether it passed, `detail` the same text the report prints.
//! - `remote_unit`: one line per resolve-run unit, beside its trailer.
//!   `stage` names the remote execution step (`merge`); `outcome` is
//!   `merged`, `failed`, or `skipped:<culprit cpv>`.
//! - `remote_summary`: the closing counts of a resolve run.
//! - `remote_error`: one line per remote failure, beside its report. `reason`
//!   is one of `unreachable`, `clock_skew`, `ledger_mismatch`,
//!   `no_writable_binary_dir`, `arch_mismatch`, `host_key_changed` or
//!   `other`; `detail` is the same text the report prints. An unknown
//!   failure reports `other`, never an invented reason.
//!
//! ```text
//! {"ev":"remote_preflight","name":"clock-skew","ok":true,"detail":"client/server clocks agree (limit 900s)"}
//! {"ev":"remote_unit","cpv":"dev-libs/binpkgrmpkg-1.0","stage":"merge","outcome":"merged"}
//! {"ev":"remote_summary","merged":1,"failed":0,"skipped":0}
//! {"ev":"remote_error","reason":"unreachable","detail":"mrg: client 127.0.0.1 unreachable: ..."}
//! ```

use std::os::fd::RawFd;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The environment variable naming the descriptor.
const EVENT_FD_VAR: &str = "PORTUALE_EVENT_FD";

/// How long a line longer than `PIPE_BUF` may wait for its reader.
///
/// One deadline covers the whole line, not one per piece: a slow reader must
/// not stretch a 64 KiB line into sixteen seconds while other threads wait
/// for the sink.
const LONG_LINE_DEADLINE: Duration = Duration::from_secs(1);

/// One opt-in event channel, owned for the life of the process.
///
/// Dropping it does not close the descriptor: it belongs to whoever passed it
/// in, and the parent may still be reading it.
#[derive(Debug)]
pub struct EventSink {
    fd: RawFd,
    /// Serialises whole lines: a long line's pieces must not interleave with
    /// another thread's line.
    lock: Mutex<()>,
    /// Set once a write failed for good; every later write is a no-op.
    dead: AtomicBool,
}

impl EventSink {
    /// A sink on an already validated descriptor.
    fn new(fd: RawFd) -> EventSink {
        EventSink {
            fd,
            lock: Mutex::new(()),
            dead: AtomicBool::new(false),
        }
    }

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
        Some(EventSink::new(fd))
    }

    /// Writes `line` and a newline, or reports that the channel is dead.
    ///
    /// A line that fits `PIPE_BUF` is one non-blocking `write`: a full pipe
    /// (`EAGAIN`) drops that line and keeps the channel alive. A longer line
    /// is written in pieces under this sink's lock, waiting for the reader
    /// with `poll`; the whole line shares one deadline. A timeout, a short
    /// write or any other error marks the sink dead, after which every call
    /// returns `false` at once and writes nothing: no event may fail the run.
    pub fn write_line(&self, line: &str) -> bool {
        if self.dead.load(Ordering::Acquire) {
            return false;
        }
        let _guard = self
            .lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // Another thread may have killed the sink while this one waited.
        if self.dead.load(Ordering::Acquire) {
            return false;
        }
        let mut buf = Vec::with_capacity(line.len() + 1);
        buf.extend_from_slice(line.as_bytes());
        buf.push(b'\n');
        if buf.len() <= libc::PIPE_BUF {
            return self.write_short(&buf);
        }
        self.write_long(&buf)
    }

    /// Writes a line that fits `PIPE_BUF` in one non-blocking call.
    fn write_short(&self, buf: &[u8]) -> bool {
        loop {
            let written = unsafe { libc::write(self.fd, buf.as_ptr().cast(), buf.len()) };
            if written < 0 {
                return match std::io::Error::last_os_error().raw_os_error() {
                    Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK => true,
                    Some(libc::EINTR) => continue,
                    _ => self.kill(),
                };
            }
            // A short write leaves a partial line behind: stop rather than
            // append a second line to it.
            if written as usize == buf.len() {
                return true;
            }
            return self.kill();
        }
    }

    /// Writes a line above `PIPE_BUF` in pieces, within one deadline.
    fn write_long(&self, buf: &[u8]) -> bool {
        let deadline = Instant::now() + LONG_LINE_DEADLINE;
        let mut written_total = 0;
        while written_total < buf.len() {
            let rest = &buf[written_total..];
            let written = unsafe { libc::write(self.fd, rest.as_ptr().cast(), rest.len()) };
            if written > 0 {
                written_total += written as usize;
                continue;
            }
            if written == 0 {
                return self.kill();
            }
            match std::io::Error::last_os_error().raw_os_error() {
                Some(code) if code == libc::EAGAIN || code == libc::EWOULDBLOCK => {
                    if !self.wait_writable(deadline) {
                        return self.kill();
                    }
                }
                Some(libc::EINTR) => continue,
                _ => return self.kill(),
            }
        }
        true
    }

    /// Waits until the descriptor accepts more bytes, or the line's one
    /// deadline passes. An error or a hangup also returns `true`: the next
    /// `write` reports it and kills the sink.
    fn wait_writable(&self, deadline: Instant) -> bool {
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let millis = remaining.as_millis().max(1).min(i32::MAX as u128) as libc::c_int;
            let mut polled = libc::pollfd {
                fd: self.fd,
                events: libc::POLLOUT,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut polled, 1, millis) };
            if ready > 0 {
                return true;
            }
            if ready == 0 {
                return false;
            }
            if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                return false;
            }
        }
    }

    /// Marks the channel dead and reports the failed write.
    fn kill(&self) -> bool {
        self.dead.store(true, Ordering::Release);
        false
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

/// One field value in a formatted event line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventValue<'a> {
    /// A string, JSON-escaped and written inside quotes.
    Str(&'a str),
    /// An unsigned integer, written bare.
    Int(u64),
    /// A boolean, written `true` or `false`.
    Bool(bool),
    /// The JSON literal `null`, for a value the run does not know.
    Null,
    /// A list of strings, written as a JSON array.
    StrList(&'a [&'a str]),
    /// Text already formatted as JSON, written verbatim.
    Raw(&'a str),
}

/// `{"ev":"<ev>", <fields in order>}`, without the newline.
///
/// The key order is the caller's; strings and key names are escaped by
/// [`push_json_string`] so every value stays on one line.
pub fn format_event(ev: &str, fields: &[(&str, EventValue<'_>)]) -> String {
    let mut out = String::with_capacity(32 + fields.len() * 16);
    out.push_str("{\"ev\":");
    push_json_string(&mut out, ev);
    for (name, value) in fields {
        out.push(',');
        push_json_string(&mut out, name);
        out.push(':');
        match value {
            EventValue::Str(text) => push_json_string(&mut out, text),
            EventValue::Int(number) => out.push_str(&number.to_string()),
            EventValue::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
            EventValue::Null => out.push_str("null"),
            EventValue::StrList(items) => {
                out.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    push_json_string(&mut out, item);
                }
                out.push(']');
            }
            EventValue::Raw(text) => out.push_str(text),
        }
    }
    out.push('}');
    out
}

/// Appends `text` as a JSON string, escaping what would break the line.
///
/// Quotes and backslashes are escaped because they end the string, and every
/// control character is escaped because a raw newline would split the event
/// into two; non-ASCII text is valid UTF-8 JSON as it stands.
fn push_json_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if (ch as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

/// The one-line JSON body, without the newline [`EventSink::write_line`] adds.
pub fn format_progress_line(snapshot: &ProgressSnapshot, elapsed_ms: u64) -> String {
    format_event(
        "progress",
        &[
            ("phase", EventValue::Str(snapshot.phase.as_str())),
            ("nodes", EventValue::Int(snapshot.nodes)),
            ("deps", EventValue::Int(snapshot.deps)),
            ("restarts", EventValue::Int(snapshot.restarts)),
            ("max_restarts", EventValue::Int(snapshot.max_restarts)),
            ("elapsed_ms", EventValue::Int(elapsed_ms)),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// A pipe pair, or a panic; the caller closes both ends.
    fn pipe() -> (RawFd, RawFd) {
        let mut fds = [0 as RawFd; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        (fds[0], fds[1])
    }

    /// A pipe whose write end already has the `O_NONBLOCK` `from_env` sets.
    fn pipe_nonblocking() -> (RawFd, RawFd) {
        let (read_fd, write_fd) = pipe();
        let flags = unsafe { libc::fcntl(write_fd, libc::F_GETFL) };
        assert!(flags >= 0);
        assert_eq!(
            unsafe { libc::fcntl(write_fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
            0
        );
        (read_fd, write_fd)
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
        let sink = EventSink::new(write_fd);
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
        let sink = EventSink::new(write_fd);
        assert!(sink.write_line("dropped"), "a full pipe drops the line");
        close(read_fd);
        close(write_fd);
    }

    #[test]
    fn write_line_reports_a_closed_channel() {
        let (read_fd, write_fd) = pipe();
        close(read_fd);
        let sink = EventSink::new(write_fd);
        // Rust ignores SIGPIPE at startup, so the write returns EPIPE.
        assert!(
            !sink.write_line("gone"),
            "a closed reader must stop the sink"
        );
        close(write_fd);
    }

    #[test]
    fn format_event_orders_and_types_fields() {
        let snapshot = ProgressSnapshot {
            phase: Phase::Resolve,
            nodes: 12,
            deps: 34,
            restarts: 0,
            max_restarts: 20,
        };
        assert_eq!(
            format_progress_line(&snapshot, 250),
            "{\"ev\":\"progress\",\"phase\":\"resolve\",\"nodes\":12,\"deps\":34,\"restarts\":0,\"max_restarts\":20,\"elapsed_ms\":250}"
        );
        assert_eq!(
            format_event(
                "plan",
                &[(
                    "entries",
                    EventValue::Raw("[{\"cpv\":\"dev-libs/foo-1.0\"}]")
                )]
            ),
            "{\"ev\":\"plan\",\"entries\":[{\"cpv\":\"dev-libs/foo-1.0\"}]}"
        );
        assert_eq!(
            format_event(
                "pkg_start",
                &[
                    ("n", EventValue::Int(1)),
                    ("of", EventValue::Int(3)),
                    ("cpv", EventValue::Str("dev-libs/foo-1.0")),
                    ("kind", EventValue::Str("source")),
                ]
            ),
            "{\"ev\":\"pkg_start\",\"n\":1,\"of\":3,\"cpv\":\"dev-libs/foo-1.0\",\"kind\":\"source\"}"
        );
        assert_eq!(
            format_event(
                "phase",
                &[
                    ("cpv", EventValue::Str("dev-libs/foo-1.0")),
                    ("phase", EventValue::Str("compile")),
                ]
            ),
            "{\"ev\":\"phase\",\"cpv\":\"dev-libs/foo-1.0\",\"phase\":\"compile\"}"
        );
        assert_eq!(
            format_event(
                "fetch",
                &[
                    ("cpv", EventValue::Str("dev-libs/foo-1.0")),
                    ("file", EventValue::Str("foo-1.0.tar.gz")),
                    ("bytes", EventValue::Int(1024)),
                    ("total", EventValue::Int(4096)),
                ]
            ),
            "{\"ev\":\"fetch\",\"cpv\":\"dev-libs/foo-1.0\",\"file\":\"foo-1.0.tar.gz\",\"bytes\":1024,\"total\":4096}"
        );
        // An unknown total is JSON null, not zero.
        assert_eq!(
            format_event(
                "fetch",
                &[
                    ("cpv", EventValue::Str("dev-libs/foo-1.0")),
                    ("file", EventValue::Str("foo-1.0.tar.gz")),
                    ("bytes", EventValue::Int(1024)),
                    ("total", EventValue::Null),
                ]
            ),
            "{\"ev\":\"fetch\",\"cpv\":\"dev-libs/foo-1.0\",\"file\":\"foo-1.0.tar.gz\",\"bytes\":1024,\"total\":null}"
        );
        assert_eq!(
            format_event(
                "pkg_done",
                &[
                    ("cpv", EventValue::Str("dev-libs/foo-1.0")),
                    ("ok", EventValue::Bool(true)),
                    ("duration_ms", EventValue::Int(81234)),
                ]
            ),
            "{\"ev\":\"pkg_done\",\"cpv\":\"dev-libs/foo-1.0\",\"ok\":true,\"duration_ms\":81234}"
        );
        assert_eq!(
            format_event(
                "prompt",
                &[
                    ("id", EventValue::Str("1")),
                    (
                        "question",
                        EventValue::Str("Would you like to merge these packages?")
                    ),
                    ("choices", EventValue::StrList(&["Yes", "No"])),
                ]
            ),
            "{\"ev\":\"prompt\",\"id\":\"1\",\"question\":\"Would you like to merge these packages?\",\"choices\":[\"Yes\",\"No\"]}"
        );
        assert_eq!(
            format_event(
                "elog",
                &[
                    ("cpv", EventValue::Str("dev-libs/foo-1.0")),
                    ("level", EventValue::Str("warn")),
                    ("msg", EventValue::Str("...")),
                ]
            ),
            "{\"ev\":\"elog\",\"cpv\":\"dev-libs/foo-1.0\",\"level\":\"warn\",\"msg\":\"...\"}"
        );
        assert_eq!(
            format_event("news", &[("unread", EventValue::Int(3))]),
            "{\"ev\":\"news\",\"unread\":3}"
        );
        assert_eq!(
            format_event(
                "file_changed",
                &[(
                    "path",
                    EventValue::Str("/etc/portage/package.use/zz-sestante")
                )]
            ),
            "{\"ev\":\"file_changed\",\"path\":\"/etc/portage/package.use/zz-sestante\"}"
        );
    }

    #[test]
    fn strings_are_escaped_to_one_line() {
        let text = "a\"b\\c\nd é";
        let line = format_event("elog", &[("msg", EventValue::Str(text))]);
        assert!(
            !line.contains('\n'),
            "an escaped string must not add a line break: {line:?}"
        );
        assert!(
            !line.contains('\r'),
            "an escaped string must not add a carriage return: {line:?}"
        );
        let parsed: serde_json::Value =
            serde_json::from_str(&line).expect("the escaped line is JSON");
        assert_eq!(parsed["ev"], "elog");
        assert_eq!(parsed["msg"], text, "escaping must round-trip the string");
    }

    #[test]
    fn concurrent_lines_never_interleave() {
        use std::collections::HashSet;

        const PER_THREAD: usize = 1_000;
        let long = "x".repeat(64 * 1024 - 128);
        let build = |thread: usize| -> Vec<String> {
            (0..PER_THREAD)
                .map(|i| {
                    if thread == 0 && i == 0 {
                        format_event(
                            "test",
                            &[
                                ("thread", EventValue::Int(0)),
                                ("i", EventValue::Int(0)),
                                ("pad", EventValue::Str(long.as_str())),
                            ],
                        )
                    } else {
                        format_event(
                            "test",
                            &[
                                ("thread", EventValue::Int(thread as u64)),
                                ("i", EventValue::Int(i as u64)),
                            ],
                        )
                    }
                })
                .collect()
        };
        let lines = [build(0), build(1)];
        let written: HashSet<String> = lines.iter().flatten().cloned().collect();

        let (read_fd, write_fd) = pipe_nonblocking();
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; 64 * 1024];
            let mut pending: Vec<u8> = Vec::new();
            let mut seen: Vec<String> = Vec::new();
            loop {
                let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n == 0 {
                    break;
                }
                if n < 0 {
                    let error = std::io::Error::last_os_error();
                    assert_eq!(error.raw_os_error(), Some(libc::EINTR), "read: {error}");
                    continue;
                }
                pending.extend_from_slice(&buf[..n as usize]);
                while let Some(end) = pending.iter().position(|&byte| byte == b'\n') {
                    let line = pending.drain(..=end).collect::<Vec<u8>>();
                    let text = String::from_utf8(line[..line.len() - 1].to_vec())
                        .expect("event lines are UTF-8");
                    let parsed: serde_json::Value = serde_json::from_str(&text)
                        .unwrap_or_else(|error| panic!("a torn line is not JSON: {error}"));
                    assert_eq!(parsed["ev"], "test");
                    seen.push(text);
                }
            }
            assert!(
                pending.is_empty(),
                "a torn line was left at the end: {} bytes",
                pending.len()
            );
            for line in &seen {
                assert!(
                    written.contains(line),
                    "a line read back was never written whole: {} bytes",
                    line.len()
                );
            }
            seen
        });

        let sink = Arc::new(EventSink::new(write_fd));
        let writers: Vec<_> = lines
            .into_iter()
            .map(|thread_lines| {
                let sink = Arc::clone(&sink);
                std::thread::spawn(move || {
                    for line in thread_lines {
                        sink.write_line(&line);
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().expect("writer thread");
        }
        drop(sink);
        close(write_fd);

        let seen = reader.join().expect("reader thread");
        close(read_fd);
        assert!(!seen.is_empty(), "the reader must have seen lines");
        assert!(
            seen.iter().any(|line| line.len() > 32 * 1024),
            "the long line must arrive whole"
        );
    }

    #[test]
    fn a_stalled_reader_kills_the_sink_not_the_run() {
        let (read_fd, write_fd) = pipe_nonblocking();
        let sink = EventSink::new(write_fd);
        let line = "x".repeat(128 * 1024);

        let start = Instant::now();
        assert!(
            !sink.write_line(&line),
            "a stalled reader must kill the sink"
        );
        let first = start.elapsed();
        assert!(
            first < Duration::from_millis(1_500),
            "the deadline must end the write, took {first:?}"
        );

        let start = Instant::now();
        assert!(
            !sink.write_line("later"),
            "a dead sink writes nothing, ever"
        );
        let later = start.elapsed();
        assert!(
            later < Duration::from_millis(100),
            "a dead sink must answer at once, took {later:?}"
        );

        close(read_fd);
        close(write_fd);
    }

    #[test]
    fn a_slow_reader_cannot_stretch_the_deadline() {
        let (read_fd, write_fd) = pipe_nonblocking();
        let sink = EventSink::new(write_fd);
        // The reader stops once the write under test returned, so the bytes
        // left in the pipe do not make the test drain them 4 KiB at a time.
        let stop = Arc::new(AtomicBool::new(false));
        let reader_stop = Arc::clone(&stop);
        let reader = std::thread::spawn(move || {
            let mut buf = [0u8; 4 * 1024];
            loop {
                if reader_stop.load(Ordering::Relaxed) {
                    break;
                }
                let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n == 0 {
                    break;
                }
                if n < 0 {
                    let error = std::io::Error::last_os_error();
                    assert_eq!(error.raw_os_error(), Some(libc::EINTR), "read: {error}");
                    continue;
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        });

        let line = "y".repeat(64 * 1024);
        let start = Instant::now();
        sink.write_line(&line);
        let elapsed = start.elapsed();
        stop.store(true, Ordering::Relaxed);
        close(write_fd);
        reader.join().expect("reader thread");
        assert!(
            elapsed < Duration::from_millis(1_500),
            "one line has one deadline, took {elapsed:?}"
        );
    }
}
