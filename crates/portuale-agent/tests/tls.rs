//! The TLS listener: the certificate gate, plain-TCP refusal, the handshake
//! timeout and the connection cap.
//!
//! Every test starts the real [`serve_tls`] loop on `127.0.0.1:0` with
//! certificates generated in a scratch directory. A client that is meant to be
//! admitted trusts the server CA; a refused client still trusts the server so
//! the failure is the client-certificate check, not the server's identity.

use std::fs;
use std::io;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use portuale_agent::Runner;
use portuale_agent::auth::{AllowlistValidator, Validator};
use portuale_agent::server::Limits;
use portuale_agent::tls::{
    HANDSHAKE_TIMEOUT, MAX_TCP_CONNECTIONS, TlsFiles, serve_tls, server_config,
};
use portuale_agent_proto::{
    InvalidArg, Request, Response, RunRequest, decode_json, encode_json, read_frame, write_frame,
};
use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose, date_time_ymd,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

/// The protocol the listener advertises; the tests pin the exact bytes.
const ALPN: &[u8] = b"portuale-agent/0";

/// Accepts every argv; these tests exercise the transport, not the allowlist.
struct AcceptEveryArgv;

impl Validator for AcceptEveryArgv {
    fn validate(&self, _request: &RunRequest) -> std::result::Result<(), InvalidArg> {
        Ok(())
    }
}

/// A scratch directory removed when the fixture goes away.
struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "portuale-agent-tls-{}-{name}-{}",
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
        fs::remove_dir_all(&self.path).ok();
    }
}

/// An issued certificate and its key.
struct Issued {
    cert: Certificate,
    key: KeyPair,
}

impl Issued {
    fn cert_pem(&self) -> String {
        self.cert.pem()
    }

    fn key_pem(&self) -> String {
        self.key.serialize_pem()
    }
}

/// A CA that can issue client and server certificates.
struct CertificateAuthority {
    params: CertificateParams,
    key: KeyPair,
    cert: Certificate,
}

impl CertificateAuthority {
    fn new(name: &str) -> Self {
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
            KeyUsagePurpose::DigitalSignature,
        ];
        let key = KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        Self { params, key, cert }
    }

    fn pem(&self) -> String {
        self.cert.pem()
    }

    fn issue(&self, params: CertificateParams) -> Issued {
        let key = KeyPair::generate().unwrap();
        let issuer = Issuer::from_params(&self.params, &self.key);
        let cert = params.signed_by(&key, &issuer).unwrap();
        Issued { cert, key }
    }

    fn issue_server(&self, name: &str) -> Issued {
        let mut params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        self.issue(params)
    }

    fn issue_client(&self, name: &str) -> Issued {
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        self.issue(params)
    }

    fn issue_expired_client(&self, name: &str) -> Issued {
        let mut params = CertificateParams::new(Vec::new()).unwrap();
        params.distinguished_name.push(DnType::CommonName, name);
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        params.not_before = date_time_ymd(2019, 1, 1);
        params.not_after = date_time_ymd(2020, 1, 1);
        self.issue(params)
    }
}

/// The server files and the certificates the tests present.
struct Fixture {
    dir: TestDir,
    tls: TlsFiles,
    server_ca: CertificateAuthority,
    trusted: Issued,
    foreign: Issued,
    expired: Issued,
}

impl Fixture {
    fn new() -> Self {
        let dir = TestDir::new("fixture");
        let server_ca = CertificateAuthority::new("portuale-agent test server CA");
        let server = server_ca.issue_server("localhost");
        let trusted_ca = CertificateAuthority::new("portuale-agent trusted client CA");
        let trusted = trusted_ca.issue_client("trusted client");
        let foreign_ca = CertificateAuthority::new("portuale-agent foreign client CA");
        let foreign = foreign_ca.issue_client("foreign client");
        let expired = trusted_ca.issue_expired_client("expired client");

        let cert = write_file(dir.path(), "server.pem", &server.cert_pem());
        let key = write_file(dir.path(), "server.key", &server.key_pem());
        let client_ca = write_file(dir.path(), "client-ca.pem", &trusted_ca.pem());
        Self {
            dir,
            tls: TlsFiles {
                cert,
                key,
                client_ca,
            },
            server_ca,
            trusted,
            foreign,
            expired,
        }
    }

