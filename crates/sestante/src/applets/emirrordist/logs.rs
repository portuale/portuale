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

/// Writes `text` to `path`: a temporary file beside it, then a rename.
fn write_atomic_text(path: &Path, text: &str) -> Result<(), String> {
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

/// Counters the original reports after a run.
#[derive(Default)]
pub(super) struct Counters {
    pub added: u64,
    pub deleted: u64,
    pub scheduled: u64,
    pub failed: u64,
    pub bytes: u64,
}

/// The `-v` summary, one sentence per counter, as `MirrorDistTask._summary`
/// writes it.
pub(super) fn summary_line(c: &Counters) -> String {
    format!(
        "failed to fetch {} files\ndeleted {} files\ndeletion of {} files scheduled\n\
         added {} files\nadded {} bytes total",
        c.failed, c.deleted, c.scheduled, c.added, c.bytes
    )
}

/// One log line: `cpv<TAB>file<TAB>msg`, or the bare file name when no
/// distfiles database supplied a cpv.
pub(super) fn log_line(cpv: Option<&str>, file: &str, msg: &str) -> String {
    match cpv {
        Some(cpv) => format!("{cpv}\t{file}\t{msg}\n"),
        None => format!("{file}\n"),
    }
}

/// Writes already-formed lines, sorted and deduplicated, atomically.
pub(super) fn write_lines(path: &Path, mut lines: Vec<String>) -> Result<(), String> {
    lines.sort();
    lines.dedup();
    write_atomic_text(path, &lines.concat())
}

/// Writes the date-grouped scheduled-deletion report: one date line, then
/// `\t<name>\t<cpv>` for every file that expires that day.
pub(super) fn write_scheduled_deletion_log(
    path: &Path,
    rows: &[(String, i64)],
    delay: i64,
    now: i64,
    cpv_of: &dyn Fn(&str) -> String,
) -> Result<(), String> {
    let mut by_date: std::collections::BTreeMap<String, Vec<&str>> = Default::default();
    for (name, time) in rows {
        let date = (*time + delay).max(now);
        by_date
            .entry(civil_date(date))
            .or_default()
            .push(name.as_str());
    }
    let mut text = String::new();
    for (date, names) in by_date {
        text.push_str(&date);
        text.push('\n');
        for name in names {
            text.push('\t');
            text.push_str(name);
            text.push('\t');
            text.push_str(&cpv_of(name));
            text.push('\n');
        }
    }
    write_atomic_text(path, &text)
}

/// `time.strftime("%Y-%m-%d", time.gmtime(seconds))`.
fn civil_date(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    // Howard Hinnant's days-from-civil inverse.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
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
