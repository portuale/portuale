//! The socket server: `--socket`, socket activation, peer refusal, dispatch,
//! view frames and the per-connection caps.
//!
//! The in-process server is the library function with an injected authoriser,
//! so the refusal path can be exercised without a `ponte` group. The binary
//! tests start the real executable, which uses [`UnixPeerAuthorizer`]; they
//! pass the test user's gid as `--peer-group` because the host has no `ponte`
//! group.

use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use portuale_agent::Runner;
use portuale_agent::auth::{Authorizer, UnixPeerAuthorizer, Validator};
use portuale_agent::server::{self, Limits};
use portuale_agent_proto::{
    Anchor, InvalidArg, JobEvent, JobId, JobInfo, JobState, LogRequest, MAX_INPUT_BYTES,
    ProtocolError, Request, Response, RunRequest, ViewRequest, base64, decode_json, encode_json,
    read_frame, write_frame,
};
use tokio::net::UnixStream;

/// A scratch directory removed when the test ends.
struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "portuale-agent-socket-{}-{name}-{}",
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
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// An in-process agent on a fresh runtime, with an injected authoriser.
struct Agent {
    runtime: tokio::runtime::Runtime,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
    _dir: TestDir,
    socket: PathBuf,
    jobs: PathBuf,
    runner: Arc<Runner>,
}

impl Agent {
    fn start(authorizer: Arc<dyn Authorizer<Peer = UnixStream>>) -> Self {
        let dir = TestDir::new("in-process");
        let socket = dir.path().join("agent.sock");
        let jobs = dir.path().join("jobs");
        let listener = server::listener_at(&socket).unwrap();
        let runner = Arc::new(
            Runner::with_executable(jobs.clone(), env!("CARGO_BIN_EXE_portuale-agent")).unwrap(),
        );
        let runtime = runtime();
        let task = runtime.spawn(server::serve(
            listener,
            Arc::clone(&runner),
            authorizer,
            Arc::new(AcceptEveryArgv),
            Limits::default(),
        ));
        Self {
            runtime,
            task,
            _dir: dir,
            socket,
            jobs,
            runner,
        }
    }

    fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }
}

impl Drop for Agent {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Accepts every argv; these tests exercise the socket, not the allowlist.
struct AcceptEveryArgv;

impl Validator for AcceptEveryArgv {
    fn validate(&self, _request: &RunRequest) -> Result<(), InvalidArg> {
        Ok(())
    }
}

/// Admits every peer.
struct AllowAll;

impl Authorizer for AllowAll {
    type Peer = UnixStream;

    fn authorize(&self, _peer: &UnixStream) -> Result<(), String> {
        Ok(())
    }
}

/// Refuses every peer.
struct RefuseAll;

impl Authorizer for RefuseAll {
    type Peer = UnixStream;

