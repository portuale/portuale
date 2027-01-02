//! The host's `portage` group.

use std::ffi::CString;

/// The id of the host group `PORTAGE_GRPNAME` (default `portage`), looked up
/// by name; `None` when the host has none.
// Portage: lib/portage/data.py, portage_gid
#[must_use]
pub fn portage_gid() -> Option<u32> {
    let name = std::env::var("PORTAGE_GRPNAME").unwrap_or_else(|_| "portage".to_string());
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
