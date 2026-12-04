//! The wrapper process: it runs one command and records how it ended.

use std::path::Path;
use std::process::Command;

use crate::error::Result;
use crate::ids::now_ms;
use crate::meta::JobStatus;

/// Run `argv` in the current session and write the outcome to `status.json`
/// in the job directory.
///
/// `argv` is executed directly, never through a shell. A command that cannot
/// be started is recorded as an error in the status, so the caller can tell the
/// two apart without looking at this process's own exit status.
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
        Some((program, arguments)) => match Command::new(program).args(arguments).status() {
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
        },
    };
    status.save(dir)?;
    Ok(status)
}
