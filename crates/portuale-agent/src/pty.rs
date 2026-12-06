//! Opening a PTY pair and spawning a child on it as its controlling terminal.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use rustix::fs::{Mode, OFlags};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{Winsize, tcsetwinsize};

use crate::error::Result;

/// The descriptor a job finds its event pipe on.
///
/// The runner duplicates the pipe's write end here in the child, above the
/// standard streams, and tells the job the number in `PORTUALE_EVENT_FD`.
/// `portuale` takes the descriptor from the environment and sets it
/// close-on-exec for its own children, so no build phase inherits it.
pub const EVENT_FD: RawFd = 100;

/// Both ends of a pseudoterminal with a fixed window size.
pub struct Pty {
    /// The agent's end: copying from it yields the job's output.
    pub master: File,
    /// The job's end, to be given to the child as its standard streams.
    pub slave: File,
}

/// Open a pseudoterminal, sized `rows` by `cols`, with both ends close-on-exec.
///
/// The slave keeps the terminal settings the kernel gives a new PTY, output
/// post-processing included, so a child's `\n` reaches the master as `\r\n`.
///
/// # Errors
///
/// Returns the failing syscall's error when no PTY can be opened or sized.
pub fn open(rows: u16, cols: u16) -> Result<Pty> {
    let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
    grantpt(&master)?;
    unlockpt(&master)?;
    let name = ptsname(&master, Vec::new())?;
    let path = PathBuf::from(OsStr::from_bytes(name.as_bytes()));
    let slave: OwnedFd = rustix::fs::open(
        &path,
        OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    tcsetwinsize(
        &slave,
        Winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        },
    )?;
    Ok(Pty {
        master: File::from(master),
        slave: File::from(slave),
    })
}

/// Spawn `command` with `slave` on all three standard streams, in a new session
/// where the PTY is the controlling terminal.
///
/// The caller must keep `slave` open until this returns.
///
/// # Errors
///
/// Returns the failing syscall's error when the child cannot be spawned.
pub fn spawn_in_new_session(command: &mut Command, slave: &File) -> io::Result<Child> {
    spawn_in_new_session_with_event(command, slave, None)
}

/// Spawn `command` like [`spawn_in_new_session`], and duplicate `event_fd`
/// (when given) to [`EVENT_FD`] in the child.
///
/// `dup2` clears the descriptor's close-on-exec bit, so the job inherits it
/// across `exec`. The caller keeps `event_fd` open until this returns, then
/// drops its own copy so the pipe reports end-of-file when the job tree ends.
///
/// # Errors
///
/// Returns the failing syscall's error when the child cannot be spawned.
pub fn spawn_in_new_session_with_event(
    command: &mut Command,
    slave: &File,
    event_fd: Option<&File>,
) -> io::Result<Child> {
    command
        .stdin(Stdio::from(slave.try_clone()?))
        .stdout(Stdio::from(slave.try_clone()?))
        .stderr(Stdio::from(slave.try_clone()?));
    let slave_fd = slave.as_raw_fd();
    let event_source = event_fd.map(AsRawFd::as_raw_fd);
    // SAFETY: the closure runs in the forked child before `exec`, where only
    // async-signal-safe calls are allowed; each call it makes is a raw syscall,
    // and the borrowed descriptors are open in the parent until `spawn`
    // returns.
    unsafe {
        command.pre_exec(move || {
            rustix::process::setsid().map_err(io::Error::from)?;
            rustix::process::ioctl_tiocsctty(BorrowedFd::borrow_raw(slave_fd))
                .map_err(io::Error::from)?;
            if let Some(source) = event_source {
                // `dup2` with equal descriptors is a no-op and would leave the
                // close-on-exec bit set, so clear the bit explicitly either
                // way.
                if source != EVENT_FD && libc::dup2(source, EVENT_FD) < 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::fcntl(EVENT_FD, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    command.spawn()
}
