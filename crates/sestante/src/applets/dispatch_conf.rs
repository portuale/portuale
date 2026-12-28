//! `dispatch-conf`: handling of the updates a merge left beside protected
//! files, with an archive of the replaced versions. On a terminal each
//! update is shown as a diff and answered (use new, zap, skip, quit, merge,
//! toggle, look, edit), `--auto` applies the rules of `dispatch-conf.conf`
//! without asking, and `--list` or a non-terminal only lists.

use std::ffi::{CString, OsString};
use std::fs;
use std::io::{BufRead, IsTerminal, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::args;
use super::cfgprotect::{self, Node, Pending};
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
    replace_wscomments: bool,
    replace_cvs: bool,
    ignore_previously_merged: bool,
    log_file: Option<PathBuf>,
    frozen: Vec<String>,
    merge: String,
    use_rcs: bool,
}

/// What every step of the walk needs: the root and the conf.
struct Ctx<'a> {
    common: &'a Common,
    cfg: &'a Settings,
}

/// The two streams a step writes to.
struct Io<'a> {
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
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
        replace_wscomments: false,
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
            "replace-wscomments" => s.replace_wscomments = v == "yes",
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

/// Runs `dispatch-conf`; 0 when it finished, including with nothing pending,
/// 2 for a usage error or an I/O error.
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
    // `--answers` is the test hook: it stands in for the terminal and its
    // letters (one per answer) are the keyboard.
    let canned = p.value(&["answers"]).map(str::to_string);
    let interactive = !auto
        && !p.has(&["list"])
        && (canned.is_some()
            || (std::io::stdin().is_terminal() && std::io::stdout().is_terminal()));
    let writes = auto || interactive;
    // A run that changes nothing is not a session a hook has to know about.
    if writes {
        run_hooks(common, &["pre-session"], out, err);
    }
    let protect = match cfgprotect::protect_settings(common, &p.pos, &masks) {
        Ok(settings) => settings,
        Err(e) => return fail(err, &e),
    };
    let mut scan = match cfgprotect::scan(common, &protect.dirs, &protect.masks) {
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
    // One pending update per target: the newest. The older files go before
    // any rule runs, unless this run writes nothing (`--list`, no terminal).
    for pend in &mut scan.pending {
        if let Err(e) = newest_only(pend, !writes) {
            return fail(err, &e);
        }
    }
    let mut quit = false;
    let as_json = common.output == Output::Json;
    let mut rc = 0;
    let mut frozen: Vec<String> = Vec::new();
    let ctx = Ctx { common, cfg: &cfg };
    let mut io = Io { out, err };
    for pend in &scan.pending {
        let (status, left) = if (auto || keys.is_some()) && is_frozen(common, &cfg, pend) {
            match zap_all(pend) {
                Ok(()) => {
                    frozen.push(cfgprotect::shown(common, &pend.name));
                    ("removed", 0)
                }
                Err(e) => {
                    let _ = writeln!(io.err, "dispatch-conf: {e}");
                    rc = crate::EXIT_ERROR;
                    continue;
                }
            }
        } else if let (Some(k), false) = (keys.as_mut(), quit) {
            let pre = process(&ctx, pend, &mut io);
            match pre {
                Ok(("pending", _)) => match ask_target(&ctx, pend, k.as_mut(), &mut io) {
                    Ok((st, left, q)) => {
                        quit = q;
                        (st, left)
                    }
                    Err(e) => {
                        let _ = writeln!(io.err, "dispatch-conf: {e}");
                        rc = crate::EXIT_ERROR;
                        continue;
                    }
                },
                Ok(r) => r,
                Err(e) => {
                    let _ = writeln!(io.err, "dispatch-conf: {e}");
                    rc = crate::EXIT_ERROR;
                    continue;
                }
            }
        } else if auto {
            match process(&ctx, pend, &mut io) {
                Ok(r) => r,
                Err(e) => {
                    let _ = writeln!(io.err, "dispatch-conf: {e}");
                    rc = crate::EXIT_ERROR;
                    continue;
                }
            }
        } else {
            ("pending", pend.versions.len())
        };
        let target = cfgprotect::shown(common, &pend.name);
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
        let _ = writeln!(io.out, "{line}");
    }
    if !frozen.is_empty() && !as_json {
        let _ = writeln!(io.out);
        let _ = writeln!(
            io.out,
            " One or more updates are frozen and have been automatically zapped:"
        );
        let _ = writeln!(io.out);
        for f in &frozen {
            let _ = writeln!(io.out, "  * '{f}'");
        }
        let _ = writeln!(io.out);
    }
    if writes {
        run_hooks(common, &["post-session"], io.out, io.err);
    }
    rc
}

