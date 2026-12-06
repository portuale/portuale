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
    /// Type bytes into a running job's terminal.
    Input {
        /// The job to type into.
        job: JobId,
        /// The bytes to write, base64-encoded.
        data: String,
    },
    /// Answer a running job's prompt with one line of text.
    Answer {
        /// The job to answer.
        job: JobId,
        /// The line to write, without its newline.
        text: String,
    },
    /// Change a running job's terminal size.
    Resize {
        /// The job whose terminal to resize.
        job: JobId,
        /// New height in rows.
        rows: u16,
        /// New width in columns.
        cols: u16,
    },
    /// Attach this connection to a running job's terminal.
    Attach {
        /// The job to attach to.
        job: JobId,
    },
    /// Type raw bytes into the attached job's terminal.
    AttachInput {
        /// The bytes to write, base64-encoded.
        data: String,
    },
    /// Stop the attachment this connection holds.
    Detach,
    /// Ask for a stream of job-state events on this connection.
    SubscribeEvents {
        /// Only this job's events; every job's when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        job: Option<JobId>,
    },
    /// Stop the event stream this connection subscribed to.
    UnsubscribeEvents,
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
    /// The input was written to the job's terminal.
    Input {
        /// The job that received it.
        job: JobId,
    },
    /// The answer was written to the job's terminal.
    Answer {
        /// The job that received it.
        job: JobId,
    },
    /// The terminal's new size.
    Resize {
        /// The job that was resized.
        job: JobId,
        /// Its new height in rows.
        rows: u16,
        /// Its new width in columns.
        cols: u16,
    },
    /// The terminal is attached; the current screen follows.
    Attach {
        /// The terminal's height in rows.
        rows: u16,
        /// The terminal's width in columns.
        cols: u16,
        /// The screen as formatted text, so the client starts correct.
        screen: String,
    },
    /// Raw terminal output pushed to an attached client.
    AttachData {
        /// The output bytes, base64-encoded.
        data: String,
    },
    /// The attached job ended; the attachment is over.
    AttachEnd {
        /// The job's final state.
        state: JobState,
    },
    /// The attachment was released.
    Detach,
    /// The event stream is open; [`Response::Event`] frames follow.
    SubscribeEvents,
    /// The event stream is closed.
    UnsubscribeEvents,
    /// One job-state event pushed to a subscribed client.
    Event(JobEvent),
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

/// One event pushed to a client that subscribed to job states.
///
/// The inner tag is required because [`Response`] is internally tagged and a
/// unit variant could not be serialised inside it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum JobEvent {
    /// A job reached `state`.
    State {
        /// The job that changed.
        job: JobId,
        /// Its new state.
        state: JobState,
    },
    /// One structured event line the job wrote to its event pipe, exactly as
    /// written (`plan`, `pkg_start`, `phase`, …). View frames are not
    /// forwarded: a client that needs the screen asks for `view`.
    Raw {
        /// The job that wrote the line.
        job: JobId,
        /// The line without its newline.
        line: String,
    },
    /// The subscription was cut because the client did not keep up; the
    /// client resyncs with `list` and subscribes again.
    Lagged,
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
    /// Another client holds this job's exclusive write slot, or the job is
    /// already attached.
    Busy,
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