    fn jobs(&self) -> PathBuf {
        self.dir.path().join("jobs")
    }

    /// A client that trusts the server CA and optionally presents a
    /// certificate.
    fn client_config(&self, client: Option<&Issued>) -> Arc<rustls::ClientConfig> {
        client_config(&self.server_ca.pem(), client, &[&rustls::version::TLS13])
    }
}

fn write_file(dir: &Path, name: &str, contents: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, contents).unwrap();
    path
}

fn client_config(
    server_ca_pem: &str,
    client: Option<&Issued>,
    versions: &[&'static rustls::SupportedProtocolVersion],
) -> Arc<rustls::ClientConfig> {
    let mut roots = rustls::RootCertStore::empty();
    for certificate in CertificateDer::pem_slice_iter(server_ca_pem.as_bytes()) {
        roots.add(certificate.unwrap()).unwrap();
    }
    let builder = rustls::ClientConfig::builder_with_provider(ring_provider())
        .with_protocol_versions(versions)
        .unwrap()
        .with_root_certificates(roots);
    let mut config = match client {
        Some(client) => {
            let key = PrivateKeyDer::from_pem_slice(client.key_pem().as_bytes()).unwrap();
            builder
                .with_client_auth_cert(vec![client.cert.der().clone()], key)
                .unwrap()
        }
        None => builder.with_no_client_auth(),
    };
    config.alpn_protocols = vec![ALPN.to_vec()];
    Arc::new(config)
}

/// The running listener and the address to reach it.
struct Harness {
    addr: SocketAddr,
    task: JoinHandle<io::Result<()>>,
}

impl Harness {
    fn start(files: &TlsFiles, jobs: &Path) -> Self {
        Self::start_with(files, jobs, Arc::new(AcceptEveryArgv))
    }

    fn start_with<V: Validator + ?Sized>(files: &TlsFiles, jobs: &Path, validator: Arc<V>) -> Self {
        let config = server_config(files).unwrap();
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        let runner = Arc::new(
            Runner::with_executable(jobs.to_path_buf(), env!("CARGO_BIN_EXE_portuale-agent"))
                .unwrap(),
        );
        let task = tokio::spawn(serve_tls(
            listener,
            config,
            runner,
            validator,
            Limits::default(),
        ));
        Self { addr, task }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn connect(
    addr: SocketAddr,
    config: Arc<rustls::ClientConfig>,
) -> io::Result<TlsStream<TcpStream>> {
    let tcp = TcpStream::connect(addr).await?;
    let name = ServerName::try_from("localhost".to_owned()).unwrap();
    TlsConnector::from(config).connect(name, tcp).await
}

/// Require a refused peer to get no protocol response.
///
/// TLS 1.3 verifies the client certificate after the client's `Finished`, so a
/// refused client can finish its own handshake and only see the refusal on the
/// first read. A handshake error counts as refused too.
async fn assert_refused(addr: SocketAddr, config: Arc<rustls::ClientConfig>) {
    let Ok(mut stream) = connect(addr, config).await else {
        return;
    };
    let payload = encode_json(&Request::List).unwrap();
    if write_frame(&mut stream, &payload).await.is_err() {
        return;
    }
    let reply = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut stream))
        .await
        .expect("a refused connection is closed");
    assert!(reply.is_err(), "a refused peer received a response");
}

/// Send `list` and require an empty answer.
async fn expect_empty_list(stream: &mut TlsStream<TcpStream>) {
    let payload = encode_json(&Request::List).unwrap();
    write_frame(stream, &payload).await.unwrap();
    let reply = read_frame(stream).await.unwrap();
    match decode_json::<Response>(&reply).unwrap() {
        Response::List { jobs } => assert!(jobs.is_empty(), "{jobs:?}"),
        other => panic!("list returned {other:?}"),
    }
}

/// One `list` exchange, reporting rather than panicking, so a caller can retry
/// while a connection slot is still being released.
async fn list_once(stream: &mut TlsStream<TcpStream>) -> bool {
    let Ok(payload) = encode_json(&Request::List) else {
        return false;
    };
    if write_frame(stream, &payload).await.is_err() {
        return false;
    }
    let Ok(reply) = read_frame(stream).await else {
        return false;
    };
    matches!(
        decode_json::<Response>(&reply),
        Ok(Response::List { jobs }) if jobs.is_empty()
    )
}

#[tokio::test]
async fn good_client_lists_jobs() {
    let fixture = Fixture::new();
    let harness = Harness::start(&fixture.tls, &fixture.jobs());
    let mut stream = connect(harness.addr, fixture.client_config(Some(&fixture.trusted)))
        .await
        .unwrap();

    let (_, session) = stream.get_ref();
    assert_eq!(session.alpn_protocol(), Some(ALPN));
    assert_eq!(
        session.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_3)
    );
    expect_empty_list(&mut stream).await;
}

