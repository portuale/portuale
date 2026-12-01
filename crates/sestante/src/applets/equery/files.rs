//! `equery files`: the files a package installed, as its `CONTENTS` records them.

use std::collections::HashSet;
use std::io::Write;

use portage_vdb::contents::{self, ContentsLine};

use super::Eq;
use super::query::select;
use crate::applets::args::{self, Parsed};
use crate::applets::pkgmatch::Pkg;
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: equery files [-m] [-s] [-t] [--tree] [-f RULES] <package>...\n\
RULES: comma list of dir obj sym dev path conf cmd doc man info fifo";
const KNOWN: &[&str] = &[
    "m",
    "md5sum",
    "s",
    "timestamp",
    "t",
    "type",
    "tree",
    "f",
    "filter",
    "e",
    "exact-name",
    "h",
    "help",
];
const RULES: &[&str] = &[
    "dir", "obj", "sym", "dev", "path", "conf", "cmd", "doc", "man", "info", "fifo",
];

/// Runs `equery files`.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["f", "filter"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of equery files"));
    }
    let rules = match rules_of(&p) {
        Ok(r) => r,
        Err(e) => return fail(err, &e),
    };
    if rules.iter().any(|r| r == "conf") {
        return super::todo(err, "files -f conf");
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let db = match ReadDb::open(eq.common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match list(
        &Job {
            eq,
            db: &db,
            p: &p,
            rules: &rules,
        },
        out,
    ) {
        Ok(None) => 0,
        Ok(Some(missing)) => {
            let _ = writeln!(
                err,
                "equery files: no installed package matches '{missing}'"
            );
            1
        }
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "equery files: {msg}");
    crate::EXIT_ERROR
}

/// The `-f` rules, checked against the known names.
fn rules_of(p: &Parsed) -> Result<Vec<String>, String> {
    let mut v = Vec::new();
    for opt in p.opts.iter().filter(|(n, _)| n == "f" || n == "filter") {
        for r in opt.1.as_deref().unwrap_or("").split(',') {
            if !RULES.contains(&r) {
                return Err(format!("invalid filter rule '{r}'"));
            }
            v.push(r.to_string());
        }
    }
    Ok(v)
}

/// What one run works with.
struct Job<'a> {
    eq: &'a Eq<'a>,
    db: &'a ReadDb,
    p: &'a Parsed,
    rules: &'a [String],
}

/// Prints every query; the first one with no package stops the run and is returned.
fn list(job: &Job, out: &mut dyn Write) -> Result<Option<String>, String> {
    let Job { eq, db, p, .. } = job;
    let text_out = eq.common.output == Output::Text;
    let mut first = true;
    for arg in &p.pos {
        let pkgs = select(db, arg, false)?;
        if pkgs.is_empty() {
            return Ok(Some(arg.clone()));
        }
        if !first && text_out {
            writeln!(out).map_err(|e| e.to_string())?;
        }
        first = false;
        if !eq.quiet && text_out {
            writeln!(out, " * Searching for {arg} ...").map_err(|e| e.to_string())?;
        }
        for pkg in &pkgs {
            show(job, pkg, out)?;
        }
    }
    Ok(None)
}

