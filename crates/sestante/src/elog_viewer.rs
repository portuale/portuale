//! The `elogv` interactive viewer: a search box, a sortable table of the elog
//! files and the selected log below it. Read-only.
//!
//! This module is public so the integration test can drive [`App`] against
//! ratatui's `TestBackend`.

use std::collections::{HashMap, HashSet};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::Frame;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Cell, Paragraph, Row as TableRow, Table, TableState, Wrap};

use crate::common::Common;

/// How often the viewer looks for new logs.
pub const POLL: Duration = Duration::from_millis(500);

/// The column the table is sorted on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortColumn {
    Category,
    Package,
    Kind,
    Date,
}

impl SortColumn {
    /// The column name as shown in the status line.
    pub fn name(self) -> &'static str {
        match self {
            SortColumn::Category => "Category",
            SortColumn::Package => "Package",
            SortColumn::Kind => "Type",
            SortColumn::Date => "Date",
        }
    }
}

/// One elog file as the applet's scanner found it.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The elog file.
    pub path: PathBuf,
    /// `category/pf`.
    pub cpv: String,
    /// The file-name timestamp, for the date sort.
    pub stamp: String,
    /// The timestamp as `YYYY-MM-DD HH:MM:SS`.
    pub date: String,
}

/// Reads the elog directory; the applet supplies `elog::list`.
pub type ScanFn = fn(&Common) -> Result<Vec<Entry>, String>;

/// Counts the `CLASS: phase` headers; the applet supplies
/// `elog::class_counts`.
pub type CountsFn = fn(&str) -> [usize; 5];

/// One row of the table.
#[derive(Clone, Debug)]
pub struct Row {
    /// The category, e.g. `app-misc`.
    pub category: String,
    /// The package name and version (`pf`), e.g. `foo-1.0`.
    pub package: String,
    /// `category/pf`, the text the search matches.
    pub cpv: String,
    /// The highest elog class present (`ERROR`, `WARN`, `LOG`, `QA`, `INFO`).
    pub kind: String,
    /// The timestamp as `YYYY-MM-DD HH:MM:SS`.
    pub date: String,
    /// Whether the package is in the world file.
    pub world: bool,
    /// The elog file.
    pub path: PathBuf,
    /// The package name only, for world membership.
    stem: String,
    /// The file-name timestamp, for the date sort.
    stamp: String,
    /// The severity rank of `kind` (`ERROR` first).
    rank: u8,
}

/// The viewer's state.
pub struct App {
    common: Common,
    scan: ScanFn,
    counts: CountsFn,
    /// Every elog file, in directory order.
    catalog: Vec<Row>,
    /// Indices into `catalog` that the filter keeps, in display order.
    shown: Vec<usize>,
    /// The selected position in `shown`.
    selected: usize,
    filter: String,
    searching: bool,
    sort: SortColumn,
    ascending: bool,
    log: Vec<String>,
    log_scroll: u16,
    log_page: u16,
    quit: bool,
    /// The `kind` already computed for a file; elog files do not change.
    kind_cache: HashMap<PathBuf, String>,
    world: HashSet<String>,
}

impl App {
    /// Reads the elog directory and starts on the newest log.
    ///
    /// # Errors
    /// The elog directory exists but cannot be read.
    pub fn new(common: &Common, scan: ScanFn, counts: CountsFn) -> Result<App, String> {
        let mut app = App {
            common: common.clone(),
            scan,
            counts,
            catalog: Vec::new(),
            shown: Vec::new(),
            selected: 0,
            filter: String::new(),
            searching: false,
            sort: SortColumn::Date,
            ascending: false,
            log: Vec::new(),
            log_scroll: 0,
            log_page: 10,
            quit: false,
            kind_cache: HashMap::new(),
            world: HashSet::new(),
        };
        app.reload(None)?;
        Ok(app)
    }

    /// The rows the table shows, in display order.
    pub fn rows(&self) -> Vec<&Row> {
        self.shown.iter().map(|&i| &self.catalog[i]).collect()
    }

    /// How many elog files there are, before the filter.
    pub fn file_count(&self) -> usize {
        self.catalog.len()
    }

    /// The selected position in the table.
    pub fn selected(&self) -> usize {
        self.selected
    }

    /// The search text.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// The sort column and whether it is ascending.
    pub fn sort(&self) -> (SortColumn, bool) {
        (self.sort, self.ascending)
    }

