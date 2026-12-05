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

use std::io;
use std::net::TcpListener as StdTcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{RootCertStore, ServerConfig};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio_rustls::TlsAcceptor;

use crate::auth::Validator;
use crate::runner::Runner;
use crate::server::{Limits, serve_connection};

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
    let verifier = rustls::server::WebPkiClientVerifier::builder(Arc::new(roots))
        .build()
        .map_err(|error| format!("{}: {error}", files.client_ca.display()))?;
    let mut config = ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])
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
                    serve_connection(stream, runner, validator, limits).await;
                });
            }
            Err(error) => {
                eprintln!("portuale-agent: accept failed: {error}");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}