#[tokio::test]
async fn no_client_cert_refused() {
    let fixture = Fixture::new();
    let harness = Harness::start(&fixture.tls, &fixture.jobs());
    assert_refused(harness.addr, fixture.client_config(None)).await;

    let mut stream = connect(harness.addr, fixture.client_config(Some(&fixture.trusted)))
        .await
        .unwrap();
    expect_empty_list(&mut stream).await;
}

#[tokio::test]
async fn foreign_ca_refused() {
    let fixture = Fixture::new();
    let harness = Harness::start(&fixture.tls, &fixture.jobs());
    assert_refused(harness.addr, fixture.client_config(Some(&fixture.foreign))).await;
}

#[tokio::test]
async fn expired_cert_refused() {
    let fixture = Fixture::new();
    let harness = Harness::start(&fixture.tls, &fixture.jobs());
    assert_refused(harness.addr, fixture.client_config(Some(&fixture.expired))).await;
}

#[tokio::test]
async fn plain_tcp_gets_no_bytes() {
    let fixture = Fixture::new();
    let harness = Harness::start(&fixture.tls, &fixture.jobs());
    let mut tcp = TcpStream::connect(harness.addr).await.unwrap();
    tcp.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .ok();

    let mut buffer = [0u8; 64];
    let read = tokio::time::timeout(Duration::from_secs(5), tcp.read(&mut buffer))
        .await
        .expect("a plain-TCP peer is closed");
    match read {
        Ok(0) => {}
        Ok(count) => panic!("a plain-TCP peer received {count} bytes"),
        Err(_error) => {}
    }
}

#[tokio::test]
async fn tls12_client_refused() {
    let fixture = Fixture::new();
    let harness = Harness::start(&fixture.tls, &fixture.jobs());
    let config = client_config(
        &fixture.server_ca.pem(),
        Some(&fixture.trusted),
        &[&rustls::version::TLS12],
    );
    let result = connect(harness.addr, config).await;
    assert!(result.is_err(), "a TLS 1.2 client finished the handshake");

    let mut stream = connect(harness.addr, fixture.client_config(Some(&fixture.trusted)))
        .await
        .unwrap();
    expect_empty_list(&mut stream).await;
}

#[tokio::test(start_paused = true)]
async fn stalled_handshake_times_out() {
    let fixture = Fixture::new();
    let harness = Harness::start(&fixture.tls, &fixture.jobs());
    let mut tcp = TcpStream::connect(harness.addr).await.unwrap();

    // Let the accept and the handshake timer run, then move the clock past the
    // deadline without writing a byte.
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    tokio::time::advance(HANDSHAKE_TIMEOUT + Duration::from_secs(1)).await;

    let mut buffer = [0u8; 1];
    let read = tokio::time::timeout(HANDSHAKE_TIMEOUT, tcp.read(&mut buffer))
        .await
        .expect("a stalled handshake is closed at the timeout");
    match read {
        Ok(0) => {}
        Ok(count) => panic!("a stalled peer received {count} bytes"),
        Err(_error) => {}
    }

    // The slot the stalled peer held is free again.
    let mut stream = connect(harness.addr, fixture.client_config(Some(&fixture.trusted)))
        .await
        .unwrap();
    expect_empty_list(&mut stream).await;
}

