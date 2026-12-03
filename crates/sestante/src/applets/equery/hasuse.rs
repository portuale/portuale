//! `equery hasuse`: installed packages whose `IUSE` has a flag.

use std::io::Write;

use super::list::{self, Spec, fail, heading, options, row};
use super::{Eq, query};
use crate::ctx::ReadDb;

const USAGE: &str = "usage: equery hasuse [-F TEMPLATE] <USE-flag>...  : list installed packages that have a USE flag";
const KNOWN: &[&str] = &["h", "help", "F", "format", "i", "installed"];
const LATER: &[&str] = &[
    "I",
    "exclude-installed",
    "o",
    "overlay-tree",
    "p",
    "portage-tree",
];

/// Runs `equery hasuse`; 0 when some package has a flag, 1 when none has.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let spec = Spec {
        module: "hasuse",
        with_value: &["F", "format"],
        known: KNOWN,
        later: LATER,
        usage: USAGE,
    };
    let p = match options(&spec, argv, out, err) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let found =
        ReadDb::open(eq.common).and_then(|db| search(eq, &db, &p.pos, list::template(&p), out));
    match found {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, "hasuse", &e),
    }
}

fn search(
    eq: &Eq,
    db: &ReadDb,
    flags: &[String],
    tpl: Option<&str>,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let pkgs = query::select(db, "*/*", false)?;
    let mut found = false;
    for (i, flag) in flags.iter().enumerate() {
        if i > 0 && eq.verbose() {
            writeln!(out).map_err(|e| e.to_string())?;
        }
        heading(eq, out, &format!("USE flag {flag} ... "));
        for pkg in &pkgs {
            let iuse = db.field(&pkg.key, "IUSE")?;
            if iuse
                .split_whitespace()
                .any(|w| w.trim_start_matches(['+', '-']) == flag)
            {
                found = true;
                row(eq, db, pkg, tpl, out)?;
            }
        }
    }
    Ok(found)
}
