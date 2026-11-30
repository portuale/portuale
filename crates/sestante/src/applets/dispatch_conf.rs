//! `dispatch-conf`: unattended handling of the updates a merge left beside
//! protected files, with an archive of the replaced versions. The original
//! is interactive; here a terminal gets the same walk through the updates
//! (diff, then use new / zap / skip / quit), `--auto` applies the rules of
//! `dispatch-conf.conf` without asking, and `--list` or a non-terminal only
//! lists.

use std::fs;
use std::io::{BufRead, IsTerminal, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::args;
use super::cfgprotect::{self, Pending};
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: dispatch-conf [--list] [--auto] [--protect-mask=DIR] \
     [-h|--help] [--version] [config dirs]";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "version",
    "list",
    "auto",
    "protect-mask",
    "answers",
];
const WITH_VALUE: &[&str] = &["protect-mask", "answers"];
const HELP: &str = "\
Without --auto or --list, on a terminal, each pending update is shown as a
diff and you choose:
  u  use the new file (the current one is archived)
  z  zap the new file (the update is deleted, the current file stays)
  s  skip (also n): leave the update pending
  q  quit; everything not handled stays pending
  m  merge (not implemented)
  e  edit (not implemented)
  h  this help
Without a terminal nothing is written: --auto or a terminal is needed.";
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
        let _ = writeln!(out, "{USAGE}\n{HELP}");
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
    // `--answers` is the test hook: it stands in for the terminal and its
    // letters (one per answer) are the keyboard.
    let canned = p.value(&["answers"]).map(str::to_string);
    let interactive = !auto
        && !p.has(&["list"])
        && (canned.is_some()
            || (std::io::stdin().is_terminal() && std::io::stdout().is_terminal()));
    if !auto && !p.has(&["list"]) && !interactive && !scan.pending.is_empty() {
        let _ = writeln!(
            err,
            "dispatch-conf: not a terminal, nothing was changed; use --auto or run it on a terminal"
        );
    }
    let mut keys: Option<Box<dyn BufRead>> = match (&canned, interactive) {
        (Some(a), _) => Some(Box::new(std::io::Cursor::new(
            a.chars().map(|c| format!("{c}\n")).collect::<String>(),
        ))),
        (None, true) => Some(Box::new(std::io::BufReader::new(std::io::stdin()))),
        (None, false) => None,
    };
    let mut quit = false;
    let as_json = common.output == Output::Json;
    let mut rc = if scan.pending.is_empty() { 1 } else { 0 };
    for pend in &scan.pending {
        let (status, left) = if let (Some(k), false) = (keys.as_mut(), quit) {
            match ask_target(common, &cfg, pend, k.as_mut(), out) {
                Ok((st, left, q)) => {
                    quit = q;
                    (st, left)
                }
                Err(e) => {
                    let _ = writeln!(err, "dispatch-conf: {e}");
                    rc = crate::EXIT_ERROR;
                    continue;
                }
            }
        } else if auto {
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
        replace_one(common, cfg, pend, update)?;
        if !same {
            status = "merged";
        }
    }
    Ok((status, 0))
}

/// Archives the current file, then installs the update (or just drops it
/// when it equals the target) and archives it as the `.dist` copy.
fn replace_one(
    common: &Common,
    cfg: &Settings,
    pend: &Pending,
    update: &Path,
) -> Result<(), String> {
    let new = fs::read(update).map_err(|e| format!("{}: {e}", update.display()))?;
    let current = fs::read(&pend.target).ok();
    let same = current.as_deref() == Some(new.as_slice());
    let archive = archive_path(common, cfg, &pend.target);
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
    }
    let mode = fs::metadata(&pend.target)
        .map(|m| m.mode())
        .unwrap_or(0o644);
    archive_write(common, &dist_path(&archive), &new, mode)
}

/// Walks the updates of one target, asking for each. Returns the status to
/// show, how many of the newest updates still wait, and whether the user quit
/// (or the answers ran out).
fn ask_target(
    common: &Common,
    cfg: &Settings,
    pend: &Pending,
    keys: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<(&'static str, usize, bool), String> {
    let mut status = "removed";
    let total = pend.versions.len();
    let shown = cfgprotect::shown(common, &pend.target);
    for (i, (_, update)) in pend.versions.iter().enumerate() {
        let new = fs::read(update).map_err(|e| format!("{}: {e}", update.display()))?;
        let current = fs::read(&pend.target).ok();
        let same = current.as_deref() == Some(new.as_slice());
        if !same {
            let _ = writeln!(
                out,
                "--- {shown}\n+++ {}",
                cfgprotect::shown(common, update)
            );
            let _ = write!(
                out,
                "{}",
                line_diff(
                    &String::from_utf8_lossy(current.as_deref().unwrap_or(&[])),
                    &String::from_utf8_lossy(&new)
                )
            );
            loop {
                let _ = write!(out, "[u]se new, [z]ap new, [s]kip, [q]uit, [h]elp: ");
                let _ = out.flush();
                let mut line = String::new();
                if keys.read_line(&mut line).unwrap_or(0) == 0 {
                    let _ = writeln!(out);
                    return Ok(("pending", total - i, true));
                }
                match line.trim().to_ascii_lowercase().as_str() {
                    "u" => {
                        replace_one(common, cfg, pend, update)?;
                        status = "merged";
                        break;
                    }
                    "z" => {
                        cfgprotect::discard(update)?;
                        break;
                    }
                    "s" | "n" => return Ok(("pending", total - i, false)),
                    "q" => return Ok(("pending", total - i, true)),
                    "m" => {
                        let _ = writeln!(out, "merge is not implemented");
                    }
                    "e" => {
                        let _ = writeln!(out, "edit is not implemented");
                    }
                    _ => {
                        let _ = writeln!(out, "{HELP}");
                    }
                }
            }
        } else {
            replace_one(common, cfg, pend, update)?;
        }
    }
    Ok((status, 0, false))
}

/// A simple unified-style line diff (no context trimming). Files too large
/// for the quadratic comparison are reported instead of shown.
fn line_diff(old: &str, new: &str) -> String {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    if a.len() * b.len() > 16_000_000 {
        return "(files too large to show a diff)\n".to_string();
    }
    let mut t = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            t[i][j] = if a[i] == b[j] {
                t[i + 1][j + 1] + 1
            } else {
                t[i + 1][j].max(t[i][j + 1])
            };
        }
    }
    let (mut i, mut j, mut out) = (0, 0, String::new());
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.push_str(&format!(" {}\n", a[i]));
            i += 1;
            j += 1;
        } else if j < b.len() && (i == a.len() || t[i][j + 1] >= t[i + 1][j]) {
            out.push_str(&format!("+{}\n", b[j]));
            j += 1;
        } else {
            out.push_str(&format!("-{}\n", a[i]));
            i += 1;
        }
    }
    out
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