/// Runs the executable hooks in `<config root>/etc/portage/conf-update.d`
/// with `args`, in file-name order, passing their output through (to `err`
/// when `out` carries JSON). A non-executable hook warns; a failed hook
/// reports and does not stop the others.
fn run_hooks(common: &Common, args: &[&str], out: &mut dyn Write, err: &mut dyn Write) {
    let dir = crate::common::config_root(common).join("etc/portage/conf-update.d");
    let mut hooks = Vec::new();
    list_hooks(&dir, "", &mut hooks);
    for (path, name) in hooks {
        if !fs::metadata(&path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0) {
            let _ = writeln!(err, " * {} hook: '{name}' is not executable", dir.display());
            continue;
        }
        match std::process::Command::new(&path)
            .args(args)
            .stdin(std::process::Stdio::inherit())
            .output()
        {
            Ok(output) => {
                let _ = if common.output == Output::Json {
                    err.write_all(&output.stdout)
                } else {
                    out.write_all(&output.stdout)
                };
                let _ = err.write_all(&output.stderr);
                if !output.status.success() {
                    let _ = writeln!(err, " * Spawn failed for: {name}, {}", path.display());
                }
            }
            Err(_) => {
                let _ = writeln!(err, " * Spawn failed for: {name}, {}", path.display());
            }
        }
    }
}

/// Collects the hook files below `dir`, skipping hidden and backup names and
/// version-control directories, sorted together with their directories.
fn list_hooks(dir: &Path, rel: &str, out: &mut Vec<(PathBuf, String)>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<OsString> = rd.flatten().map(|e| e.file_name()).collect();
    names.sort();
    for name in names {
        let text = name.to_string_lossy();
        if text.starts_with('.') || text.ends_with('~') {
            continue;
        }
        let path = dir.join(&name);
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        let child = if rel.is_empty() {
            text.to_string()
        } else {
            format!("{rel}/{text}")
        };
        if meta.is_dir() {
            const VCS: &[&str] = &["CVS", "RCS", "SCCS"];
            if !VCS.contains(&text.as_ref()) {
                list_hooks(&path, &child, out);
            }
        } else if meta.is_file() {
            out.push((path, child));
        }
    }
}

/// True when the target is frozen: its updates are zapped, never asked.
fn is_frozen(common: &Common, cfg: &Settings, pend: &Pending) -> bool {
    // Either spelling counts: the listed path or the one without links.
    [&pend.name, &pend.target].iter().any(|path| {
        let shown = cfgprotect::shown(common, path);
        let rel = shown.trim_start_matches('/');
        cfg.frozen.iter().any(|f| f.trim_start_matches('/') == rel)
    })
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

/// Removes a merged (`._mrgNNNN_`) file and its scratch sibling; anything
/// else is left alone and a missing file is fine.
fn remove_mrg(mrg: &Path) {
    let is_mrg = mrg
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("._mrg"));
    if is_mrg {
        let _ = fs::remove_file(mrg);
        // A session killed while the merge command ran leaves this behind;
        // the next zap or install of the same update is the moment to drop it.
        let _ = fs::remove_file(cfgprotect::tmp_path(mrg));
    }
}

/// The file the walk starts from: a merged sibling left by an earlier
/// session, or the update. A merged file that only repeats the update
/// carries no merge and is dropped first, as the original does before it
/// prompts.
// Portage: dispatch-conf, grind
fn resume(update: &Path, mrg: &Path) -> PathBuf {
    if !cfgprotect::is_regular(mrg) || !cfgprotect::is_regular(update) {
        return update.to_path_buf();
    }
    let Ok(merged) = fs::read(mrg) else {
        return update.to_path_buf();
    };
    if fs::read(update).is_ok_and(|u| u == merged) {
        remove_mrg(mrg);
        return update.to_path_buf();
    }
    mrg.to_path_buf()
}

