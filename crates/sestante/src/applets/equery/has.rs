//! `equery has`: packages whose recorded variable holds a word; with `-p`
//! or `-o` the repository tree and the overlays are searched too.

use std::collections::HashSet;
use std::io::Write;

use super::list::{self, Spec, fail, heading, options, row_with};
use super::list_tree::{Scope, candidates, describe, shown};
use super::vis::{Vis, main_repo};
use super::{Eq, query};
use crate::applets::pkgmatch::{Pkg, matches};
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::Tree;

const USAGE: &str = "usage: equery has [-p] [-o] [-I] [--package ATOM] [-F TEMPLATE] <ENV_VAR> [<word>...]  : list packages whose ENV_VAR has the word";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "F",
    "format",
    "package",
    "i",
    "installed",
    "I",
    "exclude-installed",
    "o",
    "overlay-tree",
    "p",
    "portage-tree",
];
const LATER: &[&str] = &[];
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
    let scope = Scope::of(&p);
    if scope.empty() {
        let _ = writeln!(
            err,
            "equery has: Not searching in installed, Portage tree, or overlay. Nothing to do."
        );
        return 1;
    }
    // `--package` without a word prints the installed package's variable;
    // tree ebuilds have no recorded environment to show.
    if scope.tree() && !words.is_empty() {
        return match search_tree(eq, scope, var, words, atom, list::template(&p), out) {
            Ok(true) => 0,
            Ok(false) => 1,
            Err(e) => fail(err, "has", &e),
        };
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

/// Searches installed packages and the tree's, the way `list` merges them.
// Portage: equery/has.py:75, query_in_env; equery/has.py:93-121, display_pkg;
// equery/has.py:207-214, main loop.
#[allow(clippy::too_many_arguments)]
fn search_tree(
    eq: &Eq,
    scope: Scope,
    var: &str,
    words: &[String],
    atom: Option<&str>,
    tpl: Option<&str>,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let db = ReadDb::open(eq.common)?;
    let tree = Tree::open(&eq.common.root)?;
    let all = tree.ebuilds();
    let vis = Vis::load(&eq.common.root, &all);
    let main = main_repo(&eq.common.root);
    let all_installed = query::select(&db, "*/*", false)?;
    let installed_cpvs: HashSet<String> = all_installed.iter().map(Pkg::cpv).collect();
    let mut installed = Vec::new();
    if !scope.exclude {
        for pkg in all_installed {
            let repo = db.field(&pkg.key, "repository")?;
            installed.push((pkg, repo));
        }
    }
    let refs: Vec<_> = all.iter().collect();
    let mut rows = candidates(installed, &refs, &main, scope, &installed_cpvs);
    if let Some(a) = atom {
        rows.retain(|e| matches(a, &e.pkg, true));
    }
    // The text each candidate is searched in: the installed record wins when
    // the package is installed, else the ebuild's metadata.
    let mut probed = Vec::with_capacity(rows.len());
    for e in &rows {
        let described = describe(&vis, e);
        let text = if e.installed {
            recorded(&db, &e.pkg, var)?
        } else {
            described.meta.get(var).cloned().unwrap_or_default()
        };
        probed.push((described, text));
    }
    let mut found = false;
    for (i, expr) in words.iter().enumerate() {
        if i > 0 && eq.verbose() {
            writeln!(out).map_err(|e| e.to_string())?;
        }
        heading(eq, out, &format!("{var} {expr} ... "));
        for (e, (described, text)) in rows.iter().zip(&probed) {
            if split_words(text, var).iter().any(|w| w == expr) {
                // The original counts a filtered row as a match too.
                found = true;
                if shown(e, scope) {
                    row_with(eq, &e.pkg, &described.cols, tpl, out)?;
                }
            }
        }
    }
    Ok(found)
}

/// The words of `text`, without the `+`/`-` default marker of `MARKED` variables.
fn split_words(text: &str, var: &str) -> Vec<String> {
    let marked = MARKED.contains(&var);
    text.split_whitespace()
        .map(|w| {
            if marked {
                w.trim_start_matches(['+', '-'])
            } else {
                w
            }
            .to_string()
        })
        .collect()
}

/// The words of `var` as `pkg` recorded them.
fn words(db: &ReadDb, pkg: &Pkg, var: &str) -> Result<Vec<String>, String> {
    Ok(split_words(&recorded(db, pkg, var)?, var))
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
                super::list::row(eq, db, pkg, tpl, out)?;
            }
        }
    }
    Ok(found)
}
