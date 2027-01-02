//! Owner, group and mode of the files and directories portuale writes, as
//! Portage leaves them.
//!
//! Everything about ownership is best effort, as Portage's
//! `apply_secpass_permissions`: below root no owner is set, and a refused
//! change is no error.
// Portage: lib/portage/util/__init__.py, apply_secpass_permissions

use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _, fchown};
use std::path::{Path, PathBuf};

/// The directories under a root that the portage group reads and writes.
const STATE_DIRS: [(&str, u32); 2] = [("var/lib/portage", 0o2750), ("var/cache/edb", 0o755)];

/// Whether the caller may give a file to another user.
fn is_root() -> bool {
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

/// The uid files handed to Portage's user get; `None` below root.
fn portage_uid() -> Option<u32> {
    is_root()
        .then(|| crate::portage_user(None))
        .flatten()
        .map(|user| user.uid)
}

/// Sets the owner, then the mode `new_mode` derives from the current one.
/// A symbolic link is left alone, and every refusal is ignored.
fn apply(path: &Path, uid: Option<u32>, gid: Option<u32>, new_mode: impl FnOnce(u32) -> u32) {
    // Both changes go through one descriptor: a link swapped in under the
    // name cannot redirect them to another file.
    let Ok(file) = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return;
    };
    let Ok(before) = file.metadata() else {
        return;
    };
    let uid = uid.filter(|uid| is_root() && *uid != before.uid());
    let gid = gid.filter(|gid| *gid != before.gid());
    let changed = (uid.is_some() || gid.is_some()) && fchown(&file, uid, gid).is_ok();
    let old = before.mode() & 0o7777;
    let mode = new_mode(old);
    // A change of owner clears the set-ID bits of a file, so they are
    // written again.
    if mode != old || (changed && old & 0o6000 != 0) {
        let _ = file.set_permissions(fs::Permissions::from_mode(mode));
    }
}

/// Adds `bits` and the portage group, and takes write access away from
/// other users.
// Portage: lib/portage/util/__init__.py, apply_permissions
pub fn grant_portage(path: &Path, bits: u32) {
    apply(path, None, crate::portage_gid(), |old| {
        (old | bits) & !0o002
    });
}

/// Gives `path` the portage group and exactly `mode`.
pub fn set_portage_group(path: &Path, mode: u32) {
    apply(path, None, crate::portage_gid(), |_| mode);
}

/// Gives `path` to the portage user (as root) and group, with exactly `mode`.
pub fn set_portage_owned(path: &Path, mode: u32) {
    apply(path, portage_uid(), crate::portage_gid(), |_| mode);
}

fn inherit_as(path: &Path, parent: &Path, owner_too: bool) {
    let (Ok(above), Ok(here)) = (fs::metadata(parent), fs::symlink_metadata(path)) else {
        return;
    };
    let bits = above.mode() & if here.is_dir() { 0o2070 } else { 0o060 };
    let uid = owner_too.then_some(above.uid());
    apply(path, uid, Some(above.gid()), |old| old | bits);
}

/// Gives `path` the group of `parent` and its group bits (a directory its
/// set-group-ID bit too).
// Portage: lib/portage/dbapi/bintree.py, _ensure_dir and _file_permissions
pub fn inherit(path: &Path, parent: &Path) {
    inherit_as(path, parent, false);
}

/// [`inherit`], and as root the owner of `parent` too.
// Portage: lib/portage/elog/mod_save.py, process
pub fn inherit_with_owner(path: &Path, parent: &Path) {
    inherit_as(path, parent, true);
}

/// Creates `dir` and the directories missing above it. Those created below
/// `base` take the group and group bits of `base`; others are left as made.
///
/// # Errors
///
/// A directory cannot be created.
// Portage: lib/portage/dbapi/bintree.py, _ensure_dir
pub fn create_dirs_inheriting(base: &Path, dir: &Path) -> io::Result<()> {
    for part in create_dirs_below(base, dir)? {
        inherit(part, base);
    }
    Ok(())
}