    /// Whether the search box has the keyboard.
    pub fn searching(&self) -> bool {
        self.searching
    }

    /// Whether the user asked to leave.
    pub fn should_quit(&self) -> bool {
        self.quit
    }

    /// One key press.
    pub fn on_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c') => self.quit = true,
                KeyCode::Char('u') if self.searching => {
                    self.filter.clear();
                    self.relayout(None);
                }
                _ => {}
            }
            return;
        }
        if self.searching {
            match key.code {
                KeyCode::Enter | KeyCode::Esc => self.searching = false,
                KeyCode::Backspace => {
                    self.filter.pop();
                    self.relayout(None);
                }
                KeyCode::Char(c) => {
                    self.filter.push(c);
                    self.relayout(None);
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char('/') => self.searching = true,
            KeyCode::Char('j') | KeyCode::Down => self.move_by(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_by(-1),
            KeyCode::Char('f') | KeyCode::PageDown => self.move_by(10),
            KeyCode::Char('b') | KeyCode::PageUp => self.move_by(-10),
            KeyCode::Char('g') | KeyCode::Home => self.select(0),
            KeyCode::Char('G') | KeyCode::End => {
                if !self.shown.is_empty() {
                    self.select(self.shown.len() - 1);
                }
            }
            KeyCode::Char('a') => self.set_sort(SortColumn::Category),
            KeyCode::Char('p') => self.set_sort(SortColumn::Package),
            KeyCode::Char('c') => self.set_sort(SortColumn::Kind),
            KeyCode::Char('t') => self.set_sort(SortColumn::Date),
            KeyCode::Char('r') => {
                self.ascending = !self.ascending;
                self.relayout(None);
            }
            KeyCode::Char(' ') => self.scroll_log(),
            _ => {}
        }
    }

    /// Looks for new or removed elog files, keeping the selected log when it
    /// is still there.
    pub fn tick(&mut self) {
        let keep = self.selected_row().map(|r| r.path.clone());
        let _ = self.reload(keep);
    }

    /// Draws the whole screen.
    pub fn draw(&mut self, frame: &mut Frame) {
        let [search_area, table_area, log_area, status_area] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Fill(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());

        frame.render_widget(Paragraph::new(self.search_line()), search_area);
        self.draw_table(frame, table_area);
        self.log_page = log_area.height.saturating_sub(2).max(1);
        self.draw_log(frame, log_area);
        frame.render_widget(Paragraph::new(self.status_line()), status_area);
    }

    fn reload(&mut self, keep: Option<PathBuf>) -> Result<(), String> {
        let list = (self.scan)(&self.common)?;
        self.world = world_packages(&self.common.root);
        let mut catalog = Vec::new();
        for e in list {
            // `summary.log` is not a package log and the originals do not list it.
            let Some((category, package)) = e.cpv.split_once('/') else {
                continue;
            };
            let kind = match self.kind_cache.get(&e.path) {
                Some(kind) => kind.clone(),
                None => {
                    let kind = file_kind(&e.path, self.counts);
                    self.kind_cache.insert(e.path.clone(), kind.clone());
                    kind
                }
            };
            let stem = package_stem(package).to_string();
            let world = self.world.contains(&format!("{category}/{stem}"));
            catalog.push(Row {
                category: category.to_string(),
                package: package.to_string(),
                cpv: e.cpv.clone(),
                rank: kind_rank(&kind),
                kind,
                date: e.date,
                world,
                path: e.path,
                stem,
                stamp: e.stamp.clone(),
            });
        }
        self.catalog = catalog;
        self.relayout(keep);
        Ok(())
    }

    fn relayout(&mut self, keep: Option<PathBuf>) {
        let previous = match keep {
            Some(p) => Some(p),
            None => self.selected_row().map(|r| r.path.clone()),
        };
        let old_index = self.selected;
        let mut indices: Vec<usize> = (0..self.catalog.len())
            .filter(|&i| {
                self.filter.is_empty() || self.catalog[i].cpv.contains(self.filter.as_str())
            })
            .collect();
        indices.sort_by(|&a, &b| self.compare(a, b));
        self.shown = indices;
        self.selected = previous
            .and_then(|p| self.shown.iter().position(|&i| self.catalog[i].path == p))
            .unwrap_or_else(|| {
                if self.shown.is_empty() {
                    0
                } else {
                    old_index.min(self.shown.len() - 1)
                }
            });
        self.load_log();
    }

    fn compare(&self, ia: usize, ib: usize) -> std::cmp::Ordering {
        let a = &self.catalog[ia];
        let b = &self.catalog[ib];
        let primary = match self.sort {
            SortColumn::Category => a.category.to_lowercase().cmp(&b.category.to_lowercase()),
            SortColumn::Package => a.stem.to_lowercase().cmp(&b.stem.to_lowercase()),
            SortColumn::Kind => a.rank.cmp(&b.rank),
            SortColumn::Date => a.stamp.cmp(&b.stamp),
        };
        let primary = if self.ascending {
            primary
        } else {
            primary.reverse()
        };
        primary
            .then_with(|| b.stamp.cmp(&a.stamp))
            .then_with(|| a.cpv.cmp(&b.cpv))
    }

    fn set_sort(&mut self, column: SortColumn) {
        if self.sort == column {
            self.ascending = !self.ascending;
        } else {
            self.sort = column;
            // Newest first when the sort changes, as the viewer starts.
            self.ascending = column != SortColumn::Date;
        }
        self.relayout(None);
    }

    fn selected_row(&self) -> Option<&Row> {
        self.shown.get(self.selected).map(|&i| &self.catalog[i])
    }

    fn select(&mut self, index: usize) {
        self.selected = index.min(self.shown.len().saturating_sub(1));
        self.load_log();
    }

    fn move_by(&mut self, delta: i64) {
        if self.shown.is_empty() {
            return;
        }
        let next =
            (self.selected as i64 + delta).clamp(0, self.shown.len().saturating_sub(1) as i64);
        self.select(next as usize);
    }

    fn load_log(&mut self) {
        self.log.clear();
        self.log_scroll = 0;
        let Some(path) = self.selected_row().map(|r| r.path.clone()) else {
            return;
        };
        if let Ok(bytes) = std::fs::read(&path) {
            let text = String::from_utf8_lossy(&bytes);
            self.log = text.lines().map(str::to_string).collect();
        }
    }

    fn scroll_log(&mut self) {
        if self.log.is_empty() {
            return;
        }
        let next = self.log_scroll.saturating_add(self.log_page.max(1));
        self.log_scroll = if next as usize >= self.log.len() {
            0
        } else {
            next
        };
    }

    fn search_line(&self) -> Line<'_> {
        let mut spans = vec![Span::styled(
            "Search: ",
            Style::new().add_modifier(Modifier::BOLD),
        )];
        if self.filter.is_empty() && !self.searching {
            spans.push(Span::styled(
                "(press / to search)",
                Style::new().add_modifier(Modifier::DIM),
            ));
        } else {
            spans.push(Span::raw(self.filter.clone()));
        }
        if self.searching {
            spans.push(Span::raw("▏"));
        }
        Line::from(spans)
    }

    fn draw_table(&self, frame: &mut Frame, area: ratatui::layout::Rect) {
        let header = TableRow::new(["Category", "Package", "Type", "Date"])
            .style(Style::new().add_modifier(Modifier::BOLD));
        let rows: Vec<TableRow> = self
            .shown
            .iter()
            .map(|&i| {
                let row = &self.catalog[i];
                let package = if row.world {
                    Cell::from(Span::styled(
                        row.package.clone(),
                        Style::new().add_modifier(Modifier::BOLD),
                    ))
                } else {
                    Cell::from(row.package.clone())
                };
                TableRow::new(vec![
                    Cell::from(row.category.clone()),
                    package,
                    Cell::from(row.kind.clone()),
                    Cell::from(row.date.clone()),
                ])
            })
            .collect();
        let table = Table::new(
            rows,
            [
                Constraint::Percentage(25),
                Constraint::Percentage(35),
                Constraint::Percentage(12),
                Constraint::Percentage(28),
            ],
        )
        .header(header)
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        let mut state = TableState::default();
        if !self.shown.is_empty() {
            state.select(Some(self.selected));
        }
        frame.render_stateful_widget(table, area, &mut state);
    }

    fn draw_log(&self, frame: &mut Frame, area: ratatui::layout::Rect) {
        let title = self
            .selected_row()
            .map(|r| format!(" {}/{} ", r.category, r.package))
            .unwrap_or_else(|| " no log selected ".to_string());
        let block = Block::bordered().title(title);
        let paragraph = match self.selected_row() {
            None => Paragraph::new("No elog selected.").block(block),
            Some(_) if self.log.is_empty() => Paragraph::new("(empty log)").block(block),
            Some(_) => Paragraph::new(self.log.join("\n"))
                .block(block)
                .wrap(Wrap { trim: false })
                .scroll((self.log_scroll, 0)),
        };
        frame.render_widget(paragraph, area);
    }

    fn status_line(&self) -> Line<'_> {
        let position = if self.shown.is_empty() {
            0
        } else {
            self.selected + 1
        };
        let direction = if self.ascending { "asc" } else { "desc" };
        let mut text = format!(
            "{position}/{} shown, {} elog files | sort {} {direction}",
            self.shown.len(),
            self.catalog.len(),
            self.sort.name()
        );
        if !self.filter.is_empty() {
            text.push_str(&format!(" | filter {:?}", self.filter));
        }
        text.push_str(" | / search  c/p/a/t sort  r reverse  Space log  q quit");
        Line::from(text)
    }
}

