//! `qwhich`: where a package's files are kept — the installed database
//! (`-I`), the binary packages (`-b`) and the tree (`-t`).

use std::collections::HashSet;
use std::io::Write;
use std::path::PathBuf;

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

/// The binary packages `p` names, oldest first.
fn binpkgs(common: &Common, p: &Parsed, out: &mut dyn Write) -> Result<bool, String> {
    let dir = crate::binpkgs::pkgdir(common, None)?;
    if !dir.is_dir() {
        return Ok(false);
    }
    let mut bins: Vec<(Pkg, PathBuf)> = crate::binpkgs::read(&dir)?
        .into_iter()
        .filter(|b| split_pnv(&b.pf).is_some())
        .map(|b| {
            let path = b
                .path
                .clone()
                .unwrap_or_else(|| dir.join(&b.category).join(format!("{}.tbz2", b.pf)));
            (pkg_of(&b.category, &b.pf, &b.slot), path)
        })
        .collect();
    bins.sort_by(|(a, ap), (b, bp)| {
        (&a.key.category, &a.pn)
            .cmp(&(&b.key.category, &b.pn))
            .then_with(|| portage_versions::vercmp(&a.pv, &b.pv).unwrap_or(0).cmp(&0))
            .then_with(|| ap.cmp(bp))
    });
    let mut found = false;
    let mut seen = HashSet::new();
    for arg in &p.pos {
        for (pkg, path) in bins.iter().filter(|(pkg, _)| matches(arg, pkg, true)) {
            found = true;
            if p.has(&["d", "dir"]) && !seen.insert(pkg.name(false)) {
                continue;
            }
            emit(
                common,
                p,
                &Hit {
                    name: pkg.name(false),
                    cpv: pkg.cpv(),
                    path: path.clone(),
                },
                out,
            );
        }
    }
    Ok(found)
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
