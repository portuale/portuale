//! A terminal client for `portuale-agent`: submit a job, or attach to one and
//! type into its PTY.
//!
//! ```text
//! attach_client --socket PATH --run PROGRAM [ARG...]
//! attach_client --socket PATH --job ID [--linger-ms MS]
//! attach_client --server HOST:PORT --ca ca.crt [--cert client.crt --key client.key] --job ID
//! attach_client --socket PATH --events
//! ```
//!
//! `--run` prints `job=<id>` and exits; `--attach` streams the job's output to
//! stdout and sends stdin to the PTY as `AttachInput`. On a terminal stdin is
//! put in raw mode, so `^C` reaches the job instead of the client. When stdin
//! ends (a pipe, or `^D` on a soft-terminal) the client keeps reading for
//! `--linger-ms` so the last output is not lost, then detaches; the job keeps
//! running.
//!
//! `--events` subscribes to every job's events and prints each one as a JSON
//! line until the connection ends or the process is stopped.
//!
//! The framing and the messages come from `portuale-agent-proto`, so this
//! example exercises the same wire format as ponte.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use portuale_agent_proto::{
    JobId, JobState, Request, Response, RunRequest, base64, decode_json, encode_json, read_frame,
    write_frame,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpStream, UnixStream};
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;

/// The application protocol the agent advertises.
const ALPN: &[u8] = b"portuale-agent/0";

/// The rows and columns a `--run` job gets.
const RUN_ROWS: u16 = 48;
const RUN_COLS: u16 = 160;

/// How long to keep reading after stdin ends before detaching.
const DEFAULT_LINGER_MS: u64 = 1500;

const USAGE: &str = "\
usage: attach_client TRANSPORT ACTION

TRANSPORT is one of
  --socket PATH                  the agent's Unix socket
  --server HOST:PORT --ca PEM    the agent's TLS listener; --cert and --key
                                 add a client certificate

ACTION is one of
  --run PROGRAM [ARG...]         submit one job and print `job=<id>`
  --job ID                       attach to a job: stdout is its terminal,
                                 stdin is typed into it
  --events                       print every job's events as JSON lines

options:
  --linger-ms MS                 after stdin ends, keep reading this long
                                 before detaching (default 1500)";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("attach_client: {message}");
            ExitCode::FAILURE
        }
    }
}

struct Options {
    socket: Option<PathBuf>,
    server: Option<String>,
    ca: Option<PathBuf>,
    cert: Option<PathBuf>,
    key: Option<PathBuf>,
    action: Action,
    linger: Duration,
}

enum Action {
    Run(Vec<String>),
    Attach(JobId),
    Events,
}

async fn run() -> Result<(), String> {
    let options = parse_args(std::env::args().skip(1).collect())?;
    match (&options.socket, &options.server) {
        (Some(path), None) => {
            let stream = UnixStream::connect(path)
                .await
                .map_err(|error| format!("connect {}: {error}", path.display()))?;
            serve(stream, &options).await
        }
        (None, Some(server)) => {
            let ca = options
                .ca
                .as_deref()
                .ok_or_else(|| "--server needs --ca".to_owned())?;
            let config = client_config(ca, options.cert.as_deref(), options.key.as_deref())?;
            let (host, port) = split_server(server)?;
            let tcp = TcpStream::connect((host, port))
                .await
                .map_err(|error| format!("connect {server}: {error}"))?;
            let name = ServerName::try_from(host.to_owned())
                .map_err(|error| format!("{host} is not a server name: {error}"))?;
            let stream = TlsConnector::from(config)
                .connect(name, tcp)
                .await
                .map_err(|error| format!("TLS handshake with {server} failed: {error}"))?;
            serve(stream, &options).await
        }
        _ => Err("give either --socket or --server, not both".to_owned()),
    }
}

