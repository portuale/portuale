//! End-to-end tests of the job runner with a real PTY and real children.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use portage_util::TempDir as TestDir;
use portuale_agent::auth::{AllowlistValidator, Validator};
use portuale_agent::meta::{JobMeta, LINES_FILE, LINES_INDEX_FILE, PTY_FILE, STATUS_FILE};
use portuale_agent::{AttachEvent, Error, JobScope, Retention, Runner, StoredJob};
use portuale_agent_proto::{JobEvent, JobId, JobState, RunRequest};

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

/// A request with the given argument vector.
fn request(argv: &[&str]) -> RunRequest {
    RunRequest {
        argv: argv.iter().map(|token| (*token).to_owned()).collect(),
        user_extra: None,
        cols: 160,
        rows: 48,
        env_allow: None,
    }
}

/// An executable `/bin/sh` script named `name` in the test directory, so a job
/// can be given a program whose file name the agent recognises.
fn script(dir: &TestDir, name: &str) -> PathBuf {
    let path = dir.path().join(name);
    portage_util::write_exec(&path, b"#!/bin/sh\nexit 0\n");
    path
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
            "job {job} stayed {:?}, wanted {wanted:?}: {:?}",
            info.state,
            JobMeta::load(&runner.job_dir(job)).ok()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// Poll until `path` exists, so a child has reached a point in its script.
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

/// Poll until `pid` runs the program named `wanted`, so a shell that execs it
/// has been replaced by it.
fn wait_for_comm(pid: &str, wanted: &str) {
    let started = Instant::now();
    loop {
        let comm = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        if comm.trim() == wanted {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "pid {pid} never became {wanted}: {comm:?}"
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
    // A job that was never resized keeps the older layout.
    assert_eq!(meta.format_version, 1);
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
fn finished_jobs_are_pruned_after_a_run() {
    let dir = TestDir::new("pruned");
    let runner = Runner::adopt_with_retention(
        dir.path(),
        env!("CARGO_BIN_EXE_portuale-agent"),
        JobScope::None,
        Vec::new(),
        Some(Retention {
            keep_jobs: 1,
            keep_days: 0,
        }),
    )
    .unwrap();
    let mut jobs = Vec::new();
    for _ in 0..3 {
        let job = runner.submit(sh("true")).unwrap().job;
        runner.wait(&job).unwrap();
        jobs.push(job);
    }

    let mut left = fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    left.sort();
    assert_eq!(
        left,
        vec![jobs[2].to_string()],
        "kept jobs other than the newest"
    );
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

#[test]
fn cancel_types_one_interrupt_into_a_trapping_child() {
    let dir = TestDir::new("cancel-trap");
    let runner = start_runner(&dir);
    let interrupts = dir.path().join("interrupts");
    let ready = dir.path().join("ready");
    // The trap is installed before the ready file appears, so the test cannot
    // send the interrupt while the shell still has the default disposition.
    let script = format!(
        "trap 'echo INT >> \"{interrupts}\"; exit 130' INT\n\
         echo ready > \"{ready}\"\n\
         i=0\n\
         while [ $i -lt 1000 ]; do i=$((i+1)); sleep 0.01; done\n",
        interrupts = interrupts.display(),
        ready = ready.display()
    );
    let job = runner.submit(sh(&script)).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);
    wait_for_path(&ready);

    runner.cancel(&job.job).unwrap();

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Cancelled, "{info:?}");
    assert_eq!(info.exit, Some(130), "{info:?}");
    assert!(
        runner.job_dir(&job.job).join(STATUS_FILE).exists(),
        "the wrapper did not survive to write its status"
    );
    assert_eq!(
        fs::read_to_string(&interrupts).unwrap(),
        "INT\n",
        "the trap did not fire exactly once"
    );
    let meta = read_meta(&runner, &job.job);
    assert_eq!(
        meta.last_event.as_deref(),
        Some("cancelled (exit 130)"),
        "{meta:?}"
    );
    // The job is over, so it is no longer the one a cancel can reach.
    assert!(matches!(
        runner.cancel(&job.job).unwrap_err(),
        Error::JobNotRunning(_)
    ));
}

#[test]
fn cancel_leaves_a_child_that_ignores_interrupts_running() {
    let dir = TestDir::new("cancel-ignore");
    let runner = start_runner(&dir);
    let ready = dir.path().join("ready");
    // The loop is bounded so the test cannot hang waiting for the end.
    let script = format!(
        "trap '' INT\n\
         echo ready > \"{ready}\"\n\
         i=0\n\
         while [ $i -lt 100 ]; do i=$((i+1)); sleep 0.01; done\n\
         exit 0\n",
        ready = ready.display()
    );
    let job = runner.submit(sh(&script)).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);
    wait_for_path(&ready);

    runner.cancel(&job.job).unwrap();
    thread::sleep(Duration::from_millis(200));
    assert_eq!(
        runner.info(&job.job).unwrap().state,
        JobState::Running,
        "the interrupt ended a child that ignores it"
    );

    // The interrupt did not end it, so it is recorded by its own outcome; the
    // request is only mentioned in the last event.
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");
    assert_eq!(info.exit, Some(0), "{info:?}");
    let meta = read_meta(&runner, &job.job);
    assert_eq!(meta.signal, None, "{meta:?}");
    assert_eq!(
        meta.last_event.as_deref(),
        Some("exit 0 after a cancel request"),
        "{meta:?}"
    );
}

#[test]
fn cancel_records_a_child_killed_by_the_interrupt_as_cancelled() {
    let dir = TestDir::new("cancel-signal");
    let runner = start_runner(&dir);
    // No shell: the wrapper's direct child is the sleep, so the interrupt
    // kills the command itself and the wrapper records a signal, not an exit.
    let job = runner.submit(request(&["/bin/sleep", "30"])).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);
    // The wrapper gives the command the terminal in its `pre_exec`, a moment
    // after the running record is written.
    thread::sleep(Duration::from_millis(100));

    runner.cancel(&job.job).unwrap();

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Cancelled, "{info:?}");
    assert_eq!(info.exit, None, "{info:?}");
    let meta = read_meta(&runner, &job.job);
    assert_eq!(meta.signal, Some(2), "{meta:?}");
    assert_eq!(meta.last_event.as_deref(), Some("cancelled"), "{meta:?}");
}

