//! `qlist`: list installed packages, or the files a package installed.

use std::io::Write;

use portage_vdb::contents;

use super::args::{self, Parsed};
use super::atom_split::split_pnv;
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: qlist [-I] [-S[S]] [-R] [-e] [-d] [-o] [-s] [-v] [-q] [--showdebug] <pkgname>...  : list files owned by pkgname";
const KNOWN: &[&str] = &[
    "showdebug",
    "I",
    "installed",
    "S",
    "slots",
    "R",
    "repo",
    "U",
    "umap",
    "c",
    "columns",
    "m",
    "masks",
    "F",
    "format",
    "e",
    "exact",
    "d",
    "dir",
    "o",
    "obj",
    "s",
    "sym",
    "v",
    "verbose",
    "q",
    "quiet",
    "C",
    "nocolor",
    "color",
    "h",
    "help",
];
const LATER: &[&str] = &["k", "t", "D"];

/// Runs `qlist`; 0 when something was listed, 1 when nothing matched.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["F", "format"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        let name = bad.trim_start_matches('-');
        let why = if LATER.contains(&name) {
            "is not implemented yet"
        } else {
            "is not an option of qlist"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    // -R and -U imply -I, as the original's man page says.
    let installed = p.has(&["I", "installed", "R", "repo", "U", "umap"]);
    if p.pos.is_empty() && !installed {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match list(&db, &p, installed, common.output, out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qlist: {msg}");
    crate::EXIT_ERROR
}

fn list(
    db: &ReadDb,
    p: &Parsed,
    installed: bool,
    output: Output,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let exact = p.has(&["e", "exact"]);
    let mut shown = false;
    for key in db.entries()? {
        let Some(pkg) = Pkg::load(db, key)? else {
            continue;
        };
        if !p.pos.is_empty() && !p.pos.iter().any(|a| matches(a, &pkg, exact)) {
            continue;
        }
        shown = true;
        if installed {
            write_installed(db, &pkg, p, output, out)?;
        } else {
            write_files(db, &pkg, p, output, out)?;
        }
    }
    Ok(shown)
}

fn write_installed(
    db: &ReadDb,
    k: &Pkg,
    p: &Parsed,
    output: Output,
    out: &mut dyn Write,
) -> Result<(), String> {
    let cpv = k.cpv();
    let repo = db.field(&k.key, "repository")?;
    let verbose = p.has(&["v", "verbose"]);
    // -U appends the flags, whatever else the line shows; empty when the
    // package records none.
    let use_flags = if p.has(&["U", "umap"]) {
        use_flags(db, k, verbose)?
    } else {
        String::new()
    };
    let line = if output == Output::Json {
        json::object(&[
            ("cpv", json::string(&cpv)),
            ("slot", json::string(&k.slot)),
            (
                "repo",
                json::opt((!repo.is_empty()).then_some(repo.as_str())),
            ),
        ])
    } else if let Some(fmt) = p.value(&["F", "format"]) {
        // -F replaces the display options; only -U still appends.
        let mut line = expand_format(fmt, k, &repo);
        if !use_flags.is_empty() {
            line.push(' ');
            line.push_str(&use_flags);
        }
        line
    } else if p.has(&["c", "columns"]) {
        columns(k, p, &repo, &use_flags)
    } else {
        let mut name = k.name(verbose);
        match p.count(&["S", "slots"]) {
            0 => {}
            1 => {
                name.push(':');
                name.push_str(k.slot_only());
            }
            _ => {
                name.push(':');
                name.push_str(&k.slot);
            }
        }
        if p.has(&["R", "repo"]) && !repo.is_empty() {
            name.push_str("::");
            name.push_str(&repo);
        }
        if !use_flags.is_empty() {
            name.push(' ');
            name.push_str(&use_flags);
        }
        name
    };
    writeln!(out, "{line}").map_err(|e| e.to_string())
}

/// The `-c` line: category and name separated by a space, then one column
/// per extra option; the base keeps its trailing space and `-U` appends
/// with a leading one.
fn columns(k: &Pkg, p: &Parsed, repo: &str, use_flags: &str) -> String {
    let mut line = format!(
        "{} {} ",
        k.key.category,
        if p.has(&["v", "verbose"]) {
            k.key.pf.as_str()
        } else {
            k.pn.as_str()
        }
    );
    match p.count(&["S", "slots"]) {
        0 => {}
        1 => {
            line.push_str(k.slot_only());
            line.push(' ');
        }
        _ => {
            line.push_str(k.slot_only());
            line.push(' ');
            line.push_str(subslot(&k.slot));
            line.push(' ');
        }
    }
    if p.has(&["R", "repo"]) && !repo.is_empty() {
        line.push_str(repo);
        line.push(' ');
    }
    if !use_flags.is_empty() {
        line.push(' ');
        line.push_str(use_flags);
    }
    line
}

/// The part of `SLOT` after `/`, or the whole slot when there is none.
fn subslot(slot: &str) -> &str {
    match slot.split_once('/') {
        Some((_, sub)) => sub,
        None => slot,
    }
}

/// The `-U` flags: `USE` intersected with `IUSE`, sorted by flag name;
/// with `-v` the disabled ones are listed too, prefixed with `-`.
fn use_flags(db: &ReadDb, k: &Pkg, verbose: bool) -> Result<String, String> {
    let raw = db.field(&k.key, "USE")?;
    let used: Vec<&str> = raw.split_whitespace().collect();
    let iuse = db.field(&k.key, "IUSE")?;
    let mut flags: Vec<(&str, bool)> = Vec::new();
    for token in iuse.split_whitespace() {
        let flag = token.trim_start_matches(['+', '-']);
        if !flag.is_empty() {
            flags.push((flag, used.contains(&flag)));
        }
    }
    flags.sort();
    let mut shown = Vec::new();
    for (flag, enabled) in flags {
        if enabled {
            shown.push(flag.to_string());
        } else if verbose {
            shown.push(format!("-{flag}"));
        }
    }
    Ok(shown.join(" "))
}

/// The `-F` format: `%{VAR}` expands, a `%` before anything else is
/// dropped. A trailing `%` or an unclosed `%{` is kept literally; the
/// original reads past the string end there.
fn expand_format(fmt: &str, k: &Pkg, repo: &str) -> String {
    // Pkg::load only succeeds when the pf splits, so this always matches.
    let (ver, pr) = match split_pnv(&k.key.pf) {
        Some((_, v, r)) => (v, r.unwrap_or_else(|| "r0".to_string())),
        None => (k.pv.as_str(), "r0".to_string()),
    };
    let (slot, sub) = match k.slot.split_once('/') {
        Some((s, b)) => (s, b),
        None => (k.slot.as_str(), k.slot.as_str()),
    };
    let value = |var: &str| match var {
        // An empty `%{}` prints the category upstream; mirrored here.
        "" | "CATEGORY" => k.key.category.clone(),
        "PN" => k.pn.clone(),
        "PV" => ver.to_string(),
        "PR" => pr.clone(),
        "PVR" => k.pv.clone(),
        "PF" => k.key.pf.clone(),
        "P" => format!("{}-{ver}", k.pn),
        "SLOT" => slot.to_string(),
        "SUBSLOT" => sub.to_string(),
        "REPO" => repo.to_string(),
        "USE" => "<unset>".to_string(),
        _ => format!("<BAD:{var}>"),
    };
    let chars: Vec<char> = fmt.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        i += 1;
        while i < chars.len() && chars[i] == '%' {
            i += 1;
        }
        if i < chars.len() && chars[i] == '{' {
            match chars[i..].iter().position(|&c| c == '}') {
                Some(end) => {
                    let var: String = chars[i + 1..i + end].iter().collect();
                    out.push_str(&value(&var));
                    i += end + 1;
                }
                None => {
                    out.push('%');
                    out.push('{');
                    i += 1;
                }
            }
        } else if i < chars.len() {
            out.push(chars[i]);
            i += 1;
        } else {
            out.push('%');
        }
    }
    out
}

fn write_files(
    db: &ReadDb,
    k: &Pkg,
    p: &Parsed,
    output: Output,
    out: &mut dyn Write,
) -> Result<(), String> {
    let wanted: Vec<&str> = [
        ("d", "dir", "dir"),
        ("o", "obj", "obj"),
        ("s", "sym", "sym"),
    ]
    .iter()
    .filter(|(s, l, _)| p.has(&[s, l]))
    .map(|(_, _, kind)| *kind)
    .collect();
    let show_debug = p.has(&["showdebug"]);
    let cpv = format!("{}/{}", k.key.category, k.key.pf);
    for (kind, path) in contents::paths(&db.contents(&k.key)?) {
        // Directories only with -d; everything else when no type is asked for.
        let shown = if wanted.is_empty() {
            kind != "dir"
        } else {
            wanted.contains(&kind)
        };
        if !shown || (!show_debug && is_debug(path)) {
            continue;
        }
        let path = if kind == "dir" && !path.ends_with('/') {
            format!("{path}/")
        } else {
            path.to_string()
        };
        let line = if output == Output::Json {
            json::object(&[
                ("cpv", json::string(&cpv)),
                ("type", json::string(kind)),
                ("path", json::string(&path)),
            ])
        } else {
            path
        };
        writeln!(out, "{line}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Debug-symbol trees, hidden unless `--showdebug`.
fn is_debug(path: &str) -> bool {
    ["/usr/lib/debug", "/usr/src/debug"].iter().any(|d| {
        path.strip_prefix(d)
            .is_some_and(|r| r.is_empty() || r.starts_with('/'))
    })
}
