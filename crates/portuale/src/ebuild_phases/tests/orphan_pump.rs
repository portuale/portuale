//! A phase that leaves a background process holding its output pipe.
//!
//! Portage: `_emerge/AbstractEbuildProcess.py`, `_orphan_process_warn`.

use super::*;
use std::time::{Duration, Instant};

/// Runs `body` as phase `src_install` with the given log mode and a 1 s
/// post-exit wait; returns the exit code and how long the call took.
fn run(dir: &Path, body: &str, tee: bool, log: &Path) -> (i32, Duration) {
    let script = dir.join("phase.sh");
    std::fs::write(&script, body).unwrap();
    let started = Instant::now();
    let code = spawn_bash_script_with_timeout(
        SpawnBashScriptArgs {
            script: &script,
            argv_word: "src_install",
            vars: Vec::new(),
            iso: Isolation::default(),
            category: "test-cat",
            pf: "test-pf-1.0",
            log_file: if tee {
                PhaseLog::Tee(log)
            } else {
                PhaseLog::Capture(log)
            },
            context: "src_install",
            interactive: false,
            droppriv: None,
        },
        Duration::from_secs(1),
    )
    .unwrap();
    (code, started.elapsed())
}

/// A background `sleep 5` keeps the tee pipe open; the call must still
/// return in a bounded time with the phase's status and the warning in the log.
#[test]
fn a_background_process_holding_the_tee_pipe_is_warned_about() {
    let tmp = TempDir::new("orphan-pump-tee");
    let log = tmp.join("phase.log");
    let (code, took) = run(tmp.path(), "echo hello\nsleep 5 &\nexit 3\n", true, &log);
    assert_eq!(code, 3);
    assert!(took < Duration::from_secs(4), "waited {took:?}");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("hello"), "{text}");
    assert!(
        text.contains("The ebuild phase 'src_install' with pid")
            && text.contains("appears to have left an orphan process running in the background."),
        "{text}"
    );
}

/// The same for the gzip log pump of a captured phase.
#[test]
fn a_background_process_holding_the_gz_pipe_does_not_hang_the_phase() {
    let tmp = TempDir::new("orphan-pump-gz");
    let log = tmp.join("phase.log.gz");
    let (code, took) = run(tmp.path(), "echo hello\nsleep 5 &\n", false, &log);
    assert_eq!(code, 0);
    assert!(took < Duration::from_secs(4), "waited {took:?}");
}

/// A phase with output and no leftover process does not wait out the
/// timeout. It uses the gzip pump: a tee thread holds the process-wide
/// stdout lock, so it would queue behind the orphaned tee of the test above.
#[test]
fn a_phase_without_an_orphan_does_not_wait_for_the_timeout() {
    use std::io::Read as _;
    let tmp = TempDir::new("orphan-pump-none");
    let log = tmp.join("phase.log.gz");
    let (code, took) = run(tmp.path(), "echo hello\n", false, &log);
    assert_eq!(code, 0);
    assert!(took < Duration::from_millis(900), "waited {took:?}");
    let mut text = String::new();
    flate2::read::GzDecoder::new(std::fs::File::open(&log).unwrap())
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "hello\n");
}
