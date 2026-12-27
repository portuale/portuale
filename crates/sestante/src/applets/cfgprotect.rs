//! The config-protect engine shared by `etc-update` and `dispatch-conf`:
//! finds the `._cfgNNNN_<name>` files a merge left beside protected files,
//! groups them by target, and replaces or removes them safely.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, lchown, symlink};
use std::path::{Component, Path, PathBuf};

use crate::common::Common;

/// Directories scanned when neither the command line nor `CONFIG_PROTECT` names any.
const DEFAULT_PROTECT: &str = "/etc";

/// One protected file with the updates waiting for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pending {
    /// The file the updates are for (it may not exist yet), with no
    /// directory link in its path.
    pub target: PathBuf,
    /// The path the scan found it under, which may go through directory links.
    pub name: PathBuf,
    /// The updates, oldest first: `(number, path of the ._cfg file)`.
    pub versions: Vec<(u32, PathBuf)>,
    /// The target is under `CONFIG_PROTECT_MASK`.
    pub masked: bool,
}

/// What a path holds, read without following links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Node {
    /// A regular file and its bytes.
    File(Vec<u8>),
    /// A symbolic link and its text.
    Link(OsString),
    /// Nothing there.
    Missing,
}

impl Node {
    /// True when `self` and `other` are the same kind with the same content.
    pub(super) fn same(&self, other: &Node) -> bool {
        self == other
    }

    /// True when the two differ only in blank lines, comments and white
    /// space (files), or are the same link. A link and a file are never
    /// trivially the same.
    pub(super) fn trivially_same(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::File(a), Node::File(b)) => trivially_same(a, b),
            (Node::Link(a), Node::Link(b)) => a == b,
            _ => false,
        }
    }

    /// True when the two differ only in blank and comment lines (files), or
    /// are the same link. A link and a file are never the same.
    pub(super) fn comments_only(&self, other: &Node) -> bool {
        match (self, other) {
            (Node::File(a), Node::File(b)) => comments_only(a, b),
            (Node::Link(a), Node::Link(b)) => a == b,
            _ => false,
        }
    }

    /// The bytes of a regular file.
    pub(super) fn bytes(&self) -> Option<&[u8]> {
        match self {
            Node::File(b) => Some(b),
            _ => None,
        }
    }
}

/// Reads `path` as a [`Node`]: a link by its text, a regular file by its
/// bytes, a missing path as `Missing`. The path is never followed.
///
/// # Errors
/// The path is a directory, fifo or device, or an I/O error.
pub(super) fn read_node(path: &Path) -> Result<Node, String> {
    let fail = |e: std::io::Error| format!("{}: {e}", path.display());
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Node::Missing),
        Err(e) => return Err(fail(e)),
    };
    if meta.file_type().is_symlink() {
        Ok(Node::Link(
            fs::read_link(path).map_err(fail)?.into_os_string(),
        ))
    } else if meta.is_file() {
        Ok(Node::File(fs::read(path).map_err(fail)?))
    } else {
        Err(format!(
            "{}: not a regular file or a symbolic link",
            path.display()
        ))
    }
}

/// True when `path` is a regular file; a link, even to a file, is not.
pub(super) fn is_regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// True when the relative link `text`, placed in `dir` below `root`, climbs
/// above `root`. An absolute text is read in the root's own namespace.
fn link_leaves_root(root: &Path, dir: &Path, text: &Path) -> bool {
    let mut depth =
        i64::try_from(dir.strip_prefix(root).map_or(0, |r| r.components().count())).unwrap_or(0);
    for c in text.components() {
        match c {
            Component::RootDir | Component::Prefix(_) => return false,
            Component::ParentDir => depth -= 1,
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
        }
        if depth < 0 {
            return true;
        }
    }
    false
}

