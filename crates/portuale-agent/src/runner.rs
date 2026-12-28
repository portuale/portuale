//! The FIFO job runner: one job at a time, each in its own PTY.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use portuale_agent_proto::{
    JobEvent, JobId, JobInfo, JobState, LogRequest, LogResponse, RunRequest,
};
use rustix::io::Errno;
use rustix::process::{Pid, PidfdFlags, Signal, kill_process_group, pidfd_open};
use tokio::sync::mpsc::{self, Receiver, Sender, error::TrySendError};

use crate::emulator::Emulator;
use crate::error::{Error, Result};
use crate::events::{Publishers, Subscription};
use crate::ids::{new_job_id, now_ms};
use crate::lines;
use crate::log;
use crate::meta::{self, JobMeta, JobStatus, Resize};
use crate::notify;
use crate::options;
use crate::pty;
use crate::retention::{self, Retention};
use crate::views::Views;

/// The interrupt character a terminal sends for `^C`, written to the running
/// job's master.
const INTERRUPT: u8 = 0x03;

/// How long `cancel` and `kill` wait for a new job's command to take over the
/// terminal.
const START_DEADLINE: Duration = Duration::from_secs(5);

/// How long an input write waits for a full terminal buffer to drain.
const INPUT_DEADLINE: Duration = Duration::from_secs(1);

/// The exit status a shell conventionally uses for a command stopped by
/// `SIGINT`.
const CANCELLED_EXIT: i32 = 128 + libc::SIGINT;

/// The terminal the agent gives every job, whatever the agent's own is.
const FORCED_TERM: &str = "xterm-256color";

/// How long the output pump waits between empty reads.
const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// How long the pump keeps reading after the wrapper exits and the master goes
/// quiet, so buffered output is kept.
const IDLE_GRACE: Duration = Duration::from_millis(100);

/// The longest the pump keeps draining after the wrapper exits, even if a
/// leaked descriptor keeps producing output.
const DRAIN_CAP: Duration = Duration::from_millis(500);

/// The longest a job's end waits for its last event lines, because a process
/// the job left behind keeps the event pipe open.
const EVENT_GRACE: Duration = Duration::from_secs(2);

/// How long a reattached job waits for its wrapper's `status.json` after the
/// PTY closes, so a wrapper still writing it is not mistaken for a crash.
const STATUS_GRACE: Duration = Duration::from_secs(5);

/// How often an orphaned job checks whether its wrapper wrote a status.
const ORPHAN_POLL: Duration = Duration::from_millis(200);

/// The most raw output chunks one attachment may queue before it is cut off.
const ATTACH_CAPACITY: usize = 256;

/// Why a job whose terminal was lost is marked orphaned.
const ORPHAN_REASON: &str =
    "the agent restarted without the job's terminal, so its output from that point is lost";

/// A PTY master carried over from systemd's file descriptor store and the job
/// it belongs to.
pub struct StoredJob {
    /// The job the master feeds.
    pub job: JobId,
    /// The agent's end of the job's terminal.
    pub master: File,
}

/// One unit of work for the worker thread.
enum Work {
    /// A job that has not started yet.
    Fresh(JobId),
    /// A job that was already running when this agent started.
    Adopted(StoredJob),
}

/// One frame of a job's raw terminal output for its attached client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttachEvent {
    /// Bytes the job wrote to its terminal, in order.
    Data(Vec<u8>),
    /// The job ended in `state`; no more output follows.
    End(JobState),
    /// The client stopped reading, so output was dropped rather than buffered
    /// without bound; no more output follows.
    Dropped,
}

/// One connection's attachment to a running job's terminal.
pub struct Attachment {
    /// The terminal's height in rows.
    pub rows: u16,
    /// The terminal's width in columns.
    pub cols: u16,
    /// The screen as formatted text, so the client starts correct.
    pub screen: String,
    events: Receiver<AttachEvent>,
    /// Set by the runner when it cut the stream short, so the client learns
    /// why the stream ended.
    dropped: Arc<AtomicBool>,
    /// Present while this attachment holds the job's one writer slot.
    release: Option<AttachRelease>,
}

impl Attachment {
    /// Whether this attachment holds the job's writer slot. A job that was
    /// not running answers `false`: its stream is only the end state.
    pub fn is_attached(&self) -> bool {
        self.release.is_some()
    }

    /// The next frame, [`AttachEvent::Dropped`] once at the end of a stream
    /// cut short, or `None` when the stream is over.
    pub async fn recv(&mut self) -> Option<AttachEvent> {
        match self.events.recv().await {
            Some(event) => Some(event),
            None => self.finish(),
        }
    }

    /// A blocking [`Self::recv`], for tests and other threads with no runtime.
    pub fn blocking_recv(&mut self) -> Option<AttachEvent> {
        match self.events.blocking_recv() {
            Some(event) => Some(event),
            None => self.finish(),
        }
    }

    /// Report a cut stream once.
    fn finish(&mut self) -> Option<AttachEvent> {
        self.dropped
            .swap(false, Ordering::SeqCst)
            .then_some(AttachEvent::Dropped)
    }

    /// An attachment to a job that is not running: its first frame is the
    /// job's end, and there is no screen.
    fn ended(rows: u16, cols: u16, state: JobState) -> Self {
        let (sender, events) = mpsc::channel(1);
        let _ = sender.try_send(AttachEvent::End(state));
        Self {
            rows,
            cols,
            screen: String::new(),
            events,
            dropped: Arc::new(AtomicBool::new(false)),
            release: None,
        }
    }
}

impl Drop for Attachment {
    fn drop(&mut self) {
        if let Some(release) = self.release.take() {
            release.feed.release(release.generation);
        }
    }
}

/// The writer slot one [`Attachment`] holds, released when it is dropped.
struct AttachRelease {
    feed: Arc<AttachFeed>,
    generation: u64,
}

/// One job's raw output, offered to its one attached client.
#[derive(Default)]
struct AttachFeed {
    inner: Mutex<FeedState>,
}

#[derive(Default)]
struct FeedState {
    sender: Option<Sender<AttachEvent>>,
    /// Read by the receiver once its queue is drained.
    dropped: Arc<AtomicBool>,
    generation: u64,
}

impl AttachFeed {
    /// Install `sender` as the job's attachment, unless one is live.
    ///
    /// The caller holds the emulator lock, so the screen it snapshots and the
    /// first chunk offered to `sender` share one byte boundary.
    fn install(&self, sender: Sender<AttachEvent>) -> Option<(u64, Arc<AtomicBool>)> {
        let mut inner = lock(&self.inner);
        if inner.sender.is_some() {
            return None;
        }
        inner.generation += 1;
        inner.sender = Some(sender);
        let dropped = Arc::new(AtomicBool::new(false));
        inner.dropped = Arc::clone(&dropped);
        Some((inner.generation, dropped))
    }

    /// Give `bytes` to the attached client, or cut it off when its queue is
    /// full. Never blocks.
    fn push(&self, bytes: &[u8]) {
        let mut inner = lock(&self.inner);
        let Some(sender) = &inner.sender else {
            return;
        };
        match sender.try_send(AttachEvent::Data(bytes.to_vec())) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                inner.dropped.store(true, Ordering::SeqCst);
                inner.sender = None;
            }
            Err(TrySendError::Closed(_)) => inner.sender = None,
        }
    }

    /// Send the job's final state and end the stream.
    fn end(&self, state: JobState) {
        let mut inner = lock(&self.inner);
        let Some(sender) = inner.sender.take() else {
            return;
        };
        if let Err(TrySendError::Full(_)) = sender.try_send(AttachEvent::End(state)) {
            inner.dropped.store(true, Ordering::SeqCst);
        }
    }

    /// Whether a client currently holds the job's writer slot.
    fn is_attached(&self) -> bool {
        lock(&self.inner).sender.is_some()
    }

    /// Release `generation`'s slot if it is still the live one.
    fn release(&self, generation: u64) {
        let mut inner = lock(&self.inner);
        if inner.generation == generation {
            inner.sender = None;
        }
    }
}

/// Where a job's wrapper process runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum JobScope {
    /// The wrapper is a direct child of the agent.
    #[default]
    None,
    /// The wrapper runs in a transient systemd scope named after the job, so
    /// the service's own control group cannot take it down.
    Systemd,
}

/// What a job's event stream says about a package being written into `$ROOT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MergeState {
    /// A cpv is between `merge_start` and its `merge_done`.
    InMerge,
    /// The stream is healthy and no bracket is open.
    NotInMerge,
    /// There is no pipe, or no event line has ever been parsed.
    Unknown,
}

/// The merge boundaries a job has reported on its event pipe.
///
/// The reader thread updates this under its own lock, never the runner's, so a
/// slow event stream never delays the queue.
#[derive(Default)]
struct MergeWatch {
    inner: Mutex<WatchInner>,
}

#[derive(Default)]
struct WatchInner {
    /// Whether a complete event line has ever been parsed.
    seen_event: bool,
    /// The cpvs whose `merge_start` is still open.
    merging: HashSet<String>,
}

impl MergeWatch {
    /// The state the parsed lines support so far.
    fn state(&self) -> MergeState {
        let inner = lock(&self.inner);
        if !inner.seen_event {
            return MergeState::Unknown;
        }
        if inner.merging.is_empty() {
            MergeState::NotInMerge
        } else {
            MergeState::InMerge
        }
    }