    fn authorize(&self, _peer: &UnixStream) -> Result<(), String> {
        Err("not in the test group".to_owned())
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

/// This test process's primary gid, which the binary tests admit.
fn own_gid() -> u32 {
    // SAFETY: `getgid` only reads this process's credentials.
    unsafe { libc::getgid() }
}

/// This test process's user id, so a root-run test knows it is root.
fn own_uid() -> u32 {
    // SAFETY: `getuid` only reads this process's credentials.
    unsafe { libc::getuid() }
}

async fn connect(path: &Path) -> UnixStream {
    UnixStream::connect(path)
        .await
        .expect("connect to the agent")
}

async fn send(stream: &mut UnixStream, request: &Request) {
    let payload = encode_json(request).unwrap();
    write_frame(stream, &payload).await.unwrap();
}

async fn recv(stream: &mut UnixStream) -> Response {
    let payload = read_frame(stream).await.unwrap();
    decode_json(&payload).unwrap()
}

/// Read until a response that is not a pushed event, so a subscribed
/// connection's acknowledgements are still found.
async fn recv_answer(stream: &mut UnixStream) -> Response {
    loop {
        match tokio::time::timeout(Duration::from_secs(15), recv(stream)).await {
            Ok(Response::Event(_)) => {}
            Ok(response) => return response,
            Err(_) => panic!("no answer arrived"),
        }
    }
}

/// Read the next pushed event, failing rather than hanging.
async fn recv_event(stream: &mut UnixStream) -> JobEvent {
    match tokio::time::timeout(Duration::from_secs(15), recv(stream)).await {
        Ok(Response::Event(event)) => event,
        Ok(other) => panic!("expected an event, got {other:?}"),
        Err(_) => panic!("no event arrived"),
    }
}

/// Read the next frame that is not pushed terminal output.
async fn recv_serving(stream: &mut UnixStream) -> Response {
    loop {
        match tokio::time::timeout(Duration::from_secs(15), recv(stream)).await {
            Ok(Response::AttachData { .. } | Response::Event(_)) => {}
            Ok(response) => return response,
            Err(_) => panic!("no answer arrived"),
        }
    }
}

/// Read until the answer to a `cancel` sent on an attached connection. The
/// job may end first, so its `attach_end` can overtake the answer.
async fn recv_cancel(stream: &mut UnixStream) {
    loop {
        match recv_serving(stream).await {
            Response::AttachEnd { .. } => {}
            Response::Cancel { .. } => return,
            other => panic!("cancel returned {other:?}"),
        }
    }
}

/// Send `attach` and return the terminal it reports.
async fn attach(stream: &mut UnixStream, job: &JobId) -> (u16, u16, String) {
    send(stream, &Request::Attach { job: job.clone() }).await;
    match recv_serving(stream).await {
        Response::Attach { rows, cols, screen } => (rows, cols, screen),
        other => panic!("attach returned {other:?}"),
    }
}

/// Subscribe and wait for the acknowledgement.
async fn subscribe(stream: &mut UnixStream, job: Option<JobId>) {
    send(stream, &Request::SubscribeEvents { job }).await;
    match recv_answer(stream).await {
        Response::SubscribeEvents => {}
        other => panic!("subscribe returned {other:?}"),
    }
}

/// Send `run` and collect any event that overtakes its acknowledgement, so a
/// test that drains the stream afterwards does not lose one.
async fn run_collecting(
    stream: &mut UnixStream,
    request: &Request,
    events: &mut Vec<JobEvent>,
) -> JobId {
    send(stream, request).await;
    loop {
        match tokio::time::timeout(Duration::from_secs(15), recv(stream)).await {
            Ok(Response::Event(event)) => events.push(event),
            Ok(Response::Run { job }) => return job,
            Ok(other) => panic!("run returned {other:?}"),
            Err(_) => panic!("no answer to a run request"),
        }
    }
}

/// The next event, from a buffer collected earlier or from the stream.
async fn next_event(stream: &mut UnixStream, buffered: &mut Vec<JobEvent>) -> JobEvent {
    match buffered.pop() {
        Some(event) => event,
        None => recv_event(stream).await,
    }
}

fn sh(script: &str) -> Request {
    Request::Run(RunRequest {
        argv: vec!["/bin/sh".to_owned(), "-c".to_owned(), script.to_owned()],
        user_extra: None,
        cols: 160,
        rows: 48,
        env_allow: None,
    })
}

fn view(job: &JobId, anchor: Anchor, rows: u16, max_fps: u16) -> Request {
    Request::View(ViewRequest {
        job: job.clone(),
        anchor,
        rows,
        max_fps,
    })
}

async fn wait_done(client: &mut UnixStream, job: &JobId) -> JobInfo {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        send(client, &Request::Get { job: job.clone() }).await;
        match recv(client).await {
            Response::Get { job: info } => match info.state {
                JobState::Done | JobState::Failed | JobState::Cancelled => return info,
                JobState::Queued | JobState::Running | JobState::Orphaned => {}
            },
            other => panic!("expected the job record, got {other:?}"),
        }
        assert!(Instant::now() < deadline, "job {job} never finished");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn wait_running(client: &mut UnixStream, job: &JobId) -> JobInfo {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        send(client, &Request::Get { job: job.clone() }).await;
        match recv(client).await {
            Response::Get { job: info } => match info.state {
                JobState::Running => return info,
                JobState::Queued => {}
                other => panic!("job {job} reached {other:?} before it ran"),
            },
            other => panic!("expected the job record, got {other:?}"),
        }
        assert!(Instant::now() < deadline, "job {job} never ran");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A child process that is killed when it is dropped.
struct ChildGuard {
    child: Child,
}

impl ChildGuard {
    fn new(child: Child) -> Self {
        Self { child }
    }

    fn terminate(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Wait until something listens on `socket`, failing early if the child died.
fn wait_for_socket(socket: &Path, child: &mut ChildGuard) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if std::os::unix::net::UnixStream::connect(socket).is_ok() {
            return;
        }
        if let Some(status) = child.child.try_wait().unwrap() {
            panic!("the agent exited before listening: {status}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no listener on {} after 10 s", socket.display());
}

#[test]
fn the_binary_serves_run_list_get_view_and_log_over_socket_flag() {
    let dir = TestDir::new("binary-socket");
    let jobs = dir.path().join("jobs");
    let socket = dir.path().join("agent.sock");
    let prefix = dir.path().join("prefix");
    let mut child = ChildGuard::new(
        Command::new(env!("CARGO_BIN_EXE_portuale-agent"))
            .arg("--jobs-dir")
            .arg(&jobs)
            .arg("--socket")
            .arg(&socket)
            .arg("--peer-group")
            .arg(own_gid().to_string())
            .env("EPREFIX", &prefix)
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
    );
    wait_for_socket(&socket, &mut child);

    // The real binary enforces the allowlist, so run an allowed applet name
    // from its own `EPREFIX/usr/bin` (a harmless stand-in script).
    let qcheck = prefix.join("usr/bin/qcheck");
    fs::create_dir_all(qcheck.parent().unwrap()).unwrap();
    fs::write(&qcheck, "#!/bin/sh\nprintf 'hello agent\\n'; exit 0\n").unwrap();
    fs::set_permissions(&qcheck, fs::Permissions::from_mode(0o755)).unwrap();
    let job_request = Request::Run(RunRequest {
        argv: vec![qcheck.display().to_string(), "sys-apps/portage".to_owned()],
        user_extra: None,
        cols: 160,
        rows: 48,
        env_allow: None,
    });

    runtime().block_on(async {
        let mut client = connect(&socket).await;
        send(&mut client, &job_request).await;
        let job = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("run was refused: {other:?}"),
        };

        let info = wait_done(&mut client, &job).await;
        assert_eq!(info.state, JobState::Done, "{info:?}");

        send(&mut client, &Request::Get { job: job.clone() }).await;
        match recv(&mut client).await {
            Response::Get { job: info } => assert_eq!(info.state, JobState::Done),
            other => panic!("get returned {other:?}"),
        }

        send(&mut client, &Request::List).await;
        match recv(&mut client).await {
            Response::List { jobs } => {
                assert!(jobs.iter().any(|info| info.job == job), "{jobs:?}");
            }
            other => panic!("list returned {other:?}"),
        }

        send(&mut client, &view(&job, Anchor::Tail, 10, 0)).await;
        let view_id = match recv(&mut client).await {
            Response::View { view } => view,
            other => panic!("view returned {other:?}"),
        };
        let frame = match recv(&mut client).await {
            Response::ViewFrame(frame) => frame,
            other => panic!("no first frame: {other:?}"),
        };
        assert_eq!(frame.view, view_id);
        assert!(
            frame
                .lines
                .iter()
                .any(|(_, line)| line.text.contains("hello agent")),
            "{frame:?}"
        );

        send(
            &mut client,
            &Request::Log(LogRequest {
                job: job.clone(),
                from_byte: 0,
                len: 4096,
            }),
        )
        .await;
        let log = match recv(&mut client).await {
            Response::Log(log) => log,
            other => panic!("log returned {other:?}"),
        };
        assert!(log.total_bytes > 0);
        assert!(
            log.data
                .windows(b"hello agent".len())
                .any(|window| window == b"hello agent"),
            "{:?}",
            String::from_utf8_lossy(&log.data)
        );
    });

    child.terminate();
}

/// The agent is root on a real host; a rule file owned by the test user is not
/// root's, so startup refuses and names it.
#[test]
fn a_non_root_allowlist_file_refuses_to_start() {
    if own_uid() == 0 {
        eprintln!("running as root; a rule file owned by another user cannot be made here");
        return;
    }
    let dir = TestDir::new("allowlist-owner");
    let file = dir.path().join("allowlist");
    fs::write(&file, "qcheck\n").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_portuale-agent"))
        .arg("--allowlist")
        .arg(&file)
        .arg("--jobs-dir")
        .arg(dir.path().join("jobs"))
        .arg("--socket")
        .arg(dir.path().join("agent.sock"))
        .arg("--peer-group")
        .arg(own_gid().to_string())
        .env("EPREFIX", dir.path().join("prefix"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(&file.display().to_string()),
        "the error must name the file: {stderr}"
    );
}

#[test]
fn the_binary_takes_an_inherited_listening_socket() {
    let dir = TestDir::new("activation");
    let jobs = dir.path().join("jobs");
    let socket = dir.path().join("activated.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let fd = listener.as_raw_fd();
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg("LISTEN_PID=$$ exec \"$AGENT_BIN\" --jobs-dir \"$AGENT_JOBS\" --peer-group \"$AGENT_GID\"")
        .env("LISTEN_FDS", "1")
        .env_remove("LISTEN_PID")
        .env("AGENT_BIN", env!("CARGO_BIN_EXE_portuale-agent"))
        .env("AGENT_JOBS", &jobs)
        .env("AGENT_GID", own_gid().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());
    // SAFETY: the closure runs in the forked child before `exec`; it only
    // duplicates an inherited descriptor and clears its close-on-exec bit.
    unsafe {
        command.pre_exec(move || {
            if fd != 3 && libc::dup2(fd, 3) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::fcntl(3, libc::F_SETFD, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = ChildGuard::new(command.spawn().unwrap());
    drop(listener);
    wait_for_socket(&socket, &mut child);

    runtime().block_on(async {
        let mut client = connect(&socket).await;
        send(&mut client, &Request::List).await;
        match recv(&mut client).await {
            Response::List { jobs } => assert!(jobs.is_empty(), "{jobs:?}"),
            other => panic!("list returned {other:?}"),
        }
    });

    child.terminate();
}

#[test]
fn garbage_json_gets_an_error_and_the_agent_keeps_serving() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        write_frame(&mut client, b"this is not a request")
            .await
            .unwrap();
        match recv(&mut client).await {
            Response::Error(ProtocolError::Invalid) => {}
            other => panic!("garbage got {other:?}"),
        }

        // The frame was consumed whole, so the same connection stays usable.
        send(&mut client, &Request::List).await;
        assert!(matches!(recv(&mut client).await, Response::List { .. }));

        // And an independent client is served.
        let mut second = connect(&agent.socket).await;
        send(&mut second, &Request::List).await;
        assert!(matches!(recv(&mut second).await, Response::List { .. }));
    });
}

#[test]
fn kill_refusal_reaches_the_client() {
    let agent = Agent::start(Arc::new(AllowAll));
    let ready = agent._dir.path().join("ready");
    let script = format!(
        "eval \"exec 3>&$PORTUALE_EVENT_FD\"\n\
         printf '%s\\n' '{{\"ev\":\"merge_start\",\"cpv\":\"dev-libs/fixture-1\"}}' >&3\n\
         echo ready > \"{}\"\n\
         sleep 60\n",
        ready.display()
    );
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        send(&mut client, &sh(&script)).await;
        let job = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("run was refused: {other:?}"),
        };
        wait_running(&mut client, &job).await;
        // The event reader parses the merge boundary on its own thread.
        tokio::time::sleep(Duration::from_millis(300)).await;

        send(&mut client, &Request::Kill { job: job.clone() }).await;
        let response = recv(&mut client).await;
        match &response {
            Response::Error(ProtocolError::Refused { reason }) => {
                assert_eq!(reason, "job is merging a package; use cancel");
            }
            other => panic!("kill during a merge got {other:?}"),
        }
        let payload = encode_json(&response).unwrap();
        let value: serde_json::Value = serde_json::from_slice(&payload).unwrap();
        assert_eq!(value["result"], "error");
        assert_eq!(value["error"], "refused");
        assert_eq!(value["reason"], "job is merging a package; use cancel");

        // The refusal killed nothing and the connection keeps serving.
        send(&mut client, &Request::Get { job: job.clone() }).await;
        match recv(&mut client).await {
            Response::Get { job: info } => assert_eq!(info.state, JobState::Running),
            other => panic!("get after the refusal returned {other:?}"),
        }

        // Cancel is still the way to stop a merging job.
        send(&mut client, &Request::Cancel { job: job.clone() }).await;
        assert!(matches!(recv(&mut client).await, Response::Cancel { .. }));
    });
}

#[test]
fn a_refused_peer_gets_one_error_frame_and_no_job() {
    let agent = Agent::start(Arc::new(RefuseAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        match recv(&mut client).await {
            Response::Error(ProtocolError::NotAllowed) => {}
            other => panic!("the refused peer got {other:?}"),
        }
        // The connection is closed without reading a request.
        assert!(read_frame(&mut client).await.is_err());
    });
    assert_eq!(fs::read_dir(&agent.jobs).unwrap().count(), 0);
}

#[test]
fn the_rows_rate_and_view_caps_are_enforced() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        send(&mut client, &sh("printf 'cap\\n'; exit 0")).await;
        let job = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("run was refused: {other:?}"),
        };
        assert_eq!(wait_done(&mut client, &job).await.state, JobState::Done);

        send(&mut client, &view(&job, Anchor::Tail, 0, 0)).await;
        assert!(matches!(
            recv(&mut client).await,
            Response::Error(ProtocolError::Invalid)
        ));
        send(&mut client, &view(&job, Anchor::Tail, 201, 0)).await;
        assert!(matches!(
            recv(&mut client).await,
            Response::Error(ProtocolError::Invalid)
        ));
        send(&mut client, &view(&job, Anchor::Tail, 10, 61)).await;
        assert!(matches!(
            recv(&mut client).await,
            Response::Error(ProtocolError::Invalid)
        ));

        let mut first = None;
        for _ in 0..16 {
            send(&mut client, &view(&job, Anchor::Tail, 5, 0)).await;
            let view = match recv(&mut client).await {
                Response::View { view } => view,
                other => panic!("view returned {other:?}"),
            };
            assert!(matches!(recv(&mut client).await, Response::ViewFrame(_)));
            first.get_or_insert(view);
        }
        send(&mut client, &view(&job, Anchor::Tail, 5, 0)).await;
        assert!(matches!(
            recv(&mut client).await,
            Response::Error(ProtocolError::Invalid)
        ));

        // The per-view caps are checked on move and rate too.
        let view = first.unwrap();
        send(
            &mut client,
            &Request::ViewRate(portuale_agent_proto::ViewRateRequest { view, max_fps: 61 }),
        )
        .await;
        assert!(matches!(
            recv(&mut client).await,
            Response::Error(ProtocolError::Invalid)
        ));
        send(
            &mut client,
            &Request::ViewMove(portuale_agent_proto::ViewMoveRequest {
                view,
                anchor: Anchor::Line(0),
                rows: 201,
            }),
        )
        .await;
        assert!(matches!(
            recv(&mut client).await,
            Response::Error(ProtocolError::Invalid)
        ));
    });
}

#[test]
fn the_unix_authoriser_admits_root_and_the_ponte_gid() {
    runtime().block_on(async {
        let (peer, _other) = UnixStream::pair().unwrap();
        let gid = own_gid();
        assert!(
            UnixPeerAuthorizer::new(&gid.to_string())
                .authorize(&peer)
                .is_ok(),
            "the peer's own effective gid must be admitted"
        );
        if own_uid() != 0 {
            // A non-root peer with another effective gid is still refused.
            assert!(
                UnixPeerAuthorizer::new(&gid.wrapping_add(1).to_string())
                    .authorize(&peer)
                    .is_err()
            );
            let missing = UnixPeerAuthorizer::new("portuale-agent-no-such-group");
            assert!(
                missing.authorize(&peer).is_err(),
                "without a ponte group only root may connect"
            );
        }
    });

    // A real root peer over a socket, when `sudo -n` is available: SO_PEERCRED
    // must report uid 0, which the authorizer has to admit whatever its group.
    let dir = TestDir::new("root-peer");
    let path = dir.path().join("root.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let executable = std::env::current_exe().unwrap();
    let mut child = match Command::new("sudo")
        .arg("-n")
        .arg("env")
        .arg(format!("PORTUALE_AGENT_ROOT_PEER={}", path.display()))
        .arg(&executable)
        .arg("--exact")
        .arg("root_peer_connect_helper")
        .arg("--ignored")
        .arg("--nocapture")
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            eprintln!("cannot start sudo ({error}); the root-peer probe was skipped");
            return;
        }
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(error) => panic!("accept failed: {error}"),
        }
        if let Ok(Some(status)) = child.try_wait() {
            eprintln!("the root probe helper exited with {status}; probe skipped");
            return;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            eprintln!("the root probe timed out; probe skipped");
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    stream.set_nonblocking(true).unwrap();
    // `from_std` registers the stream with a reactor, so it needs a runtime.
    let peer = runtime()
        .block_on(async { UnixStream::from_std(stream) })
        .unwrap();
    let authorizer = UnixPeerAuthorizer::new(&own_gid().wrapping_add(1).to_string());
    assert!(
        authorizer.authorize(&peer).is_ok(),
        "root must be admitted whatever its effective gid"
    );
    drop(peer);
    let _ = child.wait();
}

/// The root side of [`the_unix_authoriser_admits_root_and_the_ponte_gid`],
/// started with `sudo -n`; outside that probe it does nothing.
#[test]
#[ignore = "helper for the root-peer probe"]
fn root_peer_connect_helper() {
    let Some(path) = std::env::var_os("PORTUALE_AGENT_ROOT_PEER") else {
        eprintln!("no PORTUALE_AGENT_ROOT_PEER; the helper was not run by the probe");
        return;
    };
    let stream = std::os::unix::net::UnixStream::connect(path).expect("connect to the probe");
    std::thread::sleep(Duration::from_millis(300));
    drop(stream);
}

/// A job that stays up long enough to be typed into and resized, but ends on
/// its own so a failed assertion cannot leave the agent waiting for it.
fn busy(ticks: u32) -> Request {
    sh(&format!(
        "i=0; while [ $i -lt {ticks} ]; do i=$((i+1)); sleep 0.01; done"
    ))
}

#[test]
fn answer_is_read_by_a_prompting_job() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        send(&mut client, &sh("read -r x; echo got:$x")).await;
        let job = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("run was refused: {other:?}"),
        };
        wait_running(&mut client, &job).await;

