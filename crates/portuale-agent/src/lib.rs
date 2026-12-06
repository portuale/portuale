//! The portuale agent: a root job runner that runs one command at a time, each
//! in its own PTY, and serves the v0 protocol on a Unix socket or, when the
//! administrator enables it, over mutual TLS on TCP.
//!
//! This library is the job-runner core and its server. A job is a request from
//! [`portuale_agent_proto`], a directory under `<jobs>/<id>/` holding
//! `meta.json`, `pty.raw` and `status.json`, and a wrapper process
//! (`portuale-agent job-exec`) that runs the command and records its exit
//! status, so the agent never depends on being the command's parent.
//!
//! [`server`] takes the listening socket from systemd (`LISTEN_FDS`/fd 3) or
//! binds one with `--socket`, admits a Unix peer by its uid or group, and
//! answers `run`/`list`/`get`/`cancel`/`kill`/`input`/`answer`/`resize`/
//! `attach`/`attach_input`/`detach`/`subscribe_events`/`unsubscribe_events`/
//! `view`/`view_move`/`view_rate`/`view_close`/`log`. A job's PTY master is kept in the service manager's
//! descriptor store, so a restart or a crash hands it back and the new agent
//! resumes the job instead of losing its output. The binary checks every `run`
//! argv with [`auth::AllowlistValidator`].
//!
//! [`tls`] serves the same handler on TCP after a mutual-TLS handshake: a peer
//! without a client certificate signed by the configured CA never gets a
//! protocol byte.
//!
//! Nothing here reads or forwards a client's environment.

pub mod allowlist_file;
pub mod auth;
pub mod emulator;
pub mod error;
pub mod events;
mod ids;
pub mod job_exec;
pub mod lines;
pub mod log;
pub mod meta;
pub mod notify;
mod options;
pub mod pty;
pub mod retention;
mod runner;
pub mod server;
pub mod tls;
pub mod views;

pub use emulator::Emulator;
pub use error::{Error, Result};
pub use lines::{FrozenLines, FrozenReader};
pub use log::MAX_LOG_BYTES;
pub use meta::{JobMeta, JobStatus};
pub use retention::Retention;
pub use runner::{AttachEvent, Attachment, JobScope, Runner, StoredJob};
pub use views::Views;