/// True when every changed line is a CVS keyword comment: the update only
/// refreshes `# $Header:`/`# $Id:` interpolations. The `# ` must be the
/// comment prefix, and any other change, including a header-like
/// `+++`/`---` line, makes this false.
// Portage: dispatch-conf, f
fn cvs_only(new: &[u8], old: &[u8]) -> bool {
    let (Ok(new), Ok(old)) = (std::str::from_utf8(new), std::str::from_utf8(old)) else {
        return false;
    };
    let mut changed = 0;
    for line in line_diff(old, new).lines() {
        let Some(rest) = line.strip_prefix(&['+', '-'][..]) else {
            continue;
        };
        let text = rest.trim_start();
        if text.starts_with("# $Header:") || text.starts_with("# $Id:") {
            changed += 1;
        } else {
            return false;
        }
    }
    changed > 0
}

/// Collapses a target to its newest update, deleting the older `._cfg` files
/// and their `._mrg` siblings unless `dry`. The newest merged file stays: an
/// earlier merge of it is resumed.
// Portage: dispatch-conf, massage
fn newest_only(pend: &mut Pending, dry: bool) -> Result<(), String> {
    let Some(newest) = pend.versions.last().cloned() else {
        return Ok(());
    };
    if !dry {
        for (_, update) in &pend.versions[..pend.versions.len().saturating_sub(1)] {
            cfgprotect::discard(update)?;
            remove_mrg(&mrg_path(update));
        }
    }
    pend.versions = vec![newest];
    Ok(())
}

/// Handles the newest update of one target with the automatic rules. Returns
/// the status to show and, when a human is needed, how many updates wait.
// Portage: dispatch-conf, f
fn process(ctx: &Ctx, pend: &Pending, io: &mut Io) -> Result<(&'static str, usize), String> {
    let Some((_, update)) = pend.versions.last() else {
        return Ok(("removed", 0));
    };
    let new = cfgprotect::read_node(update)?;
    let current = cfgprotect::read_node(&pend.target)?;
    let archive = archive_path(ctx.common, ctx.cfg, &pend.target);
    let dist = cfgprotect::read_node(&dist_path(&archive)).unwrap_or(Node::Missing);
    let unmodified = current != Node::Missing && current.same(&dist);
    let same = current.same(&new);
    if !same && ctx.cfg.ignore_previously_merged && dist.same(&new) {
        cfgprotect::discard(update)?;
        remove_mrg(&mrg_path(update));
        return Ok(("removed", 0));
    }
    let same_cvs = ctx.cfg.replace_cvs
        && matches!((&new, &current), (Node::File(n), Node::File(c)) if cvs_only(n, c));
    let trivial = ctx.cfg.replace_wscomments && new.comments_only(&current);
    let replace =
        !same && (pend.masked || trivial || same_cvs || (unmodified && ctx.cfg.replace_unmodified));
    if !same && !replace {
        return Ok(("pending", 1));
    }
    replace_one(ctx, pend, update, update, io)?;
    Ok((if same { "removed" } else { "merged" }, 0))
}

