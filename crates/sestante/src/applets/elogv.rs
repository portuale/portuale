//! `elogv`: the elog files, as a plain listing or as the interactive viewer
//! on a terminal. Read-only.

use std::fs;
use std::io::{IsTerminal, Write};

use super::args;
use super::elog::{self, CLASSES};
use crate::common::{Common, Output};
use crate::json;

const HELP: &str = "\
usage: elogv [-f TEXT] [--help]

Without a terminal, with --json or with -f TEXT, print one line per elog
file: category/pf, date and the INFO/WARN/ERROR/LOG/QA message counts.

On a terminal (stdin and stdout are both a TTY) with no --json and no -f,
open the full-screen viewer: a search box, a table of the log files
(Category, Package, Type, Date) and the selected log below it. The first
sort is Date, newest first. Packages in the world file are shown in bold.

Viewer keys:
  /              edit the search (Enter or Esc ends it, Ctrl-U clears it)
  j/k, Up/Down   move the selection
  f/b, PgDn/PgUp move the selection by ten
  g/G, Home/End  first / last log
  a p c t        sort by Category, Package, Type, Date (again: reverse)
  r              reverse the current order
  Space          scroll the selected log by one page (wraps at the end)
  q, Esc         quit";

/// Runs `elogv`; 0 when something was shown or the viewer quit, 1 when
/// nothing was listed, 2 on a bad option or an unreadable directory.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["f", "filter"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{HELP}");
        return 0;
    }
    if let Some(bad) = p.unknown(&["f", "filter", "h", "help"]) {
        return fail(
            err,
            &format!("{bad}: not an option (the interactive viewer has its own keys; see --help)"),
        );
    }
    if !p.pos.is_empty() {
        return fail(err, "no arguments are taken");
    }
    let filter = p.value(&["f", "filter"]);
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if terminal && common.output == Output::Text && filter.is_none() {
        return match crate::elog_viewer::run(common, scan, counts) {
            Ok(()) => 0,
            Err(e) => {
                let _ = writeln!(err, "elogv: {e}");
                if e.starts_with("no elog files") {
                    1
                } else {
                    crate::EXIT_ERROR
                }
            }
        };
    }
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

/// The viewer's directory scan, so it needs no applet-private module.
fn scan(common: &Common) -> Result<Vec<crate::elog_viewer::Entry>, String> {
    elog::list(common).map(|list| {
        list.into_iter()
            .map(|e| crate::elog_viewer::Entry {
                date: e.date(),
                path: e.path,
                cpv: e.cpv,
                stamp: e.stamp,
            })
            .collect()
    })
}

/// The viewer's `Type` counts, shared with the listing.
fn counts(text: &str) -> [usize; 5] {
    elog::class_counts(text)
}
