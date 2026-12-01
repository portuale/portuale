//! `emirrordist`: compare a distfiles directory with what the repository's
//! Manifests name. Nothing is ever fetched: a missing or damaged distfile is
//! reported, and a real run that would have to fetch stops with exit 2.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use portage_binpkg::bytes_hex_digest;

use super::args;
use crate::common::{Common, Output};
use crate::json;
use crate::tree::Tree;

const USAGE: &str = "usage: emirrordist --distfiles DIR [--repo NAME] [--dry-run] [--delete] \
     [--recycle-dir DIR] [--layout-conf FILE] [--whitelist-from FILE] \
     [--success-log F] [--failure-log F] [--deletion-log F]";
const WITH_VALUE: &[&str] = &[
    "repo",
    "distfiles",
    "layout-conf",
    "recycle-dir",
    "whitelist-from",
    "success-log",
    "failure-log",
    "deletion-log",
    // Accepted and ignored.
    "changed-log",
    "scheduled-deletion-log",
    "j",
    "jobs",
    "l",
    "fetch-log-dir",
    "distfiles-db",
    "distfiles-local",
    "restrict-mirror-exemptions",
    "deletion-db",
    "deletion-delay",
    "temp-dir",
    "recycle-db",
    "recycle-deletion-delay",
    "load-average",
    "tries",
];
const FLAGS: &[&str] = &[
    "dry-run",
    "delete",
    "h",
    "help",
    "v",
    "verbose",
    "mirror",
    "ignore-use",
    "verify-existing-digest",
];

/// Where a distfile lives under the distfiles directory.
#[derive(Debug, PartialEq)]
enum Layout {
    Flat,
    /// The hash of the file name, cut into directory names of this many hex digits each.
    Hash {
        algo: String,
        digits: Vec<usize>,
    },
}

impl Layout {
    /// The path of `name` below `dir`.
    fn path(&self, dir: &Path, name: &str) -> PathBuf {
        match self {
            Layout::Flat => dir.join(name),
            Layout::Hash { algo, digits } => {
                let mut hash = bytes_hex_digest(name.as_bytes(), algo).unwrap_or_default();
                let mut p = dir.to_path_buf();
                for &d in digits {
                    let rest = hash.split_off(d.min(hash.len()));
                    p.push(&hash);
                    hash = rest;
                }
                p.join(name)
            }
        }
    }
}

/// What the Manifests say about one distfile.
struct Dist {
    size: u64,
    hashes: Vec<(String, String)>,
}

/// One line of the report.
struct Row {
    status: &'static str,
    name: String,
    /// Path below the distfiles directory.
    path: String,
    detail: String,
}

