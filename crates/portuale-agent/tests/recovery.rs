//! Recovery at agent start: the running job is reattached through its stored
//! PTY master, records whose terminal is gone become orphaned, and a record
//! from a newer agent is refused instead of guessed at.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use portuale_agent::lines::{FrozenLines, read_screen};
use portuale_agent::meta::{
    self, JobMeta, JobStatus, LINES_FILE, LINES_INDEX_FILE, PTY_FILE, Resize, STATUS_FILE,
};
use portuale_agent::{Emulator, Runner, StoredJob};
use portuale_agent_proto::{JobId, JobState, RunRequest};

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "portuale-agent-recovery-{}-{name}-{}",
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

fn job() -> JobId {
    JobId::new("1796350930472-3311241-000000")
}

/// A running record for `job`, with empty job files as `submit` makes them.
fn running_record(root: &Path) -> PathBuf {
    running_record_with(root, "exit 0")
}

/// A running record for `job` whose argv runs `script` under `/bin/sh -c`.
fn running_record_with(root: &Path, script: &str) -> PathBuf {
    let dir = root.join(job().as_str());
    fs::create_dir_all(&dir).unwrap();
    for file in [PTY_FILE, LINES_FILE, LINES_INDEX_FILE] {
        fs::write(dir.join(file), b"").unwrap();
    }
    let request = RunRequest {
        argv: vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()],
        user_extra: None,
        cols: 40,
        rows: 6,
        env_allow: None,
    };
    let mut record = JobMeta::queued(job(), request, Vec::new(), 1);
    record.state = JobState::Running;
    record.started_at_ms = Some(2);
    record.last_event = Some("running".to_owned());
    record.save(&dir).unwrap();
    dir
}

