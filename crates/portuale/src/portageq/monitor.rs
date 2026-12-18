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
    /// Epoch time the current phase or scheduler state was entered; `None`
    /// falls back to `start` in the snapshot.
    phase_start: Option<f64>,
    /// `PORTAGE_BUILDDIR` for this task, published once known.
    builddir: Option<String>,
    /// `PORTAGE_LOG_FILE` for this task, published once known.
    log_file: Option<String>,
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

const SCHEMA_VERSION: u32 = 3;

// Kept separate from Portage's EBUILD_PHASES because observability tracks
// scheduler states and fallback task kinds ("build", "merge"),
// includes "clean" (not an ebuild phase), omits merge phases and standalone
// actions, and places "nofetch" before "unpack".
// Portage: lib/_emerge/_observability.py, _PHASE_LIFECYCLE_ORDER
const PHASE_LIFECYCLE_ORDER: &[&str] = &[
    "build",
    "pretend",
    "clean",
    "setup",
    "nofetch",
    "unpack",
    "prepare",
    "configure",
    "compile",
    "test",
    "install",
    "package",
    "merge-wait",
    "merge",
];

fn phase_rank(phase: &str) -> usize {
    PHASE_LIFECYCLE_ORDER
        .iter()
        .position(|candidate| *candidate == phase)
        .unwrap_or(PHASE_LIFECYCLE_ORDER.len())
}

/// The row's effective phase label: phase, else kind, else "-".
fn task_phase_label(task: &Task) -> &str {
    if task.merge_wait {
        "merge-wait"
    } else if let Some(phase) = task.phase.as_deref() {
        phase
    } else if task.build_finished.is_some() {
        "merge"
    } else {
        "build"
    }
}

fn task_phase_start(task: &Task) -> Option<f64> {
    if task.merge_wait && task.build_finished.is_some() {
        task.build_finished
    } else {
        task.phase_start.or(Some(task.start))
    }
}

type TaskSortKey<'a> = (usize, bool, f64, &'a str, &'a str);

// Portage: lib/_emerge/_observability.py, _task_phase_sort_key
fn task_sort_key(task: &Task) -> TaskSortKey<'_> {
    let rank = phase_rank(task_phase_label(task));
    let phase_start = task_phase_start(task);
    (
        rank,
        phase_start.is_none(),
        phase_start.unwrap_or(0.0),
        task.info.cpv.as_str(),
        task.info.root.as_str(),
    )
}

fn compare_tasks(a: &Task, b: &Task) -> std::cmp::Ordering {
    let (rank_a, missing_a, start_a, cpv_a, root_a) = task_sort_key(a);
    let (rank_b, missing_b, start_b, cpv_b, root_b) = task_sort_key(b);
    rank_a
        .cmp(&rank_b)
        .then_with(|| missing_a.cmp(&missing_b))
        .then_with(|| start_a.total_cmp(&start_b))
        .then_with(|| cpv_a.cmp(cpv_b))
        .then_with(|| root_a.cmp(root_b))
}

/// The row one task contributes, in the snapshot schema.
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
    row.insert(
        "phase_start_time".to_string(),
        num(task_phase_start(task).unwrap_or(task.start)),
    );
    row.insert("root".to_string(), Json::Str(task.info.root.clone()));
    row.insert("start_time".to_string(), num(task.start));
    if let Some(builddir) = task.builddir.as_deref().filter(|d| !d.is_empty()) {
        row.insert("builddir".to_string(), Json::Str(builddir.to_string()));
    }
    if let Some(log_file) = task.log_file.as_deref().filter(|f| !f.is_empty()) {
        row.insert("log_file".to_string(), Json::Str(log_file.to_string()));
    }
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
    tasks.sort_by(|a, b| compare_tasks(a, b));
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
    snapshot.insert("schema".to_string(), Json::Num(SCHEMA_VERSION.to_string()));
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

