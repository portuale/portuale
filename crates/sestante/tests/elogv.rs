//! The `elogv` viewer: screen, sorting, search, world bold, refresh and the
//! no-persistence rule, on hand-built elog files.
//!
//! Behaviour sources: `app-portage/elogv` 0.8.4 (`gentoo/elogv` master, file
//! `elogv`) for the keys, the class precedence and Space-scrolls-log;
//! `app-portage/elogviewer` 3.4 (`Synss/elogviewer` v3.4, `uiview.py`,
//! `uimodel.py`) for the sortable columns, the search box, the log below and
//! the status count; the owner's TUI spec of 2026-11-30 for the four-column
//! table, world bold, Date-first order, live refresh and no persistence.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::style::Modifier;
use sestante::common::{Common, Output, VdbSpec};
use sestante::elog_viewer::{App, Entry, SortColumn};

/// The classes `elog.rs` counts, in its order.
const CLASSES: [&str; 5] = ["INFO", "WARN", "ERROR", "LOG", "QA"];

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn setup(name: &str) -> PathBuf {
    let root = support::scratch(name);
    w(
        &root,
        "var/log/portuale/elog/app-misc:foo-1:20240102-030405.log",
        "INFO: prepare\nfirst\nWARN: install\nbeware\nLOG: postinst\nhello\nQA: install\nx\n",
    );
    w(
        &root,
        "var/log/portuale/elog/dev-lang:bar-2:20250101-000000.log",
        "ERROR: compile\nboom\n",
    );
    w(&root, "var/log/portuale/elog/summary.log", "summary text\n");
    root
}

fn common(root: &Path) -> Common {
    Common {
        vdb: VdbSpec::Files,
        host: None,
        output: Output::Text,
        root: root.to_path_buf(),
    }
}

/// The test's stand-in for `elogv`'s `elog::list`, using the same names.
fn scan(c: &Common) -> Result<Vec<Entry>, String> {
    let dir = c.root.join("var/log/portuale/elog");
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(out);
    };
    for e in entries.flatten() {
        let path = e.path();
        if path.is_dir() {
            let category = e.file_name().to_string_lossy().into_owned();
            if let Ok(sub) = fs::read_dir(&path) {
                for f in sub.flatten() {
                    let name = f.file_name().to_string_lossy().into_owned();
                    if let Some((pf, stamp)) =
                        name.strip_suffix(".log").and_then(|s| s.rsplit_once(':'))
                    {
                        out.push(entry(f.path(), &category, pf, stamp));
                    }
                }
            }
        } else if let Some((rest, stamp)) = e
            .file_name()
            .to_string_lossy()
            .strip_suffix(".log")
            .and_then(|s| s.rsplit_once(':'))
            && let Some((category, pf)) = rest.split_once(':')
        {
            out.push(entry(path, category, pf, stamp));
        }
    }
    Ok(out)
}

fn entry(path: PathBuf, category: &str, pf: &str, stamp: &str) -> Entry {
    Entry {
        path,
        cpv: format!("{category}/{pf}"),
        stamp: stamp.to_string(),
        // The date text is elog.rs's job (pinned in `tests/eread.rs`); the
        // table sorts on the stamp.
        date: stamp.to_string(),
    }
}

/// The test's stand-in for `elog::class_counts`.
fn counts(text: &str) -> [usize; 5] {
    let mut n = [0; 5];
    for line in text.lines() {
        if let Some((class, phase)) = line.split_once(": ")
            && !phase.is_empty()
            && !phase.contains(' ')
            && let Some(i) = CLASSES.iter().position(|c| *c == class)
        {
            n[i] += 1;
        }
    }
    n
}

fn open(root: &Path) -> App {
    App::new(&common(root), scan, counts).unwrap()
}

fn press(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        press(app, KeyCode::Char(c));
    }
}

fn draw(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal
}

