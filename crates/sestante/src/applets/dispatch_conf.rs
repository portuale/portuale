//! `dispatch-conf`: handling of the updates a merge left beside protected
//! files, with an archive of the replaced versions. On a terminal each
//! update is shown as a diff and answered (use new, zap, skip, quit, merge,
//! toggle, look, edit), `--auto` applies the rules of `dispatch-conf.conf`
//! without asking, and `--list` or a non-terminal only lists.

use std::fs;
use std::io::{BufRead, IsTerminal, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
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
  m  merge the current and new files, then choose again
  t  show the merged file or the new one (needs a merge from m)
  l  show the new file against the merged one, once
  e  edit the shown file ($EDITOR, nano when unset), then choose again
  q  quit; everything not handled stays pending
  h  this help
Without a terminal nothing is written: --auto or a terminal is needed.";
const CONF: &str = "etc/dispatch-conf.conf";
const DEFAULT_ARCHIVE: &str = "etc/config-archive";

/// The options of `dispatch-conf.conf` that matter here.
struct Settings {
    archive: PathBuf,
    replace_unmodified: bool,
    auto_merge: bool,
    replace_cvs: bool,
    ignore_previously_merged: bool,
    log_file: Option<PathBuf>,
    frozen: Vec<String>,
    merge: String,
    use_rcs: bool,
}

/// The merge template when the file names none: output, old, new.
const DEFAULT_MERGE: &str = "sdiff --suppress-common-lines --output='%s' '%s' '%s'";

/// A config path placed below the root (`${EPREFIX}` is dropped).
fn below_root(root: &Path, value: &str) -> PathBuf {
    root.join(value.replace("${EPREFIX}", "").trim_start_matches('/'))
}

/// Reads the config file below the root.
fn settings(common: &Common) -> Settings {
    let mut s = Settings {
        archive: common.root.join(DEFAULT_ARCHIVE),
        replace_unmodified: false,
        auto_merge: true,
        replace_cvs: true,
        ignore_previously_merged: false,
        log_file: None,
        frozen: Vec::new(),
        merge: DEFAULT_MERGE.to_string(),
        use_rcs: false,
    };
    let text = fs::read_to_string(common.root.join(CONF)).unwrap_or_default();
    for line in text.lines() {
        let line = line.trim();
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        // One layer of matching quotes, like the original's loader.
        let t = v.trim();
        let b = t.as_bytes();
        let v = if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[0] == b[b.len() - 1] {
            &t[1..t.len() - 1]
        } else {
            t
        };
        match k.trim() {
            "archive-dir" => {
                if !v
                    .replace("${EPREFIX}", "")
                    .trim_start_matches('/')
                    .is_empty()
                {
                    s.archive = below_root(&common.root, v);
                }
            }
            "replace-unmodified" => s.replace_unmodified = v == "yes",
            "auto-merge" | "replace-wscomments" => s.auto_merge = v == "yes",
            "replace-cvs" => s.replace_cvs = v == "yes",
            "ignore-previously-merged" => s.ignore_previously_merged = v == "yes",
            "log-file" => {
                if !v.is_empty() {
                    s.log_file = Some(below_root(&common.root, v));
                }
            }
            "frozen-files" => s.frozen = v.split_whitespace().map(str::to_string).collect(),
            "merge" => {
                if !v.is_empty() {
                    s.merge = v.to_string();
                }
            }
            "use-rcs" => s.use_rcs = v == "yes",
            // The display (`diff`, `pager`, `less-opts`) is internal, so
            // those keys are read and ignored.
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
    if cfg.use_rcs {
        return fail(err, "rcs is not supported, use plain archive");
    }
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
    let mut frozen: Vec<String> = Vec::new();
    for pend in &scan.pending {
        let (status, left) = if (auto || keys.is_some()) && is_frozen(common, &cfg, pend) {
            match zap_all(pend) {
                Ok(()) => {
                    frozen.push(cfgprotect::shown(common, &pend.target));
                    ("removed", 0)
                }
                Err(e) => {
                    let _ = writeln!(err, "dispatch-conf: {e}");
                    rc = crate::EXIT_ERROR;
                    continue;
                }
            }
        } else if let (Some(k), false) = (keys.as_mut(), quit) {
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
    if !frozen.is_empty() && !as_json {
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            " One or more updates are frozen and have been automatically zapped:"
        );
        let _ = writeln!(out);
        for f in &frozen {
            let _ = writeln!(out, "  * '{f}'");
        }
        let _ = writeln!(out);
    }
    rc
}

/// True when the target is frozen: its updates are zapped, never asked.
fn is_frozen(common: &Common, cfg: &Settings, pend: &Pending) -> bool {
    let shown = cfgprotect::shown(common, &pend.target);
    let rel = shown.trim_start_matches('/');
    cfg.frozen
        .iter()
        .any(|f| f == &shown || f.trim_start_matches('/') == rel)
}

/// Removes every update of a frozen target, with its merged files.
fn zap_all(pend: &Pending) -> Result<(), String> {
    for (_, update) in &pend.versions {
        cfgprotect::discard(update)?;
        remove_mrg(&mrg_path(update));
    }
    Ok(())
}

/// The merged sibling of an update: `._cfgNNNN_name` beside `._mrgNNNN_name`.
fn mrg_path(update: &Path) -> PathBuf {
    let name = update
        .file_name()
        .map(|n| n.to_string_lossy().replacen("._cfg", "._mrg", 1))
        .unwrap_or_default();
    update.with_file_name(name)
}

/// Removes a merged (`._mrgNNNN_`) file; anything else is left alone and a
/// missing file is fine.
fn remove_mrg(mrg: &Path) {
    let is_mrg = mrg
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("._mrg"));
    if is_mrg {
        let _ = fs::remove_file(mrg);
    }
}

/// True when every changed line carries a CVS keyword: the update only
/// refreshes `$Header`/`$Id` interpolations (the original only knows
/// `$Header`, the config comment also names `Id`).
fn cvs_only(new: &[u8], old: &[u8]) -> bool {
    let (Ok(new), Ok(old)) = (std::str::from_utf8(new), std::str::from_utf8(old)) else {
        return false;
    };
    let mut changed = 0;
    for line in line_diff(old, new).lines() {
        let Some(rest) = line.strip_prefix(&['+', '-'][..]) else {
            continue;
        };
        if rest.contains("$Header:") || rest.contains("$Id:") {
            changed += 1;
        } else {
            return false;
        }
    }
    changed > 0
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
        let dist = fs::read(dist_path(&archive)).ok();
        let unmodified = match (&current, &dist) {
            (Some(c), Some(d)) => c == d,
            _ => false,
        };
        let same = current.as_deref() == Some(new.as_slice());
        if !same && cfg.ignore_previously_merged && dist.as_deref() == Some(new.as_slice()) {
            cfgprotect::discard(update)?;
            remove_mrg(&mrg_path(update));
            continue;
        }
        let same_cvs = cfg.replace_cvs && current.as_deref().is_some_and(|c| cvs_only(&new, c));
        let trivial = cfg.auto_merge
            && current
                .as_deref()
                .is_some_and(|c| cfgprotect::trivially_same(&new, c));
        let replace =
            !same && (pend.masked || trivial || same_cvs || (unmodified && cfg.replace_unmodified));
        if !same && !replace {
            return Ok(("pending", total - i));
        }
        replace_one(common, cfg, pend, update, update)?;
        if !same {
            status = "merged";
        }
    }
    Ok((status, 0))
}

/// Opens the log file for appending, creating it with mode 0600. The parent
/// directories are created only below the canonical root, and a symlinked
/// final component is refused (an append-open would follow it outside).
fn open_log(common: &Common, path: &Path) -> Result<fs::File, String> {
    ensure_below_root(common, "log file", path)?;
    let err = || format!("{}: log file leaves the root", path.display());
    let root = fs::canonicalize(&common.root).map_err(|e| e.to_string())?;
    let parent = path.parent().unwrap_or(path);
    // The parent exists now; resolve it fully to defeat a symlinked directory.
    if !fs::canonicalize(parent)
        .map_err(|e| format!("{}: {e}", parent.display()))?
        .starts_with(&root)
    {
        return Err(err());
    }
    if fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(err());
    }
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Archives the current file, then installs `src` (the update or its merged
/// file) as the target — or just drops it when it equals the target — and
/// archives the distributed update as the `.dist` copy. A merged install
/// also removes the update.
fn replace_one(
    common: &Common,
    cfg: &Settings,
    pend: &Pending,
    src: &Path,
    update: &Path,
) -> Result<(), String> {
    let installed = fs::read(src).map_err(|e| format!("{}: {e}", src.display()))?;
    // The `.dist` copy is what the package shipped, never a merged result:
    // the next run compares the current file against it, so a user merge is
    // not mistaken for an unmodified file.
    let distributed = if src == update {
        installed.clone()
    } else {
        fs::read(update).map_err(|e| format!("{}: {e}", update.display()))?
    };
    let current = fs::read(&pend.target).ok();
    let same = current.as_deref() == Some(installed.as_slice());
    let archive = archive_path(common, cfg, &pend.target);
    if let Some(c) = &current {
        let mode = fs::metadata(&pend.target)
            .map(|m| m.mode())
            .unwrap_or(0o644);
        archive_write(common, &archive, c, mode)?;
    }
    if same {
        cfgprotect::discard(update)?;
        remove_mrg(&mrg_path(update));
    } else {
        // The log is opened (and so validated) before the target moves: a
        // refused log leaves the target untouched.
        let mut log = match &cfg.log_file {
            Some(path) => Some((path.clone(), open_log(common, path)?)),
            None => None,
        };
        cfgprotect::install_keep(src, &pend.target)?;
        if let Some((path, f)) = log.as_mut() {
            let entry = format!(
                "--- {}\n+++ {}\n{}",
                cfgprotect::shown(common, &pend.target),
                cfgprotect::shown(common, update),
                line_diff(
                    &String::from_utf8_lossy(current.as_deref().unwrap_or(&[])),
                    &String::from_utf8_lossy(&installed)
                )
            );
            f.write_all(entry.as_bytes())
                .map_err(|e| format!("{}: {e}", path.display()))?;
            writeln!(f).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        cfgprotect::discard(update)?;
        remove_mrg(&mrg_path(update));
    }
    let mode = fs::metadata(&pend.target)
        .map(|m| m.mode())
        .unwrap_or(0o644);
    archive_write(common, &dist_path(&archive), &distributed, mode)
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
        let mrg = mrg_path(update);
        // The version the diff shows: the update, or the merged file after
        // `m` (toggled back with `t`).
        let mut newconf = update.clone();
        let mut show_merged = false;
        let mut edited = false;
        loop {
            let current = fs::read(&pend.target).ok();
            let new = match fs::read(&newconf) {
                Ok(n) => n,
                Err(_) if edited => {
                    // Edited away: the update is gone.
                    remove_mrg(&mrg);
                    break;
                }
                Err(e) => return Err(format!("{}: {e}", newconf.display())),
            };
            let same = current.as_deref() == Some(new.as_slice());
            if same {
                replace_one(common, cfg, pend, &newconf, update)?;
                break;
            }
            if show_merged {
                show_merged = false;
                let update_bytes = fs::read(update).unwrap_or_default();
                let merged = fs::read(&mrg).unwrap_or_default();
                let _ = writeln!(
                    out,
                    "--- {}\n+++ {}",
                    cfgprotect::shown(common, update),
                    cfgprotect::shown(common, &mrg)
                );
                let _ = write!(
                    out,
                    "{}",
                    line_diff(
                        &String::from_utf8_lossy(&update_bytes),
                        &String::from_utf8_lossy(&merged)
                    )
                );
            } else {
                let _ = writeln!(
                    out,
                    "--- {shown}\n+++ {}",
                    cfgprotect::shown(common, &newconf)
                );
                let _ = write!(
                    out,
                    "{}",
                    line_diff(
                        &String::from_utf8_lossy(current.as_deref().unwrap_or(&[])),
                        &String::from_utf8_lossy(&new)
                    )
                );
            }
            let _ = write!(
                out,
                "[u]se new, [z]ap new, [s]kip, [q]uit, [m]erge, [t]oggle, [l]ook-merge, [e]dit, [h]elp: "
            );
            let _ = out.flush();
            let mut line = String::new();
            if keys.read_line(&mut line).unwrap_or(0) == 0 {
                let _ = writeln!(out);
                return Ok(("pending", total - i, true));
            }
            match line.trim().to_ascii_lowercase().as_str() {
                "u" => {
                    replace_one(common, cfg, pend, &newconf, update)?;
                    status = "merged";
                    break;
                }
                "z" => {
                    cfgprotect::discard(update)?;
                    remove_mrg(&mrg);
                    break;
                }
                "s" | "n" => return Ok(("pending", total - i, false)),
                "q" => return Ok(("pending", total - i, true)),
                "m" => {
                    if run_merge(cfg, &pend.target, &newconf, &mrg, out)? {
                        newconf = mrg.clone();
                    }
                }
                "t" => {
                    if newconf == mrg {
                        newconf = update.clone();
                    } else if mrg.is_file() {
                        newconf = mrg.clone();
                    }
                }
                "l" => {
                    if mrg.is_file() {
                        show_merged = true;
                    } else {
                        let _ = writeln!(out, "there is no merged file yet");
                    }
                }
                "e" => {
                    let editor = std::env::var("EDITOR").unwrap_or_else(|_| "nano".to_string());
                    let _ = std::process::Command::new("sh")
                        .arg("-c")
                        .arg(format!("{editor} '{}'", newconf.display()))
                        .status();
                    edited = true;
                }
                _ => {
                    let _ = writeln!(out, "{HELP}");
                }
            }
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

/// Runs the configured merge command (`output`, `old`, `new` for the three
/// `%s`) through `sh -c`, writing the result to `mrg` with the update's
/// mode and owner. A failure is reported on the screen and the caller asks
/// again; tells whether the merged file is ready.
fn run_merge(
    cfg: &Settings,
    old: &Path,
    input: &Path,
    mrg: &Path,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let v: Vec<&str> = cfg.merge.split("%s").collect();
    if v.len() != 4 {
        let _ = writeln!(out, "bad merge command (want three %s: output, old, new)");
        return Ok(false);
    }
    let mut tmp = mrg.as_os_str().to_os_string();
    tmp.push(".sestante-tmp");
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    let cmd = format!(
        "{}{}{}{}{}{}{}",
        v[0],
        tmp.display(),
        v[1],
        old.display(),
        v[2],
        input.display(),
        v[3]
    );
    let merged = std::process::Command::new("sh")
        .arg("-c")
        .arg(&cmd)
        .status()
        .map(|s| s.code().is_some_and(|c| c < 2) && tmp.is_file())
        .unwrap_or(false);
    if !merged {
        let _ = fs::remove_file(&tmp);
        let _ = writeln!(out, "Failure running 'merge' command");
        return Ok(false);
    }
    fs::rename(&tmp, mrg).map_err(|e| format!("{}: {e}", mrg.display()))?;
    let meta = fs::metadata(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let _ = std::os::unix::fs::chown(mrg, Some(meta.uid()), Some(meta.gid()));
    fs::set_permissions(mrg, fs::Permissions::from_mode(meta.mode() & 0o7777))
        .map_err(|e| format!("{}: {e}", mrg.display()))?;
    Ok(true)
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

/// Creates the parent directories of `path` and refuses when the nearest
/// existing directory is outside the root.
fn ensure_below_root(common: &Common, what: &str, path: &Path) -> Result<(), String> {
    let parent = path.parent().unwrap_or(path);
    let root = fs::canonicalize(&common.root).map_err(|e| e.to_string())?;
    // The nearest existing directory must already be below the root.
    let existing = parent.ancestors().find(|a| a.exists()).unwrap_or(parent);
    let real = fs::canonicalize(existing).map_err(|e| format!("{}: {e}", existing.display()))?;
    if !real.starts_with(&root) {
        return Err(format!("{}: {what} leaves the root", path.display()));
    }
    fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))
}

/// Writes one archive file, replacing an older copy. The real directory
/// must stay below the root.
fn archive_write(common: &Common, path: &Path, bytes: &[u8], mode: u32) -> Result<(), String> {
    ensure_below_root(common, "archive", path)?;
    cfgprotect::write_atomic(path, bytes, mode, None)
}
