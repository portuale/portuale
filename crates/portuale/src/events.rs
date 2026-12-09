//! The structured events the emerge flow emits beside its text output.
//!
//! Every event returns without formatting or writing when the run has no
//! event sink, so a run without `PORTUALE_EVENT_FD` allocates nothing and
//! prints the same bytes. The sink is process-wide and installed first thing
//! in [`crate::run`].
//!
//! One function per event; `task_started` only records the clock for
//! `pkg_done.duration_ms` and writes no line of its own.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::OnceLock;
#[cfg(test)]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[cfg(test)]
use portage_util::EventSink;
use portage_util::{EventValue, format_event};

/// The minimum spacing of two `fetch` lines for the same file.
const FETCH_THROTTLE: Duration = Duration::from_millis(250);

/// The start of each package's work, keyed by `category/package-version`, for
/// `pkg_done.duration_ms`. A second start for the same key replaces the first:
/// the duration measures the latest start.
static STARTED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

/// The last line written for each `(cpv, file)`, so a growing download writes
/// at most one line per [`FETCH_THROTTLE`] plus its final one.
static FETCHES: OnceLock<Mutex<HashMap<(String, String), FetchState>>> = OnceLock::new();

/// What [`fetch`] remembers between calls for one file.
struct FetchState {
    /// When the last line was written.
    at: Instant,
    /// The largest size reported so far, so a line never reports less.
    bytes: u64,
}

/// Counts `format_event` calls in unit tests, proving a sink-less run formats
/// nothing.
#[cfg(test)]
static FORMATTED: AtomicUsize = AtomicUsize::new(0);

/// The process-wide prompt counter: the first prompt emitted in this process
/// is `"1"`, whatever its question text.
static PROMPT_SEQ: AtomicU64 = AtomicU64::new(0);

fn started() -> &'static Mutex<HashMap<String, Instant>> {
    STARTED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The start clock map, with a poisoned lock recovered rather than propagated:
/// a test panic must not stop the events of a run.
fn lock_started() -> std::sync::MutexGuard<'static, HashMap<String, Instant>> {
    started()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn fetches() -> &'static Mutex<HashMap<(String, String), FetchState>> {
    FETCHES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_fetches() -> std::sync::MutexGuard<'static, HashMap<(String, String), FetchState>> {
    fetches()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One formatted line through the run's sink: no sink, no formatting.
