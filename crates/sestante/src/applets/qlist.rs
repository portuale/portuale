//! `qlist`: list installed packages, or the files a package installed.

use std::io::Write;

use portage_vdb::EntryKey;
use portage_vdb::contents;

use super::args::{self, Parsed};
use super::atom_split::{Split, split_pnv};
use super::format::expand;
use super::pkgmatch::{Pkg, matches};
use crate::binpkgs;
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::Tree;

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
    "k",
    "binpkgs",
    "t",
    "tree",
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
const LATER: &[&str] = &[];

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
    if let Some(rc) = args::write_version(&p, "qlist", out) {
        return rc;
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
    let tree = p.has(&["t", "tree"]);
    let binpkg = p.has(&["k", "binpkgs"]);
    // -k and -t only switch the source; a name option still chooses the row
    // (`qlist.c:458-462`). Their file listing is not wired.
    if (tree || binpkg) && !installed {
        return fail(
            err,
            "listing the files of binary packages or the tree is not implemented yet; add -I for package names",
        );
    }
    if tree && p.has(&["m", "masks"]) {
        return fail(
            err,
            "-m with -t needs the profile masks and is not implemented yet",
        );
    }
    if p.pos.is_empty() && !installed && !tree && !binpkg {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    if tree || binpkg {
        let rows = if tree {
            tree_rows(common, &p, common.output)
        } else {
            binpkg_rows(common, &p, common.output)
        };
        let rows = match rows {
            Ok(r) => r,
            Err(e) => return fail(err, &e),
        };
        for row in &rows {
            let _ = writeln!(out, "{row}");
        }
        return if rows.is_empty() { 1 } else { 0 };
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
        json_row(&cpv, &k.slot, &repo)
    } else {
        name_line(k, p, &repo, "", &use_flags)
    };
    writeln!(out, "{line}").map_err(|e| e.to_string())
}

/// One name row: the `-F` template, the `-c` columns, or the default
/// `[category/]name[:slot][::repo]` line. `-U` flags ride after it.
fn name_line(k: &Pkg, p: &Parsed, repo: &str, build_id: &str, use_flags: &str) -> String {
    if let Some(fmt) = p.value(&["F", "format"]) {
        let mut line = format_name(fmt, k, repo, build_id);
        if !use_flags.is_empty() {
            line.push(' ');
            line.push_str(use_flags);
        }
        return line;
    }
    if p.has(&["c", "columns"]) {
        return columns(k, p, repo, use_flags, build_id);
    }
    let mut name = k.name(p.has(&["v", "verbose"]));
    if p.has(&["v", "verbose"]) && !build_id.is_empty() {
        name.push('~');
        name.push_str(build_id);
    }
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
        name.push_str(repo);
    }
    if !use_flags.is_empty() {
        name.push(' ');
        name.push_str(use_flags);
    }
    name
}

fn json_row(cpv: &str, slot: &str, repo: &str) -> String {
    json::object(&[
        ("cpv", json::string(cpv)),
        ("slot", json::string(slot)),
        ("repo", json::opt((!repo.is_empty()).then_some(repo))),
    ])
}

/// The `-c` line: category and name separated by a space, then one column
/// per extra option (the build id of a binary package before the slot ones);
/// the base keeps its trailing space and `-U` appends with a leading one.
fn columns(k: &Pkg, p: &Parsed, repo: &str, use_flags: &str, build_id: &str) -> String {
    let mut line = format!(
        "{} {} ",
        k.key.category,
        if p.has(&["v", "verbose"]) {
            k.key.pf.as_str()
        } else {
            k.pn.as_str()
        }
    );
    if p.has(&["v", "verbose"]) && !build_id.is_empty() {
        line.push_str(build_id);
        line.push(' ');
    }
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

/// The `-F` format over one installed package, as the atom
/// `category/pf:slot::repo` the other applets expand.
/// The package-name rows of `-k`: the `$PKGDIR` packages the query names,
/// filtered like the installed set.
// Portage: portage-utils qlist.c, qlist_main (do_binpkgs)
fn binpkg_rows(common: &Common, p: &Parsed, output: Output) -> Result<Vec<String>, String> {
    let dir = binpkgs::pkgdir(common, None)?;
    let exact = p.has(&["e", "exact"]);
    let mut rows = Vec::new();
    for b in binpkgs::read(&dir)? {
        let Some((pn, pv, rev)) = split_pnv(&b.pf) else {
            continue;
        };
        let pv = rev.map_or_else(|| pv.to_string(), |r| format!("{pv}-{r}"));
        let pkg = Pkg {
            key: EntryKey::new(&b.category, &b.pf),
            pn: pn.to_string(),
            pv,
            slot: b.slot.clone(),
        };
        if !p.pos.is_empty() && !p.pos.iter().any(|a| matches(a, &pkg, exact)) {
            continue;
        }
        rows.push(if output == Output::Json {
            json_row(&pkg.cpv(), &pkg.slot, &b.repo)
        } else {
            name_line(&pkg, p, &b.repo, &b.build_id, "")
        });
    }
    Ok(rows)
}

/// The package-name rows of `-t`: every ebuild of the configured tree that
/// the query names.
// Portage: portage-utils qlist.c, qlist_main (do_tree)
fn tree_rows(common: &Common, p: &Parsed, output: Output) -> Result<Vec<String>, String> {
    let tree = Tree::open(&common.root)?;
    let exact = p.has(&["e", "exact"]);
    let mut rows = Vec::new();
    for e in tree.ebuilds() {
        let slot = e
            .metadata()
            .get("SLOT")
            .cloned()
            .unwrap_or_else(|| "0".to_string());
        let pkg = Pkg {
            key: EntryKey::new(&e.category, e.pf()),
            pn: e.pn.clone(),
            pv: e.pv.clone(),
            slot,
        };
        if !p.pos.is_empty() && !p.pos.iter().any(|a| matches(a, &pkg, exact)) {
            continue;
        }
        rows.push(if output == Output::Json {
            json_row(&pkg.cpv(), &pkg.slot, &e.repo)
        } else {
            name_line(&pkg, p, &e.repo, "", "")
        });
    }
    Ok(rows)
}

fn format_name(fmt: &str, k: &Pkg, repo: &str, build_id: &str) -> String {
    // Pkg::load only succeeds when the pf splits, so this always matches.
    let (pv, pr) = match split_pnv(&k.key.pf) {
        Some((_, v, r)) => (Some(v.to_string()), r),
        None => (None, None),
    };
    // Without a written sub-slot the slot repeats, as the VDB's full SLOT does.
    let (slot, subslot) = match k.slot.split_once('/') {
        Some((s, b)) => (Some(s.to_string()), Some(b.to_string())),
        None => (
            (!k.slot.is_empty()).then(|| k.slot.clone()),
            (!k.slot.is_empty()).then(|| k.slot.clone()),
        ),
    };
    let atom = Split {
        category: Some(k.key.category.clone()),
        pn: k.pn.clone(),
        pv,
        pr,
        slot,
        subslot,
        repo: (!repo.is_empty()).then(|| repo.to_string()),
        build_id: build_id.parse().unwrap_or(0),
        ..Split::default()
    };
    expand(fmt, &atom)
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
