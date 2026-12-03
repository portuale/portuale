//! `qwhich`: where a package's files are kept — the installed database
//! (`-I`), the binary packages (`-b`) and the tree (`-t`).

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use portage_vdb::EntryKey;

use super::args::{self, Parsed};
use super::atom_split::{Split, split_pnv};
use super::pkgmatch::{Pkg, matches};
use super::treekw::slot_of;
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: qwhich -[Ibt] [-d] [-p] <pkg>...  : find path to pkg";
const KNOWN: &[&str] = &[
    "I", "vdb", "b", "binpkg", "t", "tree", "d", "dir", "p", "pretty", "v", "verbose", "q",
    "quiet", "C", "nocolor", "color", "h", "help",
];
const LATER: &[&str] = &[
    "R",
    "repo",
    "f",
    "first",
    "l",
    "latest",
    "T",
    "novirtual",
    "A",
    "noacct",
    "F",
    "format",
];

/// Runs `qwhich`; 0 when a package matched, 1 when none did, 2 on an error.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "qwhich: {msg}");
        crate::EXIT_ERROR
    };
    let p = match args::parse(argv, &["F", "format"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "qwhich", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        let name = bad.trim_start_matches('-');
        let why = if LATER.contains(&name) {
            "is not implemented yet"
        } else {
            "is not an option of qwhich"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    if !(p.has(&["I", "vdb"]) || p.has(&["b", "binpkg"]) || p.has(&["t", "tree"])) {
        // The original reads the tree when no selector is given.
        return fail(err, "no search location: use -I, -t or -b");
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    let mut found = false;
    if p.has(&["I", "vdb"]) {
        match installed(common, &p, out) {
            Ok(f) => found |= f,
            Err(e) => return fail(err, &e),
        }
    }
    if p.has(&["b", "binpkg"]) {
        match binpkgs(common, &p, out) {
            Ok(f) => found |= f,
            Err(e) => return fail(err, &e),
        }
    }
    if p.has(&["t", "tree"]) {
        match tree(common, &p, out) {
            Ok(f) => found |= f,
            Err(e) => return fail(err, &e),
        }
    }
    u8::from(!found)
}

/// The installed packages `p` names, in database order.
fn installed(common: &Common, p: &Parsed, out: &mut dyn Write) -> Result<bool, String> {
    let db = ReadDb::open(common)?;
    let pkgs = Pkg::all(&db)?;
    let mut found = false;
    for pkg in pkgs
        .iter()
        .filter(|k| p.pos.iter().any(|a| matches(a, k, true)))
    {
        let Some(dir) = db.entry_dir(&pkg.key) else {
            return Err("this database has no file paths; use --vdb=files".into());
        };
        found = true;
        let path = dir.join(format!("{}.ebuild", pkg.key.pf));
        emit(
            common,
            p,
            &Hit {
                name: pkg.name(false),
                cpv: pkg.cpv(),
                path,
            },
            out,
        );
    }
    Ok(found)
}

/// The ebuilds of every configured repository that `p` names, oldest first.
fn tree(common: &Common, p: &Parsed, out: &mut dyn Write) -> Result<bool, String> {
    let all = Tree::open(&common.root)?.ebuilds();
    let mut found = false;
    let mut seen = HashSet::new();
    for arg in &p.pos {
        for e in &all {
            if !ebuild_matches(arg, e) {
                continue;
            }
            found = true;
            // `-d` implies `-l`, so a package is reported once per repository.
            if p.has(&["d", "dir"]) && !seen.insert(format!("{}::{}", e.repo, e.cp())) {
                continue;
            }
            emit(
                common,
                p,
                &Hit {
                    name: e.cp(),
                    cpv: e.cpv(),
                    path: e.path(),
                },
                out,
            );
        }
    }
    Ok(found)
}

/// One file of `$PKGDIR`.
struct Bin {
    pkg: Pkg,
    path: PathBuf,
}

/// The binary packages `p` names, oldest first.
fn binpkgs(common: &Common, p: &Parsed, out: &mut dyn Write) -> Result<bool, String> {
    let dir = pkgdir(common);
    if !dir.is_dir() {
        return Ok(false);
    }
    let mut bins = bin_files(&dir)?;
    bins.sort_by(|a, b| {
        (&a.pkg.key.category, &a.pkg.pn)
            .cmp(&(&b.pkg.key.category, &b.pkg.pn))
            .then_with(|| {
                portage_versions::vercmp(&a.pkg.pv, &b.pkg.pv)
                    .unwrap_or(0)
                    .cmp(&0)
            })
            .then_with(|| a.path.cmp(&b.path))
    });
    let mut found = false;
    let mut seen = HashSet::new();
    for arg in &p.pos {
        for b in bins.iter().filter(|b| matches(arg, &b.pkg, true)) {
            found = true;
            if p.has(&["d", "dir"]) && !seen.insert(b.pkg.name(false)) {
                continue;
            }
            emit(
                common,
                p,
                &Hit {
                    name: b.pkg.name(false),
                    cpv: b.pkg.cpv(),
                    path: b.path.clone(),
                },
                out,
            );
        }
    }
    Ok(found)
}

/// The files `$PKGDIR` holds, from its `Packages` index and the directory.
fn bin_files(dir: &Path) -> Result<Vec<Bin>, String> {
    let mut v = Vec::new();
    for e in portage_binpkg::populate_local_pkgdir(dir, true, false)? {
        let Some((category, pf)) = e.get("CPV").and_then(|c| c.split_once('/')) else {
            continue;
        };
        if split_pnv(pf).is_none() {
            continue;
        }
        let slot = e.get("SLOT").cloned().unwrap_or_else(|| "0".to_string());
        let path = e.get("PATH").filter(|x| !x.is_empty()).map_or_else(
            || dir.join(category).join(format!("{pf}.tbz2")),
            |x| dir.join(x),
        );
        v.push(Bin {
            pkg: pkg_of(category, pf, &slot),
            path,
        });
    }
    Ok(v)
}

/// `$PKGDIR` below `--root`: the configured one, else `var/cache/binpkgs`.
fn pkgdir(common: &Common) -> PathBuf {
    let dir = super::useflags::profile_config(&common.root).pkgdir;
    let dir = if dir.is_empty() {
        "/var/cache/binpkgs"
    } else {
        dir.as_str()
    };
    common.root.join(dir.trim_start_matches('/'))
}

/// Whether `arg` names `e`. The cache's `SLOT` is read only for the ebuilds
/// whose category and name already fit.
fn ebuild_matches(arg: &str, e: &Ebuild) -> bool {
    if !arg.contains('*') && !names(arg, e) {
        return false;
    }
    let pf = e.pf();
    matches(
        arg,
        &pkg_of(&e.category, &pf, &slot_of(&e.metadata())),
        true,
    )
}

/// Whether `arg`'s category and name are `e`'s, whatever it says about the
/// version or the slot.
fn names(arg: &str, e: &Ebuild) -> bool {
    Split::parse(arg)
        .is_ok_and(|a| a.pn == e.pn && a.category.as_deref().is_none_or(|c| c == e.category))
}

/// A package for the shared atom matcher.
fn pkg_of(category: &str, pf: &str, slot: &str) -> Pkg {
    let (pn, pv) = match split_pnv(pf) {
        Some((n, v, r)) => (
            n.to_string(),
            r.map_or(v.to_string(), |r| format!("{v}-{r}")),
        ),
        None => (pf.to_string(), String::new()),
    };
    Pkg {
        key: EntryKey::new(category, pf),
        pn,
        pv,
        slot: slot.to_string(),
    }
}

/// One match, ready to print.
struct Hit {
    /// `category/name`.
    name: String,
    /// `category/name-version`.
    cpv: String,
    path: PathBuf,
}

/// Writes one match: its path, its directory with `-d`, `cat/pn` with `-p`.
fn emit(common: &Common, p: &Parsed, hit: &Hit, out: &mut dyn Write) {
    // `-p` wins when both are given.
    let shown = if p.has(&["p", "pretty"]) {
        if p.has(&["v", "verbose"]) {
            hit.cpv.clone()
        } else {
            hit.name.clone()
        }
    } else if p.has(&["d", "dir"]) {
        hit.path
            .parent()
            .map(|d| d.display().to_string())
            .unwrap_or_default()
    } else {
        hit.path.display().to_string()
    };
    let line = if common.output == Output::Json {
        json::object(&[
            ("cpv", json::string(&hit.cpv)),
            ("path", json::string(&shown)),
        ])
    } else {
        shown
    };
    let _ = writeln!(out, "{line}");
}