fn screen(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let area = *buffer.area();
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn bold_row(terminal: &Terminal<TestBackend>, needle: &str) -> bool {
    let buffer = terminal.backend().buffer();
    let area = *buffer.area();
    for y in 0..area.height {
        let line: String = (0..area.width).map(|x| buffer[(x, y)].symbol()).collect();
        if let Some(pos) = line.find(needle) {
            let start = pos as u16;
            return (0..needle.len() as u16)
                .all(|i| buffer[(start + i, y)].modifier.contains(Modifier::BOLD));
        }
    }
    false
}

fn packages(app: &App) -> Vec<String> {
    app.rows().iter().map(|r| r.package.clone()).collect()
}

fn tree(root: &Path) -> Vec<(PathBuf, u64)> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(PathBuf, u64)>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            if path.is_dir() {
                walk(&path, base, out);
            } else {
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((path.strip_prefix(base).unwrap().to_path_buf(), len));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn viewer_shows_four_columns_with_the_newest_log_first() {
    let root = setup("elogv-columns");
    let mut app = open(&root);
    assert_eq!(packages(&app), ["bar-2", "foo-1"]);
    // `summary.log` is not a package log; both originals exclude it.
    assert_eq!(app.file_count(), 2);
    let terminal = draw(&mut app, 100, 30);
    let text = screen(&terminal);
    for header in ["Category", "Package", "Type", "Date"] {
        assert!(text.contains(header), "{header} missing:\n{text}");
    }
    assert!(text.contains("2 elog files"), "{text}");
    assert!(text.contains("bar-2") && text.contains("foo-1"), "{text}");
    // The lower half shows the selected log.
    assert!(text.contains("boom"), "{text}");
}

#[test]
fn viewer_type_is_the_highest_class_present() {
    let root = setup("elogv-type");
    w(
        &root,
        "var/log/portuale/elog/a:a-1:20250201-000000.log",
        "QA: install\nql\nINFO: prepare\ninfo\n",
    );
    w(
        &root,
        "var/log/portuale/elog/b:b-1:20250202-000000.log",
        "LOG: postinst\nlog\nQA: install\nqa\n",
    );
    w(
        &root,
        "var/log/portuale/elog/c:c-1:20250203-000000.log",
        "WARN: install\nw\nERROR: compile\ne\n",
    );
    w(
        &root,
        "var/log/portuale/elog/d:d-1:20250204-000000.log",
        "no class header\n",
    );
    let app = open(&root);
    let kind = |package: &str| {
        app.rows()
            .iter()
            .find(|r| r.package == package)
            .map(|r| r.kind.clone())
            .unwrap()
    };
    // elogv 0.8.4 `get_class`: ERROR > WARN > LOG > QA > INFO, `INFO` by default.
    assert_eq!(kind("c-1"), "ERROR");
    assert_eq!(kind("b-1"), "LOG");
    assert_eq!(kind("a-1"), "QA");
    assert_eq!(kind("d-1"), "INFO");
    // The fixture has INFO, WARN, LOG and QA; WARN is the highest.
    assert_eq!(kind("foo-1"), "WARN");
}

#[test]
fn viewer_shows_the_selected_log_and_space_pages_it() {
    let root = support::scratch("elogv-log");
    let lines: String = (1..=60).map(|i| format!("line {i:02}\n")).collect();
    w(
        &root,
        "var/log/portuale/elog/dev-lang:long-1:20260101-000000.log",
        &lines,
    );
    let mut app = open(&root);
    let terminal = draw(&mut app, 100, 30);
    let text = screen(&terminal);
    assert!(text.contains("line 01"), "{text}");
    assert!(!text.contains("line 30"), "{text}");

    press(&mut app, KeyCode::Char(' '));
    let text = screen(&draw(&mut app, 100, 30));
    assert!(!text.contains("line 01"), "{text}");
    assert!(text.contains("line 13"), "{text}");

    // elogv's `show_log` restarts at the top after the last page.
    for _ in 0..4 {
        press(&mut app, KeyCode::Char(' '));
    }
    let text = screen(&draw(&mut app, 100, 30));
    assert!(text.contains("line 01"), "{text}");
}

#[test]
fn viewer_sorts_by_every_column_and_reverses() {
    let root = setup("elogv-sort");
    let mut app = open(&root);
    assert_eq!(app.sort(), (SortColumn::Date, false));
    assert_eq!(packages(&app), ["bar-2", "foo-1"]);

    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.sort(), (SortColumn::Category, true));
    assert_eq!(packages(&app), ["foo-1", "bar-2"]);
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.sort(), (SortColumn::Category, false));
    assert_eq!(packages(&app), ["bar-2", "foo-1"]);

    press(&mut app, KeyCode::Char('p'));
    assert_eq!(app.sort(), (SortColumn::Package, true));
    assert_eq!(packages(&app), ["bar-2", "foo-1"]);

    press(&mut app, KeyCode::Char('c'));
    assert_eq!(app.sort(), (SortColumn::Kind, true));
    assert_eq!(packages(&app), ["bar-2", "foo-1"]);

    press(&mut app, KeyCode::Char('t'));
    assert_eq!(app.sort(), (SortColumn::Date, false));
    assert_eq!(packages(&app), ["bar-2", "foo-1"]);
    press(&mut app, KeyCode::Char('r'));
    assert_eq!(app.sort(), (SortColumn::Date, true));
    assert_eq!(packages(&app), ["foo-1", "bar-2"]);
}

