//! The `vt100` emulator that freezes rows as they scroll off the screen.
//!
//! One emulator belongs to one running job, sized from the job's PTY. It is fed
//! every chunk the output pump writes to `pty.raw`, so the history is frozen
//! while the job runs. The scrollback capacity is 0: at that capacity
//! [`vt100::Callbacks::on_scroll`] is called once per physical row pushed off
//! the screen, and the emulator holds no history of its own.
//!
//! A frozen line is a physical terminal row; a wrapped logical line is stored
//! as its several rows, not joined. Rows from the alternate screen are skipped,
//! because a pager or a full-screen program produces no history.
//!
//! [`vt100`] hands the callback a [`vt100::capture::RowContents`], which can only
//! be written as the crate's "basic formatted" stream, not read cell by cell.
//! That stream is plain text with SGR escapes only, so the encoding parses it
//! back into the protocol's [`Line`] (text plus style runs counting Unicode
//! scalar values). A fresh [`vt100::capture::BasicFormattedCaptureState`] per
//! row keeps every row independent of the previous one.

use std::collections::VecDeque;
use std::num::NonZeroU16;
use std::path::Path;

use portuale_agent_proto::{Attrs, Color, Line, StyleRun};

use crate::error::Result;
use crate::lines::FrozenLines;
use crate::meta::Resize;

/// One running job's terminal and its frozen history.
pub struct Emulator {
    parser: vt100::Parser<Freeze>,
    cols: u16,
    /// Output bytes fed to the parser so far.
    processed_bytes: u64,
    /// Recorded resizes still waiting for their byte, while a job is replayed.
    pending_resizes: VecDeque<Resize>,
}

/// State shared with the parser's callbacks.
struct Freeze {
    lines: FrozenLines,
    /// Rows already frozen before this emulator started, replayed from
    /// `pty.raw` and not appended again.
    already_frozen: u64,
    /// Non-alternate rows scrolled off so far, replayed ones included.
    scrolled: u64,
    /// The first failure to record or encode a row, if any.
    error: Option<String>,
}

impl Emulator {
    /// Create the freeze files of a job that is starting now.
    ///
    /// # Errors
    ///
    /// Returns the failing file operation when the files cannot be created.
    pub fn create(dir: &Path, rows: u16, cols: u16) -> Result<Self> {
        let lines = FrozenLines::create(dir)?;
        Ok(Self::with_lines(lines, 0, rows, cols))
    }

    /// Open a job's freeze files to replay its `pty.raw`, without appending the
    /// lines already frozen (the length of `lines.idx`).
    ///
    /// # Errors
    ///
    /// Returns the failing file operation when the files cannot be opened.
    pub fn replay(dir: &Path, rows: u16, cols: u16) -> Result<Self> {
        Self::replay_with_resizes(dir, rows, cols, &[])
    }

    /// Open a job's freeze files to replay its `pty.raw`, applying the sizes
    /// the job had while its output was recorded.
    ///
    /// # Errors
    ///
    /// Returns the failing file operation when the files cannot be opened.
    pub fn replay_with_resizes(
        dir: &Path,
        rows: u16,
        cols: u16,
        resizes: &[Resize],
    ) -> Result<Self> {
        let lines = FrozenLines::open(dir)?;
        let already_frozen = lines.count();
        let mut emulator = Self::with_lines(lines, already_frozen, rows, cols);
        emulator.pending_resizes = resizes.iter().copied().collect();
        Ok(emulator)
    }

    fn with_lines(lines: FrozenLines, already_frozen: u64, rows: u16, cols: u16) -> Self {
        let rows = NonZeroU16::new(rows).unwrap_or(NonZeroU16::MIN);
        let cols = NonZeroU16::new(cols).unwrap_or(NonZeroU16::MIN);
        let freeze = Freeze {
            lines,
            already_frozen,
            scrolled: 0,
            error: None,
        };
        Self {
            parser: vt100::Parser::new_with_callbacks(rows, cols, 0, freeze),
            cols: cols.get(),
            processed_bytes: 0,
            pending_resizes: VecDeque::new(),
        }
    }

