//! The raw-output reader behind the `log` request.
//!
//! A `log` request is a byte range of the job's `pty.raw`, so a client can
//! download or reconstruct the output. The bytes travel inside the JSON
//! response as an array of numbers, which is the largest part of one protocol
//! frame; [`MAX_LOG_BYTES`] keeps the encoded answer under the 1 MiB frame
//! with room for the rest of the message. A longer request is truncated, and
//! the client asks again from the end of the bytes it got.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use portuale_agent_proto::{LogRequest, LogResponse};

use crate::error::Result;
use crate::meta::PTY_FILE;

/// The most bytes one `log` response carries.
///
/// The response sends each byte as a decimal number in a JSON array. The
/// heaviest byte, `255`, costs four characters (`255,`), so 255 KiB encodes to
/// 1,044,480 bytes, leaving about 4 KiB of the 1 MiB frame for the JSON
/// envelope and decimal counters.
pub const MAX_LOG_BYTES: usize = 255 * 1024;

/// Read the requested byte range of a job's raw PTY output.
///
/// `from_byte` past the end of the file reads nothing and reports the file's
/// size as the offset, and a `len` above [`MAX_LOG_BYTES`] is capped. The
/// `total_bytes` field is the file's size when it was opened, so a job that is
/// still writing can report more than the bytes this answer carries.
///
/// # Errors
///
/// Returns the failing open, seek or read error.
pub fn read(dir: &Path, request: &LogRequest) -> Result<LogResponse> {
    let mut file = File::open(dir.join(PTY_FILE))?;
    let total_bytes = file.metadata()?.len();
    let from_byte = request.from_byte.min(total_bytes);
    file.seek(SeekFrom::Start(from_byte))?;
    let wanted = (request.len as usize)
        .min(MAX_LOG_BYTES)
        .min((total_bytes - from_byte) as usize);
    let mut data = vec![0u8; wanted];
    let mut limited = file.take(wanted as u64);
    limited.read_exact(&mut data)?;
    Ok(LogResponse {
        from_byte,
        total_bytes,
        data,
    })
}
