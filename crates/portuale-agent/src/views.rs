//! Terminal views: windows over a job's frozen rows and its active screen.
//!
//! A view is a pull-based window. Nothing is queued here: the socket layer
//! calls [`Views::frame`] on its own timer and [`Views::force_frame`] when a
//! client asks for the current state, and each call builds the window from the
//! job's files or its live emulator. A slow client therefore skips intermediate
//! states instead of growing a backlog, and never slows the job down.
//!
//! The scheduler has no clock: `now_ms` is a parameter, so a test advances time
//! explicitly. `max_fps = 0` means the view only answers a forced call;
//! otherwise a view produces at most one frame per `1000 / max_fps`
//! milliseconds, and only when the window, the line count, the cursor or some
//! visible line changed.
//!
//! A window is numbered the way `total_lines` counts lines: the frozen rows in
//! `lines.dat` first, then the non-empty rows still on the screen. A row below
//! the frozen count is read through `lines.idx`; a row at or above it comes
//! from the live screen, or from `screen.dat` once the job has ended, so a line
//! view of a queued or short job still shows what the screen held.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use portuale_agent_proto::{Anchor, Cursor, JobId, Line, ViewFrame, ViewId, ViewMode};

use crate::error::{Error, Result};
use crate::lines::FrozenReader;
use crate::runner::Shared;

/// The open views of one agent.
pub struct Views {
    shared: Arc<Shared>,
    registry: Mutex<Registry>,
}

/// The view table and its identifier counter.
#[derive(Default)]
struct Registry {
    next: u64,
    views: HashMap<ViewId, View>,
}

/// One open window and the bookkeeping its diff needs.
struct View {
    id: ViewId,
    job: JobId,
    anchor: Anchor,
    rows: u16,
    max_fps: u16,
    /// The sequence number the next frame will carry.
    seq: u64,
    /// Whether any frame has gone out yet; the first one is always complete.
    sent_any: bool,
    /// When the last frame was produced, on the caller's clock.
    last_ms: u64,
    last_first: u64,
    last_total: u64,
    last_mode: ViewMode,
    last_cursor: Option<Cursor>,
    /// The rows of the last frame, by absolute line number. A row that leaves
    /// the window is dropped, so this stays the size of the window.
    sent: HashMap<u64, Line>,
    /// Set by a move: the next frame is complete for the new window.
    refill: bool,
}

/// One job's document at one moment.
struct Document {
    /// How many rows `lines.dat` holds.
    frozen: u64,
    /// Frozen rows plus the non-empty rows on screen.
    total: u64,
    /// The non-empty screen rows, each with its physical screen row.
    screen: Vec<(u16, Line)>,
    /// The screen cursor, when the job is running: physical row, column,
    /// whether it is visible.
    cursor: Option<(u16, u16, bool)>,
}

