//! The TCP listener: mutual TLS, then the same connection handler as the Unix
//! socket.
//!
//! A peer is authorized by the handshake, not by an [`Authorizer`]. The server
//! requires a client certificate signed by the configured CA; without one the
//! handshake fails and the peer never reaches [`serve_connection`]. Only TLS
//! 1.3 is offered, with ALPN `portuale-agent/0`.
//!
//! ALPN is advertised, not enforced: rustls accepts a client that offers no
//! protocol or a different one, but the certificate check is unchanged. A peer
//! whose first byte is not a TLS handshake is closed without a reply, so a
//! plain-TCP client gets no bytes at all. A stream that starts with `0x16` and
//! is not a valid handshake still reaches rustls and may receive a TLS alert,
//! which only tells the peer the port exists. The listener admits at most
//! [`MAX_TCP_CONNECTIONS`] connections; a further accepted connection is
//! closed at once so it never queues for a slot. A handshake that has not
//! finished within [`HANDSHAKE_TIMEOUT`] is closed and its slot freed.
//!
//! [`Authorizer`]: crate::auth::Authorizer

use std::fmt::Write as _;
use std::io;
use std::net::TcpListener as StdTcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ring::digest::{SHA256, digest};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{RootCertStore, ServerConfig};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_rustls::TlsAcceptor;

use crate::auth::Validator;
use crate::runner::Runner;
use crate::server::{ConnectionPeer, Limits, serve_connection};

/// The most time a peer has to finish the TLS handshake.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// The most TCP connections served at once.
pub const MAX_TCP_CONNECTIONS: usize = 16;

/// The application protocol advertised on the agent's TLS listener.
const ALPN_PROTOCOL: &[u8] = b"portuale-agent/0";

/// The first byte of every TLS handshake record.
const TLS_HANDSHAKE_RECORD: u8 = 0x16;

/// The three PEM files the TCP listener needs.
pub struct TlsFiles {
    /// The server's certificate chain, leaf first.
    pub cert: PathBuf,
    /// The server's private key.
    pub key: PathBuf,
    /// The CA certificates a client certificate must chain to.
    pub client_ca: PathBuf,
}

/// Build the TLS 1.3 server configuration from three PEM files.
///
/// The client-certificate verifier is mandatory: a peer that presents no
/// certificate, one from another CA or one that has expired is refused at the
/// handshake. There is no name check on the client certificate.
///
/// # Errors
///
/// Returns the file and the reason when a file cannot be read or parsed, when
/// the client CA file holds no usable trust anchor, or when the server
/// certificate and key do not match.
pub fn server_config(files: &TlsFiles) -> Result<Arc<ServerConfig>, String> {
    let certificates = read_certificates(&files.cert)?;
    let key = PrivateKeyDer::from_pem_file(&files.key)
        .map_err(|error| format!("{}: {error}", files.key.display()))?;
    let mut roots = RootCertStore::empty();
    let client_ca = read_certificates(&files.client_ca)?;
    let (added, ignored) = roots.add_parsable_certificates(client_ca);
    if added == 0 {
        return Err(format!(
            "{}: no usable CA certificate ({ignored} ignored)",
            files.client_ca.display()
        ));
    }
    // rustls 0.23.48 deprecated the ring provider (no post-quantum key
    // exchange); the build stays on ring, so the warning is silenced here.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
        Arc::new(roots),
        provider.clone(),
    )
    .build()
    .map_err(|error| format!("{}: {error}", files.client_ca.display()))?;
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|error| error.to_string())?
        .with_client_cert_verifier(verifier)
        .with_single_cert(certificates, key)
        .map_err(|error| {
            format!(
                "{} / {}: {error}",
                files.cert.display(),
                files.key.display()
            )
        })?;
    config.alpn_protocols = vec![ALPN_PROTOCOL.to_vec()];
    Ok(Arc::new(config))
}

/// Check that a private key file is a regular file owned by `expected_uid`
/// and inaccessible to group and others.
///
/// # Errors
///
/// Returns a message naming the file and the first rule it breaks: not a
/// regular file, another owner, or mode bits beyond `0600`.
pub fn check_key_file(path: &Path, expected_uid: u32) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;

    let metadata =
        std::fs::metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    if metadata.uid() != expected_uid {
        return Err(format!(
            "{}: owned by uid {}, expected uid {expected_uid}",
            path.display(),
            metadata.uid()
        ));
    }
    let mode = metadata.mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(format!(
            "{}: mode {mode:04o} is accessible by group or others (use 0600)",
            path.display()
        ));
    }
    Ok(())
}

