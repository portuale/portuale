//! Command-line entry point: the hidden `job-exec` wrapper and a one-job `run`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use portuale_agent::{JobScope, Runner, job_exec};
use portuale_agent_proto::{JobState, RunRequest};

const DEFAULT_JOBS_DIR: &str = "/var/lib/portuale-agent/jobs";

const USAGE: &str = "\
usage:
  portuale-agent [--jobs-dir PATH] [--job-scope none|systemd] run [--rows N] [--cols N] -- <command> [args...]
  portuale-agent job-exec <job-dir> -- <command> [args...]

--jobs-dir    the directory holding one subdirectory per job
              (default /var/lib/portuale-agent/jobs)
--job-scope   where the job runs: directly under the agent (`none`, the
              default) or in a transient systemd scope (`systemd`)
--rows        the job terminal's height (default 48)
--cols        the job terminal's width (default 160)

`job-exec` is the wrapper the runner starts for each job. It exists so the
job's exit status is recorded in the job directory, and is not meant to be run
by hand.";

fn main() -> ExitCode {
    match dispatch(std::env::args().skip(1).collect()) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("portuale-agent: {message} (try --help)");
            ExitCode::from(2)
        }
    }
}

fn dispatch(mut args: Vec<String>) -> Result<ExitCode, String> {
    let mut jobs_dir = PathBuf::from(DEFAULT_JOBS_DIR);
    let mut scope = JobScope::None;
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if argument == "run" {
            return run_command(jobs_dir, scope, args.split_off(index + 1));
        }
        if argument == "job-exec" {
            return job_exec_command(args.split_off(index + 1));
        }
        if argument == "--help" || argument == "-h" {
            println!("{USAGE}");
            return Ok(ExitCode::SUCCESS);
        }
        if let Some(value) = argument.strip_prefix("--jobs-dir=") {
            jobs_dir = PathBuf::from(value);
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--job-scope=") {
            scope = parse_scope(value)?;
            index += 1;
            continue;
        }
        match argument.as_str() {
            "--jobs-dir" => {
                jobs_dir = PathBuf::from(
                    args.get(index + 1)
                        .ok_or("--jobs-dir needs a path")?
                        .clone(),
                );
                index += 2;
            }
            "--job-scope" => {
                scope = parse_scope(args.get(index + 1).ok_or("--job-scope needs a value")?)?;
                index += 2;
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Err("no command".to_owned())
}

/// Read the `--job-scope` value.
fn parse_scope(value: &str) -> Result<JobScope, String> {
    match value {
        "none" => Ok(JobScope::None),
        "systemd" => Ok(JobScope::Systemd),
        other => Err(format!("--job-scope is none or systemd, not {other}")),
    }
}

/// Run one job to its end and print its final record as JSON.
fn run_command(
    jobs_dir: PathBuf,
    scope: JobScope,
    mut args: Vec<String>,
) -> Result<ExitCode, String> {
    let mut rows = 48u16;
    let mut cols = 160u16;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--" => {
                index += 1;
                break;
            }
            "--rows" => {
                rows = terminal_size(&args, index + 1)?;
                index += 2;
            }
            "--cols" => {
                cols = terminal_size(&args, index + 1)?;
                index += 2;
            }
            other => return Err(format!("unexpected argument {other}")),
        }
    }
    let argv = args.split_off(index);
    if argv.is_empty() {
        return Err("run needs a command after --".to_owned());
    }
    let request = RunRequest {
        argv,
        user_extra: None,
        cols,
        rows,
        env_allow: None,
    };
    let runner = Runner::new_with_scope(jobs_dir, scope).map_err(|error| error.to_string())?;
    let info = runner.submit(request).map_err(|error| error.to_string())?;
    println!("job {}", info.job);
    let info = runner.wait(&info.job).map_err(|error| error.to_string())?;
    println!(
        "{}",
        serde_json::to_string(&info).map_err(|error| error.to_string())?
    );
    Ok(if info.state == JobState::Done {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// The wrapper: run the command after `--` and record its status.
fn job_exec_command(mut args: Vec<String>) -> Result<ExitCode, String> {
    let dir = args
        .first()
        .cloned()
        .ok_or("job-exec needs a job directory")?;
    if args.get(1).map(String::as_str) != Some("--") {
        return Err("job-exec needs -- before the command".to_owned());
    }
    let argv = args.split_off(2);
    job_exec::execute(Path::new(&dir), &argv).map_err(|error| error.to_string())?;
    Ok(ExitCode::SUCCESS)
}

fn terminal_size(args: &[String], index: usize) -> Result<u16, String> {
    let text = args
        .get(index)
        .ok_or("a terminal size flag needs a number")?;
    text.parse()
        .map_err(|_| format!("{text} is not a terminal size"))
}
