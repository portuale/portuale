//! `equery which`: the ebuild that would be used for a package.

use std::io::Write;

use super::Eq;
use super::list::{Spec, fail, options};
use super::vis::{Vis, select};
use crate::common::Output;
use crate::json;
use crate::tree::Tree;

const USAGE: &str =
    "usage: equery which [-m] [-e] <query>...  : print the path of the best visible ebuild";
const KNOWN: &[&str] = &["h", "help", "m", "include-masked", "e", "ebuild"];

/// Runs `equery which`: 0 when every query found an ebuild, 1 at the first that did not.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let spec = Spec {
        module: "which",
        with_value: &[],
        known: KNOWN,
        later: &[],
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
    let tree = match Tree::open(&eq.common.root) {
        Ok(t) => t,
        Err(e) => return fail(err, "which", &e),
    };
    let all = tree.ebuilds();
    let vis = Vis::load(&eq.common.root, &all);
    let any = p.has(&["m", "include-masked"]);
    for q in &p.pos {
        let found = match select(&all, q, false) {
            Ok(f) => f,
            Err(e) => return fail(err, "which", &e),
        };
        // The list is sorted by name then version, so within one package the
        // last ebuild that qualifies is the best; every package gets one path.
        let mut bests: Vec<&crate::tree::Ebuild> = Vec::new();
        for e in found.iter().rev() {
            if bests.last().is_some_and(|b| b.cp() == e.cp()) {
                continue;
            }
            if any || vis.status(e, &e.metadata()).visible() {
                bests.push(e);
            }
        }
        bests.reverse();
        if bests.is_empty() {
            let _ = writeln!(err, "!!! No packages matching '{q}'");
            return 1;
        }
        for best in bests {
            let path = best.path();
            let line = if eq.common.output == Output::Json {
                json::object(&[
                    ("cpv", json::string(&best.cpv())),
                    ("repo", json::string(&best.repo)),
                    ("path", json::string(&path.to_string_lossy())),
                ])
            } else {
                path.to_string_lossy().into_owned()
            };
            let _ = writeln!(out, "{line}");
            if p.has(&["e", "ebuild"]) && eq.common.output == Output::Text {
                match std::fs::read_to_string(&path) {
                    Ok(text) => {
                        let _ = write!(out, "\n\n\n{text}\n\n");
                    }
                    Err(e) => return fail(err, "which", &format!("{}: {e}", path.display())),
                }
            }
        }
    }
    0
}
