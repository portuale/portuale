//! `eclean`, `eclean-dist` and `eclean-pkg`: delete the distfiles and binary
//! packages that nothing installed or in the tree needs.
//!
//! Without `-p` the files are deleted; there is no prompt. `-p` writes
//! nothing at all. Only plain files directly inside `DISTDIR`, or the plain
//! files a `PKGDIR` index names, are ever removed.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use regex::Regex;

use super::args::{self, Parsed};
use super::pkgmatch::Pkg;
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::Tree;

const USAGE: &str = "usage: eclean distfiles|packages [-p] [-d] [-n] [-t TIME] [-s SIZE] [-f] \
     [-e FILE] [-q]  (also eclean-dist, eclean-pkg)";
const COMMON_KNOWN: &[&str] = &[
    "p",
    "pretend",
    "d",
    "D",
    "deep",
    "destructive",
    "t",
    "time-limit",
    "n",
    "package-names",
    "e",
    "exclude-file",
    "q",
    "quiet",
    "C",
    "nocolor",
    "h",
    "help",
];
const DIST_KNOWN: &[&str] = &[
    "f",
    "fetch-restricted",
    "s",
    "size-limit",
    "i",
    "interactive",
];
const PKG_KNOWN: &[&str] = &["i", "ignore-failure"];
const VALUED: &[&str] = &["t", "time-limit", "s", "size-limit", "e", "exclude-file"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Distfiles,
    Packages,
}

/// The options both modes share.
struct Opts {
    pretend: bool,
    deep: bool,
    package_names: bool,
    quiet: bool,
    fetch_restricted: bool,
    ignore_failure: bool,
    older_than: Option<Duration>,
    size_limit: Option<u64>,
    exclude: Vec<Regex>,
}

/// One file to delete.
struct Victim {
    /// What is shown: the file name, or `category/package-version`.
    label: String,
    path: PathBuf,
    bytes: u64,
}

/// `eclean distfiles|packages`.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let Some((action, rest)) = argv.split_first().filter(|(a, _)| !a.starts_with('-')) else {
        // No action given: only `--help` is answered.
        return go(None, common, argv, out, err);
    };
    let mode = match action.as_str() {
        "distfiles" | "dist" => Mode::Distfiles,
        "packages" | "pkg" => Mode::Packages,
        other => {
            let _ = writeln!(err, "eclean: {other} is not an action\n{USAGE}");
            return crate::EXIT_ERROR;
        }
    };
    go(Some(mode), common, rest, out, err)
}

/// `eclean-dist`.
pub fn run_dist(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    go(Some(Mode::Distfiles), common, argv, out, err)
}

/// `eclean-pkg`.
pub fn run_pkg(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    go(Some(Mode::Packages), common, argv, out, err)
}

/// Runs one mode; 0 when done (even when nothing needed cleaning), 2 on a
/// usage error, a missing directory or a file that could not be removed.
fn go(
    mode: Option<Mode>,
    common: &Common,
    argv: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "eclean: {msg}");
        crate::EXIT_ERROR
    };
    let p = match args::parse(argv, VALUED) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    let Some(mode) = mode else {
        return fail(err, &format!("an action is needed\n{USAGE}"));
    };
    let extra = if mode == Mode::Distfiles {
        DIST_KNOWN
    } else {
        PKG_KNOWN
    };
    if let Some(bad) = p.unknown(&[COMMON_KNOWN, extra].concat()) {
        return fail(err, &format!("{bad} is not an option of this action"));
    }
    if mode == Mode::Distfiles && p.has(&["i", "interactive"]) {
        return fail(err, "-i: sestante never prompts; use -p to look first");
    }
    if let Some(a) = p.pos.first() {
        return fail(err, &format!("{a}: no arguments are taken\n{USAGE}"));
    }
    let opts = match options(&p) {
        Ok(o) => o,
        Err(e) => return fail(err, &e),
    };
    let result = match mode {
        Mode::Distfiles => distfiles(common, &opts),
        Mode::Packages => packages(common, &opts),
    };
    let (dir, victims) = match result {
        Ok(Some(r)) => r,
        Ok(None) => return 0,
        Err(e) => return fail(err, &e),
    };
    report(common, (mode, &opts, &dir), victims, out, err)
}

