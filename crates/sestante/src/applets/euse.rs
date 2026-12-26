//! `euse`: describe USE flags and show where they are set, and edit the
//! `USE` setting in `make.conf` or the per-package settings in `package.use`.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::args;
use super::useflags::{LocalDesc, PkgRef, Settings, global_descs, iuse_flags, local_descs, repos};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::Tree;

const USAGE: &str = "usage: euse [-g|-l] -i|-I|-a [flag...]  : describe USE flags (-i), with the installed packages that use them (-I), or show the active ones (-a)\n       euse -E|-D|-R|-P [-p package] [--pretend] flag...  : enable, disable or prune flags in make.conf, or for one package in package.use";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "V",
    "version",
    "v",
    "i",
    "info",
    "I",
    "info-installed",
    "a",
    "active",
    "g",
    "global",
    "l",
    "local",
    "E",
    "enable",
    "D",
    "disable",
    "R",
    "remove",
    "P",
    "prune",
    "p",
    "package",
    "pretend",
];
const STARS: &str = "************************************************************";

/// Runs `euse`; 0 when something was shown or written, 1 when nothing matched.
pub fn run(c: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["p", "package"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) || p.opts.is_empty() && p.pos.is_empty() {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if p.has(&["V", "version"]) {
        let _ = writeln!(out, "euse (sestante)");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of euse"));
    }
    // The last mode given wins; `-p` alone also edits (it adds the flags).
    let mut show: Option<char> = None;
    let mut action: Option<Action> = None;
    let mut editing = false;
    let mut package: Option<String> = None;
    for (n, v) in &p.opts {
        match n.as_str() {
            "i" | "info" => {
                show = Some('i');
                editing = false;
            }
            "I" | "info-installed" => {
                show = Some('I');
                editing = false;
            }
            "a" | "active" => {
                show = Some('a');
                editing = false;
            }
            "E" | "enable" => {
                action = Some(Action::Add);
                editing = true;
            }
            "D" | "disable" => {
                action = Some(Action::Remove);
                editing = true;
            }
            "R" | "remove" | "P" | "prune" => {
                action = Some(Action::Prune);
                editing = true;
            }
            "p" | "package" => {
                package = v.clone();
                editing = true;
            }
            _ => {}
        }
    }
    if editing {
        return edit(
            c,
            &p,
            package.as_deref(),
            action.unwrap_or(Action::Add),
            out,
            err,
        );
    }
    let Some(mode) = show else {
        return fail(err, "give -i, -I or -a");
    };
    let (global, local) = match (p.has(&["g", "global"]), p.has(&["l", "local"])) {
        (true, false) => (true, false),
        (false, true) => (false, true),
        _ => (true, true),
    };
    let world = World::load(c);
    let r = match mode {
        'a' => active(&world, &p.pos, c.output, out),
        _ => {
            let db = if mode == 'I' {
                ReadDb::open(c).ok()
            } else {
                None
            };
            let form = Form {
                wanted: &p.pos,
                global,
                local,
                db: db.as_ref(),
                json: c.output == Output::Json,
            };
            describe(&world, &form, out)
        }
    };
    match r {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "euse: {msg}");
    crate::EXIT_ERROR
}

fn warn(err: &mut dyn Write, msg: &str) {
    let _ = writeln!(err, "euse: {msg}");
}

/// What an editing form does: enable, disable, or prune the flags.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Add,
    Remove,
    Prune,
}

impl Action {
    fn verb(self) -> &'static str {
        match self {
            Action::Add => "enable",
            Action::Remove => "disable",
            Action::Prune => "prune",
        }
    }
}

/// The flag a word names and what to do with it. A `-flag` word (given after
/// `--`) asks for the flag to be off, so enabling it records the negative.
fn signed_flag(word: &str, action: Action) -> (String, Action) {
    match word.strip_prefix('-') {
        Some(flag) if action == Action::Add => (flag.to_string(), Action::Remove),
        Some(flag) => (flag.to_string(), action),
        None => (word.to_string(), action),
    }
}

/// The `-E`/`-D`/`-R`/`-P` forms, with or without `-p package`.
#[allow(clippy::too_many_arguments)]
fn edit(
    c: &Common,
    p: &args::Parsed,
    package: Option<&str>,
    action: Action,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let pretend = p.has(&["pretend"]);
    let json = c.output == Output::Json;
    if p.pos.is_empty() && !matches!(action, Action::Prune) {
        // The original asks whether to change every known flag; this tool
        // never prompts, so bare `-E`/`-D` is an error instead.
        return fail(err, "give the flags to change; this tool never prompts");
    }
    let world = World::load(c);
    let r = match package {
        Some(pkg) => edit_package(c, &world, pkg, action, &p.pos, pretend, json, out, err),
        None => edit_global(c, &world, action, &p.pos, pretend, json, out, err),
    };
    match r {
        Ok(()) => 0,
        Err(e) => fail(err, &e),
    }
}

/// Whether `flag` is described anywhere (global or local descriptions).
fn known_flag(world: &World, flag: &str) -> bool {
    world.descs.contains_key(flag) || world.locals.iter().any(|l| l.flag == *flag)
}

/// `tokens` without any mention of `flag`, in either sign.
fn drop_flag(tokens: &mut Vec<String>, flag: &str) {
    let neg = format!("-{flag}");
    tokens.retain(|t| *t != flag && *t != neg);
}

