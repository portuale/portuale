//! Tests of views, the frame scheduler and the raw-output reader.
//!
//! Every test drives time explicitly: `now_ms` is a parameter of `frame`, so
//! no test sleeps to reach a tick. A "job" is a directory the runner could
//! have written, with `meta.json`, `lines.dat`/`lines.idx` and, when it has
//! ended, `screen.dat`; one test runs a real job to cover the live emulator.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use portuale_agent::lines::{FrozenLines, write_screen};
use portuale_agent::meta::{LINES_FILE, LINES_INDEX_FILE, META_FILE, PTY_FILE, SCREEN_FILE};
use portuale_agent::{Error, MAX_LOG_BYTES, Runner};
use portuale_agent_proto::{
    Anchor, DEFAULT_MAX_FRAME_BYTES, JobId, JobState, Line, LogRequest, LogResponse, RunRequest,
    ViewFrame, ViewMode,
};

/// A scratch directory removed when the test ends.
struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "portuale-agent-views-{}-{name}-{}",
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

/// A runner over the scratch directory. Its worker never gets a job from these
/// tests unless one is submitted.
fn start_runner(dir: &TestDir) -> Runner {
    Runner::with_executable(dir.path(), env!("CARGO_BIN_EXE_portuale-agent")).unwrap()
}

/// A job directory the runner would have written, with a record so a view may
/// open it.
fn make_job(dir: &TestDir, job: &str) -> JobId {
    let job = JobId::new(job);
    let path = dir.path().join(job.as_str());
    fs::create_dir_all(&path).unwrap();
    fs::write(
        path.join(META_FILE),
        b"{\"format_version\":1,\"job\":\"x\",\"state\":\"done\",\"argv\":[],\"cols\":160,\"rows\":48,\"created_at_ms\":0}",
    )
    .unwrap();
    fs::write(path.join(PTY_FILE), b"").unwrap();
    fs::write(path.join(LINES_FILE), b"").unwrap();
    fs::write(path.join(LINES_INDEX_FILE), b"").unwrap();
    job
}

/// Freeze `count` plain rows named `row <n>`.
fn freeze(dir: &TestDir, job: &JobId, count: u64) -> FrozenLines {
    let mut lines = FrozenLines::create(&dir.path().join(job.as_str())).unwrap();
    for number in 0..count {
        lines.append(&Line::plain(format!("row {number}"))).unwrap();
    }
    lines
}

/// Write the final screen rows of `job`.
fn write_screen_rows(dir: &TestDir, job: &JobId, texts: &[&str]) {
    let rows: Vec<Line> = texts.iter().map(|text| Line::plain(*text)).collect();
    write_screen(&dir.path().join(job.as_str()), &rows).unwrap();
}

/// The text of each row a frame carries, in frame order.
fn texts(frame: &ViewFrame) -> Vec<String> {
    frame
        .lines
        .iter()
        .map(|(_, line)| line.text.clone())
        .collect()
}

#[test]
fn a_static_job_sends_one_full_frame_and_then_nothing() {
    let dir = TestDir::new("static");
    let runner = start_runner(&dir);
    let job = make_job(&dir, "static-000001");
    let lines = freeze(&dir, &job, 100);
    write_screen_rows(&dir, &job, &["screen one", "screen two"]);
    drop(lines);

    let view = runner.views().open(&job, Anchor::Line(10), 5, 10).unwrap();
    let frame = runner.views().frame(view, 0).unwrap().expect("first frame");
    assert_eq!(frame.seq, 0);
    assert_eq!(frame.mode, ViewMode::Fixed);
    assert_eq!(frame.first_line, 10);
    assert_eq!(frame.total_lines, 102);
    assert_eq!(
        texts(&frame),
        ["row 10", "row 11", "row 12", "row 13", "row 14"]
    );
    assert!(frame.cursor.is_none(), "a finished job has no cursor");

    for now in [1, 10, 100, 1_000, 10_000] {
        assert!(
            runner.views().frame(view, now).unwrap().is_none(),
            "a frame at {now} ms for a static job"
        );
    }
}

#[test]
fn a_thousand_rows_a_second_produces_at_most_eleven_frames() {
    let dir = TestDir::new("rate");
    let runner = start_runner(&dir);
    let job = make_job(&dir, "rate-000001");
    let mut lines = freeze(&dir, &job, 0);
    let view = runner.views().open(&job, Anchor::Tail, 40, 10).unwrap();

    let mut frames = 0;
    let mut sent_numbers = std::collections::HashSet::new();
    for now in 0..=1_000_u64 {
        // The job gains one row every millisecond: 1,000 rows/s.
        lines.append(&Line::plain(format!("row {now}"))).unwrap();
        if let Some(frame) = runner.views().frame(view, now).unwrap() {
            frames += 1;
            assert_eq!(frame.mode, ViewMode::Tail);
            assert_eq!(frame.seq, frames - 1);
            assert!(frame.lines.len() <= 40, "{} rows", frame.lines.len());
            for (number, _) in &frame.lines {
                assert!(sent_numbers.insert(*number), "row {number} was sent twice");
            }
        }
    }
    assert_eq!(frames, 11, "{frames} frames in one second at 10 fps");
}