    /// Apply one line from the job's event pipe. A line that is not a JSON
    /// event leaves the state untouched, as does an event outside the merge
    /// vocabulary.
    fn observe(&self, line: &str) {
        let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
            return;
        };
        let Some(kind) = event.get("ev").and_then(serde_json::Value::as_str) else {
            return;
        };
        let cpv = event.get("cpv").and_then(serde_json::Value::as_str);
        let mut inner = lock(&self.inner);
        match kind {
            "merge_start" => {
                if let Some(cpv) = cpv {
                    inner.merging.insert(cpv.to_owned());
                }
            }
            "merge_done" => {
                if let Some(cpv) = cpv {
                    inner.merging.remove(cpv);
                }
            }
            _ => {}
        }
        inner.seen_event = true;
    }
}

/// The running wrapper under [`JobScope::None`], held so a forced kill can
/// reach the job's processes without trusting a bare pid.
struct Wrapper {
    /// The wrapper's process id, which is also the job session's id.
    pid: Pid,
    /// Identity-safe handle: a pidfd still names the original process after
    /// the pid has been recycled.
    pidfd: OwnedFd,
}

/// The runner owns the job queue and the one worker that drains it.
pub struct Runner {
    jobs_dir: PathBuf,
    shared: Arc<Shared>,
    views: Arc<Views>,
    worker: Option<JoinHandle<()>>,
    /// One thread per orphaned job that waits for the wrapper's status.
    orphan_watchers: Vec<JoinHandle<()>>,
}

/// State shared with the worker thread and with the view registry.
pub(crate) struct Shared {
    pub(crate) jobs_dir: PathBuf,
    executable: PathBuf,
    scope: JobScope,
    state: Mutex<State>,
    changed: Condvar,
    /// The rule for removing finished jobs, when pruning is enabled.
    retention: Option<Retention>,
    /// The connections' job-state subscriptions.
    publishers: Arc<Publishers>,
}

/// The queue and the results, under one lock.
#[derive(Default)]
struct State {
    known: HashSet<JobId>,
    queue: VecDeque<Work>,
    running: Option<JobId>,
    /// The master of the running job, kept so `cancel` can type into it.
    master: Option<Arc<File>>,
    /// The emulator of the running job, kept so a client can read its line
    /// count while it runs.
    emulator: Option<Arc<Mutex<Emulator>>>,
    /// The running job's event pipe, so a forced kill can see a merge.
    merge: Option<Arc<MergeWatch>>,
    /// The running job's raw output, offered to its one attached client.
    attach: Option<Arc<AttachFeed>>,
    /// The running wrapper, under [`JobScope::None`].
    wrapper: Option<Wrapper>,
    /// The new wrapper's process group, until its command is seen holding the
    /// terminal.
    starting: Option<Pid>,
    /// The job a client asked to cancel; its end is recorded as cancelled.
    cancel_requested: Option<JobId>,
    /// The job a client asked to force-kill; its end is recorded as killed.
    kill_requested: Option<JobId>,
    finished: HashMap<JobId, JobInfo>,
    shutdown: bool,
}

/// What one attempt at running a job produced.
struct Outcome {
    status: JobStatus,
    /// Whether a cancel was requested before the job ended.
    cancelled: bool,
    /// Whether a forced kill was requested before the job ended.
    killed: bool,
    /// A problem with recording the output, if any.
    note: Option<String>,
    /// Frozen rows plus the non-empty rows left on screen at the end.
    total_lines: u64,
}

/// The requests a client made against the running job.
#[derive(Clone, Copy, Default)]
struct Requests {
    /// A cancel was requested.
    cancelled: bool,
    /// A forced kill was requested.
    killed: bool,
}

impl Runner {
    /// Start a runner on `jobs_dir`, the directory that holds one subdirectory
    /// per job. The wrapper is this process's own executable and runs directly,
    /// without a systemd scope. Jobs recorded as running by an earlier agent
    /// are recovered as far as the directory allows.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory cannot be created, the current
    /// executable cannot be found or the startup scan fails to read it.
    pub fn new(jobs_dir: impl Into<PathBuf>) -> Result<Self> {
        Self::new_with_scope(jobs_dir, JobScope::None)
    }

    /// Start a runner with the wrapper in `scope`.
    ///
    /// # Errors
    ///
    /// Same as [`Self::new`].
    pub fn new_with_scope(jobs_dir: impl Into<PathBuf>, scope: JobScope) -> Result<Self> {
        Self::adopt(jobs_dir, std::env::current_exe()?, scope, Vec::new())
    }

    /// Start a runner whose wrapper is `executable`, running directly.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory cannot be created, the startup scan
    /// fails to read it or the worker thread cannot be started.
    pub fn with_executable(
        jobs_dir: impl Into<PathBuf>,
        executable: impl Into<PathBuf>,
    ) -> Result<Self> {
        Self::adopt(jobs_dir, executable, JobScope::None, Vec::new())
    }

    /// Start a runner, reattaching the stored job terminal and classifying the
    /// records an earlier agent left behind.
    ///
    /// Each `stored` master belongs to a job whose record says it is running.
    /// Its emulator is rebuilt from `pty.raw` and the master is drained again,
    /// so the view keeps working across the restart. A running record with no
    /// stored master is closed from its `status.json` when that exists, and is
    /// otherwise marked [`JobState::Orphaned`] until the status appears.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory cannot be created or read, or a
    /// recoverable record cannot be written.
    pub fn adopt(
        jobs_dir: impl Into<PathBuf>,
        executable: impl Into<PathBuf>,
        scope: JobScope,
        stored: Vec<StoredJob>,
    ) -> Result<Self> {
        Self::adopt_with_retention(jobs_dir, executable, scope, stored, None)
    }

    /// Start a runner like [`Self::adopt`], removing finished jobs by `retention`.
    ///
    /// With `None` nothing is ever pruned.
    ///
    /// # Errors
    ///
    /// Same as [`Self::adopt`].
    pub fn adopt_with_retention(
        jobs_dir: impl Into<PathBuf>,
        executable: impl Into<PathBuf>,
        scope: JobScope,
        stored: Vec<StoredJob>,
        retention: Option<Retention>,
    ) -> Result<Self> {
        let jobs_dir = jobs_dir.into();
        create_private_dir(&jobs_dir)?;
        let shared = Arc::new(Shared {
            jobs_dir: jobs_dir.clone(),
            executable: executable.into(),
            scope,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
            retention,
            publishers: Arc::new(Publishers::default()),
        });
        let views = Arc::new(Views::new(Arc::clone(&shared)));
        let startup = scan_startup(&shared, stored)?;
        let orphans = startup.orphans.clone();
        {
            let open = views.open_jobs();
            let mut state = lock(&shared.state);
            state.known = startup.known;
            state.finished = startup.finished;
            state.queue = startup.work.into();
            prune_finished(&shared, &mut state, &open.jobs());
        }
        let worker = {
            let shared = Arc::clone(&shared);
            let views = Arc::clone(&views);
            std::thread::Builder::new()
                .name("job-runner".to_owned())
                .spawn(move || dispatch(&shared, views.as_ref()))?
        };
        let orphan_watchers = orphans
            .into_iter()
            .filter_map(|job| {
                let shared = Arc::clone(&shared);
                std::thread::Builder::new()
                    .name(format!("job-orphan-{}", job.as_str()))
                    .spawn(move || watch_orphan(shared, job))
                    .ok()
            })
            .collect();
        Ok(Self {
            jobs_dir,
            views,
            shared,
            worker: Some(worker),
            orphan_watchers,
        })
    }

    /// The directory holding the job subdirectories.
    pub fn jobs_dir(&self) -> &Path {
        &self.jobs_dir
    }

    /// The open terminal views, which the socket layer answers `view`,
    /// `view_move`, `view_rate` and `view_close` from.
    pub fn views(&self) -> &Views {
        self.views.as_ref()
    }

    /// Subscribe to job-state events, for `job` alone or for every job when
    /// `None`.
    ///
    /// The publisher applies the filter before the subscription's queue, so only
    /// the matching events count against its capacity. A client that stops
    /// reading loses its subscription: the queue holds [`crate::events::SUBSCRIPTION_CAPACITY`]
    /// events and the receiver then reports [`JobEvent::Lagged`] once and ends.
    pub fn subscribe(&self, job: Option<JobId>) -> Subscription {
        self.shared.publishers.subscribe(job)
    }

    /// Attach this connection to `job`'s terminal.
    ///
    /// Only a running job can be attached, and only one connection at a time:
    /// a second call while the first is live returns [`Error::AttachBusy`].
    /// Attaching to a job that is not running returns an [`Attachment`] whose
    /// first frame is [`AttachEvent::End`] and whose screen is empty, so the
    /// client learns the state at once instead of polling.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownJob`] for an identifier this agent cannot have
    /// minted or a job with no record, [`Error::AttachBusy`] while another
    /// connection holds the slot, and the failing read error when the record
    /// cannot be read.
    pub fn attach(&self, job: &JobId) -> Result<Attachment> {
        self.shared.check_job(job)?;
        let state = lock(&self.shared.state);
        if state.running.as_ref() != Some(job) {
            drop(state);
            let info = self.info(job)?;
            return Ok(Attachment::ended(info.cols, info.rows, info.state));
        }
        let feed = state
            .attach
            .clone()
            .ok_or_else(|| Error::JobNotRunning(job.clone()))?;
        let emulator = state
            .emulator
            .clone()
            .ok_or_else(|| Error::JobNotRunning(job.clone()))?;
        // The record carries the size the job was last resized to; the screen
        // is formatted at that size under the emulator lock.
        let record = JobMeta::load(&self.job_dir(job))?;
        let (sender, events) = mpsc::channel(ATTACH_CAPACITY);
        let (generation, dropped, screen) = {
            let emulator = lock(&emulator);
            let Some((generation, dropped)) = feed.install(sender) else {
                return Err(Error::AttachBusy(job.clone()));
            };
            (generation, dropped, emulator.screen_contents_formatted())
        };
        drop(state);
        Ok(Attachment {
            rows: record.rows,
            cols: record.cols,
            screen,
            events,
            dropped,
            release: Some(AttachRelease { feed, generation }),
        })
    }

