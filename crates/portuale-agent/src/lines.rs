//! The frozen-line store: `lines.dat` holds one encoded line per frozen
//! terminal row, `lines.idx` the byte offset of each.
//!
//! `lines.dat` is newline-delimited compact JSON: one [`Line`] object per
//! physical row, each followed by `\n`. JSON escapes a newline inside the text,
//! so a record never spans a raw newline and a reader can stop at the first
//! one. `lines.idx` is a headerless sequence of little-endian `u64` values:
//! `lines.idx[k]` is the byte offset in `lines.dat` where row `k`'s JSON
//! begins. The index's length divided by 8 is the frozen-line count, so row `k`
//! costs one seek in each file whatever the size of the log.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;

use portuale_agent_proto::Line;

use crate::error::{Error, Result};
use crate::meta::{LINES_FILE, LINES_INDEX_FILE};

/// How many bytes one index entry takes.
const ENTRY: u64 = 8;

/// The two freeze files of one job, opened for appending.
pub struct FrozenLines {
    dat: File,
    idx: File,
    /// How many lines the index holds, this session's included.
    count: u64,
    /// The byte length `lines.dat` had when this value was opened or wrote its
    /// last line.
    dat_len: u64,
}

impl FrozenLines {
    /// Create empty freeze files, replacing any that exist.
    ///
    /// # Errors
    ///
    /// Returns the failing file operation.
    pub fn create(dir: &Path) -> Result<Self> {
        let dat = File::create(dir.join(LINES_FILE))?;
        let idx = File::create(dir.join(LINES_INDEX_FILE))?;
        Ok(Self {
            dat,
            idx,
            count: 0,
            dat_len: 0,
        })
    }

    /// Open the existing freeze files for appending, as a replay does.
    ///
    /// A crash can leave a torn tail behind: a partial index entry is dropped,
    /// and a record whose newline never reached the disk is terminated so the
    /// next append starts a record of its own. The count is the index's length
    /// divided by 8, so a record written without an index entry stays on disk
    /// but is never read.
    ///
    /// # Errors
    ///
    /// Returns the failing file operation when either file is missing or
    /// cannot be read.
    pub fn open(dir: &Path) -> Result<Self> {
        let idx = OpenOptions::new()
            .read(true)
            .append(true)
            .open(dir.join(LINES_INDEX_FILE))?;
        let index_len = idx.metadata()?.len();
        let count = index_len / ENTRY;
        if index_len % ENTRY != 0 {
            idx.set_len(count * ENTRY)?;
        }

        let mut dat = OpenOptions::new()
            .read(true)
            .append(true)
            .open(dir.join(LINES_FILE))?;
        let mut dat_len = dat.metadata()?.len();
        if dat_len > 0 {
            let mut last = [0u8; 1];
            dat.seek(SeekFrom::Start(dat_len - 1))?;
            dat.read_exact(&mut last)?;
            if last[0] != b'\n' {
                dat.write_all(b"\n")?;
                dat_len += 1;
            }
        }
        Ok(Self {
            dat,
            idx,
            count,
            dat_len,
        })
    }

    /// How many rows the index holds, this session's appends included.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// Append one encoded line and record its offset.
    ///
    /// # Errors
    ///
    /// Returns the failing write or serialisation error.
    pub fn append(&mut self, line: &Line) -> Result<()> {
        let json = serde_json::to_vec(line)?;
        let offset = self.dat_len;
        self.dat.write_all(&json)?;
        self.dat.write_all(b"\n")?;
        self.idx.write_all(&offset.to_le_bytes())?;
        self.dat_len = offset + json.len() as u64 + 1;
        self.count += 1;
        Ok(())
    }

    /// Read back row `index` exactly as it was frozen.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchLine`] when `index` is past the frozen line
    /// count, and the failing seek, read or decode error otherwise.
    pub fn get(&mut self, index: u64) -> Result<Line> {
        if index >= self.count {
            return Err(Error::NoSuchLine(index));
        }
        self.idx.seek(SeekFrom::Start(index * ENTRY))?;
        let mut entry = [0u8; ENTRY as usize];
        self.idx.read_exact(&mut entry)?;
        let offset = u64::from_le_bytes(entry);
        let mut reader = BufReader::new(&self.dat);
        reader.seek(SeekFrom::Start(offset))?;
        let mut record = Vec::new();
        let read = reader.read_until(b'\n', &mut record)?;
        if read == 0 {
            return Err(Error::NoSuchLine(index));
        }
        if record.last() == Some(&b'\n') {
            record.pop();
        }
        Ok(serde_json::from_slice(&record)?)
    }
}

/// How many frozen lines a job's index holds, without opening it for writing.
/// A job directory from before the freeze files existed has none.
///
/// # Errors
///
/// Returns the failing file operation when the index exists but cannot be read.
pub fn frozen_count(dir: &Path) -> Result<u64> {
    match std::fs::metadata(dir.join(LINES_INDEX_FILE)) {
        Ok(metadata) => Ok(metadata.len() / ENTRY),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(0),
        Err(error) => Err(Error::Io(error)),
    }
}