/// The `make.conf` files to read and write: the file itself, or every file
/// of the directory, in lexical order (the order the original sources them).
fn make_conf_files(base: &Path) -> Result<Vec<PathBuf>, String> {
    portage_util::recursive_config_files(base).map_err(|e| format!("{}: {e}", base.display()))
}

/// The `USE` tokens of the `make.conf` files, in file order.
fn read_use_tokens(files: &[PathBuf]) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    for f in files {
        let text = fs::read_to_string(f).map_err(|e| format!("{}: {e}", f.display()))?;
        tokens.extend(use_tokens_in(&text));
    }
    Ok(tokens)
}

/// Every `USE` assignment of `text`, as byte spans (a quoted value may run
/// over several lines). The span covers the assignment only, not the
/// `export ` prefix, the trailing comment, or the end of line.
fn use_spans(text: &str) -> Vec<(usize, usize, String)> {
    let mut spans = Vec::new();
    let mut off = 0;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let rest = match t.strip_prefix("export ") {
            Some(r) => r.trim_start(),
            None => t,
        };
        let Some(value) = rest.strip_prefix("USE=") else {
            off += line.len();
            continue;
        };
        // The span starts at the line, so replacing it also replaces the
        // `export ` prefix (re-emitted from `prefix`); the value starts after.
        let start = off;
        let vstart = off + (line.len() - rest.len()) + "USE=".len();
        let end = match value.chars().next() {
            Some(q @ ('"' | '\'')) => match text[vstart + 1..].find(q) {
                Some(k) => vstart + 1 + k + 1,
                // Unterminated: the original keeps reading to the end.
                None => text.len(),
            },
            // Unquoted: to the end of the line; comments are cut later.
            _ => vstart + value.trim_end_matches(['\n', '\r']).len(),
        };
        let prefix: String = line[..line.len() - rest.len()].to_string();
        spans.push((start, end.min(text.len()), prefix));
        off += line.len();
    }
    spans
}

/// The `USE` tokens of one `make.conf` text: continuations joined, comments
/// cut, every assignment in order.
fn use_tokens_in(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for (start, end, prefix) in use_spans(text) {
        let vstart = start + prefix.len() + "USE=".len();
        let mut body = text[vstart..end].to_string();
        // A shell `\<newline>` is one logical line.
        body = body.replace("\\\r\n", "").replace("\\\n", "");
        let body = body.trim();
        let inner = match body.chars().next() {
            Some(q @ ('"' | '\'')) => {
                let rest = &body[q.len_utf8()..];
                match rest.find(q) {
                    Some(k) => &rest[..k],
                    None => rest,
                }
            }
            _ => cut_comment(body),
        };
        tokens.extend(inner.split_whitespace().map(str::to_string));
    }
    tokens
}

/// `text` up to the first `#` that starts a comment (at the start or after
/// white space; a `#` inside a word is kept).
fn cut_comment(text: &str) -> &str {
    let mut cut = text.len();
    for (i, _) in text.match_indices('#') {
        if i == 0 || text[..i].ends_with(char::is_whitespace) {
            cut = i;
            break;
        }
    }
    text[..cut].trim_end()
}

/// `USE="..."`, wrapped past 70 columns the way the original wraps it: the
/// run-on lines end in ` \` and the next line starts indented.
fn render_use(tokens: &[String]) -> String {
    let mut out = String::from("USE=\"");
    let mut col = "USE=\"".len();
    for (i, t) in tokens.iter().enumerate() {
        if i > 0 {
            if col + 1 + t.len() + 1 > 70 {
                out.push_str(" \\\n     ");
                col = 5;
            } else {
                out.push(' ');
                col += 1;
            }
        }
        out.push_str(t);
        col += t.len();
    }
    out.push('"');
    out
}

/// `text` with every `USE` assignment replaced by `line` (each keeps its own
/// `export ` prefix), or `line` appended when there is none.
fn replace_use_blocks(text: &str, line: &str) -> String {
    let spans = use_spans(text);
    if spans.is_empty() {
        let mut out = text.to_string();
        if !text.is_empty() && !text.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(line);
        out.push('\n');
        return out;
    }
    let mut out = String::new();
    let mut prev = 0;
    for (start, end, prefix) in spans {
        out.push_str(&text[prev..start]);
        out.push_str(&prefix);
        out.push_str(line);
        prev = end;
        // Skip to the end of the line the span ends on.
        if let Some(nl) = text[prev..].find('\n') {
            prev += nl + 1;
            if !out.ends_with('\n') {
                out.push('\n');
            }
        }
    }
    out.push_str(&text[prev..]);
    out
}

/// Where `path` will be written, refusing anything that resolves outside
/// `root`: an existing file is written where it really is (so an in-root
/// link stays a link), a missing one below its nearest existing ancestor,
/// so `create_dir_all` cannot follow a link out of the root. Every ancestor
/// that exists must canonicalize inside the root: a dangling link is refused
/// too, before anything is created.
// Portage: the shape of `mirrorselect.rs` `resolve_inside`, hardened so a
// dangling intermediate link cannot smuggle `create_dir_all` outside.
fn resolve_inside(root: &Path, path: &Path) -> Result<PathBuf, String> {
    let base = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    let mut cur = path;
    loop {
        match fs::symlink_metadata(cur) {
            Ok(_) => {
                let real = fs::canonicalize(cur).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        format!("{}: a dangling link, refusing to write", cur.display())
                    } else {
                        format!("{}: {e}", cur.display())
                    }
                })?;
                if !real.starts_with(&base) {
                    return Err(format!(
                        "{}: a link that leaves the root ({}), refusing to write",
                        cur.display(),
                        real.display()
                    ));
                }
                if cur == path {
                    return Ok(real);
                }
                return Ok(path.to_path_buf());
            }
            Err(_) => match cur.parent() {
                Some(parent) if !parent.as_os_str().is_empty() => cur = parent,
                _ => {
                    return Err(format!(
                        "{}: cannot resolve inside the root, refusing to write",
                        path.display()
                    ));
                }
            },
        }
    }
}

