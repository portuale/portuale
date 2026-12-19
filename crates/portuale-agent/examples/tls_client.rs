//! A mutual-TLS client for `portuale-agent`: run one `emerge`, follow its
//! output, and print the final job record.
//!
//! ```text
//! tls_client --server HOST:PORT --ca ca.crt [--cert client.crt --key client.key]
//!            [--frames N]
//! ```
//!
//! Without `--cert`/`--key` the client offers no certificate, which the agent
//! refuses at the handshake; the error is printed and the exit status is 1.
//!
//! The framing and the messages are the ones the Unix socket uses, read from
//! `portuale-agent-proto` rather than hand-rolled, so this example exercises
//! the same wire format as ponte will.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use portuale_agent_proto::{
    Anchor, JobInfo, JobState, Request, Response, RunRequest, ViewRequest, decode_json,
    encode_json, read_frame, write_frame,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsConnector;

/// The application protocol the agent advertises.
const ALPN: &[u8] = b"portuale-agent/0";

/// The line the evidence looks for in a frame.
const EMERGING: &str = ">>> Emerging (1 of 1)";

/// The program and arguments the probe runs; the agent adds its own option.
const ARGV: [&str; 4] = ["/usr/bin/portuale", "emerge", "-1", "=dev-libs/p980sig-1"];

const USAGE: &str = "\
usage: tls_client --server HOST:PORT --ca PEM [--cert PEM --key PEM] [--frames N]

--server   the agent's address; the name or IP must be in the server
           certificate's subjectAltName
--ca       the CA certificate the client trusts
--cert     the client certificate to present (optional)
--key      its private key (required with --cert)
--frames   print at most this many frames (default 40)";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(success) => {
            if success {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(message) => {
            eprintln!("tls_client: {message}");
            ExitCode::FAILURE
        }
    }
}

struct Options {
    server: String,
    ca: PathBuf,
    cert: Option<PathBuf>,
    key: Option<PathBuf>,
    frames: usize,
}

