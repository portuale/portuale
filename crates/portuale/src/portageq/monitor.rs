//! The observability writer: `emerge-<pid>.json` plus `emerge-<pid>.sock`.
//!
//! The reader (`jobs.rs`) tries the socket first and falls back to the
//! file, and both carry the same snapshot. [`Monitor`] therefore maintains
//! both together: every [`Monitor::update`] rewrites the file and publishes
//! the same snapshot to each new socket connection, one JSON line each.
// Portage: lib/_emerge/_observability.py (status file + socket lifecycle)

use std::collections::BTreeMap;
use std::io::Write as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::jobs::Json;

/// Counters for one published snapshot. The reader prints all four, so an
/// unwired counter stays 0 rather than vanishing from the schema.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct JobCounts {
    pub(crate) running: u64,
    pub(crate) completed: u64,
    pub(crate) total: u64,
    pub(crate) failed: u64,
}

/// Seconds since the epoch, as JSON number text.
fn now_secs() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| format!("{}", d.as_secs_f64()))
        .unwrap_or_else(|_| "0".to_string())
}

/// One snapshot in the reader's schema: same keys and the same
/// `json.dumps(sort_keys=True)` rendering the reader parses back.
fn render_snapshot(pid: u32, counts: JobCounts) -> (String, String) {
    let mut jobs = BTreeMap::new();
    jobs.insert(
        "completed".to_string(),
        Json::Num(counts.completed.to_string()),
    );
    jobs.insert("failed".to_string(), Json::Num(counts.failed.to_string()));
    jobs.insert("max".to_string(), Json::Num(counts.total.to_string()));
    jobs.insert("running".to_string(), Json::Num(counts.running.to_string()));
    jobs.insert("total".to_string(), Json::Num(counts.total.to_string()));
    let mut snapshot = BTreeMap::new();
    snapshot.insert("emerge_pid".to_string(), Json::Num(pid.to_string()));
    snapshot.insert("jobs".to_string(), Json::Obj(jobs));
    snapshot.insert("schema".to_string(), Json::Num("1".to_string()));
    snapshot.insert("tasks".to_string(), Json::Arr(Vec::new()));
    snapshot.insert("timestamp".to_string(), Json::Num(now_secs()));
    snapshot.insert("type".to_string(), Json::Str("snapshot".to_string()));
    // One value, two encodings: the file keeps the indented form an
    // operator can read, while the socket serves the same value as one
    // newline-terminated line (the reader takes a single `read_line`).
    // Structural newlines are the only raw ones (`dumps` escapes every
    // newline inside a string), so stripping them cannot corrupt a value.
    let pretty = Json::Obj(snapshot).dumps() + "\n";
    let line = pretty.replace('\n', "") + "\n";
    (pretty, line)
}

/// `<EPREFIX>/run/portage`, the same directory the reader scans.
fn run_dir() -> PathBuf {
    let eprefix = std::env::var("EPREFIX").unwrap_or_default();
    Path::new(eprefix.trim_end_matches('/')).join("run/portage")
}

/// One stderr line for the whole process, however many publishes fail;
/// the merge itself continues silently.
fn warn_once(detail: &str) {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if WARNED.swap(true, Ordering::Relaxed) {
        return;
    }
    eprintln!("emerge: warning: observability disabled ({detail})");
}

/// Rewrite the status file, keeping the world-readable mode a
/// differently-owned reader needs.
fn write_snapshot(path: &Path, line: &str) -> std::io::Result<()> {
    std::fs::write(path, line)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

/// Serves the current snapshot, one line per connection, until `shutdown`
/// is set. Blocking `accept` would hang `join` on close, so the socket is
/// nonblocking and `shutdown` additionally connects once to wake it.
fn serve(
    listener: UnixListener,
    current: Arc<Mutex<String>>,
    shutdown: Arc<AtomicBool>,
) -> std::io::Result<JoinHandle<()>> {
    let _ = listener.set_nonblocking(true);
    std::thread::Builder::new()
        .name("portuale-observability".to_string())
        .spawn(move || {
            while !shutdown.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let line = current
                            .lock()
                            .map(|guard| guard.clone())
                            .unwrap_or_else(|poisoned| poisoned.into_inner().clone());
                        let _ = stream.write_all(line.as_bytes());
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(5)),
                }
            }
        })
}

/// Publishes this process's snapshots, or nothing when disabled. Dropping
/// stops the server and removes both files, so every exit path cleans up.
pub(crate) struct Monitor {
    live: Option<Live>,
}