/// Opens the log file for appending, creating it with mode 0600. The log is
/// never truncated or rotated, so earlier sessions' entries stay. The parent
/// directories are created only below the canonical root, and a symlinked
/// final component is refused (an append-open would follow it outside).
fn open_log(common: &Common, path: &Path) -> Result<fs::File, String> {
    ensure_below_root(common, "log file", path, 0o777)?;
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
    ctx: &Ctx,
    pend: &Pending,
    src: &Path,
    update: &Path,
    io: &mut Io,
) -> Result<(), String> {
    let installed = cfgprotect::read_node(src)?;
    // A merged file must keep the current file's label after the atomic
    // rewrite: the original's rename does that for free.
    let label = if src == update {
        None
    } else {
        read_label(&pend.target, io.err)
    };
    // The `.dist` copy is what the package shipped, never a merged result:
    // the next run compares the current file against it, so a user merge is
    // not mistaken for an unmodified file.
    let distributed = if src == update {
        installed.clone()
    } else {
        cfgprotect::read_node(update)?
    };
    let current = cfgprotect::read_node(&pend.target)?;
    let same = current.same(&installed);
    // The log is opened (and so validated) before anything is written: a
    // refused log leaves the archive and the target untouched, like the
    // original's session-start open.
    let mut log = if same {
        None
    } else {
        match &ctx.cfg.log_file {
            Some(path) => Some((path.clone(), open_log(ctx.common, path)?)),
            None => None,
        }
    };
    let archive = archive_path(ctx.common, ctx.cfg, &pend.target);
    archive_write(ctx.common, &archive, &current, mode_of(&pend.target))?;
    if same {
        cfgprotect::discard(update)?;
        remove_mrg(&mrg_path(update));
    } else {
        let target = pend.target.to_string_lossy().into_owned();
        run_hooks(ctx.common, &["pre-update", &target], io.out, io.err);
        cfgprotect::install_keep(src, &pend.target)?;
        if let Some(label) = label {
            write_label(&pend.target, &label, io.err);
        }
        run_hooks(ctx.common, &["post-update", &target], io.out, io.err);
        if let Some((path, f)) = log.as_mut() {
            let entry = format!(
                "--- {}\n+++ {}\n{}",
                cfgprotect::shown(ctx.common, &pend.name),
                cfgprotect::shown(ctx.common, update),
                show_diff(
                    &cfgprotect::shown(ctx.common, &pend.name),
                    &current,
                    &installed
                )
            );
            f.write_all(entry.as_bytes())
                .map_err(|e| format!("{}: {e}", path.display()))?;
            writeln!(f).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        cfgprotect::discard(update)?;
        remove_mrg(&mrg_path(update));
    }
    archive_write(
        ctx.common,
        &dist_path(&archive),
        &distributed,
        mode_of(&pend.target),
    )
}

/// The permission bits of `path` itself (a link is not followed), or 0644.
fn mode_of(path: &Path) -> u32 {
    fs::symlink_metadata(path).map_or(0o644, |m| m.mode())
}

/// What the prompt and the log show for a change of `target` from `old` to
/// `new`: a line diff for two files, `SYM:` lines for links, and a `type:`
/// line when the kind changes. A link is never read through.
fn show_diff(target: &str, old: &Node, new: &Node) -> String {
    let sym = |text: &std::ffi::OsString| format!("SYM: {target} -> {}\n", text.to_string_lossy());
    let lines = |bytes: &[u8]| {
        String::from_utf8_lossy(bytes)
            .lines()
            .take(5)
            .map(|l| format!("+{l}\n"))
            .collect::<String>()
    };
    match (old, new) {
        (Node::File(o), Node::File(n)) => {
            line_diff(&String::from_utf8_lossy(o), &String::from_utf8_lossy(n))
        }
        (Node::Missing, Node::File(n)) => line_diff("", &String::from_utf8_lossy(n)),
        (Node::Missing, Node::Link(n)) => format!("+{}", sym(n)),
        (Node::Link(o), Node::Link(n)) => format!("-{}+{}", sym(o), sym(n)),
        (Node::File(o), Node::Link(n)) => format!(
            "type: file -> symlink\n{}+{}",
            line_diff(&String::from_utf8_lossy(o), "")
                .lines()
                .map(|l| format!("{l}\n"))
                .collect::<String>(),
            sym(n)
        ),
        (Node::Link(o), Node::File(n)) => format!("type: symlink -> file\n-{}{}", sym(o), lines(n)),
        (_, Node::Missing) => String::new(),
    }
}

/// Why `current` and `new` cannot be merged by `m`, when a link is involved.
fn merge_refusal(current: &Node, new: &Node) -> Option<&'static str> {
    match (current, new) {
        (Node::Link(_), Node::Link(_)) => {
            Some("both files are symlinks, so they will not be merged")
        }
        (Node::Link(_), _) | (_, Node::Link(_)) => {
            Some("one of the files is a symlink, so they will not be merged")
        }
        _ => None,
    }
}

