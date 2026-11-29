//! `qcheck`: compare the files of installed packages with their `CONTENTS`.
//! Read-only: the original's `-u` (rewrite `CONTENTS`) is refused.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use md5::Md5;
use portage_vdb::contents::{ContentsLine, parse_line};
use regex::Regex;
use sha1::{Digest, Sha1};

use super::args::{self, Parsed};
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: qcheck [-s REGEX] [-A] [-B] [-H] [-T] [-v] [-F FORMAT] [pkgname]...  : verify installed files against CONTENTS";
const KNOWN: &[&str] = &[
    "F", "format", "s", "skip", "A", "noafk", "B", "badonly", "H", "nohash", "T", "nomtime", "v",
    "verbose", "q", "quiet", "C", "nocolor", "color", "h", "help",
];
const LATER: &[&str] = &["P", "skip-protected", "p", "prelink"];

/// One thing wrong with one file.
struct Problem {
    kind: &'static str,
    path: String,
    detail: String,
}

/// Runs `qcheck`; 0 when every checked file is good, 1 otherwise.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["F", "format", "s", "skip"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if p.has(&["u", "update"]) {
        return fail(
            err,
            "-u would rewrite CONTENTS; sestante only reads the database",
        );
    }
    if let Some(bad) = p.unknown(KNOWN) {
        let name = bad.trim_start_matches('-');
        let why = if LATER.contains(&name) {
            "needs the configuration layer and is not implemented yet"
        } else {
            "is not an option of qcheck"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    let mut skips = Vec::new();
    for (name, v) in &p.opts {
        if matches!(name.as_str(), "s" | "skip") {
            match Regex::new(v.as_deref().unwrap_or("")) {
                Ok(r) => skips.push(r),
                Err(e) => return fail(err, &format!("{}: {e}", v.as_deref().unwrap_or(""))),
            }
        }
    }
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match check_all(&db, common, &p, &skips, out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qcheck: {msg}");
    crate::EXIT_ERROR
}

fn check_all(
    db: &ReadDb,
    common: &Common,
    p: &Parsed,
    skips: &[Regex],
    out: &mut dyn Write,
) -> Result<bool, String> {
    let verbose = p.has(&["v", "verbose"]);
    let mut all_good = true;
    for pkg in Pkg::all(db)? {
        if !p.pos.is_empty() && !p.pos.iter().any(|a| matches(a, &pkg, true)) {
            continue;
        }
        let text = db.contents(&pkg.key)?;
        let mut problems = Vec::new();
        let (mut total, mut ignored) = (0usize, 0usize);
        let mut skipped: Vec<String> = Vec::new();
        for line in text.lines().filter_map(parse_line) {
            if skips.iter().any(|r| r.is_match(line.path())) {
                ignored += 1;
                if p.count(&["v", "verbose"]) > 1 {
                    skipped.push(line.path().to_string());
                }
                continue;
            }
            total += 1;
            if let Some(pr) = check_line(&line, &common.root, p) {
                problems.push(pr);
            }
        }
        let good = total - problems.len();
        all_good &= problems.is_empty();
        let name = if verbose {
            pkg.cpv()
        } else {
            format!("{}/{}", pkg.key.category, pkg.pn)
        };
        let w = |e: std::io::Error| e.to_string();
        if common.output == Output::Json {
            let items: Vec<String> = problems
                .iter()
                .map(|x| {
                    json::object(&[
                        ("type", json::string(x.kind)),
                        ("path", json::string(&x.path)),
                    ])
                })
                .collect();
            writeln!(
                out,
                "{}",
                json::object(&[
                    ("cpv", json::string(&pkg.cpv())),
                    ("good", good.to_string()),
                    ("total", total.to_string()),
                    ("problems", json::array(&items)),
                ])
            )
            .map_err(w)?;
        } else if p.has(&["B", "badonly"]) {
            if !problems.is_empty() {
                writeln!(out, "{name}").map_err(w)?;
            }
        } else {
            writeln!(out, "Checking {name} ...").map_err(w)?;
            for path in &skipped {
                writeln!(out, " SKIP {path}: matches regex").map_err(w)?;
            }
            for x in &problems {
                let d = if verbose { x.detail.as_str() } else { "" };
                writeln!(out, " {}: {}{d}", x.kind, x.path).map_err(w)?;
            }
            let tail = match ignored {
                0 => String::new(),
                1 => " (1 file was ignored)".to_string(),
                n => format!(" ({n} files were ignored)"),
            };
            writeln!(out, "  * {good} out of {total} files are good{tail}").map_err(w)?;
        }
    }
    Ok(all_good)
}

/// What is wrong with the file `line` describes, if anything.
fn check_line(line: &ContentsLine, root: &Path, p: &Parsed) -> Option<Problem> {
    let path = line.path();
    let real = root.join(path.trim_start_matches('/'));
    let problem = |kind, detail: String| {
        Some(Problem {
            kind,
            path: path.to_string(),
            detail,
        })
    };
    let meta = match fs::symlink_metadata(&real) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return if p.has(&["A", "noafk"]) {
                None
            } else {
                problem("AFK", String::new())
            };
        }
        Err(e) => return problem("ERROR", format!(" ({e})")),
    };
    let nohash = p.has(&["H", "nohash"]);
    let nomtime = p.has(&["T", "nomtime"]);
    let recorded_mtime = match line {
        ContentsLine::Obj { mtime, .. } | ContentsLine::Sym { mtime, .. } => *mtime,
        _ => 0,
    };
    if let ContentsLine::Obj { md5, .. } = line
        && !nohash
    {
        match digest(&real, md5.len()) {
            Digest3::Unknown => return problem("UNKNOWN DIGEST", format!(" ({md5})")),
            Digest3::Unreadable(e) => return problem("PERM", format!(" ({e})")),
            Digest3::Value(d) if !d.eq_ignore_ascii_case(md5) => {
                let kind = if md5.len() == 32 {
                    "MD5-DIGEST"
                } else {
                    "SHA1-DIGEST"
                };
                return problem(kind, format!(" (recorded '{md5}' != actual '{d}')"));
            }
            Digest3::Value(_) => {}
        }
    }
    if !nomtime && recorded_mtime != 0 && meta.mtime() != recorded_mtime {
        return problem(
            "MTIME",
            format!(
                " (recorded '{recorded_mtime}' != actual '{}')",
                meta.mtime()
            ),
        );
    }
    None
}