    /// Whether a client currently holds `job`'s attachment slot.
    pub fn is_attached(&self, job: &JobId) -> bool {
        let state = lock(&self.shared.state);
        state.running.as_ref() == Some(job)
            && state.attach.as_ref().is_some_and(|feed| feed.is_attached())
    }

    /// The directory holding one job's files.
    pub fn job_dir(&self, job: &JobId) -> PathBuf {
        meta::job_dir(&self.jobs_dir, job)
    }

    /// Accept a job. It is queued and starts when the running job ends.
    ///
    /// # Errors
    ///
    /// Returns an error when the job's directory or record cannot be created,
    /// or when `request` names no command.
    pub fn submit(&self, mut request: RunRequest) -> Result<JobInfo> {
        if request.argv.is_empty() {
            return Err(Error::EmptyArgv);
        }
        let added = options::add_default_options(&mut request.argv, &mut request.user_extra);
        let job = new_job_id();
        let dir = self.job_dir(&job);
        create_private_dir(&dir)?;
        File::create(dir.join(meta::PTY_FILE))?;
        File::create(dir.join(meta::LINES_FILE))?;
        File::create(dir.join(meta::LINES_INDEX_FILE))?;
        let record = JobMeta::queued(job.clone(), request, added, now_ms());
        record.save(&dir)?;
        let info = record.info();
        {
            let mut state = lock(&self.shared.state);
            state.known.insert(job.clone());
            state.queue.push_back(Work::Fresh(job.clone()));
            self.shared.publish(&job, JobState::Queued);
            self.shared.changed.notify_all();
        }
        Ok(info)
    }

    /// Wait until `job` reaches a terminal state and return its final record.
    ///
    /// # Errors
    ///
    /// Returns an error when the runner does not know the job, or stops before
    /// the job ends.
    pub fn wait(&self, job: &JobId) -> Result<JobInfo> {
        let mut state = lock(&self.shared.state);
        if !state.known.contains(job) {
            return Err(Error::UnknownJob(job.clone()));
        }
        loop {
            if let Some(info) = state.finished.get(job) {
                return Ok(info.clone());
            }
            if state.shutdown {
                return Err(Error::RunnerStopped);
            }
            state = wait_changed(&self.shared.changed, state);
        }
    }

    /// Read a job's record from disk, in whatever state it is now.
    ///
    /// While the job runs, `total_lines` comes from its live emulator, not
    /// from the record written when it started.
    ///
    /// # Errors
    ///
    /// Returns an error when the record is missing or cannot be decoded.
    pub fn info(&self, job: &JobId) -> Result<JobInfo> {
        let mut info = JobMeta::load(&self.job_dir(job))?.info();
        let state = lock(&self.shared.state);
        if state.running.as_ref() == Some(job)
            && let Some(emulator) = &state.emulator
        {
            info.total_lines = lock(emulator).total_lines();
        }
        Ok(info)
    }

    /// One job's record, after checking the identifier names a job this agent
    /// serves.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownJob`] for a malformed identifier or a job with
    /// no record, and the failing read error otherwise.
    pub fn get(&self, job: &JobId) -> Result<JobInfo> {
        self.shared.check_job(job)?;
        self.info(job)
    }

    /// Every job under the job root, newest first.
    ///
    /// A directory that is not a plain job name, or whose record cannot be
    /// read, is left out instead of failing the whole listing.
    ///
    /// # Errors
    ///
    /// Returns the failing directory read error.
    pub fn list(&self) -> Result<Vec<JobInfo>> {
        let mut jobs = Vec::new();
        for entry in fs::read_dir(&self.jobs_dir)? {
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if !file_type.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let job = JobId::from(name);
            if !meta::valid_job_id(&job) {
                continue;
            }
            if let Ok(info) = self.info(&job) {
                jobs.push(info);
            }
        }
        jobs.sort_by(|left, right| right.job.cmp(&left.job));
        Ok(jobs)
    }

