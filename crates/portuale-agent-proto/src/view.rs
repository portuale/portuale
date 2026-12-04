//! Terminal views: a window over a job's frozen lines and active screen.

use serde::{Deserialize, Serialize};

use crate::job::JobId;
use crate::line::Line;

/// Identifier of an open view, assigned by the agent.
///
/// Views live only as long as the agent does; the number carries no path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ViewId(u64);

impl ViewId {
    /// Wrap the number the agent allocated.
    pub fn new(id: u64) -> Self {
        Self(id)
    }

    /// The number as a plain integer.
    pub fn get(self) -> u64 {
        self.0
    }
}

impl core::fmt::Display for ViewId {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

impl From<u64> for ViewId {
    fn from(id: u64) -> Self {
        Self(id)
    }
}

/// Where a view's window starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// Follow the end of the output.
    Tail,
    /// Start at this line, counting frozen lines and then the active screen.
    Line(u64),
}

/// Whether a view follows the end of the output or sits still in the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    /// The window moved with new output since the previous frame.
    Tail,
    /// The window stays where the client put it.
    Fixed,
}

/// A `view` request: open a window and get a full frame first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewRequest {
    /// The job to watch.
    pub job: JobId,
    /// Where the window starts.
    pub anchor: Anchor,
    /// How many lines the window shows.
    pub rows: u16,
    /// At most this many frames per second; 0 means only on request.
    pub max_fps: u16,
}

/// A `view_move` request: scroll the window.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewMoveRequest {
    /// The view to move.
    pub view: ViewId,
    /// The new start of the window.
    pub anchor: Anchor,
    /// The new number of visible lines.
    pub rows: u16,
}

/// A `view_rate` request: change a view's frame rate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewRateRequest {
    /// The view to change.
    pub view: ViewId,
    /// New frames per second; 0 means only on request.
    pub max_fps: u16,
}

/// One frame sent to a view.
///
/// The first frame after `view` is complete; later ones carry only the lines
/// that changed since the previous frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewFrame {
    /// The view this frame belongs to.
    pub view: ViewId,
    /// Frame counter for this view, starting at 0.
    pub seq: u64,
    /// Lines the job has produced in total.
    pub total_lines: u64,
    /// Line number of `lines[0]`.
    pub first_line: u64,
    /// `(line number, encoded line)` pairs.
    pub lines: Vec<(u64, Line)>,
    /// Where the cursor is, when it is on screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Cursor>,
    /// Whether the window follows new output.
    pub mode: ViewMode,
}

/// Cursor position inside a view's window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cursor {
    /// Row inside the window, from the top.
    pub row: u16,
    /// Column, from the left.
    pub col: u16,
    /// Whether the terminal shows the cursor at all.
    pub visible: bool,
}
