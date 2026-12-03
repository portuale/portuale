//! `equery hasuse`: packages whose `IUSE` has a flag; with `-p` or `-o`
//! the repository tree and the overlays are searched too.

use std::collections::HashSet;
use std::io::Write;

use super::list::{self, Spec, fail, heading, options, row_with};
use super::list_tree::{Scope, candidates, describe, shown};
use super::vis::{Vis, main_repo};
use super::{Eq, query};
use crate::applets::pkgmatch::Pkg;
use crate::ctx::ReadDb;
use crate::tree::Tree;

const USAGE: &str = "usage: equery hasuse [-p] [-o] [-I] [-F TEMPLATE] <USE-flag>...  : list packages that have a USE flag";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "F",
    "format",
    "i",
    "installed",
    "I",
    "exclude-installed",
    "o",
    "overlay-tree",
    "p",
    "portage-tree",
];
const LATER: &[&str] = &[];

/// Runs `equery hasuse`; 0 when some package has a flag, 1 when none has.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let spec = Spec {
        module: "hasuse",
        with_value: &["F", "format"],
        known: KNOWN,
        later: LATER,
        usage: USAGE,
    };
    let p = match options(&spec, argv, out, err) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let scope = Scope::of(&p);
    if scope.empty() {
        let _ = writeln!(
            err,
            "equery hasuse: Not searching in installed, Portage tree, or overlay. Nothing to do."
        );
        return 1;
    }
    let found = ReadDb::open(eq.common).and_then(|db| {
        if scope.tree() {
            search_tree(eq, &db, scope, &p.pos, list::template(&p), out)
        } else {
            search(eq, &db, &p.pos, list::template(&p), out)
        }
    });
    match found {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, "hasuse", &e),
    }
}

/// Searches installed packages and the tree's, the way `list` merges them.
// Portage: equery/hasuse.py:71-107, display_useflags; equery/hasuse.py:175-176, main loop.
#[allow(clippy::too_many_arguments)]
fn search_tree(
    eq: &Eq,
    db: &ReadDb,
    scope: Scope,
    flags: &[String],
    tpl: Option<&str>,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let tree = Tree::open(&eq.common.root)?;
    let all = tree.ebuilds();
    let vis = Vis::load(&eq.common.root, &all);
    let main = main_repo(&eq.common.root);
    let all_installed = query::select(db, "*/*", false)?;
    let installed_cpvs: HashSet<String> = all_installed.iter().map(Pkg::cpv).collect();
    let mut installed = Vec::new();
    if !scope.exclude {
        for pkg in all_installed {
            let repo = db.field(&pkg.key, "repository")?;
            installed.push((pkg, repo));
        }
    }
    let refs: Vec<_> = all.iter().collect();
    let rows = candidates(installed, &refs, &main, scope, &installed_cpvs);
    // The flags each candidate carries: the installed record wins when the
    // package is installed, else the ebuild's metadata.
    let mut probed = Vec::with_capacity(rows.len());
    for e in &rows {
        let described = describe(&vis, e);
        let text = if e.installed {
            db.field(&e.pkg.key, "IUSE")?
        } else {
            described.meta.get("IUSE").cloned().unwrap_or_default()
        };
        probed.push((described, text));
    }
    let mut found = false;
    for (i, flag) in flags.iter().enumerate() {
        if i > 0 && eq.verbose() {
            writeln!(out).map_err(|e| e.to_string())?;
        }
        heading(eq, out, &format!("USE flag {flag} ... "));
        for (e, (described, text)) in rows.iter().zip(&probed) {
            if shown(e, scope)
                && text
                    .split_whitespace()
                    .any(|w| w.trim_start_matches(['+', '-']) == flag)
            {
                found = true;
                row_with(eq, &e.pkg, &described.cols, tpl, out)?;
            }
        }
    }
    Ok(found)
}

fn search(
    eq: &Eq,
    db: &ReadDb,
    flags: &[String],
    tpl: Option<&str>,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let pkgs = query::select(db, "*/*", false)?;
    let mut found = false;
    for (i, flag) in flags.iter().enumerate() {
        if i > 0 && eq.verbose() {
            writeln!(out).map_err(|e| e.to_string())?;
        }
        heading(eq, out, &format!("USE flag {flag} ... "));
        for pkg in &pkgs {
            let iuse = db.field(&pkg.key, "IUSE")?;
            if iuse
                .split_whitespace()
                .any(|w| w.trim_start_matches(['+', '-']) == flag)
            {
                found = true;
                super::list::row(eq, db, pkg, tpl, out)?;
            }
        }
    }
    Ok(found)
}
