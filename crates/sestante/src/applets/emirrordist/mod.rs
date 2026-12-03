//! `emirrordist`: compare a distfiles directory with what the repository's
//! Manifests name. Nothing is ever fetched: a missing or damaged distfile is
//! reported, and a real run that would have to fetch stops with exit 2.

mod check;
mod logs;
mod opts;

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use portage_binpkg::bytes_hex_digest;

use crate::common::Common;
use check::{Check, check_all, manifest_dists, read_whitelist, recycle, rel, remove, unused_files};
use logs::{show, summary, write_log};
use opts::{USAGE, over_load};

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
    let env = |k: &str| std::env::var(k).ok();
    let mut o = match opts::parse(argv, &env) {
        Ok(o) => o,
        Err(e) => return fail(err, &e),
    };
    if o.help {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if o.version {
        let _ = writeln!(out, "emirrordist (sestante) {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    let config_root = o.config_root.clone().unwrap_or_else(|| common.root.clone());
    let (repo_name, repo_location) = match opts::resolve_repo(
        o.repo.as_deref(),
        &config_root,
        o.repositories_configuration.as_deref(),
    ) {
        Ok(r) => r,
        Err(e) => return fail(err, &e),
    };
    o.repo_name = repo_name;
    o.repo_location = repo_location;
    let dir = o.distfiles.clone();
    let dry = o.dry_run;
    let delete = o.delete;
    let layouts = match load_layouts(&dir, o.layout_conf.as_deref()) {
        Ok(l) => l,
        Err(e) => return fail(err, &e),
    };
    let whitelist = match read_whitelist(&o.whitelist_from) {
        Ok(w) => w,
        Err(e) => return fail(err, &e),
    };
    let dists = match manifest_dists(&o, err) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };

    let mut rows = Vec::new();
    let mut ok_names = Vec::new();
    // The check phase runs on `jobs` threads; rows are sorted below, so the
    // output never depends on the thread count.
    let threads = if over_load(o.load_average) { 1 } else { o.jobs };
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
        o.distfiles_local.as_deref(),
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
            } else if let Some(rd) = o.recycle_dir.as_deref() {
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
        if o.success_log.is_some() || o.failure_log.is_some() || o.deletion_log.is_some() {
            let _ = writeln!(err, "emirrordist: a dry run writes no logs");
        }
    } else {
        for (path, names) in [
            (o.success_log.as_deref(), &ok_names),
            (o.failure_log.as_deref(), &failed),
            (o.deletion_log.as_deref(), &deleted),
        ] {
            if let Some(path) = path
                && let Err(e) = write_log(path, names)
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
fn load_layouts(dir: &Path, file: Option<&Path>) -> Result<Vec<Layout>, String> {
    let path = file.map_or_else(|| dir.join("layout.conf"), Path::to_path_buf);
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
