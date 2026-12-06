//! The error type shared by the job runner and the wrapper.

use std::fmt;
use std::io;

use portuale_agent_proto::{JobId, ViewId};

/// A failure in the job runner or the job wrapper.
#[derive(Debug)]
pub enum Error {
    /// A file, process or terminal operation failed.
    Io(io::Error),
    /// A `meta.json` or `status.json` file could not be encoded or decoded.
    Json(serde_json::Error),
    /// A run request carried no argument vector.
    EmptyArgv,
    /// The runner has no record of this job.
    UnknownJob(JobId),
    /// No open view has this identifier, or it was already closed.
    UnknownView(ViewId),
    /// The runner knows the job but it is not the one running now.
    JobNotRunning(JobId),
    /// Another client already holds this job's one attachment.
    AttachBusy(JobId),
    /// A forced kill was refused because the job is writing a package into
    /// `$ROOT`.
    KillRefusedInMerge,
    /// The runner stopped before the job reached a terminal state.
    RunnerStopped,
    /// A job has no frozen line with this index.
    NoSuchLine(u64),
    /// No listening socket was inherited from systemd and no path was given.
    NoListeningSocket,
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "{error}"),
            Self::Json(error) => write!(formatter, "job file is not valid JSON: {error}"),
            Self::EmptyArgv => write!(formatter, "a run request must name a command"),
            Self::UnknownJob(job) => write!(formatter, "unknown job {job}"),
            Self::UnknownView(view) => write!(formatter, "unknown view {view}"),
            Self::JobNotRunning(job) => write!(formatter, "job {job} is not running"),
            Self::AttachBusy(job) => write!(formatter, "job {job} is already attached"),
            Self::KillRefusedInMerge => write!(formatter, "job is merging a package; use cancel"),
            Self::RunnerStopped => write!(formatter, "the job runner stopped"),
            Self::NoSuchLine(index) => write!(formatter, "no frozen line {index}"),
            Self::NoListeningSocket => write!(
                formatter,
                "no listening socket: start under systemd socket activation or pass --socket"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            Self::EmptyArgv
            | Self::UnknownJob(_)
            | Self::UnknownView(_)
            | Self::JobNotRunning(_)
            | Self::AttachBusy(_)
            | Self::KillRefusedInMerge
            | Self::RunnerStopped
            | Self::NoSuchLine(_)
            | Self::NoListeningSocket => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl From<rustix::io::Errno> for Error {
    fn from(error: rustix::io::Errno) -> Self {
        Self::Io(error.into())
    }
}

/// The result type of this crate.
pub type Result<T> = std::result::Result<T, Error>;