/// Runs `emirrordist`; 0 when the directory holds what the Manifests name,
/// 1 when a dry run found a missing or bad distfile, 2 for a usage error, an
/// I/O error, an unsupported layout, or a real run that would need a fetch.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "emirrordist: {msg}");
        crate::EXIT_ERROR
    };
    let p = match args::parse(argv, WITH_VALUE) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    let known: Vec<&str> = WITH_VALUE.iter().chain(FLAGS).copied().collect();
    if let Some(bad) = p.unknown(&known) {
        return fail(err, &format!("{bad} is not an option of emirrordist"));
    }
    if !p.pos.is_empty() {
        return fail(err, &format!("no arguments are taken\n{USAGE}"));
    }
    let Some(dir) = p.value(&["distfiles"]).map(PathBuf::from) else {
        return fail(err, &format!("--distfiles is needed\n{USAGE}"));
    };
    if !dir.is_dir() {
        return fail(err, &format!("{}: no such directory", dir.display()));
    }
    let dry = p.has(&["dry-run"]);
    let delete = p.has(&["delete"]);
    // Only `jobs` changes behaviour (the check phase runs on that many
    // threads); `tries` belongs to the fetch loop, which is not done, and is
    // only validated. A count below one is a usage error here, though the
    // original's `type=int` accepts it and the scheduler then runs nothing:
    // a run that checks no file would exit 0 and look like success.
    let jobs = match p.value(&["j", "jobs"]) {
        // One thread unless `-j` asks for more: a check reads a whole
        // distfile into memory, so the default peaks at one file.
        None => 1,
        Some(s) => match s.parse::<usize>() {
            Ok(n) if n >= 1 => n,
            _ => return fail(err, &format!("--jobs {s:?} is not a positive integer")),
        },
    };
    if let Some(s) = p.value(&["tries"])
        && s.parse::<i64>().is_err()
    {
        return fail(err, &format!("--tries {s:?} is not an integer"));
    }
    let load_average = match p.value(&["l", "load-average"]) {
        None => None,
        Some(s) => match s.parse::<f64>() {
            Ok(f) if f.is_finite() => Some(f),
            _ => return fail(err, &format!("--load-average {s:?} is not a number")),
        },
    };
    // These three are only used by the fetch and delete flows, but a
    // directory that could not be written is refused up front.
    for opt in ["temp-dir", "fetch-log-dir", "distfiles-local"] {
        if let Some(s) = p.value(&[opt])
            && !writable_dir(s)
        {
            return fail(err, &format!("--{opt} '{s}' is not a writable directory"));
        }
    }
    let layouts = match load_layouts(&dir, p.value(&["layout-conf"])) {
        Ok(l) => l,
        Err(e) => return fail(err, &e),
    };
    let whitelist = match p.value(&["whitelist-from"]).map(read_whitelist) {
        None => HashSet::new(),
        Some(Ok(w)) => w,
        Some(Err(e)) => return fail(err, &e),
    };
    let dists = match manifest_dists(common, p.value(&["repo"]), err) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };

    let mut rows = Vec::new();
    let mut ok_names = Vec::new();
    // The check phase runs on `jobs` threads; rows are sorted below, so the
    // output never depends on the thread count.
    let threads = if over_load(load_average) { 1 } else { jobs };
    for (name, dist) in check_all(&dir, &layouts, &dists, threads) {
        match dist {
            Check::Ok => ok_names.push(name.clone()),
            Check::Missing => rows.push(Row {
                status: "missing",
                name: name.clone(),
                path: rel(&dir, &layouts[0].path(&dir, &name)),
                detail: String::new(),
            }),
            Check::Bad(path, why) => rows.push(Row {
                status: "bad",
                name: name.clone(),
                path: rel(&dir, &path),
                detail: why,
            }),
        }
    }
    let failed: Vec<String> = rows.iter().map(|r| r.name.clone()).collect();
    let (missing, bad) = (
        rows.iter().filter(|r| r.status == "missing").count(),
        rows.iter().filter(|r| r.status == "bad").count(),
    );
    let unused = unused_files(
        &dir,
        &layouts,
        &dists,
        &whitelist,
        p.value(&["distfiles-local"]).map(Path::new),
    );

    // A real run that has something to fetch stops before it touches anything.
    let need_fetch = !failed.is_empty() && !dry;
    let mut rc = u8::from(!failed.is_empty() && dry);
    let mut deleted = Vec::new();
    if need_fetch {
        rc = crate::EXIT_ERROR;
    } else {
        for (name, path) in &unused {
            let (status, result) = if dry || !delete {
                ("unused", Ok(false))
            } else if let Some(rd) = p.value(&["recycle-dir"]) {
                (
                    "recycled",
                    recycle(&dir, path, Path::new(rd)).map(|()| true),
                )
            } else {
                ("deleted", remove(&dir, path).map(|()| true))
            };
            match result {
                Ok(done) => {
                    if done {
                        deleted.push(name.clone());
                    }
                    rows.push(Row {
                        status,
                        name: name.clone(),
                        path: rel(&dir, path),
                        detail: String::new(),
                    });
                }
                Err(e) => {
                    let _ = writeln!(err, "emirrordist: {e}");
                    rc = crate::EXIT_ERROR;
                }
            }
        }
    }
    rows.sort_by(|a, b| (&a.name, a.status).cmp(&(&b.name, b.status)));
    for r in &rows {
        show(out, common.output, r);
    }
    summary(
        out,
        common.output,
        [ok_names.len(), missing, bad, unused.len()],
    );

    if dry {
        if ["success-log", "failure-log", "deletion-log"]
            .iter()
            .any(|l| p.value(&[l]).is_some())
        {
            let _ = writeln!(err, "emirrordist: a dry run writes no logs");
        }
    } else {
        for (opt, names) in [
            ("success-log", &ok_names),
            ("failure-log", &failed),
            ("deletion-log", &deleted),
        ] {
            if let Some(path) = p.value(&[opt])
                && let Err(e) = write_log(Path::new(path), names)
            {
                let _ = writeln!(err, "emirrordist: {e}");
                rc = crate::EXIT_ERROR;
            }
        }
    }
    if need_fetch {
        let _ = writeln!(
            err,
            "emirrordist: {} distfile(s) would have to be fetched; fetching is not done by sestante, \
             nothing was removed",
            failed.len()
        );
    }
    rc
}

