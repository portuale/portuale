//! `etc-update`: the updates a merge left beside protected files. It never
//! prompts: by default it lists them; `-p` merges the trivial ones and
//! `--automode` applies one rule to all of them.

use std::fs;
use std::io::Write;

use super::args;
use super::cfgprotect::{self, Pending};
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: etc-update [-p|--preen] [-q|--quiet] [-v|--verbose] \
     [--automode -3|-5|-7] [--protect-mask=DIR] [-h|--help] [-V|--version] [paths to scan]";
const KNOWN: &[&str] = &[
    "p",
    "preen",
    "q",
    "quiet",
    "v",
    "verbose",
    "h",
    "help",
    "V",
    "version",
    "automode",
    "protect-mask",
];
const WITH_VALUE: &[&str] = &["automode", "protect-mask"];

/// What to do with the updates found.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// List only; nothing is written.
    List,
    /// Merge the updates that differ only in comments and white space.
    Preen,
    /// `-3` and `-5`: replace every target with its newest update.
    Merge,
    /// `-7`: remove every update.
    Discard,
}

/// Runs `etc-update`; 0 when updates were listed or handled, 1 when there
/// were none, 2 for a usage error, a mode that would prompt, or an I/O error.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "etc-update: {msg}");
        crate::EXIT_ERROR
    };
    let p = match args::parse(argv, WITH_VALUE) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if p.has(&["V", "version"]) {
        let _ = writeln!(out, "etc-update (sestante) {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(
            err,
            &format!("{bad} is not an option of etc-update\n{USAGE}"),
        );
    }
    let preen = p.has(&["p", "preen"]);
    let mode = match p.value(&["automode"]) {
        None if preen => Mode::Preen,
        None => Mode::List,
        Some(_) if preen => return fail(err, "--preen and --automode cannot be used together"),
        Some("-3" | "-5") => Mode::Merge,
        Some("-7") => Mode::Discard,
        Some("-9") => {
            return fail(
                err,
                "--automode -9 asks for confirmation in the original and sestante never prompts; use -7",
            );
        }
        Some(m) => return fail(err, &format!("invalid mode '{m}'\n{USAGE}")),
    };
    let quiet = p.has(&["q", "quiet"]);
    let masks: Vec<String> = p
        .opts
        .iter()
        .filter(|(n, _)| n == "protect-mask")
        .filter_map(|(_, v)| v.clone())
        .collect();
    let protect = match cfgprotect::protect_settings(common, &p.pos, &masks) {
        Ok(settings) => settings,
        Err(e) => return fail(err, &e),
    };
    let dirs = protect.dirs;
    let masks_effective = protect.masks;
    let verbose = p.has(&["v", "verbose"]);
    // Portage: /usr/sbin/etc-update, the `if ${VERBOSE}` settings dump.
    // Here stderr, so stdout and `--json` stay parseable; printed before the
    // scan so a scan failure still shows the settings.
    if verbose {
        let mode_name = match mode {
            Mode::List => "list",
            Mode::Preen => "preen",
            Mode::Merge => "merge",
            Mode::Discard => "discard",
        };
        let root = fs::canonicalize(&common.root).unwrap_or_else(|_| common.root.clone());
        let _ = writeln!(err, "etc-update: root={}", root.display());
        let _ = writeln!(err, "etc-update: scan={}", dirs.join(" "));
        let _ = writeln!(
            err,
            "etc-update: protect-mask={}",
            masks_effective.join(" ")
        );
        let _ = writeln!(err, "etc-update: mode={mode_name}");
    }
    let scan = match cfgprotect::scan(common, &dirs, &masks_effective) {
        Ok(s) => s,
        Err(e) => return fail(err, &e),
    };
    if verbose {
        let _ = writeln!(err, "etc-update: pending={}", scan.pending.len());
    }
    let json = common.output == Output::Json;
    for (path, why) in &scan.skipped {
        let _ = writeln!(
            err,
            "etc-update: skipping {}: {why}",
            cfgprotect::shown(common, path)
        );
    }
    let mut rc = if scan.pending.is_empty() { 1 } else { 0 };
    for pend in &scan.pending {
        let result = match mode {
            Mode::List => Ok(()),
            _ => apply(pend, mode),
        };
        match result {
            Ok(()) => {}
            Err(e) => {
                let _ = writeln!(err, "etc-update: {e}");
                rc = crate::EXIT_ERROR;
                continue;
            }
        }
        if mode == Mode::List || !quiet || json {
            for line in report(common, pend, mode, json) {
                let _ = writeln!(out, "{line}");
            }
        }
    }
    rc
}

/// The output lines for one target, after `mode` was applied to it.
fn report(common: &Common, pend: &Pending, mode: Mode, as_json: bool) -> Vec<String> {
    let target = cfgprotect::shown(common, &pend.name);
    let names: Vec<String> = pend
        .versions
        .iter()
        .filter_map(|(_, p)| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    let status = match mode {
        Mode::List if pend.masked => "masked",
        Mode::List => "pending",
        Mode::Preen => {
            let left = pend
                .versions
                .iter()
                .filter(|(_, p)| fs::symlink_metadata(p).is_ok())
                .count();
            if left == 0 { "merged" } else { "pending" }
        }
        Mode::Merge => "merged",
        Mode::Discard => "discarded",
    };
    if as_json {
        let items: Vec<String> = names.iter().map(|n| json::string(n)).collect();
        vec![json::object(&[
            ("status", json::string(status)),
            ("target", json::string(&target)),
            ("updates", json::array(&items)),
        ])]
    } else {
        vec![format!("{status}: {target}: {}", names.join(" "))]
    }
}

/// Applies `mode` to one target.
fn apply(pend: &Pending, mode: Mode) -> Result<(), String> {
    match mode {
        Mode::List => Ok(()),
        Mode::Discard => pend
            .versions
            .iter()
            .try_for_each(|(_, p)| cfgprotect::discard(p)),
        Mode::Merge => merge_newest(pend),
        Mode::Preen if pend.masked => merge_newest(pend),
        Mode::Preen => {
            for (_, cfg) in &pend.versions {
                let new = cfgprotect::read_node(cfg)?;
                let Ok(old) = cfgprotect::read_node(&pend.target) else {
                    return Ok(());
                };
                if old == cfgprotect::Node::Missing || !new.trivially_same(&old) {
                    return Ok(());
                }
                if new.same(&old) {
                    cfgprotect::discard(cfg)?;
                } else {
                    cfgprotect::install(cfg, &pend.target)?;
                }
            }
            Ok(())
        }
    }
}

/// Replaces the target with the newest update and removes the older ones.
fn merge_newest(pend: &Pending) -> Result<(), String> {
    let Some(((_, newest), older)) = pend.versions.split_last() else {
        return Ok(());
    };
    cfgprotect::install(newest, &pend.target)?;
    older.iter().try_for_each(|(_, p)| cfgprotect::discard(p))
}