/// `portage.data.portage_gid`: the host's `PORTAGE_GRPNAME` group (default
/// `portage`), 0 when that group is unknown.
// Portage: lib/portage/data.py, portage_gid
fn portage_gid() -> u32 {
    let name = std::env::var("PORTAGE_GRPNAME").unwrap_or_else(|_| "portage".to_string());
    crate::pretend::host_group_gid(&name).unwrap_or(0)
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
        self.change_if(|state| {
            edit(state);
            true
        });
    }

    /// Apply an edit that reports whether it changed anything; an unchanged
    /// state publishes nothing.
    fn change_if(&self, edit: impl FnOnce(&mut State) -> bool) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if !edit(&mut state) {
            return;
        }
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
            let now = now_f64();
            state.tasks.push(Task {
                info,
                phase: None,
                start: now,
                build_finished: None,
                merge_wait: false,
                phase_start: Some(now),
                builddir: None,
                log_file: None,
            });
        });
    }

    /// Report the task's build directory and build log once they are known.
    /// A later report updates the row; absent values leave either field
    /// omitted.
    fn task_paths(&self, cpv: &str, root: &str, builddir: Option<&str>, log_file: Option<&str>) {
        self.change_if(|state| {
            let Some(task) = state.tasks.iter_mut().find(|t| task_matches(t, cpv, root)) else {
                return false;
            };
            let mut changed = false;
            if let Some(builddir) = builddir.filter(|d| !d.is_empty())
                && task.builddir.as_deref() != Some(builddir)
            {
                task.builddir = Some(builddir.to_string());
                changed = true;
            }
            if let Some(log_file) = log_file.filter(|f| !f.is_empty())
                && task.log_file.as_deref() != Some(log_file)
            {
                task.log_file = Some(log_file.to_string());
                changed = true;
            }
            changed
        });
    }

    fn task_phase(&self, cpv: &str, phase: &str, root: &str) {
        self.change_if(|state| {
            let Some(task) = state.tasks.iter_mut().find(|t| task_matches(t, cpv, root)) else {
                return false;
            };
            // A post-build clean must not drag a visible package back to
            // early setup; clean is only accepted as the first phase after
            // task start or pretend.
            if phase == "clean" && !matches!(task.phase.as_deref(), None | Some("pretend")) {
                return false;
            }
            task.phase = Some(phase.to_string());
            task.phase_start = Some(now_f64());
            true
        });
    }

    /// The build is over: the row becomes the merge's, with no phase yet.
    fn task_built(&self, cpv: &str, root: &str) {
        self.change(|state| {
            if let Some(task) = state.tasks.iter_mut().find(|t| task_matches(t, cpv, root)) {
                let now = now_f64();
                task.build_finished = Some(now);
                task.phase = None;
                task.phase_start = Some(now);
            }
        });
    }

    fn task_waiting(&self, cpv: &str, waiting: bool, root: &str) {
        self.change(|state| {
            if let Some(task) = state.tasks.iter_mut().find(|t| task_matches(t, cpv, root)) {
                task.merge_wait = waiting;
                if !waiting {
                    // Leaving merge-wait starts the merge: restart the phase
                    // clock so the row sorts by when it left the queue.
                    task.phase_start = Some(now_f64());
                }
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

/// Report the task's `PORTAGE_BUILDDIR` and `PORTAGE_LOG_FILE` once the build
/// environment knows them.
pub(crate) fn task_paths(cpv: &str, root: &str, builddir: Option<&str>, log_file: Option<&str>) {
    with_active(|s| s.task_paths(cpv, root, builddir, log_file));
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
        // A bind leaves the socket at the umask's mode. Set permissions
        // before serving so no connection is accepted with the umask's
        // permissions. The portage group, not everyone: each connection
        // forces a republish past the rate limit.
        // Portage: lib/_emerge/_observability.py, _ensure_server
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut mode = 0o600;
            if std::os::unix::fs::chown(&sock_path, None, Some(portage_gid())).is_ok() {
                mode = 0o660;
            }
            let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(mode));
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

    fn num_field(t: &Json, key: &str) -> Option<f64> {
        match field(t, key) {
            Some(Json::Num(n)) => n.parse().ok(),
            _ => None,
        }
    }

    fn tasks_of(snapshot: &Json) -> Vec<Json> {
        match field(snapshot, "tasks") {
            Some(Json::Arr(tasks)) => tasks.clone(),
            _ => panic!("tasks must be an array"),
        }
    }

    fn read_snapshot(path: &Path) -> Json {
        parse_json(&std::fs::read_to_string(path).unwrap()).expect("snapshot is JSON")
    }

    fn test_task(
        cpv: &str,
        root: &str,
        phase: Option<&str>,
        start: f64,
        phase_start: Option<f64>,
    ) -> Task {
        let (category, pf) = cpv.rsplit_once('/').expect("cat/pkg-ver");
        Task {
            info: TaskStart {
                cpv: cpv.to_string(),
                category: category.to_string(),
                pf: pf.to_string(),
                root: root.to_string(),
                binary: false,
            },
            phase: phase.map(str::to_string),
            start,
            build_finished: None,
            merge_wait: false,
            phase_start,
            builddir: None,
            log_file: None,
        }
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

    /// A listener socket is readable by its owner and the portage group when
    /// the group chown succeeds, else owner-only; the run directory and the
    /// status file stay readable by another user.
    #[test]
    fn socket_mode_matches_its_portage_group_access() {
        let dir = scratch_run_dir("msockmode");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        assert!(
            monitor.live.is_some(),
            "a scratch run dir must enable the monitor"
        );
        let sock_path = run_dir.join(format!("emerge-{}.sock", std::process::id()));
        let gid = std::fs::metadata(&sock_path).unwrap().gid();
        let expected = if gid == portage_gid() { 0o660 } else { 0o600 };
        assert_eq!(mode_of(&sock_path), expected);
    }

    /// Members of the portage group may connect: the socket is group-owned
    /// by portage and mode 0660 whenever this process may chown it there.
    #[test]
    fn socket_is_open_to_the_portage_group() {
        let dir = scratch_run_dir("msockgroup");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        assert!(
            monitor.live.is_some(),
            "a scratch run dir must enable the monitor"
        );
        let sock_path = run_dir.join(format!("emerge-{}.sock", std::process::id()));
        let gid = portage_gid();
        let meta = std::fs::metadata(&sock_path).unwrap();
        if std::os::unix::fs::chown(&sock_path, None, Some(gid)).is_ok() {
            assert_eq!(meta.gid(), gid, "the socket belongs to the portage group");
            assert_eq!(mode_of(&sock_path), 0o660);
        } else {
            assert_eq!(mode_of(&sock_path), 0o600, "chown refused: owner-only");
        }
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
        let sock_path = run_dir.join(format!("emerge-{pid}.sock"));
        let expected = if std::fs::metadata(&sock_path).unwrap().gid() == portage_gid() {
            0o660
        } else {
            0o600
        };
        assert_eq!(mode_of(&sock_path), expected);
        monitor.close();
    }

    /// Only the socket may change group (to the portage group); the writer
    /// keeps ownership of the directory, status file and socket.
    #[test]
    fn only_the_socket_group_may_change() {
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
        for path in [run_dir.clone(), run_dir.join(format!("emerge-{pid}.json"))] {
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
        let sock_path = run_dir.join(format!("emerge-{pid}.sock"));
        let meta = std::fs::metadata(&sock_path).unwrap();
        assert_eq!(meta.uid(), euid, "the socket keeps the writer's uid");
        assert!(
            meta.gid() == egid || meta.gid() == portage_gid(),
            "the socket keeps the writer's gid or takes the portage group"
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
        let tasks_now = tasks_of(&snapshot());
        assert_eq!(tasks_now.len(), 2);
        assert_eq!(str_field(&tasks_now[0], "root"), Some("/"));
        assert_eq!(str_field(&tasks_now[0], "phase"), Some("compile"));
        assert_eq!(str_field(&tasks_now[1], "root"), Some("/prefix/"));
        assert_eq!(str_field(&tasks_now[1], "phase"), Some("install"));
        assert!(num_field(&tasks_now[0], "phase_start_time").is_some());
        let prefix_start =
            num_field(&tasks_now[1], "phase_start_time").expect("prefix phase start recorded");
        live.shared.task_built("dev-libs/foo-1.2", "/");
        live.shared.task_done("dev-libs/foo-1.2", "/");
        let tasks_now = tasks_of(&snapshot());
        assert_eq!(tasks_now.len(), 1, "finishing one root leaves the other");
        assert_eq!(str_field(&tasks_now[0], "root"), Some("/prefix/"));
        assert_eq!(str_field(&tasks_now[0], "phase"), Some("install"));
        assert_eq!(
            num_field(&tasks_now[0], "phase_start_time"),
            Some(prefix_start),
            "finishing the root row must not clear the prefix row's phase clock"
        );
    }

    /// Lifecycle order groups tasks by phase rank, with unknown phases last.
    #[test]
    fn task_phase_sort_key_follows_lifecycle_order() {
        let mut tasks = [
            test_task("cat/merge-1", "/", None, 1.0, Some(1.0)),
            test_task("cat/install-1", "/", Some("install"), 1.0, Some(1.0)),
            test_task("cat/compile-1", "/", Some("compile"), 1.0, Some(1.0)),
            test_task("cat/unknown-1", "/", Some("bogus"), 1.0, Some(1.0)),
            test_task("cat/setup-1", "/", Some("setup"), 1.0, Some(1.0)),
            test_task("cat/build-1", "/", None, 1.0, Some(1.0)),
        ];
        tasks[0].build_finished = Some(2.0);
        tasks[0].merge_wait = false;
        tasks.sort_by(compare_tasks);
        let labels: Vec<&str> = tasks.iter().map(task_phase_label).collect();
        assert_eq!(
            labels,
            vec!["build", "setup", "compile", "install", "merge", "bogus"]
        );
    }

    /// Within one phase, earlier phase entry sorts first.
    #[test]
    fn task_phase_sort_key_breaks_ties_by_phase_start() {
        let later = test_task("cat/a-1", "/", Some("compile"), 1.0, Some(200.0));
        let earlier = test_task("cat/z-1", "/", Some("compile"), 1.0, Some(100.0));
        let mut tasks = [later, earlier];
        tasks.sort_by(compare_tasks);
        assert_eq!(tasks[0].info.cpv, "cat/z-1");
        assert_eq!(tasks[1].info.cpv, "cat/a-1");
    }

    /// Missing phase clock falls back to start_time, then CPV and root break
    /// ties deterministically.
    #[test]
    fn task_phase_sort_key_falls_back_to_start_and_cpv_then_root() {
        let none_start = test_task("cat/z-1", "/", Some("compile"), 50.0, None);
        let explicit_later = test_task("cat/a-1", "/", Some("compile"), 1.0, Some(60.0));
        let mut tasks = [explicit_later, none_start];
        tasks.sort_by(compare_tasks);
        assert_eq!(tasks[0].info.cpv, "cat/z-1", "start_time is the fallback");

        let a = test_task("cat/a-1", "/", Some("compile"), 10.0, Some(10.0));
        let b = test_task("cat/b-1", "/", Some("compile"), 10.0, Some(10.0));
        let mut by_cpv = [b.clone(), a];
        by_cpv.sort_by(compare_tasks);
        assert_eq!(by_cpv[0].info.cpv, "cat/a-1");

        let b_prefix = test_task("cat/b-1", "/prefix/", Some("compile"), 10.0, Some(10.0));
        let mut by_root = [b_prefix, b];
        by_root.sort_by(compare_tasks);
        assert_eq!(by_root[0].info.root, "/");
    }

    /// A task waiting to merge records the build-finished time as its
    /// phase start, not the stale build phase clock.
    #[test]
    fn snapshot_merge_wait_phase_start_is_build_finished() {
        let mut task = test_task("cat/a-1", "/", None, 1.0, Some(5.0));
        task.build_finished = Some(12345.0);
        task.merge_wait = true;
        assert_eq!(task_phase_start(&task), Some(12345.0));
        let row = render_task(&task, 13000.0);
        assert_eq!(num_field(&row, "phase_start_time"), Some(12345.0));
        assert_eq!(str_field(&row, "phase"), Some("merge-wait"));
    }

    /// The snapshot records phase_start_time, moves it when a phase is
    /// entered, and resets it when leaving merge-wait.
    #[test]
    fn snapshot_phase_start_time_follows_phase_and_merge_wait() {
        let dir = scratch_run_dir("monitor-phase-start");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        let live = monitor.live.as_ref().expect("a scratch run dir enables it");
        let json_path = run_dir.join(format!("emerge-{}.json", std::process::id()));
        live.shared.task_started(TaskStart {
            cpv: "cat/a-1".into(),
            category: "cat".into(),
            pf: "a-1".into(),
            root: "/".into(),
            binary: false,
        });
        let started = tasks_of(&read_snapshot(&json_path));
        let start_time = num_field(&started[0], "start_time").unwrap();
        assert_eq!(num_field(&started[0], "phase_start_time"), Some(start_time));
        std::thread::sleep(Duration::from_millis(5));
        live.shared.task_phase("cat/a-1", "compile", "/");
        let compiling = tasks_of(&read_snapshot(&json_path));
        let compile_start = num_field(&compiling[0], "phase_start_time").unwrap();
        assert!(compile_start > start_time, "phase entry moves the clock");
        std::thread::sleep(Duration::from_millis(5));
        live.shared.task_built("cat/a-1", "/");
        live.shared.task_waiting("cat/a-1", true, "/");
        let waiting = tasks_of(&read_snapshot(&json_path));
        let build_finished = num_field(&waiting[0], "build_elapsed").unwrap();
        assert!(build_finished >= 0.0);
        let waiting_start = num_field(&waiting[0], "phase_start_time").unwrap();
        assert!(waiting_start >= compile_start);
        std::thread::sleep(Duration::from_millis(5));
        live.shared.task_waiting("cat/a-1", false, "/");
        let merging = tasks_of(&read_snapshot(&json_path));
        let merge_start = num_field(&merging[0], "phase_start_time").unwrap();
        assert!(
            merge_start > waiting_start,
            "leaving merge-wait restarts the phase clock"
        );
    }

    /// A post-build clean notification must not regress a visible package;
    /// clean is accepted only as the first phase after start or pretend.
    #[test]
    fn note_phase_ignores_post_build_clean() {
        let dir = scratch_run_dir("monitor-clean");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        let live = monitor.live.as_ref().expect("a scratch run dir enables it");
        let json_path = run_dir.join(format!("emerge-{}.json", std::process::id()));
        let start = |cpv: &str| {
            live.shared.task_started(TaskStart {
                cpv: cpv.into(),
                category: "cat".into(),
                pf: cpv.rsplit_once('/').unwrap().1.into(),
                root: "/".into(),
                binary: false,
            });
        };
        start("cat/a-1");
        live.shared.task_phase("cat/a-1", "clean", "/");
        assert_eq!(
            str_field(&tasks_of(&read_snapshot(&json_path))[0], "phase"),
            Some("clean")
        );
        live.shared.task_phase("cat/a-1", "pretend", "/");
        live.shared.task_phase("cat/a-1", "clean", "/");
        assert_eq!(
            str_field(&tasks_of(&read_snapshot(&json_path))[0], "phase"),
            Some("clean"),
            "clean after pretend is still accepted"
        );
        live.shared.task_phase("cat/a-1", "package", "/");
        live.shared.task_phase("cat/a-1", "clean", "/");
        assert_eq!(
            str_field(&tasks_of(&read_snapshot(&json_path))[0], "phase"),
            Some("package"),
            "post-build clean must not regress the phase"
        );
    }

    /// Finishing a build clears its phase; the row becomes the merge's.
    #[test]
    fn task_built_clears_the_build_phase() {
        let dir = scratch_run_dir("monitor-built");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        let live = monitor.live.as_ref().expect("a scratch run dir enables it");
        let json_path = run_dir.join(format!("emerge-{}.json", std::process::id()));
        live.shared.task_started(TaskStart {
            cpv: "cat/a-1".into(),
            category: "cat".into(),
            pf: "a-1".into(),
            root: "/".into(),
            binary: false,
        });
        live.shared.task_phase("cat/a-1", "install", "/");
        live.shared.task_built("cat/a-1", "/");
        let tasks = tasks_of(&read_snapshot(&json_path));
        assert_eq!(field(&tasks[0], "phase"), Some(&Json::Null));
        assert_eq!(str_field(&tasks[0], "kind"), Some("merge"));
    }

    /// A task reports its build directory and build log once known and omits
    /// each key while it has none; schema 3 advertises the builddir field.
    #[test]
    fn snapshot_includes_paths() {
        let dir = scratch_run_dir("monitor-builddir");
        let run_dir = dir.join("run/portage");
        let monitor = Monitor::start(&run_dir, false);
        let live = monitor.live.as_ref().expect("a scratch run dir enables it");
        let json_path = run_dir.join(format!("emerge-{}.json", std::process::id()));
        let start = |cpv: &str| {
            live.shared.task_started(TaskStart {
                cpv: cpv.into(),
                category: "dev-libs".into(),
                pf: cpv.rsplit_once('/').unwrap().1.into(),
                root: "/".into(),
                binary: false,
            });
        };
        start("dev-libs/foo-1.2");
        start("dev-libs/baz-1");
        let snap = read_snapshot(&json_path);
        assert_eq!(num_field(&snap, "schema"), Some(3.0));
        for task in tasks_of(&snap) {
            assert!(
                field(&task, "builddir").is_none(),
                "builddir is omitted before the task has one"
            );
            assert!(
                field(&task, "log_file").is_none(),
                "log_file is omitted before the task has one"
            );
        }
        live.shared.task_paths(
            "dev-libs/foo-1.2",
            "/",
            Some("/var/tmp/portage/dev-libs/foo-1.2"),
            Some("/var/log/portage/dev-libs:foo-1.2:20261206-120000.log"),
        );
        live.shared.task_paths("dev-libs/baz-1", "/", None, None);
        let tasks = tasks_of(&read_snapshot(&json_path));
        let foo = tasks
            .iter()
            .find(|t| str_field(t, "cpv") == Some("dev-libs/foo-1.2"))
            .unwrap();
        let baz = tasks
            .iter()
            .find(|t| str_field(t, "cpv") == Some("dev-libs/baz-1"))
            .unwrap();
        assert_eq!(
            str_field(foo, "builddir"),
            Some("/var/tmp/portage/dev-libs/foo-1.2")
        );
        assert_eq!(
            str_field(foo, "log_file"),
            Some("/var/log/portage/dev-libs:foo-1.2:20261206-120000.log")
        );
        assert!(
            field(baz, "builddir").is_none(),
            "no builddir stays omitted"
        );
        assert!(
            field(baz, "log_file").is_none(),
            "no log_file stays omitted"
        );
    }

    /// build_snapshot sorts tasks by lifecycle phase and phase entry time.
    #[test]
    fn build_snapshot_sorts_by_lifecycle_and_phase_entry() {
        let state = State {
            tasks: vec![
                test_task("cat/merge-1", "/", None, 1.0, Some(1.0)),
                test_task("cat/compile-late-1", "/", Some("compile"), 1.0, Some(200.0)),
                test_task("cat/setup-1", "/", Some("setup"), 1.0, Some(300.0)),
                test_task(
                    "cat/compile-early-1",
                    "/",
                    Some("compile"),
                    1.0,
                    Some(100.0),
                ),
                test_task("cat/install-1", "/", Some("install"), 1.0, Some(50.0)),
            ],
            ..State::default()
        };
        let mut state = state;
        state.tasks[0].build_finished = Some(2.0);
        let (pretty, _) = render_snapshot(7, &state);
        let snap = parse_json(&pretty).expect("snapshot renders JSON");
        let tasks = tasks_of(&snap);
        let order: Vec<&str> = tasks.iter().map(|t| str_field(t, "cpv").unwrap()).collect();
        assert_eq!(
            order,
            vec![
                "cat/setup-1",
                "cat/compile-early-1",
                "cat/compile-late-1",
                "cat/install-1",
                "cat/merge-1"
            ]
        );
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
