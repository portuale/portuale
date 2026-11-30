//! `dispatch-conf`: unattended handling of the updates a merge left beside
//! protected files, with an archive of the replaced versions. The original
//! is interactive; here the default only lists and `--auto` applies the
//! rules of `dispatch-conf.conf` without asking.

use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::args;
use super::cfgprotect::{self, Pending};
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: dispatch-conf [--list] [--auto] [--protect-mask=DIR] \
     [-h|--help] [--version] [config dirs]";
const KNOWN: &[&str] = &["h", "help", "version", "list", "auto", "protect-mask"];
const WITH_VALUE: &[&str] = &["protect-mask"];
const CONF: &str = "etc/dispatch-conf.conf";
const DEFAULT_ARCHIVE: &str = "etc/config-archive";

/// The options of `dispatch-conf.conf` that matter here.
struct Settings {
    archive: PathBuf,
    replace_unmodified: bool,
    auto_merge: bool,
}

/// Reads the config file below the root. `use-rcs` and everything else is ignored.
fn settings(common: &Common) -> Settings {
    let mut s = Settings {
        archive: common.root.join(DEFAULT_ARCHIVE),
        replace_unmodified: false,
        auto_merge: true,
    };
    let text = fs::read_to_string(common.root.join(CONF)).unwrap_or_default();
    for line in text.lines() {
        let line = line.trim();
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim().trim_matches('"').trim_matches('\'');
        match k.trim() {
            "archive-dir" => {
                let v = v.replace("${EPREFIX}", "");
                let v = v.trim_start_matches('/');
                if !v.is_empty() {
                    s.archive = common.root.join(v);
                }
            }
            "replace-unmodified" => s.replace_unmodified = v == "yes",
            "auto-merge" | "replace-wscomments" => s.auto_merge = v == "yes",
            _ => {}
        }
    }
    s
}

/// Runs `dispatch-conf`; 0 when updates were listed or handled, 1 when there
/// were none, 2 for a usage error or an I/O error.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "dispatch-conf: {msg}");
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
    if p.has(&["version"]) {
        let _ = writeln!(
            out,
            "dispatch-conf (sestante) {}",
            env!("CARGO_PKG_VERSION")
        );
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(
            err,
            &format!("{bad} is not an option of dispatch-conf\n{USAGE}"),
        );
    }
    if p.has(&["list"]) && p.has(&["auto"]) {
        return fail(err, "--list and --auto cannot be used together");
    }
    let auto = p.has(&["auto"]);
    let masks: Vec<String> = p
        .opts
        .iter()
        .filter(|(n, _)| n == "protect-mask")
        .filter_map(|(_, v)| v.clone())
        .collect();
    let dirs = cfgprotect::protect_dirs(&p.pos);
    let scan = match cfgprotect::scan(common, &dirs, &cfgprotect::mask_dirs(&masks)) {
        Ok(s) => s,
        Err(e) => return fail(err, &e),
    };
    for (path, why) in &scan.skipped {
        let _ = writeln!(
            err,
            "dispatch-conf: skipping {}: {why}",
            cfgprotect::shown(common, path)
        );
    }
    let cfg = settings(common);
    let as_json = common.output == Output::Json;
    let mut rc = if scan.pending.is_empty() { 1 } else { 0 };
    for pend in &scan.pending {
        let (status, left) = if auto {
            match process(common, &cfg, pend) {
                Ok(r) => r,
                Err(e) => {
                    let _ = writeln!(err, "dispatch-conf: {e}");
                    rc = crate::EXIT_ERROR;
                    continue;
                }
            }
        } else {
            ("pending", pend.versions.len())
        };
        let target = cfgprotect::shown(common, &pend.target);
        let names: Vec<String> = pend
            .versions
            .iter()
            .skip(pend.versions.len() - left)
            .filter_map(|(_, p)| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        let line = if as_json {
            let items: Vec<String> = names.iter().map(|n| json::string(n)).collect();
            json::object(&[
                ("status", json::string(status)),
                ("target", json::string(&target)),
                ("updates", json::array(&items)),
            ])
        } else {
            format!("{status}: {target}: {}", names.join(" "))
        };
        let _ = writeln!(out, "{line}");
    }
    rc
}

/// Handles the updates of one target in order. Returns the status to show
/// and how many of the newest updates are still waiting.
fn process(
    common: &Common,
    cfg: &Settings,
    pend: &Pending,
) -> Result<(&'static str, usize), String> {
    let mut status = "removed";
    let total = pend.versions.len();
    for (i, (_, update)) in pend.versions.iter().enumerate() {
        let new = fs::read(update).map_err(|e| format!("{}: {e}", update.display()))?;
        let current = fs::read(&pend.target).ok();
        let archive = archive_path(common, cfg, &pend.target);
        let unmodified = match (&current, fs::read(dist_path(&archive)).ok()) {
            (Some(c), Some(d)) => *c == d,
            _ => false,
        };
        let same = current.as_deref() == Some(new.as_slice());
        let trivial = cfg.auto_merge
            && current
                .as_deref()
                .is_some_and(|c| cfgprotect::trivially_same(&new, c));
        let replace = !same && (pend.masked || trivial || (unmodified && cfg.replace_unmodified));
        if !same && !replace {
            return Ok(("pending", total - i));
        }
        if let Some(c) = &current {
            let mode = fs::metadata(&pend.target)
                .map(|m| m.mode())
                .unwrap_or(0o644);
            archive_write(common, &archive, c, mode)?;
        }
        if same {
            cfgprotect::discard(update)?;
        } else {
            cfgprotect::install(update, &pend.target)?;
            status = "merged";
        }
        let mode = fs::metadata(&pend.target)
            .map(|m| m.mode())
            .unwrap_or(0o644);
        archive_write(common, &dist_path(&archive), &new, mode)?;
    }
    Ok((status, 0))
}

/// Where the previous version of `target` is kept.
fn archive_path(common: &Common, cfg: &Settings, target: &Path) -> PathBuf {
    let root = fs::canonicalize(&common.root).unwrap_or_else(|_| common.root.clone());
    let rel = target.strip_prefix(&root).unwrap_or(target);
    cfg.archive.join(rel)
}

/// The archived copy of the newest update that was applied.
fn dist_path(archive: &Path) -> PathBuf {
    let mut n = archive.as_os_str().to_os_string();
    n.push(".dist");
    PathBuf::from(n)
}

/// Writes one archive file, replacing an older copy. The real directory
/// must stay below the root.
fn archive_write(common: &Common, path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    let parent = path.parent().unwrap_or(path);
    let root = fs::canonicalize(&common.root).map_err(|e| e.to_string())?;
    // The nearest existing directory must already be below the root.
    let existing = parent.ancestors().find(|a| a.exists()).unwrap_or(parent);
    let real = fs::canonicalize(existing).map_err(|e| format!("{}: {e}", existing.display()))?;
    if !real.starts_with(&root) {
        return Err(format!("{}: archive leaves the root", path.display()));
    }
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    cfgprotect::write_atomic(path, bytes, mode, None)
}