#[test]
fn a_child_killed_by_sigint_without_a_cancel_request_is_failed() {
    let dir = TestDir::new("sigint-no-cancel");
    let runner = start_runner(&dir);
    let pid_file = dir.path().join("pid");
    let script = format!("echo $$ > \"{}\"; exec sleep 30", pid_file.display());
    let job = runner.submit(sh(&script)).unwrap();
    wait_for_path(&pid_file);
    let pid = fs::read_to_string(&pid_file).unwrap().trim().to_owned();
    // The shell execs the sleep at once; wait until the pid is the sleep, so
    // the signal cannot be translated by the shell into exit 130.
    wait_for_comm(&pid, "sleep");
    let killed = std::process::Command::new("/bin/kill")
        .args(["-INT", &pid])
        .status()
        .unwrap();
    assert!(killed.success(), "could not signal {pid}");

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Failed, "{info:?}");
    assert_eq!(info.exit, None, "{info:?}");
    let meta = read_meta(&runner, &job.job);
    assert_eq!(meta.signal, Some(2), "{meta:?}");
    assert!(
        meta.reason
            .unwrap_or_default()
            .contains("killed by signal 2"),
        "the reason does not name the signal"
    );
}

#[test]
fn cancel_refuses_unknown_and_idle_jobs() {
    let dir = TestDir::new("cancel-errors");
    let runner = start_runner(&dir);
    assert!(matches!(
        runner.cancel(&JobId::new("not-a-job")).unwrap_err(),
        Error::UnknownJob(_)
    ));
    let job = runner.submit(sh("true")).unwrap();
    runner.wait(&job.job).unwrap();
    assert!(matches!(
        runner.cancel(&job.job).unwrap_err(),
        Error::JobNotRunning(_)
    ));
}

#[test]
fn emerge_jobs_gain_ignore_default_opts_once() {
    let dir = TestDir::new("options");
    let runner = start_runner(&dir);
    let emerge = script(&dir, "emerge");
    let emerge = emerge.to_str().unwrap().to_owned();
    let portuale = script(&dir, "portuale");
    let portuale = portuale.to_str().unwrap().to_owned();
    let sestante = script(&dir, "sestante");
    let sestante = sestante.to_str().unwrap().to_owned();

    // `emerge …`: the option goes right after argv[0], and user_extra moves.
    let mut emerge_request = request(&[&emerge, "-p", "sys-apps/portage"]);
    emerge_request.user_extra = Some(vec![1, 2]);
    let job = runner.submit(emerge_request).unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");
    let meta = read_meta(&runner, &job.job);
    assert_eq!(
        meta.argv,
        [
            emerge.clone(),
            "--ignore-default-opts".to_owned(),
            "-p".to_owned(),
            "sys-apps/portage".to_owned()
        ]
    );
    assert_eq!(meta.added_options, ["--ignore-default-opts"]);
    assert_eq!(meta.user_extra, Some(vec![2, 3]));

    // `portuale emerge …`: after the applet token, which is argv[1].
    let job = runner
        .submit(request(&[&portuale, "emerge", "-a"]))
        .unwrap();
    assert_eq!(runner.wait(&job.job).unwrap().state, JobState::Done);
    let meta = read_meta(&runner, &job.job);
    assert_eq!(
        meta.argv,
        [
            portuale.clone(),
            "emerge".to_owned(),
            "--ignore-default-opts".to_owned(),
            "-a".to_owned()
        ]
    );
    assert_eq!(meta.added_options, ["--ignore-default-opts"]);

    // Another applet gets nothing.
    let job = runner.submit(request(&[&sestante, "list"])).unwrap();
    assert_eq!(runner.wait(&job.job).unwrap().state, JobState::Done);
    let meta = read_meta(&runner, &job.job);
    assert_eq!(meta.argv, [sestante.clone(), "list".to_owned()]);
    assert!(meta.added_options.is_empty());

    // A flag the client already passed is not duplicated.
    let job = runner
        .submit(request(&[&emerge, "--ignore-default-opts", "-p"]))
        .unwrap();
    assert_eq!(runner.wait(&job.job).unwrap().state, JobState::Done);
    let meta = read_meta(&runner, &job.job);
    assert_eq!(
        meta.argv
            .iter()
            .filter(|argument| argument.as_str() == "--ignore-default-opts")
            .count(),
        1
    );
    assert!(meta.added_options.is_empty());
}

