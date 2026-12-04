//! The service manager's notification socket, used to keep a job's PTY master
//! in systemd's file descriptor store across an agent restart.
//!
//! A stored descriptor survives the service exiting, crashing or being
//! restarted, and systemd hands it back on the next start as an extra
//! activation descriptor named `job-<id>`. Without systemd there is no
//! `NOTIFY_SOCKET` and every function here is a no-op.

use std::ffi::c_int;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use portuale_agent_proto::JobId;

use crate::error::{Error, Result};

/// The environment variable systemd uses to name its notification socket.
const NOTIFY_SOCKET: &str = "NOTIFY_SOCKET";

/// The prefix of a stored job descriptor's name.
pub const FD_NAME_PREFIX: &str = "job-";

/// The store name systemd knows `job`'s PTY master by.
pub fn fd_name(job: &JobId) -> String {
    format!("{FD_NAME_PREFIX}{job}")
}

/// The job a stored descriptor's name belongs to, if the name is one of ours.
pub fn parse_fd_name(name: &str) -> Option<JobId> {
    let job = JobId::from(name.strip_prefix(FD_NAME_PREFIX)?);
    crate::meta::valid_job_id(&job).then_some(job)
}

/// The notification datagram that asks systemd to store a descriptor.
pub fn store_message(job: &JobId) -> String {
    format!("FDSTORE=1\nFDNAME={}", fd_name(job))
}

/// The notification datagram that asks systemd to forget a descriptor.
pub fn remove_message(job: &JobId) -> String {
    format!("FDSTOREREMOVE=1\nFDNAME={}", fd_name(job))
}

/// Store `master` under `job`'s name, when the agent runs under systemd.
///
/// # Errors
///
/// Returns the failing socket, connect or send error when a notification
/// socket is present but the descriptor cannot be handed to it.
pub fn store_master(job: &JobId, master: BorrowedFd<'_>) -> Result<()> {
    match notify_socket() {
        Some(path) => store_master_at(Path::new(&path), job, master),
        None => Ok(()),
    }
}

/// Store `master` under `job`'s name through the socket at `path`.
///
/// # Errors
///
/// Returns the failing socket, connect or send error.
pub fn store_master_at(path: &Path, job: &JobId, master: BorrowedFd<'_>) -> Result<()> {
    send(
        path,
        store_message(job).as_bytes(),
        Some(master.as_raw_fd()),
    )
}

/// Drop `job`'s descriptor from the store, when the agent runs under systemd.
///
/// # Errors
///
/// Returns the failing socket, connect or send error when a notification
/// socket is present but the message cannot be sent.
pub fn remove_master(job: &JobId) -> Result<()> {
    match notify_socket() {
        Some(path) => remove_master_at(Path::new(&path), job),
        None => Ok(()),
    }
}

/// Drop `job`'s descriptor through the socket at `path`.
///
/// # Errors
///
/// Returns the failing socket, connect or send error.
pub fn remove_master_at(path: &Path, job: &JobId) -> Result<()> {
    send(path, remove_message(job).as_bytes(), None)
}

/// The notification socket this service was given, if any.
fn notify_socket() -> Option<std::ffi::OsString> {
    std::env::var_os(NOTIFY_SOCKET)
}

/// Send one notification datagram, with `fd` attached when one is given.
fn send(path: &Path, message: &[u8], fd: Option<c_int>) -> Result<()> {
    let socket = notify_socket_fd()?;
    connect(socket.as_raw_fd(), path)?;
    send_message(socket.as_raw_fd(), message, fd)
}

/// A close-on-exec datagram socket for talking to the service manager.
fn notify_socket_fd() -> Result<OwnedFd> {
    // SAFETY: the call creates a new descriptor and returns it, or -1.
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if raw < 0 {
        return Err(Error::Io(io::Error::last_os_error()));
    }
    // SAFETY: `raw` is a fresh descriptor this call owns.
    Ok(unsafe { OwnedFd::from_raw_fd(raw) })
}

/// Connect the notification socket to a pathname or abstract address.
fn connect(socket: c_int, path: &Path) -> Result<()> {
    let address = socket_address(path)?;
    // SAFETY: `address` is initialised and its length is within the struct.
    let result = unsafe {
        libc::connect(
            socket,
            std::ptr::addr_of!(address).cast::<libc::sockaddr>(),
            address.1,
        )
    };
    if result < 0 {
        return Err(Error::Io(io::Error::last_os_error()));
    }
    Ok(())
}

