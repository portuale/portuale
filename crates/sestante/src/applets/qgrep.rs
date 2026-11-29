//! `qgrep`: search the ebuilds kept in the installed-package database.
//! Only `-J` (installed ebuilds) is done; the tree and eclasses need the
//! repository layer.

use std::io::Write;

use regex::{Regex, RegexBuilder};

use super::args::{self, Parsed};
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: qgrep -J [-I] [-i] [-e|-x] [-N] [-c|-l|-L] [-s] [-S SKIP] [-B N] [-A N] [-R] [-v] [-q] <pattern> [pkgname]...  : grep installed ebuilds";
const KNOWN: &[&str] = &[
    "I",
    "invert-match",
    "i",
    "ignore-case",
    "N",
    "atom-name",
    "c",
    "count",
    "l",
    "list",
    "L",
    "invert-list",
    "e",
    "regexp",
    "x",
    "extended",
    "J",
    "installed",
    "s",
    "skip-comments",
    "R",
    "repo",
    "S",
    "skip",
    "B",
    "before",
    "A",
    "after",
    "v",
    "verbose",
    "q",
    "quiet",
    "C",
    "nocolor",
    "color",
    "h",
    "help",
];
const LATER: &[&str] = &["E", "eclass"];
const MAX_CONTEXT: usize = 254;

/// A line test: a plain substring or a regular expression.
enum Pattern {
    Text { needle: String, fold: bool },
    Regex(Regex),
}

impl Pattern {
    fn new(text: &str, regex: bool, fold: bool) -> Result<Pattern, String> {
        if regex {
            RegexBuilder::new(text)
                .case_insensitive(fold)
                .build()
                .map(Pattern::Regex)
                .map_err(|e| format!("{text}: {e}"))
        } else {
            let needle = if fold {
                text.to_lowercase()
            } else {
                text.to_string()
            };
            Ok(Pattern::Text { needle, fold })
        }
    }

    fn found(&self, line: &str) -> bool {
        match self {
            Pattern::Text { needle, fold: true } => line.to_lowercase().contains(needle),
            Pattern::Text { needle, .. } => line.contains(needle.as_str()),
            Pattern::Regex(r) => r.is_match(line),
        }
    }
}

