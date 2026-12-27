//! `emaint`: check the package manager's own state files and, with `--fix`,
//! repair them. Done: `world`, `cleanresume`, `cleanconfmem`, `logs`, `merges`,
//! `binhost` and `sync`. `sync` is the one command without a check mode: it
//! writes at once, as Portage's does.

mod binhost;
mod jsonval;
mod logs;
mod merges;
mod sync;

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use jsonval::Value;

use super::args;
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: emaint [-c|--check] [-f|--fix] [-t DAYS] \
     world|cleanresume|cleanconfmem|logs|merges|binhost\n       \
     emaint sync [-a|--auto] [-A|--allrepos] [-r|--repo NAME]...\n\
     sync writes at once: it has no --check and no dry run.\n\
     the other commands only report unless --fix is given";
/// `-t DAYS` is the original's `--time`; `--clean-logs-older-than` is its long form here.
const DAYS: &[&str] = &["t", "time", "clean-logs-older-than"];
/// `-r NAME` is sync's repository selector and may be repeated.
const REPO: &[&str] = &["r", "repo"];
/// The flags that take a value.
const WITH_VALUE: &[&str] = &["t", "time", "clean-logs-older-than", "r", "repo"];
const KNOWN: &[&str] = &[
    "c",
    "check",
    "f",
    "fix",
    "h",
    "help",
    "t",
    "time",
    "clean-logs-older-than",
    "r",
    "repo",
    "A",
    "allrepos",
    "a",
    "auto",
];
/// Commands of the original that sestante does not do: portuale applies
/// package moves itself on every run, so a second renaming pass here would be
/// a second thing to keep merge-safe. `sync` was listed here as out of scope
/// until the owner lifted that for this applet; it runs a transport itself
/// now, and portuale still has no `--sync`.
const LATER: &[&str] = &["movebin", "moveinst"];

/// What `all` runs, in order.
const ALL: &[&str] = &[
    "binhost",
    "cleanconfmem",
    "cleanresume",
    "logs",
    "merges",
    "world",
];
const WORLD: &str = "var/lib/portage/world";
const MTIMEDB: &str = "var/cache/edb/mtimedb";
const CONFIG_MEMORY: &str = "var/lib/portage/config";
/// Sets that exist without a file of the user's.
const BUILTIN_SETS: &[&str] = &[
    "system",
    "world",
    "selected",
    "selected-packages",
    "profile",
    "installed",
    "preserved-rebuild",
    "module-rebuild",
    "live-rebuild",
    "golang-rebuild",
    "x11-module-rebuild",
    "security",
    "vulnerable",
    "downgrade",
    "rebuilt-binaries",
    "usersets",
];

/// One thing a command found.
struct Finding {
    command: &'static str,
    /// `stale` when a fix is possible, `note` when it is only reported.
    status: &'static str,
    item: String,
    why: &'static str,
}

