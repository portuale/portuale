//! The Unix-socket server: socket activation, `--socket` binding, peer
//! authorisation and v0 dispatch.
//!
//! One task serves each connection on a current-thread Tokio runtime. Work that
//! touches the job directory, the view registry or `pty.raw` runs on
//! `spawn_blocking`, so a positioned read on a cold disk never stalls the
//! reactor. Views are pulled: a 10 ms ticker asks the runner for each of the
//! connection's views and writes whatever changed, so a client that stops
//! reading skips ticks instead of growing a queue.
//!
//! [`Validator`] is the `run` argv check. The binary uses
//! [`AllowlistValidator`](crate::auth::AllowlistValidator); tests inject their
//! own.

use std::fmt;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::os::unix::net as std_net;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use portuale_agent_proto::{
    FrameError, JobId, MAX_INPUT_BYTES, ProtocolError, Request, Response, ViewFrame, ViewId,
    ViewRequest, base64, decode_json, encode_json, read_frame, write_frame,
};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Mutex as AsyncMutex;

use crate::auth::{Authorizer, Validator};
use crate::error::{Error, Result};
use crate::events::Subscription;
use crate::ids::now_ms;
use crate::runner::{AttachEvent, Attachment, Runner, StoredJob};

/// How often a connection asks its views whether a frame is due. The view
/// registry enforces each view's `max_fps`, so this is only the polling grain.
pub const VIEW_TICK: Duration = Duration::from_millis(10);

/// The most rows one view may ask for.
pub const MAX_VIEW_ROWS: u16 = 200;

/// The widest terminal a client may ask for.
pub const MAX_TERMINAL_COLS: u16 = 500;

/// The highest frame rate a view may ask for.
pub const MAX_VIEW_FPS: u16 = 60;

/// The most views one connection may hold open.
pub const MAX_VIEWS_PER_CONNECTION: usize = 16;

/// The per-connection caps, so a test can lower them.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// The most rows a `view` or `view_move` may ask for.
    pub max_rows: u16,
    /// The highest `max_fps` a `view` or `view_rate` may set.
    pub max_fps: u16,
    /// The most views one connection may hold open.
    pub max_views: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_rows: MAX_VIEW_ROWS,
            max_fps: MAX_VIEW_FPS,
            max_views: MAX_VIEWS_PER_CONNECTION,
        }
    }
}

/// What an authenticated transport knows about its peer.
///
/// The audit line names a root shell's starter with the Unix uid or, over TCP,
/// the SHA-256 of the client's end-entity certificate. The TLS verifier checks
/// the chain but no name, so the fingerprint is the certificate's identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConnectionPeer {
    /// A Unix-socket peer, named by its effective uid.
    Unix {
        /// The peer's effective uid from `SO_PEERCRED`.
        uid: u32,
    },
    /// A mutual-TLS peer, named by its certificate's lowercase hex SHA-256.
    Tls {
        /// The lowercase hex SHA-256 of the client's end-entity certificate.
        fingerprint: String,
    },
}

impl fmt::Display for ConnectionPeer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unix { uid } => write!(formatter, "{uid}"),
            Self::Tls { fingerprint } => formatter.write_str(fingerprint),
        }
    }
}

/// The descriptors socket activation handed the agent: the listening socket
/// and any job PTY masters kept in the service manager's file descriptor store.
pub struct Started {
    /// The socket to accept Unix clients on.
    pub listener: std_net::UnixListener,
    /// The TCP listener when socket activation passed one named `tcp`.
    pub tcp: Option<std::net::TcpListener>,
    /// Job terminal masters carried over from before a restart, with the job
    /// each belongs to.
    pub stored: Vec<StoredJob>,
}