fn emit(ev: &str, fields: &[(&str, EventValue<'_>)]) {
    if !crate::progress::has_sink() {
        return;
    }
    crate::progress::emit(&formatted(ev, fields));
}

/// [`format_event`], counted under `cfg(test)`.
fn formatted(ev: &str, fields: &[(&str, EventValue<'_>)]) -> String {
    #[cfg(test)]
    FORMATTED.fetch_add(1, Ordering::Relaxed);
    format_event(ev, fields)
}

/// The duration since [`task_started`] for `cpv`, or 0 when it never started.
fn take_duration(cpv: &str) -> u64 {
    lock_started()
        .remove(cpv)
        .map(|started| u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// The id of the next prompt this process emits, starting at `"1"`.
fn next_prompt_id() -> String {
    (PROMPT_SEQ.fetch_add(1, Ordering::Relaxed) + 1).to_string()
}

fn pkg_start_fields(
    n: usize,
    of: usize,
    cpv: &str,
    binary: bool,
) -> [(&'static str, EventValue<'_>); 4] {
    [
        ("n", EventValue::Int(n as u64)),
        ("of", EventValue::Int(of as u64)),
        ("cpv", EventValue::Str(cpv)),
        (
            "kind",
            EventValue::Str(if binary { "binary" } else { "source" }),
        ),
    ]
}

fn pkg_done_fields(cpv: &str, ok: bool, duration_ms: u64) -> [(&'static str, EventValue<'_>); 3] {
    [
        ("cpv", EventValue::Str(cpv)),
        ("ok", EventValue::Bool(ok)),
        ("duration_ms", EventValue::Int(duration_ms)),
    ]
}

fn elog_fields<'a>(
    cpv: &'a str,
    level: &'a str,
    msg: &'a str,
) -> [(&'static str, EventValue<'a>); 3] {
    [
        ("cpv", EventValue::Str(cpv)),
        ("level", EventValue::Str(level)),
        ("msg", EventValue::Str(msg)),
    ]
}

fn phase_fields<'a>(cpv: &'a str, phase: &'a str) -> [(&'static str, EventValue<'a>); 2] {
    [
        ("cpv", EventValue::Str(cpv)),
        ("phase", EventValue::Str(phase)),
    ]
}

fn merge_fields(cpv: &str) -> [(&'static str, EventValue<'_>); 1] {
    [("cpv", EventValue::Str(cpv))]
}

/// The final merge list once per run, before it is displayed.
///
/// `entries_json` is the same array `--json` prints, so the two cannot drift.
pub(crate) fn plan(entries_json: &str) {
    emit("plan", &[("entries", EventValue::Raw(entries_json))]);
}

/// A package starts: `n` of `of` of the run's merges, and whether it comes
/// from source or a binary package.
pub(crate) fn pkg_start(n: usize, of: usize, cpv: &str, binary: bool) {
    emit("pkg_start", &pkg_start_fields(n, of, cpv, binary));
}

/// A package starts a build phase, named as the build runs it (`compile`,
/// not `src_compile`). Emitted for each phase that actually runs.
pub(crate) fn phase(cpv: &str, phase: &str) {
    emit("phase", &phase_fields(cpv, phase));
}

/// Records the clock for [`pkg_done`]'s `duration_ms`.
pub(crate) fn task_started(cpv: &str) {
    if !crate::progress::has_sink() {
        return;
    }
    lock_started().insert(cpv.to_string(), Instant::now());
}

/// A package finished its work, merged (`ok`) or not.
///
/// The duration is measured from [`task_started`]; a package that never
/// started one still emits, with `duration_ms` 0.
pub(crate) fn pkg_done(cpv: &str, ok: bool) {
    if !crate::progress::has_sink() {
        return;
    }
    emit("pkg_done", &pkg_done_fields(cpv, ok, take_duration(cpv)));
}

/// A package started writing files into `$ROOT`: emitted before
/// `pkg_preinst` and, for an unmerge, before `pkg_prerm`.
pub(crate) fn merge_start(cpv: &str) {
    emit("merge_start", &merge_fields(cpv));
}

/// The package's files and VDB entry are in place (removed, for an
/// unmerge): emitted before `pkg_postinst` and after `pkg_postrm`.
pub(crate) fn merge_done(cpv: &str) {
    emit("merge_done", &merge_fields(cpv));
}

/// An open [`merge_start`] bracket.
///
/// [`finish`](Self::finish) closes a successful merge. Dropping the bracket
/// closes it too, so a merge that fails halfway does not leave its cpv
/// looking like it is still writing files.
pub(crate) struct MergeBracket {
    /// The cpv still to close, or `None` when the run has no event sink.
    cpv: Option<String>,
}

impl MergeBracket {
    /// Emits [`merge_start`] for `cpv` and opens the bracket.
    pub(crate) fn start(cpv: &str) -> Self {
        let cpv = crate::progress::has_sink().then(|| {
            merge_start(cpv);
            cpv.to_string()
        });
        Self { cpv }
    }

    /// Emits [`merge_done`]: the merge wrote every file and its VDB entry.
    pub(crate) fn finish(mut self) {
        self.close();
    }

    fn close(&mut self) {
        if let Some(cpv) = self.cpv.take() {
            merge_done(&cpv);
        }
    }
}

impl Drop for MergeBracket {
    fn drop(&mut self) {
        self.close();
    }
}

/// One elog message beside the `Messages for package` block.
///
/// `level` is the message class lower-cased. `msg` is the whole text: the
/// formatter escapes its newlines, so a multi-line message stays one event.
pub(crate) fn elog(cpv: &str, level: &str, msg: &str) {
    emit("elog", &elog_fields(cpv, level, msg));
}

/// An interactive prompt is about to be shown: its process-wide id, the
/// question and the choices offered. The answer stays on stdin.
pub(crate) fn prompt(question: &str, choices: &[&str]) {
    if !crate::progress::has_sink() {
        return;
    }
    let id = next_prompt_id();
    emit(
        "prompt",
        &[
            ("id", EventValue::Str(&id)),
            ("question", EventValue::Str(question)),
            ("choices", EventValue::StrList(choices)),
        ],
    );
}

/// Unread news summed over the repositories the notice covers.
pub(crate) fn news(unread: u64) {
    emit("news", &[("unread", EventValue::Int(unread))]);
}

/// A closed reason for a `remote_error` event: every remote failure maps to
/// one of these, never to an invented string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RemoteErrorReason {
    /// The client is not reachable over ssh.
    Unreachable,
    /// The client and server clocks differ by more than the allowed skew.
    ClockSkew,
    /// The client and server ledger provenance disagree in strict mode.
    LedgerMismatch,
    /// No client directory may receive the portuale binary.
    NoWritableBinaryDir,
    /// The shipped binary was built for another architecture.
    ArchMismatch,
    /// The client's host key changed since it was first seen.
    HostKeyChanged,
    /// A failure with no closer reason; kept so nothing invents one.
    Other,
}

impl RemoteErrorReason {
    /// The `reason` spelling of the event line.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::ClockSkew => "clock_skew",
            Self::LedgerMismatch => "ledger_mismatch",
            Self::NoWritableBinaryDir => "no_writable_binary_dir",
            Self::ArchMismatch => "arch_mismatch",
            Self::HostKeyChanged => "host_key_changed",
            Self::Other => "other",
        }
    }
}

/// Whether ssh stderr reports a changed host key: the two sentences ssh
/// prints, matched with a plain `contains`.
pub(crate) fn is_host_key_failure(stderr: &str) -> bool {
    stderr.contains("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!")
        && stderr.contains("Host key verification failed.")
}

/// The closed reason for a remote failure message: the host-key sentences
/// first (they ride inside an `unreachable:`-shaped report), then the
/// `unreachable:` marker the fallible transports already emit, then the
/// gate strings, else `other`.
pub(crate) fn classify_remote_error(message: &str) -> RemoteErrorReason {
    if is_host_key_failure(message) {
        RemoteErrorReason::HostKeyChanged
    } else if message.contains("unreachable:") {
        RemoteErrorReason::Unreachable
    } else if message.contains("client/server clocks differ") {
        RemoteErrorReason::ClockSkew
    } else if message.contains("--remote-require-ledger-match") {
        RemoteErrorReason::LedgerMismatch
    } else if message.contains("--remote-portuale-dir")
        || message.contains("no writable client directory")
    {
        RemoteErrorReason::NoWritableBinaryDir
    } else if message.contains("client architecture is") {
        RemoteErrorReason::ArchMismatch
    } else {
        RemoteErrorReason::Other
    }
}

/// One preflight gate result beside the text report: the gate name, whether
/// it passed, and the same detail the text line prints.
pub(crate) fn remote_preflight(name: &str, ok: bool, detail: &str) {
    emit(
        "remote_preflight",
        &[
            ("name", EventValue::Str(name)),
            ("ok", EventValue::Bool(ok)),
            ("detail", EventValue::Str(detail)),
        ],
    );
}

/// One remote unit outcome beside the text trailer: `merged`, `failed`, or
/// `skipped:<culprit cpv>`. The stage names the remote execution step.
pub(crate) fn remote_unit(cpv: &str, stage: &str, outcome: &str) {
    emit(
        "remote_unit",
        &[
            ("cpv", EventValue::Str(cpv)),
            ("stage", EventValue::Str(stage)),
            ("outcome", EventValue::Str(outcome)),
        ],
    );
}

/// The closing counts of a remote resolve run: merged, failed and skipped
/// units.
pub(crate) fn remote_summary(merged: u64, failed: u64, skipped: u64) {
    emit(
        "remote_summary",
        &[
            ("merged", EventValue::Int(merged)),
            ("failed", EventValue::Int(failed)),
            ("skipped", EventValue::Int(skipped)),
        ],
    );
}

/// One remote failure beside the text report: the closed reason plus the
/// same detail the text line prints. Never fails the run.
pub(crate) fn remote_error(reason: RemoteErrorReason, detail: &str) {
    emit(
        "remote_error",
        &[
            ("reason", EventValue::Str(reason.as_str())),
            ("detail", EventValue::Str(detail)),
        ],
    );
}

/// Emits the classified reason for `message` and returns it unchanged, so a
/// fallible call site keeps its `?` shape.
pub(crate) fn remote_fail(message: String) -> String {
    remote_error(classify_remote_error(&message), &message);
    message
}

/// One `fetch` line for `bytes` of `file` downloaded for `cpv`.
///
/// The line is written when the first size arrives, at most once per
/// [`FETCH_THROTTLE`] after that, and always for `last`, which also forgets the
/// file. `total` is the Manifest or Packages size when known.
pub(crate) fn fetch(cpv: &str, file: &str, bytes: u64, total: Option<u64>, last: bool) {
    if !crate::progress::has_sink() {
        return;
    }
    let report = FetchReport {
        cpv,
        file,
        bytes,
        total,
    };
    fetch_at(Instant::now(), report, last, |line| {
        crate::progress::emit(line)
    });
}

/// One size report for a file, before the throttle decides to write it.
struct FetchReport<'a> {
    cpv: &'a str,
    file: &'a str,
    bytes: u64,
    total: Option<u64>,
}