#[test]
fn a_zero_rate_only_answers_a_forced_frame() {
    let dir = TestDir::new("forced");
    let runner = start_runner(&dir);
    let job = make_job(&dir, "forced-000001");
    let mut lines = freeze(&dir, &job, 10);
    let view = runner.views().open(&job, Anchor::Tail, 5, 0).unwrap();

    assert!(runner.views().frame(view, 0).unwrap().is_none());
    assert!(
        runner.views().frame(view, 1_000).unwrap().is_none(),
        "max_fps = 0 produced a frame without a forced call"
    );

    let frame = runner
        .views()
        .force_frame(view, 1_000)
        .unwrap()
        .expect("the forced first frame");
    assert_eq!(frame.seq, 0);
    assert_eq!(frame.first_line, 5);
    assert_eq!(texts(&frame), ["row 5", "row 6", "row 7", "row 8", "row 9"]);

    assert!(
        runner.views().force_frame(view, 1_001).unwrap().is_none(),
        "a forced frame with nothing changed"
    );

    lines.append(&Line::plain("row 10")).unwrap();
    let frame = runner
        .views()
        .force_frame(view, 1_002)
        .unwrap()
        .expect("the newly visible row");
    assert_eq!(frame.seq, 1);
    assert_eq!(frame.first_line, 6);
    assert_eq!(frame.lines, [(10, Line::plain("row 10"))]);
}

#[test]
fn a_line_view_reads_ten_thousand_rows_through_the_index() {
    let dir = TestDir::new("middle");
    let runner = start_runner(&dir);
    let job = make_job(&dir, "middle-000001");
    drop(freeze(&dir, &job, 10_000));

    let view = runner
        .views()
        .open(&job, Anchor::Line(5_000), 10, 10)
        .unwrap();
    let frame = runner.views().frame(view, 0).unwrap().unwrap();
    assert_eq!(frame.first_line, 5_000);
    assert_eq!(frame.total_lines, 10_000);
    assert_eq!(texts(&frame)[0], "row 5000");
    assert_eq!(texts(&frame)[9], "row 5009");

    // The middle row reads back through its own index entry: the record at the
    // offset in `lines.idx` is the encoded row, not a neighbour's.
    let job_dir = dir.path().join(job.as_str());
    let index = fs::read(job_dir.join(LINES_INDEX_FILE)).unwrap();
    let entry = &index[5_000 * 8..5_001 * 8];
    let offset = u64::from_le_bytes(entry.try_into().unwrap());
    let dat = fs::read(job_dir.join(LINES_FILE)).unwrap();
    let end = dat[offset as usize..]
        .iter()
        .position(|byte| *byte == b'\n')
        .unwrap();
    let record: Line =
        serde_json::from_slice(&dat[offset as usize..offset as usize + end]).unwrap();
    assert_eq!(record.text, "row 5000");

    // A window that runs off the end stops at the last row.
    let tail = runner
        .views()
        .open(&job, Anchor::Line(9_995), 20, 10)
        .unwrap();
    let frame = runner.views().frame(tail, 0).unwrap().unwrap();
    assert_eq!(frame.lines.len(), 5);
    assert_eq!(texts(&frame)[4], "row 9999");
}