/// The layouts of `dir`: from `layout.conf` (or `file`) when there is one,
/// flat otherwise. The first is where a file is expected.
///
/// # Errors
/// The file named with `--layout-conf` is missing, or a structure is not
/// supported.
fn load_layouts(dir: &Path, file: Option<&str>) -> Result<Vec<Layout>, String> {
    let path = file.map_or_else(|| dir.join("layout.conf"), PathBuf::from);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if file.is_none() && e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(vec![Layout::Flat]);
        }
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    parse_layouts(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The `[structure]` section of a `layout.conf`: `0 = flat`,
/// `1 = filename-hash BLAKE2B 4`. The form `structure = ...` is read as entry 0.
fn parse_layouts(text: &str) -> Result<Vec<Layout>, String> {
    let mut entries: Vec<(u32, Layout)> = Vec::new();
    let mut in_structure = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_structure = sec.trim() == "structure";
            continue;
        }
        let Some((key, value)) = line.split_once(['=', ':']) else {
            continue;
        };
        if !in_structure {
            continue;
        }
        let order = key.trim().parse::<u32>().unwrap_or(0);
        entries.push((order, parse_structure(value.trim())?));
    }
    entries.sort_by_key(|e| e.0);
    if entries.is_empty() {
        return Ok(vec![Layout::Flat]);
    }
    Ok(entries.into_iter().map(|e| e.1).collect())
}