/// Replaces `path` with `text`: a new temporary file next to it with the same
/// permissions, then one rename, so a reader sees the old or the new file.
/// `path` is resolved inside `root` first; missing parents are created below
/// the checked ancestor only.
fn atomic_write(root: &Path, path: &Path, text: &str) -> Result<(), String> {
    let target = resolve_inside(root, path)?;
    if let Some(dir) = target.parent()
        && !dir.as_os_str().is_empty()
    {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    name.push(".euse-tmp");
    let tmp = target.with_file_name(name);
    let _ = fs::remove_file(&tmp);
    let done = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| match fs::metadata(&target) {
            Ok(m) => fs::set_permissions(&tmp, m.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| fs::rename(&tmp, &target));
    done.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", target.display())
    })?;
    crate::events::file_changed(&target);
    Ok(())
}

/// One edited flag, for `--json`: `{"action": "enable", "flag": "nls",
/// "file": "...", "package": null, "pretend": "false"}`.
fn edit_json(
    action: Action,
    flag: &str,
    file: &str,
    package: Option<&str>,
    pretend: bool,
) -> String {
    json::object(&[
        ("action", json::string(action.verb())),
        ("flag", json::string(flag)),
        ("file", json::string(file)),
        ("package", package.map_or("null".to_string(), json::string)),
        ("pretend", pretend.to_string()),
    ])
}

/// The global `-E`/`-D`/`-R`/`-P` forms: they rewrite the `USE` setting of
/// `make.conf` (the file) or of the last file under `make.conf/` that sets
/// `USE` (a new `euse` file when none does).
#[allow(clippy::too_many_arguments)]
fn edit_global(
    c: &Common,
    world: &World,
    action: Action,
    flags: &[String],
    pretend: bool,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let base = c.root.join("etc/portage/make.conf");
    if fs::symlink_metadata(&base).is_err() {
        return Err(format!("{}: make.conf does not exist", base.display()));
    }
    let is_dir = base.is_dir();
    let files = make_conf_files(&base)?;
    let mut work = read_use_tokens(&files)?;
    let mut plan: Vec<(String, Action)> = Vec::new();
    for word in flags {
        let (flag, action) = signed_flag(word, action);
        let flag = &flag;
        match action {
            Action::Add | Action::Remove => {
                if !known_flag(world, flag) {
                    return Err(format!(
                        "USE flag {flag:?} is not defined in use.desc and should not be added"
                    ));
                }
                if world.settings.status(flag).masked {
                    return Err(format!(
                        "USE flag {flag:?} is masked and should not be added"
                    ));
                }
            }
            Action::Prune => {}
        }
        let signed = match action {
            Action::Add => flag.clone(),
            Action::Remove => format!("-{flag}"),
            Action::Prune => String::new(),
        };
        match action {
            Action::Add if work.contains(flag) || work.contains(&format!("+{flag}")) => {
                warn(
                    err,
                    &format!("USE flag {flag:?} is already enabled globally"),
                );
            }
            Action::Remove if work.contains(&signed) => {
                warn(
                    err,
                    &format!("USE flag {flag:?} is already disabled globally"),
                );
            }
            Action::Prune if !work.iter().any(|t| *t == *flag || *t == format!("-{flag}")) => {
                warn(err, &format!("USE flag {flag:?} is not set globally"));
            }
            Action::Prune => {
                drop_flag(&mut work, flag);
                plan.push((flag.clone(), action));
            }
            _ => {
                drop_flag(&mut work, flag);
                work.push(signed.clone());
                plan.push((flag.clone(), action));
            }
        }
    }
    if plan.is_empty() {
        return Ok(());
    }
    // Pruning a directory must scrub every file: a merged rewrite of one
    // file cannot unset a flag an earlier file still sets.
    if is_dir && matches!(action, Action::Prune) {
        let names: Vec<String> = plan.into_iter().map(|(flag, _)| flag).collect();
        return prune_dir(c, &files, &names, pretend, json, out, err);
    }
    let line = render_use(&work);
    let target = if !is_dir {
        base.clone()
    } else {
        files
            .iter()
            .rev()
            .find(|f| {
                fs::read_to_string(f)
                    .map(|t| !use_spans(&t).is_empty())
                    .unwrap_or(false)
            })
            .cloned()
            .unwrap_or_else(|| base.join("euse"))
    };
    let target_display = target.display().to_string();
    if json {
        for (flag, action) in &plan {
            let _ = writeln!(
                out,
                "{}",
                edit_json(*action, flag, &target_display, None, pretend)
            );
        }
    } else if pretend {
        let _ = writeln!(out, "would write {target_display}: {line}");
    }
    if pretend {
        return Ok(());
    }
    if !json {
        for (flag, action) in &plan {
            match action {
                Action::Add => warn(err, &format!("Adding flag {flag:?} to make.conf")),
                Action::Remove => warn(err, &format!("Removing flag {flag:?} from make.conf")),
                Action::Prune => warn(err, &format!("Removing flag {flag:?} from make.conf")),
            }
        }
    }
    // Portage: config.py `getconfig` over `_recursive_file_list`
    // (make.conf file-or-dir), sourced as shell.
    let old = if target.exists() {
        fs::read_to_string(&target).map_err(|e| format!("{}: {e}", target.display()))?
    } else {
        String::new()
    };
    let new = replace_use_blocks(&old, &line);
    atomic_write(&c.root, &target, &new)?;
    if !json {
        let _ = writeln!(out, "{target_display} was modified");
    }
    Ok(())
}

