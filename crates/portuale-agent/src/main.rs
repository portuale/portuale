//! Command-line entry point: the socket server, the hidden `job-exec` wrapper
//! and a one-job `run`.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use portuale_agent::allowlist_file;
use portuale_agent::auth::{AllowlistValidator, UnixPeerAuthorizer};
use portuale_agent::server::{Limits, listening_socket, serve};
use portuale_agent::tls::{self, serve_tls};
use portuale_agent::{JobScope, Retention, Runner, job_exec};
use portuale_agent_proto::{JobState, RunRequest};

const DEFAULT_JOBS_DIR: &str = "/var/lib/portuale-agent/jobs";

/// The number of finished jobs that are always kept.
const DEFAULT_KEEP_JOBS: usize = 200;

/// The age after which a finished job may be removed.
const DEFAULT_KEEP_DAYS: u64 = 30;

/// The group whose members may talk to the socket.
const DEFAULT_PEER_GROUP: &str = "ponte";

const USAGE: &str = "\
usage:
  portuale-agent [--jobs-dir PATH] [--job-scope none|systemd]
                 [--keep-jobs N] [--keep-days D]
                 [--socket PATH] [--peer-group NAME|GID]
                 [--tls-cert PATH] [--tls-key PATH] [--client-ca PATH]
                 [--allowlist PATH] [--allow-root-shell]
  portuale-agent [--jobs-dir PATH] [--job-scope none|systemd] run [--rows N] [--cols N] -- <command> [args...]
  portuale-agent job-exec <job-dir> -- <command> [args...]

With no subcommand the agent serves the Unix socket. Under systemd it takes
the listening socket from socket activation (`LISTEN_FDS`, fd 3); with
`--socket` it binds that path itself, for tests and hand runs.

--jobs-dir    the directory holding one subdirectory per job
              (default /var/lib/portuale-agent/jobs)
--job-scope   where a job runs: directly under the agent (`none`, the default)
              or in a transient systemd scope (`systemd`)
--keep-jobs   keep at least the newest N finished jobs (default 200)
--keep-days   remove a finished job more than D days after it ended
              (default 30); a running, queued or viewed job is never removed
--socket      bind this path instead of taking a socket from systemd
--peer-group  the effective group a non-root Unix peer must have (default
              ponte); root is admitted too, and a numeric value is used as a
              gid, which the tests do
--tls-cert    the server certificate for the TCP socket
--tls-key     the server private key for the TCP socket (root-owned, 0600)
--client-ca   the CA a TCP client certificate must chain to
--allowlist   narrow the built-in rules to this file (default
              /etc/portuale-agent/allowlist when it exists); the file can
              only remove a class or an option, never add one
--allow-root-shell
              admit one root shell job, exactly `<EPREFIX>/bin/bash -l`;
              off unless this flag is given, and never in the allowlist file
--rows        the job terminal's height (default 48)
--cols        the job terminal's width (default 160)

The three TLS flags are required only when socket activation passes a
descriptor named tcp; without one they are ignored. A tcp descriptor starts a
second, mutually authenticated TLS listener beside the Unix socket.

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

/// Everything the serve path needs, so `dispatch` and `serve_command` pass one
/// value instead of a long argument list.
struct ServeArgs {
    jobs_dir: PathBuf,
    scope: JobScope,
    keep_jobs: usize,
    keep_days: u64,
    socket: Option<PathBuf>,
    peer_group: String,
    tls_cert: Option<PathBuf>,
    tls_key: Option<PathBuf>,
    client_ca: Option<PathBuf>,
    allowlist: Option<PathBuf>,
    allow_root_shell: bool,
}