fn show(job: &Job, pkg: &Pkg, out: &mut dyn Write) -> Result<(), String> {
    let Job { eq, db, p, rules } = job;
    let text = db.contents(&pkg.key)?;
    let mut rows: Vec<ContentsLine> = text.lines().filter_map(contents::parse_line).collect();
    rows.sort_by(|a, b| a.path().cmp(b.path()));
    let json_out = eq.common.output == Output::Json;
    let tree = p.has(&["tree"]) && !json_out;
    if !eq.quiet && !json_out {
        writeln!(out, " * Contents of {}:", pkg.cpv()).map_err(|e| e.to_string())?;
    }
    let keep: Vec<&ContentsLine> = if tree || rules.is_empty() {
        rows.iter().collect()
    } else {
        let holders = path_holders(&rows);
        let path_var = std::env::var("PATH").unwrap_or_default();
        rows.iter()
            .filter(|r| rules.iter().any(|rule| fits(rule, r, &holders, &path_var)))
            .collect()
    };
    for r in keep {
        let line = if json_out {
            json_row(pkg, r)
        } else if tree {
            tree_row(r)
        } else {
            plain_row(r, p, !eq.quiet)
        };
        writeln!(out, "{line}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The directories that directly hold something that is not a directory.
fn path_holders(rows: &[ContentsLine]) -> HashSet<String> {
    rows.iter()
        .filter(|r| !matches!(r, ContentsLine::Dir { .. }))
        .map(|r| parent(r.path()).to_string())
        .collect()
}

fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(i) => &path[..i],
    }
}

/// Whether `line` is picked by one filter rule.
fn fits(rule: &str, line: &ContentsLine, holders: &HashSet<String>, path_var: &str) -> bool {
    let path = line.path();
    let file_like = matches!(line, ContentsLine::Obj { .. } | ContentsLine::Sym { .. });
    match rule {
        "dir" => matches!(line, ContentsLine::Dir { .. }),
        "obj" => matches!(line, ContentsLine::Obj { .. }),
        "sym" => matches!(line, ContentsLine::Sym { .. }),
        "dev" => matches!(line, ContentsLine::Dev { .. }),
        "fifo" => matches!(line, ContentsLine::Fif { .. }),
        "path" => matches!(line, ContentsLine::Dir { .. }) && holders.contains(path),
        "cmd" => {
            file_like
                && path_var
                    .split(':')
                    .any(|d| d.trim_end_matches('/') == parent(path))
        }
        "doc" | "man" | "info" => {
            matches!(line, ContentsLine::Obj { .. })
                && path.starts_with(&format!("/usr/share/{rule}/"))
        }
        _ => false,
    }
}

/// The row in the `-t` type column.
fn type_word(line: &ContentsLine) -> &'static str {
    match line {
        ContentsLine::Obj { .. } => "file",
        ContentsLine::Fif { .. } => "fifo",
        l => l.kind(),
    }
}

fn plain_row(line: &ContentsLine, p: &Parsed, verbose: bool) -> String {
    let mut s = String::new();
    if p.has(&["t", "type"]) {
        s.push_str(&format!("{:>4} ", type_word(line)));
    }
    s.push_str(line.path());
    if let (true, ContentsLine::Sym { target, .. }) = (verbose, line) {
        s.push_str(" -> ");
        s.push_str(target);
    }
    if p.has(&["s", "timestamp"]) {
        s.push_str("  ");
        if let ContentsLine::Obj { mtime, .. } | ContentsLine::Sym { mtime, .. } = line {
            s.push_str(&stamp(*mtime));
        }
    }
    if p.has(&["m", "md5sum"]) {
        s.push_str("  ");
        if let ContentsLine::Obj { md5, .. } = line {
            s.push_str(md5);
        }
    }
    s
}

/// A tree row: first-level directories at one space, deeper ones with three
/// spaces per level and `>`, files one level below their directory with `+`.
fn tree_row(line: &ContentsLine) -> String {
    let path = line.path();
    let depth = path.split('/').filter(|c| !c.is_empty()).count();
    let name = path.rsplit('/').next().unwrap_or("");
    match line {
        ContentsLine::Dir { .. } if depth <= 1 => format!(" /{name}"),
        ContentsLine::Dir { .. } => format!("{}> /{name}", " ".repeat(3 * (depth - 1))),
        ContentsLine::Sym { target, .. } => {
            format!("{}+ {name} -> {target}", " ".repeat(3 * (depth - 1)))
        }
        _ => format!("{}+ {name}", " ".repeat(3 * (depth.max(1) - 1))),
    }
}

fn json_row(pkg: &Pkg, line: &ContentsLine) -> String {
    let (md5, mtime, target) = match line {
        ContentsLine::Obj { md5, mtime, .. } => (Some(*md5), Some(*mtime), None),
        ContentsLine::Sym { target, mtime, .. } => (None, Some(*mtime), Some(*target)),
        _ => (None, None, None),
    };
    json::object(&[
        ("cpv", json::string(&pkg.cpv())),
        ("type", json::string(line.kind())),
        ("path", json::string(line.path())),
        ("target", json::opt(target)),
        ("md5", json::opt(md5)),
        (
            "mtime",
            mtime.map_or_else(|| "null".into(), |m| m.to_string()),
        ),
    ])
}

/// `YYYY-MM-DD HH:MM:SS` in UTC.
fn stamp(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // Days since 1970-01-01 to a calendar date (the civil-from-days method).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_are_utc_dates() {
        assert_eq!(stamp(0), "1970-01-01 00:00:00");
        assert_eq!(stamp(1_700_000_000), "2023-11-14 22:13:20");
    }

    #[test]
    fn parents_of_paths() {
        assert_eq!(parent("/bin/sed"), "/bin");
        assert_eq!(parent("/sed"), "/");
    }
}
