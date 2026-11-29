//! `qatom`: split atoms into their parts. Needs no database.

use std::io::Write;

use super::args;
use super::atom_split::Split;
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

/// The value of one placeholder; `None` when the atom has no such part.
fn value(name: &str, s: &Split, brace: bool) -> Result<Option<String>, String> {
    let nonempty = |x: &str| (!x.is_empty()).then(|| x.to_string());
    let name_ver = |sep: Option<String>| match sep {
        Some(v) => format!("{}-{v}", s.pn),
        None => s.pn.clone(),
    };
    Ok(match name {
        "CATEGORY" => s.category.clone(),
        "PN" => Some(s.pn.clone()),
        "PV" => s.pv.clone(),
        // PMS: PR is `r0` when the version has no revision; `%[PR]` shows only a written one.
        "PR" if brace => {
            s.pv.as_ref()
                .map(|_| s.pr.clone().unwrap_or_else(|| "r0".into()))
        }
        "PR" => s.pr.clone(),
        "PVR" => s.pvr(),
        "PF" => Some(name_ver(s.pvr())),
        "P" => Some(name_ver(s.pv.clone())),
        "SLOT" => s.slot.clone(),
        "SUBSLOT" => s.subslot.clone(),
        "REPO" => s.repo.clone(),
        "pfx" => nonempty(&s.pfx),
        "sfx" => nonempty(&s.sfx),
        other => return Err(format!("unknown format variable {other:?}")),
    })
}

/// `%{X}` is replaced by the part, or `<unset>`; `%[X]` by the part, or nothing.
fn expand(format: &str, s: &Split) -> Result<String, String> {
    let mut o = String::new();
    let mut rest = format;
    while let Some(i) = rest.find('%') {
        o.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        let (close, unset, brace) = match tail.chars().next() {
            Some('{') => ('}', "<unset>", true),
            Some('[') => (']', "", false),
            _ => {
                o.push('%');
                rest = tail;
                continue;
            }
        };
        let Some(end) = tail.find(close) else {
            return Err(format!("unterminated placeholder in {format:?}"));
        };
        o.push_str(&value(&tail[1..end], s, brace)?.unwrap_or_else(|| unset.to_string()));
        rest = &tail[end + 1..];
    }
    o.push_str(rest);
    Ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt(f: &str, atom: &str) -> String {
        expand(f, &Split::parse(atom).unwrap()).unwrap()
    }

    #[test]
    fn default_format_matches_the_documented_columns() {
        assert_eq!(
            fmt(DEFAULT_FORMAT, "sys-apps/portage-3.0.83-r1"),
            "sys-apps portage 3.0.83 r1   "
        );
        assert_eq!(
            fmt(DEFAULT_FORMAT, ">=dev-lang/python-3.12.1:3.12"),
            "dev-lang python 3.12.1  3.12 >= "
        );
        assert_eq!(
            fmt(DEFAULT_FORMAT, "app-shells/bash"),
            "app-shells bash <unset>    "
        );
    }

    #[test]
    fn braces_print_unset_and_brackets_print_nothing() {
        assert_eq!(fmt("%{PR}|%[PR]|%{SLOT}|%[SLOT]", "a/b-1"), "r0||<unset>|");
        assert_eq!(
            fmt("%{PVR}|%{PF}|%{P}", "a/b-1.2-r3"),
            "1.2-r3|b-1.2-r3|b-1.2"
        );
    }

    #[test]
    fn unknown_variable_is_an_error() {
        assert!(expand("%{NOPE}", &Split::parse("a/b").unwrap()).is_err());
    }
}
