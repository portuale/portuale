//! Tests of the emulator, the freeze files and the replay seam.
//!
//! Each test drives a real `vt100` parser through the same paths the job
//! runner uses, then reads the result back through `lines.idx`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use portuale_agent::lines::FrozenLines;
use portuale_agent::meta::{LINES_FILE, LINES_INDEX_FILE};
use portuale_agent::{Emulator, Error};
use portuale_agent_proto::{Attrs, Color, Line, StyleRun};

/// A scratch directory removed when the test ends.
struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "portuale-agent-emulator-{}-{name}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Read every frozen row from the job directory, oldest first.
fn frozen_lines(dir: &Path) -> Vec<Line> {
    let mut lines = FrozenLines::open(dir).unwrap();
    (0..lines.count())
        .map(|index| lines.get(index).unwrap())
        .collect()
}

#[test]
fn a_carriage_return_progress_bar_freezes_as_one_row() {
    let dir = TestDir::new("cr");
    {
        let mut emulator = Emulator::create(dir.path(), 2, 80).unwrap();
        emulator.process(b"working -\\|/- \rworking ... done!\r\n");
        emulator.process(b"\r\n");
        assert_eq!(emulator.frozen_lines(), 1);
    }
    let lines = frozen_lines(dir.path());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].text, "working ... done!");
}

#[test]
fn colour_runs_survive_the_round_trip() {
    let dir = TestDir::new("colour");
    {
        let mut emulator = Emulator::create(dir.path(), 2, 80).unwrap();
        emulator.process(b"\x1b[31mred\x1b[32mgreen\x1b[m\r\n\r\n");
    }
    let lines = frozen_lines(dir.path());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].text, "redgreen");
    assert_eq!(
        lines[0].styles,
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
fn a_non_bmp_row_round_trips_with_scalar_offsets() {
    let dir = TestDir::new("non-bmp");
    {
        let mut emulator = Emulator::create(dir.path(), 2, 80).unwrap();
        // `x`, then bold `𝄞é`, then plain `y`.
        emulator.process("x\x1b[1m𝄞é\x1b[my\r\n\r\n".as_bytes());
    }
    let lines = frozen_lines(dir.path());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].text, "x𝄞éy");
    assert_eq!(lines[0].text.chars().count(), 4);
    assert_eq!(lines[0].styles.len(), 1, "{:?}", lines[0].styles);
    let run = &lines[0].styles[0];
    assert_eq!(run.start, 1);
    assert_eq!(run.len, 2);
    assert!(run.attrs.bold);
    // The slice taken with the scalar offsets is the styled text.
    let styled: String = lines[0]
        .text
        .chars()
        .skip(run.start as usize)
        .take(run.len as usize)
        .collect();
    assert_eq!(styled, "𝄞é");
}

#[test]
fn an_alternate_screen_produces_no_frozen_rows() {
    let dir = TestDir::new("alternate");
    {
        let mut emulator = Emulator::create(dir.path(), 2, 80).unwrap();
        emulator.process(b"\x1b[?1049h");
        for _ in 0..6 {
            emulator.process(b"a pager row\r\n");
        }
        assert_eq!(emulator.frozen_lines(), 0, "a pager produced history");
        emulator.process(b"\x1b[?1049l");
        assert_eq!(emulator.frozen_lines(), 0);
        // The primary screen still freezes normally after the pager closes.
        emulator.process(b"after the pager\r\n\r\n");
        assert_eq!(emulator.frozen_lines(), 1);
    }
    let lines = frozen_lines(dir.path());
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].text, "after the pager");
}

#[test]
fn a_wrapped_line_is_frozen_as_its_physical_rows() {
    let dir = TestDir::new("wrap");
    {
        let mut emulator = Emulator::create(dir.path(), 2, 5).unwrap();
        emulator.process(b"abcdefghij\r\n\r\n");
    }
    let lines = frozen_lines(dir.path());
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(lines[0].text, "abcde");
    assert_eq!(lines[1].text, "fghij");
    let joined: String = lines.iter().map(|line| line.text.as_str()).collect();
    assert_eq!(joined, "abcdefghij");
}

