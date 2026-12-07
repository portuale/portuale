//! `--clean`: unmerge what `--execute` built, then remove the files it wrote
//! and the progress marker. Nothing outside the root is touched.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::exec::{ExecEnv, marker, package_of, read_marker};
use super::overlay::{inside, write_new};
use super::tuple::Target;
use super::{LAYOUT_CONF, OVERLAY_NAME};
use crate::json;

/// One removal, in the order it happens.
enum Work {
    /// A cross atom the child `portuale emerge --unmerge` removes.
    Unmerge(String),
    /// A file, a link or an empty directory.
    Remove(PathBuf),
    /// A line to drop from the overlay's `profiles/categories`.
    DropCategoryLine { path: PathBuf, line: String },
}

/// Lists or removes the target's packages and files. Without `yes` it only
/// lists, and a target with nothing left says so.
///
/// # Errors
/// A path resolves outside the root, the marker cannot be read, a file
/// cannot be removed, or a child `portuale emerge --unmerge` fails.
pub(super) fn clean(
    env: &ExecEnv,
    target: &Target,
    yes: bool,
    out: &mut dyn Write,
) -> Result<(), String> {
    let work = removals(env, target)?;
    if work.is_empty() {
        report_nothing(env, out);
        return Ok(());
    }
    preflight(&env.root, &work)?;
    for item in &work {
        report(env, item, out);
    }
    if !yes {
        return Ok(());
    }
    for item in &work {
        apply(env, item)?;
    }
    prune(env, target);
    Ok(())
}

/// Everything a clean would remove: the packages in reverse build order, then
/// the overlay links and files, the target's configuration and the marker.
fn removals(env: &ExecEnv, target: &Target) -> Result<Vec<Work>, String> {
    let root = &env.root;
    let cat = target.category();
    let done = read_marker(root, &target.tuple)?;
    let db = portage_vdb::for_root(root);
    let installed: Vec<String> = db
        .category_entries(&cat)
        .map_err(|e| format!("{cat}: {e}"))?
        .iter()
        .map(|pf| package_name(pf).to_string())
        .collect();
    let have_vdb = !installed.is_empty();
    let mut work = Vec::new();

    // A finished marker or a VDB category says the target was built; only then
    // are packages unmerged. A package that appears in several steps is
    // unmerged once, at its last appearance. When the VDB can be read, only a
    // package it still holds is unmerged, so a removed or never-installed atom
    // does not fail the clean.
    if !done.is_empty() || have_vdb {
        let mut seen: Vec<String> = Vec::new();
        for (name, atom) in env.emerge.iter().rev() {
            if !done.is_empty() && !done.iter().any(|d| d == name) {
                continue;
            }
            let pn = package_of(atom).to_string();
            if seen.contains(&pn) {
                continue;
            }
            if have_vdb && !installed.iter().any(|p| p == &pn) {
                continue;
            }
            seen.push(pn.clone());
            work.push(Work::Unmerge(format!("{cat}/{pn}")));
        }
    }

    let ov = root.join(env.overlay.trim_start_matches('/'));
    let ov_inside = inside(root, &ov).is_ok();
    let cat_dir = ov.join(&cat);
    let mut links = Vec::new();
    if ov_inside && let Ok(entries) = fs::read_dir(&cat_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
                links.push(path);
            }
        }
    }
    links.sort();
    work.extend(links.into_iter().map(Work::Remove));

    // The target's category in the overlay list: drop its line, or the file
    // when the line is all it holds.
    let categories = ov.join("profiles/categories");
    if ov_inside && let Ok(text) = fs::read_to_string(&categories) {
        let lines: Vec<&str> = text.lines().collect();
        let ours = lines.iter().any(|l| l.trim() == cat);
        let other = lines
            .iter()
            .any(|l| !l.trim().is_empty() && l.trim() != cat);
        if ours && !other {
            work.push(Work::Remove(categories));
        } else if ours {
            work.push(Work::DropCategoryLine {
                path: categories,
                line: cat.clone(),
            });
        }
    }

    // The overlay files `--init-overlay` wrote, only while they still hold its
    // own text: a file the owner changed is not ours to delete. Nothing is read
    // through a path that resolves outside the root.
    if ov_inside {
        let layout = ov.join("metadata/layout.conf");
        if fs::read_to_string(&layout).is_ok_and(|t| t.trim_end() == LAYOUT_CONF.trim_end()) {
            work.push(Work::Remove(layout));
        }
        let repo_name = ov.join("profiles/repo_name");
        if fs::read_to_string(&repo_name).is_ok_and(|t| t.trim() == OVERLAY_NAME) {
            work.push(Work::Remove(repo_name));
        }
    }

    if inside(root, &root.join("etc/portage")).is_ok() {
        for dir in ["package.accept_keywords", "package.mask", "package.use"] {
            let path = root.join("etc/portage").join(dir).join(&cat);
            if fs::symlink_metadata(&path).is_ok() {
                work.push(Work::Remove(path));
            }
        }
        // The per-package environment: this target's mapping lines (the file
        // may hold other lines) and its env directory.
        let mapping = root.join("etc/portage/package.env").join(&cat);
        if let Ok(text) = fs::read_to_string(&mapping) {
            for line in text.lines().filter(|l| l.starts_with(&format!("{cat}/"))) {
                work.push(Work::DropCategoryLine {
                    path: mapping.clone(),
                    line: line.trim().to_string(),
                });
            }
        }
        let env_dir = root.join("etc/portage/env").join(&cat);
        if let Ok(entries) = fs::read_dir(&env_dir) {
            let mut confs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "conf"))
                .collect();
            confs.sort();
            work.extend(confs.into_iter().map(Work::Remove));
            work.push(Work::Remove(env_dir));
        }
        let conf = root.join("etc/portage/repos.conf/crossdev.conf");
        // The location is host-absolute and names the overlay under the root
        // (matching what `--execute` writes).
        let overlay = super::exec::overlay_location(root, &env.overlay);
        if fs::read_to_string(&conf)
            .is_ok_and(|t| t.contains(&format!("location = {}", overlay.display())))
        {
            work.push(Work::Remove(conf));
        }
    }

    // The progress marker goes last, once its work is gone.
    let done_file = marker(root, &target.tuple);
    if fs::symlink_metadata(&done_file).is_ok() {
        work.push(Work::Remove(done_file));
    }
    Ok(work)
}

