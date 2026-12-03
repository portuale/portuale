//! The report rows, the summary line, and the log files.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::common::Output;
use crate::json;

/// One line of the report.
pub(super) struct Row {
    pub status: &'static str,
    pub name: String,
    /// Path below the distfiles directory.
    pub path: String,
    pub detail: String,
}

/// Writes one name per line to `path`: a temporary file beside it, then a rename.
pub(super) fn write_log(path: &Path, names: &[String]) -> Result<(), String> {
    let mut sorted: Vec<&String> = names.iter().collect();
    sorted.sort();
    sorted.dedup();
    let text: String = sorted.iter().map(|n| format!("{n}\n")).collect();
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(".emirrordist-tmp");
    let tmp = PathBuf::from(tmp);
    fs::write(&tmp, text)
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
        })
}

pub(super) fn show(out: &mut dyn Write, mode: Output, r: &Row) {
    match mode {
        Output::Text if r.detail.is_empty() => {
            let _ = writeln!(out, "{} {}", r.status, r.path);
        }
        Output::Text => {
            let _ = writeln!(out, "{} {}: {}", r.status, r.path, r.detail);
        }
        Output::Json => {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("status", json::string(r.status)),
                    ("name", json::string(&r.name)),
                    ("path", json::string(&r.path)),
                    ("detail", json::string(&r.detail)),
                ])
            );
        }
    }
}

pub(super) fn summary(out: &mut dyn Write, mode: Output, [ok, missing, bad, unused]: [usize; 4]) {
    match mode {
        Output::Text => {
            let _ = writeln!(
                out,
                "{ok} ok, {missing} missing, {bad} bad, {unused} unused"
            );
        }
        Output::Json => {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("status", json::string("summary")),
                    ("ok", ok.to_string()),
                    ("missing", missing.to_string()),
                    ("bad", bad.to_string()),
                    ("unused", unused.to_string()),
                ])
            );
        }
    }
}