    /// How many of `job`'s rows are frozen in `lines.dat`.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    pub fn frozen_lines(&self, job: &JobId) -> Result<u64> {
        {
            let state = lock(&self.shared.state);
            if state.running.as_ref() == Some(job)
                && let Some(emulator) = &state.emulator
            {
                return Ok(lock(emulator).frozen_lines());
            }
        }
        lines::frozen_count(&self.job_dir(job))
    }

    /// Read a byte range of `job`'s raw PTY output.
    ///
    /// `len` is capped at [`crate::log::MAX_LOG_BYTES`] so the JSON answer fits
    /// in one protocol frame; the client asks again from the end of the bytes
    /// it got.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownJob`] for an identifier this agent cannot have
    /// minted or a job with no record, and the failing file error otherwise.
    pub fn log(&self, request: &LogRequest) -> Result<LogResponse> {
        self.shared.check_job(&request.job)?;
        log::read(&self.job_dir(&request.job), request)
    }

    /// Lock the state once `job`'s command holds the terminal's foreground.
    ///
    /// Before that the wrapper holds it: an interrupt would reach the wrapper
    /// only, and the command is not yet in a group of its own to kill. The
    /// flag is false when the command did not get there within
    /// [`START_DEADLINE`]. A job that is not the running one is not waited for.
    fn lock_started(&self, job: &JobId) -> (MutexGuard<'_, State>, bool) {
        let deadline = Instant::now() + START_DEADLINE;
        loop {
            let mut state = lock(&self.shared.state);
            if state.running.as_ref() != Some(job) {
                return (state, true);
            }
            let waiting = match (state.starting, &state.master) {
                (Some(wrapper), Some(master)) => rustix::termios::tcgetpgrp(master)
                    .map_or(true, |foreground| foreground == wrapper),
                _ => false,
            };
            if !waiting {
                state.starting = None;
                return (state, true);
            }
            if Instant::now() >= deadline {
                return (state, false);
            }
            drop(state);
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Ask `job` to stop by typing the terminal's interrupt character into its
    /// master, exactly as a person at a terminal would.
    ///
    /// The job's foreground process group receives `SIGINT`; nothing else
    /// happens. A command that ignores the signal keeps running, and a command
    /// that traps it decides how to end. A job that ends because of the
    /// interrupt (`SIGINT`, or the conventional exit status 130) is recorded as
    /// `Cancelled`; one that ends any other way is recorded by its own
    /// outcome, with the request mentioned in its last event.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownJob`] for a job this runner never accepted, and
    /// [`Error::JobNotRunning`] for a known job that is not the running one.
    /// Returns [`Error::Io`] when the interrupt cannot be written, or when the
    /// command has not taken over the terminal in time; no request is recorded
    /// then. A job that has only just started is waited for.
    pub fn cancel(&self, job: &JobId) -> Result<()> {
        let (mut state, started) = self.lock_started(job);
        if !state.known.contains(job) {
            return Err(Error::UnknownJob(job.clone()));
        }
        if state.running.as_ref() != Some(job) {
            return Err(Error::JobNotRunning(job.clone()));
        }
        let master = state
            .master
            .as_ref()
            .ok_or_else(|| Error::JobNotRunning(job.clone()))?;
        if !started {
            return Err(command_not_started());
        }
        match write_interrupt(master) {
            Ok(()) => {}
            // No slave is left: the command ended between the check above and
            // the write, so the job is no longer running.
            Err(Error::Io(error))
                if error.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) =>
            {
                return Err(Error::JobNotRunning(job.clone()));
            }
            Err(error) => return Err(error),
        }
        state.cancel_requested = Some(job.clone());
        Ok(())
    }

    /// Type `bytes` into `job`'s terminal, as a person at a keyboard would.
    ///
    /// The bytes reach the PTY master unchanged: a `^C` is delivered to the
    /// job's line discipline, which may send `SIGINT`, and the agent records
    /// no cancel request. A job that has only just started is waited for, so
    /// a `^C` reaches the command.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownJob`] and [`Error::JobNotRunning`] exactly as
    /// [`Self::cancel`], including a job that ends mid-write, and
    /// [`Error::Io`] when the command has not taken over the terminal in time
    /// or the bytes cannot be written before the deadline.
    pub fn write_input(&self, job: &JobId, bytes: &[u8]) -> Result<()> {
        let master = {
            let (state, started) = self.lock_started(job);
            if !state.known.contains(job) {
                return Err(Error::UnknownJob(job.clone()));
            }
            if state.running.as_ref() != Some(job) {
                return Err(Error::JobNotRunning(job.clone()));
            }
            let master = state
                .master
                .as_ref()
                .ok_or_else(|| Error::JobNotRunning(job.clone()))?;
            if !started {
                return Err(command_not_started());
            }
            master.clone()
        };
        write_bytes(job, &master, bytes)
    }

    /// Change the size of `job`'s terminal.
    ///
    /// The kernel signals the foreground process group with `SIGWINCH`. The
    /// emulator takes the new width for the output that follows, and the size
    /// is recorded so a restart replays the job at the size it ran at. The
    /// record keeps the size the job started at; `info` reports the latest.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownJob`] and [`Error::JobNotRunning`] exactly as
    /// [`Self::cancel`], and [`Error::Io`] when the size cannot be set or
    /// recorded.
    pub fn resize(&self, job: &JobId, rows: u16, cols: u16) -> Result<()> {
        let state = lock(&self.shared.state);
        if !state.known.contains(job) {
            return Err(Error::UnknownJob(job.clone()));
        }
        if state.running.as_ref() != Some(job) {
            return Err(Error::JobNotRunning(job.clone()));
        }
        let master = state
            .master
            .as_ref()
            .ok_or_else(|| Error::JobNotRunning(job.clone()))?;
        let emulator = state
            .emulator
            .as_ref()
            .ok_or_else(|| Error::JobNotRunning(job.clone()))?;
        let winsize = rustix::termios::Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        match rustix::termios::tcsetwinsize(master.as_fd(), winsize) {
            Ok(()) => {}
            // No slave is left: the job ended after the check above.
            Err(Errno::IO) => return Err(Error::JobNotRunning(job.clone())),
            Err(error) => return Err(error.into()),
        }
        let resize = {
            // The lock fixes the byte the new width takes effect at; the pump
            // cannot process output between the two calls.
            let mut emulator = lock(emulator);
            emulator.set_size(rows, cols);
            Resize {
                at_byte: emulator.processed_bytes(),
                rows,
                cols,
            }
        };
        let dir = self.job_dir(job);
        let mut record = JobMeta::load(&dir)?;
        // The job can end between the state check above and this read: the
        // final record is written before the runner drops the job, so a
        // finished record means the size applies to nothing.
        if record.state != JobState::Running {
            return Err(Error::JobNotRunning(job.clone()));
        }
        record.resizes.push(resize);
        record.save(&dir)?;
        Ok(())
    }

    /// Force `job` to stop by killing the processes it started.
    ///
    /// Under [`JobScope::None`] every process group in the wrapper's session is
    /// sent `SIGKILL`, except the wrapper's own group: the wrapper survives to
    /// write the job's status. A process that called `setsid` has left the
    /// job's session and is not reached. Under [`JobScope::Systemd`] the job's
    /// scope is killed, wrapper included. A job that ends after the request is
    /// recorded [`JobState::Cancelled`] with `last_event` `killed`, whatever
    /// its exit status, and keeps the wrapper's error as its reason.
    ///
    /// A forced kill is refused while the job is writing a package into
    /// `$ROOT`: a half-merged or half-removed package is worse than a job only
    /// `cancel` can stop. A job whose merge state is unknown is refused when
    /// its program can merge packages, and allowed otherwise. Nothing is
    /// signalled and no kill is recorded on a refusal.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownJob`] and [`Error::JobNotRunning`] exactly as
    /// [`Self::cancel`], [`Error::KillRefusedInMerge`] for the refusal above,
    /// and [`Error::Io`] when the signal cannot be sent.
    pub fn kill(&self, job: &JobId) -> Result<()> {
        {
            let state = lock(&self.shared.state);
            if !state.known.contains(job) {
                return Err(Error::UnknownJob(job.clone()));
            }
        }
        // The record names the program, which decides whether an unknown merge
        // state is safe. It is read only for a job the runner knows, so no
        // client-supplied path is joined to the job root.
        let argv = JobMeta::load(&self.job_dir(job))
            .map(|record| record.argv)
            .unwrap_or_default();
        // A command that never starts can still be killed after the wait.
        let (mut state, _started) = self.lock_started(job);
        if state.running.as_ref() != Some(job) {
            return Err(Error::JobNotRunning(job.clone()));
        }
        let merge = state
            .merge
            .as_ref()
            .map_or(MergeState::Unknown, |watch| watch.state());
        if merge == MergeState::InMerge || (merge == MergeState::Unknown && merges_packages(&argv))
        {
            return Err(Error::KillRefusedInMerge);
        }
        match self.shared.scope {
            JobScope::Systemd => {
                // The scope name cannot be recycled, so this path needs no pid.
                state.kill_requested = Some(job.clone());
                drop(state);
                self.kill_scope(job)
            }
            JobScope::None => {
                let pid = {
                    let wrapper = state
                        .wrapper
                        .as_ref()
                        .ok_or_else(|| Error::JobNotRunning(job.clone()))?;
                    if !wrapper_is_alive(&wrapper.pidfd)? {
                        return Err(Error::JobNotRunning(job.clone()));
                    }
                    wrapper.pid
                };
                state.kill_requested = Some(job.clone());
                drop(state);
                kill_session_process_groups(pid)
            }
        }
    }

    /// Kill a job's systemd scope and wait for `systemctl` to finish.
    fn kill_scope(&self, job: &JobId) -> Result<()> {
        match scope_kill_command(job).status() {
            Ok(_status) => Ok(()),
            Err(error) => {
                // No signal was sent, so undo the request: the job must not be
                // recorded as killed because `systemctl` could not run.
                let mut state = lock(&self.shared.state);
                if state.kill_requested.as_ref() == Some(job) {
                    state.kill_requested = None;
                }
                Err(Error::Io(error))
            }
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        {
            let mut state = lock(&self.shared.state);
            state.shutdown = true;
            self.shared.changed.notify_all();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        for watcher in self.orphan_watchers.drain(..) {
            let _ = watcher.join();
        }
    }
}

impl Shared {
    /// Whether `job` names a directory this agent serves.
    ///
    /// An identifier this agent minted is a plain name, so one with a path
    /// separator is refused before it is joined to the job root.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownJob`] for a malformed identifier or a job with
    /// no record.
    pub(crate) fn check_job(&self, job: &JobId) -> Result<()> {
        if !meta::valid_job_id(job)
            || !self
                .jobs_dir
                .join(job.as_str())
                .join(meta::META_FILE)
                .is_file()
        {
            return Err(Error::UnknownJob(job.clone()));
        }
        Ok(())
    }

    /// The running job's emulator, when `job` is the one running now.
    pub(crate) fn running_emulator(&self, job: &JobId) -> Option<Arc<Mutex<Emulator>>> {
        let state = lock(&self.state);
        if state.running.as_ref() == Some(job) {
            state.emulator.clone()
        } else {
            None
        }
    }

    /// The directory holding one job's files.
    pub(crate) fn job_dir(&self, job: &JobId) -> PathBuf {
        self.jobs_dir.join(job.as_str())
    }

    /// Tell every subscribed connection that `job` reached `state`.
    fn publish(&self, job: &JobId, state: JobState) {
        self.publishers.publish(&JobEvent::State {
            job: job.clone(),
            state,
        });
    }
}

/// Creates `dir` and what is missing above it for the agent's user alone: a
/// job's files hold its command line and everything it printed.
fn create_private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
}

/// The error for a command that did not take the terminal over in time.
fn command_not_started() -> Error {
    Error::Io(io::Error::new(
        io::ErrorKind::TimedOut,
        "the job's command has not started yet",
    ))
}

/// Write one interrupt character to the master of `job`'s terminal.
fn write_interrupt(master: &File) -> Result<()> {
    let mut writer = master;
    let deadline = Instant::now() + Duration::from_millis(100);
    loop {
        match writer.write(&[INTERRUPT]) {
            Ok(1) => return Ok(()),
            Ok(_) => return Err(Error::Io(io::ErrorKind::WriteZero.into())),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(Error::Io(error));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(error) => return Err(Error::Io(error)),
        }
    }
}

/// Write `bytes` to a job's terminal, waiting out a full input buffer.
///
/// The master is non-blocking, so a write that fills the terminal's input
/// queue returns `WouldBlock`; retrying until the job reads is what a person
/// typing slowly gets from the kernel for free.
fn write_bytes(job: &JobId, master: &File, bytes: &[u8]) -> Result<()> {
    let mut writer = master;
    let mut written = 0;
    let deadline = Instant::now() + INPUT_DEADLINE;
    while written < bytes.len() {
        match writer.write(&bytes[written..]) {
            Ok(0) => return Err(Error::Io(io::ErrorKind::WriteZero.into())),
            Ok(count) => written += count,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                if Instant::now() >= deadline {
                    return Err(Error::Io(error));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(error) if error.raw_os_error() == Some(Errno::IO.raw_os_error()) => {
                return Err(Error::JobNotRunning(job.clone()));
            }
            Err(error) => return Err(Error::Io(error)),
        }
    }
    Ok(())
}

/// Whether `argv` names a program that can write a package into `$ROOT`.
///
/// A job of such a program whose merge state is unknown is refused a forced
/// kill. For `sestante` the applet decides, so `sestante <applet>` and the
/// `<applet>` symlink are treated alike. `revdep-rebuild` is listed because
/// gentoolkit's program of that name runs `emerge`.
fn merges_packages(argv: &[String]) -> bool {
    let base = |word: &String| Path::new(word).file_name()?.to_str().map(str::to_owned);
    let mut name = argv.first().and_then(base);
    if name.as_deref() == Some("sestante") {
        name = argv.get(1).cloned();
    }
    matches!(
        name.as_deref(),
        Some("portuale" | "mrg" | "emerge" | "revdep-rebuild" | "crossdev" | "catalyst")
    )
}

/// The command that kills a job's systemd scope.
///
/// The argv is built as an array, so the job id can never be read as a shell
/// word.
fn scope_kill_command(job: &JobId) -> Command {
    let mut command = Command::new("systemctl");
    command
        .arg("kill")
        .arg("--signal=SIGKILL")
        .arg(format!("portuale-job-{job}.scope"));
    command
}

/// Open the event pipe: the agent reads the first descriptor, the job writes
/// the second. Both are close-on-exec in this process; the child keeps its own
/// copy at [`pty::EVENT_FD`].
fn event_pipe() -> Result<(File, File)> {
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for two descriptors; `pipe2` only writes into it.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(Error::Io(io::Error::last_os_error()));
    }
    // SAFETY: `pipe2` returned two fresh descriptors this process owns.
    Ok(unsafe { (File::from_raw_fd(fds[0]), File::from_raw_fd(fds[1])) })
}

/// Where a job's event lines go besides the merge watch.
struct EventFeed {
    publishers: Arc<Publishers>,
    job: JobId,
    /// Dropped with the feed, which tells the runner the reading has ended.
    _ended: std::sync::mpsc::Sender<()>,
}

/// Forward the job's event lines to the subscribers and the merge watch until
/// the pipe closes.
///
/// A line is published before the watch sees it, so a subscriber never misses
/// the line that explains a cut.
fn read_events(read: File, watch: Arc<MergeWatch>, feed: EventFeed) {
    let mut reader = io::BufReader::new(read);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) => return,
            Ok(_) => {
                let text = line.trim_end();
                if !text.is_empty() {
                    feed.publishers.publish(&JobEvent::Raw {
                        job: feed.job.clone(),
                        line: text.to_owned(),
                    });
                }
                watch.observe(text);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
}

/// Whether the process a pidfd names still exists.
///
/// The pidfd keeps the identity across a pid recycle, so this is safe where
/// `kill(pid, 0)` would be not.
fn wrapper_is_alive(pidfd: &OwnedFd) -> Result<bool> {
    // SAFETY: `pidfd` is open and signal 0 sends nothing; the siginfo pointer
    // is allowed to be null.
    let result = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            0,
            std::ptr::null::<libc::siginfo_t>(),
            0u32,
        )
    };
    if result == 0 {
        return Ok(true);
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() == Some(libc::ESRCH) {
        return Ok(false);
    }
    Err(Error::Io(error))
}

