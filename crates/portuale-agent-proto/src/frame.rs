//! `u32` length-prefixed framing over any byte stream.
//!
//! Each frame is a 4-byte big-endian payload length followed by the payload.
//! The encoding knows nothing about sockets, so it serves a Unix socket, a TLS
//! stream or a pipe alike. A declared length above the cap is refused before
//! the payload buffer is allocated.

use std::fmt;
use std::io;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The largest frame the agent accepts or sends when no other cap is given.
pub const DEFAULT_MAX_FRAME_BYTES: usize = 1024 * 1024;

/// A framing failure.
#[derive(Debug)]
pub enum FrameError {
    /// The stream failed while reading the prefix or the payload.
    Io(io::Error),
    /// The declared length is above the cap; nothing was allocated for it.
    TooLarge {
        /// The length that was declared or requested, in bytes.
        declared: usize,
        /// The cap in force.
        max: usize,
    },
    /// The stream ended before the declared payload was complete.
    Truncated {
        /// The length the prefix declared, in bytes.
        declared: usize,
    },
}

impl fmt::Display for FrameError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "frame I/O failed: {error}"),
            Self::TooLarge { declared, max } => {
                write!(
                    formatter,
                    "frame of {declared} bytes exceeds the {max}-byte cap"
                )
            }
            Self::Truncated { declared } => {
                write!(formatter, "stream ended inside a {declared}-byte frame")
            }
        }
    }
}

impl std::error::Error for FrameError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::TooLarge { .. } | Self::Truncated { .. } => None,
        }
    }
}

impl From<io::Error> for FrameError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Read one frame with the default cap.
///
/// # Errors
///
/// Returns [`FrameError`] on an I/O failure, a declared length above
/// [`DEFAULT_MAX_FRAME_BYTES`], or a stream that ends mid-frame.
pub async fn read_frame<R>(reader: &mut R) -> Result<Vec<u8>, FrameError>
where
    R: AsyncRead + Unpin,
{
    read_frame_with_cap(reader, DEFAULT_MAX_FRAME_BYTES).await
}

/// Read one frame, refusing a declared length above `max`.
///
/// # Errors
///
/// Same as [`read_frame`], with `max` in place of the default cap.
pub async fn read_frame_with_cap<R>(reader: &mut R, max: usize) -> Result<Vec<u8>, FrameError>
where
    R: AsyncRead + Unpin,
{
    let mut prefix = [0u8; 4];
    reader.read_exact(&mut prefix).await?;
    let declared = u32::from_be_bytes(prefix) as usize;
    if declared > max {
        return Err(FrameError::TooLarge { declared, max });
    }
    let mut payload = vec![0u8; declared];
    if let Err(error) = reader.read_exact(&mut payload).await {
        if error.kind() == io::ErrorKind::UnexpectedEof {
            return Err(FrameError::Truncated { declared });
        }
        return Err(FrameError::Io(error));
    }
    Ok(payload)
}

/// Write one frame with the default cap.
///
/// # Errors
///
/// Returns [`FrameError`] when the payload is above
/// [`DEFAULT_MAX_FRAME_BYTES`] or the stream fails.
pub async fn write_frame<W>(writer: &mut W, payload: &[u8]) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    write_frame_with_cap(writer, payload, DEFAULT_MAX_FRAME_BYTES).await
}

/// Write one frame, refusing a payload longer than `max`.
///
/// # Errors
///
/// Same as [`write_frame`], with `max` in place of the default cap.
pub async fn write_frame_with_cap<W>(
    writer: &mut W,
    payload: &[u8],
    max: usize,
) -> Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    if payload.len() > max {
        return Err(FrameError::TooLarge {
            declared: payload.len(),
            max,
        });
    }
    let len = u32::try_from(payload.len()).map_err(|_| FrameError::TooLarge {
        declared: payload.len(),
        max,
    })?;
    writer.write_all(&len.to_be_bytes()).await?;
    writer.write_all(payload).await?;
    writer.flush().await?;
    Ok(())
}