fn parse_structure(value: &str) -> Result<Layout, String> {
    let t: Vec<&str> = value.split_whitespace().collect();
    match t.as_slice() {
        ["flat"] => Ok(Layout::Flat),
        ["filename-hash", algo, cutoffs] => {
            let algo = algo.to_uppercase();
            if bytes_hex_digest(b"", &algo).is_none() {
                return Err(format!("unknown hash {algo} in structure {value:?}"));
            }
            let digits = cutoffs
                .split(':')
                .map(|c| match c.parse::<usize>() {
                    Ok(n) if n > 0 && n % 4 == 0 => Ok(n / 4),
                    _ => Err(format!("bad cutoff {c:?} in structure {value:?}")),
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Layout::Hash { algo, digits })
        }
        _ => Err(format!("structure {value:?} is not supported")),
    }
}

/// The names in a whitelist file: one per line, `#` starts a comment.
fn read_whitelist(path: &str) -> Result<HashSet<String>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    Ok(text
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// The distfiles the `DIST` lines of the selected repository's Manifests name.
/// The main repository, or every repository when none is marked main.
fn manifest_dists(
    common: &Common,
    repo: Option<&str>,
    err: &mut dyn Write,
) -> Result<BTreeMap<String, Dist>, String> {
    let repos = portage_repo::find_repos(&common.root).map_err(|e| e.to_string())?;
    let chosen: Vec<_> = match repo {
        Some(name) => {
            let r: Vec<_> = repos.iter().filter(|r| r.name == name).collect();
            if r.is_empty() {
                return Err(format!("no repository called {name}"));
            }
            r
        }
        None if repos.iter().any(|r| r.is_main) => repos.iter().filter(|r| r.is_main).collect(),
        None => repos.iter().collect(),
    };
    let tree = Tree::of(
        chosen
            .iter()
            .map(|r| (r.name.clone(), r.location.clone()))
            .collect(),
    );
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
                continue;
            };
            if !safe_name(name) {
                let _ = writeln!(
                    err,
                    "emirrordist: {}: unsafe name {name:?} skipped",
                    manifest.display()
                );
                continue;
            }
            let hashes = t[3..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| (c[0].to_string(), c[1].to_string()))
                .collect();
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

/// Whether the one-minute load at the start of `loadavg` is over `limit`.
fn over_limit(loadavg: &str, limit: f64) -> bool {
    loadavg
        .split_whitespace()
        .next()
        .and_then(|l| l.parse::<f64>().ok())
        .is_some_and(|l| l > limit)
}

/// Whether the one-minute load in `/proc/loadavg` is over `limit`; unreadable
/// means no.
fn over_load(limit: Option<f64>) -> bool {
    let Some(limit) = limit else {
        return false;
    };
    fs::read_to_string("/proc/loadavg").is_ok_and(|t| over_limit(&t, limit))
}

/// Whether `path` is a directory we may write to.
fn writable_dir(path: &str) -> bool {
    let p = Path::new(path);
    p.is_dir() && fs::metadata(p).is_ok_and(|m| !m.permissions().readonly())
}

enum Check {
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
fn check_all(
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
fn unused_files(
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
fn rel(dir: &Path, path: &Path) -> String {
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
fn remove(dir: &Path, path: &Path) -> Result<(), String> {
    plain_inside(dir, path)?;
    fs::remove_file(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Moves `path` into `recycle`, which must already be a directory; an
/// existing file there is never overwritten.
fn recycle(dir: &Path, path: &Path, recycle: &Path) -> Result<(), String> {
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

/// Writes one name per line to `path`: a temporary file beside it, then a rename.
fn write_log(path: &Path, names: &[String]) -> Result<(), String> {
    let mut sorted: Vec<&String> = names.iter().collect();
    sorted.sort();
    sorted.dedup();
    let text: String = sorted.iter().map(|n| format!("{n}\n")).collect();
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".emirrordist-tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text)
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
}

fn show(out: &mut dyn Write, mode: Output, r: &Row) {
    match mode {
        Output::Text if r.detail.is_empty() => {
            let _ = writeln!(out, "{} {}", r.status, r.path);
        }
        Output::Text => {
            let _ = writeln!(out, "{} {}: {}", r.status, r.path, r.detail);
        }
        Output::Json => {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("status", json::string(r.status)),
                    ("name", json::string(&r.name)),
                    ("path", json::string(&r.path)),
                    ("detail", json::string(&r.detail)),
                ])
            );
        }
    }
}

fn summary(out: &mut dyn Write, mode: Output, [ok, missing, bad, unused]: [usize; 4]) {
    match mode {
        Output::Text => {
            let _ = writeln!(
                out,
                "{ok} ok, {missing} missing, {bad} bad, {unused} unused"
            );
        }
        Output::Json => {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("status", json::string("summary")),
                    ("ok", ok.to_string()),
                    ("missing", missing.to_string()),
                    ("bad", bad.to_string()),
                    ("unused", unused.to_string()),
                ])
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_conf_forms() {
        assert_eq!(parse_layouts("").unwrap(), vec![Layout::Flat]);
        let l = parse_layouts("[structure]\n0 = filename-hash BLAKE2B 8:4\n1 = flat\n").unwrap();
        assert_eq!(
            l,
            vec![
                Layout::Hash {
                    algo: "BLAKE2B".into(),
                    digits: vec![2, 1]
                },
                Layout::Flat
            ]
        );
        assert!(parse_layouts("[structure]\n0 = content-hash\n").is_err());
        assert!(parse_layouts("[structure]\n0 = filename-hash BLAKE2B 5\n").is_err());
    }

    #[test]
    fn hashed_path_uses_the_hash_of_the_name() {
        let l = parse_structure("filename-hash SHA1 4:4").unwrap();
        let h = bytes_hex_digest(b"f.tar", "SHA1").unwrap();
        let p = l.path(Path::new("/d"), "f.tar");
        assert_eq!(
            p,
            PathBuf::from(format!("/d/{}/{}/f.tar", &h[0..1], &h[1..2]))
        );
    }

    #[test]
    fn load_limit_is_strictly_over() {
        assert!(over_limit("12.5 1.0 0.5 1/100 4242\n", 10.0));
        assert!(!over_limit("10.0 1.0 0.5 1/100 4242\n", 10.0));
        assert!(!over_limit("not-a-load 1.0 0.5\n", 10.0));
    }

    #[test]
    fn names_must_be_one_plain_component() {
        assert!(safe_name("a-1.tar.gz"));
        assert!(!safe_name("../a"));
        assert!(!safe_name("a/b"));
        assert!(!safe_name(".hidden"));
    }
}