/// One `sockaddr_un` and the length `connect` needs for it.
fn socket_address(path: &Path) -> Result<(libc::sockaddr_un, libc::socklen_t)> {
    let bytes = path.as_os_str().as_bytes();
    let (name, abstract_namespace) = match bytes.first() {
        Some(b'@') => (&bytes[1..], true),
        _ => (bytes, false),
    };
    let base = std::mem::offset_of!(libc::sockaddr_un, sun_path);
    let capacity = std::mem::size_of::<libc::sockaddr_un>() - base;
    // An abstract name keeps a leading NUL and a pathname a trailing one.
    if name.len() + 1 > capacity {
        return Err(Error::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the notification socket address is too long",
        )));
    }
    // SAFETY: all-zeroes is a valid `sockaddr_un` before the family is set.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    let start = usize::from(abstract_namespace);
    // SAFETY: `start + name.len()` is at most `capacity`, checked above.
    unsafe {
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            address.sun_path.as_mut_ptr().cast::<u8>().add(start),
            name.len(),
        );
    }
    let length = base + start + name.len() + usize::from(!abstract_namespace);
    let length = libc::socklen_t::try_from(length).unwrap_or(libc::socklen_t::MAX);
    Ok((address, length))
}

/// Send `message`, carrying `fd` in `SCM_RIGHTS` when one is given.
fn send_message(socket: c_int, message: &[u8], fd: Option<c_int>) -> Result<()> {
    let mut vector = libc::iovec {
        iov_base: message.as_ptr().cast_mut().cast::<std::ffi::c_void>(),
        iov_len: message.len(),
    };
    // SAFETY: a zeroed `msghdr` is a valid empty header.
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut vector;
    header.msg_iovlen = 1;
    // The control buffer is a `c_ulong` array so it is aligned for `cmsghdr`.
    let control_len = match fd {
        Some(_) => {
            // SAFETY: `CMSG_SPACE` is a pure size computation for one fd.
            unsafe { libc::CMSG_SPACE(std::mem::size_of::<c_int>() as u32) as usize }
        }
        None => 0,
    };
    let mut control =
        vec![0 as libc::c_ulong; control_len.div_ceil(std::mem::size_of::<libc::c_ulong>())];
    if let Some(fd) = fd {
        header.msg_control = control.as_mut_ptr().cast::<std::ffi::c_void>();
        header.msg_controllen = control_len as _;
        // SAFETY: the header has a control buffer large enough for one fd.
        unsafe {
            let header_pointer = std::ptr::addr_of_mut!(header);
            let message_header = libc::CMSG_FIRSTHDR(header_pointer);
            if message_header.is_null() {
                return Err(Error::Io(io::Error::other(
                    "the notification control buffer is too small",
                )));
            }
            (*message_header).cmsg_level = libc::SOL_SOCKET;
            (*message_header).cmsg_type = libc::SCM_RIGHTS;
            (*message_header).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<c_int>() as u32) as _;
            std::ptr::copy_nonoverlapping(
                std::ptr::addr_of!(fd),
                libc::CMSG_DATA(message_header).cast::<c_int>(),
                1,
            );
        }
    }
    // SAFETY: the header points at `vector` and `control`, both live here.
    let sent = unsafe { libc::sendmsg(socket, std::ptr::addr_of!(header), 0) };
    if sent < 0 {
        return Err(Error::Io(io::Error::last_os_error()));
    }
    if (sent as usize) < message.len() {
        return Err(Error::Io(io::ErrorKind::WriteZero.into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job() -> JobId {
        JobId::new("1796350930472-3311241-000000")
    }

    #[test]
    fn the_store_message_names_the_job_and_asks_for_the_store() {
        assert_eq!(
            store_message(&job()),
            "FDSTORE=1\nFDNAME=job-1796350930472-3311241-000000"
        );
    }

    #[test]
    fn the_remove_message_names_the_job_and_asks_for_removal() {
        assert_eq!(
            remove_message(&job()),
            "FDSTOREREMOVE=1\nFDNAME=job-1796350930472-3311241-000000"
        );
    }

    #[test]
    fn a_stored_descriptor_name_round_trips_to_its_job() {
        let name = fd_name(&job());
        assert_eq!(name, "job-1796350930472-3311241-000000");
        assert_eq!(parse_fd_name(&name), Some(job()));
    }

    #[test]
    fn other_names_are_not_job_descriptors() {
        assert_eq!(parse_fd_name("unknown"), None);
        assert_eq!(parse_fd_name("job-"), None);
        assert_eq!(parse_fd_name("job-with/slash"), None);
        assert_eq!(parse_fd_name("JOB-1796350930472"), None);
        assert_eq!(parse_fd_name("job-with space"), None);
    }

    #[test]
    fn an_abstract_address_and_a_pathname_both_connect() {
        for path in [
            Path::new("/run/systemd/notify"),
            Path::new("@/org/freedesktop/systemd1/notify"),
        ] {
            assert!(socket_address(path).is_ok(), "{}", path.display());
        }
    }
}
