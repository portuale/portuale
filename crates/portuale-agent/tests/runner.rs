//! End-to-end tests of the job runner with a real PTY and real children.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use portuale_agent::meta::{FORMAT_VERSION, JobMeta, PTY_FILE};
use portuale_agent::{Error, Runner};
use portuale_agent_proto::{JobId, JobState, RunRequest};

/// A scratch directory removed when the test ends.
struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "portuale-agent-{}-{name}-{}",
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

/// A runner whose wrapper is the binary this test package built.
fn start_runner(dir: &TestDir) -> Runner {
    Runner::with_executable(dir.path(), env!("CARGO_BIN_EXE_portuale-agent")).unwrap()
}

/// A request that runs `script` under `/bin/sh -c`.
fn sh(script: &str) -> RunRequest {
    RunRequest {
        argv: vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()],
        user_extra: None,
        cols: 160,
        rows: 48,
        env_allow: None,
    }
}

fn read_meta(runner: &Runner, job: &JobId) -> JobMeta {
    JobMeta::load(&runner.job_dir(job)).unwrap()
}

fn read_pty(runner: &Runner, job: &JobId) -> Vec<u8> {
    fs::read(runner.job_dir(job).join(PTY_FILE)).unwrap()
}

/// Poll the on-disk record until the job reaches `wanted`.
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

/// The fields of `/proc/<pid>/stat` after the parenthesised command name, so
/// index 3 is the session id and index 4 the controlling terminal.
fn stat_fields(stat: &str) -> Vec<&str> {
    let (_, after_name) = stat.rsplit_once(')').expect("a /proc stat line");
    after_name.split_whitespace().collect()
}

fn session_of_pid(pid: u32) -> i64 {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    stat_fields(&stat)[3].parse().unwrap()
}

#[test]
fn the_exit_code_is_read_from_the_wrapper_file() {
    // The wrapper always exits 0, so an agent that reaped it instead of
    // reading status.json would record 0 here rather than 3.
    let dir = TestDir::new("exit-code");
    let runner = start_runner(&dir);
    let job = runner.submit(sh("exit 3")).unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Failed, "{info:?}");
    assert_eq!(info.exit, Some(3));
    let meta = read_meta(&runner, &job.job);
    assert_eq!(meta.exit, Some(3));
    assert!(meta.ended_at_ms.is_some());
}

#[test]
fn a_second_job_waits_for_the_first() {
    let dir = TestDir::new("fifo");
    let runner = start_runner(&dir);
    // Each job runs until its own flag file appears, so the test cannot race a
    // short sleep on a loaded machine; the loop is bounded so a failed
    // assertion cannot hang the runner's shutdown.
    let release = |name: &str| {
        let flag = dir.path().join(name);
        let script = format!(
            "i=0; while [ $i -lt 500 ] && [ ! -e \"{flag}\" ]; do i=$((i+1)); sleep 0.01; done",
            flag = flag.display()
        );
        (flag, sh(&script))
    };
    let (release_first, first_request) = release("release-first");
    let (release_second, second_request) = release("release-second");

    let first = runner.submit(first_request).unwrap();
    wait_for_state(&runner, &first.job, JobState::Running);

    let second = runner.submit(second_request).unwrap();
    assert_eq!(runner.info(&second.job).unwrap().state, JobState::Queued);
    thread::sleep(Duration::from_millis(100));
    assert_eq!(
        runner.info(&second.job).unwrap().state,
        JobState::Queued,
        "the second job started while the first was still running"
    );

    fs::write(&release_first, b"").unwrap();
    let first = runner.wait(&first.job).unwrap();
    assert_eq!(first.state, JobState::Done, "{first:?}");

    wait_for_state(&runner, &second.job, JobState::Running);
    assert!(
        runner.info(&second.job).unwrap().started_at_ms.unwrap() >= first.ended_at_ms.unwrap(),
        "the second job started before the first ended"
    );

    fs::write(&release_second, b"").unwrap();
    let second = runner.wait(&second.job).unwrap();
    assert_eq!(second.state, JobState::Done, "{second:?}");
}

#[test]
fn pty_raw_holds_the_output_after_the_line_translation() {
    // The runner leaves the PTY's default settings in place; ONLCR is on, so
    // the child's `\n` reaches the master as `\r\n`.
    let dir = TestDir::new("translation");
    let runner = start_runner(&dir);
    let job = runner.submit(sh("printf 'one\\ntwo\\n'")).unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");
    assert_eq!(read_pty(&runner, &job.job), b"one\r\ntwo\r\n");
}

