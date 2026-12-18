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

use portage_util::ProgressSnapshot;

use super::jobs::Json;

/// Counters for one published snapshot. The reader prints all four, so an
/// unwired counter stays 0 rather than vanishing from the schema.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct JobCounts {
    pub(crate) running: u64,
    pub(crate) completed: u64,
    pub(crate) total: u64,
    pub(crate) failed: u64,
    /// Builds finished whose merge waits for idle builders.
    pub(crate) merge_wait: u64,
}

/// What the scheduler knows about a package when its build starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskStart {
    pub(crate) cpv: String,
    pub(crate) category: String,
    pub(crate) pf: String,
    pub(crate) root: String,
    pub(crate) binary: bool,
}

/// One package in flight: its build, then its merge.
#[derive(Debug, Clone)]
struct Task {
    info: TaskStart,
    phase: Option<String>,
    start: f64,
    build_finished: Option<f64>,
    merge_wait: bool,
}

/// Everything one snapshot renders. `max_jobs` is `None` for an unlimited
/// `--jobs`, which the schema spells `true`.
#[derive(Debug, Default)]
struct State {
    counts: JobCounts,
    max_jobs: Option<u64>,
    tasks: Vec<Task>,
    /// The resolver's counters while it runs; absent once resolution ends.
    resolve: Option<ProgressSnapshot>,
}

/// Seconds since the epoch.
fn now_f64() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

fn num(value: f64) -> Json {
    Json::Num(format!("{value}"))
}

/// The row one task contributes, in Portage's schema 1.
// Portage: lib/_emerge/_observability.py, build_snapshot
fn render_task(task: &Task, now: f64) -> Json {
    let merging = task.build_finished.is_some();
    let build_elapsed = task.build_finished.unwrap_or(now) - task.start;
    let elapsed = if task.merge_wait {
        build_elapsed
    } else {
        now - task.start
    };
    let mut row = BTreeMap::new();
    row.insert("binary".to_string(), Json::Bool(task.info.binary));
    row.insert("build_elapsed".to_string(), num(build_elapsed));
    row.insert(
        "category".to_string(),
        Json::Str(task.info.category.clone()),
    );
    row.insert("cpv".to_string(), Json::Str(task.info.cpv.clone()));
    row.insert("elapsed".to_string(), num(elapsed));
    row.insert(
        "kind".to_string(),
        Json::Str(if merging { "merge" } else { "build" }.to_string()),
    );
    row.insert("merge_wait".to_string(), Json::Bool(task.merge_wait));
    row.insert("operation".to_string(), Json::Str("merge".to_string()));
    row.insert("pf".to_string(), Json::Str(task.info.pf.clone()));
    row.insert("pid".to_string(), Json::Null);
    let phase = if task.merge_wait {
        Some("merge-wait".to_string())
    } else {
        task.phase.clone()
    };
    row.insert("phase".to_string(), phase.map_or(Json::Null, Json::Str));
    row.insert("root".to_string(), Json::Str(task.info.root.clone()));
    row.insert("start_time".to_string(), num(task.start));
    Json::Obj(row)
}