/// The package name of a `PF` (`binutils-2.42` -> `binutils`).
fn package_name(pf: &str) -> &str {
    for (i, _) in pf.match_indices('-') {
        if pf[i + 1..].starts_with(|c: char| c.is_ascii_digit()) {
            return &pf[..i];
        }
    }
    pf
}

/// Refuses every path whose directory resolves outside the root before
/// anything is removed. A link's own target is not followed: removing it never
/// writes through it, and a dangling link must still be removable.
fn preflight(root: &Path, work: &[Work]) -> Result<(), String> {
    let mut problems = Vec::new();
    for path in work.iter().filter_map(|w| match w {
        Work::Remove(path) => Some(path),
        Work::DropCategoryLine { path, .. } => Some(path),
        Work::Unmerge(_) => None,
    }) {
        let check = match fs::symlink_metadata(path) {
            Ok(m) if m.file_type().is_symlink() => path.parent().unwrap_or(path),
            _ => path,
        };
        if let Err(e) = inside(root, check) {
            problems.push(e);
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

fn report_nothing(env: &ExecEnv, out: &mut dyn Write) {
    let _ = if env.json {
        writeln!(
            out,
            "{}",
            json::object(&[
                ("kind", json::string("clean")),
                ("result", json::string("nothing to remove")),
            ])
        )
    } else {
        writeln!(out, "nothing to remove")
    };
}

fn report(env: &ExecEnv, item: &Work, out: &mut dyn Write) {
    let _ = match item {
        Work::Unmerge(atom) => {
            if env.json {
                writeln!(
                    out,
                    "{}",
                    json::object(&[
                        ("kind", json::string("unmerge")),
                        ("atom", json::string(atom)),
                    ])
                )
            } else {
                writeln!(out, "unmerge {atom}")
            }
        }
        Work::Remove(path) => {
            let path = path.display().to_string();
            if env.json {
                writeln!(
                    out,
                    "{}",
                    json::object(&[
                        ("kind", json::string("remove")),
                        ("path", json::string(&path)),
                    ])
                )
            } else {
                writeln!(out, "remove {path}")
            }
        }
        Work::DropCategoryLine { path, line } => {
            let path = path.display().to_string();
            if env.json {
                writeln!(
                    out,
                    "{}",
                    json::object(&[
                        ("kind", json::string("drop")),
                        ("line", json::string(line)),
                        ("path", json::string(&path)),
                    ])
                )
            } else {
                writeln!(out, "drop {line} from {path}")
            }
        }
    };
}

fn apply(env: &ExecEnv, item: &Work) -> Result<(), String> {
    match item {
        Work::Unmerge(atom) => unmerge(env, atom),
        Work::Remove(path) => remove_any(path),
        Work::DropCategoryLine { path, line } => drop_line(path, line),
    }
}

fn unmerge(env: &ExecEnv, atom: &str) -> Result<(), String> {
    let status = Command::new(&env.portuale)
        .arg("emerge")
        .arg("--unmerge")
        .arg(atom)
        .env("ROOT", &env.root)
        .env("PORTAGE_CONFIGROOT", &env.root)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| format!("{}: {e}", env.portuale.display()))?;
    if status.success() {
        return Ok(());
    }
    let how = status
        .code()
        .map_or_else(|| "on a signal".to_string(), |c| c.to_string());
    Err(format!("emerge --unmerge {atom}: exited {how}"))
}

/// Removes a file, a link, or a directory only when it is empty.
fn remove_any(path: &Path) -> Result<(), String> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    let removed = if meta.file_type().is_dir() {
        match fs::remove_dir(path) {
            Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => Ok(()),
            other => other,
        }
    } else {
        fs::remove_file(path)
    };
    removed.map_err(|e| format!("{}: {e}", path.display()))
}

fn drop_line(path: &Path, line: &str) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let kept: String = text
        .lines()
        .filter(|l| l.trim() != line)
        .map(|l| format!("{l}\n"))
        .collect();
    if kept.trim().is_empty() {
        fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
    } else {
        write_new(path, &kept)
    }
}

/// Removes every directory the clean emptied, deepest first.
fn prune(env: &ExecEnv, target: &Target) {
    let root = &env.root;
    let ov = root.join(env.overlay.trim_start_matches('/'));
    let done = marker(root, &target.tuple);
    let portage = root.join("etc/portage");
    let mut dirs = vec![
        portage.join("env").join(target.category()),
        portage.join("env"),
        portage.join("package.env"),
        ov.join(target.category()),
        ov.join("metadata"),
        ov.join("profiles"),
        ov,
    ];
    if let Some(dir) = done.parent() {
        dirs.push(dir.to_path_buf());
        if let Some(parent) = dir.parent() {
            dirs.push(parent.to_path_buf());
        }
    }
    for dir in dirs {
        // An empty directory is removed only inside the root: a symlinked
        // overlay must not let the prune reach out of it.
        if inside(root, &dir).is_ok() {
            let _ = fs::remove_dir(dir);
        }
    }
}