/// What was found and what was left alone.
#[derive(Debug, Default)]
pub(super) struct Scan {
    pub pending: Vec<Pending>,
    /// Updates that are not handled, with the reason.
    pub skipped: Vec<(PathBuf, &'static str)>,
}

/// The directories to scan, as paths below the root: `paths` if any, else
/// `$CONFIG_PROTECT`, else `/etc`.
pub(super) fn protect_dirs(paths: &[String]) -> Vec<String> {
    if !paths.is_empty() {
        return paths.to_vec();
    }
    let dirs = env_list("CONFIG_PROTECT");
    if dirs.is_empty() {
        vec![DEFAULT_PROTECT.to_string()]
    } else {
        dirs
    }
}

/// The mask directories: `extra` and `$CONFIG_PROTECT_MASK`.
pub(super) fn mask_dirs(extra: &[String]) -> Vec<String> {
    extra
        .iter()
        .cloned()
        .chain(env_list("CONFIG_PROTECT_MASK"))
        .collect()
}

/// The scan directories and masks of `dispatch-conf` and `etc-update`.
pub(super) struct ProtectSettings {
    pub dirs: Vec<String>,
    pub masks: Vec<String>,
}

/// The settings from `make.conf` and the stack under it, plus the command
/// line: `paths` wins for the scan directories, else `CONFIG_PROTECT`, else
/// `/etc`; masks are `extra_masks` plus `CONFIG_PROTECT_MASK`.
pub(super) fn protect_settings(
    common: &Common,
    paths: &[String],
    extra_masks: &[String],
) -> ProtectSettings {
    let root = config_root(common);
    let config = super::useflags::settings_config(&root, &common.root);
    let dirs = if !paths.is_empty() {
        paths.to_vec()
    } else if let Some(dirs) = config.resolved_incremental("CONFIG_PROTECT") {
        dirs
    } else {
        let env = env_list("CONFIG_PROTECT");
        if env.is_empty() {
            vec![DEFAULT_PROTECT.to_string()]
        } else {
            env
        }
    };
    let base_masks = config
        .resolved_incremental("CONFIG_PROTECT_MASK")
        .unwrap_or_else(|| env_list("CONFIG_PROTECT_MASK"));
    let masks = extra_masks.iter().cloned().chain(base_masks).collect();
    ProtectSettings { dirs, masks }
}

/// The root whose `etc/portage` holds the settings: `PORTAGE_CONFIGROOT`
/// when set, else `--root`/`/`; a target `ROOT` from the environment with no
/// `etc/portage` of its own uses Portage's default config root `/`.
pub(super) fn config_root(common: &Common) -> PathBuf {
    if let Some(v) = std::env::var_os("PORTAGE_CONFIGROOT").filter(|v| !v.is_empty()) {
        return PathBuf::from(v);
    }
    let from_env = std::env::var_os("ROOT").is_some_and(|r| Path::new(&r) == common.root.as_path());
    if from_env && !common.root.join("etc/portage").exists() {
        PathBuf::from("/")
    } else {
        common.root.clone()
    }
}

/// One `CONFIG_PROTECT`-style variable from the process environment.
fn env_list(key: &str) -> Vec<String> {
    std::env::var(key)
        .unwrap_or_default()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// Splits `._cfgNNNN_name` into the number and the name.
fn parse_cfg_name(name: &str) -> Option<(u32, &str)> {
    let rest = name.strip_prefix("._cfg")?;
    let (num, target) = rest.split_once('_')?;
    if num.len() != 4 || !num.bytes().all(|b| b.is_ascii_digit()) || target.is_empty() {
        return None;
    }
    Some((num.parse().ok()?, target))
}

/// The most links followed to resolve one path.
const MAX_LINKS: usize = 40;

/// Finds the pending updates below `paths` (paths below the root) and tells
/// which are masked by `masks`. A directory is scanned recursively; a file
/// path scans only updates for its basename in its directory. Directory links
/// are followed as if the root were `/`, and each directory is scanned once.
///
/// # Errors
/// The root cannot be resolved.
pub(super) fn scan(common: &Common, paths: &[String], masks: &[String]) -> Result<Scan, String> {
    let root =
        fs::canonicalize(&common.root).map_err(|e| format!("{}: {e}", common.root.display()))?;
    let mut walk = Walk {
        masks: masks.iter().map(|m| below(&root, m)).collect(),
        root,
        seen: BTreeSet::new(),
        links: VecDeque::new(),
        found: BTreeMap::new(),
        skipped: Vec::new(),
    };
    for d in paths {
        let top = below(&walk.root, d);
        if let Some(real) = resolve_dir(&walk.root, &top) {
            walk.dir(&real, &top);
        } else if let Some(parent) = top.parent()
            && let Some(base) = top.file_name().and_then(|n| n.to_str())
            && let Some(real) = resolve_dir(&walk.root, parent)
        {
            walk.target(&real, parent, base);
        }
    }
    // Links wait until the plain directories are done, so a file reachable
    // both ways keeps its own path.
    while let Some((real, name)) = walk.links.pop_front() {
        walk.dir(&real, &name);
    }
    let Walk {
        found, mut skipped, ..
    } = walk;
    skipped.sort();
    skipped.dedup();
    let mut pending: Vec<Pending> = found.into_values().collect();
    for p in &mut pending {
        p.versions.sort();
    }
    Ok(Scan { pending, skipped })
}

/// The directory `path` (below `root`) leads to, with every link read as if
/// `root` were `/`: an absolute text starts at the root and `..` stops there.
/// `None` when it is not a directory or the links do not end.
fn resolve_dir(root: &Path, path: &Path) -> Option<PathBuf> {
    let parts = |p: &Path| -> Vec<OsString> {
        p.components()
            .map(|c| c.as_os_str().to_os_string())
            .collect()
    };
    let mut todo: VecDeque<OsString> = parts(path.strip_prefix(root).ok()?).into();
    let mut real = root.to_path_buf();
    let mut links = 0;
    while let Some(part) = todo.pop_front() {
        if part == "/" {
            real = root.to_path_buf();
        } else if part == ".." {
            if real != root {
                real.pop();
            }
        } else if part != "." {
            let next = real.join(&part);
            if fs::symlink_metadata(&next).ok()?.is_symlink() {
                links += 1;
                if links > MAX_LINKS {
                    return None;
                }
                for p in parts(&fs::read_link(&next).ok()?).into_iter().rev() {
                    todo.push_front(p);
                }
            } else {
                real = next;
            }
        }
    }
    real.is_dir().then_some(real)
}

/// `path` (absolute or not) placed below `root`, without any `..` escape.
fn below(root: &Path, path: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for c in Path::new(path).components() {
        match c {
            Component::Normal(n) => out.push(n),
            Component::ParentDir if out != root => {
                out.pop();
            }
            _ => {}
        }
    }
    out
}

/// The state of one scan.
struct Walk {
    root: PathBuf,
    masks: Vec<PathBuf>,
    /// The directories already scanned, without links.
    seen: BTreeSet<PathBuf>,
    /// Directory links still to scan: where they lead, and their own path.
    links: VecDeque<(PathBuf, PathBuf)>,
    found: BTreeMap<PathBuf, Pending>,
    skipped: Vec<(PathBuf, &'static str)>,
}

impl Walk {
    /// Scans the directory `dir`, reached under the path `name`.
    fn dir(&mut self, dir: &Path, name: &Path) {
        if !self.seen.insert(dir.to_path_buf()) {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for e in entries {
            self.entry(dir, name, &e.file_name());
        }
    }

    /// Handles one entry of `dir`: enters a directory, queues a directory
    /// link, records an update.
    fn entry(&mut self, dir: &Path, name: &Path, file: &OsString) {
        let path = dir.join(file);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return;
        };
        let text = file.to_string_lossy();
        // The original prunes hidden directories (`-name '.*' -type d
        // -prune`), so version-control metadata is not entered during the
        // recursion. A hidden link is left alone too.
        // Portage: /usr/sbin/etc-update scan(), bin/dispatch-conf grind()
        let hidden = text.starts_with('.');
        if meta.is_dir() {
            if !hidden {
                self.dir(&path, &name.join(file));
            }
            return;
        }
        if parse_cfg_name(&text).is_none() {
            if meta.is_symlink()
                && !hidden
                && let Some(real) = resolve_dir(&self.root, &path)
                // A link back to a parent would widen the scan above itself.
                && !dir.starts_with(&real)
            {
                self.links.push_back((real, name.join(file)));
            }
            return;
        }
        self.record(dir, name, file);
    }

    /// Scans `dir` for updates of `base` only (a file path argument),
    /// without entering subdirectories.
    fn target(&mut self, dir: &Path, name: &Path, base: &str) {
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for e in entries {
            let file = e.file_name();
            let text = file.to_string_lossy();
            let Some((_, target_name)) = parse_cfg_name(&text) else {
                continue;
            };
            if target_name != base {
                continue;
            }
            let ok = fs::symlink_metadata(dir.join(&file)).is_ok_and(|m| !m.is_dir());
            if ok {
                self.record(dir, name, &file);
            }
        }
    }

    /// Validates one update path and records it under its target.
    fn record(&mut self, dir: &Path, name: &Path, file: &OsString) {
        let path = dir.join(file);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return;
        };
        let text = file.to_string_lossy();
        let Some((num, target_name)) = parse_cfg_name(&text) else {
            return;
        };
        if meta.is_symlink() {
            let leaves = fs::read_link(&path).is_ok_and(|t| link_leaves_root(&self.root, dir, &t));
            if leaves {
                self.skipped.push((path, "link leaves the root"));
                return;
            }
        } else if !meta.is_file() {
            self.skipped.push((path, "update is not a regular file"));
            return;
        }
        let target = dir.join(target_name);
        match fs::symlink_metadata(&target) {
            Ok(t) if !t.is_symlink() && !t.is_file() => {
                self.skipped.push((path, "target is not a regular file"));
                return;
            }
            _ => {}
        }
        let masked = self.masks.iter().any(|m| name.starts_with(m));
        let pend = self.found.entry(target.clone()).or_insert_with(|| Pending {
            target,
            name: name.join(target_name),
            versions: Vec::new(),
            masked,
        });
        if !pend.versions.iter().any(|(_, p)| p == &path) {
            pend.versions.push((num, path));
        }
    }
}

/// True when `new` and `old` differ only in blank lines, comment lines and
/// the amount of white space.
pub(super) fn trivially_same(new: &[u8], old: &[u8]) -> bool {
    if new == old {
        return true;
    }
    let (Ok(new), Ok(old)) = (std::str::from_utf8(new), std::str::from_utf8(old)) else {
        return false;
    };
    significant(new) == significant(old)
}

/// The lines that matter: white space collapsed, blank and comment lines dropped.
fn significant(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// True when `new` and `old` differ only in blank and comment lines; a
/// content line is compared verbatim, indentation included.
fn comments_only(new: &[u8], old: &[u8]) -> bool {
    if new == old {
        return true;
    }
    let (Ok(new), Ok(old)) = (std::str::from_utf8(new), std::str::from_utf8(old)) else {
        return false;
    };
    content_lines(new) == content_lines(old)
}

/// The lines that are neither blank nor comments, exactly as written.
fn content_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.is_empty() && !t.starts_with('#')
        })
        .collect()
}

