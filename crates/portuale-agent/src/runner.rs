//! The FIFO job runner: one job at a time, each in its own PTY.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;

use portuale_agent_proto::{JobId, JobInfo, JobState, RunRequest};

use crate::error::{Error, Result};
use crate::ids::{new_job_id, now_ms};
use crate::meta::{self, JobMeta, JobStatus};
use crate::pty;

/// The runner owns the job queue and the one worker that drains it.
pub struct Runner {
    jobs_dir: PathBuf,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}

/// State shared with the worker thread.
struct Shared {
    jobs_dir: PathBuf,
    executable: PathBuf,
    state: Mutex<State>,
    changed: Condvar,
}

/// The queue and the results, under one lock.
#[derive(Default)]
struct State {
    known: HashSet<JobId>,
    queue: VecDeque<JobId>,
    running: Option<JobId>,
    finished: HashMap<JobId, JobInfo>,
    shutdown: bool,
}

/// What one attempt at running a job produced.
struct Outcome {
    status: JobStatus,
    /// A problem with recording the output, if any.
    note: Option<String>,
}

impl Runner {
    /// Start a runner on `jobs_dir`, the directory that holds one subdirectory
    /// per job. The wrapper is this process's own executable.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory cannot be created or the current
    /// executable cannot be found.
    pub fn new(jobs_dir: impl Into<PathBuf>) -> Result<Self> {
        Self::with_executable(jobs_dir, std::env::current_exe()?)
    }

    /// Start a runner whose wrapper is `executable`, for tests.
    ///
    /// # Errors
    ///
    /// Returns an error when the directory cannot be created or the worker
    /// thread cannot be started.
    pub fn with_executable(
        jobs_dir: impl Into<PathBuf>,
        executable: impl Into<PathBuf>,
    ) -> Result<Self> {
        let jobs_dir = jobs_dir.into();
        fs::create_dir_all(&jobs_dir)?;
        let shared = Arc::new(Shared {
            jobs_dir: jobs_dir.clone(),
            executable: executable.into(),
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        let worker = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("job-runner".to_owned())
                .spawn(move || dispatch(&shared))?
        };
        Ok(Self {
            jobs_dir,
            shared,
            worker: Some(worker),
        })
    }

    /// The directory holding the job subdirectories.
    pub fn jobs_dir(&self) -> &Path {
        &self.jobs_dir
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
    pub fn submit(&self, request: RunRequest) -> Result<JobInfo> {
        if request.argv.is_empty() {
            return Err(Error::EmptyArgv);
        }
        let job = new_job_id();
        let dir = self.job_dir(&job);
        fs::create_dir_all(&dir)?;
        File::create(dir.join(meta::PTY_FILE))?;
        let record = JobMeta::queued(job.clone(), request, now_ms());
        record.save(&dir)?;
        let info = record.info();
        {
            let mut state = lock(&self.shared.state);
            state.known.insert(job.clone());
            state.queue.push_back(job);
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
    /// # Errors
    ///
    /// Returns an error when the record is missing or cannot be decoded.
    pub fn info(&self, job: &JobId) -> Result<JobInfo> {
        Ok(JobMeta::load(&self.job_dir(job))?.info())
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
    }
}

/// The worker: take the oldest queued job, run it to its end, repeat.
fn dispatch(shared: &Arc<Shared>) {
    loop {
        let job = {
            let mut state = lock(&shared.state);
            loop {
                if state.shutdown {
                    return;
                }
                if let Some(job) = state.queue.pop_front() {
                    state.running = Some(job.clone());
                    break job;
                }
                state = wait_changed(&shared.changed, state);
            }
        };
        let info = run_job(shared, &job);
        {
            let mut state = lock(&shared.state);
            state.running = None;
            state.finished.insert(job, info);
            shared.changed.notify_all();
        }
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
    match attempt(&shared.executable, &dir, &mut record) {
        Ok(outcome) => finish(&mut record, outcome),
        Err(error) => {
            record.state = JobState::Failed;
            record.ended_at_ms = Some(now_ms());
            record.reason = Some(error.to_string());
            record.last_event = record.reason.clone();
        }
    }
    if let Err(error) = record.save(&dir) {
        eprintln!("portuale-agent: cannot record job {job}: {error}");
    }
    record.info()
}

/// Start the wrapper on a fresh PTY, copy its output, and read the status the
/// wrapper wrote once everything it started is gone.
fn attempt(executable: &Path, dir: &Path, record: &mut JobMeta) -> Result<Outcome> {
    let pair = pty::open(record.rows, record.cols)?;
    let mut wrapper = Command::new(executable);
    wrapper
        .arg("job-exec")
        .arg(dir)
        .arg("--")
        .args(&record.argv);
    let mut child = pty::spawn_in_new_session(&mut wrapper, &pair.slave)?;
    // The command keeps its own copies of the slave's descriptors; drop them
    // and ours, or the master never reports the job's end.
    drop(wrapper);
    drop(pair.slave);

    // Start draining the output before anything else can fail, so the job is
    // never left writing into a full PTY.
    let pty_path = dir.join(meta::PTY_FILE);
    let reader = {
        let master = pair.master;
        std::thread::Builder::new()
            .name("job-pty".to_owned())
            .spawn(move || pump(master, &pty_path))?
    };

    record.state = JobState::Running;
    record.started_at_ms = Some(now_ms());
    record.wrapper_pid = Some(child.id());
    record.last_event = Some("running".to_owned());
    record.save(dir)?;

    let wrapper_end = child.wait()?;
    let note = reader
        .join()
        .unwrap_or_else(|_| Some("the output thread panicked".to_owned()));
    let status = JobStatus::load(dir).unwrap_or_else(|_| JobStatus {
        error: Some(format!(
            "the job wrapper exited with {wrapper_end} without recording the job's status"
        )),
        ended_at_ms: now_ms(),
        ..JobStatus::default()
    });
    Ok(Outcome { status, note })
}

/// Copy the master side of the PTY into `pty.raw` until the last slave closes.
///
/// A read error other than the hangup an emptied PTY reports is returned as a
/// short note, so the job's record says the output is incomplete.
fn pump(mut master: File, path: &Path) -> Option<String> {
    let mut sink = match File::create(path) {
        Ok(sink) => sink,
        Err(error) => return Some(format!("cannot create {}: {error}", path.display())),
    };
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match master.read(&mut buffer) {
            Ok(0) => return None,
            Ok(read) => {
                if let Err(error) = sink.write_all(&buffer[..read]) {
                    return Some(format!("cannot write {}: {error}", path.display()));
                }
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
fn finish(record: &mut JobMeta, outcome: Outcome) {
    let status = outcome.status;
    let reason = status
        .error
        .clone()
        .or(outcome.note)
        .or_else(|| {
            status
                .signal
                .map(|signal| format!("the command was killed by signal {signal}"))
        })
        .or_else(|| {
            (status.exit.is_none() && status.signal.is_none())
                .then(|| "the job wrapper recorded no exit status".to_owned())
        });
    record.exit = status.exit;
    record.signal = status.signal;
    record.ended_at_ms = Some(status.ended_at_ms);
    record.state = if reason.is_none() && status.exit == Some(0) {
        JobState::Done
    } else {
        JobState::Failed
    };
    record.last_event = Some(match &reason {
        Some(reason) => reason.clone(),
        None => match status.exit {
            Some(code) => format!("exit {code}"),
            None => "ended".to_owned(),
        },
    });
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