/// Send `SIGKILL` to every process group in `session`, except the group led by
/// the session leader itself (the job wrapper), which must survive to record
/// the job's status.
///
/// A group that ended between the scan and the signal is ignored.
fn kill_session_process_groups(session: Pid) -> Result<()> {
    for group in session_process_groups(session)? {
        match kill_process_group(group, Signal::KILL) {
            Ok(()) => {}
            Err(error) if error == Errno::SRCH => {}
            Err(error) => return Err(Error::Io(error.into())),
        }
    }
    Ok(())
}

/// The process groups of every process in `session`, read from `/proc`.
fn session_process_groups(session: Pid) -> Result<Vec<Pid>> {
    let session = session.as_raw_nonzero().get();
    let mut groups = HashSet::new();
    for entry in fs::read_dir("/proc")? {
        let Ok(entry) = entry else {
            continue;
        };
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.parse::<i32>().ok())
        else {
            continue;
        };
        let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let Some((group, owner)) = stat_group_and_session(&stat) else {
            continue;
        };
        if owner == session && group != session {
            groups.insert(group);
        }
    }
    Ok(groups.into_iter().filter_map(Pid::from_raw).collect())
}

/// The process group id and session id of a `/proc/<pid>/stat` line.
///
/// After the parenthesised command name the fields are state, parent, process
/// group and session, so the two wanted values are the third and fourth.
fn stat_group_and_session(stat: &str) -> Option<(i32, i32)> {
    let (_, after_name) = stat.rsplit_once(')')?;
    let mut fields = after_name.split_whitespace();
    let _state = fields.next()?;
    let _parent = fields.next()?;
    let group = fields.next()?.parse().ok()?;
    let session = fields.next()?.parse().ok()?;
    Some((group, session))
}

/// What the startup scan found in the job root.
#[derive(Default)]
struct Startup {
    /// Every job record the scan could read, so a cancel reaches a reattached
    /// job and `wait` knows the job.
    known: HashSet<JobId>,
    /// Jobs the scan closed before the worker started.
    finished: HashMap<JobId, JobInfo>,
    /// The adopted running job first, then every job still queued.
    work: Vec<Work>,
    /// Jobs with no terminal whose wrapper may still write a status.
    orphans: Vec<JobId>,
}

/// Classify every job record left by an earlier agent and reattach the one
/// running job whose PTY master the fd store handed back.
fn scan_startup(shared: &Shared, stored: Vec<StoredJob>) -> Result<Startup> {
    let mut stored: HashMap<JobId, File> = stored
        .into_iter()
        .map(|stored| (stored.job, stored.master))
        .collect();
    let mut entries = Vec::new();
    for entry in fs::read_dir(&shared.jobs_dir)? {
        let Ok(entry) = entry else {
            continue;
        };
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !meta::valid_job_id(&JobId::from(name.as_str())) {
            continue;
        }
        entries.push((name.clone(), shared.jobs_dir.join(name)));
    }
    entries.sort();

    let mut startup = Startup::default();
    let mut adopted = Vec::new();
    let mut queued = Vec::new();
    for (name, dir) in entries {
        let job = JobId::from(name);
        let Some(version) = declared_format_version(&dir)? else {
            continue;
        };
        startup.known.insert(job.clone());
        if version > meta::FORMAT_VERSION {
            let reason = format!(
                "the job record was written by a newer agent (format version {version}); \
                 this agent reads up to {}",
                meta::FORMAT_VERSION
            );
            if let Err(error) = mark_newer_orphan(&dir, &reason) {
                eprintln!("portuale-agent: cannot mark job {job} orphaned: {error}");
            }
            continue;
        }
        let Ok(mut record) = JobMeta::load(&dir) else {
            continue;
        };
        if record.state == JobState::Orphaned {
            match JobStatus::load(&dir) {
                Ok(status) => {
                    apply_status(&dir, &mut record, status, true);
                    startup.finished.insert(job, record.info());
                }
                Err(_) => startup.orphans.push(job),
            }
            continue;
        }
        if matches!(
            record.state,
            JobState::Done | JobState::Failed | JobState::Cancelled
        ) {
            continue;
        }
        if record.state == JobState::Running {
            match stored.remove(&job) {
                Some(master) if adopted.is_empty() => {
                    adopted.push(Work::Adopted(StoredJob { job, master }));
                }
                Some(_) => {
                    let reason = "another job was already running when the agent restarted";
                    let _ = notify::remove_master(&job);
                    mark_orphaned(shared, &dir, record, reason);
                    startup.orphans.push(job);
                }
                None => match JobStatus::load(&dir) {
                    Ok(status) => {
                        apply_status(&dir, &mut record, status, false);
                        startup.finished.insert(job, record.info());
                    }
                    Err(_) => {
                        record.state = JobState::Orphaned;
                        record.reason = Some(ORPHAN_REASON.to_owned());
                        record.last_event = Some(ORPHAN_REASON.to_owned());
                        if let Err(error) = record.save(&dir) {
                            eprintln!("portuale-agent: cannot mark job {job} orphaned: {error}");
                        }
                        startup.orphans.push(job);
                    }
                },
            }
            continue;
        }
        if let Ok(status) = JobStatus::load(&dir) {
            apply_status(&dir, &mut record, status, false);
            startup.finished.insert(job, record.info());
            continue;
        }
        if record.state == JobState::Queued {
            queued.push(Work::Fresh(job));
        }
    }
    // A descriptor nobody reattached is useless here, and leaving it in the
    // store would fill the service's bounded store over many restarts.
    for (job, _master) in stored {
        let _ = notify::remove_master(&job);
    }
    startup.work = adopted;
    startup.work.extend(queued);
    Ok(startup)
}

/// The `format_version` a record declares, without requiring this agent to
/// understand the rest of it.
fn declared_format_version(dir: &Path) -> Result<Option<u32>> {
    let bytes = match fs::read(dir.join(meta::META_FILE)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Error::Io(error)),
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Ok(None);
    };
    Ok(value
        .get("format_version")
        .and_then(serde_json::Value::as_u64)
        .map(|version| version as u32))
}

/// Mark a record from a newer agent orphaned, preserving the fields this agent
/// does not understand.
fn mark_newer_orphan(dir: &Path, reason: &str) -> Result<()> {
    let path = dir.join(meta::META_FILE);
    let bytes = fs::read(&path)?;
    let mut value: serde_json::Value = serde_json::from_slice(&bytes)?;
    value["state"] = serde_json::Value::String("orphaned".to_owned());
    value["reason"] = serde_json::Value::String(reason.to_owned());
    value["last_event"] = serde_json::Value::String(reason.to_owned());
    meta::write_atomic(&path, &serde_json::to_vec_pretty(&value)?)
}

/// Close a record with the status its wrapper wrote.
fn apply_status(dir: &Path, record: &mut JobMeta, status: JobStatus, output_lost: bool) {
    let frozen = lines::frozen_count(dir).unwrap_or(record.total_lines);
    let total_lines = match lines::read_screen(dir) {
        Ok(screen) => frozen + screen.len() as u64,
        Err(_) => frozen,
    };
    finish(
        record,
        Outcome {
            status,
            cancelled: false,
            killed: false,
            note: None,
            total_lines,
        },
    );
    if output_lost && let Some(event) = record.last_event.as_mut() {
        event.push_str(" (output lost after an agent restart)");
    }
    if let Err(error) = record.save(dir) {
        eprintln!("portuale-agent: cannot record a closed job: {error}");
    }
}

/// Wait while an orphaned job still runs, and close it when its wrapper writes
/// the status file.
fn watch_orphan(shared: Arc<Shared>, job: JobId) {
    let dir = shared.job_dir(&job);
    loop {
        if let Ok(status) = JobStatus::load(&dir) {
            close_orphan(&shared, &job, status);
            return;
        }
        let state = lock(&shared.state);
        if state.shutdown {
            return;
        }
        let (state, _timeout) = shared
            .changed
            .wait_timeout(state, ORPHAN_POLL)
            .unwrap_or_else(|poison| poison.into_inner());
        if state.shutdown {
            return;
        }
    }
}