/// One snapshot in the reader's schema: same keys and the same
/// `json.dumps(sort_keys=True)` rendering the reader parses back.
fn render_snapshot(pid: u32, state: &State) -> (String, String) {
    let now = now_f64();
    let counts = state.counts;
    let mut jobs = BTreeMap::new();
    jobs.insert(
        "completed".to_string(),
        Json::Num(counts.completed.to_string()),
    );
    jobs.insert("failed".to_string(), Json::Num(counts.failed.to_string()));
    jobs.insert(
        "max".to_string(),
        state
            .max_jobs
            .map_or(Json::Bool(true), |n| Json::Num(n.to_string())),
    );
    jobs.insert(
        "merge_wait".to_string(),
        Json::Num(counts.merge_wait.to_string()),
    );
    // Merges run inline right behind their build, so no merge queue builds
    // up (the merge-wait queue is counted by `merge_wait`).
    jobs.insert("merges_pending".to_string(), Json::Num("0".to_string()));
    jobs.insert("running".to_string(), Json::Num(counts.running.to_string()));
    jobs.insert("total".to_string(), Json::Num(counts.total.to_string()));
    let mut tasks: Vec<&Task> = state.tasks.iter().collect();
    tasks.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut snapshot = BTreeMap::new();
    snapshot.insert("emerge_pid".to_string(), Json::Num(pid.to_string()));
    snapshot.insert("jobs".to_string(), Json::Obj(jobs));
    // Additive schema key: a merge snapshot has no resolver counters and stays
    // byte-identical to the earlier schema.
    if let Some(resolve) = state.resolve {
        let mut object = BTreeMap::new();
        object.insert("deps".to_string(), Json::Num(resolve.deps.to_string()));
        object.insert(
            "max_restarts".to_string(),
            Json::Num(resolve.max_restarts.to_string()),
        );
        object.insert("nodes".to_string(), Json::Num(resolve.nodes.to_string()));
        object.insert(
            "phase".to_string(),
            Json::Str(resolve.phase.as_str().to_string()),
        );
        object.insert(
            "restarts".to_string(),
            Json::Num(resolve.restarts.to_string()),
        );
        snapshot.insert("resolve".to_string(), Json::Obj(object));
    }
    snapshot.insert("schema".to_string(), Json::Num("1".to_string()));
    snapshot.insert(
        "tasks".to_string(),
        Json::Arr(tasks.into_iter().map(|t| render_task(t, now)).collect()),
    );
    snapshot.insert("timestamp".to_string(), num(now));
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
    super::jobs::status_dir(&std::env::var("EPREFIX").unwrap_or_default())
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
    shared: Arc<Shared>,
    sock_path: PathBuf,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// What a publish needs: the state, the file to rewrite and the line the
/// socket serves. Shared with the process-wide handle the scheduler and the
/// phase runner report to.
struct Shared {
    json_path: PathBuf,
    current: Arc<Mutex<String>>,
    state: Mutex<State>,
}

impl Shared {
    /// Change the state, then rewrite the file and the socket line from it.
    fn change(&self, edit: impl FnOnce(&mut State)) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        edit(&mut state);
        let (pretty, line) = render_snapshot(std::process::id(), &state);
        if write_snapshot(&self.json_path, &pretty).is_ok() {
            *self.current.lock().unwrap_or_else(|p| p.into_inner()) = line;
        }
    }

    fn task_started(&self, info: TaskStart) {
        self.change(|state| {
            state
                .tasks
                .retain(|t| !task_matches(t, &info.cpv, &info.root));
            state.tasks.push(Task {
                info,
                phase: None,
                start: now_f64(),
                build_finished: None,
                merge_wait: false,
            });
        });
    }

    fn task_phase(&self, cpv: &str, phase: &str, root: &str) {
        self.change(|state| {
            if let Some(task) = state.tasks.iter_mut().find(|t| task_matches(t, cpv, root)) {
                task.phase = Some(phase.to_string());
            }
        });
    }

    /// The build is over: the row becomes the merge's, with no phase yet.
    fn task_built(&self, cpv: &str, root: &str) {
        self.change(|state| {
            if let Some(task) = state.tasks.iter_mut().find(|t| task_matches(t, cpv, root)) {
                task.build_finished = Some(now_f64());
                task.phase = None;
            }
        });
    }

    fn task_waiting(&self, cpv: &str, waiting: bool, root: &str) {
        self.change(|state| {
            if let Some(task) = state.tasks.iter_mut().find(|t| task_matches(t, cpv, root)) {
                task.merge_wait = waiting;
            }
        });
    }

    fn task_done(&self, cpv: &str, root: &str) {
        self.change(|state| {
            state.tasks.retain(|t| !task_matches(t, cpv, root));
        });
    }
}