/// Creates `dir` and the directories missing above it, and returns those
/// created below `base`, outermost first.
fn create_dirs_below<'a>(base: &Path, dir: &'a Path) -> io::Result<Vec<&'a Path>> {
    let mut missing: Vec<&Path> = dir
        .ancestors()
        .take_while(|part| *part != base && part.starts_with(base) && !part.exists())
        .collect();
    fs::create_dir_all(dir)?;
    missing.reverse();
    Ok(missing)
}

/// Creates the dependency cache directory `dir` under `top`. `top` is opened
/// to the portage group with set-group-ID, and new directories below it get
/// group write.
///
/// # Errors
///
/// A directory cannot be created.
// Portage: lib/portage/dbapi/porttree.py, _init_cache_dirs;
// cache/fs_template.py, _ensure_dirs
pub fn create_depcache_dir(top: &Path, dir: &Path) -> io::Result<()> {
    fs::create_dir_all(top)?;
    grant_portage(top, 0o2070);
    for part in create_dirs_below(top, dir)? {
        grant_portage(part, 0o775);
    }
    Ok(())
}

/// Creates the distfiles directory for the portage group. One that exists is
/// left as the administrator set it.
///
/// # Errors
///
/// The directory cannot be created.
// Portage: lib/portage/package/ebuild/fetch.py, _ensure_distdir
pub fn create_distdir(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    grant_portage(dir, 0o775);
    Ok(())
}

/// Creates `dir` and opens the state directory it is or lies in, if any, to
/// the portage group.
///
/// # Errors
///
/// The directory cannot be created.
// Portage: lib/portage/package/ebuild/config.py, _init_dirs
pub fn create_state_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    for part in dir.ancestors() {
        for (state, bits) in STATE_DIRS {
            if part.ends_with(state) {
                grant_portage(part, bits);
            }
        }
    }
    Ok(())
}

/// [`create_state_dir`] for both state directories of `root`, ignoring any
/// that cannot be made.
pub fn ensure_state_dirs(root: &Path) {
    for (state, _) in STATE_DIRS {
        let _ = create_state_dir(&root.join(state));
    }
}

/// Gives `new` the owner, group and mode recorded in `old`.
// Portage: lib/portage/util/__init__.py, apply_stat_permissions
pub fn keep_from(new: &Path, old: &fs::Metadata) {
    let mode = old.mode() & 0o7777;
    apply(new, Some(old.uid()), Some(old.gid()), |_| mode);
}