struct Live {
    json_path: PathBuf,
    sock_path: PathBuf,
    // Read by `update` and the server thread; unwired until the
    // progress-wiring slice calls `update` from the merge path.
    #[allow(dead_code)]
    current: Arc<Mutex<String>>,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Live {
    fn shutdown(self) {
        self.shutdown.store(true, Ordering::Relaxed);
        // Wake a blocking `accept` (see `serve`); harmless when already
        // nonblocking: the loop serves one line to ourselves and exits.
        let _ = UnixStream::connect(&self.sock_path);
        if let Some(thread) = self.thread {
            let _ = thread.join();
        }
        let _ = std::fs::remove_file(&self.json_path);
        let _ = std::fs::remove_file(&self.sock_path);
    }
}

impl Monitor {
    /// Start publishing when the merge's resolved `FEATURES` carries
    /// `observability`; otherwise return a disabled monitor that ignores
    /// every update. An empty resolved list falls back to the process
    /// environment, like the merge's other `FEATURES` folds.
    pub(crate) fn start_for_merge(options: &crate::ebuild_merge::MergeOptions) -> Self {
        let features = if options.features.is_empty() {
            std::env::var("FEATURES").unwrap_or_default()
        } else {
            options.features.clone()
        };
        if !features.split_whitespace().any(|t| t == "observability") {
            return Self { live: None };
        }
        Self::start(&run_dir())
    }

    /// Publish under `run_dir` as `emerge-<pid>.json` + `.sock` for this
    /// process. Any failure (an uncreatable directory, an unbindable
    /// socket) warns once and returns a disabled monitor; every `update`
    /// on it is a silent no-op.
    pub(crate) fn start(run_dir: &Path) -> Self {
        let pid = std::process::id();
        if let Err(e) = std::fs::create_dir_all(run_dir) {
            warn_once(&format!("cannot create {}: {e}", run_dir.display()));
            return Self { live: None };
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(run_dir, std::fs::Permissions::from_mode(0o755));
        }
        let json_path = run_dir.join(format!("emerge-{pid}.json"));
        let sock_path = run_dir.join(format!("emerge-{pid}.sock"));
        // A crashed run leaves its socket behind; the name is
        // pid-qualified, so unlinking before binding is safe.
        if sock_path.exists() {
            let _ = std::fs::remove_file(&sock_path);
        }
        let listener = match UnixListener::bind(&sock_path) {
            Ok(listener) => listener,
            Err(e) => {
                warn_once(&format!("cannot bind {}: {e}", sock_path.display()));
                return Self { live: None };
            }
        };
        let (pretty, line) = render_snapshot(pid, JobCounts::default());
        let current = Arc::new(Mutex::new(line));
        if let Err(e) = write_snapshot(&json_path, &pretty) {
            warn_once(&format!("cannot write {}: {e}", json_path.display()));
            let _ = std::fs::remove_file(&sock_path);
            return Self { live: None };
        }
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread = match serve(listener, Arc::clone(&current), Arc::clone(&shutdown)) {
            Ok(thread) => thread,
            Err(e) => {
                warn_once(&format!("cannot serve {}: {e}", sock_path.display()));
                let _ = std::fs::remove_file(&json_path);
                let _ = std::fs::remove_file(&sock_path);
                return Self { live: None };
            }
        };
        Self {
            live: Some(Live {
                json_path,
                sock_path,
                current,
                shutdown,
                thread: Some(thread),
            }),
        }
    }

    /// Publish new counters: the file is rewritten and later socket
    /// connections serve the same snapshot. A disabled monitor ignores it.
    /// Unwired until the progress-wiring slice calls it from the merge
    /// path; the tests drive it meanwhile.
    #[allow(dead_code)]
    pub(crate) fn update(&self, counts: JobCounts) {
        let Some(live) = self.live.as_ref() else {
            return;
        };
        let (pretty, line) = render_snapshot(std::process::id(), counts);
        if write_snapshot(&live.json_path, &pretty).is_ok() {
            *live.current.lock().unwrap() = line;
        }
    }