/// Tasks are keyed by package and root: the same CPV can build for more than
/// one ROOT at once.
// Portage: lib/_emerge/_observability.py, _pkg_key
fn task_matches(task: &Task, cpv: &str, root: &str) -> bool {
    task.info.cpv == cpv && task.info.root == root
}

/// Held by a test for as long as it relies on being the process-wide monitor:
/// two such tests at once would receive each other's reports.
#[cfg(test)]
pub(crate) static TEST_ACTIVE: Mutex<()> = Mutex::new(());

/// The monitor of this process, while one runs. The scheduler and the
/// phase runner report here without carrying a handle through their
/// signatures; with no monitor every report is a no-op.
static ACTIVE: Mutex<Option<Arc<Shared>>> = Mutex::new(None);

fn with_active(report: impl FnOnce(&Shared)) {
    let active = ACTIVE.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(shared) = active {
        report(&shared);
    }
}

/// A package's build starts.
pub(crate) fn task_started(info: TaskStart) {
    with_active(|s| s.task_started(info));
}

/// The package's build moved into `phase`.
pub(crate) fn task_phase(cpv: &str, phase: &str, root: &str) {
    with_active(|s| s.task_phase(cpv, phase, root));
}

/// The package's build finished; its merge is next.
pub(crate) fn task_built(cpv: &str, root: &str) {
    with_active(|s| s.task_built(cpv, root));
}

/// The built package entered or left the merge-wait queue.
pub(crate) fn task_waiting(cpv: &str, waiting: bool, root: &str) {
    with_active(|s| s.task_waiting(cpv, waiting, root));
}

/// The package merged or failed: it is no longer in flight.
pub(crate) fn task_done(cpv: &str, root: &str) {
    with_active(|s| s.task_done(cpv, root));
}

/// The `jobs` counters moved.
pub(crate) fn counts_changed(counts: JobCounts) {
    with_active(|s| s.change(|state| state.counts = counts));
}

