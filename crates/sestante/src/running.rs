//! The merges running now, from the fixture-able `/proc` under a root.

use std::path::{Path, PathBuf};

use crate::applets::atom_split::split_pnv;

/// The merges running under `<root>/proc` as `(category, pf)`, oldest pid
/// first; `None` when `<root>/proc` does not exist.
///
/// Two probes, as qlop: a `cmdline` that starts with `[cat/pf]` followed by
/// `] sandbox`, else a numeric link under `<pid>/path` or `<pid>/fd` to
/// `<somepath>/portage/<cat>/<pf>/temp/build.log`.
// Portage: portage-utils qlop.c, probe_proc
pub fn running_atoms(root: &Path) -> Option<Vec<(String, String)>> {
    let proc = root.join("proc");
    let entries = std::fs::read_dir(&proc).ok()?;
    let mut pids: Vec<u64> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().to_string_lossy().parse().ok())
        .collect();
    pids.sort_unstable();
    // `path` exists on newer kernels, `fd` on older ones (probe_proc).
    let subdir = match pids.first() {
        Some(pid) => {
            let p = proc.join(pid.to_string()).join("path");
            if p.exists() { "path" } else { "fd" }
        }
        None => "fd",
    };
    let mut atoms = Vec::new();
    for pid in pids {
        let base = proc.join(pid.to_string());
        if let Ok(cmd) = std::fs::read(base.join("cmdline"))
            && let Some(atom) = sandbox_title(&cmd)
        {
            atoms.push(atom);
            continue;
        }
        if let Ok(links) = std::fs::read_dir(base.join(subdir)) {
            let mut nums: Vec<(u64, PathBuf)> = links
                .filter_map(|e| e.ok())
                .filter_map(|e| {
                    let n = e.file_name().to_string_lossy().parse().ok()?;
                    Some((n, e.path()))
                })
                .collect();
            nums.sort_unstable_by_key(|(n, _)| *n);
            for (_, link) in nums {
                if let Ok(target) = std::fs::read_link(&link)
                    && let Some(atom) = build_log_atom(&target.to_string_lossy())
                {
                    atoms.push(atom);
                }
            }
        }
    }
    Some(atoms)
}

/// `[cat/pf] sandbox\0...`: the sandbox process title. The `[` must be the
/// first byte and `] sandbox` must follow the closing bracket.
fn sandbox_title(cmd: &[u8]) -> Option<(String, String)> {
    let close = cmd.iter().position(|b| *b == b']')?;
    if cmd.first() != Some(&b'[') || !cmd[close..].starts_with(b"] sandbox") {
        return None;
    }
    let text = std::str::from_utf8(&cmd[1..close]).ok()?;
    split_cpf(text)
}

/// `<somepath>/portage/<cat>/<pf>/temp/build.log`, or
/// `<cat>:<pf>:YYYYMMDD-HHMMSS.log`, after stripping a compression suffix
/// from a `.log` file.
fn build_log_atom(target: &str) -> Option<(String, String)> {
    let target = strip_compression(target);
    if let Some(rest) = target.strip_suffix("/temp/build.log")
        && let Some((_, tail)) = rest.split_once("/portage/")
    {
        return split_cpf(tail);
    }
    if target.ends_with(".log") {
        let base = target.rsplit('/').next()?;
        let mut parts = base.splitn(3, ':');
        let cat = parts.next()?;
        let pf = parts.next()?;
        if parts.next().is_some() {
            return split_cpf(&format!("{cat}/{pf}"));
        }
    }
    None
}

/// `.../build.log.gz` (or another `.log.<suffix>`) reads as `.../build.log`.
fn strip_compression(target: &str) -> &str {
    match target.rfind('.') {
        Some(i) if i > 0 && target[..i].ends_with(".log") => &target[..i],
        _ => target,
    }
}

/// `category/pf` with a real version, as the sandbox title and build-log
/// path both carry it.
fn split_cpf(text: &str) -> Option<(String, String)> {
    let (cat, pf) = text.split_once('/')?;
    if cat.is_empty() || pf.contains('/') || split_pnv(pf).is_none() {
        return None;
    }
    Some((cat.to_string(), pf.to_string()))
}