/// Refuse to serve TCP with a validator that is not the argv allowlist.
///
/// # Errors
///
/// Returns a message when `validator` does not apply the allowlist.
pub fn ensure_allowlist<V: Validator + ?Sized>(validator: &V) -> Result<(), String> {
    if validator.is_allowlist() {
        Ok(())
    } else {
        Err("the TCP listener needs the argv allowlist validator".to_owned())
    }
}

/// Build the TLS configuration for an inherited TCP listener.
///
/// Returns `None` when no `tcp` descriptor was inherited; the three flags are
/// ignored in that case. When one was, every flag is required, the key must
/// pass [`check_key_file`] with `expected_uid`, and the three PEM files must
/// form a working mutual-TLS configuration.
///
/// # Errors
///
/// Returns the first missing flag by name, the failing key rule, or the
/// certificate error from [`server_config`].
pub fn tcp_server_config(
    tcp: bool,
    cert: Option<&Path>,
    key: Option<&Path>,
    client_ca: Option<&Path>,
    expected_uid: u32,
) -> Result<Option<Arc<ServerConfig>>, String> {
    if !tcp {
        return Ok(None);
    }
    let cert = cert.ok_or_else(|| "a tcp socket needs --tls-cert PATH".to_owned())?;
    let key = key.ok_or_else(|| "a tcp socket needs --tls-key PATH".to_owned())?;
    let client_ca = client_ca.ok_or_else(|| "a tcp socket needs --client-ca PATH".to_owned())?;
    check_key_file(key, expected_uid)?;
    server_config(&TlsFiles {
        cert: cert.to_owned(),
        key: key.to_owned(),
        client_ca: client_ca.to_owned(),
    })
    .map(Some)
}