/// Prunes the planned flags from every file of a `make.conf/` directory:
/// each file that mentions one is rewritten with those tokens dropped.
#[allow(clippy::too_many_arguments)]
fn prune_dir(
    c: &Common,
    files: &[PathBuf],
    plan: &[String],
    pretend: bool,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    for file in files {
        let text = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        let mut tokens = use_tokens_in(&text);
        let before = tokens.clone();
        for flag in plan {
            drop_flag(&mut tokens, flag);
        }
        if tokens == before {
            continue;
        }
        // Only the flags this file really sets are reported for it.
        let present: Vec<&String> = plan
            .iter()
            .filter(|flag| {
                before
                    .iter()
                    .any(|t| t == *flag || *t == format!("-{}", flag))
            })
            .collect();
        let display = file.display().to_string();
        let line = render_use(&tokens);
        if json {
            for flag in &present {
                let _ = writeln!(
                    out,
                    "{}",
                    edit_json(Action::Prune, flag, &display, None, pretend)
                );
            }
        } else if pretend {
            let _ = writeln!(out, "would write {display}: {line}");
        }
        if pretend {
            continue;
        }
        if !json {
            for flag in &present {
                warn(err, &format!("Removing flag {flag:?} from make.conf"));
            }
        }
        let new = replace_use_blocks(&text, &line);
        atomic_write(&c.root, file, &new)?;
        if !json {
            let _ = writeln!(out, "{display} was modified");
        }
    }
    Ok(())
}

/// Whether the first whitespace-separated token of a `package.use` line
/// addresses `pkg` (`cat/pn`, optionally with an operator, version or slot):
/// like `split_package`, a `-` suffix only counts when a version follows it,
/// so `app-misc/foo-bar` is another package, not a version of `app-misc/foo`.
fn atom_covers_pkg(token: &str, pkg: &str) -> bool {
    let t = token.trim_start_matches(['=', '<', '>', '~']);
    let t = t.split(':').next().unwrap_or(t);
    if t == pkg {
        return true;
    }
    t.strip_prefix(&format!("{pkg}-"))
        .is_some_and(|rest| rest.starts_with(|ch: char| ch.is_ascii_digit()))
}

/// The `-E`/`-D`/`-R`/`-P -p package` forms: they edit `package.use` (the
/// file) or the `pn` file under `package.use/`, creating it when needed.
#[allow(clippy::too_many_arguments)]
fn edit_package(
    c: &Common,
    world: &World,
    package: &str,
    action: Action,
    flags: &[String],
    pretend: bool,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let (pkg, has_version, leading_op) = split_package(package)?;
    if !world.tree.ebuilds().iter().any(|e| e.cp() == pkg) {
        return Err(format!("Package {package:?} does not exist"));
    }
    if has_version && !leading_op {
        return Err("Invalid package atom. Did you forget the leading '='?".to_string());
    }
    if !has_version && leading_op {
        return Err("Invalid package atom. Did you forget the version?".to_string());
    }
    let pu = c.root.join("etc/portage/package.use");
    let is_dir = pu.is_dir();
    let pn = pkg.rsplit('/').next().unwrap_or(pkg.as_str());
    for word in flags {
        let (flag, action) = signed_flag(word, action);
        let flag = &flag;
        if !known_flag(world, flag) {
            warn(err, &format!("USE flag {flag:?} does not exist"));
            continue;
        }
        if !world.tree.ebuilds().iter().any(|e| {
            e.cp() == pkg
                && iuse_flags(e.metadata().get("IUSE").map_or("", String::as_str))
                    .iter()
                    .any(|(f, _)| f == flag)
        }) {
            warn(err, &format!("USE flag {flag:?} is not used by {package}"));
        }
        let active = world
            .settings
            .package_flag(flag, &pkg)
            .unwrap_or_else(|| world.settings.status(flag).active());
        let signed = match action {
            Action::Add => {
                if active {
                    warn(
                        err,
                        &format!("USE flag {flag:?} is already enabled for {package}"),
                    );
                }
                flag.clone()
            }
            Action::Remove => {
                if !active {
                    warn(
                        err,
                        &format!("USE flag {flag:?} is already disabled for {package}"),
                    );
                }
                format!("-{flag}")
            }
            Action::Prune => {
                if active {
                    flag.clone()
                } else {
                    format!("-{flag}")
                }
            }
        };
        if json {
            let target_display = package_target(&pu, is_dir, pn).display().to_string();
            let _ = writeln!(
                out,
                "{}",
                edit_json(action, flag, &target_display, Some(package), pretend)
            );
            if pretend {
                continue;
            }
        } else if pretend {
            let _ = writeln!(out, "would set {package}[{signed}] in package.use");
            continue;
        }
        // Portage: util/__init__.py `grabdict` over the package.use
        // file or every file of the directory.
        if is_dir {
            edit_package_file(
                c,
                &package_target(&pu, true, pn),
                package,
                &pkg,
                flag,
                &signed,
                action,
                json,
                out,
                err,
            )?;
        } else {
            edit_package_file(c, &pu, package, &pkg, flag, &signed, action, json, out, err)?;
        }
        if is_dir {
            clean_package_use(&c.root, &pu);
        }
    }
    Ok(())
}

