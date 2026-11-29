//! `qdepends`: the dependencies of installed packages, or who depends on a name.

use std::io::Write;

use super::args::{self, Parsed};
use super::atom_split::Split;
use super::deps::{self, Node};
use super::format::expand;
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: qdepends [-d] [-r] [-p] [-b] [-I] [-Q] [-F FORMAT] [-v] [-q] <pkgname>...  : show dependencies of installed packages\n       qdepends -S <depstring>...  : print dependency strings as a tree";
const KNOWN: &[&str] = &[
    "d",
    "depend",
    "r",
    "rdepend",
    "p",
    "pdepend",
    "b",
    "bdepend",
    "I",
    "idepend",
    "Q",
    "query",
    "i",
    "installed",
    "F",
    "format",
    "S",
    "pretty",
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
const LATER: &[&str] = &["t", "tree", "U", "use", "R", "resolve"];
const TYPES: [(&str, &str, &str); 5] = [
    ("d", "depend", "DEPEND"),
    ("r", "rdepend", "RDEPEND"),
    ("p", "pdepend", "PDEPEND"),
    ("b", "bdepend", "BDEPEND"),
    ("I", "idepend", "IDEPEND"),
];

/// Runs `qdepends`; 0 when a package matched, 1 when none did.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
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
            "needs the repository tree and is not implemented yet"
        } else {
            "is not an option of qdepends"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    if p.has(&["S", "pretty"]) {
        return pretty(&p, out, err);
    }
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match search(&db, &p, common.output, out) {
        Ok(true) => 0,
        Ok(false) => {
            if !p.has(&["q", "quiet"]) {
                let _ = writeln!(err, "qdepends: no matches found for your query");
            }
            1
        }
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qdepends: {msg}");
    crate::EXIT_ERROR
}

fn pretty(p: &Parsed, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    for (i, text) in p.pos.iter().enumerate() {
        let tree = match deps::parse(text) {
            Ok(t) => t,
            Err(e) => {
                let _ = writeln!(err, "qdepends: {text}: {e}");
                return 1;
            }
        };
        if i > 0 {
            let _ = writeln!(out);
        }
        let quiet = p.has(&["q", "quiet"]);
        let body = deps::pretty_at(&tree, usize::from(!quiet));
        let _ = if quiet {
            write!(out, "{body}")
        } else {
            write!(out, "DEPEND=\"\n{body}\"\n")
        };
    }
    0
}

/// The dependency types asked for; all five when none is named.
fn selected(p: &Parsed) -> Vec<(&'static str, &'static str)> {
    let named: Vec<_> = TYPES
        .iter()
        .filter(|(s, l, _)| p.has(&[s, l]))
        .map(|(_, _, f)| *f)
        .collect();
    let all: Vec<_> = TYPES.iter().map(|(_, _, f)| *f).collect();
    let names = if named.is_empty() { all } else { named };
    names.into_iter().map(|f| (f, f)).collect()
}

fn search(db: &ReadDb, p: &Parsed, output: Output, out: &mut dyn Write) -> Result<bool, String> {
    let types = selected(p);
    let reverse = p.has(&["Q", "query"]);
    let verbose = p.has(&["v", "verbose"]);
    let quiet = p.count(&["q", "quiet"]);
    let mut found = false;
    for pkg in Pkg::all(db)? {
        if !reverse && !p.pos.iter().any(|a| matches(a, &pkg, true)) {
            continue;
        }
        let mut trees: Vec<(&str, Vec<Node>)> = Vec::new();
        for (field, _) in &types {
            let text = db.field(&pkg.key, field)?;
            // A string that does not parse is skipped, like the original.
            if let Ok(t) = deps::parse(&text) {
                trees.push((field, t));
            }
        }
        let mut atoms: Vec<String> = Vec::new();
        for (_, t) in &trees {
            for a in deps::atoms(t) {
                if !atoms.contains(&a) {
                    atoms.push(a);
                }
            }
        }
        let hits: Vec<&String> = atoms
            .iter()
            .filter(|a| p.pos.iter().any(|arg| deps::names(arg, a)))
            .collect();
        if reverse && hits.is_empty() {
            continue;
        }
        found = true;
        let label = label(p, &pkg)?;
        let shown: Vec<&String> = if reverse && quiet > 0 {
            hits.clone()
        } else {
            atoms.iter().collect()
        };
        if output == Output::Json {
            let kinds: Vec<(&str, String)> = trees
                .iter()
                .map(|(f, t)| {
                    let items: Vec<String> =
                        deps::atoms(t).iter().map(|a| json::string(a)).collect();
                    (*f, json::array(&items))
                })
                .collect();
            let refs: Vec<(&str, String)> = kinds;
            writeln!(
                out,
                "{}",
                json::object(&[
                    ("cpv", json::string(&pkg.cpv())),
                    ("deps", json::object(&refs)),
                ])
            )
            .map_err(|e| e.to_string())?;
        } else if verbose {
            writeln!(out, "{label}:").map_err(|e| e.to_string())?;
            for (f, t) in &trees {
                if !t.is_empty() {
                    write!(out, "{f}=\"\n{}\"\n", deps::pretty_at(t, 1))
                        .map_err(|e| e.to_string())?;
                }
            }
        } else if reverse && quiet > 1 {
            writeln!(out, "{label}").map_err(|e| e.to_string())?;
        } else {
            let list: Vec<&str> = shown.iter().map(|s| s.as_str()).collect();
            writeln!(out, "{label}: {}", list.join(" ")).map_err(|e| e.to_string())?;
        }
    }
    Ok(found)
}

fn label(p: &Parsed, pkg: &Pkg) -> Result<String, String> {
    match p.value(&["F", "format"]) {
        Some(f) => expand(f, &Split::parse(&pkg.cpv())?),
        None => Ok(pkg.cpv()),
    }
}
