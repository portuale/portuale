//! `qsearch`: search package names, descriptions or homepages in the tree.

use std::io::Write;

use regex::RegexBuilder;

use super::args;
use super::atom_split::Split;
use super::format::expand;
use super::treekw::{newest, slot_of};
use crate::common::{Common, Output};
use crate::json;
use crate::tree::Tree;

const USAGE: &str = "usage: qsearch [-a] [-s] [-S] [-N] [-H] [-R] [-F FORMAT] [-v] [-q] <regex>  : search package names and descriptions in the tree";
const KNOWN: &[&str] = &[
    "a",
    "all",
    "s",
    "search",
    "S",
    "desc",
    "N",
    "name-only",
    "H",
    "homepage",
    "R",
    "repo",
    "F",
    "format",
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

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qsearch: {msg}");
    crate::EXIT_ERROR
}

/// Runs `qsearch`; 0 when something matched, 1 when nothing did.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["F", "format"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "qsearch", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qsearch"));
    }
    let pattern = if p.has(&["a", "all"]) {
        ".*"
    } else if let Some(x) = p.pos.first() {
        x
    } else {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    };
    let re = match RegexBuilder::new(pattern).case_insensitive(true).build() {
        Ok(r) => r,
        Err(e) => return fail(err, &format!("invalid regex {pattern:?}: {e}")),
    };
    let tree = match Tree::open(&common.root) {
        Ok(t) => t,
        Err(e) => return fail(err, &e),
    };
    let homepage = p.has(&["H", "homepage"]);
    let by_desc = p.has(&["S", "desc"]);
    let by_name = p.has(&["s", "search"]) || !by_desc;
    let verbose = p.has(&["v", "verbose"]);
    let with_repo = p.has(&["R", "repo"]);
    let fmt = p
        .value(&["F", "format"])
        .unwrap_or(match (with_repo, verbose) {
            (true, true) => "%[CATEGORY]%[PF]::%[REPO]",
            (true, false) => "%[CATEGORY]%[PN]::%[REPO]",
            (false, true) => "%[CATEGORY]%[PF]",
            (false, false) => "%[CATEGORY]%[PN]",
        });
    let all = tree.ebuilds();
    let mut found = false;
    for e in newest(&all) {
        let meta = e.metadata();
        let text = meta
            .get(if homepage { "HOMEPAGE" } else { "DESCRIPTION" })
            .map_or("", String::as_str);
        if !(by_name && re.is_match(&e.pn) || by_desc && re.is_match(text)) {
            continue;
        }
        found = true;
        let slot = slot_of(&meta);
        let atom = match Split::parse(&format!("{}:{slot}", e.cpv())) {
            Ok(s) => s,
            Err(m) => return fail(err, &m),
        };
        // The atom splitter does not know the repository, so `%[REPO]` is filled here.
        let fmt = fmt.replace("%[REPO]", &e.repo);
        let label = expand(&fmt, &atom);
        let line = if common.output == Output::Json {
            json::object(&[
                ("atom", json::string(&e.cpv())),
                ("category", json::string(&e.category)),
                ("name", json::string(&e.pn)),
                ("version", json::string(&e.pv)),
                ("repository", json::string(&e.repo)),
                (
                    if homepage { "homepage" } else { "description" },
                    json::string(text),
                ),
            ])
        } else if p.has(&["N", "name-only"]) {
            label
        } else {
            format!("{label}: {text}")
        };
        let _ = writeln!(out, "{line}");
    }
    u8::from(!found)
}