/// The scratch sibling of `dest` (`dest.sestante-tmp`), used by
/// [`write_atomic`] and the `dispatch-conf` merge command so both agree on
/// the name and a leftover one can be removed.
pub(super) fn tmp_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".sestante-tmp");
    dest.with_file_name(name)
}

/// Writes `bytes` to `dest` through a temporary file in the same directory
/// and one rename. The new file takes `mode` and, if given, `owner`
/// (uid, gid); a failed ownership change is ignored (not root).
///
/// # Errors
/// Any I/O error; the temporary file is removed first.
pub(super) fn write_atomic(
    dest: &Path,
    bytes: &[u8],
    mode: u32,
    owner: Option<(u32, u32)>,
) -> Result<(), String> {
    let tmp = tmp_path(dest);
    let _ = fs::remove_file(&tmp);
    let done = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        if let Some((u, g)) = owner {
            let _ = std::os::unix::fs::chown(&tmp, Some(u), Some(g));
        }
        fs::set_permissions(&tmp, fs::Permissions::from_mode(mode & 0o7777))?;
        fs::rename(&tmp, dest)
    })();
    done.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", dest.display())
    })
}

/// Writes the link `text` at `dest` through a temporary link beside it and
/// one rename, so a link or file already at `dest` is replaced and never
/// followed. The new link is owned by `owner` (uid, gid) when given; a failed
/// ownership change is ignored (not root).
///
/// # Errors
/// Any I/O error; the temporary link is removed first.
pub(super) fn write_link_atomic(
    dest: &Path,
    text: &OsString,
    owner: Option<(u32, u32)>,
) -> Result<(), String> {
    let tmp = tmp_path(dest);
    let _ = fs::remove_file(&tmp);
    let done = (|| -> std::io::Result<()> {
        symlink(text, &tmp)?;
        if let Some((u, g)) = owner {
            let _ = lchown(&tmp, Some(u), Some(g));
        }
        fs::rename(&tmp, dest)
    })();
    done.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", dest.display())
    })
}