        send(
            &mut client,
            &Request::Answer {
                job: job.clone(),
                text: "yes".into(),
            },
        )
        .await;
        match recv(&mut client).await {
            Response::Answer { job: answered } => assert_eq!(answered, job),
            other => panic!("answer got {other:?}"),
        }

        let info = wait_done(&mut client, &job).await;
        assert_eq!(info.state, JobState::Done, "{info:?}");
        let raw = fs::read(
            agent
                .jobs
                .join(job.as_str())
                .join(portuale_agent::meta::PTY_FILE),
        )
        .unwrap();
        let raw = String::from_utf8(raw).unwrap();
        assert!(raw.contains("got:yes"), "{raw:?}");
    });
}

#[test]
fn input_over_limit_is_invalid() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        send(&mut client, &sh("cat > /dev/null")).await;
        let job = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("run was refused: {other:?}"),
        };
        wait_running(&mut client, &job).await;

        let exact = "a\n".repeat(MAX_INPUT_BYTES / 2).into_bytes();
        assert_eq!(exact.len(), MAX_INPUT_BYTES);
        let mut over = exact.clone();
        over.push(b'a');

        send(
            &mut client,
            &Request::Input {
                job: job.clone(),
                data: base64::encode(&over),
            },
        )
        .await;
        assert!(matches!(
            recv(&mut client).await,
            Response::Error(ProtocolError::Invalid)
        ));

        // Bad base64 is malformed on its own.
        send(
            &mut client,
            &Request::Input {
                job: job.clone(),
                data: "Zg=".into(),
            },
        )
        .await;
        assert!(matches!(
            recv(&mut client).await,
            Response::Error(ProtocolError::Invalid)
        ));

        send(
            &mut client,
            &Request::Input {
                job: job.clone(),
                data: base64::encode(&exact),
            },
        )
        .await;
        match recv(&mut client).await {
            Response::Input { job: typed } => assert_eq!(typed, job),
            other => panic!("input at the limit got {other:?}"),
        }

        send(&mut client, &Request::Cancel { job: job.clone() }).await;
        assert!(matches!(recv(&mut client).await, Response::Cancel { .. }));
        wait_done(&mut client, &job).await;
    });
}

