//! Requests, responses and the error shapes of the control protocol.

use serde::{Deserialize, Serialize};

use crate::job::{JobId, JobInfo, JobState, LogRequest, LogResponse, RunRequest};
use crate::view::{ViewFrame, ViewId, ViewMoveRequest, ViewRateRequest, ViewRequest};

/// One request from a client to the agent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Start a job.
    Run(RunRequest),
    /// List every job the agent knows about.
    List,
    /// Report one job.
    Get {
        /// The job to report.
        job: JobId,
    },
    /// Send an interrupt to a running job.
    Cancel {
        /// The job to interrupt.
        job: JobId,
    },
    /// Kill a running job and every process it started.
    Kill {
        /// The job to kill.
        job: JobId,
    },
    /// Open a terminal view.
    View(ViewRequest),
    /// Scroll an open view.
    ViewMove(ViewMoveRequest),
    /// Change an open view's frame rate.
    ViewRate(ViewRateRequest),
    /// Close a view.
    ViewClose {
        /// The view to close.
        view: ViewId,
    },
    /// Read a slice of a job's raw PTY output.
    Log(LogRequest),
}

/// The agent's answer to a request, or a frame pushed to a view.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum Response {
    /// `run` was accepted; the job is queued.
    Run {
        /// The new job.
        job: JobId,
    },
    /// Every job, newest first.
    List {
        /// The job records.
        jobs: Vec<JobInfo>,
    },
    /// One job.
    Get {
        /// The job record.
        job: JobInfo,
    },
    /// The interrupt was delivered.
    Cancel {
        /// The job that was interrupted.
        job: JobId,
        /// Its state right after the interrupt.
        state: JobState,
    },
    /// The kill was requested and the job is ending.
    Kill {
        /// The job that was killed.
        job: JobId,
        /// Its state right after the request.
        state: JobState,
    },
    /// A view is open; a full [`ViewFrame`] follows.
    View {
        /// The new view.
        view: ViewId,
    },
    /// A view frame: complete on the first one, changed lines later.
    ViewFrame(ViewFrame),
    /// `view_move` was applied.
    ViewMove,
    /// `view_rate` was applied.
    ViewRate,
    /// `view_close` was applied.
    ViewClose,
    /// A slice of the job's raw output.
    Log(LogResponse),
    /// The request was refused.
    Error(ProtocolError),
}

/// Why the agent refused a request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum ProtocolError {
    /// The applet or one of its options is not in the allowlist.
    NotAllowed,
    /// The request is malformed, or names a job or view that does not exist.
    Invalid,
    /// One argv token was refused; the client shows the reason under that
    /// token of the free-text field.
    InvalidArg(InvalidArg),
    /// The request was valid but the agent will not carry it out; `reason`
    /// says why, in a sentence a person can read.
    Refused {
        /// Why the agent refused, for the person who asked.
        reason: String,
    },
}

/// The token that broke a `run` request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InvalidArg {
    /// Index into the request's `argv`.
    pub index: usize,
    /// The token as the client sent it.
    pub token: String,
    /// Why the allowlist refused it.
    pub reason: String,
}
