//! `equery belongs`: which installed packages own a file.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use portage_vdb::contents::{self, ContentsLine};
use regex::Regex;

use super::Eq;
use crate::applets::args::{self, Parsed};
use crate::applets::pkgmatch::Pkg;
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: equery belongs [-f] [-e] [-n] <filename>...\n\
  -f, --full-regex  the queries are regular expressions\n\
  -e, --early-out   stop at the first match\n\
  -n, --name-only   print the package name without the version";
const KNOWN: &[&str] = &[
    "f",
    "full-regex",
    "e",
    "early-out",
    "earlyout",
    "n",
    "name-only",
    "h",
    "help",
];

/// Runs `equery belongs`; 0 when some file has an owner, 1 when none has.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &[]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of equery belongs"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let db = match ReadDb::open(eq.common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match search(eq, &db, &p, out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "equery belongs: {msg}");
    crate::EXIT_ERROR
}

/// What a file name must satisfy to be a hit.
enum Matcher {
    Regex(Regex),
    /// Absolute paths (the query and its real path) or path suffixes.
    Paths {
        exact: Vec<String>,
        suffix: Vec<String>,
    },
}

impl Matcher {
    fn hits(&self, path: &str) -> bool {
        match self {
            Matcher::Regex(re) => re.is_match(path),
            Matcher::Paths { exact, suffix } => {
                exact.iter().any(|e| e == path)
                    || suffix.iter().any(|s| path.ends_with(&format!("/{s}")))
            }
        }
    }
}

fn matcher(queries: &[String], regex: bool, root: &Path) -> Result<Matcher, String> {
    if regex {
        let all = queries
            .iter()
            .map(|q| format!("(?:{q})"))
            .collect::<Vec<_>>()
            .join("|");
        return Regex::new(&all)
            .map(Matcher::Regex)
            .map_err(|e| format!("bad pattern: {e}"));
    }
    let (mut exact, mut suffix) = (Vec::new(), Vec::new());
    for q in queries {
        let q = if q.starts_with("./") || q.starts_with("../") {
            absolute(q)
        } else {
            squeeze(q)
        };
        if q.starts_with('/') {
            exact.extend(real_spelling(&q, root));
            exact.push(q);
        } else {
            suffix.push(q);
        }
    }
    Ok(Matcher::Paths { exact, suffix })
}

/// `q` with repeated slashes collapsed.
fn squeeze(q: &str) -> String {
    let mut s = String::new();
    for c in q.chars() {
        if !(c == '/' && s.ends_with('/')) {
            s.push(c);
        }
    }
    s
}

/// A relative path made absolute against the current directory, `.` and `..` folded.
fn absolute(q: &str) -> String {
    let joined = std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("/"))
        .join(q);
    let mut parts: Vec<String> = Vec::new();
    for c in joined.components() {
        match c {
            Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            _ => {}
        }
    }
    format!("/{}", parts.join("/"))
}

/// The path `q` has once its directory symlinks are resolved inside `root`,
/// when that differs from `q` (`/lib/x` is `/usr/lib/x` on a merged-usr system).
fn real_spelling(q: &str, root: &Path) -> Option<String> {
    let p = Path::new(q);
    let (parent, base) = (p.parent()?, p.file_name()?);
    let real_root = std::fs::canonicalize(root).ok()?;
    let real = std::fs::canonicalize(root.join(parent.strip_prefix("/").unwrap_or(parent))).ok()?;
    let alt = Path::new("/")
        .join(real.strip_prefix(&real_root).ok()?)
        .join(base)
        .to_string_lossy()
        .into_owned();
    (alt != q).then_some(alt)
}

fn search(eq: &Eq, db: &ReadDb, p: &Parsed, out: &mut dyn Write) -> Result<bool, String> {
    let m = matcher(&p.pos, p.has(&["f", "full-regex"]), &eq.common.root)?;
    let json_out = eq.common.output == Output::Json;
    if !eq.quiet && !json_out {
        writeln!(out, " * Searching for {} ...", p.pos.join(",")).map_err(|e| e.to_string())?;
    }
    let style = if json_out {
        Style::Json
    } else if eq.quiet {
        Style::Quiet
    } else {
        Style::Verbose
    };
    let (name_only, early) = (
        p.has(&["n", "name-only"]),
        p.has(&["e", "early-out", "earlyout"]),
    );
    let mut found = false;
    for pkg in candidates(db, &m)? {
        let text = db.contents(&pkg.key)?;
        for line in text.lines().filter_map(contents::parse_line) {
            if !m.hits(line.path()) {
                continue;
            }
            found = true;
            writeln!(out, "{}", row(&pkg, &line, name_only, style)).map_err(|e| e.to_string())?;
            if early {
                return Ok(true);
            }
        }
    }
    Ok(found)
}

/// The installed packages worth scanning, sorted by category, name, version.
/// An exact-path query asks the database for owners instead of reading everything.
fn candidates(db: &ReadDb, m: &Matcher) -> Result<Vec<Pkg>, String> {
    let mut pkgs = match m {
        Matcher::Paths { exact, suffix } if suffix.is_empty() => {
            let wanted: Vec<&[u8]> = exact.iter().map(|s| s.as_bytes()).collect();
            let mut seen = HashSet::new();
            let mut v = Vec::new();
            for (_, key) in db.owners(&wanted)? {
                if seen.insert(key.clone()) {
                    v.extend(Pkg::load(db, key)?);
                }
            }
            v
        }
        _ => Pkg::all(db)?,
    };
    pkgs.sort_by(|a, b| {
        (&a.key.category, &a.pn)
            .cmp(&(&b.key.category, &b.pn))
            .then_with(|| portage_versions::vercmp(&a.pv, &b.pv).unwrap_or(0).cmp(&0))
    });
    Ok(pkgs)
}

/// How a row is written.
#[derive(Clone, Copy, PartialEq)]
enum Style {
    Json,
    Quiet,
    Verbose,
}

fn row(pkg: &Pkg, line: &ContentsLine, name_only: bool, style: Style) -> String {
    let target = match line {
        ContentsLine::Sym { target, .. } => Some(*target),
        _ => None,
    };
    if style == Style::Json {
        return json::object(&[
            ("cpv", json::string(&pkg.cpv())),
            ("type", json::string(line.kind())),
            ("path", json::string(line.path())),
            ("target", json::opt(target)),
        ]);
    }
    let name = pkg.name(!name_only);
    if style == Style::Quiet {
        return name;
    }
    match target {
        Some(t) => format!("{name} ({} -> {t})", line.path()),
        None => format!("{name} ({})", line.path()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slashes_collapse() {
        assert_eq!(squeeze("/usr//bin///sed"), "/usr/bin/sed");
    }

    #[test]
    fn suffix_and_exact_matching() {
        let m = Matcher::Paths {
            exact: vec!["/bin/sed".into()],
            suffix: vec!["share/x".into()],
        };
        assert!(m.hits("/bin/sed") && m.hits("/usr/share/x"));
        assert!(!m.hits("/usr/bin/sed") && !m.hits("/usr/myshare/x"));
    }
}
