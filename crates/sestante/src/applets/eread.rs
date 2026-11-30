//! `eread`: print an elog file. Read-only: the original's prompt to delete
//! the file after reading is not there; nothing is ever removed.

use std::fs;
use std::io::Write;
use std::path::PathBuf;

use super::args;
use super::elog::{self, Elog};
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: eread [N|FILE]  : list the elog files, newest first, or print one";

/// Runs `eread`; 0 when something was shown, 1 when there are no elog files.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &[]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(&["h", "help"]) {
        return fail(err, &format!("{bad} is not an option of eread"));
    }
    if p.pos.len() > 1 {
        return fail(err, "only one file or number is taken");
    }
    let list = match elog::list(common) {
        Ok(l) => l,
        Err(e) => return fail(err, &e),
    };
    let w = |e: std::io::Error| e.to_string();
    let res = match p.pos.first() {
        None => show_list(common, &list, out).map_err(w),
        Some(arg) => match pick(arg, &list) {
            Ok(path) => show_file(common, &path, &list, out),
            Err(e) => return fail(err, &e),
        },
    };
    match res {
        Ok(()) if p.pos.is_empty() && list.is_empty() => 1,
        Ok(()) => 0,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "eread: {msg}");
    crate::EXIT_ERROR
}

/// The file `arg` names: a 1-based number from the list, else a path.
fn pick(arg: &str, list: &[Elog]) -> Result<PathBuf, String> {
    if let Ok(n) = arg.parse::<usize>() {
        return list
            .get(n.wrapping_sub(1))
            .map(|e| e.path.clone())
            .ok_or(format!(
                "{arg}: no such number, there are {} files",
                list.len()
            ));
    }
    Ok(PathBuf::from(arg))
}

fn show_list(common: &Common, list: &[Elog], out: &mut dyn Write) -> std::io::Result<()> {
    for (i, e) in list.iter().enumerate() {
        if common.output == Output::Json {
            writeln!(
                out,
                "{}",
                json::object(&[
                    ("number", (i + 1).to_string()),
                    ("cpv", json::string(&e.label())),
                    ("date", json::string(&e.date())),
                    ("file", json::string(&e.path.display().to_string())),
                ])
            )?;
        } else {
            writeln!(out, "{:>3}  {}  {}", i + 1, e.label(), e.date())?;
        }
    }
    Ok(())
}

fn show_file(
    common: &Common,
    path: &PathBuf,
    list: &[Elog],
    out: &mut dyn Write,
) -> Result<(), String> {
    let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let w = |e: std::io::Error| e.to_string();
    if common.output == Output::Json {
        let cpv = list.iter().find(|e| &e.path == path).map(Elog::label);
        writeln!(
            out,
            "{}",
            json::object(&[
                ("file", json::string(&path.display().to_string())),
                ("cpv", json::opt(cpv.as_deref())),
                ("content", json::string(&text)),
            ])
        )
        .map_err(w)
    } else {
        out.write_all(text.as_bytes()).map_err(w)
    }
}