/// Runs the viewer on the current terminal until the user quits.
///
/// # Errors
/// The elog directory cannot be read, or the terminal cannot be set up.
pub fn run(common: &Common, scan: ScanFn, counts: CountsFn) -> Result<(), String> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("the viewer needs a terminal".into());
    }
    let mut app = App::new(common, scan, counts)?;
    if app.file_count() == 0 {
        return Err("no elog files".to_string());
    }
    let _guard = TtyGuard::enter()?;
    let backend = CrosstermBackend::new(std::io::stdout());
    let mut terminal = ratatui::Terminal::new(backend).map_err(|e| e.to_string())?;
    while !app.should_quit() {
        terminal
            .draw(|frame| app.draw(frame))
            .map_err(|e| e.to_string())?;
        if event::poll(POLL).map_err(|e| e.to_string())? {
            match event::read().map_err(|e| e.to_string())? {
                Event::Key(key) => app.on_key(key),
                Event::Resize(_, _) => {}
                _ => {}
            }
        } else {
            app.tick();
        }
    }
    Ok(())
}

/// Restores the terminal when the viewer ends, including on an early error.
struct TtyGuard;

impl TtyGuard {
    fn enter() -> Result<TtyGuard, String> {
        enable_raw_mode().map_err(|e| format!("cannot set the terminal mode: {e}"))?;
        execute!(std::io::stdout(), EnterAlternateScreen)
            .map_err(|e| format!("cannot open the alternate screen: {e}"))?;
        Ok(TtyGuard)
    }
}