/// Makes `new_cfg` the content of `target` without removing `new_cfg`: the
/// target's mode and owner are kept (the update's when the target is new or a
/// link). A link update is installed as a link and a link target is replaced,
/// never followed. `install` is this plus `discard`; `dispatch-conf` uses
/// this directly when the source is a merged file, which `discard` refuses.
/// Reports one `file_changed` event for `target` after the rename.
///
/// # Errors
/// The target is a directory or another special file, or an I/O error.
pub(super) fn install_keep(new_cfg: &Path, target: &Path) -> Result<(), String> {
    let new = read_node(new_cfg)?;
    let cur = fs::symlink_metadata(target).ok();
    if cur
        .as_ref()
        .is_some_and(|m| !m.is_file() && !m.file_type().is_symlink())
    {
        return Err(format!("{}: not a regular file", target.display()));
    }
    let from_update = || -> Result<_, String> {
        let m = fs::symlink_metadata(new_cfg).map_err(|e| format!("{}: {e}", new_cfg.display()))?;
        Ok((m.mode(), Some((m.uid(), m.gid()))))
    };
    match new {
        Node::File(bytes) => {
            let (mode, owner) = match &cur {
                Some(m) if m.is_file() => (m.mode(), Some((m.uid(), m.gid()))),
                _ => from_update()?,
            };
            write_atomic(target, &bytes, mode, owner)?;
        }
        Node::Link(text) => {
            let owner = match &cur {
                Some(m) => Some((m.uid(), m.gid())),
                None => from_update()?.1,
            };
            write_link_atomic(target, &text, owner)?;
        }
        Node::Missing => return Err(format!("{}: no such update", new_cfg.display())),
    }
    crate::events::file_changed(target);
    Ok(())
}