#[test]
fn resize_zero_is_invalid() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        send(&mut client, &busy(300)).await;
        let job = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("run was refused: {other:?}"),
        };
        wait_running(&mut client, &job).await;

        for (rows, cols) in [(0, 0), (0, 24), (24, 0), (201, 24), (24, 501)] {
            send(
                &mut client,
                &Request::Resize {
                    job: job.clone(),
                    rows,
                    cols,
                },
            )
            .await;
            assert!(
                matches!(
                    recv(&mut client).await,
                    Response::Error(ProtocolError::Invalid)
                ),
                "resize to {rows}x{cols} was accepted"
            );
        }

        // The last legal size on each axis is accepted.
        send(
            &mut client,
            &Request::Resize {
                job: job.clone(),
                rows: 200,
                cols: 500,
            },
        )
        .await;
        match recv(&mut client).await {
            Response::Resize { job: resized, .. } => assert_eq!(resized, job),
            other => panic!("the limit resize got {other:?}"),
        }

        send(&mut client, &Request::Cancel { job: job.clone() }).await;
        assert!(matches!(recv(&mut client).await, Response::Cancel { .. }));
        wait_done(&mut client, &job).await;
    });
}

#[test]
fn resize_from_another_connection_is_allowed() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut first = connect(&agent.socket).await;
        send(&mut first, &busy(300)).await;
        let job = match recv(&mut first).await {
            Response::Run { job } => job,
            other => panic!("run was refused: {other:?}"),
        };
        wait_running(&mut first, &job).await;

        // A job outlives the connection that started it, so any authenticated
        // client may resize it.
        let mut second = connect(&agent.socket).await;
        send(
            &mut second,
            &Request::Resize {
                job: job.clone(),
                rows: 30,
                cols: 100,
            },
        )
        .await;
        match recv(&mut second).await {
            Response::Resize {
                job: resized,
                rows,
                cols,
            } => {
                assert_eq!(resized, job);
                assert_eq!((rows, cols), (30, 100));
            }
            other => panic!("the second connection got {other:?}"),
        }

        send(&mut first, &Request::Cancel { job: job.clone() }).await;
        assert!(matches!(recv(&mut first).await, Response::Cancel { .. }));
        wait_done(&mut first, &job).await;
    });
}