#[test]
fn the_job_environment_is_the_agents_with_a_forced_term() {
    let dir = TestDir::new("environment");
    let runner = start_runner(&dir);
    let job = runner
        .submit(sh("printf 'TERM=%s\\nPATH=%s\\n' \"$TERM\" \"$PATH\""))
        .unwrap();
    assert_eq!(runner.wait(&job.job).unwrap().state, JobState::Done);
    let output = String::from_utf8(read_pty(&runner, &job.job)).unwrap();
    assert!(
        output.contains("TERM=xterm-256color\r\n"),
        "TERM was not forced: {output:?}"
    );
    let path = std::env::var("PATH").unwrap();
    assert!(
        output.contains(&format!("PATH={path}\r\n")),
        "the agent's PATH did not reach the job: {output:?}"
    );
}

#[test]
fn a_leaked_slave_does_not_block_the_output_pump() {
    let dir = TestDir::new("leaked-slave");
    let runner = start_runner(&dir);
    let started = Instant::now();
    // The shell exits at once, but the background sleep keeps the slave open.
    let job = runner.submit(sh("printf 'leaked\\n'; sleep 30 &")).unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "the pump waited for the leaked slave: {:?}",
        started.elapsed()
    );
    assert!(
        read_pty(&runner, &job.job).starts_with(b"leaked\r\n"),
        "the buffered output was lost"
    );
}

#[test]
fn kill_ends_a_job_that_ignores_sigint() {
    let dir = TestDir::new("kill-int");
    let runner = start_runner(&dir);
    let ready = dir.path().join("ready");
    // The shell's ignored `SIGINT` is inherited by the sleep it starts, so the
    // interrupt cannot end the job.
    let script = format!(
        "trap '' INT\necho ready > \"{}\"\nsleep 60\n",
        ready.display()
    );
    let job = runner.submit(sh(&script)).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);
    wait_for_path(&ready);

    runner.cancel(&job.job).unwrap();
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        runner.info(&job.job).unwrap().state,
        JobState::Running,
        "the interrupt ended a job that ignores it"
    );

    runner.kill(&job.job).unwrap();

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Cancelled, "{info:?}");
    assert_eq!(info.exit, None, "{info:?}");
    let meta = read_meta(&runner, &job.job);
    assert_eq!(meta.last_event.as_deref(), Some("killed"), "{meta:?}");
    assert_eq!(meta.signal, Some(libc::SIGKILL), "{meta:?}");

    // The queue moves on.
    let next = runner.submit(sh("echo next")).unwrap();
    assert_eq!(runner.wait(&next.job).unwrap().state, JobState::Done);
}

#[test]
fn kill_reaches_every_process_group_of_the_job() {
    let dir = TestDir::new("kill-groups");
    let runner = start_runner(&dir);
    let pid_file = dir.path().join("pid");
    // `set -m` puts the background sleep in its own process group, so reaching
    // only the shell's group would leave it running.
    let script = format!(
        "set -m\ntrap '' INT\nsleep 60 &\necho $! > \"{}\"\nwait\n",
        pid_file.display()
    );
    let job = runner.submit(sh(&script)).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);
    wait_for_path(&pid_file);
    let pid = fs::read_to_string(&pid_file).unwrap().trim().to_owned();

    runner.kill(&job.job).unwrap();

    let proc_dir = PathBuf::from(format!("/proc/{pid}"));
    let started = Instant::now();
    while proc_dir.exists() {
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the background process {pid} survived the kill"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Cancelled, "{info:?}");
}

