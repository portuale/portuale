//! The per-job `meta.json` and `status.json` files.

use std::fs;
use std::path::{Path, PathBuf};

use portuale_agent_proto::{JobId, JobInfo, JobState, RunRequest};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// The newest `meta.json` layout this agent reads.
pub const FORMAT_VERSION: u32 = 2;

/// The layout a record without terminal resizes keeps.
const BASE_FORMAT_VERSION: u32 = 1;

/// The file holding a job's record, inside its directory.
pub const META_FILE: &str = "meta.json";

/// The file the wrapper writes the command's status into, inside the job
/// directory.
pub const STATUS_FILE: &str = "status.json";

/// The file holding the job's raw PTY stream, inside its directory.
pub const PTY_FILE: &str = "pty.raw";

/// The file holding the job's frozen terminal rows, inside its directory.
pub const LINES_FILE: &str = "lines.dat";

/// The file holding the byte offset of every frozen row in `lines.dat`.
pub const LINES_INDEX_FILE: &str = "lines.idx";

/// The file holding the rows still on screen when the job ended, encoded like
/// `lines.dat`.
pub const SCREEN_FILE: &str = "screen.dat";

/// One terminal size a client asked for while the job ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resize {
    /// How many output bytes the emulator had processed when the size changed.
    pub at_byte: u64,
    /// New height in rows.
    pub rows: u16,
    /// New width in columns.
    pub cols: u16,
}

/// Everything the agent records about one job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobMeta {
    /// The layout version, so an upgraded agent can read what an older one
    /// wrote.
    pub format_version: u32,
    /// The job this record describes.
    pub job: JobId,
    /// Current lifecycle state.
    pub state: JobState,
    /// The argument vector as executed, agent-added options included.
    pub argv: Vec<String>,
    /// Indices into `argv` that came from the client's free text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_extra: Option<Vec<usize>>,
    /// Options the agent added to the client's argv.
    #[serde(default)]
    pub added_options: Vec<String>,
    /// PTY width in columns.
    pub cols: u16,
    /// PTY height in rows.
    pub rows: u16,
    /// The terminal sizes a client asked for while the job ran, in order, with
    /// the output byte each took effect at. The starting size above is kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resizes: Vec<Resize>,
    /// When the agent accepted the job, in milliseconds since the Unix epoch.
    pub created_at_ms: u64,
    /// When the wrapper started the command, in milliseconds since the Unix
    /// epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    /// When the command ended, in milliseconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    /// The wrapper process the agent spawned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrapper_pid: Option<u32>,
    /// The command's exit code, when it exited normally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    /// The signal that ended the command, when it did not exit normally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    /// Why the job failed or could not be started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// How many lines the job produced: frozen rows plus the non-empty rows
    /// left on screen when it ended.
    #[serde(default)]
    pub total_lines: u64,
    /// A short description of the last state change, for the UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event: Option<String>,
}

impl JobMeta {
    /// The `queued` record for a freshly accepted request.
    pub fn queued(
        job: JobId,
        request: RunRequest,
        added_options: Vec<String>,
        created_at_ms: u64,
    ) -> Self {
        Self {
            format_version: BASE_FORMAT_VERSION,
            job,
            state: JobState::Queued,
            argv: request.argv,
            user_extra: request.user_extra,
            added_options,
            cols: request.cols,
            rows: request.rows,
            resizes: Vec::new(),
            created_at_ms,
            started_at_ms: None,
            ended_at_ms: None,
            wrapper_pid: None,
            exit: None,
            signal: None,
            reason: None,
            total_lines: 0,
            last_event: Some("queued".to_owned()),
        }
    }

    /// The view of this job the protocol returns.
    pub fn info(&self) -> JobInfo {
        // The record keeps the size the job started at; a client asked for the
        // current one, which is the last resize.
        let (rows, cols) = self
            .resizes
            .last()
            .map_or((self.rows, self.cols), |resize| (resize.rows, resize.cols));
        JobInfo {
            job: self.job.clone(),
            state: self.state,
            argv: self.argv.clone(),
            user_extra: self.user_extra.clone(),
            cols,
            rows,
            created_at_ms: self.created_at_ms,
            started_at_ms: self.started_at_ms,
            ended_at_ms: self.ended_at_ms,
            exit: self.exit,
            total_lines: self.total_lines,
            last_event: self.last_event.clone(),
        }
    }

    /// Read the record from a job directory.
    pub fn load(dir: &Path) -> Result<Self> {
        let bytes = fs::read(dir.join(META_FILE))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Write the record into a job directory, atomically.
    ///
    /// A record that holds a resize is written as version 2; one without keeps
    /// version 1, so an older agent marks only the resized jobs as newer
    /// instead of replaying them at the wrong size.
    pub fn save(&self, dir: &Path) -> Result<()> {
        let version = if self.resizes.is_empty() {
            BASE_FORMAT_VERSION
        } else {
            FORMAT_VERSION
        };
        let mut value = serde_json::to_value(self)?;
        value["format_version"] = serde_json::Value::from(version);
        write_atomic(&dir.join(META_FILE), &serde_json::to_vec_pretty(&value)?)
    }
}

/// What the wrapper records about the command it ran.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobStatus {
    /// The command's exit code, when it exited normally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    /// The signal that ended the command, when it did not exit normally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    /// Why the command could not be started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When the command ended, in milliseconds since the Unix epoch.
    pub ended_at_ms: u64,
}

impl JobStatus {
    /// Read the status from a job directory.
    pub fn load(dir: &Path) -> Result<Self> {
        let bytes = fs::read(dir.join(STATUS_FILE))?;
        Ok(serde_json::from_slice(&bytes)?)
    }

    /// Write the status into a job directory, atomically.
    pub fn save(&self, dir: &Path) -> Result<()> {
        write_atomic(&dir.join(STATUS_FILE), &serde_json::to_vec_pretty(self)?)
    }
}

/// The directory holding one job's files.
pub fn job_dir(jobs_dir: &Path, job: &JobId) -> PathBuf {
    jobs_dir.join(job.as_str())
}

/// Whether an identifier can name one job directory: a non-empty plain name
/// with no path separator, so a client cannot address anything outside the job
/// root through it.
pub fn valid_job_id(job: &JobId) -> bool {
    !job.as_str().is_empty()
        && job
            .as_str()
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

/// Write `bytes` to `path` through a temporary file in the same directory, so a
/// reader never sees a partial file.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, bytes)?;
    match fs::rename(&temporary, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(Error::Io(error))
        }
    }
}