/// Take the listening socket from systemd, or bind `path` when one is given.
///
/// Without `path`, an inherited socket is required: `LISTEN_FDS` must name the
/// descriptors socket activation passed and `LISTEN_PID` this process. A
/// listening socket is identified by its `LISTEN_FDNAMES` entry, never by
/// position: `unix` is the Unix listener, `tcp` the TCP listener, and an
/// unnamed listener is the Unix socket so the single-fd unit keeps working.
/// Every other descriptor is matched to its name and becomes a [`StoredJob`]
/// when the name is `job-<id>`.
///
/// Every inherited descriptor gets `FD_CLOEXEC`, and `LISTEN_FDS`,
/// `LISTEN_PID` and `LISTEN_FDNAMES` are removed from the environment, so a job
/// the agent starts never inherits any of them. **Call this before the runner
/// starts its thread**: removing an environment variable is only safe while
/// nothing else reads the environment.
///
/// The returned listener is non-blocking, ready for [`serve`].
///
/// # Errors
///
/// Returns [`Error::NoListeningSocket`] when socket activation is not in force,
/// and the failing bind, permission, unlink or descriptor error otherwise.
pub fn listening_socket(path: Option<&Path>) -> Result<Started> {
    match path {
        Some(path) => Ok(Started {
            listener: listener_at(path)?,
            tcp: None,
            stored: Vec::new(),
        }),
        None => inherited_sockets(),
    }
}

/// Bind a listening socket at `path` for `--socket`.
///
/// A stale socket file is unlinked first; any other kind of file is refused
/// rather than deleted. The socket is left mode 0660 (the unit sets the group)
/// and close-on-exec.
///
/// # Errors
///
/// Returns the failing unlink, bind, chmod or descriptor error, or an error
/// when `path` exists and is not a socket.
pub fn listener_at(path: &Path) -> Result<std_net::UnixListener> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_socket() => {
            std::fs::remove_file(path)?;
        }
        Ok(_) => {
            return Err(Error::Io(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a socket", path.display()),
            )));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(Error::Io(error)),
    }
    let listener = std_net::UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    rustix::io::fcntl_setfd(listener.as_fd(), rustix::io::FdFlags::CLOEXEC)?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

/// Take the listening socket and the stored job masters from socket
/// activation.
fn inherited_sockets() -> Result<Started> {
    let count = std::env::var("LISTEN_FDS")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let pid = std::env::var("LISTEN_PID")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    let Some(count) = count.filter(|count| *count > 0) else {
        return Err(Error::NoListeningSocket);
    };
    if pid != Some(std::process::id()) {
        return Err(Error::NoListeningSocket);
    }
    // libsystemd reports a descriptor with no `FileDescriptorName=` as
    // `unknown`; both that and an empty entry are the unnamed case, which keeps
    // the older single-fd unit working.
    let names: Vec<Option<String>> = std::env::var("LISTEN_FDNAMES")
        .map(|names| {
            names
                .split(':')
                .map(|name| match name {
                    "" | "unknown" => None,
                    other => Some(other.to_owned()),
                })
                .collect()
        })
        .unwrap_or_default();
    let entries: Vec<(i32, Option<String>)> = (0..count)
        .map(|index| {
            let raw = 3 + index as i32;
            (raw, names.get(index as usize).cloned().flatten())
        })
        .collect();
    let selected = select_sockets(entries);
    // SAFETY: this runs before the runner thread and the runtime are created,
    // so no other thread reads the environment concurrently.
    unsafe {
        std::env::remove_var("LISTEN_FDS");
        std::env::remove_var("LISTEN_PID");
        std::env::remove_var("LISTEN_FDNAMES");
    }
    selected
}