/// Runs `qgrep`; 0 when a line (or file, with `-l`/`-L`) was reported.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["S", "skip", "B", "before", "A", "after"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        let name = bad.trim_start_matches('-');
        let why = if LATER.contains(&name) {
            "needs the repository tree and is not implemented yet"
        } else {
            "is not an option of qgrep"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    if !p.has(&["J", "installed"]) {
        return fail(
            err,
            "searching the tree needs the repository layer and is not implemented yet; use -J",
        );
    }
    let opts = match Opts::new(&p) {
        Ok(o) => o,
        Err(e) => return fail(err, &e),
    };
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match search(&db, &p, &opts, common.output, out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qgrep: {msg}");
    crate::EXIT_ERROR
}

/// The options turned into what the search needs.
struct Opts {
    pattern: Pattern,
    skip: Option<Pattern>,
    invert: bool,
    comments: bool,
    before: usize,
    after: usize,
}

fn number(p: &Parsed, names: &[&str]) -> Result<usize, String> {
    match p.value(names) {
        None => Ok(0),
        Some(v) => {
            let n: usize = v.parse().map_err(|_| format!("{v}: not a valid integer"))?;
            if n > MAX_CONTEXT {
                return Err(format!("{n}: silly value!"));
            }
            Ok(n)
        }
    }
}

impl Opts {
    fn new(p: &Parsed) -> Result<Opts, String> {
        let regex = p.has(&["e", "regexp", "x", "extended"]);
        let fold = p.has(&["i", "ignore-case"]);
        let skip = p
            .value(&["S", "skip"])
            .map(|s| Pattern::new(s, regex, fold))
            .transpose()?;
        Ok(Opts {
            pattern: Pattern::new(&p.pos[0], regex, fold)?,
            skip,
            invert: p.has(&["I", "invert-match"]),
            comments: p.has(&["s", "skip-comments"]),
            before: number(p, &["B", "before"])?,
            after: number(p, &["A", "after"])?,
        })
    }

    /// Whether `line` is one the search ignores.
    fn skipped(&self, line: &str) -> bool {
        (self.comments && line.trim_start_matches([' ', '\t']).starts_with('#'))
            || self.skip.as_ref().is_some_and(|s| s.found(line))
    }
}

fn search(
    db: &ReadDb,
    p: &Parsed,
    o: &Opts,
    output: Output,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let atoms = &p.pos[1..];
    let by_atom = p.has(&["N", "atom-name"]) || p.has(&["R", "repo"]);
    let quiet = p.has(&["q", "quiet"]);
    let lineno = p.count(&["v", "verbose"]) > 1;
    let list = p.has(&["l", "list"]);
    let unlist = p.has(&["L", "invert-list"]);
    let count = p.has(&["c", "count"]);
    let mut found = false;
    for pkg in Pkg::all(db)? {
        if !atoms.is_empty() && !atoms.iter().any(|a| matches(a, &pkg, true)) {
            continue;
        }
        let Some(bytes) = db.file(&pkg.key, &format!("{}.ebuild", pkg.key.pf))? else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text
            .lines()
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        let chosen: Vec<bool> = lines
            .iter()
            .map(|l| !o.skipped(l) && o.pattern.found(l) != o.invert)
            .collect();
        let n = chosen.iter().filter(|c| **c).count();
        let repo = db.field(&pkg.key, "repository")?;
        let mut label = if by_atom {
            pkg.cpv()
        } else {
            format!("{}/{}/{}.ebuild", pkg.key.category, pkg.pn, pkg.key.pf)
        };
        if p.has(&["R", "repo"]) && !repo.is_empty() {
            label.push_str("::");
            label.push_str(&repo);
        }
        let cpv = pkg.cpv();
        let record = |extra: &[(&str, String)]| {
            let mut f = vec![("cpv", json::string(&cpv))];
            f.extend(extra.iter().map(|(k, v)| (*k, v.clone())));
            json::object(&f)
        };
        let mut emit = |line: String| writeln!(out, "{line}").map_err(|e| e.to_string());
        if list || unlist {
            if (n > 0) == list {
                found = true;
                emit(if output == Output::Json {
                    record(&[])
                } else {
                    label
                })?;
            }
        } else if count {
            if n > 0 {
                found = true;
                emit(if output == Output::Json {
                    record(&[("count", n.to_string())])
                } else if quiet {
                    n.to_string()
                } else {
                    format!("{label}:{n}")
                })?;
            }
        } else if n > 0 {
            found = true;
            let mut last: Option<usize> = None;
            for i in 0..lines.len() {
                let hit = chosen[i];
                // A line is shown when chosen, or within the context of a chosen one.
                let context = !hit
                    && ((i + 1..lines.len().min(i + 1 + o.before)).any(|j| chosen[j])
                        || (i.saturating_sub(o.after)..i).any(|j| chosen[j]));
                if !hit && !context {
                    continue;
                }
                if (o.before > 0 || o.after > 0) && last.is_some_and(|l| i > l + 1) {
                    emit("--".to_string())?;
                }
                last = Some(i);
                let sep = if hit { ':' } else { '-' };
                let text = lines[i];
                emit(if output == Output::Json {
                    record(&[
                        ("line", (i + 1).to_string()),
                        ("text", json::string(text)),
                        ("match", hit.to_string()),
                    ])
                } else {
                    let mut s = String::new();
                    if !quiet {
                        s.push_str(&label);
                        s.push(sep);
                    }
                    if lineno {
                        s.push_str(&format!("{}{sep}", i + 1));
                    }
                    s.push_str(text);
                    s
                })?;
            }
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_patterns_are_substrings_and_fold_case_on_request() {
        let t = Pattern::new("Inherit", false, false).unwrap();
        assert!(t.found("Inherit foo") && !t.found("inherit foo"));
        let f = Pattern::new("Inherit", false, true).unwrap();
        assert!(f.found("inherit foo"));
        let r = Pattern::new("^EAPI=[0-9]$", true, false).unwrap();
        assert!(r.found("EAPI=8") && !r.found(" EAPI=8"));
    }

    #[test]
    fn comment_and_skip_lines_are_ignored() {
        let o = Opts {
            pattern: Pattern::new("x", false, false).unwrap(),
            skip: Some(Pattern::new("zz", false, false).unwrap()),
            invert: false,
            comments: true,
            before: 0,
            after: 0,
        };
        assert!(o.skipped("  # x"));
        assert!(o.skipped("x zz"));
        assert!(!o.skipped("x # trailing"));
    }
}