#[test]
fn viewer_search_filters_the_table() {
    let root = setup("elogv-search");
    let mut app = open(&root);
    press(&mut app, KeyCode::Char('/'));
    assert!(app.searching());
    type_text(&mut app, "foo");
    assert_eq!(app.filter(), "foo");
    press(&mut app, KeyCode::Enter);
    assert!(!app.searching());
    assert_eq!(packages(&app), ["foo-1"]);
    assert_eq!(app.file_count(), 2);
    let terminal = draw(&mut app, 100, 30);
    let text = screen(&terminal);
    assert!(text.contains("foo-1"), "{text}");
    assert!(!text.contains("bar-2"), "{text}");
    assert!(text.contains("1/1 shown, 2 elog files"), "{text}");

    press(&mut app, KeyCode::Char('/'));
    app.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    assert_eq!(app.filter(), "");
    assert_eq!(packages(&app), ["bar-2", "foo-1"]);
    press(&mut app, KeyCode::Esc);
    assert!(!app.searching());
    assert!(!app.should_quit());
}

#[test]
fn viewer_bolds_world_packages_and_nothing_without_a_world_file() {
    let root = setup("elogv-world");
    w(
        &root,
        "var/lib/portage/world",
        "app-misc/foo\n@app-misc/empty\n",
    );
    let mut app = open(&root);
    assert!(app.rows().iter().any(|r| r.package == "foo-1" && r.world));
    assert!(app.rows().iter().any(|r| r.package == "bar-2" && !r.world));
    let terminal = draw(&mut app, 100, 30);
    assert!(bold_row(&terminal, "foo-1"), "{}", screen(&terminal));
    assert!(!bold_row(&terminal, "bar-2"), "{}", screen(&terminal));

    fs::remove_file(root.join("var/lib/portage/world")).unwrap();
    let mut app = open(&root);
    assert!(app.rows().iter().all(|r| !r.world));
    let terminal = draw(&mut app, 100, 30);
    assert!(!bold_row(&terminal, "foo-1"), "{}", screen(&terminal));
}

/// The places a viewer could leave state below `$HOME`: its config, state,
/// data and cache dirs and a dotfile. One `stat` each, never a walk of the
/// whole home, so the check is fast and does not depend on what else is
/// writing there.
const HOME_STATE_PATHS: [&str; 10] = [
    ".config/sestante",
    ".config/elogv",
    ".local/state/sestante",
    ".local/state/elogv",
    ".local/share/sestante",
    ".local/share/elogv",
    ".cache/sestante",
    ".cache/elogv",
    ".sestante",
    ".elogv",
];

