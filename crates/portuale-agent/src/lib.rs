//! The portuale agent: a root job runner that runs one command at a time, each
//! in its own PTY.
//!
//! This library is the job-runner core. A job is a request from
//! [`portuale_agent_proto`], a directory under `<jobs>/<id>/` holding
//! `meta.json`, `pty.raw` and `status.json`, and a wrapper process
//! (`portuale-agent job-exec`) that runs the command and records its exit
//! status, so the agent never depends on being the command's parent.
//!
//! The socket server, views and the systemd scope configuration come in later
//! slices; nothing here reads or forwards a client's environment.

pub mod error;
mod ids;
pub mod job_exec;
pub mod meta;
mod options;
pub mod pty;
mod runner;

pub use error::{Error, Result};
pub use meta::{JobMeta, JobStatus};
pub use runner::{JobScope, Runner};
