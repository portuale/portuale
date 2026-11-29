//! `qwhich`: where a package's files are kept. Only `-I` (the installed
//! database) is done; the tree and binary packages need the repository layer.

use std::io::Write;

use super::args;
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: qwhich -I [-d] [-p] <pkg>...  : find path to the installed pkg";
const KNOWN: &[&str] = &[
    "I", "vdb", "d", "dir", "p", "pretty", "v", "verbose", "q", "quiet", "C", "nocolor", "color",
    "h", "help",
];
const LATER: &[&str] = &[
    "b",
    "binpkg",
    "t",
    "tree",
    "R",
    "repo",
    "f",
    "first",
    "l",
    "latest",
    "T",
    "novirtual",
    "A",
    "noacct",
    "F",
    "format",
];

/// Runs `qwhich -I`; 0 when a package matched, 1 when none did.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "qwhich: {msg}");
        crate::EXIT_ERROR
    };
    let p = match args::parse(argv, &["F", "format"]) {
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
            "needs the repository layer and is not implemented yet"
        } else {
            "is not an option of qwhich"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    if !p.has(&["I", "vdb"]) {
        return fail(
            err,
            "looking in the tree needs the repository layer and is not implemented yet; use -I",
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
    let mut found = false;
    let pkgs = match Pkg::all(&db) {
        Ok(v) => v,
        Err(e) => return fail(err, &e),
    };
    for pkg in pkgs
        .iter()
        .filter(|k| p.pos.iter().any(|a| matches(a, k, true)))
    {
        let Some(dir) = db.entry_dir(&pkg.key) else {
            return fail(err, "this database has no file paths; use --vdb=files");
        };
        found = true;
        let path = if p.has(&["d", "dir"]) {
            dir.display().to_string()
        } else if p.has(&["p", "pretty"]) {
            pkg.name(false)
        } else {
            dir.join(format!("{}.ebuild", pkg.key.pf))
                .display()
                .to_string()
        };
        let line = if common.output == Output::Json {
            json::object(&[
                ("cpv", json::string(&pkg.cpv())),
                ("path", json::string(&path)),
            ])
        } else {
            path
        };
        let _ = writeln!(out, "{line}");
    }
    u8::from(!found)
}