fn probe_home(home: &Path) -> Vec<String> {
    HOME_STATE_PATHS
        .iter()
        .map(|rel| match fs::symlink_metadata(home.join(rel)) {
            Ok(m) => format!("{rel}: {} bytes, modified {:?}", m.len(), m.modified().ok()),
            Err(_) => format!("{rel}: absent"),
        })
        .collect()
}

#[test]
fn viewer_starts_fresh_on_every_restart_and_writes_nothing() {
    let root = setup("elogv-no-memory");
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let home_before = home.as_ref().map(|h| probe_home(h));
    let before = tree(&root);

    let mut first = open(&root);
    press(&mut first, KeyCode::Char('/'));
    type_text(&mut first, "foo");
    press(&mut first, KeyCode::Enter);
    press(&mut first, KeyCode::Char('p'));
    press(&mut first, KeyCode::Char('j'));
    let _ = draw(&mut first, 100, 30);
    drop(first);

    let mut second = open(&root);
    assert_eq!(second.sort(), (SortColumn::Date, false));
    assert_eq!(second.filter(), "");
    assert_eq!(second.selected(), 0);
    let _ = draw(&mut second, 100, 30);

    assert_eq!(tree(&root), before, "the viewer wrote below --root");
    let home_after = home.as_ref().map(|h| probe_home(h));
    assert_eq!(home_after, home_before, "the viewer wrote below HOME");
}

#[test]
fn viewer_tick_adds_new_logs_and_keeps_the_selection() {
    let root = setup("elogv-tick");
    let mut app = open(&root);
    press(&mut app, KeyCode::Char('j'));
    let selected = app.rows()[app.selected()].package.clone();
    assert_eq!(selected, "foo-1");

    w(
        &root,
        "var/log/portuale/elog/sys-apps:baz-3:20260101-000000.log",
        "WARN: install\nnew\n",
    );
    app.tick();
    assert_eq!(app.file_count(), 3);
    assert_eq!(packages(&app), ["baz-3", "bar-2", "foo-1"]);
    assert_eq!(app.rows()[app.selected()].package, selected);

    fs::remove_file(root.join("var/log/portuale/elog/dev-lang:bar-2:20250101-000000.log")).unwrap();
    app.tick();
    assert_eq!(app.file_count(), 2);
    assert_eq!(packages(&app), ["baz-3", "foo-1"]);
    assert_eq!(app.selected(), 1);
}

#[test]
fn help_documents_the_viewer_keys_and_the_terminal_rule() {
    let root = setup("elogv-help");
    let (rc, out, _) = support::on(&root, &["elogv", "--help"]);
    assert_eq!(rc, 0);
    for text in [
        "Category, Package, Type, Date",
        "stdin and stdout are both a TTY",
        "--json",
        "-f TEXT",
        "Space",
        "Ctrl-U",
    ] {
        assert!(out.contains(text), "{text:?} missing from:\n{out}");
    }
}

#[test]
fn piped_use_keeps_the_listing() {
    let root = setup("elogv-piped");
    let (rc, out, _) = support::on(&root, &["elogv"]);
    assert_eq!(rc, 0);
    assert_eq!(out.lines().count(), 3);
    assert!(out.lines().next().unwrap().starts_with("dev-lang/bar-2  "));
    let (_, out, _) = support::on(&root, &["elogv", "--json"]);
    assert!(out.contains("\"counts\":{\"INFO\":0,\"WARN\":0,\"ERROR\":1,\"LOG\":0,\"QA\":0}"));
    let (_, out, _) = support::on(&root, &["elogv", "-f", "foo"]);
    assert_eq!(out.lines().count(), 1);
}

#[test]
fn empty_directory_is_exit_1() {
    let root = support::scratch("elogv-empty");
    assert_eq!(support::on(&root, &["elogv"]).0, 1);
}
