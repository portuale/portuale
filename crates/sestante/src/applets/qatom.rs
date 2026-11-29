//! `qatom`: split atoms into their parts. Needs no database.

use std::io::Write;

use super::args;
use super::atom_split::Split;
use super::format::expand;
use crate::common::{Common, Output};
use crate::json;

const DEFAULT_FORMAT: &str = "%{CATEGORY} %{PN} %{PV} %[PR] %[SLOT] %[pfx] %[sfx]";
const USAGE: &str = "usage: qatom [-F FORMAT] [-p] [-q] [-v] [-C] <atom>...  : split atom strings";
const KNOWN: &[&str] = &[
    "F", "format", "p", "print", "q", "quiet", "v", "verbose", "C", "nocolor", "color", "h", "help",
];

/// Runs `qatom`; 0 when every atom parsed, 2 on a bad atom or usage.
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
        let why = if ["-c", "-s", "-l"].contains(&bad.as_str()) {
            "is not implemented yet"
        } else {
            "is not an option of qatom"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    let format = p.value(&["F", "format"]).unwrap_or(DEFAULT_FORMAT);
    let mut status = 0;
    for a in &p.pos {
        let s = match Split::parse(a) {
            Ok(s) => s,
            Err(e) => {
                let _ = writeln!(err, "qatom: {e}");
                status = 2;
                continue;
            }
        };
        let line = if common.output == Output::Json {
            as_json(&s)
        } else if p.has(&["p", "print"]) {
            s.render()
        } else {
            match expand(format, &s) {
                Ok(l) => l,
                Err(e) => return fail(err, &e),
            }
        };
        let _ = writeln!(out, "{line}");
    }
    status
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qatom: {msg}\n{USAGE}");
    crate::EXIT_ERROR
}

fn as_json(s: &Split) -> String {
    let nonempty = |x: &str| (!x.is_empty()).then(|| x.to_string());
    json::object(&[
        ("category", json::opt(s.category.as_deref())),
        ("pn", json::string(&s.pn)),
        ("pv", json::opt(s.pv.as_deref())),
        ("pr", json::opt(s.pr.as_deref())),
        ("slot", json::opt(s.slot.as_deref())),
        ("subslot", json::opt(s.subslot.as_deref())),
        ("repo", json::opt(s.repo.as_deref())),
        ("pfx", json::opt(nonempty(&s.pfx).as_deref())),
        ("sfx", json::opt(nonempty(&s.sfx).as_deref())),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_marks_unset_parts_with_null() {
        let s = Split::parse(">=a/b-1:2").unwrap();
        assert!(as_json(&s).contains("\"pr\":null"));
    }
}