/// Close an orphaned record with the status its wrapper wrote after the agent
/// lost the job's terminal.
fn close_orphan(shared: &Shared, job: &JobId, status: JobStatus) {
    let dir = shared.job_dir(job);
    let Ok(mut record) = JobMeta::load(&dir) else {
        return;
    };
    if record.state != JobState::Orphaned {
        return;
    }
    apply_status(&dir, &mut record, status, true);
    let info = record.info();
    let final_state = info.state;
    let mut state = lock(&shared.state);
    state.finished.insert(job.clone(), info);
    shared.publish(job, final_state);
    shared.changed.notify_all();
}

/// The worker: take the oldest queued job, run it to its end, repeat.
fn dispatch(shared: &Arc<Shared>, views: &Views) {
    loop {
        let work = {
            let mut state = lock(&shared.state);
            loop {
                if state.shutdown {
                    return;
                }
                if let Some(work) = state.queue.pop_front() {
                    let job = match &work {
                        Work::Fresh(job) | Work::Adopted(StoredJob { job, .. }) => job.clone(),
                    };
                    state.running = Some(job);
                    break work;
                }
                state = wait_changed(&shared.changed, state);
            }
        };
        let job = match &work {
            Work::Fresh(job) | Work::Adopted(StoredJob { job, .. }) => job.clone(),
        };
        let info = match work {
            Work::Fresh(job) => run_job(shared, &job),
            Work::Adopted(stored) => run_adopted(shared, stored),
        };
        if let Err(error) = notify::remove_master(&job) {
            eprintln!("portuale-agent: cannot drop job {job}'s stored terminal: {error}");
        }
        {
            let open = views.open_jobs();
            let mut state = lock(&shared.state);
            state.running = None;
            state.master = None;
            state.emulator = None;
            state.merge = None;
            let attach = state.attach.take();
            state.wrapper = None;
            state.cancel_requested = None;
            state.kill_requested = None;
            let final_state = info.state;
            state.finished.insert(job.clone(), info);
            if let Some(feed) = attach {
                feed.end(final_state);
            }
            shared.publish(&job, final_state);
            shared.changed.notify_all();
            prune_finished(shared, &mut state, &open.jobs());
        }
    }
}

/// Remove the finished jobs the runner's rule no longer keeps.
///
/// The caller holds the state lock and the open-view set, so no job starts,
/// ends or gains a view between the check and the removal.
fn prune_finished(shared: &Shared, state: &mut State, open_views: &HashSet<JobId>) {
    let Some(rule) = shared.retention else {
        return;
    };
    let mut live = open_views.clone();
    if let Some(job) = &state.running {
        live.insert(job.clone());
    }
    for work in &state.queue {
        let job = match work {
            Work::Fresh(job) | Work::Adopted(StoredJob { job, .. }) => job,
        };
        live.insert(job.clone());
    }
    match retention::prune(&shared.jobs_dir, &live, SystemTime::now(), &rule) {
        Ok(removed) => {
            for job in removed {
                state.known.remove(&job);
                state.finished.remove(&job);
            }
        }
        Err(error) => eprintln!("portuale-agent: cannot prune old jobs: {error}"),
    }
}

/// Run one job to its end and return its final record. A failure in the agent
/// itself becomes a `failed` job, so the queue always moves on.
fn run_job(shared: &Shared, job: &JobId) -> JobInfo {
    let dir = meta::job_dir(&shared.jobs_dir, job);
    let mut record = match JobMeta::load(&dir) {
        Ok(record) => record,
        Err(_) => return lost_record(job),
    };
    match attempt(shared, job, &dir, &mut record) {
        Ok(outcome) => finish(&mut record, outcome),
        Err(error) => {
            record.state = JobState::Failed;
            record.ended_at_ms = Some(now_ms());
            record.reason = Some(error.to_string());
            record.last_event = record.reason.clone();
        }
    }
    {
        // A client may have appended a resize to the record while the job ran;
        // this record was loaded before the job started. The state lock keeps
        // a concurrent resize out until the final record is written, so the
        // resize is neither lost nor written over a stale state.
        let _state = lock(&shared.state);
        if let Ok(latest) = JobMeta::load(&dir) {
            record.resizes = latest.resizes;
        }
        if let Err(error) = record.save(&dir) {
            eprintln!("portuale-agent: cannot record job {job}: {error}");
        }
    }
    record.info()
}

/// Find the wrapper of a job this agent did not start, so a forced kill can
/// reach it under [`JobScope::None`].
///
/// The recorded pid is trusted only when the process it names is the job's own
/// wrapper: its command line begins `<executable> job-exec <job dir>`. The
/// pidfd is opened before the command line is read, so a pid recycled later
/// cannot be the one held. Under a systemd scope, with no recorded pid, or when
/// any check fails, the answer is `None` and the kill stays refused.
fn adopted_wrapper(shared: &Shared, dir: &Path, record: &JobMeta) -> Option<Wrapper> {
    if shared.scope != JobScope::None {
        return None;
    }
    let pid = Pid::from_raw(i32::try_from(record.wrapper_pid?).ok()?)?;
    let pidfd = pidfd_open(pid, PidfdFlags::empty()).ok()?;
    let cmdline = fs::read(format!("/proc/{}/cmdline", pid.as_raw_nonzero())).ok()?;
    let mut words = cmdline.split(|byte| *byte == 0).map(|word| {
        use std::os::unix::ffi::OsStrExt;
        Path::new(std::ffi::OsStr::from_bytes(word)).to_path_buf()
    });
    let is_wrapper = words.next()? == shared.executable
        && words.next()? == Path::new("job-exec")
        && words.next()? == dir;
    // The process may have ended while its command line was read.
    (is_wrapper && wrapper_is_alive(&pidfd).ok()?).then_some(Wrapper { pid, pidfd })
}

/// Run a job that was already running when this agent started: rebuild its
/// emulator from `pty.raw`, drain its stored master, and close the record when
/// the wrapper's `status.json` appears.
///
/// The wrapper is not this process's child, so its recorded status, not a
/// `wait`, decides how the job ended.
fn run_adopted(shared: &Shared, stored: StoredJob) -> JobInfo {
    let StoredJob { job, master } = stored;
    let dir = meta::job_dir(&shared.jobs_dir, &job);
    let mut record = match JobMeta::load(&dir) {
        Ok(record) => record,
        Err(_) => return lost_record(&job),
    };
    let emulator = match reattach(&dir, &record) {
        Ok(emulator) => Arc::new(Mutex::new(emulator)),
        Err(reason) => return mark_orphaned(shared, &dir, record, &reason),
    };
    if let Err(error) = rustix::io::ioctl_fionbio(&master, true) {
        return mark_orphaned(
            shared,
            &dir,
            record,
            &format!("cannot read the job's terminal again: {error}"),
        );
    }
    let master = Arc::new(master);
    let attach = Arc::new(AttachFeed::default());
    let wrapper = adopted_wrapper(shared, &dir, &record);
    {
        let mut state = lock(&shared.state);
        state.wrapper = wrapper;
        state.starting = None;
        state.master = Some(Arc::clone(&master));
        state.emulator = Some(Arc::clone(&emulator));
        state.attach = Some(Arc::clone(&attach));
        state.cancel_requested = None;
        state.kill_requested = None;
        shared.publish(&job, JobState::Running);
    }
    record.last_event = Some("reattached after an agent restart".to_owned());
    if let Err(error) = record.save(&dir) {
        eprintln!("portuale-agent: cannot record job {job} as reattached: {error}");
    }

    let stop = Arc::new(AtomicBool::new(false));
    let reader = {
        let master = Arc::clone(&master);
        let stop = Arc::clone(&stop);
        let emulator = Arc::clone(&emulator);
        let attach = Arc::clone(&attach);
        let pty_path = dir.join(meta::PTY_FILE);
        let status_path = dir.join(meta::STATUS_FILE);
        std::thread::Builder::new()
            .name("job-pty".to_owned())
            .spawn(move || {
                pump(
                    master,
                    PumpTarget {
                        path: &pty_path,
                        stop: &stop,
                        emulator: &emulator,
                        attach: &attach,
                        end_marker: Some(&status_path),
                    },
                )
            })
    };
    let reader = match reader {
        Ok(reader) => reader,
        Err(error) => {
            return mark_orphaned(
                shared,
                &dir,
                record,
                &format!("cannot read the job's terminal again: {error}"),
            );
        }
    };
    let note = reader
        .join()
        .unwrap_or_else(|_| Some("the output thread panicked".to_owned()));
    let (cancelled, killed) = {
        let mut state = lock(&shared.state);
        // The master stays reachable until the pump has ended, so `cancel` can
        // type the interrupt for the whole life of an adopted job.
        state.master = None;
        (
            state.cancel_requested.take().as_ref() == Some(&job),
            state.kill_requested.take().as_ref() == Some(&job),
        )
    };
    let status = wait_for_status(&dir).unwrap_or_else(|| JobStatus {
        error: Some(
            "the job ended without recording its status after the agent restarted".to_owned(),
        ),
        ended_at_ms: now_ms(),
        ..JobStatus::default()
    });
    let outcome = output_outcome(
        &dir,
        &emulator,
        status,
        Requests { cancelled, killed },
        note,
    );
    finish(&mut record, outcome);
    // The record loaded when the job was adopted may predate a resize; the
    // master is gone now, so no further resize can arrive.
    if let Ok(latest) = JobMeta::load(&dir) {
        record.resizes = latest.resizes;
    }
    if let Err(error) = record.save(&dir) {
        eprintln!("portuale-agent: cannot record job {job}: {error}");
    }
    record.info()
}