/// The `package.use` file one edit writes: the `pn` file for a directory.
fn package_target(pu: &Path, is_dir: bool, pn: &str) -> PathBuf {
    if is_dir {
        pu.join(pn)
    } else {
        pu.to_path_buf()
    }
}

/// Splits `-p` atoms like `=cat/pn-1.2` into the `cat/pn` package, whether a
/// version was given, and whether an operator leads it.
fn split_package(package: &str) -> Result<(String, bool, bool), String> {
    let t = package.trim_start_matches(['=', '<', '>', '~']);
    let leading_op = t.len() != package.len();
    let t = t.split(':').next().unwrap_or(t);
    let (cat, rest) = t
        .split_once('/')
        .ok_or_else(|| format!("Package {package:?} does not exist"))?;
    if cat.is_empty() {
        return Err(format!("Package {package:?} does not exist"));
    }
    // The version starts at the first `-` followed by a digit.
    let mut pn = rest;
    let mut has_version = false;
    for (i, _) in rest.match_indices('-') {
        if rest[i + 1..].starts_with(|ch: char| ch.is_ascii_digit()) {
            pn = &rest[..i];
            has_version = true;
            break;
        }
    }
    if pn.is_empty() {
        return Err(format!("Package {package:?} does not exist"));
    }
    Ok((format!("{cat}/{pn}"), has_version, leading_op))
}

/// Adds (`-E`/`-D`) or scrubs (`-R`/`-P`) one flag in one `package.use`
/// file, keeping comments and blank lines. `package` is the atom as given,
/// `pkg` the bare `cat/pn`, `signed` the flag with the wanted sign.
#[allow(clippy::too_many_arguments)]
fn edit_package_file(
    c: &Common,
    target: &Path,
    package: &str,
    pkg: &str,
    flag: &str,
    signed: &str,
    action: Action,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let old = match fs::read_to_string(target) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", target.display())),
    };
    let neg = format!("-{flag}");
    let mut lines: Vec<String> = Vec::new();
    let mut matched = false;
    for line in old.lines() {
        let (code, comment) = split_comment(line);
        let mut toks: Vec<String> = code.split_whitespace().map(str::to_string).collect();
        if toks.is_empty() {
            lines.push(line.to_string());
            continue;
        }
        let hit = if matches!(action, Action::Prune) {
            atom_covers_pkg(&toks[0], pkg) && toks[1..].iter().any(|t| *t == flag || *t == neg)
        } else {
            toks[0] == package
        };
        if !hit {
            lines.push(line.to_string());
            continue;
        }
        matched = true;
        toks.retain(|t| *t != flag && *t != neg);
        if matches!(action, Action::Prune) {
            if toks.len() <= 1 {
                continue;
            }
        } else {
            toks.push(signed.to_string());
        }
        let mut rebuilt = toks.join(" ");
        if !comment.is_empty() {
            rebuilt.push_str("  ");
            rebuilt.push_str(comment);
        }
        lines.push(rebuilt);
    }
    if !matched {
        if matches!(action, Action::Prune) {
            warn(
                err,
                &format!("{flag:?} is not defined for package {package:?}"),
            );
            return Ok(());
        }
        lines.push(format!("{package} {signed}"));
    }
    let mut new = lines.join("\n");
    if !new.is_empty() {
        new.push('\n');
    }
    let fresh = old.is_empty() && !target.exists();
    atomic_write(&c.root, target, &new)?;
    if json {
        return Ok(());
    }
    if fresh {
        let _ = writeln!(
            out,
            "Adding {package:?}[{signed}] use flag to new file {:?}",
            target.display().to_string()
        );
    } else if matches!(action, Action::Prune) {
        let _ = writeln!(
            out,
            "Removing {package:?}[{signed}] use flag in {:?}",
            target.display().to_string()
        );
    } else {
        let _ = writeln!(
            out,
            "Adding {package:?}[{signed}] use flag in {:?}",
            target.display().to_string()
        );
    }
    Ok(())
}

/// Splits a `package.use` line into the code and the `#` comment (kept whole).
fn split_comment(line: &str) -> (&str, &str) {
    match line.find('#') {
        Some(i) => (line[..i].trim_end(), line[i..].trim_end()),
        None => (line, ""),
    }
}

/// Removes the emptied files of a `package.use` directory: any file left with
/// only blank lines goes, through `resolve_inside`, so a link that escapes
/// the root is left alone.
fn clean_package_use(root: &Path, dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        let empty = fs::read_to_string(&p)
            .map(|t| t.trim().is_empty())
            .unwrap_or(false);
        if !empty {
            continue;
        }
        if resolve_inside(root, &p).is_err() {
            continue;
        }
        let _ = fs::remove_file(&p);
    }
}

/// Everything the forms read.
struct World {
    tree: Tree,
    descs: std::collections::BTreeMap<String, String>,
    locals: Vec<LocalDesc>,
    settings: Settings,
}

