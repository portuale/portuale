# crates/portuale-agent/src/tls.rs
The TCP listener: mutual TLS, then the same connection handler as the Unix socket.

## module
- Authorization is the handshake, not an `Authorizer`. #979 chose mutual TLS over a bearer token, so `serve_tls` takes no authorizer: `WebPkiClientVerifier::builder(roots).build()` denies anonymous clients and the client certificate from the configured CA is the whole check. A peer without a certificate, with one from another CA, or with an expired one fails the handshake and no request byte is read. There is deliberately no name check, so Task 1's threat model requires the CA to sign only this agent's clients.
- TLS 1.3 only comes from `ServerConfig::builder_with_protocol_versions(&[&rustls::version::TLS13])` (`ServerConfig::builder()` already fixes the default versions, so the plain `with_protocol_versions` call does not exist on that builder type). The `tls12` Cargo feature is compiled so a test can build a TLS 1.2 client and pin the refusal; it does not enable a TLS 1.2 suite on this server config.
- ALPN is advertised, not enforced. Setting `alpn_protocols` makes the server select `portuale-agent/0` when a client offers it, but rustls still completes the handshake for a client that omits ALPN or offers another protocol. The certificate check is the gate, so the tests pin the negotiated protocol on the admitted path rather than treating ALPN as authorization.
- The `ring` provider is selected through Cargo features (`default-features = false`, `ring`, `std`, `tls12`) on both `rustls` and `tokio-rustls`, so no `aws-lc-rs` build is pulled in and the musl image needs only a C toolchain for `ring`. `rustls-pki-types` with `std` supplies `PemObject`, which replaces the archived `rustls-pemfile`.

## fn serve_tls
- Accept first, then `try_acquire_owned` on a `Semaphore` of `MAX_TCP_CONNECTIONS`. A 17th connection is accepted and dropped at once instead of sitting in the listen backlog, which is what the test observes as EOF with no bytes. The owned permit is moved into the connection task, so handshake failure, timeout and a normal connection end all release the slot.
- Before rustls sees the socket, `peek` checks that the first byte is a TLS handshake record (`0x16`). Rustls answers an unparseable plain-TCP request with a 7-byte fatal alert; the plan requires the plain-TCP test to receive zero bytes, so the non-TLS peer is dropped before the alert can be produced. The peek is inside the same `HANDSHAKE_TIMEOUT`, so a peer that connects and sends nothing is still closed at 10 s.
- TLS 1.3 verifies the client certificate after the client sends `Finished`, so a client with no certificate, a foreign one or an expired one can see its own `connect` succeed and only then hit the server's alert. The refusal tests therefore attempt a `list` and require that exchange to fail, which also pins that no job is ever listed.
- `timeout(HANDSHAKE_TIMEOUT, acceptor.accept(stream))` bounds only the handshake; `serve_connection` then runs without that deadline. A stalled peer therefore cannot hold a slot past 10 s, and the paused-time test proves the slot is reusable afterwards.
- The listener is made non-blocking before `TcpListener::from_std`, so a std listener from systemd or a test needs no extra setup.
- After the handshake, the first entry of `stream.get_ref().1.peer_certificates()` is hashed with `ring::digest::SHA256` and becomes `ConnectionPeer::Tls { fingerprint }` (lowercase hex). The first entry is the end entity the client signed; the rest of the chain is not its identity. No certificate in the chain is Some only when the verifier did not require one, which this configuration never allows; the connection is closed rather than named `unknown`. The digest is the only client identity exported, and the audit line prints it only when an accepted `run` is the root shell.

## fn server_config
- The three PEM files are read in the order the crate needs them: server chain, server key, client CA roots. `read_certificates` keeps every certificate in file order (a chain may have intermediates); a file with none is an error. `RootCertStore::add_parsable_certificates` counts the anchors, and zero usable anchors is an error naming the CA file. The returned `String` errors always name the file, as the startup refusal relies on.
- `with_single_cert` is where a mismatched key or chain shows up; its error names both files.

## fn check_key_file
- Three rules in order, each error naming the file: a regular file, owner equal to `expected_uid`, and no bits outside the owner's read/write (`mode() & 0o077 == 0`). The binary passes 0 because the service is root; the unit tests pass the test user's uid for the accepted case, so no test needs root. A mode such as 0640 is refused even when the owner is right, because group readability exposes the server key.

## fn tcp_server_config
- Called with whether a `tcp` descriptor was inherited. Without one it returns `Ok(None)` and the three flags are ignored; with one, each missing flag is an error naming it. The key check runs before `server_config`, so a readable or foreign-owned key is reported before any PEM parsing.
- Keeping the decision in the library lets `tcp_fd_without_tls_files_refuses_to_start` exercise the real startup rule without a subprocess or a systemd environment.

## fn ensure_allowlist / Validator::is_allowlist
- The TCP accept loop must never be backed by a validator that accepts everything; the network listener is the one place where the argv allowlist is the only check after the handshake. `Validator` gained a default `is_allowlist() -> bool` returning false; `AllowlistValidator` overrides it to true and the test-only `PermissiveValidator` says false. `ensure_allowlist` is the guard `main` calls before spawning `serve_tls`.
- This is an interface addition, not a type-name check or a downcast: a validator from another crate can opt in only by implementing the method. The Unix path does not call it.

## Tests
- `good_client_lists_jobs` pins TLS 1.3, ALPN `portuale-agent/0` and a served `list`.
- `no_client_cert_refused`, `foreign_ca_refused` and `expired_cert_refused` are the three certificate failures; the first also proves the listener survives a refusal.
- `plain_tcp_gets_no_bytes` sends an HTTP request over raw TCP and requires EOF with zero bytes.
- `tls12_client_refused` builds a TLS 1.2-only client and requires the handshake to fail, then serves a TLS 1.3 client.
- `stalled_handshake_times_out` uses paused time, advances past `HANDSHAKE_TIMEOUT` without writing, requires EOF, then reuses the freed slot.
- `seventeenth_connection_is_closed` holds `MAX_TCP_CONNECTIONS` admitted clients, requires the next raw connection to close with no bytes, then frees one slot and requires a new client to be served.
- `tcp_fd_without_tls_files_refuses_to_start` names each missing flag and pins that the flags are ignored without a TCP descriptor.
- `refuses_a_readable_key` pins the 0640 refusal, that the error names the file, and that 0600 with the expected owner is accepted.
- `refuses_a_key_not_owned_by_root` passes uid 0 for a test-user file and requires an error naming the file and owner (skipped when the suite itself runs as root).
- `tcp_needs_the_allowlist_validator` pins the true/false split between `AllowlistValidator` and `PermissiveValidator` and the refusal message.