fn dispatch(mut args: Vec<String>) -> Result<ExitCode, String> {
    let mut serve_args = ServeArgs {
        jobs_dir: PathBuf::from(DEFAULT_JOBS_DIR),
        scope: JobScope::None,
        keep_jobs: DEFAULT_KEEP_JOBS,
        keep_days: DEFAULT_KEEP_DAYS,
        socket: None,
        peer_group: DEFAULT_PEER_GROUP.to_owned(),
        tls_cert: None,
        tls_key: None,
        client_ca: None,
        allowlist: None,
        allow_root_shell: false,
    };
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if argument == "run" {
            return run_command(
                serve_args.jobs_dir,
                serve_args.scope,
                args.split_off(index + 1),
            );
        }
        if argument == "job-exec" {
            return job_exec_command(args.split_off(index + 1));
        }
        if argument == "serve" {
            return serve_command(serve_args);
        }
        if argument == "--help" || argument == "-h" {
            println!("{USAGE}");
            return Ok(ExitCode::SUCCESS);
        }
        if let Some(value) = argument.strip_prefix("--jobs-dir=") {
            serve_args.jobs_dir = PathBuf::from(value);
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--job-scope=") {
            serve_args.scope = parse_scope(value)?;
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--keep-jobs=") {
            serve_args.keep_jobs = parse_count(value, "--keep-jobs")?;
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--keep-days=") {
            serve_args.keep_days = parse_days(value, "--keep-days")?;
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--socket=") {
            serve_args.socket = Some(PathBuf::from(value));
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--peer-group=") {
            serve_args.peer_group = value.to_owned();
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--tls-cert=") {
            serve_args.tls_cert = Some(PathBuf::from(value));
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--tls-key=") {
            serve_args.tls_key = Some(PathBuf::from(value));
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--client-ca=") {
            serve_args.client_ca = Some(PathBuf::from(value));
            index += 1;
            continue;
        }
        if let Some(value) = argument.strip_prefix("--allowlist=") {
            serve_args.allowlist = Some(PathBuf::from(value));
            index += 1;
            continue;
        }
        match argument.as_str() {
            "--jobs-dir" => {
                serve_args.jobs_dir = PathBuf::from(
                    args.get(index + 1)
                        .ok_or("--jobs-dir needs a path")?
                        .clone(),
                );
                index += 2;
            }
            "--job-scope" => {
                serve_args.scope =
                    parse_scope(args.get(index + 1).ok_or("--job-scope needs a value")?)?;
                index += 2;
            }
            "--keep-jobs" => {
                serve_args.keep_jobs = parse_count(
                    args.get(index + 1).ok_or("--keep-jobs needs a count")?,
                    "--keep-jobs",
                )?;
                index += 2;
            }
            "--keep-days" => {
                serve_args.keep_days = parse_days(
                    args.get(index + 1)
                        .ok_or("--keep-days needs a number of days")?,
                    "--keep-days",
                )?;
                index += 2;
            }
            "--socket" => {
                serve_args.socket = Some(PathBuf::from(
                    args.get(index + 1).ok_or("--socket needs a path")?.clone(),
                ));
                index += 2;
            }
            "--peer-group" => {
                serve_args.peer_group = args
                    .get(index + 1)
                    .ok_or("--peer-group needs a group name or gid")?
                    .clone();
                index += 2;
            }
            "--tls-cert" => {
                serve_args.tls_cert = Some(PathBuf::from(
                    args.get(index + 1)
                        .ok_or("--tls-cert needs a path")?
                        .clone(),
                ));
                index += 2;
            }
            "--tls-key" => {
                serve_args.tls_key = Some(PathBuf::from(
                    args.get(index + 1).ok_or("--tls-key needs a path")?.clone(),
                ));
                index += 2;
            }
            "--client-ca" => {
                serve_args.client_ca = Some(PathBuf::from(
                    args.get(index + 1)
                        .ok_or("--client-ca needs a path")?
                        .clone(),
                ));
                index += 2;
            }
            "--allowlist" => {
                serve_args.allowlist = Some(PathBuf::from(
                    args.get(index + 1)
                        .ok_or("--allowlist needs a path")?
                        .clone(),
                ));
                index += 2;
            }
            "--allow-root-shell" => {
                serve_args.allow_root_shell = true;
                index += 1;
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    serve_command(serve_args)
}

/// Read the `--job-scope` value.
fn parse_scope(value: &str) -> Result<JobScope, String> {
    match value {
        "none" => Ok(JobScope::None),
        "systemd" => Ok(JobScope::Systemd),
        other => Err(format!("--job-scope is none or systemd, not {other}")),
    }
}

/// Read a `--keep-jobs` value.
fn parse_count(value: &str, flag: &str) -> Result<usize, String> {
    value
        .parse()
        .map_err(|_| format!("{flag} needs a whole number, not {value}"))
}

/// Read a `--keep-days` value.
fn parse_days(value: &str, flag: &str) -> Result<u64, String> {
    value
        .parse()
        .map_err(|_| format!("{flag} needs a whole number of days, not {value}"))
}

/// Serve the Unix socket, and the TCP socket when systemd passed one, until
/// the process is stopped.
fn serve_command(args: ServeArgs) -> Result<ExitCode, String> {
    // Refuse a bad EPREFIX before taking or binding any socket.
    let validator = AllowlistValidator::from_env()?.with_root_shell(args.allow_root_shell);
    // Load the rules before taking a socket. A bad file refuses startup, with
    // its own owner and mode rule (a regular file, root-owned, not writable by
    // group or others).
    let rules = allowlist_file::load_for_startup(
        args.allowlist.as_deref(),
        Path::new(allowlist_file::DEFAULT_PATH),
        0,
    )?;
    let validator = Arc::new(validator.with_rules(rules));
    // Take the listening socket before the runner's worker thread starts:
    // socket activation strips its variables from the environment.
    let started = listening_socket(args.socket.as_deref()).map_err(|error| error.to_string())?;
    let tcp = started.tcp;
    // The key is root-owned on a real host; the unit tests pass their own uid
    // through `check_key_file` directly.
    let tls_config = tls::tcp_server_config(
        tcp.is_some(),
        args.tls_cert.as_deref(),
        args.tls_key.as_deref(),
        args.client_ca.as_deref(),
        0,
    )?;
    let runner = Arc::new(
        Runner::adopt_with_retention(
            args.jobs_dir,
            std::env::current_exe().map_err(|error| error.to_string())?,
            args.scope,
            started.stored,
            Some(Retention {
                keep_jobs: args.keep_jobs,
                keep_days: args.keep_days,
            }),
        )
        .map_err(|error| error.to_string())?,
    );
    if tcp.is_some() {
        tls::ensure_allowlist(validator.as_ref())?;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    if let (Some(tcp), Some(config)) = (tcp, tls_config) {
        let runner = Arc::clone(&runner);
        let validator = Arc::clone(&validator);
        runtime.spawn(async move {
            if let Err(error) = serve_tls(tcp, config, runner, validator, Limits::default()).await {
                eprintln!("portuale-agent: TCP listener stopped: {error}");
            }
        });
    }
    runtime
        .block_on(serve(
            started.listener,
            runner,
            Arc::new(UnixPeerAuthorizer::new(&args.peer_group)),
            validator,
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