async fn serve<S>(stream: S, options: &Options) -> Result<(), String>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut reader, mut writer) = tokio::io::split(stream);
    let (sender, mut receiver) = mpsc::channel::<Result<Response, String>>(64);
    let reader_task = tokio::spawn(async move {
        loop {
            let payload = match read_frame(&mut reader).await {
                Ok(payload) => payload,
                Err(error) => {
                    let _ = sender.send(Err(format!("read: {error}"))).await;
                    return;
                }
            };
            match decode_json::<Response>(&payload) {
                Ok(response) => {
                    if sender.send(Ok(response)).await.is_err() {
                        return;
                    }
                }
                Err(error) => {
                    let _ = sender.send(Err(format!("decode: {error}"))).await;
                    return;
                }
            }
        }
    });

    let outcome = match &options.action {
        Action::Run(argv) => submit(&mut writer, &mut receiver, argv).await,
        Action::Attach(job) => attach(&mut writer, &mut receiver, job, options.linger).await,
        Action::Events => events(&mut writer, &mut receiver).await,
    };
    reader_task.abort();
    outcome
}

async fn submit<W>(
    writer: &mut W,
    receiver: &mut mpsc::Receiver<Result<Response, String>>,
    argv: &[String],
) -> Result<(), String>
where
    W: AsyncWrite + Unpin,
{
    let request = Request::Run(RunRequest {
        argv: argv.to_vec(),
        user_extra: None,
        cols: RUN_COLS,
        rows: RUN_ROWS,
        env_allow: None,
    });
    send_request(writer, &request).await?;
    match receiver.recv().await {
        Some(Ok(Response::Run { job })) => {
            println!("job={job}");
            Ok(())
        }
        Some(Ok(Response::Error(error))) => Err(format!("run refused: {error:?}")),
        Some(Ok(other)) => Err(format!("unexpected response to run: {other:?}")),
        Some(Err(error)) => Err(error),
        None => Err("the agent closed the connection".to_owned()),
    }
}

/// Subscribe to every job's events and print each as a JSON line.
async fn events<W>(
    writer: &mut W,
    receiver: &mut mpsc::Receiver<Result<Response, String>>,
) -> Result<(), String>
where
    W: AsyncWrite + Unpin,
{
    send_request(writer, &Request::SubscribeEvents { job: None }).await?;
    loop {
        match receiver.recv().await {
            Some(Ok(Response::SubscribeEvents)) => eprintln!("subscribed"),
            Some(Ok(Response::Event(event))) => {
                let line = encode_json(&event).map_err(|error| error.to_string())?;
                println!("{}", String::from_utf8_lossy(&line));
            }
            Some(Ok(Response::Error(error))) => {
                return Err(format!("the agent refused a request: {error:?}"));
            }
            Some(Ok(other)) => return Err(format!("unexpected response: {other:?}")),
            Some(Err(error)) => return Err(error),
            None => return Ok(()),
        }
    }
}

