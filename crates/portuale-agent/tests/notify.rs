//! The fd-store notification datagram, delivered over a real Unix datagram
//! socket with `SCM_RIGHTS`.

use std::ffi::c_int;
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use portuale_agent::notify;
use portuale_agent_proto::JobId;

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "portuale-agent-notify-{}-{name}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn job() -> JobId {
    JobId::new("1796350930472-3311241-000000")
}

/// Receive one datagram and the descriptor it carries.
fn receive(socket: &UnixDatagram) -> (Vec<u8>, Option<c_int>) {
    let mut data = [0u8; 256];
    let mut control = [0 as libc::c_ulong; 16];
    let mut vector = libc::iovec {
        iov_base: data.as_mut_ptr().cast::<std::ffi::c_void>(),
        iov_len: data.len(),
    };
    // SAFETY: a zeroed `msghdr` is a valid empty header; the fields below point
    // at live locals.
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut vector;
    header.msg_iovlen = 1;
    header.msg_control = control.as_mut_ptr().cast::<std::ffi::c_void>();
    header.msg_controllen = std::mem::size_of_val(&control) as _;

    // SAFETY: the header is initialised above.
    let read = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut header, 0) };
    assert!(
        read >= 0,
        "recvmsg failed: {}",
        std::io::Error::last_os_error()
    );
    let payload = data[..read as usize].to_vec();
    let mut descriptor = None;
    // SAFETY: the kernel filled the header's control buffer.
    unsafe {
        let message_header = libc::CMSG_FIRSTHDR(&header);
        if !message_header.is_null()
            && (*message_header).cmsg_level == libc::SOL_SOCKET
            && (*message_header).cmsg_type == libc::SCM_RIGHTS
        {
            let mut fd: c_int = -1;
            std::ptr::copy_nonoverlapping(
                libc::CMSG_DATA(message_header).cast::<c_int>(),
                &mut fd,
                1,
            );
            descriptor = Some(fd);
        }
    }
    (payload, descriptor)
}

#[test]
fn storing_a_master_sends_the_message_and_the_descriptor() {
    let dir = TestDir::new("store");
    let path = dir.path().join("notify.sock");
    let receiver = UnixDatagram::bind(&path).unwrap();
    let source = File::open("/dev/null").unwrap();

    notify::store_master_at(&path, &job(), source.as_fd()).unwrap();

    let (payload, descriptor) = receive(&receiver);
    assert_eq!(
        payload,
        notify::store_message(&job()).as_bytes(),
        "the datagram should name the store and the job"
    );
    let descriptor = descriptor.expect("no descriptor arrived");
    // The received descriptor is the same open file description.
    // SAFETY: the kernel just produced the descriptor and it is ours.
    let received = unsafe { File::from_raw_fd(descriptor) };
    assert_eq!(
        received.metadata().unwrap().ino(),
        source.metadata().unwrap().ino()
    );
}

#[test]
fn removing_a_master_sends_only_the_message() {
    let dir = TestDir::new("remove");
    let path = dir.path().join("notify.sock");
    let receiver = UnixDatagram::bind(&path).unwrap();

    notify::remove_master_at(&path, &job()).unwrap();

    let (payload, descriptor) = receive(&receiver);
    assert_eq!(
        payload,
        notify::remove_message(&job()).as_bytes(),
        "the datagram should ask for removal"
    );
    assert!(descriptor.is_none(), "removal carried a descriptor");
}