impl World {
    fn load(c: &Common) -> World {
        let rs = repos(&c.root);
        let tree = Tree::open(&c.root).unwrap_or_else(|_| Tree::of(Vec::new()));
        let cps: BTreeSet<String> = tree.ebuilds().iter().map(|e| e.cp()).collect();
        World {
            descs: global_descs(&rs),
            locals: local_descs(&rs, &cps),
            settings: Settings::load(&c.root),
            tree,
        }
    }
}

/// Whether `flag` is wanted by `wanted` (everything when empty).
fn wanted_flag(wanted: &[String], flag: &str) -> bool {
    wanted.is_empty() || wanted.iter().any(|w| w == flag)
}

/// What a `-i` / `-I` run was asked for.
struct Form<'a> {
    wanted: &'a [String],
    global: bool,
    local: bool,
    /// The installed database, for `-I`.
    db: Option<&'a ReadDb>,
    json: bool,
}

/// The `-i` and `-I` forms: global block, then local block.
fn describe(w: &World, f: &Form, out: &mut dyn Write) -> Result<bool, String> {
    let (wanted, global, local, db, json) = (f.wanted, f.global, f.local, f.db, f.json);
    let search = if wanted.is_empty() {
        "*".to_string()
    } else {
        wanted.join(" ")
    };
    let mut any = false;
    let mut first = true;
    for scope in ["global", "local"] {
        if (scope == "global" && !global) || (scope == "local" && !local) {
            continue;
        }
        if !json {
            if !first {
                let _ = writeln!(out);
            }
            let _ = writeln!(out, "{scope} use flags (searching: {search})");
            let _ = writeln!(out, "{STARS}");
        }
        first = false;
        let found = if scope == "global" {
            global_block(w, wanted, db, json, out)?
        } else {
            local_block(w, wanted, db, json, out)?
        };
        if !found && !json {
            let _ = writeln!(out, "no matching entries found");
        }
        any |= found;
    }
    Ok(any)
}

/// The installed packages whose recorded `IUSE` has `flag`, as `cpv`, sorted.
fn installed_with(db: &ReadDb, flag: &str) -> Result<Vec<String>, String> {
    let mut v = Vec::new();
    for k in db.entries()? {
        let iuse = db.field(&k, "IUSE").unwrap_or_default();
        if iuse_flags(&iuse).iter().any(|(f, _)| f == flag) {
            v.push(format!("{}/{}", k.category, k.pf));
        }
    }
    v.sort();
    Ok(v)
}

fn global_block(
    w: &World,
    wanted: &[String],
    db: Option<&ReadDb>,
    json: bool,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let mut found = false;
    for (flag, desc) in &w.descs {
        if !wanted_flag(wanted, flag) {
            continue;
        }
        found = true;
        let st = w.settings.status(flag);
        if json {
            let line = json::object(&[
                ("scope", json::string("global")),
                ("flag", json::string(flag)),
                ("status", json::string(&st.render())),
                ("description", json::string(desc)),
            ]);
            let _ = writeln!(out, "{line}");
        } else {
            let _ = writeln!(out, "{} {flag} - {desc}", st.render());
        }
        if let Some(db) = db {
            let pk = installed_with(db, flag)?;
            if !json {
                let _ = writeln!(out, "\nInstalled packages matching this USE flag: ");
                if pk.is_empty() {
                    let _ = writeln!(out, "none");
                } else {
                    for p in pk {
                        let _ = writeln!(out, "{p}");
                    }
                }
            }
        }
    }
    Ok(found)
}

