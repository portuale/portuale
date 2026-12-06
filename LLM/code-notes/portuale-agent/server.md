# crates/portuale-agent/src/server.rs
The connection server: socket activation, the Unix accept loop, peer authorization and v0 dispatch.

## module
- One task serves each connection on a current-thread Tokio runtime. Job-directory, view-registry and `pty.raw` work runs on `spawn_blocking`, so a positioned read never stalls the reactor. Views are pulled by a 10 ms ticker.
- `Inherited sockets` carries both listening sockets: `Started.listener` is always the Unix listener, `Started.tcp` is `Some` only when socket activation passed a descriptor named `tcp`. Binding with `--socket` sets `tcp: None`, so a hand-run agent never opens TCP. The always-present Unix listener is a decision of 2026-12-05 (both sockets are enabled together in production, no TCP-only mode), not a gap.

## fn inherited_sockets / fn select_sockets
- `inherited_sockets` reads `LISTEN_FDS`, checks `LISTEN_PID`, and turns `LISTEN_FDNAMES` into one `(raw fd, name)` entry per descriptor before calling `select_sockets`. It removes the three variables before returning, on the error path too, so no job inherits them. This still runs before the runner thread exists.
- `select_sockets` identifies a listening descriptor by name, never by position: `unix` is the Unix socket, `tcp` the TCP socket. A second listener for the same transport, a listener with any other name, and every non-listener whose name is not `job-<id>` are closed; the first is kept and the duplicate is reported on stderr.
- An unnamed listener is the Unix socket, which keeps the older single-fd unit working. libsystemd reports a descriptor without `FileDescriptorName=` as `unknown`, so `inherited_sockets` maps both `unknown` and the empty name to `None` before selection. With two unnamed listeners only the first becomes the Unix socket; the second is closed, because a TCP socket must be named `tcp`.
- Taking a descriptor sets `FD_CLOEXEC` and, for the listening sockets, `O_NONBLOCK`; the selection test relies on that same ownership path.
- `fd_names_decide_the_listener` passes real bound descriptors straight to `select_sockets`, so it never installs fds 3/4 or mutates the process environment. It runs both arrival orders and asserts the Unix path and the TCP port each land in the right field, then covers the unnamed single descriptor.

## fn serve / fn serve_connection
- `serve` is the Unix accept loop; a refused peer gets one `NotAllowed` frame and is closed without reading a request. `serve_connection` is generic over any split-able `AsyncRead + AsyncWrite`; the TLS listener uses the same handler.
- `write_response` serializes behind the connection's `AsyncMutex` because the view ticker and request answers share the write half.

## enum ConnectionPeer / the root-shell audit line
- `serve` reads `SO_PEERCRED` once at accept and builds `ConnectionPeer::Unix { uid }` before the authorizer runs; a peer whose credentials cannot be read gets the same one `NotAllowed` frame as a refused one. The TLS loop builds `ConnectionPeer::Tls { fingerprint }` after the handshake. `serve_connection` carries the value and clones it into each `dispatch` call. `Display` is exactly the uid or the lowercase hex digest, because the line is `portuale-agent: root shell started by <peer>`.
- `dispatch`'s `run` arm asks `validator.is_root_shell` before `validate` and `submit` consume the request, then writes the line only after `runner.submit` returned a job. An invalid argv, an error from the runner and the refusal path all leave no line, and no word from the request is ever printed: the uid and the fingerprint are transport facts.

## fn dispatch (the kill arm)
- `Request::Kill` is shaped like `Cancel`, except that `Error::KillRefusedInMerge` becomes `ProtocolError::Refused { reason: "job is merging a package; use cancel" }` rather than the one `Invalid` every other runner error uses. The refusal is valid-but-declined, so a client can show the reason instead of a parse error. Every other error from `Runner::kill` stays `Invalid`, exactly like `cancel`.

## fn dispatch (input, answer, resize)
- `Input.data` is decoded with the shared codec and capped at `MAX_INPUT_BYTES` decoded bytes; `Answer.text` is capped at one byte less, because the newline is added here. A bad string, an over-limit payload and a runner error all answer `Invalid`.
- `Resize` is checked against the same row cap as a view plus `MAX_TERMINAL_COLS` (500) before the runner sees it; a zero on either axis is refused. Any authenticated connection may resize, because a job outlives the connection that started it and the runner cannot tell who started it.

## fn serve_connection / fn forward_events (subscribe_events)
- `subscribe_events` and `unsubscribe_events` are handled in the connection loop, not in `dispatch`: the subscription's forwarding task belongs to the connection, and only the loop can start it after the acknowledgement is written and abort it on unsubscribe. `dispatch` keeps a defensive `Invalid` arm because its `match` over `Request` must stay exhaustive.
- One live subscription per connection: a second `subscribe_events` answers `Invalid`. A forwarder that already ended (it returned `Lagged`, or its write failed) is not live, so a client that resynced with `list` may subscribe again on the same connection.
- `forward_events` writes `Response::Event` through the same `AsyncMutex` as the request answers and `view_ticker`, then returns when the subscription ends; the connection itself keeps serving. The acknowledgement is written before the task is spawned, so a client never sees an event for a stream it does not know is open.

## serve_connection / fn forward_attach (attach)
- `attach`, `attach_input` and `detach` are handled in the connection loop, like the event subscription, not in `dispatch`: the forwarder task belongs to the connection, the `attach` acknowledgement must be written before the task starts, and `attach_input` carries no job of its own, so only the loop knows which job the connection is attached to. `dispatch` keeps a defensive `Invalid` arm for the three.
- `Response::Input { job }` acknowledges `attach_input`; the protocol has no separate acknowledgement variant, and the frame already means the bytes reached the job.
- The forwarder writes through the same `AsyncMutex` as the view ticker and the request answers. `AttachData` is base64 of one raw chunk. `AttachEnd` ends the task; `Dropped` ends it silently, and the connection keeps serving.
- One live attachment per connection: a second `attach` while the forwarder runs answers `Busy`; a forwarder that already ended (the job ended, or its queue dropped) is not live, so another `attach` may start.

## fn dispatch (input, answer) — the Busy rule
- While a job is attached, `input` and `answer` from any connection answer `ProtocolError::Busy`: the attached client is the one writer. `resize` is not a keystroke and stays open to every admitted connection. `attach_input` goes through the same `write_input` path, so the 4096-byte decoded cap and the running-job check are shared.
