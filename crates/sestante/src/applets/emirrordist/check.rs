//! The manifest scan, the per-file check, and the unused-file walk.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use portage_binpkg::bytes_hex_digest;
use portage_fetch::DistfileDigests;

use super::Layout;
use super::content::ContentDb;
use super::db::Db;
use super::logs::Row;
use super::opts::Opts;
use crate::tree::Tree;

/// What the Manifests say about one distfile.
pub(super) struct Dist {
    pub name: String,
    pub size: u64,
    pub hashes: Vec<(String, String)>,
    /// The ebuild whose Manifest first named this file.
    pub cpv: String,
    /// That ebuild's cached metadata (`SRC_URI`, `RESTRICT`, `USE`, ...).
    pub meta: std::collections::HashMap<String, String>,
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
    let (ebuilds, mut unread) = tree.ebuilds_and_unread();
    for e in ebuilds {
        let manifest = e.location.join(e.cp()).join("Manifest");
        if !seen.insert(manifest.clone()) {
            continue;
        }
        let text = match fs::read_to_string(&manifest) {
            Ok(text) => text,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    unread.push(format!("{}: {e}", manifest.display()));
                }
                continue;
            }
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
            dists.entry(name.to_string()).or_insert(Dist {
                name: name.to_string(),
                size,
                hashes,
                cpv: e.cpv(),
                meta: e.metadata(),
            });
        }
    }
    // An incomplete list would make wanted files look unused.
    if opts.delete && !unread.is_empty() {
        return Err(format!(
            "cannot read the whole tree, nothing was deleted: {}",
            unread.join("; ")
        ));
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
    let Some((path, len)) = layouts
        .iter()
        .map(|l| l.path(dir, name, &dist.hashes))
        .find_map(|p| {
            fs::metadata(&p)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| (p, m.len()))
        })
    else {
        return Check::Missing;
    };
    if len != dist.size {
        let why = format!("size {len} but the Manifest says {}", dist.size);
        return Check::Bad(path, why);
    }
    let file = match fs::File::open(&path) {
        Ok(f) => f,
        Err(e) => return Check::Bad(path, format!("cannot read: {e}")),
    };
    let digests = DistfileDigests {
        size: dist.size,
        hashes: dist.hashes.iter().cloned().collect(),
    };
    match portage_fetch::verify_digests_reader(&path.to_string_lossy(), file, &digests) {
        Ok(()) => Check::Ok,
        Err(portage_fetch::Error::HashMismatch { algo, .. }) => {
            Check::Bad(path, format!("{algo} differs from the Manifest"))
        }
        Err(portage_fetch::Error::SizeMismatch { got, .. }) => Check::Bad(
            path,
            format!("size {got} but the Manifest says {}", dist.size),
        ),
        Err(portage_fetch::Error::Io { source, .. }) => {
            Check::Bad(path, format!("cannot read: {source}"))
        }
        Err(e) => Check::Bad(path, e.to_string()),
    }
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
pub(super) struct UnusedArgs<'a> {
    pub dir: &'a Path,
    pub layouts: &'a [Layout],
    pub dists: &'a BTreeMap<String, Dist>,
    pub whitelist: &'a HashSet<String>,
    pub local: Option<&'a Path>,
    pub content: Option<&'a ContentDb>,
}