pub(crate) enum Digest3 {
    Value(String),
    Unknown,
    Unreadable(String),
}

/// The hex digest of `path`: MD5 for 32 recorded characters, SHA-1 for 40.
pub(crate) fn digest(path: &Path, recorded_len: usize) -> Digest3 {
    let mut file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) => return Digest3::Unreadable(e.to_string()),
    };
    let mut buf = vec![0u8; 64 * 1024];
    macro_rules! run {
        ($h:expr) => {{
            let mut h = $h;
            loop {
                match file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => Digest::update(&mut h, &buf[..n]),
                    Err(e) => return Digest3::Unreadable(e.to_string()),
                }
            }
            Digest3::Value(
                Digest::finalize(h)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            )
        }};
    }
    match recorded_len {
        32 => run!(Md5::new()),
        40 => run!(Sha1::new()),
        _ => Digest3::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_picks_the_algorithm_from_the_recorded_length() {
        let dir = std::env::temp_dir().join(format!("sestante-qcheck-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a");
        fs::write(&f, b"abc").unwrap();
        let Digest3::Value(m) = digest(&f, 32) else {
            panic!()
        };
        assert_eq!(m, "900150983cd24fb0d6963f7d28e17f72");
        let Digest3::Value(s) = digest(&f, 40) else {
            panic!()
        };
        assert_eq!(s, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert!(matches!(digest(&f, 7), Digest3::Unknown));
        fs::remove_dir_all(dir).ok();
    }
}
