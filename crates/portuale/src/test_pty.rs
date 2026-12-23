//! Pseudo-terminal helpers shared by the tests.

/// The slave path of `master`, through the reentrant `ptsname_r`: plain
/// `ptsname` shares one static buffer across threads.
pub(crate) fn slave_path(master: libc::c_int) -> std::ffi::CString {
    let mut buf = [0 as libc::c_char; 128];
    // SAFETY: `buf` is a valid writable buffer of the stated length.
    let rc = unsafe { libc::ptsname_r(master, buf.as_mut_ptr(), buf.len()) };
    assert_eq!(rc, 0, "ptsname_r failed");
    // SAFETY: `ptsname_r` nul-terminated `buf` on success.
    unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_owned()
}