/// Makes `new_cfg` the content of `target`: the target's mode and owner are
/// kept (the update's when the target is new), then the update is removed.
///
/// # Errors
/// As [`install_keep`], or the update cannot be removed.
pub(super) fn install(new_cfg: &Path, target: &Path) -> Result<(), String> {
    install_keep(new_cfg, target)?;
    discard(new_cfg)
}

/// Removes one update file; only a `._cfgNNNN_` name is ever removed.
///
/// # Errors
/// The name is not an update name, or the unlink failed.
pub(super) fn discard(cfg: &Path) -> Result<(), String> {
    let ok = cfg
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| parse_cfg_name(n).is_some());
    if !ok {
        return Err(format!("{}: not an update file", cfg.display()));
    }
    fs::remove_file(cfg).map_err(|e| format!("{}: {e}", cfg.display()))
}

/// `path` as shown to the user: below the root, with a leading slash.
pub(super) fn shown(common: &Common, path: &Path) -> String {
    let root = fs::canonicalize(&common.root).unwrap_or_else(|_| common.root.clone());
    match path.strip_prefix(&root) {
        Ok(r) => format!("/{}", r.display()),
        Err(_) => path.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_parsed_strictly() {
        assert_eq!(parse_cfg_name("._cfg0003_fstab"), Some((3, "fstab")));
        assert_eq!(parse_cfg_name("._cfg0003_a_b"), Some((3, "a_b")));
        assert_eq!(parse_cfg_name("._cfg003_fstab"), None);
        assert_eq!(parse_cfg_name("._cfgabcd_fstab"), None);
        assert_eq!(parse_cfg_name("._cfg0003_"), None);
        assert_eq!(parse_cfg_name("fstab"), None);
    }

    #[test]
    fn trivial_means_only_comments_and_space() {
        assert!(trivially_same(b"a  b\n# x\n\nc\n", b"a b\nc\n# y\n"));
        assert!(!trivially_same(b"a b\n", b"a c\n"));
        assert!(!trivially_same(b"\xff", b"\xfe"));
    }

    #[test]
    fn comments_and_blanks_are_not_indentation_changes() {
        assert!(comments_only(b"a:\n  b: 1\n", b"# x\n\na:\n  b: 1\n# y\n"));
        assert!(!comments_only(
            b"a:\n  b: 1\n  c: 2\n",
            b"a:\n  b: 1\nc: 2\n"
        ));
        assert!(!comments_only(b"a  b\n", b"a b\n"));
        assert!(!comments_only(b"\xff", b"\xfe"));
    }

    #[test]
    fn below_drops_escapes() {
        assert_eq!(
            below(Path::new("/r"), "/etc/../../x"),
            PathBuf::from("/r/x")
        );
    }
}
