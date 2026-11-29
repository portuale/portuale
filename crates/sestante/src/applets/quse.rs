//! `quse`: which installed packages have a USE flag.

use std::io::Write;

use super::args::{self, Parsed};
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str =
    "usage: quse -I [-e] [-p ATOM] [-R] [-v] <useflag>...  : find installed pkgs using useflags";
const KNOWN: &[&str] = &[
    "I",
    "installed",
    "e",
    "exact",
    "p",
    "package",
    "R",
    "repo",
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
const LATER: &[&str] = &["a", "all", "L", "license", "D", "describe", "F", "format"];

/// Runs `quse`; 0 when a package has the flag, 1 when none does.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["p", "package", "F", "format"]) {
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
            "is not an option of quse"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    if !p.has(&["I", "installed"]) {
        return fail(
            err,
            "searching the tree needs the repository layer and is not implemented yet; use -I",
        );
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match search(&db, &p, common.output, out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "quse: {msg}");
    crate::EXIT_ERROR
}

/// The flag name of an `IUSE` word: without the `+` or `-` default marker.
fn flag(word: &str) -> &str {
    word.trim_start_matches(['+', '-'])
}

fn search(db: &ReadDb, p: &Parsed, output: Output, out: &mut dyn Write) -> Result<bool, String> {
    let exact = p.has(&["e", "exact"]);
    let restrict = p.value(&["p", "package"]);
    let mut found = false;
    for pkg in Pkg::all(db)? {
        if restrict.is_some_and(|r| !matches(r, &pkg, true)) {
            continue;
        }
        let iuse = db.field(&pkg.key, "IUSE")?;
        let words: Vec<&str> = iuse.split_whitespace().collect();
        let hit = |w: &&str| {
            p.pos.iter().any(|a| {
                if exact {
                    flag(w) == a
                } else {
                    flag(w).contains(a.as_str())
                }
            })
        };
        if !words.iter().any(hit) {
            continue;
        }
        found = true;
        let repo = db.field(&pkg.key, "repository")?;
        let line = if output == Output::Json {
            let items: Vec<String> = words.iter().map(|w| json::string(w)).collect();
            json::object(&[
                ("cpv", json::string(&pkg.cpv())),
                (
                    "repo",
                    json::opt((!repo.is_empty()).then_some(repo.as_str())),
                ),
                ("iuse", json::array(&items)),
            ])
        } else {
            let mut name = pkg.name(p.has(&["v", "verbose"]));
            if p.has(&["R", "repo"]) && !repo.is_empty() {
                name.push_str("::");
                name.push_str(&repo);
            }
            format!("{name}: {}", words.join(" "))
        };
        writeln!(out, "{line}").map_err(|e| e.to_string())?;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_markers_are_not_part_of_the_flag() {
        assert_eq!(flag("+readline"), "readline");
        assert_eq!(flag("-doc"), "doc");
        assert_eq!(flag("nls"), "nls");
    }
}