#[test]
fn the_index_length_is_the_frozen_count_and_each_row_reads_back() {
    let dir = TestDir::new("index");
    let count;
    {
        let mut emulator = Emulator::create(dir.path(), 3, 80).unwrap();
        for number in 1..=10 {
            emulator.process(format!("line {number}\r\n").as_bytes());
        }
        count = emulator.frozen_lines();
        assert!(count > 0 && count < 10, "{count} of 10 rows frozen");
        assert_eq!(
            fs::metadata(dir.path().join(LINES_INDEX_FILE))
                .unwrap()
                .len(),
            count * 8
        );
        assert!(
            fs::metadata(dir.path().join(LINES_FILE)).unwrap().len() > 0,
            "lines.dat is empty"
        );
    }
    let mut lines = FrozenLines::open(dir.path()).unwrap();
    assert_eq!(lines.count(), count);
    for index in 0..count {
        assert_eq!(
            lines.get(index).unwrap().text,
            format!("line {}", index + 1)
        );
    }
    assert!(matches!(lines.get(count), Err(Error::NoSuchLine(index)) if index == count));
}

#[test]
fn replaying_the_raw_stream_adds_no_line_and_ends_on_the_same_screen() {
    let dir = TestDir::new("replay");
    let mut raw = Vec::new();
    raw.extend_from_slice(b"\x1b[32m>>> Emerging (1 of 1)\x1b[m\r\n");
    for number in 1..=40 {
        raw.extend_from_slice(format!("building row {number}\r\n").as_bytes());
        if number % 7 == 0 {
            raw.extend_from_slice(b"spin -\\|/- \rspin ... done!\r\n");
        }
    }

    let screen;
    let frozen;
    let index_len;
    {
        let mut emulator = Emulator::create(dir.path(), 6, 40).unwrap();
        emulator.process(&raw);
        frozen = emulator.frozen_lines();
        assert!(frozen > 0, "nothing scrolled off");
        screen = emulator.screen_contents_formatted();
        index_len = fs::metadata(dir.path().join(LINES_INDEX_FILE))
            .unwrap()
            .len();
    }

    {
        let mut replay = Emulator::replay(dir.path(), 6, 40).unwrap();
        replay.process(&raw);
        assert_eq!(replay.frozen_lines(), frozen, "the replay froze a row");
        assert_eq!(
            replay.screen_contents_formatted(),
            screen,
            "the replay ended on a different screen"
        );
        assert_eq!(replay.take_error(), None);
    }
    assert_eq!(
        fs::metadata(dir.path().join(LINES_INDEX_FILE))
            .unwrap()
            .len(),
        index_len,
        "the replay appended to lines.idx"
    );
    assert_eq!(frozen_lines(dir.path()).len() as u64, frozen);
}

#[test]
fn the_real_emerge_capture_replays_without_a_new_row() {
    let raw = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../LLM/evidence/02.976/emerge-phases.raw"
    ))
    .expect("the S0 capture");
    let dir = TestDir::new("replay-capture");

    let screen;
    let frozen;
    let index_len;
    {
        let mut emulator = Emulator::create(dir.path(), 48, 160).unwrap();
        emulator.process(&raw);
        frozen = emulator.frozen_lines();
        assert!(frozen > 0, "nothing in the capture scrolled off");
        screen = emulator.screen_contents_formatted();
        index_len = fs::metadata(dir.path().join(LINES_INDEX_FILE))
            .unwrap()
            .len();
    }

    {
        let mut replay = Emulator::replay(dir.path(), 48, 160).unwrap();
        replay.process(&raw);
        assert_eq!(replay.frozen_lines(), frozen, "the replay froze a row");
        assert_eq!(
            replay.screen_contents_formatted(),
            screen,
            "the replay ended on a different screen"
        );
        assert_eq!(replay.take_error(), None);
    }
    assert_eq!(
        fs::metadata(dir.path().join(LINES_INDEX_FILE))
            .unwrap()
            .len(),
        index_len,
        "the replay appended to lines.idx"
    );
    assert_eq!(frozen_lines(dir.path()).len() as u64, frozen);
}

