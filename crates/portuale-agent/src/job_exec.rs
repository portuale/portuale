//! The wrapper process: it runs one command and records how it ended.

use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use crate::error::Result;
use crate::ids::now_ms;
use crate::meta::JobStatus;

/// Run `argv` in the foreground and write the outcome to `status.json` in the
/// job directory.
///
/// `argv` is executed directly, never through a shell. The command gets its own
/// process group, which becomes the terminal's foreground group, so an
/// interrupt typed into the PTY reaches the command and not this wrapper. The
/// wrapper ignores `SIGINT`, `SIGQUIT` and `SIGTTOU` while it waits, so it
/// survives to record the status even if it was the foreground group when the
/// interrupt arrived. A command that cannot be started is recorded as an error
/// in the status, so the caller can tell the two apart without looking at this
/// process's own exit status.
///
/// # Errors
///
/// Returns an error only when the status file cannot be written.
pub fn execute(dir: &Path, argv: &[String]) -> Result<JobStatus> {
    let status = match argv.split_first() {
        None => JobStatus {
            error: Some("the job has no command".to_owned()),
            ended_at_ms: now_ms(),
            ..JobStatus::default()
        },
        Some((program, arguments)) => {
            let terminal = std::io::stdin();
            let mut command = Command::new(program);
            command.args(arguments);
            // SAFETY: the closure runs in the forked child before `exec`, where
            // only async-signal-safe calls are allowed; it makes raw syscalls
            // and reads descriptors that are open in the parent.
            unsafe {
                command.pre_exec(move || {
                    rustix::process::setpgid(None, None).map_err(io::Error::from)?;
                    // The wrapper's ignored dispositions are inherited across
                    // `exec`; give the command the defaults a terminal user
                    // expects, or it could not trap or handle an interrupt.
                    // The agent sends one as soon as the command holds the
                    // terminal, so these come before the handover.
                    for signal in [libc::SIGINT, libc::SIGQUIT] {
                        libc::signal(signal, libc::SIG_DFL);
                    }
                    rustix::termios::tcsetpgrp(&terminal, rustix::process::getpid())
                        .map_err(io::Error::from)?;
                    // Only now: a background group needs it ignored to take
                    // the terminal.
                    libc::signal(libc::SIGTTOU, libc::SIG_DFL);
                    Ok(())
                });
            }
            ignore_terminal_signals();
            match command.status() {
                Ok(exit) => JobStatus {
                    exit: exit.code(),
                    signal: std::os::unix::process::ExitStatusExt::signal(&exit),
                    error: None,
                    ended_at_ms: now_ms(),
                },
                Err(error) => JobStatus {
                    error: Some(format!("failed to start {program}: {error}")),
                    ended_at_ms: now_ms(),
                    ..JobStatus::default()
                },
            }
        }
    };
    status.save(dir)?;
    Ok(status)
}

/// Keep the wrapper alive when an interrupt reaches its process group before
/// the command has taken the terminal over.
fn ignore_terminal_signals() {
    // SAFETY: setting an ignored disposition is async-signal-safe, and the
    // wrapper is single-threaded at this point.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGQUIT, libc::SIG_IGN);
        libc::signal(libc::SIGTTOU, libc::SIG_IGN);
    }
}
