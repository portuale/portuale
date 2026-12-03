//! The manifest scan, the per-file check, and the unused-file walk.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use portage_binpkg::bytes_hex_digest;

use super::Layout;
use super::opts::Opts;
use crate::tree::Tree;

/// What the Manifests say about one distfile.
pub(super) struct Dist {
    size: u64,
    hashes: Vec<(String, String)>,
}

/// The names in the whitelist files: one per line, `#` starts a comment.
pub(super) fn read_whitelist(paths: &[PathBuf]) -> Result<HashSet<String>, String> {
    let mut out = HashSet::new();
    for path in paths {
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        out.extend(
            text.lines()
                .map(|l| l.split('#').next().unwrap_or("").trim())
                .filter(|l| !l.is_empty())
                .map(str::to_string),
        );
    }
    Ok(out)
}

/// The distfiles the `DIST` lines of the selected repository's Manifests name.
pub(super) fn manifest_dists(
    opts: &Opts,
    err: &mut dyn Write,
) -> Result<BTreeMap<String, Dist>, String> {
    let tree = Tree::of(vec![(opts.repo_name.clone(), opts.repo_location.clone())]);
    let strict = opts.strict_manifests == Some(true);
    let mut seen = BTreeSet::new();
    let mut dists = BTreeMap::new();
    for e in tree.ebuilds() {
        let manifest = e.location.join(e.cp()).join("Manifest");
        if !seen.insert(manifest.clone()) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&manifest) else {
            continue;
        };
        for line in text.lines() {
            let t: Vec<&str> = line.split_whitespace().collect();
            let (Some(&"DIST"), Some(name), Some(size)) = (t.first(), t.get(1), t.get(2)) else {
                continue;
            };
            let Ok(size) = size.parse::<u64>() else {
                if strict && t.first() == Some(&"DIST") {
                    return Err(format!(
                        "{}: unreadable DIST line {line:?} (strict manifests)",
                        manifest.display()
                    ));
                }
                continue;
            };
            if !t[3..].len().is_multiple_of(2) {
                if strict {
                    return Err(format!(
                        "{}: odd digest list in DIST line {line:?} (strict manifests)",
                        manifest.display()
                    ));
                }
                continue;
            }
            let mut hashes: Vec<(String, String)> = Vec::new();
            for c in t[3..].as_chunks::<2>().0 {
                if strict && bytes_hex_digest(b"", c[0]).is_none() {
                    return Err(format!(
                        "{}: unknown digest {} in DIST line {line:?} (strict manifests)",
                        manifest.display(),
                        c[0]
                    ));
                }
                hashes.push((c[0].to_string(), c[1].to_string()));
            }
            if !safe_name(name) {
                let _ = writeln!(
                    err,
                    "emirrordist: {}: unsafe name {name:?} skipped",
                    manifest.display()
                );
                continue;
            }
            dists
                .entry(name.to_string())
                .or_insert(Dist { size, hashes });
        }
    }
    Ok(dists)
}

/// A name that is one plain path component, not hidden.
fn safe_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\0'])
}

pub(super) enum Check {
    Ok,
    Missing,
    /// The file that was checked and what is wrong with it.
    Bad(PathBuf, String),
}

/// Looks for `name` in every layout and compares the first file found with the Manifest.
fn check(dir: &Path, layouts: &[Layout], name: &str, dist: &Dist) -> Check {
    let Some(path) = layouts
        .iter()
        .map(|l| l.path(dir, name))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file()))
    else {
        return Check::Missing;
    };
    let bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(e) => return Check::Bad(path, format!("cannot read: {e}")),
    };
    if bytes.len() as u64 != dist.size {
        let why = format!("size {} but the Manifest says {}", bytes.len(), dist.size);
        return Check::Bad(path, why);
    }
    for (algo, want) in &dist.hashes {
        if let Some(got) = bytes_hex_digest(&bytes, algo)
            && !got.eq_ignore_ascii_case(want)
        {
            return Check::Bad(path, format!("{algo} differs from the Manifest"));
        }
    }
    Check::Ok
}