fn options(p: &Parsed) -> Result<Opts, String> {
    let older_than = p
        .value(&["t", "time-limit"])
        .map(parse_duration)
        .transpose()?;
    let size_limit = p.value(&["s", "size-limit"]).map(parse_size).transpose()?;
    let mut exclude = Vec::new();
    if let Some(file) = p.value(&["e", "exclude-file"]) {
        let text = fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            exclude.push(Regex::new(line).map_err(|e| format!("{file}: {line}: {e}"))?);
        }
    }
    Ok(Opts {
        pretend: p.has(&["p", "pretend"]),
        deep: p.has(&["d", "D", "deep", "destructive"]),
        package_names: p.has(&["n", "package-names"]),
        quiet: p.has(&["q", "quiet"]),
        fetch_restricted: p.has(&["f", "fetch-restricted"]),
        ignore_failure: p.has(&["i", "ignore-failure"]),
        older_than,
        size_limit,
        exclude,
    })
}

/// `2w`, `3d`: a count and one of y, m, w, d, h.
fn parse_duration(s: &str) -> Result<Duration, String> {
    let bad = || format!("{s}: not a duration (use a number and one of y m w d h, e.g. 2w)");
    let unit = s.chars().last().ok_or_else(bad)?;
    let hours: u64 = match unit.to_ascii_lowercase() {
        'h' => 1,
        'd' => 24,
        'w' => 24 * 7,
        'm' => 24 * 30,
        'y' => 24 * 365,
        _ => return Err(bad()),
    };
    let n: u64 = s[..s.len() - 1].parse().map_err(|_| bad())?;
    Ok(Duration::from_secs(n.saturating_mul(hours * 3600)))
}

/// `10M`, `200K`, `5G`, `100B` or plain bytes.
fn parse_size(s: &str) -> Result<u64, String> {
    let bad = || format!("{s}: not a size (use a number and one of G M K B, e.g. 10M)");
    let (digits, mult) = match s.chars().last().map(|c| c.to_ascii_uppercase()) {
        Some('G') => (&s[..s.len() - 1], 1u64 << 30),
        Some('M') => (&s[..s.len() - 1], 1 << 20),
        Some('K') => (&s[..s.len() - 1], 1 << 10),
        Some('B') => (&s[..s.len() - 1], 1),
        _ => (s, 1),
    };
    digits
        .parse::<u64>()
        .map(|n| n.saturating_mul(mult))
        .map_err(|_| bad())
}

/// The distfile names a `SRC_URI` value names: the last part of each URL, or
/// the name after `->`. Conditions are ignored, so the result is a superset.
fn src_uri_names(src_uri: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut toks = src_uri.split_whitespace();
    while let Some(t) = toks.next() {
        if t == "->" {
            if let (Some(new), Some(last)) = (toks.next(), names.last_mut()) {
                *last = new.to_string();
            }
        } else if !matches!(t, "(" | ")" | "||") && !t.ends_with('?') {
            let name = t.rsplit('/').next().unwrap_or(t);
            if !name.is_empty() {
                names.push(name.to_string());
            }
        }
    }
    names
}

/// `DISTDIR` and the files in it nothing keeps. `None`: nothing to look at.
fn distfiles(common: &Common, o: &Opts) -> Result<Option<(PathBuf, Vec<Victim>)>, String> {
    let cfg = super::useflags::profile_config(&common.root);
    let configured = portage_repo::distdir_from_config(&cfg);
    let dir = common
        .root
        .join(configured.to_string_lossy().trim_start_matches('/'));
    if !dir.is_dir() {
        return Err(format!("{}: no such directory", dir.display()));
    }
    let db = ReadDb::open(common)?;
    let installed = Pkg::all(&db)?;
    let tree = Tree::open(&common.root)?.ebuilds();
    let installed_cps: HashSet<String> = installed
        .iter()
        .map(|p| format!("{}/{}", p.key.category, p.pn))
        .collect();
    let mut keep: HashSet<String> = HashSet::new();
    for pkg in &installed {
        if let Some(bytes) = db.file(&pkg.key, "SRC_URI")? {
            keep.extend(src_uri_names(&String::from_utf8_lossy(&bytes)));
        }
    }
    for e in &tree {
        let meta = e.metadata();
        let restricted = meta
            .get("RESTRICT")
            .is_some_and(|r| r.split_whitespace().any(|t| t == "fetch"));
        let wanted = !o.deep
            || (o.package_names && installed_cps.contains(&e.cp()))
            || (o.fetch_restricted && restricted);
        if wanted && let Some(s) = meta.get("SRC_URI") {
            keep.extend(src_uri_names(s));
        }
    }
    let now = SystemTime::now();
    let mut victims = Vec::new();
    let mut names: Vec<_> = fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .collect();
    names.sort_by_key(fs::DirEntry::file_name);
    for e in names {
        let name = e.file_name().to_string_lossy().into_owned();
        // Plain files only: directories (vcs checkouts) and links stay.
        let Ok(meta) = fs::symlink_metadata(e.path()) else {
            continue;
        };
        if !meta.is_file()
            || name.starts_with('.')
            || keep.contains(&name)
            || o.exclude.iter().any(|r| r.is_match(&name))
            || o.size_limit.is_some_and(|l| meta.len() > l)
            || !old_enough(&meta, o, now)
        {
            continue;
        }
        victims.push(Victim {
            label: name,
            path: e.path(),
            bytes: meta.len(),
        });
    }
    Ok(Some((dir, victims)))
}