impl Drop for TtyGuard {
    fn drop(&mut self) {
        let _ = execute!(std::io::stdout(), LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}

/// The class the `Type` column shows: the highest one present, as elogv's
/// `get_class` orders them; `INFO` when the file has no class header.
fn file_kind(path: &Path, count: CountsFn) -> String {
    let counts = std::fs::read(path)
        .map(|b| count(&String::from_utf8_lossy(&b)))
        .unwrap_or([0; 5]);
    for (i, kind) in [
        (2, "ERROR"),
        (1, "WARN"),
        (3, "LOG"),
        (4, "QA"),
        (0, "INFO"),
    ] {
        if counts[i] > 0 {
            return kind.to_string();
        }
    }
    "INFO".to_string()
}

fn kind_rank(kind: &str) -> u8 {
    match kind {
        "ERROR" => 0,
        "WARN" => 1,
        "LOG" => 2,
        "QA" => 3,
        _ => 4,
    }
}

/// `name-1.0-r1` -> `name`: the world file names packages without a version.
fn package_stem(pf: &str) -> &str {
    let bytes = pf.as_bytes();
    for (i, _) in pf.match_indices('-') {
        if bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            return &pf[..i];
        }
    }
    pf
}

/// `category/package` names in the world file below `root`.
fn world_packages(root: &Path) -> HashSet<String> {
    let db = portage_vdb::for_root(root);
    let atoms = db.world().map(|w| w.atoms).unwrap_or_default();
    atoms
        .iter()
        .filter_map(|atom| portage_dep::parse_atom(atom.trim()))
        .map(|atom| format!("{}/{}", atom.category, atom.package))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_stem_stops_at_the_version() {
        assert_eq!(package_stem("foo-1.0"), "foo");
        assert_eq!(package_stem("foo-bar-2.3-r1"), "foo-bar");
        assert_eq!(package_stem("foo"), "foo");
        assert_eq!(package_stem("foo-1"), "foo");
    }
}