#[test]
fn unsubscribe_stops_events() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        subscribe(&mut client, None).await;
        send(&mut client, &Request::UnsubscribeEvents).await;
        match recv(&mut client).await {
            Response::UnsubscribeEvents => {}
            other => panic!("unsubscribe returned {other:?}"),
        }

        // A job started after the unsubscribe produces no event frame.
        send(&mut client, &sh("printf 'after\\n'; exit 0")).await;
        match recv(&mut client).await {
            Response::Run { .. } => {}
            other => panic!("run returned {other:?}"),
        }
        match tokio::time::timeout(Duration::from_millis(500), recv(&mut client)).await {
            Err(_) => {}
            Ok(Response::Event(event)) => {
                panic!("an unsubscribed connection got {event:?}")
            }
            Ok(other) => panic!("the connection sent {other:?}"),
        }
    });
}

#[test]
fn a_second_subscription_on_one_connection_is_invalid() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        subscribe(&mut client, None).await;
        send(&mut client, &Request::SubscribeEvents { job: None }).await;
        assert!(matches!(
            recv(&mut client).await,
            Response::Error(ProtocolError::Invalid)
        ));
        // The first subscription is still the connection's one.
        send(&mut client, &Request::List).await;
        assert!(matches!(recv(&mut client).await, Response::List { .. }));
    });
}

