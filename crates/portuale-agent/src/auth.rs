//! Who may talk to the agent, and what a `run` request may execute.
//!
//! [`Authorizer`] is the peer check. Its associated [`Authorizer::Peer`] is
//! whatever a transport can observe about a connection before reading a
//! request, so the Unix implementation here (`SO_PEERCRED`) can be replaced by
//! one for #979's network transport (mutual TLS or a token) without touching
//! the server. v0 admits a Unix peer when its **uid is 0** or its **effective
//! gid is `ponte`**, resolved once at start. `SO_PEERCRED` exposes only the
//! peer's effective gid, not its supplementary groups, so a non-root client
//! must have `ponte` as its effective gid (the ponte service's `User=` and
//! `Group=`, or `sg ponte`). When the group cannot be resolved only root is
//! admitted.
//!
//! [`Validator`] is the argv check for `run`. This slice ships only
//! [`PermissiveValidator`]: the shared parser and the allowlist are #981's
//! (slice S2), so the socket must not ship before S2 lands. With the permissive
//! validator any admitted peer can ask for any argv, `--root` and `--config`
//! included.

use std::ffi::CString;

use portuale_agent_proto::{InvalidArg, RunRequest};
use tokio::net::UnixStream;

/// Decides whether a newly accepted peer may send requests.
///
/// `Peer` is the transport's view of the connection. The Unix server uses
/// [`UnixStream`]; a network transport implements the trait for its own peer
/// type and its own server.
pub trait Authorizer: Send + Sync + 'static {
    /// What the transport knows about the peer when the connection is accepted.
    type Peer;

    /// Admit the peer, or return the reason it is refused.
    fn authorize(&self, peer: &Self::Peer) -> Result<(), String>;
}

/// Checks a `run` request's argument vector before anything is executed.
///
/// #981 (S2) supplies the real implementation: the shared `emerge` parser and
/// the per-applet allowlist. [`PermissiveValidator`] exists so S3-S6b can run
/// and be reviewed without it.
pub trait Validator: Send + Sync + 'static {
    /// Accept the request, or name the token the allowlist refuses.
    fn validate(&self, request: &RunRequest) -> Result<(), InvalidArg>;
}

/// Accepts every argument vector. **Test-only until S2 lands.**
#[derive(Clone, Copy, Debug, Default)]
pub struct PermissiveValidator;

impl Validator for PermissiveValidator {
    fn validate(&self, _request: &RunRequest) -> Result<(), InvalidArg> {
        Ok(())
    }
}

/// Admits a Unix peer that is root or whose effective group is the one
/// resolved at start.
///
/// The group is either a name looked up with `getgrnam` or, when the spec is
/// all digits, a gid used as given (tests run without a `ponte` group). A spec
/// that names no group admits only root and says so once, when it is
/// constructed.
pub struct UnixPeerAuthorizer {
    /// The admitted gid, or `None` when the group does not exist.
    group: Option<u32>,
    /// The group the constructor was given, for the refusal message.
    group_spec: String,
}

impl UnixPeerAuthorizer {
    /// Resolve `spec` as a group name or a numeric gid.
    pub fn new(spec: &str) -> Self {
        let group = match spec.parse::<u32>() {
            Ok(gid) => Some(gid),
            Err(_) => group_gid(spec),
        };
        if group.is_none() {
            eprintln!("portuale-agent: group {spec} does not exist; only root is admitted");
        }
        Self {
            group,
            group_spec: spec.to_owned(),
        }
    }
}

impl Authorizer for UnixPeerAuthorizer {
    type Peer = UnixStream;

    fn authorize(&self, peer: &UnixStream) -> Result<(), String> {
        match peer.peer_cred() {
            Ok(credentials) if admitted(credentials.uid(), credentials.gid(), self.group) => Ok(()),
            Ok(credentials) => Err(match self.group {
                Some(_) => format!(
                    "peer uid {} gid {} is neither root nor group {}",
                    credentials.uid(),
                    credentials.gid(),
                    self.group_spec
                ),
                None => format!(
                    "peer uid {} is not root and group {} does not exist",
                    credentials.uid(),
                    self.group_spec
                ),
            }),
            Err(error) => Err(format!("cannot read the peer's credentials: {error}")),
        }
    }
}

/// Whether a peer's effective credentials may use the socket.
///
/// Root is always admitted; everyone else needs `group` as the effective gid,
/// because `SO_PEERCRED` does not report supplementary groups.
fn admitted(uid: u32, gid: u32, group: Option<u32>) -> bool {
    uid == 0 || group == Some(gid)
}

/// The gid of `name`, or `None` when no such group exists.
fn group_gid(name: &str) -> Option<u32> {
    let name = CString::new(name).ok()?;
    // SAFETY: `name` is a valid NUL-terminated string; `entry`, the scratch
    // buffer and `result` stay alive for the call.
    unsafe {
        let mut entry: libc::group = std::mem::zeroed();
        let mut result: *mut libc::group = std::ptr::null_mut();
        let mut bufsize = libc::sysconf(libc::_SC_GETGR_R_SIZE_MAX);
        if bufsize <= 0 {
            bufsize = 16384;
        }
        let mut buffer = vec![0u8; bufsize as usize];
        let code = libc::getgrnam_r(
            name.as_ptr(),
            &mut entry,
            buffer.as_mut_ptr() as *mut libc::c_char,
            buffer.len(),
            &mut result,
        );
        if code == 0 && !result.is_null() {
            Some((*result).gr_gid)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::admitted;

    const PONTE: u32 = 556;

    #[test]
    fn root_is_admitted_whatever_its_effective_group() {
        assert!(admitted(0, 0, Some(PONTE)));
        assert!(admitted(0, 1000, Some(PONTE)));
        assert!(
            admitted(0, 0, None),
            "root is admitted without a ponte group"
        );
    }

    #[test]
    fn a_non_root_peer_with_the_ponte_gid_is_admitted() {
        assert!(admitted(1000, PONTE, Some(PONTE)));
    }

    #[test]
    fn a_non_root_peer_with_another_gid_is_refused() {
        assert!(!admitted(1000, 100, Some(PONTE)));
        assert!(!admitted(1000, PONTE, None), "no group means only root");
    }
}