/// Writes `data` to `path` through a temporary file and a rename, following
/// symbolic links. A file that is replaced keeps its owner, group and mode;
/// a new one gets `new_mode`, or what the umask leaves.
///
/// # Errors
///
/// The temporary file cannot be written or renamed over the target.
// Portage: lib/portage/util/__init__.py, atomic_ofstream
pub fn replace_keeping(path: &Path, data: &[u8], new_mode: Option<u32>) -> io::Result<()> {
    use std::io::Write as _;
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let (tmp, mut file) = create_sibling(&target)?;
    let result = (|| {
        file.write_all(data)?;
        drop(file);
        if let Ok(old) = fs::metadata(&target) {
            keep_from(&tmp, &old);
        } else if let Some(mode) = new_mode {
            fs::set_permissions(&tmp, fs::Permissions::from_mode(mode))?;
        }
        fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

/// A new empty file beside `target`.
fn create_sibling(target: &Path) -> io::Result<(PathBuf, fs::File)> {
    let mut number = 0u32;
    loop {
        let mut name = target.as_os_str().to_owned();
        name.push(format!(".{}.{number}", std::process::id()));
        let tmp = PathBuf::from(name);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
        {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(e) => return Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TempDir;
    use std::os::unix::fs::symlink;

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    fn set(path: &Path, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn file(path: &Path, bits: u32) {
        fs::write(path, "x").unwrap();
        set(path, bits);
    }

    #[test]
    fn grant_adds_bits_and_takes_world_write_away() {
        let dir = TempDir::new("portage-util-perms-grant");
        let path = dir.path().join("f");
        file(&path, 0o602);
        grant_portage(&path, 0o664);
        assert_eq!(mode(&path), 0o664);
    }

    #[test]
    fn a_symlink_is_not_followed() {
        let dir = TempDir::new("portage-util-perms-link");
        let (target, link) = (dir.path().join("t"), dir.path().join("l"));
        file(&target, 0o600);
        symlink(&target, &link).unwrap();
        grant_portage(&link, 0o664);
        set_portage_owned(&link, 0o660);
        inherit(&link, dir.path());
        assert_eq!(mode(&target), 0o600);
    }

    #[test]
    fn exact_modes_replace_the_old_bits() {
        let dir = TempDir::new("portage-util-perms-exact");
        let path = dir.path().join("f");
        file(&path, 0o777);
        set_portage_owned(&path, 0o660);
        assert_eq!(mode(&path), 0o660);
        set_portage_group(&path, 0o664);
        assert_eq!(mode(&path), 0o664);
    }

    #[test]
    fn inherit_takes_only_the_group_bits_of_the_parent() {
        let dir = TempDir::new("portage-util-perms-inherit");
        let base = dir.path().join("base");
        fs::create_dir(&base).unwrap();
        set(&base, 0o2775);
        let path = base.join("f");
        file(&path, 0o604);
        inherit(&path, &base);
        assert_eq!(mode(&path), 0o664);
        let sub = base.join("a/b");
        create_dirs_inheriting(&base, &sub).unwrap();
        assert_eq!(mode(&sub) & 0o2070, 0o2070);
        assert_eq!(mode(&base.join("a")) & 0o2070, 0o2070);
    }

    #[test]
    fn inheriting_leaves_existing_directories_alone() {
        let dir = TempDir::new("portage-util-perms-existing");
        let base = dir.path().join("base");
        fs::create_dir_all(base.join("a")).unwrap();
        set(&base, 0o2775);
        set(&base.join("a"), 0o700);
        create_dirs_inheriting(&base, &base.join("a/b")).unwrap();
        assert_eq!(mode(&base.join("a")), 0o700);
    }

    #[test]
    fn only_a_new_distdir_is_touched() {
        let dir = TempDir::new("portage-util-perms-distdir");
        let new = dir.path().join("new");
        create_distdir(&new).unwrap();
        assert_eq!(mode(&new) & 0o777, 0o775);
        set(&new, 0o700);
        create_distdir(&new).unwrap();
        assert_eq!(mode(&new), 0o700);
    }

    #[test]
    fn state_directories_are_adjusted_even_when_present() {
        let dir = TempDir::new("portage-util-perms-state");
        let private = dir.path().join("var/lib/portage");
        fs::create_dir_all(&private).unwrap();
        set(&private, 0o702);
        ensure_state_dirs(dir.path());
        assert_eq!(mode(&private), 0o2750);
        assert_eq!(mode(&dir.path().join("var/cache/edb")) & 0o757, 0o755);
        set(&private, 0o700);
        create_state_dir(&private.join("sub")).unwrap();
        assert_eq!(mode(&private), 0o2750);
    }

    #[test]
    fn replacing_keeps_mode_and_group_and_follows_a_link() {
        let dir = TempDir::new("portage-util-perms-replace");
        let (target, link) = (dir.path().join("t"), dir.path().join("l"));
        file(&target, 0o640);
        symlink(&target, &link).unwrap();
        let gid = fs::metadata(&target).unwrap().gid();
        replace_keeping(&link, b"new", None).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert!(link.is_symlink());
        assert_eq!(mode(&target), 0o640);
        assert_eq!(fs::metadata(&target).unwrap().gid(), gid);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "no leftover");
    }

    #[test]
    fn a_new_file_gets_the_mode_asked_for() {
        let dir = TempDir::new("portage-util-perms-new");
        let path = dir.path().join("f");
        replace_keeping(&path, b"x", Some(0o644)).unwrap();
        assert_eq!(mode(&path), 0o644);
    }
}