impl Views {
    /// Create an empty view table over one runner's job directory.
    pub(crate) fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            registry: Mutex::new(Registry::default()),
        }
    }

    /// Open a window over `job` and return its identifier.
    ///
    /// The caller gets the first (complete) frame by calling [`Self::frame`]
    /// or [`Self::force_frame`]. `rows` is how many lines the window shows, and
    /// `max_fps = 0` means only a forced call produces a frame.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownJob`] for an identifier this agent cannot have
    /// minted or a job with no record.
    pub fn open(&self, job: &JobId, anchor: Anchor, rows: u16, max_fps: u16) -> Result<ViewId> {
        self.shared.check_job(job)?;
        let mut registry = lock(&self.registry);
        let id = ViewId::new(registry.next);
        registry.next += 1;
        registry.views.insert(
            id,
            View {
                id,
                job: job.clone(),
                anchor,
                rows,
                max_fps,
                seq: 0,
                sent_any: false,
                last_ms: 0,
                last_first: 0,
                last_total: 0,
                last_mode: ViewMode::Fixed,
                last_cursor: None,
                sent: HashMap::new(),
                refill: true,
            },
        );
        Ok(id)
    }

    /// The next frame if the view's rate allows one and something changed.
    ///
    /// The first frame of a view is complete and goes out at the first call
    /// whatever the rate. A view with `max_fps = 0` never produces a frame
    /// here; use [`Self::force_frame`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownView`] for an identifier that is not open, and
    /// the failing read error when the job's files cannot be read.
    pub fn frame(&self, id: ViewId, now_ms: u64) -> Result<Option<ViewFrame>> {
        let mut registry = lock(&self.registry);
        let view = registry.views.get_mut(&id).ok_or(Error::UnknownView(id))?;
        if view.max_fps == 0 {
            return Ok(None);
        }
        let interval = 1000 / u64::from(view.max_fps);
        if view.sent_any && now_ms.saturating_sub(view.last_ms) < interval {
            return Ok(None);
        }
        self.produce(view, now_ms)
    }

    /// Produce a frame now, whatever the view's rate, if something changed.
    ///
    /// This is the "on request" path of a view with `max_fps = 0`, and what a
    /// client that just moved or resized the window uses to redraw at once.
    ///
    /// # Errors
    ///
    /// Same as [`Self::frame`].
    pub fn force_frame(&self, id: ViewId, now_ms: u64) -> Result<Option<ViewFrame>> {
        let mut registry = lock(&self.registry);
        let view = registry.views.get_mut(&id).ok_or(Error::UnknownView(id))?;
        self.produce(view, now_ms)
    }

    /// Move a view's window: a new anchor and a new height.
    ///
    /// The next frame is complete for the new window, because the client has
    /// no rows for a region it was not showing.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownView`] for an identifier that is not open.
    pub fn move_view(&self, id: ViewId, anchor: Anchor, rows: u16) -> Result<()> {
        let mut registry = lock(&self.registry);
        let view = registry.views.get_mut(&id).ok_or(Error::UnknownView(id))?;
        view.anchor = anchor;
        view.rows = rows;
        view.refill = true;
        Ok(())
    }

    /// Change how often a view may produce a frame; `0` means only on request.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownView`] for an identifier that is not open.
    pub fn set_rate(&self, id: ViewId, max_fps: u16) -> Result<()> {
        let mut registry = lock(&self.registry);
        let view = registry.views.get_mut(&id).ok_or(Error::UnknownView(id))?;
        view.max_fps = max_fps;
        Ok(())
    }

    /// Close a view. A closed identifier is refused from then on.
    ///
    /// # Errors
    ///
    /// Returns [`Error::UnknownView`] for an identifier that is not open.
    pub fn close(&self, id: ViewId) -> Result<()> {
        let mut registry = lock(&self.registry);
        registry
            .views
            .remove(&id)
            .map(|_| ())
            .ok_or(Error::UnknownView(id))
    }

    /// The jobs with an open view, kept locked until the answer is dropped.
    ///
    /// Holding the table while a caller acts on the set means no view can open
    /// on a job between that caller's check and its work.
    pub(crate) fn open_jobs(&self) -> OpenJobs<'_> {
        OpenJobs {
            registry: lock(&self.registry),
        }
    }

    /// Build the window and decide whether it is worth a frame.
    fn produce(&self, view: &mut View, now_ms: u64) -> Result<Option<ViewFrame>> {
        let document = self.document(&view.job)?;
        let first = match view.anchor {
            Anchor::Tail => document.total.saturating_sub(u64::from(view.rows)),
            Anchor::Line(line) => line,
        };
        let mode = match view.anchor {
            Anchor::Tail => ViewMode::Tail,
            Anchor::Line(_) => ViewMode::Fixed,
        };
        let end = first.saturating_add(u64::from(view.rows));

        let mut window = Window {
            dir: self.shared.job_dir(&view.job),
            document: &document,
            reader: None,
        };
        let mut lines = Vec::new();
        let mut sent = HashMap::new();
        for number in first..end.min(document.total) {
            let Some(line) = window.line(number)? else {
                continue;
            };
            let changed = view.refill
                || !view.sent_any
                || view
                    .sent
                    .get(&number)
                    .is_none_or(|previous| previous != &line);
            if changed {
                lines.push((number, line.clone()));
            }
            sent.insert(number, line);
        }
        let cursor = document.cursor_in(first, end);
        let changed = view.refill
            || !view.sent_any
            || first != view.last_first
            || document.total != view.last_total
            || mode != view.last_mode
            || cursor != view.last_cursor
            || !lines.is_empty();
        if !changed {
            return Ok(None);
        }
        let frame = ViewFrame {
            view: view.id,
            seq: view.seq,
            total_lines: document.total,
            first_line: first,
            lines,
            cursor,
            mode,
        };
        view.seq += 1;
        view.sent_any = true;
        view.refill = false;
        view.last_ms = now_ms;
        view.last_first = first;
        view.last_total = document.total;
        view.last_mode = mode;
        view.last_cursor = cursor;
        view.sent = sent;
        Ok(Some(frame))
    }

    /// Read one job's current document: its live emulator while it runs, its
    /// files afterwards.
    fn document(&self, job: &JobId) -> Result<Document> {
        if let Some(emulator) = self.shared.running_emulator(job) {
            let emulator = lock(&emulator);
            let screen = emulator.screen_rows();
            let frozen = emulator.frozen_lines();
            let (row, col, visible) = emulator.cursor();
            return Ok(Document {
                frozen,
                total: frozen + screen.len() as u64,
                screen,
                cursor: Some((row, col, visible)),
            });
        }
        let dir = self.shared.job_dir(job);
        let frozen = crate::lines::frozen_count(&dir)?;
        let screen = crate::lines::read_screen(&dir)?
            .into_iter()
            .enumerate()
            .map(|(row, line)| (row as u16, line))
            .collect::<Vec<_>>();
        Ok(Document {
            frozen,
            total: frozen + screen.len() as u64,
            screen,
            cursor: None,
        })
    }
}

/// The set of jobs with an open view, and the table lock that keeps it true.
pub(crate) struct OpenJobs<'a> {
    registry: MutexGuard<'a, Registry>,
}

impl OpenJobs<'_> {
    /// Every job an open view looks at.
    pub(crate) fn jobs(&self) -> HashSet<JobId> {
        self.registry
            .views
            .values()
            .map(|view| view.job.clone())
            .collect()
    }
}

/// One job's rows, read lazily through the window in use.
struct Window<'a> {
    dir: PathBuf,
    document: &'a Document,
    reader: Option<FrozenReader>,
}

impl Window<'_> {
    /// The row at absolute line `number`, or `None` past the end of the job.
    fn line(&mut self, number: u64) -> Result<Option<Line>> {
        if number < self.document.frozen {
            let reader = match &mut self.reader {
                Some(reader) => reader,
                None => self.reader.insert(FrozenReader::open(&self.dir)?),
            };
            return Ok(Some(reader.get(number)?));
        }
        let row = usize::try_from(number - self.document.frozen).unwrap_or(usize::MAX);
        Ok(self.document.screen.get(row).map(|(_, line)| line.clone()))
    }
}

impl Document {
    /// Where the screen cursor sits in a window, when it is inside one.
    fn cursor_in(&self, first: u64, end: u64) -> Option<Cursor> {
        let (row, col, visible) = self.cursor?;
        let position = self
            .screen
            .iter()
            .position(|(physical, _)| *physical == row)?;
        let number = self.frozen + position as u64;
        if number < first || number >= end {
            return None;
        }
        Some(Cursor {
            row: (number - first) as u16,
            col,
            visible,
        })
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}