fn local_block(
    w: &World,
    wanted: &[String],
    db: Option<&ReadDb>,
    json: bool,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let ebuilds = w.tree.ebuilds();
    let mut found = false;
    // The flag-major order of the original: by wanted flag, then package.
    let mut flags: Vec<String> = if wanted.is_empty() {
        let s: BTreeSet<_> = w.locals.iter().map(|l| l.flag.clone()).collect();
        s.into_iter().collect()
    } else {
        wanted.to_vec()
    };
    flags.dedup();
    for flag in &flags {
        let st = w.settings.status(flag);
        for l in w.locals.iter().filter(|l| &l.flag == flag) {
            let versions: Vec<_> = ebuilds.iter().filter(|e| e.cp() == l.cp).collect();
            if let Some(db) = db {
                // With -I only packages that are installed count.
                let mut installed = false;
                for k in db.entries()? {
                    installed |= format!("{}/{}", k.category, strip_version(&k.pf)) == l.cp;
                }
                if !installed {
                    continue;
                }
                found = true;
                if !json {
                    let _ = writeln!(out, "{} {flag} ({}):\n{}\n", st.render(), l.cp, l.desc);
                }
                continue;
            }
            found = true;
            let (cat, pn) = l.cp.split_once('/').unwrap_or(("", &l.cp));
            let mut rows = Vec::new();
            let mut active = st.active();
            let _ = &mut active;
            for e in &versions {
                let md = e.metadata();
                let slot = md.get("SLOT").cloned().unwrap_or_default();
                let default = iuse_flags(md.get("IUSE").map_or("", String::as_str))
                    .into_iter()
                    .find(|(f, _)| f == flag)
                    .map(|(_, d)| d);
                let pkg = PkgRef {
                    cat,
                    pn,
                    pv: &e.pv,
                    slot: &slot,
                    repo: &e.repo,
                    iuse: md.get("IUSE").map_or("", String::as_str),
                    keywords: md.get("KEYWORDS").map_or("", String::as_str),
                    eapi: md.get("EAPI").map_or("", String::as_str),
                    masked_use: md.get("MASKED_USE").map_or("", String::as_str),
                    restrict: md.get("RESTRICT").map_or("", String::as_str),
                    properties: md.get("PROPERTIES").map_or("", String::as_str),
                };
                let pu = w.settings.package_use(flag, pkg);
                rows.push((e.pv.clone(), e.repo.clone(), slot, default, pu));
            }
            if json {
                let vs: Vec<String> = rows
                    .iter()
                    .map(|(pv, repo, slot, d, pu)| {
                        json::object(&[
                            ("version", json::string(pv)),
                            ("repo", json::string(repo)),
                            ("slot", json::string(slot)),
                            ("in_iuse", d.is_some().to_string()),
                            ("package_use", opt_bool(*pu)),
                        ])
                    })
                    .collect();
                let line = json::object(&[
                    ("scope", json::string("local")),
                    ("flag", json::string(flag)),
                    ("status", json::string(&st.render())),
                    ("package", json::string(&l.cp)),
                    ("description", json::string(&l.desc)),
                    ("versions", json::array(&vs)),
                ]);
                let _ = writeln!(out, "{line}");
                continue;
            }
            let _ = writeln!(out, "{} {flag}", st.render());
            for line in wrap(&format!("{}: {}", l.cp, l.desc), 70) {
                let _ = writeln!(out, "    {line}");
            }
            for (pv, repo, slot, d, pu) in &rows {
                let slot = if slot.is_empty() || slot == "0" {
                    String::new()
                } else {
                    format!("({slot}) ")
                };
                match d {
                    // Not in this version's IUSE: no state to show.
                    None if pu.is_none() => {
                        let _ = writeln!(out, "              {slot}{pv} [{repo}]");
                    }
                    _ => {
                        let (sign, p, b) = local_state(st.active(), *pu, d.flatten());
                        let _ = writeln!(out, "        [{sign}{p}{b}] {slot}{pv} [{repo}]");
                    }
                }
            }
            let _ = writeln!(out);
        }
    }
    Ok(found)
}

/// The `[A P B]` characters of one version: the result (starting from the
/// global setting), what `package.use` says, what the ebuild's IUSE default says.
fn local_state(global: bool, pu: Option<bool>, default: Option<bool>) -> (char, char, char) {
    let col = |v: Option<bool>, c: char| match v {
        Some(true) => c,
        Some(false) => c.to_ascii_lowercase(),
        None => ' ',
    };
    let mut sign = if global { '+' } else { '-' };
    for v in [pu, default] {
        match v {
            Some(true) => sign = '+',
            Some(false) => {
                sign = '-';
                break;
            }
            None => {}
        }
    }
    (sign, col(pu, 'P'), col(default, 'B'))
}

fn opt_bool(v: Option<bool>) -> String {
    v.map_or("null".to_string(), |b| b.to_string())
}

/// `name` of `name-1.2-r1`.
fn strip_version(pf: &str) -> String {
    super::atom_split::split_pnv(pf).map_or(pf.to_string(), |(n, _, _)| n.to_string())
}