/// The throttle rule, with the clock supplied by the caller so a test needs no
/// sleep. A skipped call still records the newer size for the next line.
fn fetch_at(now: Instant, report: FetchReport<'_>, last: bool, write: impl FnOnce(&str)) {
    let key = (report.cpv.to_string(), report.file.to_string());
    let mut map = lock_fetches();
    let previous = map.remove(&key);
    // Never report less than an earlier call for the same file.
    let bytes = previous
        .as_ref()
        .map_or(report.bytes, |state| report.bytes.max(state.bytes));
    let due = previous
        .as_ref()
        .is_none_or(|state| now.saturating_duration_since(state.at) >= FETCH_THROTTLE);
    if !last {
        let at = if due {
            now
        } else {
            previous.as_ref().map_or(now, |state| state.at)
        };
        map.insert(key, FetchState { at, bytes });
    }
    drop(map);
    if due || last {
        write(&fetch_line(FetchReport { bytes, ..report }));
    }
}

fn fetch_line(report: FetchReport<'_>) -> String {
    formatted(
        "fetch",
        &[
            ("cpv", EventValue::Str(report.cpv)),
            ("file", EventValue::Str(report.file)),
            ("bytes", EventValue::Int(report.bytes)),
            (
                "total",
                report.total.map_or(EventValue::Null, EventValue::Int),
            ),
        ],
    )
}