/// Whether `-t` allows deleting a file last changed as `meta` says.
fn old_enough(meta: &fs::Metadata, o: &Opts, now: SystemTime) -> bool {
    let Some(limit) = o.older_than else {
        return true;
    };
    meta.modified()
        .ok()
        .and_then(|m| now.duration_since(m).ok())
        .is_some_and(|age| age >= limit)
}

/// `PKGDIR` and the binary packages in it nothing keeps.
fn packages(common: &Common, o: &Opts) -> Result<Option<(PathBuf, Vec<Victim>)>, String> {
    let cfg = super::useflags::profile_config(&common.root);
    let configured = if cfg.pkgdir.is_empty() {
        "var/cache/binpkgs"
    } else {
        cfg.pkgdir.trim_start_matches('/')
    };
    let dir = common.root.join(configured);
    if !dir.is_dir() {
        if o.ignore_failure {
            return Ok(None);
        }
        return Err(format!("{}: no such directory", dir.display()));
    }
    let db = ReadDb::open(common)?;
    let installed = Pkg::all(&db)?;
    let mut keep: HashSet<String> = installed.iter().map(Pkg::cpv).collect();
    let installed_cps: HashSet<String> = installed
        .iter()
        .map(|p| format!("{}/{}", p.key.category, p.pn))
        .collect();
    if !o.deep {
        keep.extend(Tree::open(&common.root)?.ebuilds().iter().map(|e| e.cpv()));
    }
    let now = SystemTime::now();
    let mut victims: Vec<Victim> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    for entry in portage_binpkg::populate_local_pkgdir(&dir, true, false)? {
        let Some(cpv) = entry.get("CPV") else {
            continue;
        };
        let cp = package_of(cpv);
        let Some(rel) = entry.get("PATH").filter(|p| !p.is_empty()) else {
            continue;
        };
        let path = dir.join(rel);
        if keep.contains(cpv)
            || (o.deep && o.package_names && installed_cps.contains(&cp))
            || o.exclude.iter().any(|r| r.is_match(cpv) || r.is_match(&cp))
            || !seen.insert(path.clone())
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_file() && old_enough(&meta, o, now) {
            victims.push(Victim {
                label: cpv.clone(),
                path,
                bytes: meta.len(),
            });
        }
    }
    victims.sort_by(|a, b| (&a.label, &a.path).cmp(&(&b.label, &b.path)));
    Ok(Some((dir, victims)))
}

/// `category/name` of `category/name-1.2-r1`.
fn package_of(cpv: &str) -> String {
    let Some((cat, pf)) = cpv.split_once('/') else {
        return cpv.to_string();
    };
    match super::atom_split::split_pnv(pf) {
        Some((pn, _, _)) => format!("{cat}/{pn}"),
        None => cpv.to_string(),
    }
}