#[test]
fn the_child_has_the_pty_as_its_controlling_terminal() {
    let dir = TestDir::new("session");
    let runner = start_runner(&dir);
    let probe = dir.path().join("probe");
    fs::create_dir_all(&probe).unwrap();
    // `$$` is the shell itself, so the record shows the process the wrapper
    // started rather than a tool it forked.
    let script = format!(
        "if exec 3</dev/tty; then echo opened > \"{dir}/tty\"; fi\ncat /proc/$$/stat > \"{dir}/stat\"\n",
        dir = probe.display()
    );
    let job = runner.submit(sh(&script)).unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");
    assert_eq!(
        fs::read_to_string(probe.join("tty")).unwrap(),
        "opened\n",
        "/dev/tty could not be opened"
    );
    let stat = fs::read_to_string(probe.join("stat")).unwrap();
    let fields = stat_fields(&stat);
    let parent: i64 = fields[1].parse().unwrap();
    let session: i64 = fields[3].parse().unwrap();
    let terminal: i64 = fields[4].parse().unwrap();
    let wrapper = i64::from(read_meta(&runner, &job.job).wrapper_pid.unwrap());
    assert_eq!(parent, wrapper, "the command did not run under the wrapper");
    assert_eq!(
        session, wrapper,
        "the wrapper is not the job's session leader"
    );
    assert_ne!(
        session,
        session_of_pid(std::process::id()),
        "the job shares the agent's session"
    );
    assert_ne!(terminal, 0, "the job has no controlling terminal");
}

#[test]
fn meta_records_argv_user_extra_state_times_and_size() {
    let dir = TestDir::new("meta");
    let runner = start_runner(&dir);
    let mut request = sh("stty size; sleep 0.05");
    request.rows = 37;
    request.cols = 91;
    request.user_extra = Some(vec![2]);
    let job = runner.submit(request).unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");

    let meta = read_meta(&runner, &job.job);
    assert_eq!(meta.format_version, FORMAT_VERSION);
    assert_eq!(
        meta.argv.iter().map(String::as_str).collect::<Vec<_>>(),
        ["/bin/sh", "-c", "stty size; sleep 0.05"]
    );
    assert_eq!(meta.user_extra, Some(vec![2]));
    assert!(meta.added_options.is_empty());
    assert_eq!((meta.cols, meta.rows), (91, 37));
    assert_eq!(meta.state, JobState::Done);
    assert_eq!(meta.exit, Some(0));
    let started = meta.started_at_ms.unwrap();
    let ended = meta.ended_at_ms.unwrap();
    assert!(meta.created_at_ms <= started && started <= ended);
    assert!(read_pty(&runner, &job.job).starts_with(b"37 91\r\n"));
}

#[test]
fn a_missing_command_fails_and_the_queue_moves_on() {
    let dir = TestDir::new("missing");
    let runner = start_runner(&dir);
    let mut request = sh("true");
    request.argv = vec!["/nonexistent/portuale-agent-test".to_owned()];
    let missing = runner.submit(request).unwrap();
    let next = runner.submit(sh("echo next")).unwrap();

    let missing = runner.wait(&missing.job).unwrap();
    assert_eq!(missing.state, JobState::Failed, "{missing:?}");
    assert_eq!(missing.exit, None);
    let reason = read_meta(&runner, &missing.job).reason.unwrap_or_default();
    assert!(reason.contains("failed to start"), "reason: {reason}");

    let next = runner.wait(&next.job).unwrap();
    assert_eq!(next.state, JobState::Done, "{next:?}");
    assert!(next.started_at_ms.unwrap() >= missing.ended_at_ms.unwrap());
}

#[test]
fn job_ids_sort_by_age() {
    let dir = TestDir::new("ids");
    let runner = start_runner(&dir);
    let mut jobs = Vec::new();
    for _ in 0..3 {
        jobs.push(runner.submit(sh("true")).unwrap().job);
    }
    let mut sorted = jobs.clone();
    sorted.sort();
    assert_eq!(jobs, sorted, "the identifiers do not sort by age");
    assert_eq!(jobs.iter().collect::<HashSet<_>>().len(), jobs.len());
    for job in &jobs {
        runner.wait(job).unwrap();
    }
}

#[test]
fn an_empty_argv_is_refused() {
    let dir = TestDir::new("empty");
    let runner = start_runner(&dir);
    let error = runner
        .submit(RunRequest {
            argv: Vec::new(),
            user_extra: None,
            cols: 80,
            rows: 24,
            env_allow: None,
        })
        .unwrap_err();
    assert!(matches!(error, Error::EmptyArgv), "{error:?}");
    let error = runner.wait(&JobId::new("not-a-job")).unwrap_err();
    assert!(matches!(error, Error::UnknownJob(_)), "{error:?}");
}