#[tokio::test]
async fn seventeenth_connection_is_closed() {
    let fixture = Fixture::new();
    let harness = Harness::start(&fixture.tls, &fixture.jobs());
    let mut held = Vec::new();
    for _ in 0..MAX_TCP_CONNECTIONS {
        held.push(
            connect(harness.addr, fixture.client_config(Some(&fixture.trusted)))
                .await
                .unwrap(),
        );
    }

    let mut extra = TcpStream::connect(harness.addr).await.unwrap();
    let mut buffer = [0u8; 1];
    let read = tokio::time::timeout(Duration::from_secs(5), extra.read(&mut buffer))
        .await
        .expect("the seventeenth connection is closed");
    match read {
        Ok(0) => {}
        Ok(count) => panic!("the seventeenth peer received {count} bytes"),
        Err(_error) => {}
    }

    // Freeing one slot re-admits a client instead of leaving it queued.
    drop(held.pop());
    let mut served = false;
    for _ in 0..100 {
        let Ok(mut stream) =
            connect(harness.addr, fixture.client_config(Some(&fixture.trusted))).await
        else {
            tokio::time::sleep(Duration::from_millis(20)).await;
            continue;
        };
        if list_once(&mut stream).await {
            served = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(served, "a freed connection slot is reused");
}

/// The flag admits the root shell over mutual TLS too, and the audit line names
/// the peer by its end-entity certificate's SHA-256.
#[test]
fn root_shell_over_tcp_is_allowed() {
    let output = Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("tcp_root_shell_probe")
        .arg("--ignored")
        .arg("--nocapture")
        .env("PORTUALE_AGENT_TCP_ROOT_SHELL_PROBE", "1")
        .stdin(Stdio::null())
        .output()
        .expect("run the TCP root-shell probe");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "the TCP probe failed: {stderr}");
    let fingerprint = stdout
        .lines()
        .find_map(|line| line.strip_prefix("fingerprint "))
        .unwrap_or_else(|| {
            panic!("the probe printed no fingerprint; stdout={stdout} stderr={stderr}")
        });
    let line = format!("portuale-agent: root shell started by {fingerprint}");
    assert_eq!(
        stderr.lines().filter(|written| *written == line).count(),
        1,
        "exactly one audit line {line:?} on stderr: {stderr:?}"
    );
}

/// The peer side of [`root_shell_over_tcp_is_allowed`]: it starts the real
/// listener in-process, runs the root shell over an admitted TLS connection and
/// prints the client certificate's fingerprint for the parent to compare.
#[tokio::test]
#[ignore = "helper for root_shell_over_tcp_is_allowed"]
async fn tcp_root_shell_probe() {
    if std::env::var_os("PORTUALE_AGENT_TCP_ROOT_SHELL_PROBE").is_none() {
        eprintln!("no PORTUALE_AGENT_TCP_ROOT_SHELL_PROBE; the helper was not run by the probe");
        return;
    }
    let fixture = Fixture::new();
    let prefix = fixture.dir.path().join("prefix");
    let shell = prefix.join("bin/bash");
    fs::create_dir_all(shell.parent().unwrap()).unwrap();
    fs::write(
        &shell,
        "#!/bin/sh\nprintf 'root shell over tcp\\n'; exit 0\n",
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();
    let validator = Arc::new(AllowlistValidator::with_prefix(&prefix).with_root_shell(true));
    let harness = Harness::start_with(&fixture.tls, &fixture.jobs(), validator);

    let mut stream = connect(harness.addr, fixture.client_config(Some(&fixture.trusted)))
        .await
        .unwrap();
    let payload = encode_json(&Request::Run(RunRequest {
        argv: vec![shell.display().to_string(), "-l".to_owned()],
        user_extra: None,
        cols: 160,
        rows: 48,
        env_allow: None,
    }))
    .unwrap();
    write_frame(&mut stream, &payload).await.unwrap();
    let reply = read_frame(&mut stream).await.unwrap();
    match decode_json::<Response>(&reply).unwrap() {
        Response::Run { .. } => {}
        other => panic!("the root shell was refused over TCP: {other:?}"),
    }

    let digest = ring::digest::digest(&ring::digest::SHA256, fixture.trusted.cert.der().as_ref());
    let fingerprint: String = digest
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    println!("fingerprint {fingerprint}");
}

// rustls 0.23.48 deprecated the ring provider (no post-quantum key exchange);
// the build stays on ring.
#[allow(deprecated)]
fn ring_provider() -> std::sync::Arc<rustls::crypto::CryptoProvider> {
    std::sync::Arc::new(rustls::crypto::ring::default_provider())
}