/// The `--jobs` limit of this run (`None` for an unlimited one).
pub(crate) fn set_max_jobs(max: Option<u64>) {
    with_active(|s| s.change(|state| state.max_jobs = max));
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
        let _ = std::fs::remove_file(&self.shared.json_path);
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
        Self::start_when(&features)
    }

    /// The same, for a run that has no `MergeOptions` (`--fetchonly`): the
    /// resolved config's `FEATURES`, else the process environment.
    pub(crate) fn start_for_config(config: &portage_profile::Config) -> Self {
        let features = config
            .resolved_incremental("FEATURES")
            .map(|tokens| tokens.join(" "))
            .unwrap_or_else(|| std::env::var("FEATURES").unwrap_or_default());
        Self::start_when(&features)
    }

    /// A monitor under `run_dir` that is also the process-wide one, for the
    /// tests of the callers that report to it.
    #[cfg(test)]
    pub(crate) fn start_registered_for_test(run_dir: &Path) -> Self {
        let monitor = Self::start(run_dir, false);
        if let Some(live) = monitor.live.as_ref() {
            *ACTIVE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::clone(&live.shared));
        }
        monitor
    }

    fn start_when(features: &str) -> Self {
        if !features.split_whitespace().any(|t| t == "observability") {
            return Self { live: None };
        }
        let monitor = Self::start(&run_dir(), false);
        if let Some(live) = monitor.live.as_ref() {
            *ACTIVE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::clone(&live.shared));
        }
        monitor
    }

    /// Publish under `run_dir` as `emerge-<pid>.json` + `.sock` for this
    /// process. Any failure (an uncreatable directory, an unbindable
    /// socket) warns once and returns a disabled monitor; every `update`
    /// on it is a silent no-op. `quiet` suppresses that warning; it never
    /// registers the process-wide handle, which only [`Self::start_when`]
    /// does for the merge path.
    pub(crate) fn start(run_dir: &Path, quiet: bool) -> Self {
        let warn = |detail: String| {
            if !quiet {
                warn_once(&detail);
            }
        };
        let pid = std::process::id();
        if let Err(e) = std::fs::create_dir_all(run_dir) {
            warn(format!("cannot create {}: {e}", run_dir.display()));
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
                warn(format!("cannot bind {}: {e}", sock_path.display()));
                return Self { live: None };
            }
        };
        // A bind leaves the socket at the umask's mode; only its owner needs
        // to connect, so narrow it before the server accepts anything.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
        }
        // One job at a time until a scheduler says otherwise.
        let state = State {
            max_jobs: Some(1),
            ..State::default()
        };
        let (pretty, line) = render_snapshot(pid, &state);
        let current = Arc::new(Mutex::new(line));
        if let Err(e) = write_snapshot(&json_path, &pretty) {
            warn(format!("cannot write {}: {e}", json_path.display()));
            let _ = std::fs::remove_file(&sock_path);
            return Self { live: None };
        }
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread = match serve(listener, Arc::clone(&current), Arc::clone(&shutdown)) {
            Ok(thread) => thread,
            Err(e) => {
                warn(format!("cannot serve {}: {e}", sock_path.display()));
                let _ = std::fs::remove_file(&json_path);
                let _ = std::fs::remove_file(&sock_path);
                return Self { live: None };
            }
        };
        Self {
            live: Some(Live {
                shared: Arc::new(Shared {
                    json_path,
                    current,
                    state: Mutex::new(state),
                }),
                sock_path,
                shutdown,
                thread: Some(thread),
            }),
        }
    }

    /// Publish new counters: the file is rewritten and later socket
    /// connections serve the same snapshot. A disabled monitor ignores it.
    #[cfg(test)]
    pub(crate) fn update(&self, counts: JobCounts) {
        if let Some(live) = self.live.as_ref() {
            live.shared.change(|state| state.counts = counts);
        }
    }

    /// Publish the resolver's counters while it runs. Only the resolve-time
    /// monitor calls this; a merge snapshot keeps no `resolve` key.
    fn publish_resolve(&self, snapshot: ProgressSnapshot) {
        if let Some(live) = self.live.as_ref() {
            live.shared.change(|state| state.resolve = Some(snapshot));
        }
    }

    /// Stop serving and remove both files. `Drop` does the same, so an
    /// early return still cleans up; this only names the moment.
    #[cfg(test)]
    pub(crate) fn close(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        if let Some(live) = self.live.take() {
            let mut active = ACTIVE.lock().unwrap_or_else(|p| p.into_inner());
            if active
                .as_ref()
                .is_some_and(|a| Arc::ptr_eq(a, &live.shared))
            {
                *active = None;
            }
            drop(active);
            live.shutdown();
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The monitor a run publishes through while it resolves. It wraps a quietly
/// started [`Monitor`] and closes before the merge's own monitor takes the
/// same pid-qualified names.
pub(crate) struct ResolveMonitor {
    inner: Mutex<Option<Monitor>>,
}

/// The process's resolve monitor while one runs, so the progress timer can
/// publish through it without carrying a handle through its signature. A
/// weak handle: dropping the caller's `Arc` still lets `Monitor::drop` clean
/// up if nobody closed it.
static RESOLVE_ACTIVE: Mutex<Option<std::sync::Weak<ResolveMonitor>>> = Mutex::new(None);

impl ResolveMonitor {
    /// `None` without `observability`; `None`, silently, when the run
    /// directory is unusable.
    pub(crate) fn start(config: &portage_profile::Config) -> Option<Arc<Self>> {
        let features = config
            .resolved_incremental("FEATURES")
            .map(|tokens| tokens.join(" "))
            .unwrap_or_else(|| std::env::var("FEATURES").unwrap_or_default());
        let monitor = Self::start_when(&features, &run_dir())?;
        *RESOLVE_ACTIVE.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::downgrade(&monitor));
        Some(monitor)
    }

    /// The resolve monitor of this process, while its owner keeps it alive.
    pub(crate) fn active() -> Option<Arc<Self>> {
        RESOLVE_ACTIVE
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
    }

    /// A resolve monitor under `run_dir`, for the timer's tests.
    #[cfg(test)]
    pub(crate) fn start_for_test(run_dir: &Path) -> Arc<Self> {
        Self::start_when("observability", run_dir)
            .expect("a scratch run dir enables the resolve monitor")
    }

    fn start_when(features: &str, run_dir: &Path) -> Option<Arc<Self>> {
        if !features.split_whitespace().any(|t| t == "observability") {
            return None;
        }
        let monitor = Monitor::start(run_dir, true);
        // A disabled monitor already warned or stayed silent; either way there
        // is nothing to publish and no files to clean up.
        monitor.live.as_ref()?;
        Some(Arc::new(Self {
            inner: Mutex::new(Some(monitor)),
        }))
    }

    /// Publish the resolver's counters in the snapshot.
    pub(crate) fn update(&self, snapshot: ProgressSnapshot) {
        let guard = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(monitor) = guard.as_ref() {
            monitor.publish_resolve(snapshot);
        }
    }

    /// Stop serving and remove both files. A second call is a no-op.
    pub(crate) fn close(&self) {
        let monitor = self.inner.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(mut monitor) = monitor {
            monitor.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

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
        let monitor = Monitor::start(&run_dir, false);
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
            ..JobCounts::default()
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
            ..JobCounts::default()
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

    fn mode_of(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// A listener socket is owner-only, as Portage leaves it; the run
    /// directory and the status file stay readable by another user.
    #[test]
    fn socket_mode_is_0600() {
        let dir = scratch_run_dir("msockmode");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        assert!(
            monitor.live.is_some(),
            "a scratch run dir must enable the monitor"
        );
        let sock_path = run_dir.join(format!("emerge-{}.sock", std::process::id()));
        assert_eq!(mode_of(&sock_path), 0o600);
    }

    /// The status file and its directory keep the modes the reader
    /// depends on.
    #[test]
    fn json_mode_is_0644_and_dir_0755() {
        let dir = scratch_run_dir("mfilemodes");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        assert!(
            monitor.live.is_some(),
            "a scratch run dir must enable the monitor"
        );
        let json_path = run_dir.join(format!("emerge-{}.json", std::process::id()));
        assert_eq!(mode_of(&run_dir), 0o755);
        assert_eq!(mode_of(&json_path), 0o644);
    }

    /// The resolve-time monitor creates its files with the same modes as
    /// the merge monitor.
    #[test]
    fn resolve_monitor_uses_the_same_modes() {
        let dir = scratch_run_dir("rmodes");
        let run_dir = dir.join("run/portage");
        let monitor = ResolveMonitor::start_when("observability", &run_dir)
            .expect("a scratch run dir enables the resolve monitor");
        let pid = std::process::id();
        assert_eq!(mode_of(&run_dir), 0o755);
        assert_eq!(mode_of(&run_dir.join(format!("emerge-{pid}.json"))), 0o644);
        assert_eq!(mode_of(&run_dir.join(format!("emerge-{pid}.sock"))), 0o600);
        monitor.close();
    }

    /// The writer never changes owners: the files belong to the process
    /// that runs the monitor.
    #[test]
    fn no_owner_is_changed() {
        let dir = scratch_run_dir("mowner");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        assert!(
            monitor.live.is_some(),
            "a scratch run dir must enable the monitor"
        );
        let pid = std::process::id();
        // SAFETY: `geteuid` and `getegid` have no preconditions.
        let euid = unsafe { libc::geteuid() };
        // SAFETY: as above.
        let egid = unsafe { libc::getegid() };
        let paths = [
            run_dir.clone(),
            run_dir.join(format!("emerge-{pid}.json")),
            run_dir.join(format!("emerge-{pid}.sock")),
        ];
        for path in paths {
            let meta = std::fs::metadata(&path).unwrap();
            assert_eq!(
                meta.uid(),
                euid,
                "{} keeps the writer's uid",
                path.display()
            );
            assert_eq!(
                meta.gid(),
                egid,
                "{} keeps the writer's gid",
                path.display()
            );
        }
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
        let monitor = Monitor::start(&run_dir, false);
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
        let monitor = Monitor::start(&run_dir, false);
        assert!(
            monitor.live.is_none(),
            "an uncreatable run dir disables the monitor"
        );
        monitor.update(JobCounts {
            running: 1,
            completed: 0,
            total: 1,
            failed: 0,
            ..JobCounts::default()
        });
        monitor.update(JobCounts::default());
    }

    /// The live shape without a merge: with the file gone, the reader
    /// still returns the socket row.
    #[test]
    fn jobs_reads_the_socket_row_while_the_file_is_missing() {
        let dir = scratch_run_dir("monitor-live");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        assert!(
            monitor.live.is_some(),
            "a scratch run dir must enable the monitor"
        );
        monitor.update(JobCounts {
            running: 1,
            completed: 0,
            total: 2,
            failed: 0,
            ..JobCounts::default()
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

    /// A package's row follows its life: a build with the phase it is in,
    /// then a merge (waiting, when the queue holds it), then gone. The
    /// counters ride in the same snapshot.
    #[test]
    fn a_task_row_follows_build_then_merge_then_goes() {
        let dir = scratch_run_dir("monitor-task");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        let live = monitor.live.as_ref().expect("a scratch run dir enables it");
        let json_path = run_dir.join(format!("emerge-{}.json", std::process::id()));
        let snapshot = || parse_json(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        let text = || snapshot().dumps();
        live.shared.task_started(TaskStart {
            cpv: "dev-libs/a-1".into(),
            category: "dev-libs".into(),
            pf: "a-1".into(),
            root: "/".into(),
            binary: false,
        });
        live.shared.task_phase("dev-libs/a-1", "compile", "/");
        let building = text();
        assert!(building.contains("\"kind\": \"build\""), "{building}");
        assert!(building.contains("\"phase\": \"compile\""), "{building}");
        assert!(building.contains("\"pf\": \"a-1\""), "{building}");
        live.shared.task_built("dev-libs/a-1", "/");
        let built = text();
        assert!(built.contains("\"kind\": \"merge\""), "{built}");
        live.shared.task_waiting("dev-libs/a-1", true, "/");
        let waiting = text();
        assert!(waiting.contains("\"phase\": \"merge-wait\""), "{waiting}");
        assert!(waiting.contains("\"merge_wait\": true"), "{waiting}");
        live.shared.task_done("dev-libs/a-1", "/");
        assert!(text().contains("\"tasks\": []"), "{}", text());
    }

    /// The same CPV built for two roots has two independent rows: phase and
    /// build-time updates for one never touch the other, and finishing one
    /// leaves the other in flight.
    #[test]
    fn same_cpv_in_two_roots_keeps_two_independent_tasks() {
        let dir = scratch_run_dir("monitor-multiroot");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        let live = monitor.live.as_ref().expect("a scratch run dir enables it");
        let json_path = run_dir.join(format!("emerge-{}.json", std::process::id()));
        let snapshot = || parse_json(&std::fs::read_to_string(&json_path).unwrap()).unwrap();
        let task = |root: &str| TaskStart {
            cpv: "dev-libs/foo-1.2".into(),
            category: "dev-libs".into(),
            pf: "foo-1.2".into(),
            root: root.into(),
            binary: false,
        };
        live.shared.task_started(task("/"));
        live.shared.task_started(task("/prefix/"));
        assert!(
            snapshot().dumps().contains("\"root\": \"/prefix/\""),
            "both roots keep a row"
        );
        live.shared.task_phase("dev-libs/foo-1.2", "compile", "/");
        live.shared
            .task_phase("dev-libs/foo-1.2", "install", "/prefix/");
        fn field<'a>(v: &'a Json, key: &str) -> Option<&'a Json> {
            match v {
                Json::Obj(map) => map.get(key),
                _ => None,
            }
        }
        fn str_field<'a>(t: &'a Json, key: &str) -> Option<&'a str> {
            match field(t, key) {
                Some(Json::Str(s)) => Some(s.as_str()),
                _ => None,
            }
        }
        let tasks = |snap: &Json| match field(snap, "tasks") {
            Some(Json::Arr(tasks)) => tasks.clone(),
            _ => panic!("tasks must be an array"),
        };
        let tasks_now = tasks(&snapshot());
        let phase_for = |root: &str| {
            tasks_now
                .iter()
                .find(|t| str_field(t, "root") == Some(root))
                .and_then(|t| str_field(t, "phase"))
                .map(str::to_string)
        };
        assert_eq!(phase_for("/").as_deref(), Some("compile"));
        assert_eq!(phase_for("/prefix/").as_deref(), Some("install"));
        live.shared.task_built("dev-libs/foo-1.2", "/");
        live.shared.task_done("dev-libs/foo-1.2", "/");
        let tasks_now = tasks(&snapshot());
        assert_eq!(tasks_now.len(), 1, "finishing one root leaves the other");
        assert_eq!(str_field(&tasks_now[0], "root"), Some("/prefix/"));
        assert_eq!(str_field(&tasks_now[0], "phase"), Some("install"));
    }

    /// With no `EPREFIX` the status directory is `/run/portage`, never a
    /// path relative to the working directory (the monitor creates and
    /// removes files there). Source: the charter's rule that a run must not
    /// write outside the tree it manages.
    #[test]
    fn empty_eprefix_gives_an_absolute_status_dir() {
        use super::super::jobs::status_dir;
        assert_eq!(status_dir(""), Path::new("/run/portage"));
        assert_eq!(status_dir("/"), Path::new("/run/portage"));
        assert_eq!(status_dir("/p/"), Path::new("/p/run/portage"));
    }

    fn resolve_snapshot() -> ProgressSnapshot {
        ProgressSnapshot {
            phase: portage_util::Phase::Resolve,
            nodes: 1240,
            deps: 3870,
            restarts: 2,
            max_restarts: 20,
        }
    }

    /// The `resolve` object is additive: present only while resolving, and
    /// its absence leaves every other key byte-identical.
    #[test]
    fn resolve_object_rendered_only_while_resolving() {
        let state = State {
            resolve: Some(resolve_snapshot()),
            ..State::default()
        };
        let (pretty, line) = render_snapshot(7, &state);
        let expected_pretty = concat!(
            "  \"resolve\": {\n",
            "    \"deps\": 3870,\n",
            "    \"max_restarts\": 20,\n",
            "    \"nodes\": 1240,\n",
            "    \"phase\": \"resolve\",\n",
            "    \"restarts\": 2\n",
            "  },\n",
        );
        assert!(pretty.contains(expected_pretty), "{pretty}");
        let expected_line = concat!(
            "  \"resolve\": {",
            "    \"deps\": 3870,",
            "    \"max_restarts\": 20,",
            "    \"nodes\": 1240,",
            "    \"phase\": \"resolve\",",
            "    \"restarts\": 2",
            "  },",
        );
        assert!(line.contains(expected_line), "{line}");

        let (plain, plain_line) = render_snapshot(7, &State::default());
        assert!(!plain.contains("\"resolve\""), "{plain}");
        assert!(!plain_line.contains("\"resolve\""), "{plain_line}");
        let keys = |text: &str| match parse_json(text).expect("the snapshot renders JSON") {
            Json::Obj(map) => map.keys().cloned().collect::<Vec<_>>(),
            other => panic!("the snapshot is an object: {other:?}"),
        };
        assert_eq!(
            keys(&plain),
            ["emerge_pid", "jobs", "schema", "tasks", "timestamp", "type"]
        );
        // The clock moves between renders; every other value must match.
        let rest = |text: &str| match parse_json(text).expect("the snapshot renders JSON") {
            Json::Obj(mut map) => {
                map.remove("timestamp");
                map.remove("resolve");
                Json::Obj(map)
            }
            other => panic!("the snapshot is an object: {other:?}"),
        };
        assert_eq!(
            rest(&pretty),
            rest(&plain),
            "adding the resolve key must leave the rest unchanged"
        );
    }

    /// A stale socket left by a crashed run with this pid is replaced.
    #[test]
    fn resolve_monitor_rebinds_a_stale_socket() {
        let dir = scratch_run_dir("rrebind");
        let run_dir = dir.join("run/portage");
        std::fs::create_dir_all(&run_dir).unwrap();
        let sock_path = run_dir.join(format!("emerge-{}.sock", std::process::id()));
        std::fs::write(&sock_path, "stale").expect("planting the stale socket");
        let monitor = ResolveMonitor::start_when("observability", &run_dir)
            .expect("a stale socket must be replaced, not fatal");
        let line = read_line(&sock_path);
        assert!(parse_json(&line).is_some(), "the replaced socket serves");
        monitor.close();
    }

    /// The resolve monitor's files are gone before the merge monitor binds
    /// the same names.
    #[test]
    fn resolve_monitor_closes_before_merge_monitor_starts() {
        let dir = scratch_run_dir("rmerge");
        let run_dir = dir.join("run/portage");
        let monitor = ResolveMonitor::start_when("observability", &run_dir)
            .expect("a scratch run dir enables the resolve monitor");
        monitor.update(resolve_snapshot());
        let pid = std::process::id();
        let json_path = run_dir.join(format!("emerge-{pid}.json"));
        let sock_path = run_dir.join(format!("emerge-{pid}.sock"));
        assert!(json_path.exists(), "the resolve monitor publishes");
        monitor.close();
        assert!(!json_path.exists(), "close removes the status file");
        assert!(!sock_path.exists(), "close removes the socket");

        let merge = Monitor::start(&run_dir, false);
        assert!(
            merge.live.is_some(),
            "the merge monitor binds the freed name"
        );
        let line = read_line(&sock_path);
        let snapshot = parse_json(&line).expect("the merge monitor serves");
        let Json::Obj(map) = &snapshot else {
            panic!("the merge snapshot is an object: {snapshot:?}");
        };
        assert!(
            !map.contains_key("resolve"),
            "a merge snapshot has no resolve key"
        );
        merge.close();
    }

    const WARN_CHILD_ENV: &str = "PORTUALE_MONITOR_WARN_CHILD";

    /// A quiet start is silent even when the run dir is unusable; the loud
    /// path keeps today's single warning. `warn_once` is process-global, so
    /// each half runs in its own child.
    #[test]
    fn quiet_start_prints_nothing_on_an_unwritable_dir() {
        if let Ok(mode) = std::env::var(WARN_CHILD_ENV) {
            let dir = scratch_run_dir(&format!("mwarn-{mode}"));
            let blocker = dir.join("blocker");
            std::fs::write(&blocker, "not a directory").unwrap();
            let run_dir = blocker.join("run/portage");
            let monitor = Monitor::start(&run_dir, mode == "quiet");
            assert!(
                monitor.live.is_none(),
                "an uncreatable run dir disables the monitor"
            );
            return;
        }
        let run = |mode: &str| {
            std::process::Command::new(std::env::current_exe().expect("current test exe"))
                .args([
                    "--exact",
                    "portageq::monitor::tests::quiet_start_prints_nothing_on_an_unwritable_dir",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(WARN_CHILD_ENV, mode)
                .output()
                .expect("the warn child spawns")
        };
        let quiet = run("quiet");
        assert!(
            quiet.status.success(),
            "the quiet child failed: {}",
            String::from_utf8_lossy(&quiet.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&quiet.stderr),
            "",
            "the quiet start must print nothing"
        );
        let loud = run("loud");
        assert!(
            loud.status.success(),
            "the loud child failed: {}",
            String::from_utf8_lossy(&loud.stderr)
        );
        let err = String::from_utf8_lossy(&loud.stderr);
        let warnings: Vec<&str> = err
            .lines()
            .filter(|line| line.contains("observability disabled"))
            .collect();
        assert_eq!(warnings.len(), 1, "the loud path warns once: {err:?}");
    }
}
