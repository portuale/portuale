//! `equery`: gentoolkit's package query tool, installed-package modules only.
//! One module per sub-command; the tree-dependent ones answer "not implemented".

mod belongs;
mod check;
mod depends;
mod depgraph;
mod files;
mod has;
mod hasuse;
mod keywords;
mod list;
mod list_tree;
mod meta;
pub mod query;
mod size;
mod uses;
pub(crate) mod vis;
mod which;

use std::io::{IsTerminal, Write};

use crate::common::{Common, Output};

/// The options in force for every sub-command.
pub struct Eq<'a> {
    pub common: &'a Common,
    /// `-q`, or stdout is not a terminal and `-N` was not given: bare rows, no headers.
    pub quiet: bool,
}

impl Eq<'_> {
    /// Whether the text layout is drawn: not quiet and not JSON. Headings and
    /// blank separators are text-only, so JSON stays one object per result.
    pub fn verbose(&self) -> bool {
        !self.quiet && self.common.output == Output::Text
    }
}

type Run = fn(&Eq, &[String], &mut dyn Write, &mut dyn Write) -> u8;

/// `(name, short alias, entry point)`.
static MODULES: &[(&str, &str, Run)] = &[
    ("belongs", "b", belongs::run),
    ("check", "k", check::run),
    ("depends", "d", depends::run),
    ("depgraph", "g", depgraph::run),
    ("files", "f", files::run),
    ("has", "a", has::run),
    ("hasuse", "h", hasuse::run),
    ("keywords", "y", keywords::run),
    ("list", "l", list::run),
    ("meta", "m", meta::run),
    ("size", "s", size::run),
    ("uses", "u", uses::run),
    ("which", "w", which::run),
];

const USAGE: &str = "usage: equery [-q] [-N] [-C] [-V] <module> [options] <query>...\n\
modules: belongs(b) check(k) depends(d) depgraph(g) files(f) has(a) hasuse(h) keywords(y) list(l) meta(m) size(s) uses(u) which(w)";

/// Runs `equery`. Exit 0 ok, 1 an error or nothing found, 2 usage.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    // `-h`/`--help` is deferred: alone it shows the global usage, with a module
    // it is passed on as that module's `--help`.
    // Portage: gentoolkit/equery/__init__.py, parse_global_options
    let (mut quiet, mut verbose, mut help) = (false, false, false);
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
            "-h" | "--help" => help = true,
            _ => break,
        }
        i += 1;
    }
    let Some(name) = argv.get(i) else {
        if help {
            let _ = writeln!(out, "{USAGE}");
            return 0;
        }
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    };
    let quiet = quiet || (!verbose && !std::io::stdout().is_terminal());
    let eq = Eq { common, quiet };
    if let Some((_, _, f)) = MODULES.iter().find(|(n, a, _)| n == name || a == name) {
        let mut args = argv[i + 1..].to_vec();
        if help {
            args.push("--help".to_string());
        }
        return f(&eq, &args, out, err);
    }
    let _ = writeln!(err, "equery: {name} is not a module of equery");
    crate::EXIT_ERROR
}
