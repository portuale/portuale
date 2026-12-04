//! Identity and lifecycle of jobs, and the `run`/`log` messages around them.

use serde::{Deserialize, Serialize};

/// Opaque identifier of a job, assigned by the agent.
///
/// It is a directory name under the job root, never a path the client could
/// use, so a remote client sees the same value as a local one.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(String);

impl JobId {
    /// Wrap an identifier produced by the agent.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// The identifier as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for JobId {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for JobId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl From<&str> for JobId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

/// Where a job is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Accepted, waiting for the one job slot.
    Queued,
    /// The child process is running.
    Running,
    /// The child exited successfully.
    Done,
    /// The child exited with a failure status.
    Failed,
    /// The child was interrupted by `cancel`.
    Cancelled,
    /// The job still runs but the agent lost its output (it restarted).
    Orphaned,
}

/// A `run` request: what to execute and the size of its terminal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRequest {
    /// The full argument vector, `argv[0]` first. Never a shell line.
    pub argv: Vec<String>,
    /// Indices into `argv` of the tokens that came from the client's free-text
    /// field, so `meta.json` can show which arguments the user typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_extra: Option<Vec<usize>>,
    /// PTY width in columns.
    pub cols: u16,
    /// PTY height in rows.
    pub rows: u16,
    /// Names of extra environment variables the client asks the job to see.
    /// Values never travel in a request: the job's environment is the
    /// service's, not the client's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env_allow: Option<Vec<String>>,
}

/// What `list` returns per job and `get` returns for one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobInfo {
    /// The job this record describes.
    pub job: JobId,
    /// Current lifecycle state.
    pub state: JobState,
    /// The argument vector the job was started with, agent-added options
    /// included.
    pub argv: Vec<String>,
    /// Indices into `argv` that came from the client's free text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_extra: Option<Vec<usize>>,
    /// PTY width in columns.
    pub cols: u16,
    /// PTY height in rows.
    pub rows: u16,
    /// When the agent accepted the job, in milliseconds since the Unix epoch.
    pub created_at_ms: u64,
    /// When the child started, in milliseconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at_ms: Option<u64>,
    /// When the job ended, in milliseconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at_ms: Option<u64>,
    /// The child's exit code, once it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    /// How many lines the job has produced in total, frozen and on screen.
    pub total_lines: u64,
    /// A short description of the most recent state change, for the UI.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_event: Option<String>,
}

/// A `log` request: a raw slice of the job's PTY output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogRequest {
    /// The job whose output to read.
    pub job: JobId,
    /// Offset in `pty.raw`, in bytes.
    pub from_byte: u64,
    /// How many bytes to read at most.
    pub len: u32,
}

/// The answer to `log`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogResponse {
    /// Offset of `data` in `pty.raw`.
    pub from_byte: u64,
    /// Total size of `pty.raw` at the time of the read.
    pub total_bytes: u64,
    /// The raw PTY bytes. v0 sends them as a JSON number array; a later slice
    /// may put them outside the JSON payload.
    pub data: Vec<u8>,
}