/// Sort inherited descriptors into the Unix listener, the optional TCP
/// listener and the stored job masters.
///
/// A listening descriptor named `unix` is the Unix socket, one named `tcp` is
/// the TCP socket, and an unnamed one is the Unix socket so a single-fd unit
/// without `FileDescriptorName=` still starts. Names are matched, not
/// positions, so the two sockets may arrive in either order. A second listener
/// for the same transport, a listener with an unknown name and every
/// non-listener whose name is not `job-<id>` are closed.
fn select_sockets(entries: Vec<(i32, Option<String>)>) -> Result<Started> {
    let mut listener = None;
    let mut tcp = None;
    let mut unnamed = Vec::new();
    let mut stored = Vec::new();
    for (raw, name) in entries {
        if accepts_connections(raw) {
            match name.as_deref() {
                Some("unix") => {
                    if listener.is_some() {
                        eprintln!("portuale-agent: ignoring a second inherited Unix socket");
                        // SAFETY: the descriptor is inherited and not taken.
                        unsafe { libc::close(raw) };
                    } else {
                        let socket = std_net::UnixListener::from(take(raw)?);
                        socket.set_nonblocking(true)?;
                        listener = Some(socket);
                    }
                }
                Some("tcp") => {
                    if tcp.is_some() {
                        eprintln!("portuale-agent: ignoring a second inherited TCP socket");
                        // SAFETY: the descriptor is inherited and not taken.
                        unsafe { libc::close(raw) };
                    } else {
                        let socket = std::net::TcpListener::from(take(raw)?);
                        socket.set_nonblocking(true)?;
                        tcp = Some(socket);
                    }
                }
                Some(other) => {
                    eprintln!(
                        "portuale-agent: closing a listening socket named {other:?}, which is not unix or tcp"
                    );
                    // SAFETY: the descriptor is inherited and not taken.
                    unsafe { libc::close(raw) };
                }
                None => unnamed.push(raw),
            }
            continue;
        }
        match name.as_deref().and_then(crate::notify::parse_fd_name) {
            Some(job) => {
                let descriptor = take(raw)?;
                // SAFETY: `take` set close-on-exec on the inherited descriptor
                // and this process owns it from here on.
                stored.push(StoredJob {
                    job,
                    master: File::from(descriptor),
                });
            }
            None => {
                // Not an activation descriptor this agent understands.
                // SAFETY: the descriptor is inherited and still open.
                unsafe { libc::close(raw) };
            }
        }
    }
    for raw in unnamed {
        if listener.is_some() {
            eprintln!("portuale-agent: ignoring an extra unnamed inherited listening socket");
            // SAFETY: the descriptor is inherited and not taken.
            unsafe { libc::close(raw) };
        } else {
            let socket = std_net::UnixListener::from(take(raw)?);
            socket.set_nonblocking(true)?;
            listener = Some(socket);
        }
    }
    match listener {
        Some(listener) => Ok(Started {
            listener,
            tcp,
            stored,
        }),
        None => Err(Error::NoListeningSocket),
    }
}

