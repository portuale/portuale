//! The overlay skeleton: `layout.conf`, `repo_name` and the links to the main
//! tree, written only under the root.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::plan::{Opts, packages};
use super::tuple::Target;
use super::{LAYOUT_CONF, MAIN_TREE, OVERLAY_NAME};
use crate::common::{Common, Output};
use crate::json;

/// Creates the overlay skeleton under the root: `layout.conf`, `repo_name` and
/// the links to the main tree. Everything is checked before the first write.
pub(super) fn init_overlay(
    common: &Common,
    t: &Target,
    o: &Opts,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let json_out = common.output == Output::Json;
    let root = &common.root;
    let ov = root.join(o.overlay.trim_start_matches('/'));
    let cat = t.category();
    let files = [
        (ov.join("metadata/layout.conf"), LAYOUT_CONF.to_string()),
        (ov.join("profiles/repo_name"), format!("{OVERLAY_NAME}\n")),
    ];
    let links: Vec<(PathBuf, String, PathBuf)> = packages(t, o)
        .iter()
        .map(|(pn, c, n)| {
            (
                ov.join(&cat).join(pn),
                format!("{MAIN_TREE}/{c}/{n}"),
                root.join(MAIN_TREE.trim_start_matches('/')).join(c).join(n),
            )
        })
        .collect();
    // Preflight: nothing is written when any of this fails.
    let mut problems = Vec::new();
    for dir in [ov.join("metadata"), ov.join("profiles"), ov.join(&cat)] {
        if let Err(e) = inside(root, &dir) {
            problems.push(e);
        }
    }
    let repo_name = ov.join("profiles/repo_name");
    if let Ok(old) = fs::read_to_string(&repo_name)
        && old.trim() != OVERLAY_NAME
    {
        problems.push(format!(
            "{}: holds '{}', not '{OVERLAY_NAME}'",
            repo_name.display(),
            old.trim()
        ));
    }
    for (path, to, source) in &links {
        if !source.is_dir() {
            problems.push(format!(
                "{}: not in the main tree, cannot link {}",
                source.display(),
                path.display()
            ));
        }
        match fs::read_link(path) {
            Ok(old) if old.to_str() != Some(to.as_str()) => problems.push(format!(
                "{}: a link to {} already, expected {to}",
                path.display(),
                old.display()
            )),
            Err(_) if fs::symlink_metadata(path).is_ok() => {
                problems.push(format!("{}: exists and is not a link", path.display()));
            }
            _ => {}
        }
    }
    for (path, _) in &files {
        if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
            problems.push(format!("{}: is a directory", path.display()));
        }
    }
    if !problems.is_empty() {
        for p in &problems {
            let _ = writeln!(err, "crossdev: {p}");
        }
        let _ = writeln!(err, "crossdev: --init-overlay refused, nothing was written");
        return crate::EXIT_ERROR;
    }
    let mut report = |what: &str, path: &Path| {
        if json_out {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("kind", json::string("init")),
                    ("result", json::string(what)),
                    ("path", json::string(&path.display().to_string())),
                ])
            );
        } else {
            let _ = writeln!(out, "init {what} {}", path.display());
        }
    };
    for (path, text) in &files {
        // An existing file is left as the owner has it.
        if path.exists() {
            report("kept", path);
            continue;
        }
        if let Err(e) = write_new(path, text) {
            let _ = writeln!(err, "crossdev: {e}");
            return 1;
        }
        report("wrote", path);
    }
    for (path, to, _) in &links {
        if fs::read_link(path).is_ok() {
            report("kept", path);
            continue;
        }
        let made = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| symlink(to, path));
        if let Err(e) = made {
            let _ = writeln!(err, "crossdev: {}: {e}", path.display());
            return 1;
        }
        report("linked", path);
    }
    0
}

/// Refuses `dir` when its deepest existing part resolves outside `root`.
pub(super) fn inside(root: &Path, dir: &Path) -> Result<(), String> {
    let mut at = dir;
    while fs::symlink_metadata(at).is_err() {
        at = match at.parent() {
            Some(p) => p,
            None => break,
        };
    }
    let real = fs::canonicalize(at).map_err(|e| format!("{}: {e}", at.display()))?;
    let base = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if real.starts_with(&base) {
        Ok(())
    } else {
        Err(format!(
            "{}: a link that leaves the root ({}), refusing to write",
            dir.display(),
            real.display()
        ))
    }
}

/// Writes a file through a temporary file next to it, then one rename.
pub(super) fn write_new(path: &Path, text: &str) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".crossdev-tmp");
    let tmp = path.with_file_name(name);
    let _ = fs::remove_file(&tmp);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
}
