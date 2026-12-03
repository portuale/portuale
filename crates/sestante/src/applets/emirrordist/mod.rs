//! `emirrordist`: compare a distfiles directory with what the repository's
//! Manifests name. Nothing is ever fetched: a missing or damaged distfile is
//! reported, and a real run that would have to fetch stops with exit 2.

mod check;
mod logs;
mod opts;

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use portage_binpkg::bytes_hex_digest;

use super::args;
use crate::common::Common;
use check::{Check, check_all, manifest_dists, read_whitelist, recycle, rel, remove, unused_files};
use logs::{show, summary, write_log};
use opts::{FLAGS, USAGE, WITH_VALUE, over_load, writable_dir};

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
            Check::Missing => rows.push(logs::Row {
                status: "missing",
                name: name.clone(),
                path: rel(&dir, &layouts[0].path(&dir, &name)),
                detail: String::new(),
            }),
            Check::Bad(path, why) => rows.push(logs::Row {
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
                    rows.push(logs::Row {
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
}
