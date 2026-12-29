//! Creation of the log directories, which other users may not read.

use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, chown};
use std::path::Path;

/// Creates `logdir` and `subdir` below it where they are missing. A new
/// `logdir` belongs to the portage group and is closed to other users; new
/// subdirectories take its group and set-group-ID and group bits.
/// Directories that exist are left alone.
///
/// # Errors
///
/// A directory cannot be created. A refused `chown` or `chmod` is no error.
// Portage: lib/portage/package/ebuild/prepare_build_dirs.py, _ensure_log_subdirs
pub(crate) fn create_log_dirs(logdir: &Path, subdir: &Path) -> io::Result<()> {
    let group = std::env::var("PORTAGE_GRPNAME").unwrap_or_else(|_| "portage".to_string());
    let gid = crate::mtimedb::group_gid(&group);
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    let uid = (unsafe { libc::geteuid() } == 0)
        .then(|| crate::ebuild_phases::portage_phase_ids(None))
        .flatten()
        .map(|ids| ids.uid);

    if !logdir.is_dir() {
        fs::create_dir_all(logdir)?;
        let grouped = gid.is_some() && chown(logdir, uid, gid).is_ok();
        // Without the portage group, do not open it to whatever group it got.
        let mode = if grouped { 0o2770 } else { 0o2700 };
        let _ = fs::set_permissions(logdir, fs::Permissions::from_mode(mode));
    }

    let top = fs::metadata(logdir)?;
    let inherited = top.mode() & 0o2070;
    let owner = uid.filter(|_| inherited != 0 && gid == Some(top.gid()));
    let mut current = logdir.to_path_buf();
    for part in subdir.strip_prefix(logdir).unwrap_or(Path::new("")) {
        current.push(part);
        match fs::create_dir(&current) {
            Ok(()) => {
                let _ = chown(&current, owner, Some(top.gid()));
                let mode = fs::metadata(&current)?.mode() & 0o7777;
                let permissions = fs::Permissions::from_mode(mode | inherited);
                let _ = fs::set_permissions(&current, permissions);
            }
            Err(_) if current.is_dir() => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