/// Runs `emaint`; 0 when nothing is wrong or everything was fixed, 1 when
/// `--check` found problems, 2 for a usage error or a file that cannot be
/// read or written.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "emaint: {msg}");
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
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of emaint"));
    }
    if p.has(&["c", "check"]) && p.has(&["f", "fix"]) {
        return fail(err, "--check and --fix cannot be used together");
    }
    if p.pos.is_empty() {
        return fail(err, &format!("a command is needed\n{USAGE}"));
    }
    let fix = p.has(&["f", "fix"]);
    let wants_sync = p.pos.iter().any(|c| c == "sync");
    if wants_sync && (fix || p.has(&["c", "check"])) {
        return fail(
            err,
            "--check and --fix do not apply to sync: it writes at once, unlike the other commands",
        );
    }
    if !wants_sync && p.has(&["r", "repo", "A", "allrepos", "a", "auto"]) {
        return fail(
            err,
            "-r/--repo, -A/--allrepos and -a/--auto are options of sync only",
        );
    }
    if p.count(REPO) > 0 && p.has(&["A", "allrepos", "a", "auto"]) {
        return fail(err, "--repo cannot be used with --allrepos or --auto");
    }
    if p.has(&["A", "allrepos"]) && p.has(&["a", "auto"]) {
        return fail(err, "--allrepos and --auto cannot be used together");
    }
    let days = match p.value(DAYS).map(str::parse::<u64>) {
        None => logs::DEFAULT_DAYS,
        Some(Ok(d)) => d,
        Some(Err(_)) => return fail(err, "the number of days must be a whole number"),
    };
    let mut rc = 0;
    let cmds: Vec<&String> = p.pos.iter().collect();
    let all: Vec<String> = ALL.iter().map(|c| c.to_string()).collect();
    let cmds: Vec<&String> = cmds
        .into_iter()
        .flat_map(|c| {
            if c == "all" {
                all.iter().collect()
            } else {
                vec![c]
            }
        })
        .collect();
    for cmd in cmds {
        if cmd == "sync" {
            rc = rc.max(sync::run(common, &p, out, err));
            continue;
        }
        let result = match cmd.as_str() {
            "world" => world(common, fix),
            "cleanresume" => cleanresume(common, fix),
            "cleanconfmem" => cleanconfmem(common, fix),
            "logs" => logs::logs(common, fix, days),
            "merges" => merges::merges(common, fix),
            "binhost" => binhost::binhost(common, fix),
            c if LATER.contains(&c) => {
                return fail(
                    err,
                    &format!("{c}: not done by sestante (portuale applies package moves itself)"),
                );
            }
            c => return fail(err, &format!("{c} is not a command of emaint\n{USAGE}")),
        };
        match result {
            Ok(findings) => {
                for f in &findings {
                    let _ = writeln!(out, "{}", render(f, fix, common.output == Output::Json));
                }
                if !fix && findings.iter().any(|f| f.status == "stale") {
                    rc = rc.max(1);
                }
            }
            Err(e) => {
                let _ = writeln!(err, "emaint: {cmd}: {e}");
                rc = crate::EXIT_ERROR;
            }
        }
    }
    rc
}

/// One output line.
fn render(f: &Finding, fix: bool, as_json: bool) -> String {
    let status = if fix && f.status == "stale" {
        "removed"
    } else {
        f.status
    };
    if as_json {
        json::object(&[
            ("command", json::string(f.command)),
            ("status", json::string(status)),
            ("item", json::string(&f.item)),
            ("why", json::string(f.why)),
        ])
    } else {
        format!("{}: {status}: {}: {}", f.command, f.item, f.why)
    }
}

/// Reads a state file; a missing one is `None`.
fn read_state(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Replaces `path` with `text`: a temporary file next to it with the same
/// permissions, then one rename, so a reader sees the old or the new file.
fn replace_file(path: &Path, text: &str) -> Result<(), String> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".emaint-tmp");
    let tmp = path.with_file_name(name);
    let done = fs::write(&tmp, text)
        .and_then(|()| match fs::metadata(path) {
            Ok(m) => fs::set_permissions(&tmp, m.permissions()),
            Err(_) => Ok(()),
        })
        .and_then(|()| fs::rename(&tmp, path));
    done.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", path.display())
    })
}

/// `world`: lines of the world file that name nothing installed and nothing
/// in the repositories. Comments, blank lines, sets and lines that are not
/// atoms are never removed.
fn world(common: &Common, fix: bool) -> Result<Vec<Finding>, String> {
    let path = common.root.join(WORLD);
    let Some(text) = read_state(&path)? else {
        return Ok(Vec::new());
    };
    let known = Known::load(common)?;
    if fix && !known.tree {
        return Err("cannot read the whole tree, refusing to remove world entries".into());
    }
    let mut findings = Vec::new();
    let mut kept = String::new();
    for line in text.lines() {
        let atom = line.trim();
        let verdict = if atom.is_empty() || atom.starts_with('#') {
            None
        } else if let Some(set) = atom.strip_prefix('@') {
            (!set_exists(common, set)).then_some(("note", "set has no definition"))
        } else {
            (!known.matches(atom)).then_some(("stale", "matches no installed package or ebuild"))
        };
        match verdict {
            Some((status, why)) => {
                findings.push(Finding {
                    command: "world",
                    status,
                    item: atom.to_string(),
                    why,
                });
                if status == "note" {
                    kept.push_str(line);
                    kept.push('\n');
                }
            }
            None => {
                kept.push_str(line);
                kept.push('\n');
            }
        }
    }
    if fix && findings.iter().any(|f| f.status == "stale") {
        replace_file(&path, &kept)?;
    }
    Ok(findings)
}

/// What exists: installed packages, and ebuilds when the tree can be read.
struct Known {
    cps: HashSet<String>,
    cpvs: Vec<String>,
    /// Whether all of the repositories could be read.
    tree: bool,
}