async fn attach<W>(
    writer: &mut W,
    receiver: &mut mpsc::Receiver<Result<Response, String>>,
    job: &JobId,
    linger: Duration,
) -> Result<(), String>
where
    W: AsyncWrite + Unpin,
{
    send_request(writer, &Request::Attach { job: job.clone() }).await?;
    let mut raw = RawMode::inactive();
    let (stdin_sender, mut stdin) = mpsc::channel::<Vec<u8>>(64);
    std::thread::spawn(move || {
        let mut input = std::io::stdin();
        loop {
            let mut buffer = [0_u8; 1024];
            let count = input.read(&mut buffer);
            match count {
                Ok(0) | Err(_) => return,
                Ok(count) => {
                    if stdin_sender
                        .blocking_send(buffer[..count].to_vec())
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }
    });

    let mut attached = false;
    let mut detaching = false;
    let mut stdin_closed = false;
    let mut early: Vec<Vec<u8>> = Vec::new();
    let mut linger_until: Option<tokio::time::Instant> = None;
    loop {
        let deadline = linger_until;
        let sleep = async move {
            match deadline {
                Some(deadline) => tokio::time::sleep_until(deadline).await,
                None => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            received = receiver.recv() => {
                match received {
                    Some(Ok(Response::Attach { rows, cols, screen })) => {
                        attached = true;
                        raw.set_active(true);
                        eprintln!("attached rows={rows} cols={cols}");
                        let mut stdout = std::io::stdout();
                        stdout.write_all(screen.as_bytes())
                            .and_then(|()| stdout.flush())
                            .map_err(|error| format!("stdout: {error}"))?;
                        for bytes in early.drain(..) {
                            send_request(
                                writer,
                                &Request::AttachInput {
                                    data: base64::encode(&bytes),
                                },
                            )
                            .await?;
                        }
                    }
                    Some(Ok(Response::AttachData { data })) => {
                        let bytes = base64::decode(&data)
                            .map_err(|error| format!("attach data: {error}"))?;
                        let mut stdout = std::io::stdout();
                        stdout.write_all(&bytes)
                            .and_then(|()| stdout.flush())
                            .map_err(|error| format!("stdout: {error}"))?;
                    }
                    Some(Ok(Response::AttachEnd { state })) => {
                        let mut stdout = std::io::stdout();
                        let _ = stdout.write_all(b"\n");
                        let _ = stdout.flush();
                        if state == JobState::Done {
                            return Ok(());
                        }
                        return Err(format!("the job ended in state {state:?}"));
                    }
                    Some(Ok(Response::Input { .. })) => {}
                    Some(Ok(Response::Detach)) => return Ok(()),
                    Some(Ok(Response::Error(error))) => {
                        return Err(format!("the agent refused a request: {error:?}"));
                    }
                    Some(Ok(other)) => return Err(format!("unexpected response: {other:?}")),
                    Some(Err(error)) => return Err(error),
                    None if detaching => return Ok(()),
                    None => return Err("the agent closed the connection".to_owned()),
                }
            }
            received = stdin.recv(), if !stdin_closed => {
                match received {
                    Some(bytes) if attached => {
                        send_request(
                            writer,
                            &Request::AttachInput {
                                data: base64::encode(&bytes),
                            },
                        )
                        .await?;
                    }
                    Some(bytes) => {
                        if early.len() >= 64 {
                            return Err("stdin produced 64 KiB before the attach answered".to_owned());
                        }
                        early.push(bytes);
                    }
                    None => {
                        stdin_closed = true;
                        linger_until = linger_until.or_else(|| {
                            Some(tokio::time::Instant::now() + linger)
                        });
                    }
                }
            }
            () = sleep => {
                send_request(writer, &Request::Detach).await?;
                detaching = true;
                linger_until = None;
            }
        }
    }
}

/// A terminal mode saved so it can be restored on exit; inactive for a pipe.
struct RawMode {
    saved: Option<libc::termios>,
}

impl RawMode {
    fn inactive() -> Self {
        Self { saved: None }
    }

    fn set_active(&mut self, active: bool) {
        let fd = libc::STDIN_FILENO;
        if active && self.saved.is_none() {
            // SAFETY: `fd` is the process's stdin and `termios` is zeroed
            // before `tcgetattr` fills it; a pipe fails the call and leaves
            // the terminal untouched.
            unsafe {
                let mut term = std::mem::zeroed::<libc::termios>();
                if libc::isatty(fd) != 1 || libc::tcgetattr(fd, &mut term) != 0 {
                    return;
                }
                let mut raw = term;
                libc::cfmakeraw(&mut raw);
                if libc::tcsetattr(fd, libc::TCSANOW, &raw) == 0 {
                    self.saved = Some(term);
                }
            }
        } else if !active && let Some(term) = self.saved.take() {
            // SAFETY: `term` was read from the same stdin descriptor.
            unsafe {
                libc::tcsetattr(fd, libc::TCSANOW, &term);
            }
        }
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        self.set_active(false);
    }
}

fn parse_args(args: Vec<String>) -> Result<Options, String> {
    let mut options = Options {
        socket: None,
        server: None,
        ca: None,
        cert: None,
        key: None,
        action: Action::Attach(JobId::new("")),
        linger: Duration::from_millis(DEFAULT_LINGER_MS),
    };
    let mut action: Option<Action> = None;
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if argument == "--help" || argument == "-h" {
            println!("{USAGE}");
            std::process::exit(0);
        }
        if argument == "--run" {
            let argv = args[index + 1..].to_vec();
            if argv.is_empty() {
                return Err(format!("--run needs a program\n{USAGE}"));
            }
            action = Some(Action::Run(argv));
            break;
        }
        if argument == "--events" {
            action = Some(Action::Events);
            index += 1;
            continue;
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("{argument} needs a value"))?
            .clone();
        match argument.as_str() {
            "--socket" => options.socket = Some(PathBuf::from(value)),
            "--server" => options.server = Some(value),
            "--ca" => options.ca = Some(PathBuf::from(value)),
            "--cert" => options.cert = Some(PathBuf::from(value)),
            "--key" => options.key = Some(PathBuf::from(value)),
            "--job" => action = Some(Action::Attach(JobId::new(value))),
            "--linger-ms" => {
                let millis = value
                    .parse()
                    .map_err(|_| format!("--linger-ms is a number, not {value}"))?;
                options.linger = Duration::from_millis(millis);
            }
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
        index += 2;
    }
    options.action = action.ok_or_else(|| format!("give --run or --job\n{USAGE}"))?;
    if options.socket.is_none() && options.server.is_none() {
        return Err(format!("give --socket or --server\n{USAGE}"));
    }
    if options.cert.is_some() != options.key.is_some() {
        return Err("--cert and --key are used together".to_owned());
    }
    Ok(options)
}

/// Split `HOST:PORT`, accepting a bracketed IPv6 literal.
fn split_server(server: &str) -> Result<(&str, u16), String> {
    let (host, port) = server
        .rsplit_once(':')
        .ok_or_else(|| format!("{server} is not HOST:PORT"))?;
    let port = port
        .parse()
        .map_err(|_| format!("{port} is not a port number"))?;
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    if host.is_empty() {
        return Err(format!("{server} has no host"));
    }
    Ok((host, port))
}

/// Build a TLS 1.3 client that trusts `ca` and optionally presents a
/// certificate.
fn client_config(
    ca: &Path,
    cert: Option<&Path>,
    key: Option<&Path>,
) -> Result<Arc<ClientConfig>, String> {
    let mut roots = RootCertStore::empty();
    for certificate in
        CertificateDer::pem_file_iter(ca).map_err(|error| format!("{}: {error}", ca.display()))?
    {
        roots
            .add(certificate.map_err(|error| format!("{}: {error}", ca.display()))?)
            .map_err(|error| format!("{}: {error}", ca.display()))?;
    }
    let builder = ClientConfig::builder_with_provider(ring_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|error| error.to_string())?
        .with_root_certificates(roots);
    let mut config = match (cert, key) {
        (Some(cert), Some(key_file)) => {
            let chain = CertificateDer::pem_file_iter(cert)
                .map_err(|error| format!("{}: {error}", cert.display()))?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|error| format!("{}: {error}", cert.display()))?;
            let key = PrivateKeyDer::from_pem_file(key_file)
                .map_err(|error| format!("{}: {error}", key_file.display()))?;
            builder
                .with_client_auth_cert(chain, key)
                .map_err(|error| format!("{} / {}: {error}", cert.display(), key_file.display()))?
        }
        (None, None) => builder.with_no_client_auth(),
        _ => return Err("--cert and --key are used together".to_owned()),
    };
    config.alpn_protocols = vec![ALPN.to_vec()];
    Ok(Arc::new(config))
}

async fn send_request<W>(writer: &mut W, request: &Request) -> Result<(), String>
where
    W: AsyncWrite + Unpin,
{
    let payload = encode_json(request).map_err(|error| error.to_string())?;
    write_frame(writer, &payload)
        .await
        .map_err(|error| format!("write: {error}"))?;
    writer.flush().await.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn events_needs_no_value_and_a_transport() {
        let options = parse_args(args(&["--socket", "/run/a.sock", "--events"])).unwrap();
        assert!(matches!(options.action, Action::Events));
        assert!(parse_args(args(&["--events"])).is_err());
    }
}

// rustls 0.23.48 deprecated the ring provider (no post-quantum key exchange);
// the build stays on ring.
#[allow(deprecated)]
fn ring_provider() -> std::sync::Arc<rustls::crypto::CryptoProvider> {
    std::sync::Arc::new(rustls::crypto::ring::default_provider())
}