    /// Feed terminal output to the emulator, freezing every row it scrolls off.
    ///
    /// While replaying, a recorded resize takes effect exactly at its byte, so
    /// the same bytes wrap the way they did while the job ran.
    pub fn process(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while !rest.is_empty() {
            match self.pending_resizes.front().map(|resize| resize.at_byte) {
                Some(at) if at <= self.processed_bytes => {
                    let resize = self
                        .pending_resizes
                        .pop_front()
                        .expect("a resize was just read from the front");
                    self.apply_size(resize.rows, resize.cols);
                }
                Some(at) => {
                    let take = usize::try_from(at - self.processed_bytes)
                        .unwrap_or(usize::MAX)
                        .min(rest.len());
                    self.parser.process(&rest[..take]);
                    self.processed_bytes += take as u64;
                    rest = &rest[take..];
                }
                None => {
                    self.parser.process(rest);
                    self.processed_bytes += rest.len() as u64;
                    rest = &[];
                }
            }
        }
    }

    /// Apply every recorded resize the replay has not reached.
    ///
    /// The recorded byte can equal the length of `pty.raw`, when the job was
    /// resized just as the agent stopped; the screen must still end at that
    /// size.
    pub fn settle_resizes(&mut self) {
        while let Some(resize) = self.pending_resizes.pop_front() {
            self.apply_size(resize.rows, resize.cols);
        }
    }

    /// Change the size of the terminal this emulator mirrors.
    pub fn set_size(&mut self, rows: u16, cols: u16) {
        self.apply_size(rows, cols);
    }

    fn apply_size(&mut self, rows: u16, cols: u16) {
        let rows = NonZeroU16::new(rows).unwrap_or(NonZeroU16::MIN);
        let cols = NonZeroU16::new(cols).unwrap_or(NonZeroU16::MIN);
        self.parser.set_size(rows, cols);
        self.cols = cols.get();
    }

    /// How many output bytes this emulator has processed.
    pub fn processed_bytes(&self) -> u64 {
        self.processed_bytes
    }

    /// How many rows are frozen in `lines.dat`.
    pub fn frozen_lines(&self) -> u64 {
        self.parser.callbacks().lines.count()
    }

    /// Frozen rows plus the non-empty rows still on screen: the job's line
    /// count as the protocol's `total_lines` reports it.
    pub fn total_lines(&self) -> u64 {
        self.frozen_lines() + self.screen_rows().len() as u64
    }

    /// The visible screen as encoded lines with the physical row each came
    /// from, top to bottom.
    ///
    /// Blank rows are left out, so the rows are numbered the way
    /// [`Self::total_lines`] and a view count them. A wrapped logical line is
    /// still one entry per physical row, as the frozen store keeps it.
    pub fn screen_rows(&self) -> Vec<(u16, Line)> {
        let screen = self.parser.screen();
        let plain: Vec<String> = screen.rows(0, self.cols).collect();
        let mut style = Style::default();
        let encoded: Vec<Line> =
            vt100::capture::basic_formatted_rows(&screen.contents_formatted_basic(), self.cols)
                .map(|row| parse_row_with(row, &mut style))
                .collect();
        encoded
            .into_iter()
            .zip(plain)
            .enumerate()
            .filter(|(_, (_, text))| !text.is_empty())
            .map(|(row, (line, _))| (row as u16, line))
            .collect()
    }

    /// The rows still on screen when a job ended, without their physical row.
    pub fn screen_lines(&self) -> Vec<Line> {
        self.screen_rows()
            .into_iter()
            .map(|(_, line)| line)
            .collect()
    }

    /// The cursor's physical screen row and column, and whether the terminal
    /// shows it.
    pub fn cursor(&self) -> (u16, u16, bool) {
        let screen = self.parser.screen();
        let (row, col) = screen.cursor_position();
        (row, col, !screen.hide_cursor())
    }

    /// The visible screen as plain text, without styling.
    pub fn screen_contents(&self) -> String {
        self.parser.screen().contents()
    }