    /// Stop serving and remove both files. `Drop` does the same, so an
    /// early return still cleans up; this only names the moment.
    /// Unwired outside the tests until a caller needs an explicit close.
    #[allow(dead_code)]
    pub(crate) fn close(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if let Some(live) = self.live.take() {
            live.shutdown();
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    use super::super::jobs::parse_json;

    fn scratch_run_dir(tag: &str) -> portage_util::TempDir {
        portage_util::TempDir::new_in(Path::new("/tmp/opencode"), tag)
    }

    fn read_line(sock: &Path) -> String {
        let stream = UnixStream::connect(sock).expect("the socket must accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        line
    }

    /// The socket serves the current snapshot, one JSON line per
    /// connection, and the file carries the same snapshot indented.
    #[test]
    fn sock_serves_one_snapshot_per_connection() {
        let dir = scratch_run_dir("monitor-sock");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir);
        assert!(
            monitor.live.is_some(),
            "a scratch run dir must enable the monitor"
        );
        let pid = std::process::id();
        let json_path = run_dir.join(format!("emerge-{pid}.json"));
        let sock_path = run_dir.join(format!("emerge-{pid}.sock"));
        monitor.update(JobCounts {
            running: 1,
            completed: 3,
            total: 5,
            failed: 0,
        });
        let file = std::fs::read_to_string(&json_path).unwrap();
        for _ in 0..2 {
            let line = read_line(&sock_path);
            assert!(
                line.ends_with('\n') && !line.trim_end().contains('\n'),
                "each connection gets exactly one line: {line:?}"
            );
            assert_eq!(
                parse_json(&line),
                parse_json(&file),
                "socket and file carry the same snapshot"
            );
        }
        let snapshot = parse_json(&file).expect("the served line must parse");
        assert!(
            snapshot.dumps().contains(&format!("\"emerge_pid\": {pid}")),
            "{file}"
        );
        assert!(snapshot.dumps().contains("\"running\": 1"), "{file}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(&run_dir).unwrap().permissions().mode() & 0o777;
            assert_eq!(dir_mode, 0o755, "the run dir stays world-readable");
            let file_mode = std::fs::metadata(&json_path).unwrap().permissions().mode() & 0o777;
            assert_eq!(file_mode, 0o644, "the status file stays world-readable");
        }
        monitor.update(JobCounts {
            running: 0,
            completed: 5,
            total: 5,
            failed: 0,
        });
        let later = read_line(&sock_path);
        let later_file = std::fs::read_to_string(&json_path).unwrap();
        assert_ne!(later_file, file, "an update must move the snapshot");
        assert_eq!(
            parse_json(&later),
            parse_json(&later_file),
            "file and socket stay in step"
        );
    }

    /// Closing removes both files, and starting over a stale socket (a
    /// previous crash's) replaces it instead of failing.
    #[test]
    fn sock_removed_at_close() {
        let dir = scratch_run_dir("monitor-close");
        let run_dir = dir.join("run/portage");
        std::fs::create_dir_all(&run_dir).unwrap();
        let pid = std::process::id();
        let json_path = run_dir.join(format!("emerge-{pid}.json"));
        let sock_path = run_dir.join(format!("emerge-{pid}.sock"));
        std::fs::write(&sock_path, "stale").expect("planting the stale socket");
        let monitor = Monitor::start(&run_dir);
        assert!(
            monitor.live.is_some(),
            "a stale socket must be replaced, not fatal"
        );
        let line = read_line(&sock_path);
        assert!(parse_json(&line).is_some(), "the replaced socket serves");
        monitor.close();
        assert!(!json_path.exists(), "close removes the status file");
        assert!(!sock_path.exists(), "close removes the socket");
    }

    /// An uncreatable run path disables publishing instead of failing the
    /// merge; updates on it are silent no-ops.
    #[test]
    fn unwritable_run_path_disables_once() {
        let dir = scratch_run_dir("monitor-unwritable");
        let blocker = dir.join("blocker");
        std::fs::write(&blocker, "not a directory").unwrap();
        let run_dir = blocker.join("run/portage");
        let monitor = Monitor::start(&run_dir);
        assert!(
            monitor.live.is_none(),
            "an uncreatable run dir disables the monitor"
        );
        monitor.update(JobCounts {
            running: 1,
            completed: 0,
            total: 1,
            failed: 0,
        });
        monitor.update(JobCounts::default());
    }

    /// The live shape without a merge: with the file gone, the reader
    /// still returns the socket row.
    #[test]
    fn jobs_reads_the_socket_row_while_the_file_is_missing() {
        let dir = scratch_run_dir("monitor-live");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir);
        assert!(
            monitor.live.is_some(),
            "a scratch run dir must enable the monitor"
        );
        monitor.update(JobCounts {
            running: 1,
            completed: 0,
            total: 2,
            failed: 0,
        });
        let pid = std::process::id();
        std::fs::remove_file(run_dir.join(format!("emerge-{pid}.json"))).unwrap();
        let snapshots = super::super::jobs::read_snapshots(dir.to_str().unwrap());
        assert_eq!(snapshots.len(), 1, "the socket row must survive the file");
        assert!(
            snapshots[0]
                .dumps()
                .contains(&format!("\"emerge_pid\": {pid}")),
            "{}",
            snapshots[0].dumps()
        );
    }
}
