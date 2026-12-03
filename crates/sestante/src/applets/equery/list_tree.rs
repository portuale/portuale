//! `equery list` when the tree is read: `-p`, `-o`, `-I` and `-m`.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;

use super::list::{Cols, fail, heading, query_title, row_with, template};
use super::vis::{Vis, main_repo, pkg_of, select as tree_select};
use super::{Eq, query};
use crate::applets::args::Parsed;
use crate::applets::pkgmatch::Pkg;
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::tree::{Ebuild, Tree};

/// One package of the answer: installed, in the tree, or both.
struct Entry<'a> {
    pkg: Pkg,
    repo: String,
    installed: bool,
    in_main: bool,
    in_overlay: bool,
    /// The ebuild whose metadata describes the package, the main one first.
    ebuild: Option<&'a Ebuild>,
}

/// Lists installed packages and the tree's, as the options ask.
///
/// # Errors
/// The database, the repositories or the output cannot be read or written.
pub(super) fn list(
    eq: &Eq,
    db: &ReadDb,
    p: &Parsed,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, String> {
    let want_main = p.has(&["p", "portage-tree"]);
    let want_overlay = p.has(&["o", "overlay-tree"]);
    let exclude = p.has(&["I", "exclude-installed"]);
    let reason = p.has(&["m", "mask-reason"]);
    if exclude && !want_main && !want_overlay {
        return Ok(fail(
            err,
            "list",
            "not searching in installed, Portage tree, or overlay: nothing to do",
        ));
    }
    let regex = p.has(&["f", "full-regex"]);
    let tpl = template(p);
    let tree = Tree::open(&eq.common.root)?;
    let all = tree.ebuilds();
    let vis = Vis::load(&eq.common.root, &all);
    let main = main_repo(&eq.common.root);
    let installed_cpvs: HashSet<String> = query::select(db, "*/*", false)?
        .iter()
        .map(Pkg::cpv)
        .collect();
    for (i, q) in p.pos.iter().enumerate() {
        if i > 0 && eq.verbose() {
            writeln!(out).map_err(|e| e.to_string())?;
        }
        heading(eq, out, &format!("{} ...", query_title(q)));
        let tree_hits = tree_select(&all, q, regex)?;
        let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
        if !exclude {
            for pkg in query::select(db, q, regex)? {
                let repo = db.field(&pkg.key, "repository")?;
                entries.insert(
                    pkg.cpv(),
                    Entry {
                        pkg,
                        repo,
                        installed: true,
                        in_main: false,
                        in_overlay: false,
                        ebuild: None,
                    },
                );
            }
        }
        for e in tree_hits {
            let is_main = e.repo == main;
            let key = e.cpv();
            let known = entries.contains_key(&key);
            // A tree package is listed when its tree was asked for; an installed
            // one is only annotated.
            if !known && !((is_main && want_main) || (!is_main && want_overlay)) {
                continue;
            }
            if !known && (exclude && installed_cpvs.contains(&key)) {
                continue;
            }
            let slot = e.metadata().remove("SLOT").unwrap_or_else(|| "0".into());
            let entry = entries.entry(key).or_insert_with(|| Entry {
                pkg: pkg_of(e, slot),
                repo: e.repo.clone(),
                installed: false,
                in_main: false,
                in_overlay: false,
                ebuild: None,
            });
            entry.in_main |= is_main;
            entry.in_overlay |= !is_main;
            if entry.ebuild.is_none() || is_main {
                entry.ebuild = Some(e);
            }
        }
        let mut rows: Vec<Entry> = entries.into_values().collect();
        rows.sort_by(|a, b| {
            (&a.pkg.key.category, &a.pkg.pn)
                .cmp(&(&b.pkg.key.category, &b.pkg.pn))
                .then_with(|| {
                    portage_versions::vercmp(&a.pkg.pv, &b.pkg.pv)
                        .unwrap_or(0)
                        .cmp(&0)
                })
        });
        if rows.is_empty() {
            if !eq.quiet {
                let _ = writeln!(err, "!!! No packages matching '{q}'");
            }
            return Ok(1);
        }
        for e in &rows {
            let (meta, status) = match e.ebuild {
                Some(eb) => {
                    let m = eb.metadata();
                    let s = vis.status(eb, &m);
                    (m, Some(s))
                }
                None => Default::default(),
            };
            let flag = |on: bool, c: char| if on { c } else { '-' };
            let cols = Cols {
                location: format!(
                    "{}{}{}",
                    flag(e.installed, 'I'),
                    flag(e.in_main, 'P'),
                    flag(e.in_overlay, 'O')
                ),
                mask: match &status {
                    Some(s) => vis.column(s),
                    None => "??".to_string(),
                },
                keywords: meta.get("KEYWORDS").cloned().unwrap_or_default(),
                repo: e.repo.clone(),
            };
            row_with(eq, &e.pkg, &cols, tpl, out)?;
            if reason
                && eq.common.output == Output::Text
                && let Some(m) = status.as_ref().and_then(|s| s.mask.as_ref())
            {
                writeln!(out, " * Masked by 'package.mask'").map_err(|e| e.to_string())?;
                writeln!(out, " * {}:", m.file.display()).map_err(|e| e.to_string())?;
                if m.comment.is_empty() {
                    writeln!(out, " * No mask reason given").map_err(|e| e.to_string())?;
                }
                for l in &m.comment {
                    writeln!(out, " * {l}").map_err(|e| e.to_string())?;
                }
            }
        }
    }
    Ok(0)
}