/// Writes one event line to an explicit sink: the unit tests' path, so the
/// process-wide sink stays the one production uses.
#[cfg(test)]
fn write_with(sink: Option<&EventSink>, ev: &str, fields: &[(&str, EventValue<'_>)]) {
    let Some(sink) = sink else {
        return;
    };
    sink.write_line(&formatted(ev, fields));
}

#[cfg(test)]
fn plan_with(sink: Option<&EventSink>, entries_json: &str) {
    write_with(sink, "plan", &[("entries", EventValue::Raw(entries_json))]);
}

#[cfg(test)]
fn pkg_start_with(sink: Option<&EventSink>, n: usize, of: usize, cpv: &str, binary: bool) {
    write_with(sink, "pkg_start", &pkg_start_fields(n, of, cpv, binary));
}

#[cfg(test)]
fn phase_with(sink: Option<&EventSink>, cpv: &str, phase: &str) {
    write_with(sink, "phase", &phase_fields(cpv, phase));
}

#[cfg(test)]
fn merge_start_with(sink: Option<&EventSink>, cpv: &str) {
    write_with(sink, "merge_start", &merge_fields(cpv));
}

#[cfg(test)]
fn merge_done_with(sink: Option<&EventSink>, cpv: &str) {
    write_with(sink, "merge_done", &merge_fields(cpv));
}

#[cfg(test)]
fn task_started_with(sink: Option<&EventSink>, cpv: &str) {
    if sink.is_none() {
        return;
    }
    lock_started().insert(cpv.to_string(), Instant::now());
}

#[cfg(test)]
fn pkg_done_with(sink: Option<&EventSink>, cpv: &str, ok: bool) {
    if sink.is_none() {
        return;
    }
    write_with(
        sink,
        "pkg_done",
        &pkg_done_fields(cpv, ok, take_duration(cpv)),
    );
}

#[cfg(test)]
fn elog_with(sink: Option<&EventSink>, cpv: &str, level: &str, msg: &str) {
    write_with(sink, "elog", &elog_fields(cpv, level, msg));
}

#[cfg(test)]
fn prompt_with(sink: Option<&EventSink>, question: &str, choices: &[&str]) {
    if sink.is_none() {
        return;
    }
    let id = next_prompt_id();
    write_with(
        sink,
        "prompt",
        &[
            ("id", EventValue::Str(&id)),
            ("question", EventValue::Str(question)),
            ("choices", EventValue::StrList(choices)),
        ],
    );
}

#[cfg(test)]
fn news_with(sink: Option<&EventSink>, unread: u64) {
    write_with(sink, "news", &[("unread", EventValue::Int(unread))]);
}

#[cfg(test)]
fn fetch_with(sink: Option<&EventSink>, now: Instant, report: FetchReport<'_>, last: bool) {
    let Some(sink) = sink else {
        return;
    };
    fetch_at(now, report, last, |line| {
        sink.write_line(line);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::RawFd;
    use std::time::Duration;

    /// A pipe pair, or a panic; the caller closes both ends.
    fn pipe() -> (RawFd, RawFd) {
        let mut fds = [0 as RawFd; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        (fds[0], fds[1])
    }

    fn close(fd: RawFd) {
        assert_eq!(unsafe { libc::close(fd) }, 0);
    }

    /// A leaked sink writing to `write_fd`, built the way the run builds one.
    fn sink_on(write_fd: RawFd) -> &'static EventSink {
        // SAFETY: every test that touches the variable holds `EVENT_TEST_LOCK`,
        // and `from_env` removes it again immediately.
        unsafe { std::env::set_var("PORTUALE_EVENT_FD", write_fd.to_string()) };
        let sink = EventSink::from_env().expect("an open pipe end is a usable sink");
        Box::leak(Box::new(sink))
    }

    fn read_line(read_fd: RawFd) -> String {
        let mut buf = vec![0u8; 4096];
        let mut polled = libc::pollfd {
            fd: read_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ready = unsafe { libc::poll(&mut polled, 1, 2_000) };
        assert!(ready > 0, "the event must have written a line");
        let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
        assert!(n > 0, "the event must have written a line");
        String::from_utf8(buf[..n as usize].to_vec())
            .expect("event lines are UTF-8")
            .trim_end_matches('\n')
            .to_string()
    }

    /// The decimal value of `"name":<number>` in one line.
    fn number(line: &str, name: &str) -> u64 {
        let needle = format!("\"{name}\":");
        let rest = line
            .split_once(&needle)
            .unwrap_or_else(|| panic!("{name} is missing from {line:?}"))
            .1;
        rest.chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .unwrap_or_else(|_| panic!("{name} is not a number in {line:?}"))
    }

    /// `want` whole lines from the pipe.
    fn read_lines(read_fd: RawFd, want: usize) -> Vec<String> {
        let mut text = String::new();
        let mut buf = vec![0u8; 4096];
        while text.lines().count() < want {
            let mut polled = libc::pollfd {
                fd: read_fd,
                events: libc::POLLIN,
                revents: 0,
            };
            let ready = unsafe { libc::poll(&mut polled, 1, 2_000) };
            assert!(ready > 0, "the event must have written {want} lines");
            let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
            assert!(n > 0, "the event must have written {want} lines");
            text.push_str(std::str::from_utf8(&buf[..n as usize]).expect("UTF-8 lines"));
        }
        text.lines().map(str::to_string).collect()
    }

    #[test]
    fn phase_line_shape() {
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        phase_with(Some(sink), "dev-libs/foo-1.0", "compile");
        let line = read_line(read_fd);
        close(read_fd);
        close(write_fd);
        assert_eq!(
            line,
            "{\"ev\":\"phase\",\"cpv\":\"dev-libs/foo-1.0\",\"phase\":\"compile\"}"
        );
    }

    #[test]
    fn pkg_done_measures_from_task_started() {
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        let cpv = "dev-libs/measured-1.0";
        task_started_with(Some(sink), cpv);
        std::thread::sleep(Duration::from_millis(5));
        pkg_done_with(Some(sink), cpv, true);
        let line = read_line(read_fd);
        close(read_fd);
        close(write_fd);
        assert!(
            line.starts_with("{\"ev\":\"pkg_done\","),
            "unexpected line: {line:?}"
        );
        assert!(line.contains(&format!("\"cpv\":\"{cpv}\"")), "{line}");
        assert!(line.contains("\"ok\":true"), "{line}");
        assert!(
            number(&line, "duration_ms") >= 5,
            "the duration must cover the sleep: {line}"
        );
    }

    #[test]
    fn pkg_done_without_task_started_still_emits() {
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        let cpv = "dev-libs/unstarted-1.0";
        pkg_done_with(Some(sink), cpv, false);
        let line = read_line(read_fd);
        close(read_fd);
        close(write_fd);
        assert!(line.starts_with("{\"ev\":\"pkg_done\","), "{line}");
        assert!(line.contains("\"ok\":false"), "{line}");
        assert_eq!(number(&line, "duration_ms"), 0, "{line}");
    }

    #[test]
    fn elog_one_line_per_message() {
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        let cpv = "dev-libs/flagged-1.0";
        elog_with(Some(sink), cpv, "info", "an informational line");
        elog_with(Some(sink), cpv, "warn", "first line\nsecond line");
        let lines = read_lines(read_fd, 2);
        close(read_fd);
        close(write_fd);
        assert_eq!(lines.len(), 2, "one line per message: {lines:?}");
        assert_eq!(
            lines[0],
            r#"{"ev":"elog","cpv":"dev-libs/flagged-1.0","level":"info","msg":"an informational line"}"#
        );
        assert_eq!(
            lines[1],
            r#"{"ev":"elog","cpv":"dev-libs/flagged-1.0","level":"warn","msg":"first line\nsecond line"}"#
        );
    }

    #[test]
    fn no_sink_formats_nothing() {
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = FORMATTED.load(Ordering::Relaxed);
        plan_with(None, "[]");
        pkg_start_with(None, 1, 1, "dev-libs/unformatted-1.0", false);
        phase_with(None, "dev-libs/unformatted-1.0", "compile");
        merge_start_with(None, "dev-libs/unformatted-1.0");
        merge_done_with(None, "dev-libs/unformatted-1.0");
        task_started_with(None, "dev-libs/unformatted-1.0");
        pkg_done_with(None, "dev-libs/unformatted-1.0", true);
        elog_with(None, "dev-libs/unformatted-1.0", "warn", "unformatted");
        prompt_with(None, "Unformatted?", &["Yes", "No"]);
        news_with(None, 1);
        fetch_with(
            None,
            Instant::now(),
            FetchReport {
                cpv: "dev-libs/unformatted-1.0",
                file: "unformatted-1.0.tar.gz",
                bytes: 1,
                total: Some(2),
            },
            true,
        );
        assert_eq!(
            FORMATTED.load(Ordering::Relaxed),
            before,
            "a run without a sink must not format a line"
        );
    }

    #[test]
    fn merge_boundary_line_shapes() {
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        merge_start_with(Some(sink), "dev-libs/merged-1.0");
        merge_done_with(Some(sink), "dev-libs/merged-1.0");
        let lines = read_lines(read_fd, 2);
        close(read_fd);
        close(write_fd);
        assert_eq!(
            lines,
            [
                r#"{"ev":"merge_start","cpv":"dev-libs/merged-1.0"}"#,
                r#"{"ev":"merge_done","cpv":"dev-libs/merged-1.0"}"#,
            ]
        );
    }

    #[test]
    fn prompt_ids_count_from_one() {
        // The counter is process-wide; the event lock keeps other event tests
        // out, and this is the only test in the binary that emits a prompt.
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        prompt_with(
            Some(sink),
            "Would you like to merge these packages?",
            &["Yes", "No"],
        );
        let first = read_line(read_fd);
        prompt_with(Some(sink), "Continue?", &["Yes", "No"]);
        let second = read_line(read_fd);
        close(read_fd);
        close(write_fd);
        assert_eq!(
            first,
            "{\"ev\":\"prompt\",\"id\":\"1\",\"question\":\"Would you like to merge these packages?\",\"choices\":[\"Yes\",\"No\"]}"
        );
        assert_eq!(
            second,
            "{\"ev\":\"prompt\",\"id\":\"2\",\"question\":\"Continue?\",\"choices\":[\"Yes\",\"No\"]}"
        );
    }

    #[test]
    fn news_line_shape() {
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        let per_repo = [
            ("gentoo".to_string(), 2usize),
            ("local".to_string(), 1usize),
        ];
        let total: u64 = per_repo.iter().map(|(_, count)| *count as u64).sum();
        news_with(Some(sink), total);
        let line = read_line(read_fd);
        close(read_fd);
        close(write_fd);
        assert_eq!(line, "{\"ev\":\"news\",\"unread\":3}");
        assert!(!line.contains('\n'), "one line only: {line:?}");
    }

    #[test]
    fn throttle_keeps_first_and_last() {
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        let cpv = "dev-libs/throttled-1.0";
        let file = "throttled-1.0.tar.gz";
        let base = Instant::now();
        let report = |bytes| FetchReport {
            cpv,
            file,
            bytes,
            total: Some(100),
        };
        fetch_with(Some(sink), base, report(10), false);
        // Inside the window: no line, but the newer size is kept.
        fetch_with(
            Some(sink),
            base + Duration::from_millis(100),
            report(40),
            false,
        );
        // The final call is always written, with the newest size.
        fetch_with(
            Some(sink),
            base + Duration::from_millis(120),
            report(60),
            true,
        );
        let lines = read_lines(read_fd, 2);
        close(read_fd);
        close(write_fd);
        assert_eq!(lines.len(), 2, "one first line and one last line");
        for line in &lines {
            assert!(line.starts_with("{\"ev\":\"fetch\","), "{line}");
            assert!(line.contains(&format!("\"cpv\":\"{cpv}\"")), "{line}");
            assert!(line.contains(&format!("\"file\":\"{file}\"")), "{line}");
            assert!(line.contains("\"total\":100"), "{line}");
        }
        assert_eq!(number(&lines[0], "bytes"), 10, "{}", lines[0]);
        assert_eq!(number(&lines[1], "bytes"), 60, "{}", lines[1]);
    }

    #[test]
    fn unknown_total_is_null() {
        let _guard = crate::progress::EVENT_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (read_fd, write_fd) = pipe();
        let sink = sink_on(write_fd);
        fetch_with(
            Some(sink),
            Instant::now(),
            FetchReport {
                cpv: "dev-libs/unknown-1.0",
                file: "x.tar.gz",
                bytes: 1024,
                total: None,
            },
            false,
        );
        let line = read_line(read_fd);
        close(read_fd);
        close(write_fd);
        assert_eq!(
            line,
            "{\"ev\":\"fetch\",\"cpv\":\"dev-libs/unknown-1.0\",\"file\":\"x.tar.gz\",\"bytes\":1024,\"total\":null}",
            "the exact contract line"
        );
    }
}
