//! The host's `portage` user and group, looked up by name.

use std::ffi::CString;
use std::os::unix::process::CommandExt as _;
use std::process::Command;

/// A user as a process takes it on: its uid, primary group and the
/// supplementary groups the group database gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortageUser {
    /// The user id.
    pub uid: u32,
    /// The primary group id.
    pub gid: u32,
    /// Portage's `userpriv_groups`: every group of the user.
    pub groups: Vec<u32>,
}

impl PortageUser {
    /// Makes `command` run as this user with its supplementary groups and
    /// umask 002, and `LOGNAME` naming it.
    // Portage: lib/portage/package/ebuild/fetch.py, _userpriv_spawn_kwargs and _spawn_fetch
    pub fn run_command_as(&self, command: &mut Command) {
        let (uid, gid, groups) = (self.uid, self.gid, self.groups.clone());
        command.env("LOGNAME", user_name());
        // SAFETY: the closure makes only async-signal-safe calls, on values
        // built before the fork.
        unsafe {
            command.pre_exec(move || {
                if libc::setgid(gid) != 0
                    || libc::setgroups(groups.len() as _, groups.as_ptr()) != 0
                    || libc::setuid(uid) != 0
                {
                    return Err(std::io::Error::last_os_error());
                }
                libc::umask(0o002);
                Ok(())
            });
        }
    }
}

/// `PORTAGE_USERNAME`, else `portage`.
fn user_name() -> String {
    std::env::var("PORTAGE_USERNAME").unwrap_or_else(|_| "portage".to_string())
}

/// The id of the host group `PORTAGE_GRPNAME` (default `portage`); `None`
/// when the host has none.
// Portage: lib/portage/data.py, portage_gid
#[must_use]
pub fn portage_gid() -> Option<u32> {
    group_gid(&std::env::var("PORTAGE_GRPNAME").unwrap_or_else(|_| "portage".to_string()))
}

/// The id of the group `name`, or `None` when it is unknown.
#[must_use]
pub fn group_gid(name: &str) -> Option<u32> {
    let name = CString::new(name).ok()?;
    let mut buffer = vec![0u8; 1024];
    loop {
        // SAFETY: `group` is plain data; all zeroes is a valid value.
        let mut group: libc::group = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::group = std::ptr::null_mut();
        // SAFETY: every pointer is valid for the call and `buffer.len()` is
        // the size of the buffer.
        let rc = unsafe {
            libc::getgrnam_r(
                name.as_ptr(),
                &mut group,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut found,
            )
        };
        if rc == libc::ERANGE {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        return (rc == 0 && !found.is_null()).then_some(group.gr_gid);
    }
}

/// The user `username`, else `PORTAGE_USERNAME`, else `portage`; `None` when
/// the lookup fails.
// Portage: lib/portage/data.py, portage_uid, _get_global (userpriv_groups)
#[must_use]
pub fn portage_user(username: Option<&str>) -> Option<PortageUser> {
    let name = username.map_or_else(user_name, str::to_owned);
    let name = CString::new(name).ok()?;
    let mut buffer = vec![0u8; 1024];
    let (uid, gid) = loop {
        // SAFETY: `passwd` is plain data; all zeroes is a valid value.
        let mut passwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: as in `group_gid`.
        let rc = unsafe {
            libc::getpwnam_r(
                name.as_ptr(),
                &mut passwd,
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                &mut found,
            )
        };
        if rc == libc::ERANGE {
            buffer.resize(buffer.len() * 2, 0);
            continue;
        }
        if rc != 0 || found.is_null() {
            return None;
        }
        break (passwd.pw_uid, passwd.pw_gid);
    };

    // `getgrouplist` returns -1 and the count it needs when the list is short.
    let mut count: libc::c_int = 16;
    let mut groups: Vec<libc::gid_t> = vec![0; 16];
    loop {
        // SAFETY: `groups` holds `count` entries, which the call respects.
        let rc = unsafe { libc::getgrouplist(name.as_ptr(), gid, groups.as_mut_ptr(), &mut count) };
        if rc >= 0 {
            break;
        }
        let needed = usize::try_from(count).ok().filter(|n| *n > groups.len())?;
        groups.resize(needed, 0);
    }
    groups.truncate(usize::try_from(count).unwrap_or(0));

    Some(PortageUser { uid, gid, groups })
}