/// Poll until `path` exists, so the command has installed its trap.
fn wait_for_path(path: &Path) {
    let started = Instant::now();
    while !path.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{} never appeared",
            path.display()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn write_status(dir: &Path, exit: i32) {
    JobStatus {
        exit: Some(exit),
        ended_at_ms: 3,
        ..JobStatus::default()
    }
    .save(dir)
    .unwrap();
}

fn runner(root: &Path) -> Runner {
    Runner::with_executable(root, env!("CARGO_BIN_EXE_portuale-agent")).unwrap()
}

/// Poll the record until it reaches `wanted`, or fail after ten seconds.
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
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_running_record_without_a_terminal_becomes_orphaned_and_closes_later() {
    let root = TestDir::new("orphan");
    let dir = running_record(root.path());
    let runner = runner(root.path());

    let info = runner.info(&job()).unwrap();
    assert_eq!(info.state, JobState::Orphaned);
    assert!(
        info.last_event.as_deref().unwrap_or("").contains("restart"),
        "the orphan should say why: {info:?}"
    );
    let record = JobMeta::load(&dir).unwrap();
    assert_eq!(record.state, JobState::Orphaned);
    assert!(
        record.reason.as_deref().unwrap_or("").contains("restart"),
        "the record should keep the reason: {record:?}"
    );

    write_status(&dir, 0);
    wait_for_state(&runner, &job(), JobState::Done);
    let info = runner.info(&job()).unwrap();
    assert_eq!(info.exit, Some(0));
    assert!(
        info.last_event
            .as_deref()
            .unwrap_or("")
            .contains("output lost"),
        "the closed record should still say the output was lost: {info:?}"
    );
}

#[test]
fn a_running_record_whose_status_exists_is_closed_on_startup() {
    let root = TestDir::new("status");
    let dir = running_record(root.path());
    write_status(&dir, 3);
    let runner = runner(root.path());

    let info = runner.info(&job()).unwrap();
    assert_eq!(info.state, JobState::Failed);
    assert_eq!(info.exit, Some(3));
    let record = JobMeta::load(&dir).unwrap();
    assert_eq!(record.state, JobState::Failed);
    assert_eq!(record.exit, Some(3));
}

#[test]
fn an_unknown_newer_format_is_orphaned_instead_of_guessed() {
    let root = TestDir::new("newer-format");
    let dir = root.path().join(job().as_str());
    fs::create_dir_all(&dir).unwrap();
    let record = serde_json::json!({
        "format_version": meta::FORMAT_VERSION + 1,
        "job": job(),
        "state": "running",
        "argv": ["/bin/true"],
        "cols": 40,
        "rows": 6,
        "created_at_ms": 1,
        "future_field": "kept",
    });
    fs::write(
        dir.join(meta::META_FILE),
        serde_json::to_vec_pretty(&record).unwrap(),
    )
    .unwrap();

    let runner = runner(root.path());
    let info = runner.info(&job()).unwrap();
    assert_eq!(info.state, JobState::Orphaned);
    assert!(
        info.last_event
            .as_deref()
            .unwrap_or("")
            .contains("newer agent"),
        "the refusal should name the version: {info:?}"
    );
    let record = JobMeta::load(&dir).unwrap();
    assert!(
        record
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("format version"),
        "the record should keep the reason: {record:?}"
    );
    let raw = fs::read_to_string(dir.join(meta::META_FILE)).unwrap();
    assert!(raw.contains("future_field"), "the unknown fields were lost");
}

#[test]
fn a_stored_master_replays_the_old_output_and_drains_the_rest() {
    let root = TestDir::new("adopt");
    let dir = running_record(root.path());

    // What the earlier agent had already written and frozen.
    let before = {
        let mut raw = Vec::new();
        for number in 1..=12 {
            raw.extend_from_slice(format!("before {number}\r\n").as_bytes());
        }
        raw
    };
    let before_frozen;
    {
        let mut emulator = Emulator::create(&dir, 6, 40).unwrap();
        emulator.process(&before);
        before_frozen = emulator.frozen_lines();
        assert!(before_frozen > 0, "the old output froze no row");
    }
    fs::write(dir.join(PTY_FILE), &before).unwrap();

    // The command the wrapper is still running, on the master we inherit.
    let pair = portuale_agent::pty::open(6, 40).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_portuale-agent"));
    command
        .arg("job-exec")
        .arg(&dir)
        .arg("--")
        .arg("/bin/sh")
        .arg("-c")
        .arg("sleep 0.2; printf 'live after restart\\r\\n'; exit 3");
    let mut child = portuale_agent::pty::spawn_in_new_session(&mut command, &pair.slave).unwrap();
    drop(pair.slave);

    let runner = Runner::adopt(
        root.path(),
        env!("CARGO_BIN_EXE_portuale-agent"),
        portuale_agent::JobScope::None,
        vec![StoredJob {
            job: job(),
            master: pair.master,
        }],
    )
    .unwrap();
    wait_for_state(&runner, &job(), JobState::Failed);

    let info = runner.info(&job()).unwrap();
    assert_eq!(info.exit, Some(3), "{info:?}");
    let raw = fs::read_to_string(dir.join(PTY_FILE)).unwrap();
    for number in 1..=12 {
        let line = format!("before {number}\r\n");
        assert_eq!(
            raw.matches(&line).count(),
            1,
            "before {number} was written again: {raw:?}"
        );
    }
    assert!(raw.contains("live after restart"), "{raw:?}");
    assert!(dir.join(STATUS_FILE).is_file());

    let mut frozen = FrozenLines::open(&dir).unwrap();
    assert!(frozen.count() >= before_frozen, "the old rows were lost");
    assert_eq!(frozen.get(0).unwrap().text, "before 1");
    assert_eq!(
        frozen.get(before_frozen - 1).unwrap().text,
        format!("before {before_frozen}")
    );
    child.wait().unwrap();
}

#[test]
fn a_stored_master_with_a_status_still_drains_before_closing() {
    let root = TestDir::new("adopt-ended");
    let dir = running_record(root.path());

    let pair = portuale_agent::pty::open(6, 40).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_portuale-agent"));
    command
        .arg("job-exec")
        .arg(&dir)
        .arg("--")
        .arg("/bin/sh")
        .arg("-c")
        .arg("printf 'during the stop\\r\\n'; exit 5");
    let mut child = portuale_agent::pty::spawn_in_new_session(&mut command, &pair.slave).unwrap();
    drop(pair.slave);
    child.wait().unwrap();
    assert!(
        dir.join(STATUS_FILE).is_file(),
        "the wrapper wrote no status"
    );

    let runner = Runner::adopt(
        root.path(),
        env!("CARGO_BIN_EXE_portuale-agent"),
        portuale_agent::JobScope::None,
        vec![StoredJob {
            job: job(),
            master: pair.master,
        }],
    )
    .unwrap();
    wait_for_state(&runner, &job(), JobState::Failed);

    let info = runner.info(&job()).unwrap();
    assert_eq!(info.exit, Some(5), "{info:?}");
    assert_eq!(
        info.total_lines, 1,
        "the buffered screen was lost: {info:?}"
    );
    let raw = fs::read_to_string(dir.join(PTY_FILE)).unwrap();
    assert!(raw.contains("during the stop"), "{raw:?}");
}

#[test]
fn an_adopted_job_can_be_cancelled_and_records_the_trap() {
    let root = TestDir::new("adopt-cancel");
    let trap_log = root.path().join("trap.log");
    let ready = root.path().join("ready");
    let script = format!(
        "trap 'echo fired >> {}; exit 130' INT; touch {}; echo ready; \
         while :; do sleep 0.05; done",
        trap_log.display(),
        ready.display()
    );
    let dir = running_record_with(root.path(), &script);

    let pair = portuale_agent::pty::open(6, 40).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_portuale-agent"));
    command
        .arg("job-exec")
        .arg(&dir)
        .arg("--")
        .arg("/bin/sh")
        .arg("-c")
        .arg(&script);
    let mut child = portuale_agent::pty::spawn_in_new_session(&mut command, &pair.slave).unwrap();
    drop(pair.slave);
    wait_for_path(&ready);

    let runner = Runner::adopt(
        root.path(),
        env!("CARGO_BIN_EXE_portuale-agent"),
        portuale_agent::JobScope::None,
        vec![StoredJob {
            job: job(),
            master: pair.master,
        }],
    )
    .unwrap();

    // The master is registered once the reattach has replayed `pty.raw`; until
    // then `cancel` reports that the job is not running.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match runner.cancel(&job()) {
            Ok(()) => break,
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Err(error) => panic!("cancel never reached the adopted job: {error}"),
        }
    }

    wait_for_state(&runner, &job(), JobState::Cancelled);
    let info = runner.info(&job()).unwrap();
    assert_eq!(info.exit, Some(130), "{info:?}");
    let fired = fs::read_to_string(&trap_log).unwrap();
    assert_eq!(fired.lines().count(), 1, "the trap ran {fired:?}");
    child.wait().unwrap();
}