/// Deletes (unless `-p`) and prints the victims, then repairs the binary
/// package index when packages were removed.
fn report(
    common: &Common,
    (mode, o, dir): (Mode, &Opts, &Path),
    victims: Vec<Victim>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let as_json = common.output == Output::Json;
    let what = if mode == Mode::Distfiles {
        "distfiles"
    } else {
        "packages"
    };
    let (mut rc, mut freed, mut removed_any) = (0, 0, false);
    for v in &victims {
        let removed = if o.pretend {
            false
        } else {
            match remove(dir, &v.path) {
                Ok(()) => true,
                Err(e) => {
                    let _ = writeln!(err, "eclean: {e}");
                    rc = crate::EXIT_ERROR;
                    continue;
                }
            }
        };
        removed_any |= removed;
        freed += v.bytes;
        if o.quiet {
            continue;
        }
        let line = if as_json {
            json::object(&[
                ("action", json::string(what)),
                ("path", json::string(&v.path.to_string_lossy())),
                ("bytes", v.bytes.to_string()),
                ("removed", removed.to_string()),
            ])
        } else {
            let (n, unit) = human(v.bytes);
            format!(" [ {n:>3} {unit} ] {}", v.label)
        };
        let _ = writeln!(out, "{line}");
    }
    if !o.quiet && !as_json {
        let (n, unit) = human(freed);
        let would = if o.pretend { "that would be " } else { "" };
        let _ = writeln!(
            out,
            " * Total space {would}freed in {what} directory: {n} {unit}"
        );
    }
    if mode == Mode::Packages
        && removed_any
        && let Err(e) = rewrite_index(dir)
    {
        let _ = writeln!(err, "eclean: {e}");
        rc = crate::EXIT_ERROR;
    }
    rc
}

/// Removes `path` when it is a plain file whose real location is inside
/// `dir`: no link in the way, no `..`. Nothing else is ever unlinked.
fn remove(dir: &Path, path: &Path) -> Result<(), String> {
    let shown = path.display();
    let plain = path
        .strip_prefix(dir)
        .is_ok_and(|rel| rel.components().all(|c| matches!(c, Component::Normal(_))));
    if !plain {
        return Err(format!("{shown}: outside the directory, not removed"));
    }
    let is_file = fs::symlink_metadata(path).is_ok_and(|m| m.is_file());
    let inside = match (path.parent().map(fs::canonicalize), fs::canonicalize(dir)) {
        (Some(Ok(parent)), Ok(base)) => parent.starts_with(base),
        _ => false,
    };
    if !is_file || !inside {
        return Err(format!(
            "{shown}: not a plain file inside the directory, not removed"
        ));
    }
    fs::remove_file(path).map_err(|e| format!("{shown}: {e}"))
}

/// Writes a fresh `Packages` index when there was one: a temporary file
/// beside it, then one rename. `Packages.gz` is left as it is.
fn rewrite_index(dir: &Path) -> Result<(), String> {
    let index = dir.join("Packages");
    let Ok(old) = fs::read_to_string(&index) else {
        return Ok(());
    };
    let (header, _) = portage_repo::parse_packages_index(&old);
    let fresh = portage_binpkg::populate_local_pkgdir(dir, false, false)?;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let text = portage_binpkg::render_packages_index(&fresh, &header, now);
    let tmp = dir.join("Packages.eclean-tmp");
    let done = fs::write(&tmp, text)
        .and_then(|()| match fs::metadata(&index) {
            Ok(m) => fs::set_permissions(&tmp, m.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| fs::rename(&tmp, &index));
    if let Err(e) = done {
        let _ = fs::remove_file(&tmp);
        return Err(format!("{}: {e}", index.display()));
    }
    Ok(())
}

/// A size in KiB, or MiB past about a thousand KiB, rounded.
fn human(bytes: u64) -> (u64, &'static str) {
    if bytes / 1024 > 1000 {
        ((bytes + 524_288) / 1_048_576, "MiB")
    } else {
        ((bytes + 512) / 1024, "KiB")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn src_uri_gives_file_names() {
        let s = "https://a/b/x-1.tar.gz mirror://gnu/y.tgz -> z.tgz foo? ( http://q/w.zip ) || ( a.bz2 )";
        assert_eq!(src_uri_names(s), ["x-1.tar.gz", "z.tgz", "w.zip", "a.bz2"]);
    }

    #[test]
    fn durations_and_sizes() {
        assert_eq!(
            parse_duration("2w").unwrap(),
            Duration::from_secs(14 * 86400)
        );
        assert_eq!(
            parse_duration("3d").unwrap(),
            Duration::from_secs(3 * 86400)
        );
        assert!(parse_duration("3").is_err());
        assert_eq!(parse_size("10M").unwrap(), 10 << 20);
        assert_eq!(parse_size("7").unwrap(), 7);
        assert!(parse_size("xM").is_err());
    }

    #[test]
    fn package_of_drops_the_version() {
        assert_eq!(package_of("app-misc/foo-1.2-r1"), "app-misc/foo");
    }
}