/// Walks the updates of one target, asking for each. Returns the status to
/// show, how many of the newest updates still wait, and whether the user quit
/// (or the answers ran out).
fn ask_target(
    ctx: &Ctx,
    pend: &Pending,
    keys: &mut dyn BufRead,
    io: &mut Io,
) -> Result<(&'static str, usize, bool), String> {
    let mut status = "removed";
    let total = pend.versions.len();
    let shown = cfgprotect::shown(ctx.common, &pend.name);
    for (i, (_, update)) in pend.versions.iter().enumerate() {
        let mrg = mrg_path(update);
        // The version the diff shows: the update, a merged file left by an
        // earlier session, or the merged file after `m` (toggled back with
        // `t`).
        let mut newconf = resume(update, &mrg);
        let mut show_merged = false;
        let mut edited = false;
        loop {
            let current = cfgprotect::read_node(&pend.target)?;
            let new = match cfgprotect::read_node(&newconf) {
                Ok(Node::Missing) | Err(_) if edited => {
                    // Edited away: the update is gone.
                    remove_mrg(&mrg);
                    break;
                }
                Ok(Node::Missing) => return Err(format!("{}: no such update", newconf.display())),
                Ok(n) => n,
                Err(e) => return Err(e),
            };
            let same = current.same(&new);
            let mergeable = cfgprotect::is_regular(update);
            if same {
                replace_one(ctx, pend, &newconf, update, io)?;
                break;
            }
            if show_merged {
                show_merged = false;
                let update_bytes = cfgprotect::read_node(update)
                    .ok()
                    .and_then(|n| n.bytes().map(<[u8]>::to_vec))
                    .unwrap_or_default();
                let merged = cfgprotect::read_node(&mrg)
                    .ok()
                    .and_then(|n| n.bytes().map(<[u8]>::to_vec))
                    .unwrap_or_default();
                let _ = writeln!(
                    io.out,
                    "--- {}\n+++ {}",
                    cfgprotect::shown(ctx.common, update),
                    cfgprotect::shown(ctx.common, &mrg)
                );
                let _ = write!(
                    io.out,
                    "{}",
                    line_diff(
                        &String::from_utf8_lossy(&update_bytes),
                        &String::from_utf8_lossy(&merged)
                    )
                );
            } else {
                let _ = writeln!(
                    io.out,
                    "--- {shown}\n+++ {}",
                    cfgprotect::shown(ctx.common, &newconf)
                );
                let _ = write!(io.out, "{}", show_diff(&shown, &current, &new));
            }
            let _ = write!(
                io.out,
                "[u]se new, [z]ap new, [s]kip, [q]uit, [m]erge, [t]oggle, [l]ook-merge, [e]dit, [h]elp: "
            );
            let _ = io.out.flush();
            let mut line = String::new();
            if keys.read_line(&mut line).unwrap_or(0) == 0 {
                let _ = writeln!(io.out);
                return Ok(("pending", total - i, true));
            }
            match line.trim().to_ascii_lowercase().as_str() {
                "u" => {
                    replace_one(ctx, pend, &newconf, update, io)?;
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
                    if let Some(why) = merge_refusal(&current, &new) {
                        let _ = writeln!(io.out, "{why}");
                    } else if run_merge(ctx.cfg, &pend.target, &newconf, &mrg, io)? {
                        newconf = mrg.clone();
                    }
                }
                "t" => {
                    if newconf == mrg {
                        newconf = update.clone();
                    } else if mergeable && cfgprotect::is_regular(&mrg) {
                        newconf = mrg.clone();
                    }
                }
                "l" => {
                    if mergeable && cfgprotect::is_regular(&mrg) {
                        show_merged = true;
                    } else {
                        let _ = writeln!(io.out, "there is no merged file yet");
                    }
                }
                "e" if matches!(new, Node::Link(_)) => {
                    let _ = writeln!(io.out, "a symlink cannot be edited");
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
                    let _ = writeln!(io.out, "{HELP}");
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
/// mode and owner, then carrying the current file's SELinux label over. The
/// command runs under `umask 077`, so its scratch output is private while
/// it is being written. A failure is reported on the screen and the caller
/// asks again; tells whether the merged file is ready.
///
/// # Errors
/// The scratch file cannot be renamed onto `mrg`, or its mode cannot be set.
fn run_merge(
    cfg: &Settings,
    old: &Path,
    input: &Path,
    mrg: &Path,
    io: &mut Io,
) -> Result<bool, String> {
    let v: Vec<&str> = cfg.merge.split("%s").collect();
    if v.len() != 4 {
        let _ = writeln!(
            io.out,
            "bad merge command (want three %s: output, old, new)"
        );
        return Ok(false);
    }
    let tmp = cfgprotect::tmp_path(mrg);
    let _ = fs::remove_file(&tmp);
    let cmd = format!(
        "umask 077; {}{}{}{}{}{}{}",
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
        let _ = writeln!(io.out, "Failure running 'merge' command");
        return Ok(false);
    }
    if let Err(e) = fs::rename(&tmp, mrg) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("{}: {e}", mrg.display()));
    }
    let meta = fs::symlink_metadata(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let _ = std::os::unix::fs::chown(mrg, Some(meta.uid()), Some(meta.gid()));
    fs::set_permissions(mrg, fs::Permissions::from_mode(meta.mode() & 0o7777))
        .map_err(|e| format!("{}: {e}", mrg.display()))?;
    if let Some(label) = read_label(old, io.err) {
        write_label(mrg, &label, io.err);
    }
    Ok(true)
}

/// The SELinux attribute carrying a file's security label.
const SELINUX: &str = "security.selinux";

/// Reads an extended attribute. `Ok(None)` covers the ordinary cases: the
/// filesystem has no xattrs, the file carries no such attribute, this process
/// may not read it, or the file does not exist (a new config file).
fn read_xattr(path: &Path, name: &str) -> std::io::Result<Option<Vec<u8>>> {
    let path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let name =
        CString::new(name).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let len = unsafe { libc::getxattr(path.as_ptr(), name.as_ptr(), std::ptr::null_mut(), 0) };
    if len < 0 {
        return match std::io::Error::last_os_error().raw_os_error() {
            Some(libc::ENODATA | libc::ENOTSUP | libc::EPERM | libc::ENOENT) => Ok(None),
            _ => Err(std::io::Error::last_os_error()),
        };
    }
    let mut buf = vec![0u8; len as usize];
    let got = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if got < 0 {
        return Err(std::io::Error::last_os_error());
    }
    buf.truncate(got as usize);
    Ok(Some(buf))
}

/// Writes an extended attribute.
fn write_xattr(path: &Path, name: &str, value: &[u8]) -> std::io::Result<()> {
    let path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let name =
        CString::new(name).map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let r = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
        )
    };
    if r < 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// The SELinux label of `path`, when it has one; a read failure is reported
/// and treated as nothing to copy.
fn read_label(path: &Path, err: &mut dyn Write) -> Option<Vec<u8>> {
    match read_xattr(path, SELINUX) {
        // An empty value is no label, as in the original's `if label:`.
        Ok(label) => label.filter(|l| !l.is_empty()),
        Err(e) => {
            let _ = writeln!(
                err,
                "dispatch-conf: failed reading the SELinux label of {}: {e}",
                path.display()
            );
            None
        }
    }
}

/// Copies `label` onto `path`, reporting but never failing on an error.
fn write_label(path: &Path, label: &[u8], err: &mut dyn Write) {
    if let Err(e) = write_xattr(path, SELINUX, label) {
        let _ = writeln!(
            err,
            "dispatch-conf: failed setting the SELinux label on {}: {e}",
            path.display()
        );
    }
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

/// Creates the parent directories of `path` with `mode` (subject to the
/// umask) and refuses when the nearest existing directory is outside the
/// root. Directories that already exist keep their mode.
fn ensure_below_root(common: &Common, what: &str, path: &Path, mode: u32) -> Result<(), String> {
    let parent = path.parent().unwrap_or(path);
    let root = fs::canonicalize(&common.root).map_err(|e| e.to_string())?;
    // The nearest existing directory must already be below the root.
    let existing = parent.ancestors().find(|a| a.exists()).unwrap_or(parent);
    let real = fs::canonicalize(existing).map_err(|e| format!("{}: {e}", existing.display()))?;
    if !real.starts_with(&root) {
        return Err(format!("{}: {what} leaves the root", path.display()));
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true).mode(mode);
    builder
        .create(parent)
        .map_err(|e| format!("{}: {e}", parent.display()))
}

/// Writes one archive entry, replacing an older copy: a file as a file and
/// a link as a link. A missing node writes nothing. The real directory must
/// stay below the root, and new archive directories are private (0700).
fn archive_write(common: &Common, path: &Path, node: &Node, mode: u32) -> Result<(), String> {
    match node {
        Node::Missing => Ok(()),
        Node::File(bytes) => {
            ensure_below_root(common, "archive", path, 0o700)?;
            cfgprotect::write_atomic(path, bytes, mode, None)
        }
        Node::Link(text) => {
            ensure_below_root(common, "archive", path, 0o700)?;
            cfgprotect::write_link_atomic(path, text, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The xattr copy in `read_xattr`/`write_xattr`, on an attribute anyone
    /// may set: `security.selinux` itself needs CAP_SYS_ADMIN, so the merged
    /// label is pinned by the sudo-gated test in `tests/etc_update.rs`.
    #[test]
    fn xattr_copy_round_trips_a_settable_attribute() {
        let dir = portage_util::TempDir::new("sestante-dispatch-xattr");
        let a = dir.join("a");
        let b = dir.join("b");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();

        assert_eq!(read_xattr(&a, "user.sestante-label").unwrap(), None);
        write_xattr(&a, "user.sestante-label", b"staff_u:object_r:etc_t:s0").unwrap();
        let label = read_xattr(&a, "user.sestante-label").unwrap().unwrap();
        write_xattr(&b, "user.sestante-label", &label).unwrap();
        assert_eq!(
            read_xattr(&b, "user.sestante-label").unwrap().as_deref(),
            Some(&b"staff_u:object_r:etc_t:s0"[..])
        );
    }
}