async fn run() -> Result<bool, String> {
    let options = parse_args(std::env::args().skip(1).collect())?;
    let config = client_config(&options.ca, options.cert.as_deref(), options.key.as_deref())?;
    let (host, port) = split_server(&options.server)?;

    let tcp = TcpStream::connect((host, port))
        .await
        .map_err(|error| format!("connect {}: {error}", options.server))?;
    let name = ServerName::try_from(host.to_owned())
        .map_err(|error| format!("{host} is not a server name: {error}"))?;
    let stream = TlsConnector::from(config)
        .connect(name, tcp)
        .await
        .map_err(|error| format!("TLS handshake with {} failed: {error}", options.server))?;
    let (_, session) = stream.get_ref();
    println!(
        "connected: version={:?} alpn={:?}",
        session.protocol_version(),
        session
            .alpn_protocol()
            .map(|protocol| String::from_utf8_lossy(protocol).into_owned())
    );

    let (mut reader, mut writer) = tokio::io::split(stream);
    let (sender, mut receiver) = mpsc::channel::<Result<Response, String>>(32);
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

    let run_request = Request::Run(RunRequest {
        argv: ARGV.iter().map(|word| (*word).to_owned()).collect(),
        user_extra: None,
        cols: 160,
        rows: 48,
        env_allow: None,
    });
    send_request(&mut writer, &run_request).await?;
    let job = match receiver.recv().await {
        Some(Ok(Response::Run { job })) => job,
        Some(Ok(Response::Error(error))) => {
            return Err(format!("run refused: {error:?}"));
        }
        Some(Ok(other)) => return Err(format!("unexpected response to run: {other:?}")),
        Some(Err(error)) => return Err(error),
        None => return Err("the agent closed the connection".to_owned()),
    };
    println!("run: job {job}");

    let view_request = Request::View(ViewRequest {
        job: job.clone(),
        anchor: Anchor::Tail,
        rows: 48,
        max_fps: 10,
    });
    send_request(&mut writer, &view_request).await?;

    let mut frames = 0usize;
    let mut emerging = false;
    let mut final_info: Option<JobInfo> = None;
    let mut terminal = false;
    let mut last_response = tokio::time::Instant::now();
    let mut ticker = tokio::time::interval(Duration::from_millis(200));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                if terminal {
                    // Let the view deliver its final changed frame before
                    // closing the connection.
                    if last_response.elapsed() >= Duration::from_millis(400) {
                        break;
                    }
                } else if tokio::time::Instant::now() >= deadline {
                    return Err("timed out waiting for the job to finish".to_owned());
                } else {
                    send_request(&mut writer, &Request::Get { job: job.clone() }).await?;
                }
            }
            received = receiver.recv() => {
                last_response = tokio::time::Instant::now();
                match received {
                    Some(Ok(Response::View { view })) => println!("view: {view}"),
                    Some(Ok(Response::ViewFrame(frame))) => {
                        frames += 1;
                        let found = frame
                            .lines
                            .iter()
                            .any(|(_, line)| line.text.contains(EMERGING));
                        emerging |= found;
                        if found {
                            for (_, line) in &frame.lines {
                                if line.text.contains(EMERGING) {
                                    println!("emerging line: {}", line.text);
                                }
                            }
                        }
                        if frames <= options.frames {
                            println!(
                                "frame: seq={} total_lines={} first_line={} lines={} mode={:?} emerging={found}",
                                frame.seq,
                                frame.total_lines,
                                frame.first_line,
                                frame.lines.len(),
                                frame.mode
                            );
                        }
                    }
                    Some(Ok(Response::Get { job })) => {
                        let is_terminal = matches!(
                            job.state,
                            JobState::Done
                                | JobState::Failed
                                | JobState::Cancelled
                                | JobState::Orphaned
                        );
                        println!(
                            "get: state={:?} total_lines={} exit={:?}",
                            job.state, job.total_lines, job.exit
                        );
                        terminal = is_terminal;
                        final_info = Some(job);
                    }
                    Some(Ok(Response::Error(error))) => {
                        return Err(format!("the agent refused a request: {error:?}"));
                    }
                    Some(Ok(other)) => {
                        return Err(format!("unexpected response: {other:?}"));
                    }
                    Some(Err(error)) => return Err(error),
                    None => return Err("the agent closed the connection".to_owned()),
                }
            }
        }
    }

    reader_task.abort();
    let info = final_info.ok_or_else(|| "no job record was received".to_owned())?;
    println!(
        "final: {}",
        serde_json::to_string_pretty(&info).map_err(|error| error.to_string())?
    );
    println!(
        "summary: frames={frames} emerging={emerging} state={:?} exit={:?}",
        info.state, info.exit
    );
    Ok(info.state == JobState::Done && emerging)
}

fn parse_args(args: Vec<String>) -> Result<Options, String> {
    let mut options = Options {
        server: String::new(),
        ca: PathBuf::new(),
        cert: None,
        key: None,
        frames: 40,
    };
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if argument == "--help" || argument == "-h" {
            println!("{USAGE}");
            std::process::exit(0);
        }
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("{argument} needs a value"))?
            .clone();
        match argument.as_str() {
            "--server" => options.server = value,
            "--ca" => options.ca = PathBuf::from(value),
            "--cert" => options.cert = Some(PathBuf::from(value)),
            "--key" => options.key = Some(PathBuf::from(value)),
            "--frames" => {
                options.frames = value
                    .parse()
                    .map_err(|_| format!("--frames is a number, not {value}"))?;
            }
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
        index += 2;
    }
    if options.server.is_empty() || options.ca.as_os_str().is_empty() {
        return Err(format!("--server and --ca are required\n{USAGE}"));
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

// rustls 0.23.48 deprecated the ring provider (no post-quantum key exchange);
// the build stays on ring.
#[allow(deprecated)]
fn ring_provider() -> std::sync::Arc<rustls::crypto::CryptoProvider> {
    std::sync::Arc::new(rustls::crypto::ring::default_provider())
}