#[test]
fn a_queued_record_keeps_its_place() {
    let root = TestDir::new("queued");
    let dir = root.path().join(job().as_str());
    fs::create_dir_all(&dir).unwrap();
    for file in [PTY_FILE, LINES_FILE, LINES_INDEX_FILE] {
        fs::write(dir.join(file), b"").unwrap();
    }
    let request = RunRequest {
        argv: vec!["/bin/true".to_owned()],
        user_extra: None,
        cols: 40,
        rows: 6,
        env_allow: None,
    };
    JobMeta::queued(job(), request, Vec::new(), 1)
        .save(&dir)
        .unwrap();

    let runner = runner(root.path());
    wait_for_state(&runner, &job(), JobState::Done);
    let info = runner.info(&job()).unwrap();
    assert_eq!(info.state, JobState::Done);
}

#[test]
fn a_resized_job_replays_at_its_recorded_sizes() {
    let root = TestDir::new("resize-replay");
    let dir = running_record(root.path());

    // Three segments, each written at the width in force for it.
    let first = b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\r\n";
    let second = b"BBBBBBBBBBBBBBBBBBBB\r\n";
    let third = b"CCCCCCCCCCCCCCCCCCCCCCCCC\r\n";
    let at_second = first.len() as u64;
    let at_third = (first.len() + second.len()) as u64;
    let mut raw = Vec::new();
    raw.extend_from_slice(first);
    raw.extend_from_slice(second);
    raw.extend_from_slice(third);

    // What the live emulator showed: the same bytes with the sizes applied
    // where the record says.
    let expected = {
        let scratch = TestDir::new("resize-reference");
        let mut emulator = Emulator::create(scratch.path(), 6, 40).unwrap();
        emulator.process(first);
        emulator.set_size(6, 20);
        emulator.process(second);
        emulator.set_size(6, 10);
        emulator.process(third);
        emulator.screen_lines()
    };

    let mut record = JobMeta::load(&dir).unwrap();
    record.resizes = vec![
        Resize {
            at_byte: at_second,
            rows: 6,
            cols: 20,
        },
        Resize {
            at_byte: at_third,
            rows: 6,
            cols: 10,
        },
    ];
    record.save(&dir).unwrap();
    // A record that holds resizes is the newer layout.
    assert_eq!(
        JobMeta::load(&dir).unwrap().format_version,
        meta::FORMAT_VERSION
    );
    fs::write(dir.join(PTY_FILE), &raw).unwrap();

    // The command that is still running on the master we inherit writes
    // nothing new, so the rebuilt screen is the replayed one.
    let pair = portuale_agent::pty::open(6, 40).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_portuale-agent"));
    command
        .arg("job-exec")
        .arg(&dir)
        .arg("--")
        .arg("/bin/sh")
        .arg("-c")
        .arg("sleep 0.2; exit 0");
    let mut child = portuale_agent::pty::spawn_in_new_session(&mut command, &pair.slave).unwrap();
    drop(pair.slave);

    let runner = Runner::adopt(
        root.path(),
        env!("CARGO_BIN_EXE_portuale-agent"),
        portuale_agent::JobScope::None,
        vec![StoredJob {
            job: job(),
            master: pair.master,
        }],
    )
    .unwrap();
    wait_for_state(&runner, &job(), JobState::Done);

    assert_eq!(read_screen(&dir).unwrap(), expected);
    let info = runner.get(&job()).unwrap();
    assert_eq!((info.rows, info.cols), (6, 10), "{info:?}");
    child.wait().unwrap();
}