/// Checks every named distfile, on `jobs` threads when that helps; the
/// result keeps input (name-sorted) order, so callers stay deterministic.
pub(super) fn check_all(
    dir: &Path,
    layouts: &[Layout],
    dists: &BTreeMap<String, Dist>,
    jobs: usize,
) -> Vec<(String, Check)> {
    let names: Vec<&String> = dists.keys().collect();
    if jobs <= 1 || names.len() < 2 {
        return names
            .into_iter()
            .map(|n| (n.clone(), check(dir, layouts, n, &dists[n.as_str()])))
            .collect();
    }
    let chunk = names.len().div_ceil(jobs);
    std::thread::scope(|s| {
        names
            .chunks(chunk)
            .map(|c| {
                s.spawn(|| {
                    c.iter()
                        .map(|n| ((*n).clone(), check(dir, layouts, n, &dists[n.as_str()])))
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    })
}

/// The regular files in `dir` (by every layout) that no Manifest names and
/// neither the whitelist nor `local` (the `--distfiles-local` directory,
/// whose files the original spares from deletion) keeps, as `(name, path)`
/// sorted by name. Links, directories and hidden files are never listed.
pub(super) fn unused_files(
    dir: &Path,
    layouts: &[Layout],
    dists: &BTreeMap<String, Dist>,
    whitelist: &HashSet<String>,
    local: Option<&Path>,
) -> Vec<(String, PathBuf)> {
    let mut found = BTreeSet::new();
    for layout in layouts {
        let holders = match layout {
            Layout::Flat => vec![dir.to_path_buf()],
            Layout::Hash { digits, .. } => hash_dirs(dir, digits),
        };
        for h in holders {
            for e in fs::read_dir(&h).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let plain = fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_file());
                let skip = name.starts_with('.')
                    || name.ends_with(".portage_lockfile")
                    || (h == dir && name == "layout.conf")
                    || dists.contains_key(&name)
                    || whitelist.contains(&name)
                    || local.is_some_and(|l| l.join(&name).exists());
                if plain && !skip {
                    found.insert((name, e.path()));
                }
            }
        }
    }
    found.into_iter().collect()
}

/// The hash directories of a layout: real directories named by hex digits.
fn hash_dirs(dir: &Path, digits: &[usize]) -> Vec<PathBuf> {
    let mut level = vec![dir.to_path_buf()];
    for &d in digits {
        let mut next = Vec::new();
        for base in &level {
            for e in fs::read_dir(base).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let hex =
                    name.len() == d && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
                if hex && fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_dir()) {
                    next.push(e.path());
                }
            }
        }
        level = next;
    }
    level
}

/// `path` below `dir`, for display.
pub(super) fn rel(dir: &Path, path: &Path) -> String {
    path.strip_prefix(dir)
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

/// Whether `path` is a plain file whose real location is inside `dir`: only
/// normal components below it, not a link, and no link in the way.
fn plain_inside(dir: &Path, path: &Path) -> Result<(), String> {
    let shown = path.display();
    let normal = path
        .strip_prefix(dir)
        .is_ok_and(|r| r.components().all(|c| matches!(c, Component::Normal(_))));
    let is_file = fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    let inside = match (path.parent().map(fs::canonicalize), fs::canonicalize(dir)) {
        (Some(Ok(parent)), Ok(base)) => parent.starts_with(base),
        _ => false,
    };
    if normal && is_file && inside {
        Ok(())
    } else {
        Err(format!(
            "{shown}: not a plain file inside the directory, left alone"
        ))
    }
}

/// Deletes `path` after `plain_inside` agrees.
pub(super) fn remove(dir: &Path, path: &Path) -> Result<(), String> {
    plain_inside(dir, path)?;
    fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Moves `path` into `recycle`, which must already be a directory; an
/// existing file there is never overwritten.
pub(super) fn recycle(dir: &Path, path: &Path, recycle: &Path) -> Result<(), String> {
    plain_inside(dir, path)?;
    if !recycle.is_dir() {
        return Err(format!("{}: no such directory", recycle.display()));
    }
    let target = recycle.join(path.file_name().unwrap_or_default());
    if fs::symlink_metadata(&target).is_ok() {
        return Err(format!(
            "{}: already exists, not overwritten",
            target.display()
        ));
    }
    let moved = fs::rename(path, &target).or_else(|e| {
        if e.kind() != std::io::ErrorKind::CrossesDevices {
            return Err(e);
        }
        // Another filesystem: copy beside the target, rename, then unlink the source.
        let mut tmp = target.clone().into_os_string();
        tmp.push(".emirrordist-tmp");
        let tmp = PathBuf::from(tmp);
        fs::copy(path, &tmp)
            .and_then(|_| fs::rename(&tmp, &target))
            .inspect_err(|_| {
                let _ = fs::remove_file(&tmp);
            })?;
        fs::remove_file(path)
    });
    moved.map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_must_be_one_plain_component() {
        assert!(safe_name("a-1.tar.gz"));
        assert!(!safe_name("../a"));
        assert!(!safe_name("a/b"));
        assert!(!safe_name(".hidden"));
    }
}