pub(super) fn unused_files(args: UnusedArgs<'_>) -> Vec<(String, PathBuf)> {
    let mut found = BTreeSet::new();
    for layout in args.layouts {
        let (holders, content_algo) = match layout {
            Layout::Flat => (vec![args.dir.to_path_buf()], None),
            Layout::Hash { digits, .. } => (hash_dirs(args.dir, digits), None),
            Layout::Content { algo, digits } => {
                (hash_dirs(args.dir, digits), Some(algo.to_uppercase()))
            }
        };
        for h in holders {
            for e in fs::read_dir(&h).into_iter().flatten().flatten() {
                let on_disk = e.file_name().to_string_lossy().into_owned();
                // A content-hash file is named by its digest, so the
                // database translates it back to the distfile name.
                let name = match (&content_algo, args.content) {
                    (Some(algo), Some(cdb)) => cdb
                        .name_of(&format!("{algo}:{}", on_disk.to_lowercase()))
                        .map_or_else(|| on_disk.clone(), str::to_string),
                    _ => on_disk.clone(),
                };
                let plain = fs::symlink_metadata(e.path()).is_ok_and(|m| m.is_file());
                let skip = on_disk.starts_with('.')
                    || on_disk.ends_with(".portage_lockfile")
                    || (h == args.dir && on_disk == "layout.conf")
                    || args.dists.contains_key(&name)
                    || args.whitelist.contains(&name)
                    || args.local.is_some_and(|l| l.join(&name).exists());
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

/// What the deletion phase did.
pub(super) struct Deleted {
    pub rows: Vec<Row>,
    pub deleted: Vec<String>,
    pub scheduled: usize,
}

/// The inputs of [`delete_unused`].
pub(super) struct DeleteArgs<'a> {
    pub dir: &'a Path,
    pub unused: &'a [(String, PathBuf)],
    pub dry: bool,
    pub delete: bool,
    pub recycle_dir: Option<&'a Path>,
    pub now: i64,
    pub delay: Option<i64>,
}

/// Removes unused files, or (with a deletion database) records them until
/// their delay has passed. A dry run changes nothing.
pub(super) fn delete_unused<'a>(
    args: DeleteArgs<'a>,
    db: Option<&mut Db>,
) -> Result<Deleted, String> {
    let mut out = Deleted {
        rows: Vec::new(),
        deleted: Vec::new(),
        scheduled: 0,
    };
    let schedule = !args.dry && args.delete && db.is_some() && args.delay.is_some();
    if let (true, Some(db), Some(delay)) = (schedule, db, args.delay) {
        let unused: BTreeSet<&str> = args.unused.iter().map(|(n, _)| n.as_str()).collect();
        for key in db.keys().cloned().collect::<Vec<_>>() {
            if !unused.contains(key.as_str()) {
                db.remove(&key);
            }
        }
        for (name, path) in args.unused {
            match db.get(name).and_then(|v| v.parse::<i64>().ok()) {
                Some(time) if time + delay <= args.now => {
                    db.remove(name);
                    let status = match args.recycle_dir {
                        Some(rd) => ("recycled", recycle(args.dir, path, rd)),
                        None => ("deleted", remove(args.dir, path)),
                    };
                    status.1?;
                    out.deleted.push(name.clone());
                    out.rows.push(Row {
                        status: status.0,
                        name: name.clone(),
                        path: rel(args.dir, path),
                        detail: String::new(),
                    });
                }
                Some(_) => out.rows.push(Row {
                    status: "scheduled",
                    name: name.clone(),
                    path: rel(args.dir, path),
                    detail: String::new(),
                }),
                None => {
                    db.set(name, &args.now.to_string());
                    out.scheduled += 1;
                    out.rows.push(Row {
                        status: "scheduled",
                        name: name.clone(),
                        path: rel(args.dir, path),
                        detail: String::new(),
                    });
                }
            }
        }
        return Ok(out);
    }
    for (name, path) in args.unused {
        let (status, result) = if args.dry || !args.delete {
            ("unused", Ok(()))
        } else if let Some(rd) = args.recycle_dir {
            ("recycled", recycle(args.dir, path, rd))
        } else {
            ("deleted", remove(args.dir, path))
        };
        result?;
        if status != "unused" {
            out.deleted.push(name.clone());
        }
        out.rows.push(Row {
            status,
            name: name.clone(),
            path: rel(args.dir, path),
            detail: String::new(),
        });
    }
    Ok(out)
}

/// Drops recycle-directory entries whose delay elapsed, and forgets rows for
/// files that are gone. Only files directly inside `dir` are considered.
pub(super) fn expire_recycle(
    dir: &Path,
    db: &mut Db,
    delay: i64,
    dry: bool,
    now: i64,
) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        seen.insert(name.clone());
        let size = meta.len();
        match db.get(&name).and_then(parse_size_time) {
            None => db.set(&name, &format!("{size} {now}")),
            Some((r_size, _)) if r_size != size => db.set(&name, &format!("{size} {now}")),
            Some((_, time)) if time + delay < now => {
                if dry {
                    continue;
                }
                plain_inside(dir, &path)?;
                fs::remove_file(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                db.remove(&name);
            }
            Some(_) => {}
        }
    }
    for key in db.keys().cloned().collect::<Vec<_>>() {
        if !seen.contains(&key) {
            db.remove(&key);
        }
    }
    Ok(())
}

fn parse_size_time(value: &str) -> Option<(u64, i64)> {
    let (size, time) = value.split_once(' ')?;
    Some((size.parse().ok()?, time.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use portage_fetch::DistfileDigests;

    fn dist(name: &str, size: u64, hashes: Vec<(String, String)>) -> Dist {
        Dist {
            name: name.to_string(),
            size,
            hashes,
            cpv: "app-misc/pkg-1".to_string(),
            meta: std::collections::HashMap::new(),
        }
    }

    fn sha256(bytes: &[u8]) -> (String, String) {
        (
            "SHA256".to_string(),
            bytes_hex_digest(bytes, "SHA256").unwrap(),
        )
    }

    #[test]
    fn names_must_be_one_plain_component() {
        assert!(safe_name("a-1.tar.gz"));
        assert!(!safe_name("../a"));
        assert!(!safe_name("a/b"));
        assert!(!safe_name(".hidden"));
    }

    /// The verifier reads in 64 KiB chunks; a verdict either side of that
    /// boundary must agree with the whole-file path.
    #[test]
    fn check_digest_boundaries() {
        for size in [0usize, 64 * 1024 - 1, 64 * 1024, 64 * 1024 + 1] {
            let dir = portage_util::TempDir::new(&format!("sestante-emd-check-{size}"));
            let name = "f.tar";
            let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            let path = dir.path().join(name);
            fs::write(&path, &bytes).unwrap();
            for (want, hashes) in [
                ("ok", vec![sha256(&bytes)]),
                ("bad", vec![sha256(b"not these bytes")]),
            ] {
                let whole = DistfileDigests {
                    size: size as u64,
                    hashes: hashes.clone().into_iter().collect(),
                };
                let whole_ok = portage_fetch::verify_digests(&path, &whole).is_ok();
                let checked = check(
                    dir.path(),
                    &[Layout::Flat],
                    name,
                    &dist(name, size as u64, hashes),
                );
                assert_eq!(
                    whole_ok,
                    matches!(checked, Check::Ok),
                    "size {size}, expected {want}"
                );
                if let Check::Bad(_, why) = checked {
                    assert_eq!(why, "SHA256 differs from the Manifest");
                }
            }
        }
    }

    /// A wrong size is reported before any hashing, even when the digest would
    /// also be wrong.
    #[test]
    fn check_reports_size_before_hashing() {
        let dir = portage_util::TempDir::new("sestante-emd-check-size");
        let name = "f.tar";
        fs::write(dir.path().join(name), b"good").unwrap();
        for hashes in [vec![sha256(b"good")], vec![sha256(b"not these bytes")]] {
            match check(dir.path(), &[Layout::Flat], name, &dist(name, 5, hashes)) {
                Check::Bad(_, why) => assert_eq!(why, "size 4 but the Manifest says 5"),
                _ => panic!("the size mismatch was not reported"),
            }
        }
    }
}
