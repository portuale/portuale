//! `elogv`: a listing of the elog files with their message counts. Read-only
//! and without the original's curses interface.

use std::fs;
use std::io::Write;

use super::args;
use super::elog::{self, CLASSES};
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: elogv [-f TEXT]  : list the elog files with the number of INFO/WARN/ERROR/LOG/QA messages";

/// Runs `elogv`; 0 when something was listed, 1 when nothing matched.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["f", "filter"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(&["f", "filter", "h", "help"]) {
        return fail(
            err,
            &format!("{bad} belongs to the interactive viewer; sestante only lists"),
        );
    }
    if !p.pos.is_empty() {
        return fail(err, "no arguments are taken");
    }
    let filter = p.value(&["f", "filter"]);
    let list = match elog::list(common) {
        Ok(l) => l,
        Err(e) => return fail(err, &e),
    };
    let mut shown = 0;
    for e in list {
        let name = e
            .path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        if filter.is_some_and(|f| !name.contains(f) && !e.cpv.contains(f)) {
            continue;
        }
        let text = fs::read(&e.path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        let n = elog::class_counts(&text);
        let line = if common.output == Output::Json {
            let mut f = vec![
                ("cpv", json::string(&e.label())),
                ("date", json::string(&e.date())),
            ];
            let counts: Vec<(&str, String)> = CLASSES
                .iter()
                .zip(n)
                .map(|(c, k)| (*c, k.to_string()))
                .collect();
            f.push(("counts", json::object(&counts)));
            json::object(&f)
        } else {
            let c: Vec<String> = CLASSES
                .iter()
                .zip(n)
                .map(|(c, k)| format!("{c}={k}"))
                .collect();
            format!("{}  {}  {}", e.label(), e.date(), c.join(" "))
        };
        if writeln!(out, "{line}").is_err() {
            return fail(err, "cannot write the output");
        }
        shown += 1;
    }
    u8::from(shown == 0)
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "elogv: {msg}");
    crate::EXIT_ERROR
}
