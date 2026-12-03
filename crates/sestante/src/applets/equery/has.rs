//! `equery has`: installed packages whose recorded variable holds a word.

use std::io::Write;

use super::list::{self, Spec, fail, heading, options, row};
use super::{Eq, query};
use crate::applets::pkgmatch::Pkg;
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: equery has [--package ATOM] [-F TEMPLATE] <ENV_VAR> [<word>...]  : list installed packages whose ENV_VAR has the word";
const KNOWN: &[&str] = &["h", "help", "F", "format", "package", "i", "installed"];
const LATER: &[&str] = &[
    "I",
    "exclude-installed",
    "o",
    "overlay-tree",
    "p",
    "portage-tree",
];
/// Variables whose words carry a `+` or `-` default marker that is not part of the word.
const MARKED: &[&str] = &["USE", "IUSE", "CFLAGS", "CXXFLAGS", "LDFLAGS"];

/// Runs `equery has`; 0 when something matched, 1 when nothing did.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let spec = Spec {
        module: "has",
        with_value: &["F", "format", "package"],
        known: KNOWN,
        later: LATER,
        usage: USAGE,
    };
    let p = match options(&spec, argv, out, err) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let Some((var, words)) = p.pos.split_first() else {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    };
    let atom = p.value(&["package"]);
    if words.is_empty() && atom.is_none() {
        return fail(err, "has", "ENV_VAR needs a word to look for or --package");
    }
    let found = ReadDb::open(eq.common).and_then(|db| {
        let pkgs = query::select(&db, atom.unwrap_or("*/*"), false)?;
        if words.is_empty() {
            show(eq, &db, &pkgs, (var, atom.unwrap_or("")), out)
        } else {
            search((eq, &db), &pkgs, (var, words), list::template(&p), out)
        }
    });
    match found {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, "has", &e),
    }
}

/// The words of `var` as `pkg` recorded them.
fn words(db: &ReadDb, pkg: &Pkg, var: &str) -> Result<Vec<String>, String> {
    let text = recorded(db, pkg, var)?;
    let marked = MARKED.contains(&var);
    Ok(text
        .split_whitespace()
        .map(|w| {
            if marked {
                w.trim_start_matches(['+', '-'])
            } else {
                w
            }
            .to_string()
        })
        .collect())
}

/// The text of one variable of an installed package: a metadata field, or
/// else the file of that name in its entry; empty when there is neither.
fn recorded(db: &ReadDb, pkg: &Pkg, var: &str) -> Result<String, String> {
    match db.field(&pkg.key, var) {
        Ok(text) => Ok(text),
        Err(_) => Ok(db
            .file(&pkg.key, var)?
            .map(|b| String::from_utf8_lossy(&b).trim().to_string())
            .unwrap_or_default()),
    }
}

/// `--package` without a word: prints the variable of the one package named.
/// In JSON mode it is one object: the variable name and its value.
fn show(
    eq: &Eq,
    db: &ReadDb,
    pkgs: &[Pkg],
    (var, atom): (&str, &str),
    out: &mut dyn Write,
) -> Result<bool, String> {
    match pkgs {
        [] => Err(format!("No installed packages matching '{atom}'")),
        [pkg] => {
            let value = recorded(db, pkg, var)?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let line = if eq.common.output == Output::Json {
                json::object(&[("var", json::string(var)), ("value", json::string(&value))])
            } else {
                value
            };
            writeln!(out, "{line}").map_err(|e| e.to_string())?;
            Ok(true)
        }
        many => {
            let names: Vec<String> = many.iter().map(|p| p.cpv()).collect();
            Err(format!("'{atom}' is ambiguous: {}", names.join(", ")))
        }
    }
}

fn search(
    (eq, db): (&Eq, &ReadDb),
    pkgs: &[Pkg],
    (var, exprs): (&str, &[String]),
    tpl: Option<&str>,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let mut found = false;
    for (i, expr) in exprs.iter().enumerate() {
        if i > 0 && eq.verbose() {
            writeln!(out).map_err(|e| e.to_string())?;
        }
        heading(eq, out, &format!("{var} {expr} ... "));
        for pkg in pkgs {
            if words(db, pkg, var)?.iter().any(|w| w == expr) {
                found = true;
                row(eq, db, pkg, tpl, out)?;
            }
        }
    }
    Ok(found)
}