#[test]
fn kill_after_exit_is_job_not_running() {
    let dir = TestDir::new("kill-errors");
    let runner = start_runner(&dir);
    let job = runner.submit(sh("true")).unwrap();
    runner.wait(&job.job).unwrap();
    assert!(matches!(
        runner.kill(&job.job).unwrap_err(),
        Error::JobNotRunning(_)
    ));
    assert!(matches!(
        runner.kill(&JobId::new("not-a-job")).unwrap_err(),
        Error::UnknownJob(_)
    ));
}

#[test]
fn kill_during_merge_is_refused() {
    let dir = TestDir::new("kill-in-merge");
    let runner = start_runner(&dir);
    let ready = dir.path().join("ready");
    let script = event_script(
        &[r#"{"ev":"merge_start","cpv":"dev-libs/fixture-1"}"#],
        &format!("echo ready > \"{}\"\nsleep 60\n", ready.display()),
    );
    let job = runner.submit(sh(&script)).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);
    wait_for_path(&ready);
    // The event reader parses the line on its own thread.
    thread::sleep(Duration::from_millis(200));

    let error = runner.kill(&job.job).unwrap_err();
    assert!(matches!(error, Error::KillRefusedInMerge), "{error:?}");
    thread::sleep(Duration::from_millis(500));
    assert_eq!(
        runner.info(&job.job).unwrap().state,
        JobState::Running,
        "the refusal still killed the job"
    );

    // Cancel stays the way to stop a job that is merging.
    runner.cancel(&job.job).unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Cancelled, "{info:?}");
}

#[test]
fn kill_between_merges_is_allowed() {
    let dir = TestDir::new("kill-between-merges");
    let runner = start_runner(&dir);
    let ready = dir.path().join("ready");
    let script = event_script(
        &[
            r#"{"ev":"merge_start","cpv":"dev-libs/fixture-1"}"#,
            r#"{"ev":"merge_done","cpv":"dev-libs/fixture-1"}"#,
            r#"{"ev":"pkg_done","cpv":"dev-libs/fixture-1","ok":true,"duration_ms":1}"#,
        ],
        &format!("echo ready > \"{}\"\nsleep 60\n", ready.display()),
    );
    let job = runner.submit(sh(&script)).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);
    wait_for_path(&ready);
    thread::sleep(Duration::from_millis(200));

    runner.kill(&job.job).unwrap();

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Cancelled, "{info:?}");
    assert_eq!(
        read_meta(&runner, &job.job).last_event.as_deref(),
        Some("killed")
    );
}

#[test]
fn kill_with_unknown_merge_state_follows_the_rule() {
    // An adopted job has no event pipe, so its merge state is unknown. A
    // program that can merge is refused; one that cannot is allowed past the
    // merge check and is killed through the re-resolved wrapper.
    let dir = TestDir::new("kill-unknown-merger");
    let portuale = sleeping_script(&dir, "portuale");
    let (job, stored, child) = adopted_running_job(
        &dir,
        &[
            portuale.to_str().unwrap(),
            "emerge",
            "-1",
            "dev-libs/fixture",
        ],
    );
    let runner = Runner::adopt(
        dir.path(),
        env!("CARGO_BIN_EXE_portuale-agent"),
        JobScope::None,
        vec![stored],
    )
    .unwrap();
    let _guard = ChildGuard(child);
    wait_reattached(&runner, &job);
    let error = runner.kill(&job).unwrap_err();
    assert!(matches!(error, Error::KillRefusedInMerge), "{error:?}");

    let dir = TestDir::new("kill-unknown-sleep");
    let (job, stored, child) = adopted_running_job(&dir, &["/bin/sleep", "60"]);
    let runner = Runner::adopt(
        dir.path(),
        env!("CARGO_BIN_EXE_portuale-agent"),
        JobScope::None,
        vec![stored],
    )
    .unwrap();
    let _guard = ChildGuard(child);
    wait_reattached(&runner, &job);
    runner.kill(&job).unwrap();
    let info = runner.wait(&job).unwrap();
    assert_eq!(info.state, JobState::Cancelled, "{info:?}");
}

#[test]
fn an_adopted_kill_refuses_a_foreign_pid() {
    let dir = TestDir::new("kill-foreign-pid");
    let (job, stored, child) = adopted_running_job(&dir, &["/bin/sleep", "60"]);
    // The record's wrapper pid now names a live process that is not the job's
    // wrapper, as after a pid recycle.
    let mut foreign = ChildGuard(Command::new("/bin/sleep").arg("60").spawn().unwrap());
    let job_dir = dir.path().join(job.as_str());
    let mut record = JobMeta::load(&job_dir).unwrap();
    record.wrapper_pid = Some(foreign.0.id());
    record.save(&job_dir).unwrap();
    let runner = Runner::adopt(
        dir.path(),
        env!("CARGO_BIN_EXE_portuale-agent"),
        JobScope::None,
        vec![stored],
    )
    .unwrap();
    let _guard = ChildGuard(child);
    wait_reattached(&runner, &job);
    let error = runner.kill(&job).unwrap_err();
    assert!(matches!(error, Error::JobNotRunning(_)), "{error:?}");
    assert!(
        foreign.0.try_wait().unwrap().is_none(),
        "the foreign process was killed"
    );
}

