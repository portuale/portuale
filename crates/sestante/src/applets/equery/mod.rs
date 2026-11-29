//! `equery`: gentoolkit's package query tool, installed-package modules only.
//! One module per sub-command; the tree-dependent ones answer "not implemented".

mod belongs;
mod check;
mod depends;
mod files;
mod has;
mod hasuse;
mod list;
pub mod query;
mod size;

use std::io::{IsTerminal, Write};

use crate::common::Common;

/// The options in force for every sub-command.
pub struct Eq<'a> {
    pub common: &'a Common,
    /// `-q`, or stdout is not a terminal and `-N` was not given: bare rows, no headers.
    pub quiet: bool,
}

type Run = fn(&Eq, &[String], &mut dyn Write, &mut dyn Write) -> u8;

/// `(name, short alias, entry point)`.
static MODULES: &[(&str, &str, Run)] = &[
    ("belongs", "b", belongs::run),
    ("check", "k", check::run),
    ("depends", "d", depends::run),
    ("files", "f", files::run),
    ("has", "a", has::run),
    ("hasuse", "h", hasuse::run),
    ("list", "l", list::run),
    ("size", "s", size::run),
];
/// Modules of the original that need the repository tree or the profile.
const LATER: &[&str] = &[
    "depgraph", "g", "keywords", "y", "meta", "m", "uses", "u", "which", "w",
];

const USAGE: &str = "usage: equery [-q] [-N] [-C] [-V] <module> [options] <query>...\n\
modules: belongs(b) check(k) depends(d) files(f) has(a) hasuse(h) list(l) size(s)";

/// Runs `equery`. Exit 0 ok, 1 an error or nothing found, 2 usage.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let (mut quiet, mut verbose) = (false, false);
    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "-q" | "--quiet" => quiet = true,
            "-N" | "--no-pipe" => verbose = true,
            "-C" | "--no-color" | "--nocolor" | "--debug" => {}
            "-V" | "--version" => {
                let _ = writeln!(out, "equery (sestante) - Gentoo package query tool");
                return 0;
            }
            "-h" | "--help" => {
                let _ = writeln!(out, "{USAGE}");
                return 0;
            }
            _ => break,
        }
        i += 1;
    }
    let Some(name) = argv.get(i) else {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    };
    let quiet = quiet || (!verbose && !std::io::stdout().is_terminal());
    let eq = Eq { common, quiet };
    if let Some((_, _, f)) = MODULES.iter().find(|(n, a, _)| n == name || a == name) {
        return f(&eq, &argv[i + 1..], out, err);
    }
    let why = if LATER.contains(&name.as_str()) {
        "needs the repository tree and is not implemented yet"
    } else {
        "is not a module of equery"
    };
    let _ = writeln!(err, "equery: {name} {why}");
    crate::EXIT_ERROR
}

/// The standard answer of a sub-command that is not written yet.
pub(super) fn todo(err: &mut dyn Write, name: &str) -> u8 {
    let _ = writeln!(err, "equery {name}: not implemented yet");
    crate::EXIT_ERROR
}