#[test]
fn move_rate_and_close_change_an_open_view() {
    let dir = TestDir::new("manage");
    let runner = start_runner(&dir);
    let job = make_job(&dir, "manage-000001");
    let mut lines = freeze(&dir, &job, 100);
    let views = runner.views();
    let view = views.open(&job, Anchor::Line(10), 5, 10).unwrap();
    assert_eq!(views.frame(view, 0).unwrap().unwrap().first_line, 10);

    // A move redraws the whole new window.
    views.move_view(view, Anchor::Line(50), 5).unwrap();
    let frame = views.frame(view, 100).unwrap().expect("the moved window");
    assert_eq!(frame.first_line, 50);
    assert_eq!(frame.mode, ViewMode::Fixed);
    assert_eq!(
        texts(&frame),
        ["row 50", "row 51", "row 52", "row 53", "row 54"]
    );

    // A tail move follows the end and says so.
    views.move_view(view, Anchor::Tail, 5).unwrap();
    let frame = views.frame(view, 200).unwrap().unwrap();
    assert_eq!(frame.first_line, 95);
    assert_eq!(frame.mode, ViewMode::Tail);

    // Rate 0 stops the ticks but not a forced frame.
    views.set_rate(view, 0).unwrap();
    lines.append(&Line::plain("row 100")).unwrap();
    assert!(views.frame(view, 300).unwrap().is_none());
    let frame = views.force_frame(view, 300).unwrap().unwrap();
    assert_eq!(
        frame.lines,
        [(100, Line::plain("row 100"))],
        "the row that scrolled into the tail"
    );
    assert_eq!(frame.total_lines, 101);
    assert_eq!(frame.first_line, 96);

    views.close(view).unwrap();
    assert!(matches!(
        views.frame(view, 400).unwrap_err(),
        Error::UnknownView(closed) if closed == view
    ));
    assert!(matches!(
        views.force_frame(view, 400).unwrap_err(),
        Error::UnknownView(_)
    ));
    assert!(matches!(
        views.move_view(view, Anchor::Tail, 5).unwrap_err(),
        Error::UnknownView(_)
    ));
    assert!(matches!(
        views.set_rate(view, 10).unwrap_err(),
        Error::UnknownView(_)
    ));
    assert!(matches!(
        views.close(view).unwrap_err(),
        Error::UnknownView(_)
    ));
}

#[test]
fn a_tail_view_of_a_finished_short_job_shows_its_final_screen() {
    let dir = TestDir::new("short");
    let runner = start_runner(&dir);
    let job = make_job(&dir, "short-000001");
    write_screen_rows(&dir, &job, &["one", "two", "three"]);

    let view = runner.views().open(&job, Anchor::Tail, 5, 10).unwrap();
    let frame = runner.views().frame(view, 0).unwrap().unwrap();
    assert_eq!(frame.total_lines, 3);
    assert_eq!(frame.first_line, 0);
    assert_eq!(frame.mode, ViewMode::Tail);
    assert_eq!(texts(&frame), ["one", "two", "three"]);
}