/// Read every PEM certificate in `path`, keeping the order they appear in.
fn read_certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>, String> {
    let certificates = CertificateDer::pem_file_iter(path)
        .map_err(|error| format!("{}: {error}", path.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("{}: {error}", path.display()))?;
    if certificates.is_empty() {
        return Err(format!("{}: no certificates", path.display()));
    }
    Ok(certificates)
}

/// The lowercase hex SHA-256 of a certificate's DER bytes.
///
/// The audit line names a TCP peer by this digest, so no certificate text is
/// exported to the log.
fn sha256_hex(bytes: &[u8]) -> String {
    let digest = digest(&SHA256, bytes);
    let mut text = String::with_capacity(digest.as_ref().len() * 2);
    for byte in digest.as_ref() {
        write!(text, "{byte:02x}").expect("writing to a String cannot fail");
    }
    text
}

/// Accept mutually authenticated TLS connections until the process ends.
///
/// The listener may be blocking when passed in; it is made non-blocking here.
/// Each admitted connection is one task holding one of
/// [`MAX_TCP_CONNECTIONS`] slots. The handshake is bounded by
/// [`HANDSHAKE_TIMEOUT`] and the slot is released however the connection ends.
/// An accept failure is logged and retried, as on the Unix socket.
///
/// # Errors
///
/// Never returns; the result type lets `main` use [`?`].
pub async fn serve_tls<V: Validator + ?Sized>(
    listener: StdTcpListener,
    config: Arc<ServerConfig>,
    runner: Arc<Runner>,
    validator: Arc<V>,
    limits: Limits,
) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    let listener = TcpListener::from_std(listener)?;
    let acceptor = TlsAcceptor::from(config);
    let slots = Arc::new(Semaphore::new(MAX_TCP_CONNECTIONS));
    loop {
        match listener.accept().await {
            Ok((stream, _address)) => {
                let Ok(permit) = Arc::clone(&slots).try_acquire_owned() else {
                    // Full: close the just-accepted connection instead of
                    // leaving it queued for a slot.
                    drop(stream);
                    continue;
                };
                let acceptor = TlsAcceptor::clone(&acceptor);
                let runner = Arc::clone(&runner);
                let validator = Arc::clone(&validator);
                tokio::spawn(async move {
                    let _permit = permit;
                    let handshake = tokio::time::timeout(HANDSHAKE_TIMEOUT, async {
                        let mut first = [0u8; 1];
                        if stream.peek(&mut first).await? == 0 || first[0] != TLS_HANDSHAKE_RECORD {
                            // Refuse before rustls can answer with a TLS alert:
                            // a plain-TCP peer must not receive one byte.
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                "peer did not start a TLS handshake",
                            ));
                        }
                        acceptor.accept(stream).await
                    })
                    .await;
                    let Ok(Ok(stream)) = handshake else {
                        return;
                    };
                    // The verifier admitted this peer, so it presented a
                    // certificate. The first one is the end entity the client
                    // signed; the rest of the chain is not its identity.
                    let Some(certificate) = stream
                        .get_ref()
                        .1
                        .peer_certificates()
                        .and_then(|chain| chain.first())
                    else {
                        eprintln!("portuale-agent: refused a peer: no client certificate");
                        return;
                    };
                    let peer = ConnectionPeer::Tls {
                        fingerprint: sha256_hex(certificate.as_ref()),
                    };
                    serve_connection(stream, runner, validator, limits, peer).await;
                });
            }
            Err(error) => {
                eprintln!("portuale-agent: accept failed: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use crate::auth::{AllowlistValidator, PermissiveValidator, Validator};

    use super::{check_key_file, ensure_allowlist, tcp_server_config};

    /// A short-lived key file with the given mode and the test user as owner.
    struct KeyFile {
        path: PathBuf,
    }

    impl KeyFile {
        fn new(name: &str, mode: u32) -> Self {
            let path = std::env::temp_dir()
                .join(format!("portuale-agent-key-{}-{name}", std::process::id()));
            let mut file = std::fs::File::create(&path).unwrap();
            file.write_all(b"test key").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for KeyFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    fn own_uid() -> u32 {
        // SAFETY: `geteuid` takes no arguments and always succeeds.
        unsafe { libc::geteuid() }
    }

    #[test]
    fn tcp_fd_without_tls_files_refuses_to_start() {
        let error = tcp_server_config(true, None, None, None, 0).unwrap_err();
        assert!(error.contains("--tls-cert"), "{error}");

        let cert = Path::new("/tmp/server.crt");
        let error = tcp_server_config(true, Some(cert), None, None, 0).unwrap_err();
        assert!(error.contains("--tls-key"), "{error}");

        let key = Path::new("/tmp/server.key");
        let error = tcp_server_config(true, Some(cert), Some(key), None, 0).unwrap_err();
        assert!(error.contains("--client-ca"), "{error}");

        assert!(
            tcp_server_config(false, None, None, None, 0)
                .unwrap()
                .is_none(),
            "the TLS flags are ignored without a tcp descriptor"
        );
    }

    #[test]
    fn refuses_a_readable_key() {
        let key = KeyFile::new("readable", 0o640);
        let error = check_key_file(key.path(), own_uid()).unwrap_err();
        assert!(
            error.contains(&key.path().display().to_string()),
            "the error must name the file: {error}"
        );
        assert!(
            error.contains("0640") || error.contains("group"),
            "the error must name the mode rule: {error}"
        );

        std::fs::set_permissions(key.path(), std::fs::Permissions::from_mode(0o600)).unwrap();
        check_key_file(key.path(), own_uid()).unwrap();
    }

    #[test]
    fn refuses_a_key_not_owned_by_root() {
        let uid = own_uid();
        if uid == 0 {
            eprintln!("running as root; a key owned by another user cannot be made here");
            return;
        }
        let key = KeyFile::new("not-root", 0o600);
        let error = check_key_file(key.path(), 0).unwrap_err();
        assert!(
            error.contains(&key.path().display().to_string()),
            "the error must name the file: {error}"
        );
        assert!(
            error.contains(&uid.to_string()),
            "the error must name the owner: {error}"
        );
    }

    #[test]
    fn tcp_needs_the_allowlist_validator() {
        assert!(ensure_allowlist(&AllowlistValidator::default()).is_ok());
        let error = ensure_allowlist(&PermissiveValidator).unwrap_err();
        assert!(error.contains("allowlist"), "{error}");
        assert!(AllowlistValidator::default().is_allowlist());
        assert!(!PermissiveValidator.is_allowlist());
    }
}