    /// The visible screen with formatting and cursor state, for comparing two
    /// emulators.
    pub fn screen_contents_formatted(&self) -> String {
        self.parser.screen().contents_formatted()
    }

    /// Take the first failure to record a frozen row, if one happened. The
    /// pump turns it into the job's output note.
    pub fn take_error(&mut self) -> Option<String> {
        self.parser.callbacks_mut().error.take()
    }
}

impl vt100::Callbacks for Freeze {
    fn on_scroll(&mut self, contents: vt100::capture::RowContents<'_>, alternate_screen: bool) {
        // A pager's rows are not history; leave the primary screen alone.
        if alternate_screen {
            return;
        }
        self.scrolled += 1;
        if self.scrolled <= self.already_frozen || self.error.is_some() {
            return;
        }
        let mut formatted = String::new();
        let mut state = vt100::capture::BasicFormattedCaptureState::new();
        if contents
            .write_formatted_basic(&mut formatted, &mut state)
            .is_err()
        {
            self.error = Some("cannot format a scrolled-off row".to_owned());
            return;
        }
        if let Err(error) = self.lines.append(&parse_row(&formatted)) {
            self.error = Some(format!("cannot freeze a scrolled-off row: {error}"));
        }
    }
}

/// One run's text and the colour and attributes it was written with.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Style {
    fg: Option<Color>,
    bg: Option<Color>,
    attrs: Attrs,
}

impl Style {
    /// Whether this style paints nothing, so the run needs no entry.
    fn is_plain(&self) -> bool {
        self.fg.is_none() && self.bg.is_none() && self.attrs.is_empty()
    }
}

/// Turn one "basic formatted" row into a protocol line.
fn parse_row(formatted: &str) -> Line {
    parse_row_with(formatted, &mut Style::default())
}

/// Turn one "basic formatted" row into a protocol line, starting from the
/// style the previous row left active.
///
/// A frozen row starts from the default style. A screen capture carries
/// attributes from row to row, as the terminal does, so its rows share one
/// carried [`Style`].
fn parse_row_with(formatted: &str, style: &mut Style) -> Line {
    let mut line = Line::default();
    let mut run: Option<(u32, Style)> = None;
    let mut chars = 0u32;
    let mut input = formatted.chars().peekable();
    while let Some(ch) = input.next() {
        if ch == '\x1b' {
            if input.peek() == Some(&'[') {
                input.next();
                let mut params = String::new();
                for next in input.by_ref() {
                    if next.is_ascii_digit() || next == ';' {
                        params.push(next);
                    } else {
                        break;
                    }
                }
                flush(&mut line.styles, &mut run, chars);
                apply_sgr(style, &params);
                if !style.is_plain() {
                    run = Some((chars, *style));
                }
            }
            continue;
        }
        match run {
            Some((_, current)) if current == *style => {}
            Some(_) | None => {
                flush(&mut line.styles, &mut run, chars);
                if !style.is_plain() {
                    run = Some((chars, *style));
                }
            }
        }
        line.text.push(ch);
        chars += 1;
    }
    flush(&mut line.styles, &mut run, chars);
    line
}

/// Close the open style run at `end`, if it covers any character.
fn flush(styles: &mut Vec<StyleRun>, run: &mut Option<(u32, Style)>, end: u32) {
    if let Some((start, style)) = run.take() {
        let len = end.saturating_sub(start);
        if len > 0 {
            styles.push(StyleRun {
                start,
                len,
                fg: style.fg,
                bg: style.bg,
                attrs: style.attrs,
            });
        }
    }
}