#[test]
fn a_tail_view_spans_frozen_rows_and_the_final_screen() {
    let dir = TestDir::new("mixed");
    let runner = start_runner(&dir);
    let job = make_job(&dir, "mixed-000001");
    drop(freeze(&dir, &job, 2));
    write_screen_rows(&dir, &job, &["screen one", "screen two", "screen three"]);

    let view = runner.views().open(&job, Anchor::Tail, 4, 10).unwrap();
    let frame = runner.views().frame(view, 0).unwrap().unwrap();
    assert_eq!(frame.total_lines, 5);
    assert_eq!(frame.first_line, 1);
    assert_eq!(
        frame
            .lines
            .iter()
            .map(|(number, _)| *number)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert_eq!(
        texts(&frame),
        ["row 1", "screen one", "screen two", "screen three"]
    );
}

#[test]
fn a_view_refuses_an_unknown_or_path_shaped_job() {
    let dir = TestDir::new("refuse");
    let runner = start_runner(&dir);
    let views = runner.views();
    assert!(matches!(
        views
            .open(&JobId::new("missing"), Anchor::Tail, 5, 10)
            .unwrap_err(),
        Error::UnknownJob(_)
    ));
    assert!(matches!(
        views
            .open(&JobId::new("../../etc/passwd"), Anchor::Tail, 5, 10)
            .unwrap_err(),
        Error::UnknownJob(_)
    ));
}

#[test]
fn log_reads_a_range_an_eof_and_the_cap() {
    let dir = TestDir::new("log");
    let runner = start_runner(&dir);
    let job = make_job(&dir, "log-000001");
    let mut raw = Vec::new();
    for _ in 0..3_000 {
        raw.extend((0..=255u8).collect::<Vec<u8>>());
    }
    fs::write(dir.path().join(job.as_str()).join(PTY_FILE), &raw).unwrap();

    let request = |from_byte: u64, len: u32| LogRequest {
        job: job.clone(),
        from_byte,
        len,
    };

    let response = runner.log(&request(100, 10)).unwrap();
    assert_eq!(response.from_byte, 100);
    assert_eq!(response.total_bytes, raw.len() as u64);
    assert_eq!(response.data, raw[100..110]);

    let response = runner.log(&request(raw.len() as u64, 10)).unwrap();
    assert!(response.data.is_empty());
    assert_eq!(response.from_byte, raw.len() as u64);

    let response = runner.log(&request(raw.len() as u64 + 100, 10)).unwrap();
    assert!(response.data.is_empty());
    assert_eq!(response.from_byte, raw.len() as u64);

    let response = runner.log(&request(0, 0)).unwrap();
    assert!(response.data.is_empty());

    let response = runner.log(&request(0, u32::MAX)).unwrap();
    assert_eq!(response.data.len(), MAX_LOG_BYTES);
    assert_eq!(response.data.as_slice(), &raw[..MAX_LOG_BYTES]);

    // The cap keeps the heaviest possible answer inside one protocol frame.
    let worst = LogResponse {
        from_byte: u64::MAX,
        total_bytes: u64::MAX,
        data: vec![255; MAX_LOG_BYTES],
    };
    let encoded = serde_json::to_vec(&worst).unwrap();
    assert!(
        encoded.len() < DEFAULT_MAX_FRAME_BYTES,
        "{} bytes for the heaviest log answer",
        encoded.len()
    );

    assert!(matches!(
        runner
            .log(&LogRequest {
                job: JobId::new("missing"),
                from_byte: 0,
                len: 1,
            })
            .unwrap_err(),
        Error::UnknownJob(_)
    ));
}

#[test]
fn a_tail_view_follows_a_running_job_and_keeps_its_count() {
    let dir = TestDir::new("live");
    let runner = start_runner(&dir);
    let release = dir.path().join("release");
    let script = format!(
        "printf 'ready\\nwaiting'\n\
         i=0\n\
         while [ $i -lt 500 ] && [ ! -e \"{release}\" ]; do i=$((i+1)); sleep 0.01; done\n\
         printf '\\ndone\\n'\n",
        release = release.display()
    );
    let job = runner
        .submit(RunRequest {
            argv: vec!["/bin/sh".to_owned(), "-c".to_owned(), script],
            user_extra: None,
            cols: 80,
            rows: 24,
            env_allow: None,
        })
        .unwrap();

    let started = std::time::Instant::now();
    loop {
        if runner.info(&job.job).unwrap().state == JobState::Running
            && runner.info(&job.job).unwrap().total_lines >= 2
        {
            break;
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "the job never printed its first rows"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let view = runner.views().open(&job.job, Anchor::Tail, 10, 10).unwrap();
    let frame = runner.views().frame(view, 0).unwrap().unwrap();
    assert!(
        texts(&frame).iter().any(|text| text == "ready"),
        "{frame:?}"
    );
    assert_eq!(
        frame.total_lines,
        runner.info(&job.job).unwrap().total_lines
    );
    let cursor = frame.cursor.expect("the cursor sits on the last row");
    assert!(cursor.visible);

    fs::write(&release, b"").unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");

    let frame = runner.views().force_frame(view, 1_000).unwrap().unwrap();
    assert_eq!(frame.total_lines, info.total_lines);
    assert!(
        fs::metadata(runner.job_dir(&job.job).join(SCREEN_FILE))
            .unwrap()
            .len()
            > 0,
        "the finished job has no final screen"
    );

    let fresh = runner.views().open(&job.job, Anchor::Tail, 10, 10).unwrap();
    let frame = runner.views().frame(fresh, 2_000).unwrap().unwrap();
    let all = texts(&frame).join("\n");
    assert!(all.contains("ready"), "{all:?}");
    assert!(all.contains("done"), "{all:?}");
    assert_eq!(frame.total_lines, info.total_lines);
}

/// Poll the record until the job reaches `wanted`, or fail after ten seconds.
fn wait_for_state(runner: &Runner, job: &JobId, wanted: JobState) {
    let started = Instant::now();
    loop {
        let info = runner.info(job).unwrap();
        if info.state == wanted {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "job {job} stayed {:?}, wanted {wanted:?}",
            info.state
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn resize_rewraps_later_output() {
    let dir = TestDir::new("resize-rewrap");
    let runner = start_runner(&dir);
    let job = runner
        .submit(RunRequest {
            argv: vec![
                "/bin/sh".to_owned(),
                "-c".to_owned(),
                "read -r _; printf 'x%.0s' $(seq 100); echo".to_owned(),
            ],
            user_extra: None,
            cols: 80,
            rows: 24,
            env_allow: None,
        })
        .unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);

    // The job writes nothing until the input arrives, and vt100 does not
    // reflow rows already drawn, so all 100 characters are laid out at the
    // width the terminal has when they arrive.
    runner.resize(&job.job, 24, 40).unwrap();
    runner.write_input(&job.job, b"\n").unwrap();

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");
    assert_eq!((info.rows, info.cols), (24, 40), "{info:?}");

    let view = runner.views().open(&job.job, Anchor::Tail, 10, 10).unwrap();
    let frame = runner.views().frame(view, 0).unwrap().unwrap();
    assert_eq!(
        texts(&frame),
        ["x".repeat(40), "x".repeat(40), "x".repeat(20)]
    );
}