impl Known {
    fn load(common: &Common) -> Result<Known, String> {
        let db = ReadDb::open(common)?;
        let mut cpvs: Vec<String> = db
            .entries()?
            .into_iter()
            .map(|k| format!("{}/{}", k.category, k.pf))
            .collect();
        // Without a readable tree only the installed packages count. A tree
        // read in part is not enough to remove anything.
        let mut tree_ok = false;
        if let Ok(tree) = Tree::open(&common.root) {
            let (ebuilds, unread) = tree.ebuilds_and_unread();
            tree_ok = !ebuilds.is_empty() && unread.is_empty();
            cpvs.extend(ebuilds.iter().map(Ebuild::cpv));
        }
        let cps = cpvs
            .iter()
            .filter_map(|c| {
                let (cat, pf) = c.split_once('/')?;
                let (pn, _, _) = super::atom_split::split_pnv(pf)?;
                Some(format!("{cat}/{pn}"))
            })
            .collect();
        Ok(Known {
            cps,
            cpvs,
            tree: tree_ok,
        })
    }

    /// Whether `atom` matches something. Slot and USE parts are ignored: only
    /// the package (and its version, when the atom has one) has to exist.
    /// A line that is not an atom counts as matching, so it is left alone.
    fn matches(&self, atom: &str) -> bool {
        let bare = atom.split([':', '[']).next().unwrap_or(atom);
        let Some(parsed) = portage_dep::parse_atom(bare) else {
            return true;
        };
        if parsed.version.is_none() && !parsed.extended {
            return self
                .cps
                .contains(&format!("{}/{}", parsed.category, parsed.package));
        }
        let refs: Vec<&str> = self.cpvs.iter().map(String::as_str).collect();
        portage_dep::match_from_list(bare, &refs).is_none_or(|m| !m.is_empty())
    }
}

/// Whether the set `name` is defined: built in, a file of the user's, or a
/// section of `sets.conf`.
fn set_exists(common: &Common, name: &str) -> bool {
    if BUILTIN_SETS.contains(&name) || name.contains('/') {
        return true;
    }
    let etc = common.root.join("etc/portage");
    if etc.join("sets").join(name).exists() {
        return true;
    }
    fs::read_to_string(etc.join("sets.conf"))
        .is_ok_and(|t| t.lines().any(|l| l.trim() == format!("[{name}]")))
}

/// `cleanresume`: resume lists in `mtimedb` that have nothing to resume.
fn cleanresume(common: &Common, fix: bool) -> Result<Vec<Finding>, String> {
    let path = common.root.join(MTIMEDB);
    let Some(text) = read_state(&path)? else {
        return Ok(Vec::new());
    };
    let doc = jsonval::parse(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let Value::Obj(mut fields) = doc else {
        return Err(format!("{}: not a JSON object", path.display()));
    };
    let mut findings = Vec::new();
    fields.retain(|(key, value)| {
        if key != "resume" && key != "resume_backup" {
            return true;
        }
        let empty = !matches!(value.get("mergelist"), Some(Value::Arr(a)) if !a.is_empty());
        if empty {
            findings.push(Finding {
                command: "cleanresume",
                status: "stale",
                item: key.clone(),
                why: "resume list has an empty merge list",
            });
        }
        !empty
    });
    if fix && !findings.is_empty() {
        replace_file(&path, &Value::Obj(fields).write())?;
    }
    Ok(findings)
}

/// `cleanconfmem`: remembered configuration files that are gone.
fn cleanconfmem(common: &Common, fix: bool) -> Result<Vec<Finding>, String> {
    let path = common.root.join(CONFIG_MEMORY);
    let Some(text) = read_state(&path)? else {
        return Ok(Vec::new());
    };
    let mut findings = Vec::new();
    let mut kept = String::new();
    for line in text.lines() {
        let entry: Vec<&str> = line
            .split_whitespace()
            .take_while(|t| !t.starts_with('#'))
            .collect();
        if entry.len() < 2 {
            continue;
        }
        let file = entry[0];
        let gone = fs::symlink_metadata(common.root.join(file.trim_start_matches('/'))).is_err();
        if gone {
            findings.push(Finding {
                command: "cleanconfmem",
                status: "stale",
                item: file.to_string(),
                why: "the file no longer exists",
            });
        } else {
            kept.push_str(&entry.join(" "));
            kept.push('\n');
        }
    }
    if fix && !findings.is_empty() {
        replace_file(&path, &kept)?;
    }
    Ok(findings)
}