#[test]
fn filtered_subscription_sees_only_its_job() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        send(&mut client, &busy(300)).await;
        let first = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("run was refused: {other:?}"),
        };
        wait_running(&mut client, &first).await;

        subscribe(&mut client, Some(first.clone())).await;
        // The second job is queued behind the first, so its `queued` event is
        // published now and must not reach this subscription.
        let mut buffered = Vec::new();
        let second = run_collecting(&mut client, &sh("printf 'second\\n'"), &mut buffered).await;

        loop {
            match next_event(&mut client, &mut buffered).await {
                JobEvent::State {
                    job: reported,
                    state,
                } => {
                    assert_eq!(
                        reported, first,
                        "job {second}'s event leaked through the filter"
                    );
                    if state == JobState::Done {
                        break;
                    }
                }
                JobEvent::Raw { .. } => {}
                JobEvent::Lagged => panic!("the subscription lagged"),
            }
        }
    });
}

#[test]
fn unfiltered_subscription_sees_every_job() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        subscribe(&mut client, None).await;

        let mut buffered = Vec::new();
        let first = run_collecting(&mut client, &sh("printf 'one\\n'"), &mut buffered).await;
        let second = run_collecting(&mut client, &sh("printf 'two\\n'"), &mut buffered).await;
        let jobs = [first, second];

        let mut done = std::collections::HashSet::new();
        while done.len() < jobs.len() {
            match next_event(&mut client, &mut buffered).await {
                JobEvent::State { job, state } => {
                    assert!(jobs.contains(&job), "an unknown job appeared: {job}");
                    if state == JobState::Done {
                        done.insert(job);
                    }
                }
                JobEvent::Raw { .. } => {}
                JobEvent::Lagged => panic!("the subscription lagged"),
            }
        }
        assert_eq!(done.len(), jobs.len());
    });
}

#[test]
fn second_attach_is_busy() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut first = connect(&agent.socket).await;
        send(&mut first, &sh("sleep 60")).await;
        let job = match recv(&mut first).await {
            Response::Run { job } => job,
            other => panic!("run returned {other:?}"),
        };
        wait_running(&mut first, &job).await;
        let (rows, cols, _screen) = attach(&mut first, &job).await;
        assert_eq!((rows, cols), (48, 160));

        let mut second = connect(&agent.socket).await;
        send(&mut second, &Request::Attach { job: job.clone() }).await;
        assert!(
            matches!(
                recv(&mut second).await,
                Response::Error(ProtocolError::Busy)
            ),
            "a second attachment was accepted"
        );

        // The first attachment is untouched and its connection keeps serving.
        send(&mut first, &Request::Get { job: job.clone() }).await;
        match recv_serving(&mut first).await {
            Response::Get { job: info } => assert_eq!(info.state, JobState::Running),
            other => panic!("get on the attached connection returned {other:?}"),
        }

        send(&mut first, &Request::Cancel { job }).await;
        recv_cancel(&mut first).await;
    });
}

#[test]
fn input_while_attached_is_busy() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut owner = connect(&agent.socket).await;
        send(&mut owner, &sh("sleep 60")).await;
        let job = match recv(&mut owner).await {
            Response::Run { job } => job,
            other => panic!("run returned {other:?}"),
        };
        wait_running(&mut owner, &job).await;
        attach(&mut owner, &job).await;

        let mut other = connect(&agent.socket).await;
        send(
            &mut other,
            &Request::Input {
                job: job.clone(),
                data: base64::encode(b"hi\n"),
            },
        )
        .await;
        assert!(
            matches!(recv(&mut other).await, Response::Error(ProtocolError::Busy)),
            "input was accepted while the job was attached"
        );
        send(
            &mut other,
            &Request::Answer {
                job: job.clone(),
                text: "yes".to_owned(),
            },
        )
        .await;
        assert!(
            matches!(recv(&mut other).await, Response::Error(ProtocolError::Busy)),
            "an answer was accepted while the job was attached"
        );

        // The attachment's own input is the way to type now.
        send(
            &mut owner,
            &Request::AttachInput {
                data: base64::encode(b"hi\n"),
            },
        )
        .await;
        match recv_serving(&mut owner).await {
            Response::Input { job: acked } => assert_eq!(acked, job),
            other => panic!("attach_input returned {other:?}"),
        }

        send(&mut owner, &Request::Cancel { job }).await;
        recv_cancel(&mut owner).await;
    });
}

