//! Command-line entry point: the socket server, the hidden `job-exec` wrapper
//! and a one-job `run`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use portuale_agent::auth::{AllowlistValidator, UnixPeerAuthorizer};
use portuale_agent::server::{Limits, listening_socket, serve};
use portuale_agent::{JobScope, Runner, job_exec};
use portuale_agent_proto::{JobState, RunRequest};

const DEFAULT_JOBS_DIR: &str = "/var/lib/portuale-agent/jobs";

/// The group whose members may talk to the socket.
const DEFAULT_PEER_GROUP: &str = "ponte";

const USAGE: &str = "\
usage:
  portuale-agent [--jobs-dir PATH] [--job-scope none|systemd]
                 [--socket PATH] [--peer-group NAME|GID]
  portuale-agent [--jobs-dir PATH] [--job-scope none|systemd] run [--rows N] [--cols N] -- <command> [args...]
  portuale-agent job-exec <job-dir> -- <command> [args...]

With no subcommand the agent serves the Unix socket. Under systemd it takes
the listening socket from socket activation (`LISTEN_FDS`, fd 3); with
`--socket` it binds that path itself, for tests and hand runs.

--jobs-dir    the directory holding one subdirectory per job
              (default /var/lib/portuale-agent/jobs)
--job-scope   where a job runs: directly under the agent (`none`, the default)
              or in a transient systemd scope (`systemd`)
--socket      bind this path instead of taking a socket from systemd
--peer-group  the effective group a non-root Unix peer must have (default
              ponte); root is admitted too, and a numeric value is used as a
              gid, which the tests do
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
    let mut socket = None;
    let mut peer_group = DEFAULT_PEER_GROUP.to_owned();
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if argument == "run" {
            return run_command(jobs_dir, scope, args.split_off(index + 1));
        }
        if argument == "job-exec" {
            return job_exec_command(args.split_off(index + 1));
        }
        if argument == "serve" {
            return serve_command(jobs_dir, scope, socket, peer_group);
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
        if let Some(value) = argument.strip_prefix("--socket=") {
            socket = Some(PathBuf::from(value));
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--peer-group=") {
            peer_group = value.to_owned();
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
            "--socket" => {
                socket = Some(PathBuf::from(
                    args.get(index + 1).ok_or("--socket needs a path")?.clone(),
                ));
                index += 2;
            }
            "--peer-group" => {
                peer_group = args
                    .get(index + 1)
                    .ok_or("--peer-group needs a group name or gid")?
                    .clone();
                index += 2;
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    serve_command(jobs_dir, scope, socket, peer_group)
}

/// Read the `--job-scope` value.
fn parse_scope(value: &str) -> Result<JobScope, String> {
    match value {
        "none" => Ok(JobScope::None),
        "systemd" => Ok(JobScope::Systemd),
        other => Err(format!("--job-scope is none or systemd, not {other}")),
    }
}

/// Serve the Unix socket until the process is stopped.
fn serve_command(
    jobs_dir: PathBuf,
    scope: JobScope,
    socket: Option<PathBuf>,
    peer_group: String,
) -> Result<ExitCode, String> {
    // The listening socket comes first: socket activation strips its variables
    // from the environment, which is only safe before the runner starts its
    // worker thread.
    let started = listening_socket(socket.as_deref()).map_err(|error| error.to_string())?;
    let runner = Runner::adopt(
        jobs_dir,
        std::env::current_exe().map_err(|error| error.to_string())?,
        scope,
        started.stored,
    )
    .map_err(|error| error.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime
        .block_on(serve(
            started.listener,
            Arc::new(runner),
            Arc::new(UnixPeerAuthorizer::new(&peer_group)),
            Arc::new(AllowlistValidator::default()),
            Limits::default(),
        ))
        .map_err(|error| error.to_string())?;
    Ok(ExitCode::SUCCESS)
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