/// Rebuild a running job's emulator from the bytes already in `pty.raw`,
/// without appending the rows its `lines.idx` already holds.
fn reattach(dir: &Path, record: &JobMeta) -> std::result::Result<Emulator, String> {
    let mut emulator =
        Emulator::replay_with_resizes(dir, record.rows, record.cols, &record.resizes)
            .map_err(|error| format!("cannot reopen the job's frozen rows: {error}"))?;
    let mut raw = File::open(dir.join(meta::PTY_FILE))
        .map_err(|error| format!("cannot reopen the job's raw output: {error}"))?;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = raw
            .read(&mut buffer)
            .map_err(|error| format!("cannot read the job's raw output: {error}"))?;
        if read == 0 {
            break;
        }
        emulator.process(&buffer[..read]);
    }
    emulator.settle_resizes();
    match emulator.take_error() {
        Some(error) => Err(error),
        None => Ok(emulator),
    }
}

/// Wait for the wrapper's status after the PTY closed.
fn wait_for_status(dir: &Path) -> Option<JobStatus> {
    let deadline = Instant::now() + STATUS_GRACE;
    loop {
        if let Ok(status) = JobStatus::load(dir) {
            return Some(status);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Mark a job orphaned and record why, then return its record.
fn mark_orphaned(shared: &Shared, dir: &Path, mut record: JobMeta, reason: &str) -> JobInfo {
    record.state = JobState::Orphaned;
    record.reason = Some(reason.to_owned());
    record.last_event = Some(reason.to_owned());
    if let Err(error) = record.save(dir) {
        eprintln!("portuale-agent: cannot mark a job orphaned: {error}");
    }
    shared.publish(&record.job, JobState::Orphaned);
    record.info()
}

/// The outcome of a job whose output pump has stopped: the last screen, the
/// total line count and the wrapper's status.
fn output_outcome(
    dir: &Path,
    emulator: &Mutex<Emulator>,
    status: JobStatus,
    requests: Requests,
    note: Option<String>,
) -> Outcome {
    // The last screen lives in the emulator only; keep it beside the frozen
    // rows so a short job that froze nothing is still viewable after it ends.
    let (total_lines, screen) = {
        let emulator = lock(emulator);
        let screen = emulator.screen_lines();
        (emulator.frozen_lines() + screen.len() as u64, screen)
    };
    let note = match lines::write_screen(dir, &screen) {
        Ok(()) => note,
        Err(error) => Some(format!("cannot record the final screen: {error}")),
    };
    Outcome {
        status,
        cancelled: requests.cancelled,
        killed: requests.killed,
        note,
        total_lines,
    }
}

/// Start the wrapper on a fresh PTY, copy its output, and read the status the
/// wrapper wrote once everything it started is gone.
fn attempt(shared: &Shared, job: &JobId, dir: &Path, record: &mut JobMeta) -> Result<Outcome> {
    // The freeze files are made before anything runs, so a failure here cannot
    // leave a command with no one reading its terminal.
    let emulator = Arc::new(Mutex::new(Emulator::create(dir, record.rows, record.cols)?));
    let attach = Arc::new(AttachFeed::default());
    let pair = pty::open(record.rows, record.cols)?;
    // A grandchild that leaks the slave must not keep the pump blocked after
    // the wrapper is gone, so the master never waits in `read`.
    rustix::io::ioctl_fionbio(&pair.master, true)?;
    let master = Arc::new(pair.master);
    let (event_read, event_write) = event_pipe()?;
    let watch = Arc::new(MergeWatch::default());
    // A watcher that cannot start must not fail the job: without a reader the
    // job's write would raise SIGPIPE, so the pipe is dropped whole and the
    // merge state stays unknown.
    let (ended, events_ended) = std::sync::mpsc::channel();
    let event_write = {
        let watch = Arc::clone(&watch);
        let feed = EventFeed {
            publishers: Arc::clone(&shared.publishers),
            job: job.clone(),
            _ended: ended,
        };
        match std::thread::Builder::new()
            .name("job-events".to_owned())
            .spawn(move || read_events(event_read, watch, feed))
        {
            Ok(_) => Some(event_write),
            Err(error) => {
                eprintln!("portuale-agent: cannot watch job {job}'s merge events: {error}");
                drop(event_write);
                None
            }
        }
    };
    let mut command = wrapper_command(shared.scope, &shared.executable, job, dir, &record.argv);
    if event_write.is_some() {
        command.env("PORTUALE_EVENT_FD", pty::EVENT_FD.to_string());
    }
    let mut child =
        pty::spawn_in_new_session_with_event(&mut command, &pair.slave, event_write.as_ref())?;
    // The child holds its own copy at `EVENT_FD`; the parent's write end must
    // close or the pipe never reports the end of the job tree.
    drop(event_write);
    let wrapper = match shared.scope {
        JobScope::None => {
            let pid = Pid::from_raw(child.id() as i32)
                .ok_or_else(|| Error::Io(io::Error::other("the wrapper has no pid")))?;
            Some(Wrapper {
                pid,
                pidfd: pidfd_open(pid, PidfdFlags::empty())?,
            })
        }
        // The spawned process is `systemd-run`; the scope path never reads a
        // pid.
        JobScope::Systemd => None,
    };
    // The command keeps its own copies of the slave's descriptors; drop them
    // and ours, or the master never reports the job's end.
    drop(command);
    drop(pair.slave);

    let pty_path = dir.join(meta::PTY_FILE);
    let stop = Arc::new(AtomicBool::new(false));
    let reader = {
        let master = Arc::clone(&master);
        let stop = Arc::clone(&stop);
        let emulator = Arc::clone(&emulator);
        let attach = Arc::clone(&attach);
        std::thread::Builder::new()
            .name("job-pty".to_owned())
            .spawn(move || {
                pump(
                    master,
                    PumpTarget {
                        path: &pty_path,
                        stop: &stop,
                        emulator: &emulator,
                        attach: &attach,
                        end_marker: None,
                    },
                )
            })?
    };

    // Register the master, the emulator and the event watcher before the
    // record says the job is running, so a client that sees `running` on disk
    // can cancel or kill it and read its line count. The state lock is held
    // across the running record's save too, so a resize that arrives now
    // cannot append to the queued record and be overwritten by this save.
    {
        let mut state = lock(&shared.state);
        state.master = Some(Arc::clone(&master));
        state.emulator = Some(Arc::clone(&emulator));
        state.merge = Some(watch);
        state.attach = Some(attach);
        state.wrapper = wrapper;
        state.starting = Pid::from_raw(child.id() as i32);
        state.kill_requested = None;

        record.state = JobState::Running;
        record.started_at_ms = Some(now_ms());
        record.wrapper_pid = Some(child.id());
        record.last_event = Some("running".to_owned());
        let saved = record.save(dir);
        if saved.is_ok() {
            shared.publish(job, JobState::Running);
        }
        drop(state);
        if let Err(error) = saved {
            stop.store(true, Ordering::SeqCst);
            let _ = reader.join();
            return Err(error);
        }
    }
    // After the record says running, so a crash in between leaves an orphan
    // the next start can classify, never a queued record with a live terminal.
    if let Err(error) = notify::store_master(job, master.as_fd()) {
        eprintln!("portuale-agent: cannot keep job {job}'s terminal for a restart: {error}");
    }

    let wrapper_end = child.wait();
    let (cancelled, killed) = {
        let mut state = lock(&shared.state);
        state.master = None;
        state.wrapper = None;
        state.starting = None;
        state.merge = None;
        (
            state.cancel_requested.take().as_ref() == Some(job),
            state.kill_requested.take().as_ref() == Some(job),
        )
    };
    stop.store(true, Ordering::SeqCst);
    let note = reader
        .join()
        .unwrap_or_else(|_| Some("the output thread panicked".to_owned()));
    // The last event lines reach the subscribers before the final state does.
    let _ = events_ended.recv_timeout(EVENT_GRACE);
    let wrapper_end = wrapper_end?;
    let status = JobStatus::load(dir).unwrap_or_else(|_| JobStatus {
        error: Some(format!(
            "the job wrapper exited with {wrapper_end} without recording the job's status"
        )),
        ended_at_ms: now_ms(),
        ..JobStatus::default()
    });
    Ok(output_outcome(
        dir,
        &emulator,
        status,
        Requests { cancelled, killed },
        note,
    ))
}

/// The command that starts the wrapper, directly or through a systemd scope.
fn wrapper_command(
    scope: JobScope,
    executable: &Path,
    job: &JobId,
    dir: &Path,
    argv: &[String],
) -> Command {
    let mut command = match scope {
        JobScope::None => {
            let mut command = Command::new(executable);
            command.arg("job-exec").arg(dir).arg("--").args(argv);
            command
        }
        JobScope::Systemd => {
            let mut command = Command::new("systemd-run");
            command
                .arg("--quiet")
                .arg("--scope")
                .arg("--collect")
                .arg(format!("--unit=portuale-job-{job}.scope"))
                .arg("--")
                .arg(executable)
                .arg("job-exec")
                .arg(dir)
                .arg("--")
                .args(argv);
            command
        }
    };
    command.env("TERM", FORCED_TERM);
    command
}

/// Copy the master side of the PTY into `pty.raw` and feed the same bytes to
/// the emulator until the last slave closes, or until the wrapper has exited
/// and the buffered output is drained.
///
/// `end_marker` is a file whose appearance also begins the drain, for a job
/// reattached after a restart, where no child of this process can be waited
/// on. A read error other than the hangup an emptied PTY reports is returned
/// as a short note, so the job's record says the output is incomplete. A
/// failure to freeze a row becomes a note the same way.
fn pump(master: Arc<File>, target: PumpTarget<'_>) -> Option<String> {
    let emulator = target.emulator;
    let read_note = pump_bytes(&master, target);
    let freeze_note = lock(emulator).take_error();
    freeze_note.or(read_note)
}

/// The files and handles one output pump works with.
struct PumpTarget<'a> {
    /// Where the raw output is copied.
    path: &'a Path,
    /// Set when the job ends, so a quiet master is drained and closed.
    stop: &'a AtomicBool,
    /// The screen the same bytes feed.
    emulator: &'a Mutex<Emulator>,
    /// The one client that may also receive the bytes.
    attach: &'a AttachFeed,
    /// A file whose appearance also begins the drain, for a reattached job.
    end_marker: Option<&'a Path>,
}

/// The reading half of [`pump`], so its early returns still reach the
/// emulator's own error.
fn pump_bytes(mut master: &File, target: PumpTarget<'_>) -> Option<String> {
    let PumpTarget {
        path,
        stop,
        emulator,
        attach,
        end_marker,
    } = target;
    let mut sink = match OpenOptions::new().create(true).append(true).open(path) {
        Ok(sink) => sink,
        Err(error) => return Some(format!("cannot create {}: {error}", path.display())),
    };
    let mut buffer = vec![0u8; 64 * 1024];
    let mut drain_started: Option<Instant> = None;
    let mut last_data = Instant::now();
    loop {
        match master.read(&mut buffer) {
            Ok(0) => return None,
            Ok(read) => {
                last_data = Instant::now();
                if let Err(error) = sink.write_all(&buffer[..read]) {
                    return Some(format!("cannot write {}: {error}", path.display()));
                }
                // The emulator lock holds the byte boundary an attach
                // snapshots the screen at; the same bytes then go to the
                // attachment, so no output is lost or repeated.
                let mut emulator = lock(emulator);
                emulator.process(&buffer[..read]);
                attach.push(&buffer[..read]);
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                let ended = stop.load(Ordering::SeqCst)
                    || end_marker.is_some_and(|marker| marker.is_file());
                if ended {
                    let started = *drain_started.get_or_insert_with(Instant::now);
                    if started.elapsed() >= DRAIN_CAP || last_data.elapsed() >= IDLE_GRACE {
                        return None;
                    }
                }
                std::thread::sleep(POLL_INTERVAL);
            }
            Err(error) if error.raw_os_error() == Some(rustix::io::Errno::IO.raw_os_error()) => {
                return None;
            }
            Err(error) => return Some(format!("cannot read the job's terminal: {error}")),
        }
    }
}

/// Fill the record's final fields from the wrapper's status and the output
/// note.
///
/// A forced kill is recorded as `Cancelled` with the last event `killed`,
/// whatever the wrapper reported, because the job ended on the agent's request
/// rather than by its own outcome. A cancel request alone does not make a job
/// cancelled: the command must also have ended because of the interrupt, by
/// `SIGINT` or with the conventional exit status 130. A command that ignored
/// the interrupt ends by its own outcome and the request is only mentioned in
/// `last_event`.
fn finish(record: &mut JobMeta, outcome: Outcome) {
    let Outcome {
        status,
        cancelled,
        killed,
        note,
        total_lines,
    } = outcome;
    record.total_lines = total_lines;
    let reason = status
        .error
        .clone()
        .or(note)
        .or_else(|| {
            status
                .signal
                .map(|signal| format!("the command was killed by signal {signal}"))
        })
        .or_else(|| {
            (status.exit.is_none() && status.signal.is_none())
                .then(|| "the job wrapper recorded no exit status".to_owned())
        });
    let ended_by_interrupt =
        cancelled && (status.signal == Some(libc::SIGINT) || status.exit == Some(CANCELLED_EXIT));
    record.exit = status.exit;
    record.signal = status.signal;
    record.ended_at_ms = Some(status.ended_at_ms);
    if killed {
        record.state = JobState::Cancelled;
        record.last_event = Some("killed".to_owned());
        record.reason = reason;
        return;
    }
    if ended_by_interrupt {
        record.state = JobState::Cancelled;
        record.last_event = Some(match record.exit {
            Some(code) => format!("cancelled (exit {code})"),
            None => "cancelled".to_owned(),
        });
        record.reason = reason;
        return;
    }
    record.state = if reason.is_none() && status.exit == Some(0) {
        JobState::Done
    } else {
        JobState::Failed
    };
    let mut event = match &reason {
        Some(reason) => reason.clone(),
        None => match status.exit {
            Some(code) => format!("exit {code}"),
            None => "ended".to_owned(),
        },
    };
    if cancelled {
        event.push_str(" after a cancel request");
    }
    record.last_event = Some(event);
    record.reason = reason;
}

/// A record for a job whose own record could not be read at all.
fn lost_record(job: &JobId) -> JobInfo {
    JobInfo {
        job: job.clone(),
        state: JobState::Failed,
        argv: Vec::new(),
        user_extra: None,
        cols: 0,
        rows: 0,
        created_at_ms: 0,
        started_at_ms: None,
        ended_at_ms: None,
        exit: None,
        total_lines: 0,
        last_event: Some("the job's record could not be read".to_owned()),
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn wait_changed<'a, T>(changed: &Condvar, state: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
    changed
        .wait(state)
        .unwrap_or_else(|poison| poison.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> JobId {
        JobId::new("1796350930472-3311241-000000")
    }

    fn dir() -> PathBuf {
        PathBuf::from("/var/lib/portuale-agent/jobs").join(job().as_str())
    }

    fn argv() -> Vec<String> {
        vec!["/usr/bin/emerge".to_owned(), "-p".to_owned()]
    }

    #[test]
    fn the_systemd_scope_wraps_the_wrapper() {
        let command = wrapper_command(
            JobScope::Systemd,
            Path::new("/usr/bin/portuale-agent"),
            &job(),
            &dir(),
            &argv(),
        );
        assert_eq!(command.get_program(), "systemd-run");
        let args: Vec<&str> = command
            .get_args()
            .map(|argument| argument.to_str().unwrap())
            .collect();
        assert_eq!(
            args,
            [
                "--quiet",
                "--scope",
                "--collect",
                "--unit=portuale-job-1796350930472-3311241-000000.scope",
                "--",
                "/usr/bin/portuale-agent",
                "job-exec",
                "/var/lib/portuale-agent/jobs/1796350930472-3311241-000000",
                "--",
                "/usr/bin/emerge",
                "-p",
            ]
        );
    }

    #[test]
    fn no_scope_runs_the_wrapper_directly() {
        let command = wrapper_command(
            JobScope::None,
            Path::new("/usr/bin/portuale-agent"),
            &job(),
            &dir(),
            &argv(),
        );
        assert_eq!(command.get_program(), "/usr/bin/portuale-agent");
        let args: Vec<&str> = command
            .get_args()
            .map(|argument| argument.to_str().unwrap())
            .collect();
        assert_eq!(
            args,
            [
                "job-exec",
                "/var/lib/portuale-agent/jobs/1796350930472-3311241-000000",
                "--",
                "/usr/bin/emerge",
                "-p",
            ]
        );
    }

    #[test]
    fn kill_command_names_the_scope() {
        let command = scope_kill_command(&job());
        assert_eq!(command.get_program(), "systemctl");
        let args: Vec<&str> = command
            .get_args()
            .map(|argument| argument.to_str().unwrap())
            .collect();
        assert_eq!(
            args,
            [
                "kill",
                "--signal=SIGKILL",
                "portuale-job-1796350930472-3311241-000000.scope",
            ]
        );
    }

    #[test]
    fn only_a_merger_program_makes_an_unknown_state_unsafe() {
        for program in ["emerge", "portuale", "mrg"] {
            assert!(merges(&[&format!("/usr/bin/{program}")]), "{program}");
        }
        for program in ["/bin/sh", "/bin/sleep", "/usr/bin/qcheck"] {
            assert!(!merges(&[program]), "{program} cannot merge");
        }
        assert!(!merges(&[]));
    }

    #[test]
    fn a_sestante_applet_decides_the_same_in_both_spellings() {
        for (applet, expected) in [
            ("revdep-rebuild", true),
            ("crossdev", true),
            ("catalyst", true),
            ("qcheck", false),
            ("dispatch-conf", false),
            ("etc-update", false),
            ("euse", false),
            ("eix-update", false),
            ("eclean-pkg", false),
            ("eclean-dist", false),
            ("profile", false),
        ] {
            let link = format!("/usr/bin/{applet}");
            assert_eq!(merges(&[&link]), expected, "{link}");
            assert_eq!(
                merges(&["/usr/bin/sestante", applet, "-q"]),
                expected,
                "sestante {applet}"
            );
        }
    }

    fn merges(argv: &[&str]) -> bool {
        merges_packages(
            &argv
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>(),
        )
    }

    #[test]
    fn both_scopes_force_the_terminal_type() {
        for scope in [JobScope::None, JobScope::Systemd] {
            let command = wrapper_command(
                scope,
                Path::new("/usr/bin/portuale-agent"),
                &job(),
                &dir(),
                &argv(),
            );
            let mut environment = command.get_envs();
            let (name, value) = environment.next().expect("the forced TERM");
            assert_eq!(name, std::ffi::OsStr::new("TERM"), "scope {scope:?}");
            assert_eq!(
                value,
                Some(std::ffi::OsStr::new(FORCED_TERM)),
                "scope {scope:?}"
            );
            assert!(environment.next().is_none(), "scope {scope:?}");
        }
    }
}