#[test]
fn resize_while_attached_is_allowed() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut owner = connect(&agent.socket).await;
        send(&mut owner, &sh("sleep 60")).await;
        let job = match recv(&mut owner).await {
            Response::Run { job } => job,
            other => panic!("run returned {other:?}"),
        };
        wait_running(&mut owner, &job).await;
        attach(&mut owner, &job).await;

        // A resize is not a keystroke, so any admitted connection may send it.
        let mut other = connect(&agent.socket).await;
        send(
            &mut other,
            &Request::Resize {
                job: job.clone(),
                rows: 30,
                cols: 100,
            },
        )
        .await;
        match recv(&mut other).await {
            Response::Resize {
                job: resized,
                rows,
                cols,
            } => {
                assert_eq!(resized, job);
                assert_eq!((rows, cols), (30, 100));
            }
            other => panic!("resize while attached returned {other:?}"),
        }

        send(&mut owner, &Request::Cancel { job }).await;
        recv_cancel(&mut owner).await;
    });
}

#[test]
fn attach_streams_output_and_accepts_input() {
    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut client = connect(&agent.socket).await;
        send(
            &mut client,
            &Request::Run(RunRequest {
                argv: vec!["/bin/cat".to_owned()],
                user_extra: None,
                cols: 80,
                rows: 24,
                env_allow: None,
            }),
        )
        .await;
        let job = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("run returned {other:?}"),
        };
        wait_running(&mut client, &job).await;
        let (rows, cols, _screen) = attach(&mut client, &job).await;
        assert_eq!((rows, cols), (24, 80));

        send(
            &mut client,
            &Request::AttachInput {
                data: base64::encode(b"hi\n"),
            },
        )
        .await;

        // The keystroke is acknowledged, and the terminal streams it back
        // (cat echoes its input through the PTY).
        let mut streamed = Vec::new();
        let mut acked = false;
        let mut ended = None;
        let deadline = Instant::now() + Duration::from_secs(15);
        while ended.is_none() {
            assert!(
                Instant::now() < deadline,
                "no attachment stream after the input grant"
            );
            match tokio::time::timeout(Duration::from_secs(2), recv(&mut client)).await {
                Ok(Response::Input { job: input }) => {
                    assert_eq!(input, job);
                    acked = true;
                }
                Ok(Response::AttachData { data }) => {
                    streamed.extend(base64::decode(&data).unwrap());
                }
                Ok(Response::AttachEnd { state }) => ended = Some(state),
                Ok(other) => panic!("attach stream returned {other:?}"),
                Err(_) => panic!("no attachment frame arrived"),
            }
            if acked && streamed.windows(b"hi".len()).any(|window| window == b"hi") {
                break;
            }
        }
        assert!(acked, "attach_input was not acknowledged");
        assert!(
            streamed.windows(b"hi".len()).any(|window| window == b"hi"),
            "the attachment saw {:?}",
            String::from_utf8_lossy(&streamed)
        );

        send(&mut client, &Request::Cancel { job }).await;
        let mut cancelled = false;
        let deadline = Instant::now() + Duration::from_secs(15);
        while ended.is_none() || !cancelled {
            assert!(
                Instant::now() < deadline,
                "the attachment never ended after the cancel"
            );
            match tokio::time::timeout(Duration::from_secs(2), recv(&mut client)).await {
                Ok(Response::Cancel { .. }) => cancelled = true,
                Ok(Response::AttachData { .. }) => {}
                Ok(Response::AttachEnd { state }) => ended = Some(state),
                Ok(other) => panic!("attach stream returned {other:?}"),
                Err(_) => panic!("no answer arrived"),
            }
        }
        assert_eq!(ended, Some(JobState::Cancelled));
    });
}

/// The root shell waits behind a running job like any other job: the flag
/// admits one fixed argv, it does not open a second queue.
#[test]
fn root_shell_queues_like_any_job() {
    let dir = TestDir::new("root-shell-queue");
    let jobs = dir.path().join("jobs");
    let socket = dir.path().join("agent.sock");
    let prefix = dir.path().join("prefix");
    let mut child = ChildGuard::new(
        Command::new(env!("CARGO_BIN_EXE_portuale-agent"))
            .arg("--jobs-dir")
            .arg(&jobs)
            .arg("--socket")
            .arg(&socket)
            .arg("--peer-group")
            .arg(own_gid().to_string())
            .arg("--allow-root-shell")
            .env("EPREFIX", &prefix)
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
    );
    wait_for_socket(&socket, &mut child);

    // A stand-in allowed applet runs long enough for the shell to queue.
    let first = prefix.join("usr/bin/qcheck");
    fs::create_dir_all(first.parent().unwrap()).unwrap();
    fs::write(&first, "#!/bin/sh\nprintf 'first job\\n'; exec sleep 30\n").unwrap();
    fs::set_permissions(&first, fs::Permissions::from_mode(0o755)).unwrap();
    // The root shell is `<EPREFIX>/bin/bash`, not the bin directory's bash.
    let shell = prefix.join("bin/bash");
    fs::create_dir_all(shell.parent().unwrap()).unwrap();
    fs::write(&shell, "#!/bin/sh\nprintf 'root shell\\n'; exit 0\n").unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();

    runtime().block_on(async {
        let mut client = connect(&socket).await;
        send(
            &mut client,
            &Request::Run(RunRequest {
                argv: vec![first.display().to_string(), "sys-apps/portage".to_owned()],
                user_extra: None,
                cols: 160,
                rows: 48,
                env_allow: None,
            }),
        )
        .await;
        let running = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("the first run was refused: {other:?}"),
        };
        wait_running(&mut client, &running).await;

        send(
            &mut client,
            &Request::Run(RunRequest {
                argv: vec![shell.display().to_string(), "-l".to_owned()],
                user_extra: None,
                cols: 160,
                rows: 48,
                env_allow: None,
            }),
        )
        .await;
        let queued = match recv(&mut client).await {
            Response::Run { job } => job,
            other => panic!("the root shell was refused: {other:?}"),
        };
        send(
            &mut client,
            &Request::Get {
                job: queued.clone(),
            },
        )
        .await;
        match recv(&mut client).await {
            Response::Get { job: info } => assert_eq!(info.state, JobState::Queued, "{info:?}"),
            other => panic!("get returned {other:?}"),
        }

        send(
            &mut client,
            &Request::Cancel {
                job: running.clone(),
            },
        )
        .await;
        assert!(matches!(recv(&mut client).await, Response::Cancel { .. }));
        assert_eq!(
            wait_done(&mut client, &running).await.state,
            JobState::Cancelled
        );
        let info = wait_done(&mut client, &queued).await;
        assert_eq!(info.state, JobState::Done, "{info:?}");
    });

    child.terminate();
}

