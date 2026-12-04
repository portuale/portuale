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
use crate::meta::{LINES_FILE, LINES_INDEX_FILE, SCREEN_FILE};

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
        read_at(&self.dat, &self.idx, index)
    }
}

/// Read-only access to a job's freeze files, addressed by line number.
///
/// A view keeps one of these for as long as it is open. Unlike [`FrozenLines`]
/// it never repairs a torn tail and never appends, so a reader cannot change
/// what the job recorded.
pub struct FrozenReader {
    dat: File,
    idx: File,
}

impl FrozenReader {
    /// Open a job's freeze files for reading.
    ///
    /// # Errors
    ///
    /// Returns the failing file operation when either file cannot be opened.
    pub fn open(dir: &Path) -> Result<Self> {
        Ok(Self {
            dat: File::open(dir.join(LINES_FILE))?,
            idx: File::open(dir.join(LINES_INDEX_FILE))?,
        })
    }

    /// Read row `index` through the index, without scanning the rows before it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NoSuchLine`] when the index has no entry for `index`,
    /// and the failing seek, read or decode error otherwise.
    pub fn get(&mut self, index: u64) -> Result<Line> {
        read_at(&self.dat, &self.idx, index)
    }
}

/// Read one encoded row through the index, the one seek each file costs.
fn read_at(dat: &File, idx: &File, index: u64) -> Result<Line> {
    let mut entry = [0u8; ENTRY as usize];
    {
        let mut idx = idx;
        idx.seek(SeekFrom::Start(index * ENTRY))?;
        match idx.read_exact(&mut entry) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Err(Error::NoSuchLine(index));
            }
            Err(error) => return Err(Error::Io(error)),
        }
    }
    let offset = u64::from_le_bytes(entry);
    let mut reader = BufReader::new(dat);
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

/// Write the rows still on screen when a job ended, one encoded [`Line`] per
/// row, replacing an older file in one rename.
///
/// # Errors
///
/// Returns the failing serialisation, write or rename error.
pub fn write_screen(dir: &Path, rows: &[Line]) -> Result<()> {
    let mut bytes = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut bytes, row)?;
        bytes.push(b'\n');
    }
    crate::meta::write_atomic(&dir.join(SCREEN_FILE), &bytes)
}

/// The screen rows a finished job left, oldest first. A job recorded before
/// this file existed, or one that never reached its screen, has none.
///
/// # Errors
///
/// Returns the failing read or decode error.
pub fn read_screen(dir: &Path) -> Result<Vec<Line>> {
    let bytes = match std::fs::read(dir.join(SCREEN_FILE)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(Error::Io(error)),
    };
    bytes
        .split(|byte| *byte == b'\n')
        .filter(|record| !record.is_empty())
        .map(|record| Ok(serde_json::from_slice(record)?))
        .collect()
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