/// Breaks `s` at spaces into lines of at most `width` characters.
fn wrap(s: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in s.split_whitespace() {
        if !cur.is_empty() && cur.len() + 1 + word.len() > width {
            lines.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(word);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// The `-a` form: the flags that are on, or the given ones, with their origin.
fn active(
    w: &World,
    wanted: &[String],
    output: Output,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let mut names = w.settings.known_flags();
    names.extend(wanted.iter().cloned());
    let mut any = false;
    for flag in names {
        let st = w.settings.status(&flag);
        let show = st.active() && wanted_flag(wanted, &flag);
        if !show {
            continue;
        }
        any = true;
        if output == Output::Json {
            let line = json::object(&[
                ("flag", json::string(&flag)),
                ("active", st.active().to_string()),
                ("status", json::string(&st.render())),
            ]);
            let _ = writeln!(out, "{line}");
        } else {
            let _ = writeln!(out, "{flag:<19} {}", st.render());
        }
    }
    Ok(any)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn use_tokens_skip_comments_and_join_lines() {
        let text = "# c\nUSE=\"ssl -nls\" # trailing\nexport USE='a \\\n b'\nUSE=plain # x\n";
        assert_eq!(use_tokens_in(text), vec!["ssl", "-nls", "a", "b", "plain"]);
    }

    #[test]
    fn use_blocks_are_all_replaced_or_appended() {
        let line = "USE=\"x\"";
        assert_eq!(replace_use_blocks("", line), "USE=\"x\"\n");
        assert_eq!(replace_use_blocks("A=1", line), "A=1\nUSE=\"x\"\n");
        assert_eq!(
            replace_use_blocks("A=1\nUSE=\"old # c\"\n# end\n", line),
            "A=1\nUSE=\"x\"\n# end\n"
        );
        // Every block goes (the merged value is already complete).
        assert_eq!(
            replace_use_blocks("USE=\"a\"\nUSE=\"b\"\n", line),
            "USE=\"x\"\nUSE=\"x\"\n"
        );
        // Multiline values and `export ` survive as lines.
        assert_eq!(
            replace_use_blocks("export USE=\"a\nb\"\n", line),
            "export USE=\"x\"\n"
        );
    }

    #[test]
    fn use_renders_wrap_past_70_columns() {
        let toks: Vec<String> = vec!["a".repeat(60), "bbbbb".into(), "c".into()];
        let line = render_use(&toks);
        assert!(line.contains(" \\\n     "), "{line}");
        // ... and the wrapped value reads back identically.
        assert_eq!(use_tokens_in(&format!("{line}\n")), toks);
    }

    #[test]
    fn package_atoms_cover_their_versions() {
        assert!(atom_covers_pkg("app-misc/foo", "app-misc/foo"));
        assert!(atom_covers_pkg("=app-misc/foo-1.2", "app-misc/foo"));
        assert!(atom_covers_pkg(">=app-misc/foo-1:0", "app-misc/foo"));
        assert!(!atom_covers_pkg("app-misc/foobar", "app-misc/foo"));
        // `foo-bar` is another package, not a version of `foo` (#874 I3).
        assert!(!atom_covers_pkg("app-misc/foo-bar", "app-misc/foo"));
        assert!(!atom_covers_pkg(">=app-misc/foo-bar-1", "app-misc/foo"));
        assert!(!atom_covers_pkg("other/foo", "app-misc/foo"));
    }

    #[test]
    fn package_atoms_split() {
        assert_eq!(
            split_package("app-misc/foo"),
            Ok(("app-misc/foo".into(), false, false))
        );
        assert_eq!(
            split_package("=app-misc/foo-1.2"),
            Ok(("app-misc/foo".into(), true, true))
        );
        assert!(split_package("foo").is_err());
    }

    #[test]
    fn local_state_starts_from_the_global_setting() {
        assert_eq!(local_state(true, None, None), ('+', ' ', ' '));
        assert_eq!(local_state(true, None, Some(false)), ('-', ' ', 'b'));
        assert_eq!(local_state(false, Some(true), Some(true)), ('+', 'P', 'B'));
        assert_eq!(local_state(true, Some(false), Some(true)), ('-', 'p', 'B'));
    }

    #[test]
    fn wrap_breaks_at_spaces() {
        assert_eq!(wrap("aa bb cc", 5), vec!["aa bb", "cc"]);
    }

    /// The edit forms and the profile reader walk `make.conf/` with the
    /// same `_recursive_file_list`: same names, same order.
    #[test]
    fn make_conf_files_agrees_with_the_shared_recursive_walk() {
        let base = tmp_root("conf-files-agree");
        let dir = base.join("make.conf");
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        for name in ["10-b", "00-a", "00-a~", ".hidden", "nested/50-c"] {
            std::fs::write(dir.join(name), "X=1\n").unwrap();
        }
        std::fs::create_dir_all(dir.join("CVS")).unwrap();
        std::fs::write(dir.join("CVS/60-d"), "X=1\n").unwrap();
        let ours = make_conf_files(&dir).unwrap();
        let shared = portage_util::recursive_config_files(&dir).unwrap();
        assert!(!ours.is_empty());
        assert_eq!(ours, shared);
    }

    #[test]
    fn wanted_empty_means_all() {
        assert!(wanted_flag(&[], "x"));
        assert!(!wanted_flag(&["y".to_string()], "x"));
    }

    /// A scratch root unique to this test (the `tests/` helper is not linked
    /// into unit tests). The guard removes it, including on panic.
    fn tmp_root(name: &str) -> portage_util::TempDir {
        portage_util::TempDir::new(&format!("sestante-euse-{name}"))
    }

    #[test]
    fn resolve_runs_before_any_mkdir() {
        // `etc` links outside with the leaf directory missing: resolving must
        // fail before `create_dir_all` follows the link and creates it.
        let base = tmp_root("i1-order");
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("etc")).unwrap();
        let target = root.join("etc/portage/make.conf");
        assert!(atomic_write(&root, &target, "USE=\"nls\"\n").is_err());
        assert!(
            !outside.join("portage").exists(),
            "create_dir_all must run after resolve_inside"
        );
    }

    #[test]
    fn resolve_refuses_a_parent_link_outside() {
        let base = tmp_root("i1-parent");
        let root = base.join("root");
        let outside = base.join("outside");
        std::fs::create_dir_all(&outside).unwrap();
        let portage = root.join("etc/portage");
        std::fs::create_dir_all(&portage).unwrap();
        std::os::unix::fs::symlink(&outside, portage.join("mc-link")).unwrap();
        let target = portage.join("mc-link/euse");
        assert!(atomic_write(&root, &target, "USE=\"nls\"\n").is_err());
        assert!(!outside.join("euse").exists());
        assert!(!outside.join("euse.euse-tmp").exists());
    }

    #[test]
    fn resolve_writes_through_an_in_root_link() {
        let base = tmp_root("i2-link");
        let root = base.join("root");
        let portage = root.join("etc/portage");
        std::fs::create_dir_all(&portage).unwrap();
        let real = portage.join("make.conf.real");
        std::fs::write(&real, "USE=\"ssl\"\n").unwrap();
        std::os::unix::fs::symlink(&real, portage.join("make.conf")).unwrap();
        let target = portage.join("make.conf");
        atomic_write(&root, &target, "USE=\"ssl nls\"\n").unwrap();
        assert!(
            std::fs::symlink_metadata(&target).unwrap().is_symlink(),
            "the link must stay a link"
        );
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "USE=\"ssl nls\"\n");
    }
}