/// A shell script that reports `events` on the job's event pipe, then runs
/// `tail`.
fn event_script(events: &[&str], tail: &str) -> String {
    let mut script = String::from("eval \"exec 3>&$PORTUALE_EVENT_FD\"\n");
    for event in events {
        script.push_str(&format!("printf '%s\\n' '{event}' >&3\n"));
    }
    script.push_str(tail);
    script
}

/// An executable `/bin/sh` script named `name` that sleeps until it is killed.
fn sleeping_script(dir: &TestDir, name: &str) -> PathBuf {
    let path = dir.path().join(name);
    portage_util::write_exec(&path, b"#!/bin/sh\nsleep 60\n");
    path
}

/// A child process that is killed when the guard is dropped.
struct ChildGuard(std::process::Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A running job for the runner to adopt, on a fresh PTY: the record, the
/// wrapper running `argv`, and the terminal master the runner inherits.
fn adopted_running_job(dir: &TestDir, argv: &[&str]) -> (JobId, StoredJob, std::process::Child) {
    let job = JobId::new("1796350930472-3311241-000000");
    let job_dir = dir.path().join(job.as_str());
    fs::create_dir_all(&job_dir).unwrap();
    for file in [PTY_FILE, LINES_FILE, LINES_INDEX_FILE] {
        fs::write(job_dir.join(file), b"").unwrap();
    }
    let request = RunRequest {
        argv: argv.iter().map(|token| (*token).to_owned()).collect(),
        user_extra: None,
        cols: 40,
        rows: 6,
        env_allow: None,
    };
    let mut record = JobMeta::queued(job.clone(), request, Vec::new(), 1);
    record.state = JobState::Running;
    record.started_at_ms = Some(2);
    record.last_event = Some("running".to_owned());
    record.save(&job_dir).unwrap();

    let pair = portuale_agent::pty::open(6, 40).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_portuale-agent"));
    command.arg("job-exec").arg(&job_dir).arg("--").args(argv);
    let child = portuale_agent::pty::spawn_in_new_session(&mut command, &pair.slave).unwrap();
    drop(pair.slave);
    // The record the agent that started the job would have written.
    let mut record = JobMeta::load(&job_dir).unwrap();
    record.wrapper_pid = Some(child.id());
    record.save(&job_dir).unwrap();
    (
        job.clone(),
        StoredJob {
            job,
            master: pair.master,
        },
        child,
    )
}

/// Wait until the runner has reattached the adopted job as the running one.
fn wait_reattached(runner: &Runner, job: &JobId) {
    let started = Instant::now();
    loop {
        let info = runner.info(job).unwrap();
        if info.last_event.as_deref() == Some("reattached after an agent restart") {
            return;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "job {job} was never reattached: {info:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn total_lines_counts_frozen_and_screen_rows_while_output_arrives() {
    let dir = TestDir::new("total-lines");
    let runner = start_runner(&dir);
    let release = dir.path().join("release");
    // The first 60 lines exceed the 48-row screen, so some rows must freeze;
    // the job then waits, so the count can be read while it runs, and writes
    // 20 more after the release.
    let script = format!(
        "i=0\n\
         while [ $i -lt 60 ]; do i=$((i+1)); echo line $i; done\n\
         i=0\n\
         while [ $i -lt 500 ] && [ ! -e \"{release}\" ]; do i=$((i+1)); sleep 0.01; done\n\
         i=0\n\
         while [ $i -lt 20 ]; do i=$((i+1)); echo more $i; done\n",
        release = release.display()
    );
    let job = runner.submit(sh(&script)).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);

    let started = Instant::now();
    let first = loop {
        let lines = runner.info(&job.job).unwrap().total_lines;
        if lines >= 59 {
            break lines;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "total_lines stayed at {lines}"
        );
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(runner.info(&job.job).unwrap().state, JobState::Running);
    let frozen = runner.frozen_lines(&job.job).unwrap();
    assert!(frozen > 0, "60 rows in a 48-row screen froze nothing");
    let index = fs::metadata(runner.job_dir(&job.job).join(LINES_INDEX_FILE))
        .unwrap()
        .len();
    assert_eq!(frozen, index / 8, "the live count disagrees with lines.idx");

    fs::write(&release, b"").unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");
    assert!(
        info.total_lines > first,
        "total_lines did not grow: {first} then {}",
        info.total_lines
    );
    assert!(
        info.total_lines >= 79,
        "{} lines for 80 written",
        info.total_lines
    );
}

#[test]
fn write_input_reaches_a_prompting_job() {
    let dir = TestDir::new("input-prompt");
    let runner = start_runner(&dir);
    let job = runner.submit(sh("read -r x; echo got:$x")).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);

    runner.write_input(&job.job, b"yes\n").unwrap();

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");
    let raw = String::from_utf8(read_pty(&runner, &job.job)).unwrap();
    assert!(raw.contains("got:yes"), "{raw:?}");
}

#[test]
fn input_ctrl_c_is_just_bytes() {
    let dir = TestDir::new("input-ctrl-c");
    let runner = start_runner(&dir);
    let job = runner.submit(sh("sleep 60")).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);
    // The wrapper hands the terminal over just after the record says running.
    thread::sleep(Duration::from_millis(100));

    // The agent writes the bytes; the line discipline, not the agent, turns
    // this one into `SIGINT`.
    runner.write_input(&job.job, b"\x03").unwrap();

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Failed, "{info:?}");
    let meta = read_meta(&runner, &job.job);
    assert!(
        !meta.last_event.as_deref().unwrap_or("").contains("cancel"),
        "the agent treated ^C as a cancel request: {meta:?}"
    );
}

