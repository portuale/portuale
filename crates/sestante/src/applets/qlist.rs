//! `qlist`: list installed packages, or the files a package installed.

use std::io::Write;

use portage_vdb::contents;

use super::args::{self, Parsed};
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: qlist [-I] [-S[S]] [-R] [-e] [-d] [-o] [-s] [-v] [-q] [--showdebug] <pkgname>...  : list files owned by pkgname";
const KNOWN: &[&str] = &[
    "showdebug",
    "I",
    "installed",
    "S",
    "slots",
    "R",
    "repo",
    "e",
    "exact",
    "d",
    "dir",
    "o",
    "obj",
    "s",
    "sym",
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
const LATER: &[&str] = &["k", "t", "U", "c", "m", "F", "format", "D"];

/// Runs `qlist`; 0 when something was listed, 1 when nothing matched.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &[]) {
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
            "is not implemented yet"
        } else {
            "is not an option of qlist"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    let installed = p.has(&["I", "installed"]);
    if p.pos.is_empty() && !installed {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match list(&db, &p, installed, common.output, out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qlist: {msg}");
    crate::EXIT_ERROR
}

fn list(
    db: &ReadDb,
    p: &Parsed,
    installed: bool,
    output: Output,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let exact = p.has(&["e", "exact"]);
    let mut shown = false;
    for key in db.entries()? {
        let Some(pkg) = Pkg::load(db, key)? else {
            continue;
        };
        if !p.pos.is_empty() && !p.pos.iter().any(|a| matches(a, &pkg, exact)) {
            continue;
        }
        shown = true;
        if installed {
            write_installed(db, &pkg, p, output, out)?;
        } else {
            write_files(db, &pkg, p, output, out)?;
        }
    }
    Ok(shown)
}

fn write_installed(
    db: &ReadDb,
    k: &Pkg,
    p: &Parsed,
    output: Output,
    out: &mut dyn Write,
) -> Result<(), String> {
    let cpv = k.cpv();
    let mut name = k.name(p.has(&["v", "verbose"]));
    let slot = match p.count(&["S", "slots"]) {
        0 => None,
        1 => Some(k.slot.split('/').next().unwrap_or("").to_string()),
        _ => Some(k.slot.clone()),
    };
    if let Some(s) = &slot {
        name.push(':');
        name.push_str(s);
    }
    let repo = db.field(&k.key, "repository")?;
    if p.has(&["R", "repo"]) && !repo.is_empty() {
        name.push_str("::");
        name.push_str(&repo);
    }
    let line = if output == Output::Json {
        json::object(&[
            ("cpv", json::string(&cpv)),
            ("slot", json::string(&k.slot)),
            (
                "repo",
                json::opt((!repo.is_empty()).then_some(repo.as_str())),
            ),
        ])
    } else {
        name
    };
    writeln!(out, "{line}").map_err(|e| e.to_string())
}

fn write_files(
    db: &ReadDb,
    k: &Pkg,
    p: &Parsed,
    output: Output,
    out: &mut dyn Write,
) -> Result<(), String> {
    let wanted: Vec<&str> = [
        ("d", "dir", "dir"),
        ("o", "obj", "obj"),
        ("s", "sym", "sym"),
    ]
    .iter()
    .filter(|(s, l, _)| p.has(&[s, l]))
    .map(|(_, _, kind)| *kind)
    .collect();
    let show_debug = p.has(&["showdebug"]);
    let cpv = format!("{}/{}", k.key.category, k.key.pf);
    for (kind, path) in contents::paths(&db.contents(&k.key)?) {
        // Directories only with -d; everything else when no type is asked for.
        let shown = if wanted.is_empty() {
            kind != "dir"
        } else {
            wanted.contains(&kind)
        };
        if !shown || (!show_debug && is_debug(path)) {
            continue;
        }
        let path = if kind == "dir" && !path.ends_with('/') {
            format!("{path}/")
        } else {
            path.to_string()
        };
        let line = if output == Output::Json {
            json::object(&[
                ("cpv", json::string(&cpv)),
                ("type", json::string(kind)),
                ("path", json::string(&path)),
            ])
        } else {
            path
        };
        writeln!(out, "{line}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Debug-symbol trees, hidden unless `--showdebug`.
fn is_debug(path: &str) -> bool {
    ["/usr/lib/debug", "/usr/src/debug"].iter().any(|d| {
        path.strip_prefix(d)
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
    })
}