/// Apply one SGR parameter list, as `write_formatted_basic` emits it.
fn apply_sgr(style: &mut Style, params: &str) {
    if params.is_empty() {
        *style = Style::default();
        return;
    }
    let values: Vec<u16> = params
        .split(';')
        .map(|value| value.parse().unwrap_or(0))
        .collect();
    let mut index = 0;
    while index < values.len() {
        match values[index] {
            0 => *style = Style::default(),
            1 => style.attrs.bold = true,
            2 => style.attrs.dim = true,
            3 => style.attrs.italic = true,
            4 => style.attrs.underline = true,
            7 => style.attrs.reverse = true,
            22 => {
                style.attrs.bold = false;
                style.attrs.dim = false;
            }
            23 => style.attrs.italic = false,
            24 => style.attrs.underline = false,
            27 => style.attrs.reverse = false,
            30..=37 => style.fg = Some(Color::Indexed((values[index] - 30) as u8)),
            38 => {
                if let Some((color, extra)) = extended_color(&values, index) {
                    style.fg = Some(color);
                    index += extra;
                }
            }
            39 => style.fg = None,
            40..=47 => style.bg = Some(Color::Indexed((values[index] - 40) as u8)),
            48 => {
                if let Some((color, extra)) = extended_color(&values, index) {
                    style.bg = Some(color);
                    index += extra;
                }
            }
            49 => style.bg = None,
            90..=97 => style.fg = Some(Color::Indexed((values[index] - 90 + 8) as u8)),
            100..=107 => style.bg = Some(Color::Indexed((values[index] - 100 + 8) as u8)),
            _ => {}
        }
        index += 1;
    }
}

/// Decode the `5;n` or `2;r;g;b` tail of an extended colour (`38` or `48`),
/// returning the colour and how many parameters it consumed after the prefix.
fn extended_color(values: &[u16], index: usize) -> Option<(Color, usize)> {
    match values.get(index + 1) {
        Some(5) => {
            let slot = *values.get(index + 2)?;
            Some((Color::Indexed(slot as u8), 2))
        }
        Some(2) => {
            let red = *values.get(index + 2)?;
            let green = *values.get(index + 3)?;
            let blue = *values.get(index + 4)?;
            Some((
                Color::Rgb {
                    r: red as u8,
                    g: green as u8,
                    b: blue as u8,
                },
                4,
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_row_has_no_runs() {
        let line = parse_row("plain text");
        assert_eq!(line.text, "plain text");
        assert!(line.styles.is_empty());
    }

    #[test]
    fn sgr_runs_keep_their_colours() {
        let line = parse_row("\x1b[31mred\x1b[32mgreen\x1b[m");
        assert_eq!(line.text, "redgreen");
        assert_eq!(
            line.styles,
            [
                StyleRun {
                    start: 0,
                    len: 3,
                    fg: Some(Color::Indexed(1)),
                    bg: None,
                    attrs: Attrs::default(),
                },
                StyleRun {
                    start: 3,
                    len: 5,
                    fg: Some(Color::Indexed(2)),
                    bg: None,
                    attrs: Attrs::default(),
                },
            ]
        );
    }

    #[test]
    fn a_reset_without_parameters_clears_the_style() {
        let line = parse_row("\x1b[1;4mbold\x1b[mplain");
        assert_eq!(line.text, "boldplain");
        assert_eq!(line.styles.len(), 1);
        assert_eq!(line.styles[0].start, 0);
        assert_eq!(line.styles[0].len, 4);
        assert!(line.styles[0].attrs.bold);
        assert!(line.styles[0].attrs.underline);
    }

    #[test]
    fn indexed_and_rgb_colours_round_trip() {
        let line = parse_row("\x1b[38;5;196mx\x1b[48;2;1;2;3my");
        assert_eq!(line.text, "xy");
        assert_eq!(line.styles[0].fg, Some(Color::Indexed(196)));
        assert_eq!(line.styles[1].bg, Some(Color::Rgb { r: 1, g: 2, b: 3 }));
    }

    #[test]
    fn style_offsets_count_scalars_not_bytes() {
        let line = parse_row("x\x1b[1m𝄞é\x1b[my");
        assert_eq!(line.text, "x𝄞éy");
        assert_eq!(line.text.chars().count(), 4);
        assert_eq!(line.styles.len(), 1);
        assert_eq!(line.styles[0].start, 1);
        assert_eq!(line.styles[0].len, 2);
        assert!(line.styles[0].attrs.bold);
    }
}