#[test]
fn events_follow_a_job_through_its_states() {
    let dir = TestDir::new("events-states");
    let runner = start_runner(&dir);
    let mut events = runner.subscribe(None);
    let job = runner.submit(sh("true")).unwrap();

    let mut states = Vec::new();
    for _ in 0..3 {
        match events.blocking_recv() {
            Some(JobEvent::State {
                job: reported,
                state,
            }) => {
                assert_eq!(reported, job.job);
                states.push(state);
            }
            other => panic!("expected a state event, got {other:?}"),
        }
    }
    assert_eq!(
        states,
        [JobState::Queued, JobState::Running, JobState::Done],
        "the states arrived out of order"
    );
}

#[test]
fn subscriber_sees_the_jobs_event_lines() {
    let dir = TestDir::new("events-raw");
    let runner = start_runner(&dir);
    let mut events = runner.subscribe(None);
    let lines = [
        r#"{"ev":"phase","cpv":"a/b-1","phase":"compile"}"#,
        r#"{"ev":"elog","cpv":"a/b-1","level":"log","msg":"hi"}"#,
    ];
    let job = runner.submit(sh(&event_script(&lines, "true"))).unwrap();

    let mut raw = Vec::new();
    let mut done = false;
    while raw.len() < lines.len() || !done {
        match events.blocking_recv() {
            Some(JobEvent::Raw {
                job: reported,
                line,
            }) => {
                assert_eq!(reported, job.job);
                raw.push(line);
            }
            Some(JobEvent::State { state, .. }) => done |= state == JobState::Done,
            other => panic!("unexpected {other:?}"),
        }
    }
    assert_eq!(raw, lines, "the lines arrived changed or out of order");
}