/// Take ownership of one inherited descriptor and make it close-on-exec.
fn take(raw: i32) -> Result<OwnedFd> {
    // SAFETY: `raw` is an inherited descriptor that is open in this process.
    let borrowed = unsafe { BorrowedFd::borrow_raw(raw) };
    rustix::io::fcntl_setfd(borrowed, rustix::io::FdFlags::CLOEXEC)?;
    // SAFETY: the descriptor is open and this process now owns it.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

/// Whether an inherited descriptor is a listening socket.
fn accepts_connections(raw: i32) -> bool {
    let mut value: libc::c_int = 0;
    let mut length = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    // SAFETY: the option value and its length point at live locals of the
    // right type for `SO_ACCEPTCONN`.
    let result = unsafe {
        libc::getsockopt(
            raw,
            libc::SOL_SOCKET,
            libc::SO_ACCEPTCONN,
            std::ptr::addr_of_mut!(value).cast::<std::ffi::c_void>(),
            &mut length,
        )
    };
    result == 0 && value != 0
}

/// Accept connections until the process ends.
///
/// Each connection is one task. A refused peer gets one error frame and is
/// closed without reading anything. An accept failure is logged and retried.
///
/// # Errors
///
/// Never returns; the result type lets `main` use [`?`].
pub async fn serve<A, V>(
    listener: std_net::UnixListener,
    runner: Arc<Runner>,
    authorizer: Arc<A>,
    validator: Arc<V>,
    limits: Limits,
) -> io::Result<()>
where
    A: Authorizer<Peer = UnixStream> + ?Sized,
    V: Validator + ?Sized,
{
    let listener = UnixListener::from_std(listener)?;
    loop {
        match listener.accept().await {
            Ok((stream, _address)) => {
                let peer = match stream.peer_cred() {
                    Ok(credentials) => ConnectionPeer::Unix {
                        uid: credentials.uid(),
                    },
                    Err(error) => {
                        eprintln!(
                            "portuale-agent: refused a peer: cannot read its credentials: {error}"
                        );
                        let mut stream = stream;
                        let _ = write_one(&mut stream, &Response::Error(ProtocolError::NotAllowed))
                            .await;
                        continue;
                    }
                };
                if let Err(reason) = authorizer.authorize(&stream) {
                    eprintln!("portuale-agent: refused a peer: {reason}");
                    let mut stream = stream;
                    let _ =
                        write_one(&mut stream, &Response::Error(ProtocolError::NotAllowed)).await;
                    continue;
                }
                let runner = Arc::clone(&runner);
                let validator = Arc::clone(&validator);
                tokio::spawn(async move {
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

/// Serve one admitted connection: read requests, answer them, and push frames
/// for its views until the peer goes away.
///
/// Any byte-stream that can be split into a read half and a write half is
/// served, so the caller decides how the peer is admitted. `peer` is the
/// authenticated identity the transport observed, named in the audit line if
/// this connection starts a root shell.
pub(crate) async fn serve_connection<S, V>(
    stream: S,
    runner: Arc<Runner>,
    validator: Arc<V>,
    limits: Limits,
    peer: ConnectionPeer,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    V: Validator + ?Sized,
{
    let (mut reader, writer) = tokio::io::split(stream);
    let writer = Arc::new(AsyncMutex::new(writer));
    let views: Arc<Mutex<Vec<ViewId>>> = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let ticker = tokio::spawn(view_ticker(
        Arc::clone(&runner),
        Arc::clone(&writer),
        Arc::clone(&views),
        Arc::clone(&stop),
    ));
    let mut subscription: Option<tokio::task::JoinHandle<()>> = None;
    let mut attached: Option<ConnectedAttachment> = None;

    loop {
        let payload = match read_frame(&mut reader).await {
            Ok(payload) => payload,
            Err(_error) => break,
        };
        let request: Request = match decode_json(&payload) {
            Ok(request) => request,
            Err(_error) => {
                let error = Response::Error(ProtocolError::Invalid);
                if write_response(&writer, &error).await.is_err() {
                    break;
                }
                continue;
            }
        };
        // A subscription belongs to the connection, so it is started and
        // stopped here; a second live one is refused.
        let request = match request {
            Request::SubscribeEvents { job } => {
                if subscription
                    .as_ref()
                    .is_some_and(|forwarder| !forwarder.is_finished())
                {
                    if write_response(&writer, &invalid()).await.is_err() {
                        break;
                    }
                    continue;
                }
                let events = runner.subscribe(job);
                if write_response(&writer, &Response::SubscribeEvents)
                    .await
                    .is_err()
                {
                    break;
                }
                subscription = Some(tokio::spawn(forward_events(events, Arc::clone(&writer))));
                continue;
            }
            Request::UnsubscribeEvents => {
                let response = match subscription.take() {
                    Some(forwarder) => {
                        forwarder.abort();
                        Response::UnsubscribeEvents
                    }
                    None => invalid(),
                };
                if write_response(&writer, &response).await.is_err() {
                    break;
                }
                continue;
            }
            // An attachment belongs to the connection too: only this loop can
            // start the forwarder after the acknowledgement is written, and
            // answer the frames that name the connection's one attachment.
            Request::Attach { job } => {
                if attached
                    .as_ref()
                    .is_some_and(|live| !live.forwarder.is_finished())
                {
                    if write_response(&writer, &busy()).await.is_err() {
                        break;
                    }
                    continue;
                }
                if let Some(finished) = attached.take() {
                    let _ = finished.forwarder.await;
                }
                let runner = Arc::clone(&runner);
                let wanted = job.clone();
                let attached_job =
                    tokio::task::spawn_blocking(move || runner.attach(&wanted)).await;
                let attachment = match attached_job {
                    Ok(Ok(attachment)) => attachment,
                    Ok(Err(Error::AttachBusy(_))) => {
                        if write_response(&writer, &busy()).await.is_err() {
                            break;
                        }
                        continue;
                    }
                    Ok(Err(_)) | Err(_) => {
                        if write_response(&writer, &invalid()).await.is_err() {
                            break;
                        }
                        continue;
                    }
                };
                if attachment.is_attached() {
                    let response = Response::Attach {
                        rows: attachment.rows,
                        cols: attachment.cols,
                        screen: attachment.screen.clone(),
                    };
                    if write_response(&writer, &response).await.is_err() {
                        break;
                    }
                    let forwarder = tokio::spawn(forward_attach(attachment, Arc::clone(&writer)));
                    attached = Some(ConnectedAttachment { job, forwarder });
                } else {
                    // Not running: the attachment holds only the end state.
                    let mut attachment = attachment;
                    let response = match attachment.recv().await {
                        Some(AttachEvent::End(state)) => Response::AttachEnd { state },
                        _ => invalid(),
                    };
                    if write_response(&writer, &response).await.is_err() {
                        break;
                    }
                }
                continue;
            }
            Request::AttachInput { data } => {
                let job = attached
                    .as_ref()
                    .filter(|live| !live.forwarder.is_finished())
                    .map(|live| live.job.clone());
                let Some(job) = job else {
                    if write_response(&writer, &invalid()).await.is_err() {
                        break;
                    }
                    continue;
                };
                let Ok(bytes) = base64::decode(&data) else {
                    if write_response(&writer, &invalid()).await.is_err() {
                        break;
                    }
                    continue;
                };
                if bytes.len() > MAX_INPUT_BYTES {
                    if write_response(&writer, &invalid()).await.is_err() {
                        break;
                    }
                    continue;
                }
                let asked = job.clone();
                let runner = Arc::clone(&runner);
                let written =
                    tokio::task::spawn_blocking(move || runner.write_input(&asked, &bytes)).await;
                let response = match written {
                    Ok(Ok(())) => Response::Input { job },
                    _ => invalid(),
                };
                if write_response(&writer, &response).await.is_err() {
                    break;
                }
                continue;
            }
            Request::Detach => {
                let response = match attached.take() {
                    Some(live) => {
                        live.forwarder.abort();
                        let _ = live.forwarder.await;
                        Response::Detach
                    }
                    None => invalid(),
                };
                if write_response(&writer, &response).await.is_err() {
                    break;
                }
                continue;
            }
            other => other,
        };
        let runner = Arc::clone(&runner);
        let validator = Arc::clone(&validator);
        let views = Arc::clone(&views);
        let peer = peer.clone();
        let dispatched = tokio::task::spawn_blocking(move || {
            dispatch(
                request,
                &runner,
                validator.as_ref(),
                DispatchContext {
                    limits,
                    views: views.as_ref(),
                    peer: &peer,
                },
            )
        })
        .await;
        let Ok(responses) = dispatched else {
            break;
        };
        let mut failed = false;
        for response in responses {
            if write_response(&writer, &response).await.is_err() {
                failed = true;
                break;
            }
        }
        if failed {
            break;
        }
    }

    stop.store(true, Ordering::SeqCst);
    ticker.abort();
    let _ = ticker.await;
    if let Some(forwarder) = subscription.take() {
        forwarder.abort();
    }
    if let Some(live) = attached.take() {
        live.forwarder.abort();
        let _ = live.forwarder.await;
    }
    let ids: Vec<ViewId> = lock(&views).clone();
    if !ids.is_empty() {
        let runner = Arc::clone(&runner);
        let _ = tokio::task::spawn_blocking(move || {
            let registry = runner.views();
            for id in ids {
                let _ = registry.close(id);
            }
        })
        .await;
    }
}

/// Forward this connection's job events until the subscription ends.
///
/// The stream ends after a [`JobEvent::Lagged`] or a failed write; the
/// connection itself stays open.
async fn forward_events<W>(mut subscription: Subscription, writer: Arc<AsyncMutex<W>>)
where
    W: AsyncWrite + Unpin + Send + 'static,
{
    while let Some(event) = subscription.recv().await {
        if write_response(&writer, &Response::Event(event))
            .await
            .is_err()
        {
            return;
        }
    }
}

/// The job one connection is attached to, and the task that streams it.
struct ConnectedAttachment {
    job: JobId,
    forwarder: tokio::task::JoinHandle<()>,
}

/// Forward one attachment's raw output until the job ends or the client falls
/// behind.
///
/// A dropped stream stops the forwarding: the client is gone or too slow, and
/// the connection stays open for every other request.
async fn forward_attach<W>(mut attachment: Attachment, writer: Arc<AsyncMutex<W>>)
where
    W: AsyncWrite + Unpin + Send + 'static,
{
    while let Some(event) = attachment.recv().await {
        match event {
            AttachEvent::Data(bytes) => {
                let data = base64::encode(&bytes);
                if write_response(&writer, &Response::AttachData { data })
                    .await
                    .is_err()
                {
                    return;
                }
            }
            AttachEvent::End(state) => {
                let _ = write_response(&writer, &Response::AttachEnd { state }).await;
                return;
            }
            AttachEvent::Dropped => return,
        }
    }
}

/// Push any frame a view is due, once per [`VIEW_TICK`].
async fn view_ticker<W>(
    runner: Arc<Runner>,
    writer: Arc<AsyncMutex<W>>,
    views: Arc<Mutex<Vec<ViewId>>>,
    stop: Arc<AtomicBool>,
) where
    W: AsyncWrite + Unpin + Send + 'static,
{
    let mut interval = tokio::time::interval(VIEW_TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let ids = lock(&views).clone();
        if ids.is_empty() {
            continue;
        }
        let runner = Arc::clone(&runner);
        let produced = tokio::task::spawn_blocking(move || {
            let registry = runner.views();
            let now = now_ms();
            ids.into_iter()
                .filter_map(|id| registry.frame(id, now).ok().flatten())
                .collect::<Vec<ViewFrame>>()
        })
        .await;
        let Ok(frames) = produced else {
            continue;
        };
        for frame in frames {
            if write_response(&writer, &Response::ViewFrame(frame))
                .await
                .is_err()
            {
                return;
            }
        }
    }
}

/// Apply one request. Runs on a blocking thread because every arm touches the
/// job directory or a job's files.
/// The per-connection state one dispatched request may touch.
struct DispatchContext<'a> {
    limits: Limits,
    views: &'a Mutex<Vec<ViewId>>,
    /// The authenticated peer, named in the root-shell audit line.
    peer: &'a ConnectionPeer,
}

fn dispatch<V>(
    request: Request,
    runner: &Runner,
    validator: &V,
    connection: DispatchContext<'_>,
) -> Vec<Response>
where
    V: Validator + ?Sized,
{
    let DispatchContext {
        limits,
        views,
        peer,
    } = connection;
    match request {
        Request::Run(request) => {
            // The audit line is written only after the validator and the
            // runner both accepted the job, so a refused request leaves no
            // trace that it tried to start a shell.
            match validator.validate(&request) {
                Err(argument) => vec![Response::Error(ProtocolError::InvalidArg(argument))],
                Ok(()) => {
                    let root_shell = validator.is_root_shell(&request);
                    match runner.submit(request) {
                        Ok(info) => {
                            if root_shell {
                                eprintln!("portuale-agent: root shell started by {peer}");
                            }
                            vec![Response::Run { job: info.job }]
                        }
                        Err(_error) => vec![invalid()],
                    }
                }
            }
        }
        Request::List => match runner.list() {
            Ok(jobs) => vec![Response::List { jobs }],
            Err(_error) => vec![invalid()],
        },
        Request::Get { job } => match runner.get(&job) {
            Ok(job) => vec![Response::Get { job }],
            Err(_error) => vec![invalid()],
        },
        Request::Cancel { job } => match runner.cancel(&job) {
            Ok(()) => match runner.get(&job) {
                Ok(info) => vec![Response::Cancel {
                    job: info.job,
                    state: info.state,
                }],
                Err(_error) => vec![invalid()],
            },
            Err(_error) => vec![invalid()],
        },
        Request::Kill { job } => match runner.kill(&job) {
            Ok(()) => match runner.get(&job) {
                Ok(info) => vec![Response::Kill {
                    job: info.job,
                    state: info.state,
                }],
                Err(_error) => vec![invalid()],
            },
            Err(error @ Error::KillRefusedInMerge) => {
                vec![Response::Error(ProtocolError::Refused {
                    reason: error.to_string(),
                })]
            }
            Err(_error) => vec![invalid()],
        },
        Request::Input { job, data } => {
            if runner.is_attached(&job) {
                return vec![busy()];
            }
            let Ok(bytes) = base64::decode(&data) else {
                return vec![invalid()];
            };
            if bytes.len() > MAX_INPUT_BYTES {
                return vec![invalid()];
            }
            match runner.write_input(&job, &bytes) {
                Ok(()) => vec![Response::Input { job }],
                Err(_error) => vec![invalid()],
            }
        }
        Request::Answer { job, text } => {
            if runner.is_attached(&job) {
                return vec![busy()];
            }
            if text.len() > MAX_INPUT_BYTES - 1 {
                return vec![invalid()];
            }
            let mut bytes = text.into_bytes();
            bytes.push(b'\n');
            match runner.write_input(&job, &bytes) {
                Ok(()) => vec![Response::Answer { job }],
                Err(_error) => vec![invalid()],
            }
        }
        Request::Resize { job, rows, cols } => {
            if rows == 0 || rows > MAX_VIEW_ROWS || cols == 0 || cols > MAX_TERMINAL_COLS {
                return vec![invalid()];
            }
            match runner.resize(&job, rows, cols) {
                Ok(()) => vec![Response::Resize { job, rows, cols }],
                Err(_error) => vec![invalid()],
            }
        }
        // The connection loop starts and stops a subscription, because it owns
        // the forwarding task.
        Request::SubscribeEvents { .. } | Request::UnsubscribeEvents => vec![invalid()],
        // An attachment is handled in the connection loop for the same reason:
        // it owns the per-connection forwarder, and `attach_input` names no job
        // of its own.
        Request::Attach { .. } | Request::AttachInput { .. } | Request::Detach => vec![invalid()],
        Request::View(request) => open_view(runner, limits, views, request),
        Request::ViewMove(request) => move_view(runner, limits, views, request),
        Request::ViewRate(request) => {
            if request.max_fps > limits.max_fps || !owns(views, request.view) {
                return vec![invalid()];
            }
            match runner.views().set_rate(request.view, request.max_fps) {
                Ok(()) => vec![Response::ViewRate],
                Err(_error) => vec![invalid()],
            }
        }
        Request::ViewClose { view } => {
            if !owns(views, view) {
                return vec![invalid()];
            }
            match runner.views().close(view) {
                Ok(()) => {
                    lock(views).retain(|open| *open != view);
                    vec![Response::ViewClose]
                }
                Err(_error) => vec![invalid()],
            }
        }
        Request::Log(request) => match runner.log(&request) {
            Ok(response) => vec![Response::Log(response)],
            Err(_error) => vec![invalid()],
        },
    }
}

/// Open a view, send its identifier, and produce its complete first frame.
fn open_view(
    runner: &Runner,
    limits: Limits,
    views: &Mutex<Vec<ViewId>>,
    request: ViewRequest,
) -> Vec<Response> {
    if request.rows == 0 || request.rows > limits.max_rows || request.max_fps > limits.max_fps {
        return vec![invalid()];
    }
    if lock(views).len() >= limits.max_views {
        return vec![invalid()];
    }
    let registry = runner.views();
    let Ok(view) = registry.open(&request.job, request.anchor, request.rows, request.max_fps)
    else {
        return vec![invalid()];
    };
    match registry.force_frame(view, now_ms()) {
        Ok(frame) => {
            lock(views).push(view);
            let mut responses = vec![Response::View { view }];
            if let Some(frame) = frame {
                responses.push(Response::ViewFrame(frame));
            }
            responses
        }
        Err(_error) => {
            let _ = registry.close(view);
            vec![invalid()]
        }
    }
}

/// Move an open view and redraw it at once, whatever its rate.
fn move_view(
    runner: &Runner,
    limits: Limits,
    views: &Mutex<Vec<ViewId>>,
    request: portuale_agent_proto::ViewMoveRequest,
) -> Vec<Response> {
    if request.rows == 0 || request.rows > limits.max_rows || !owns(views, request.view) {
        return vec![invalid()];
    }
    let registry = runner.views();
    if registry
        .move_view(request.view, request.anchor, request.rows)
        .is_err()
    {
        return vec![invalid()];
    }
    let mut responses = vec![Response::ViewMove];
    match registry.force_frame(request.view, now_ms()) {
        Ok(Some(frame)) => responses.push(Response::ViewFrame(frame)),
        Ok(None) => {}
        Err(_error) => return vec![invalid()],
    }
    responses
}

/// Whether this connection opened `view`.
fn owns(views: &Mutex<Vec<ViewId>>, view: ViewId) -> bool {
    lock(views).contains(&view)
}

/// The one error a v0 client can act on: an unknown job or view, or a bad
/// request. `NotAllowed` is reserved for the argv allowlist S2 will add.
fn invalid() -> Response {
    Response::Error(ProtocolError::Invalid)
}

/// The job is already attached, so this connection may not write to it.
fn busy() -> Response {
    Response::Error(ProtocolError::Busy)
}

/// Serialise and write one response behind the connection's writer lock.
async fn write_response<W>(
    writer: &AsyncMutex<W>,
    response: &Response,
) -> std::result::Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    let payload = match encode_json(response) {
        Ok(payload) => payload,
        Err(_error) => return Ok(()),
    };
    let mut writer = writer.lock().await;
    write_frame(&mut *writer, &payload).await
}

/// Write one response to a stream that has no writer lock yet.
async fn write_one<W>(writer: &mut W, response: &Response) -> std::result::Result<(), FrameError>
where
    W: AsyncWrite + Unpin,
{
    let payload = match encode_json(response) {
        Ok(payload) => payload,
        Err(_error) => return Ok(()),
    };
    write_frame(writer, &payload).await
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Accepts every argv; this test serves a request, it does not check it.
    struct AcceptEveryArgv;

    impl Validator for AcceptEveryArgv {
        fn validate(
            &self,
            _request: &portuale_agent_proto::RunRequest,
        ) -> std::result::Result<(), portuale_agent_proto::InvalidArg> {
            Ok(())
        }
    }

    /// A jobs directory that is removed when the test ends.
    struct JobsDir {
        path: PathBuf,
    }

    impl JobsDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "portuale-agent-server-{}-{name}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for JobsDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    /// The selection step takes real descriptors, so the test never touches fd
    /// 3 or the process environment. Both arrival orders must name the same
    /// sockets.
    #[test]
    fn fd_names_decide_the_listener() {
        use std::os::fd::IntoRawFd;

        for tcp_first in [false, true] {
            let name = if tcp_first {
                "fd-names-tcp-first"
            } else {
                "fd-names-unix-first"
            };
            let dir = JobsDir::new(name);
            let unix_path = dir.path.join("inherited.sock");
            let unix = std_net::UnixListener::bind(&unix_path).unwrap();
            let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let tcp_port = tcp.local_addr().unwrap().port();
            let unix_entry = (unix.into_raw_fd(), Some("unix".to_owned()));
            let tcp_entry = (tcp.into_raw_fd(), Some("tcp".to_owned()));
            let entries = if tcp_first {
                vec![tcp_entry, unix_entry]
            } else {
                vec![unix_entry, tcp_entry]
            };

            let started = select_sockets(entries).unwrap();
            assert_eq!(
                started.listener.local_addr().unwrap().as_pathname(),
                Some(unix_path.as_path()),
                "{name}: the unix name selects the Unix listener"
            );
            let tcp = started.tcp.expect("the tcp name selects the TCP listener");
            assert_eq!(
                tcp.local_addr().unwrap().port(),
                tcp_port,
                "{name}: the tcp name selects the TCP listener"
            );
        }

        // A descriptor with no name is the Unix socket, for the single-fd unit.
        let dir = JobsDir::new("fd-names-unnamed");
        let unix_path = dir.path.join("unnamed.sock");
        let unix = std_net::UnixListener::bind(&unix_path).unwrap();
        let entries = vec![(unix.into_raw_fd(), None)];
        let started = select_sockets(entries).unwrap();
        assert_eq!(
            started.listener.local_addr().unwrap().as_pathname(),
            Some(unix_path.as_path())
        );
        assert!(started.tcp.is_none());
    }

    #[test]
    fn a_duplex_stream_is_served() {
        let jobs = JobsDir::new("duplex");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (server_end, mut client) = tokio::io::duplex(64 * 1024);
            let runner = Arc::new(Runner::new(&jobs.path).unwrap());
            let task = tokio::spawn(serve_connection(
                server_end,
                runner,
                Arc::new(AcceptEveryArgv),
                Limits::default(),
                ConnectionPeer::Unix { uid: 0 },
            ));

            let payload = encode_json(&Request::List).unwrap();
            write_frame(&mut client, &payload).await.unwrap();
            let reply = read_frame(&mut client).await.unwrap();
            match decode_json::<Response>(&reply).unwrap() {
                Response::List { jobs } => assert!(jobs.is_empty(), "{jobs:?}"),
                other => panic!("list returned {other:?}"),
            }

            drop(client);
            tokio::time::timeout(Duration::from_secs(10), task)
                .await
                .expect("the connection ended when the client went away")
                .expect("the connection task finished");
        });
    }
}