/// Read the job's raw terminal output until it holds `needle`, so a test that
/// checks the initial attachment screen waits for the program to print first.
async fn wait_log_contains(stream: &mut UnixStream, job: &JobId, needle: &str) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        send(
            stream,
            &Request::Log(LogRequest {
                job: job.clone(),
                from_byte: 0,
                len: 64 * 1024,
            }),
        )
        .await;
        match recv(stream).await {
            Response::Log(log) => {
                if log
                    .data
                    .windows(needle.len())
                    .any(|window| window == needle.as_bytes())
                {
                    return;
                }
            }
            other => panic!("log returned {other:?}"),
        }
        assert!(
            Instant::now() < deadline,
            "the job never printed {needle:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A root shell accepted over the Unix socket leaves one audit line naming the
/// peer's uid on stderr.
#[test]
fn root_shell_start_is_logged_with_the_peer() {
    let dir = TestDir::new("root-shell-audit");
    let jobs = dir.path().join("jobs");
    let socket = dir.path().join("agent.sock");
    let prefix = dir.path().join("prefix");
    let shell = prefix.join("bin/bash");
    fs::create_dir_all(shell.parent().unwrap()).unwrap();
    fs::write(&shell, "#!/bin/sh\nprintf 'root shell ran\\n'; exit 0\n").unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();

    let mut command = Command::new(env!("CARGO_BIN_EXE_portuale-agent"));
    command
        .arg("--jobs-dir")
        .arg(&jobs)
        .arg("--socket")
        .arg(&socket)
        .arg("--peer-group")
        .arg(own_gid().to_string())
        .arg("--allow-root-shell")
        .env("EPREFIX", &prefix)
        .stdin(Stdio::null())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped());
    let mut child = ChildGuard::new(command.spawn().unwrap());
    let stderr = child.child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut stderr = stderr;
        let mut text = String::new();
        std::io::Read::read_to_string(&mut stderr, &mut text).expect("read the agent's stderr");
        text
    });
    wait_for_socket(&socket, &mut child);

    runtime().block_on(async {
        let mut client = connect(&socket).await;
        send(
            &mut client,
            &Request::Run(RunRequest {
                argv: vec![shell.display().to_string(), "-l".to_owned()],
                user_extra: None,
                cols: 160,
                rows: 48,
                env_allow: None,
            }),
        )
        .await;
        match recv(&mut client).await {
            Response::Run { job } => {
                assert_eq!(wait_done(&mut client, &job).await.state, JobState::Done);
            }
            other => panic!("the root shell was refused: {other:?}"),
        }
    });

    child.terminate();
    let text = reader.join().expect("the stderr reader finished");
    // SAFETY: `geteuid` takes no arguments and always succeeds.
    let uid = unsafe { libc::geteuid() };
    let line = format!("portuale-agent: root shell started by {uid}");
    assert_eq!(
        text.lines().filter(|written| *written == line).count(),
        1,
        "exactly one audit line {line:?} on stderr: {text:?}"
    );
}

/// Closing the connection of an attached shell leaves the shell running, and a
/// new connection may attach to it and see its screen again.
#[test]
fn reattach_to_a_running_shell() {
    let dir = TestDir::new("reattach");
    let prompt = "stand-in-prompt>";
    let shell = dir.path().join("bash");
    fs::write(
        &shell,
        "#!/bin/sh\nprintf 'stand-in-prompt> '\nexec /bin/cat\n",
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();

    let agent = Agent::start(Arc::new(AllowAll));
    agent.block_on(async {
        let mut owner = connect(&agent.socket).await;
        send(
            &mut owner,
            &Request::Run(RunRequest {
                argv: vec![shell.display().to_string(), "-l".to_owned()],
                user_extra: None,
                cols: 160,
                rows: 48,
                env_allow: None,
            }),
        )
        .await;
        let job = match recv(&mut owner).await {
            Response::Run { job } => job,
            other => panic!("the shell was refused: {other:?}"),
        };
        wait_running(&mut owner, &job).await;
        wait_log_contains(&mut owner, &job, prompt).await;

        let (_, _, screen) = attach(&mut owner, &job).await;
        assert!(screen.contains(prompt), "first screen: {screen:?}");

        // Closing the connection detaches; the job keeps running.
        drop(owner);
        let deadline = Instant::now() + Duration::from_secs(15);
        while agent.runner.is_attached(&job) {
            assert!(
                Instant::now() < deadline,
                "the first attachment was never released"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let mut again = connect(&agent.socket).await;
        let (_, _, screen) = attach(&mut again, &job).await;
        assert!(screen.contains(prompt), "second screen: {screen:?}");

        send(&mut again, &Request::Cancel { job }).await;
        recv_cancel(&mut again).await;
    });
}