#[test]
fn total_lines_counts_frozen_rows_and_the_non_empty_screen() {
    let dir = TestDir::new("total");
    let mut emulator = Emulator::create(dir.path(), 3, 80).unwrap();
    assert_eq!(emulator.total_lines(), 0);
    emulator.process(b"a\r\nb\r\n");
    assert_eq!(emulator.frozen_lines(), 0);
    assert_eq!(emulator.total_lines(), 2);
    emulator.process(b"c\r\nd\r\ne\r\n");
    assert!(emulator.frozen_lines() > 0);
    assert_eq!(emulator.total_lines(), 5);
    for number in 1..=20 {
        emulator.process(format!("line {number}\r\n").as_bytes());
    }
    assert_eq!(emulator.total_lines(), 25);
    assert_eq!(emulator.total_lines(), emulator.frozen_lines() + 2);
}

#[test]
fn the_screen_is_encoded_as_physical_rows_with_styles() {
    let dir = TestDir::new("screen");
    let mut emulator = Emulator::create(dir.path(), 3, 5).unwrap();
    // Ten red characters at five columns wrap onto two rows; the capture
    // carries the colour across the row boundary, as the terminal does.
    emulator.process(b"\x1b[31mabcdefghij\x1b[m\r\n\x1b[32mgreen\x1b[m");
    let rows = emulator.screen_rows();
    assert_eq!(rows.len(), 3, "{rows:?}");
    assert_eq!(rows[0].0, 0);
    assert_eq!(rows[0].1.text, "abcde");
    assert_eq!(rows[0].1.styles[0].fg, Some(Color::Indexed(1)));
    assert_eq!(rows[1].0, 1);
    assert_eq!(rows[1].1.text, "fghij");
    assert_eq!(rows[1].1.styles[0].fg, Some(Color::Indexed(1)));
    assert_eq!(rows[2].0, 2);
    assert_eq!(rows[2].1.text, "green");
    assert_eq!(rows[2].1.styles[0].fg, Some(Color::Indexed(2)));
    assert_eq!(
        emulator.screen_lines(),
        rows.into_iter().map(|(_, line)| line).collect::<Vec<_>>()
    );
    assert_eq!(emulator.total_lines(), 3);
}

#[test]
fn a_wide_character_screen_row_round_trips() {
    let dir = TestDir::new("screen-wide");
    let mut emulator = Emulator::create(dir.path(), 2, 5).unwrap();
    emulator.process("漢漢漢".as_bytes());
    let rows = emulator.screen_rows();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].1.text, "漢漢");
    assert_eq!(rows[1].1.text, "漢");
}

#[test]
fn a_blank_screen_row_is_left_out_of_the_document() {
    let dir = TestDir::new("screen-blank");
    let mut emulator = Emulator::create(dir.path(), 3, 20).unwrap();
    emulator.process(b"one\r\n\r\nthree");
    let rows = emulator.screen_rows();
    assert_eq!(rows.iter().map(|(row, _)| *row).collect::<Vec<_>>(), [0, 2]);
    assert_eq!(emulator.total_lines(), 2);
}

#[test]
fn the_cursor_is_reported_where_the_screen_holds_it() {
    let dir = TestDir::new("cursor");
    let mut emulator = Emulator::create(dir.path(), 3, 20).unwrap();
    emulator.process(b"one\r\ntwo");
    assert_eq!(emulator.cursor(), (1, 3, true));
    emulator.process(b"\x1b[?25l");
    assert_eq!(emulator.cursor(), (1, 3, false));
}