/// Run `script` and return the event lines a subscriber got before `Done`.
fn lines_before_done(dir: &TestDir, script: &str) -> Vec<String> {
    let runner = start_runner(dir);
    let mut events = runner.subscribe(None);
    runner.submit(sh(script)).unwrap();
    let mut lines = Vec::new();
    loop {
        match events.blocking_recv() {
            Some(JobEvent::Raw { line, .. }) => lines.push(line),
            Some(JobEvent::State {
                state: JobState::Done,
                ..
            }) => return lines,
            Some(JobEvent::State { .. }) => {}
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn done_comes_after_the_last_event_line() {
    let dir = TestDir::new("events-before-done");
    // A process the job leaves behind writes after the wrapper has exited and
    // then closes the pipe. The hangup at that exit must not stop it.
    let script = event_script(
        &[],
        "trap '' HUP\n(sleep 0.3; printf '%s\\n' '{\"ev\":\"late\"}' >&3) &\n",
    );
    assert_eq!(lines_before_done(&dir, &script), [r#"{"ev":"late"}"#]);
}

#[test]
fn a_held_open_event_pipe_does_not_hold_back_done() {
    let dir = TestDir::new("events-held-open");
    let script = event_script(&[r#"{"ev":"phase"}"#], "trap '' HUP\nsleep 30 &\n");
    let started = Instant::now();
    assert_eq!(lines_before_done(&dir, &script), [r#"{"ev":"phase"}"#]);
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "Done waited for the held-open pipe: {:?}",
        started.elapsed()
    );
}

#[test]
fn a_raw_flood_cuts_a_slow_subscriber() {
    let dir = TestDir::new("events-raw-flood");
    let runner = start_runner(&dir);
    // Never read: 100 event lines overflow the 64-slot queue.
    let mut events = runner.subscribe(None);
    let flood: Vec<String> = (0..100)
        .map(|n| format!(r#"{{"ev":"phase","n":{n}}}"#))
        .collect();
    let refs: Vec<&str> = flood.iter().map(String::as_str).collect();
    let job = runner.submit(sh(&event_script(&refs, "true"))).unwrap();
    // Every line has been offered by the time the job is finished.
    runner.wait(&job.job).unwrap();
    while let Some(event) = events.blocking_recv() {
        if event == JobEvent::Lagged {
            return;
        }
    }
    panic!("the subscription was never cut");
}

#[test]
fn slow_subscriber_is_cut_not_buffered() {
    let dir = TestDir::new("events-lagged");
    let runner = start_runner(&dir);
    // This subscription is never read: its queue fills at 64 and the publisher
    // cuts it off rather than buffering without bound.
    let mut events = runner.subscribe(None);
    for _ in 0..70 {
        let job = runner.submit(sh("true")).unwrap();
        let started = Instant::now();
        runner.get(&job.job).unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "an unread subscription delayed get by {:?}",
            started.elapsed()
        );
    }

    for index in 0..64 {
        assert!(
            matches!(events.blocking_recv(), Some(JobEvent::State { .. })),
            "event {index} was not buffered"
        );
    }
    assert_eq!(events.blocking_recv(), Some(JobEvent::Lagged));
    assert_eq!(events.blocking_recv(), None, "the stream did not end");
}

#[test]
fn slow_attacher_is_dropped_not_buffered() {
    let dir = TestDir::new("attach-slow");
    let runner = start_runner(&dir);
    // One tiny write per read, so the attachment sees more than the 256 chunks
    // its queue holds: 600 chunks over about three seconds.
    let job = runner
        .submit(sh("i=0\n\
             while [ $i -lt 600 ]; do printf x; sleep 0.005; i=$((i+1)); done\n"))
        .unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);
    // The attachment is never read: its queue overflows, and the job must not
    // wait for it.
    let mut attachment = runner.attach(&job.job).unwrap();
    assert!(attachment.is_attached());

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");

    let mut chunks = 0;
    loop {
        match attachment.blocking_recv() {
            Some(AttachEvent::Data(_)) => chunks += 1,
            Some(AttachEvent::Dropped) => break,
            Some(AttachEvent::End(state)) => {
                panic!("the stream ended at {state:?} after {chunks} chunks")
            }
            None => panic!("the stream ended after {chunks} chunks without reporting a drop"),
        }
    }
    assert!(chunks > 0, "no output reached the attachment");
    assert!(chunks <= 256, "the queue buffered {chunks} chunks");
    assert_eq!(read_meta(&runner, &job.job).state, JobState::Done);
}

#[test]
fn attach_after_exit_ends_at_once() {
    let dir = TestDir::new("attach-exited");
    let runner = start_runner(&dir);
    let job = runner.submit(sh("printf 'bye\\n'")).unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");

    let mut attachment = runner.attach(&job.job).unwrap();
    assert!(!attachment.is_attached());
    assert_eq!(
        attachment.blocking_recv(),
        Some(AttachEvent::End(JobState::Done))
    );
    assert_eq!(attachment.blocking_recv(), None);
}

/// The agent runs a validated `portuale mrg` local-transport job to exit 0.
///
/// Portage has no remote mode; the oracle is `docs/portuale-agent-network.md`
/// and the `mrg.rs` OPTIONS table.
#[test]
fn mrg_local_transport_job_runs_to_exit_zero() {
    let dir = TestDir::new("mrg-local");
    let runner = start_runner(&dir);
    // The release `portuale` binary beside the agent binary cargo built.
    let release = PathBuf::from(env!("CARGO_BIN_EXE_portuale-agent"))
        .parent()
        .expect("the agent binary has a directory")
        .to_path_buf();
    let portuale = release.join("portuale");
    assert!(
        portuale.is_file(),
        "run `cargo build --release` first: {} is missing",
        portuale.display()
    );
    // A client tree mirroring the local-transport end-to-end setup: a client
    // root, a workdir, a `--remote-portuale-dir` bin dir and a `server:`
    // config with a test repository.
    let root = dir.path().join("root");
    let work = dir.path().join("work");
    let bindir = dir.path().join("bin");
    let clientetc = dir.path().join("clientetc");
    let repo = dir.path().join("repo");
    fs::create_dir_all(root.join("var/db/pkg")).unwrap();
    fs::create_dir_all(&work).unwrap();
    fs::create_dir_all(&bindir).unwrap();
    fs::create_dir_all(clientetc.join("etc/portage/repos.conf")).unwrap();
    fs::create_dir_all(&repo).unwrap();
    fs::write(
        clientetc.join("etc/portage/repos.conf/testrepo.conf"),
        format!(
            "[DEFAULT]\nmain-repo = testrepo\n\n[testrepo]\nlocation = {}\n",
            repo.display()
        ),
    )
    .unwrap();
    fs::write(
        clientetc.join("etc/portage/make.conf"),
        "FEATURES=\"sandbox\"\n",
    )
    .unwrap();
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let binpkg = fixtures.join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2");
    assert!(
        binpkg.is_file(),
        "fixture binpkg missing: {}",
        binpkg.display()
    );
    // A trusted `portuale` program word that sets the run's environment and
    // then execs the built binary, so the job stays hermetic.
    let agentbin = dir.path().join("agentbin");
    fs::create_dir_all(&agentbin).unwrap();
    let wrapper = agentbin.join("portuale");
    portage_util::write_exec(
        &wrapper,
        format!(
            "#!/bin/sh\nexport PORTAGE_CONFIGROOT=\"{}\"\nexport ROOT=\"{}\"\nexport DISTDIR=\"{}\"\nexport PORTAGE_TMPDIR=\"{}\"\nexport FEATURES=\"sandbox\"\nexec \"{}\" \"$@\"\n",
            clientetc.display(),
            root.display(),
            fixtures.join("distfiles").display(),
            dir.path().join("pt").display(),
            portuale.display(),
        ),
    );
    let request = RunRequest {
        argv: [
            wrapper.to_str().unwrap().to_owned(),
            "mrg".to_owned(),
            "--getbinpkgonly".to_owned(),
            "--remote-hostname".to_owned(),
            "localtest".to_owned(),
            "--remote-transport".to_owned(),
            "local".to_owned(),
            "--remote-root".to_owned(),
            root.to_str().unwrap().to_owned(),
            "--remote-workdir".to_owned(),
            work.to_str().unwrap().to_owned(),
            "--remote-etc-portage".to_owned(),
            format!("server:{}", clientetc.display()),
            "--remote-portuale-dir".to_owned(),
            bindir.to_str().unwrap().to_owned(),
            "--remote-portuale-binary".to_owned(),
            portuale.to_str().unwrap().to_owned(),
            "--remote-binpkg".to_owned(),
            binpkg.to_str().unwrap().to_owned(),
        ]
        .to_vec(),
        user_extra: None,
        cols: 160,
        rows: 48,
        env_allow: None,
    };
    AllowlistValidator::with_bin_dir(agentbin)
        .validate(&request)
        .expect("the mrg local-transport argv is allowlisted");
    let job = runner.submit(request).unwrap();
    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Done, "{info:?}");
    assert_eq!(info.exit, Some(0), "{info:?}");
}

/// A runner whose wrapper is slow to put the command in the foreground, as a
/// loaded host can be. Until then an interrupt reaches the wrapper only.
fn start_slow_runner(dir: &TestDir) -> Runner {
    let wrapper = dir.path().join("slow-wrapper");
    portage_util::write_exec(
        &wrapper,
        format!(
            "#!/bin/sh\ntrap '' INT\nsleep 0.5\nexec '{}' \"$@\"\n",
            env!("CARGO_BIN_EXE_portuale-agent")
        ),
    );
    Runner::with_executable(dir.path().join("jobs"), wrapper).unwrap()
}

#[test]
fn cancel_sent_before_the_command_has_the_terminal_is_not_lost() {
    let dir = TestDir::new("cancel-early");
    let runner = start_slow_runner(&dir);
    let job = runner.submit(sh("sleep 3")).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);

    runner.cancel(&job.job).unwrap();

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Cancelled, "{info:?}");
}

#[test]
fn kill_sent_before_the_command_has_the_terminal_is_not_lost() {
    let dir = TestDir::new("kill-early");
    let runner = start_slow_runner(&dir);
    let job = runner.submit(sh("sleep 3")).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);

    runner.kill(&job.job).unwrap();

    runner.wait(&job.job).unwrap();
    let meta = read_meta(&runner, &job.job);
    assert_eq!(meta.signal, Some(libc::SIGKILL), "{meta:?}");
}

#[test]
fn a_typed_ctrl_c_before_the_command_has_the_terminal_is_not_lost() {
    let dir = TestDir::new("input-early");
    let runner = start_slow_runner(&dir);
    let job = runner.submit(sh("sleep 3")).unwrap();
    wait_for_state(&runner, &job.job, JobState::Running);

    runner.write_input(&job.job, b"\x03").unwrap();

    let info = runner.wait(&job.job).unwrap();
    assert_eq!(info.state, JobState::Failed, "{info:?}");
}

/// A job's files hold its command line and everything it printed, so only the
/// agent's user may read them, whatever its umask.
#[test]
fn job_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TestDir::new("agent-private-jobs");
    let jobs = dir.path().join("jobs");
    let runner = Runner::with_executable(&jobs, env!("CARGO_BIN_EXE_portuale-agent")).unwrap();
    let job = runner.submit(sh("exit 0")).unwrap().job;
    wait_for_state(&runner, &job, JobState::Done);
    for path in [jobs.clone(), runner.job_dir(&job)] {
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "{}", path.display());
    }
}
