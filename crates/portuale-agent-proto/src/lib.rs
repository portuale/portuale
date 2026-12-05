//! Wire types and framing shared by the portuale agent and its clients.
//!
//! The protocol has two layers: control messages ([`Request`], [`Response`])
//! and terminal view frames ([`ViewFrame`]) carried as [`line`] encodings.
//! Control messages are JSON; the frames' exact byte form is fixed in a later
//! slice, and nothing here assumes it. Both travel as `u32` length-prefixed
//! frames over any byte stream ([`frame`]), so nothing here assumes a Unix
//! socket either.
//!
//! Only the commands modelled so far are named here: `run`, `list`, `get`,
//! `cancel`, `kill`, `input`, `answer`, `resize`, `attach`, `attach_input`,
//! `detach`, `subscribe_events`, `unsubscribe_events`, `view`, `view_move`,
//! `view_rate`, `view_close` and `log`.

pub mod base64;
pub mod frame;
pub mod job;
pub mod line;
pub mod message;
pub mod split;
pub mod validate;
pub mod view;

/// The most decoded bytes one `input` request may carry.
pub const MAX_INPUT_BYTES: usize = 4096;

pub use frame::{
    DEFAULT_MAX_FRAME_BYTES, FrameError, read_frame, read_frame_with_cap, write_frame,
    write_frame_with_cap,
};
pub use job::{JobId, JobInfo, JobState, LogRequest, LogResponse, RunRequest};
pub use line::{Attrs, Color, Line, StyleRun};
pub use message::{InvalidArg, JobEvent, ProtocolError, Request, Response};
pub use split::split_user_extra;
pub use validate::{
    ALLOWED, ALLOWLIST_EXAMPLES, JobClass, RULES, Validated, ValidatedOption, rule_name,
    rule_options, validate_argv,
};
pub use view::{
    Anchor, Cursor, ViewFrame, ViewId, ViewMode, ViewMoveRequest, ViewRateRequest, ViewRequest,
};

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

/// Serialise one control message as the payload of a frame.
///
/// # Errors
///
/// Returns the serializer's error when the value cannot be represented as
/// JSON (it never can for the types in this crate).
pub fn encode_json<T: Serialize>(value: &T) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec(value)
}

/// Parse one control message from a frame payload.
///
/// # Errors
///
/// Returns the parser's error when the payload is not valid JSON for `T`.
pub fn decode_json<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, serde_json::Error> {
    serde_json::from_slice(bytes)
}
