//! `equery list` when the tree is read: `-p`, `-o`, `-I` and `-m`.
//! Also the candidate list `has` and `hasuse` search when `-p`/`-o` is given.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;

use super::list::{Cols, fail, heading, query_title, row_with, template};
use super::vis::{Status, Vis, main_repo, pkg_of, select as tree_select};
use super::{Eq, query};
use crate::applets::args::Parsed;
use crate::applets::pkgmatch::Pkg;
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::tree::{Ebuild, Tree};

/// One package of the answer: installed, in the tree, or both.
pub(super) struct Entry<'a> {
    pub(super) pkg: Pkg,
    pub(super) repo: String,
    pub(super) installed: bool,
    pub(super) in_main: bool,
    pub(super) in_overlay: bool,
    /// The ebuild whose metadata describes the package, the main one first.
    pub(super) ebuild: Option<&'a Ebuild>,
}

/// The metadata and the row columns of one candidate.
pub(super) struct Described {
    pub(super) meta: HashMap<String, String>,
    pub(super) status: Option<Status>,
    pub(super) cols: Cols,
}

/// Which packages are searched: `-p` reads the main tree, `-o` the overlays,
/// `-I` drops the installed ones.
#[derive(Clone, Copy)]
pub(super) struct Scope {
    pub(super) want_main: bool,
    pub(super) want_overlay: bool,
    pub(super) exclude: bool,
}

impl Scope {
    /// The scope the command line asks for.
    pub(super) fn of(p: &Parsed) -> Scope {
        Scope {
            want_main: p.has(&["p", "portage-tree"]),
            want_overlay: p.has(&["o", "overlay-tree"]),
            exclude: p.has(&["I", "exclude-installed"]),
        }
    }

    /// Whether the tree is read at all.
    pub(super) fn tree(self) -> bool {
        self.want_main || self.want_overlay || self.exclude
    }

    /// Nothing is searched: installed is excluded and no tree was asked for.
    pub(super) fn empty(self) -> bool {
        self.exclude && !self.want_main && !self.want_overlay
    }
}

/// Merges installed packages and tree ebuilds into one candidate per cpv: an
/// installed package is always kept, a tree ebuild nobody installed only when
/// its tree was asked for. Sorted by category, name, version.
///
/// `installed` holds the installed packages to list with their repository;
/// `tree` the tree ebuilds that matched (all of them when there is no query,
/// as in `has`/`hasuse`); `installed_cpvs` every installed cpv, so `-I` also
/// drops a tree ebuild whose version is installed.
pub(super) fn candidates<'a>(
    installed: Vec<(Pkg, String)>,
    tree: &[&'a Ebuild],
    main: &str,
    scope: Scope,
    installed_cpvs: &HashSet<String>,
) -> Vec<Entry<'a>> {
    let Scope {
        want_main,
        want_overlay,
        exclude,
    } = scope;
    let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
    if !exclude {
        for (pkg, repo) in installed {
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
    for e in tree {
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
    rows
}

/// Where a row comes from: installed, the main tree and the overlay tree.
#[derive(Clone, Copy, Default)]
pub(super) struct Location {
    pub(super) installed: bool,
    pub(super) main: bool,
    pub(super) overlay: bool,
}

impl Location {
    /// An installed-only row.
    pub(super) fn installed_only() -> Location {
        Location {
            installed: true,
            ..Location::default()
        }
    }

    /// A tree-only row, in the main repository or in an overlay.
    pub(super) fn tree(is_main: bool) -> Location {
        Location {
            main: is_main,
            overlay: !is_main,
            ..Location::default()
        }
    }

    /// `I--`, `-P-`, `--O`, `IP-`: each letter, `-` when absent.
    pub(super) fn text(self) -> String {
        let flag = |on: bool, c: char| if on { c } else { '-' };
        format!(
            "{}{}{}",
            flag(self.installed, 'I'),
            flag(self.main, 'P'),
            flag(self.overlay, 'O')
        )
    }

    fn of(e: &Entry<'_>) -> Location {
        Location {
            installed: e.installed,
            main: e.in_main,
            overlay: e.in_overlay,
        }
    }
}

/// The metadata and the row columns of one candidate: the ebuild's when the
/// tree knows it, an installed-only default otherwise.
pub(super) fn describe(vis: &Vis, e: &Entry) -> Described {
    match e.ebuild {
        Some(eb) => {
            let meta = eb.metadata();
            let status = vis.status(eb, &meta);
            let cols = Cols {
                location: Location::of(e).text(),
                mask: vis.column(&status),
                keywords: meta.get("KEYWORDS").cloned().unwrap_or_default(),
                repo: e.repo.clone(),
            };
            Described {
                meta,
                status: Some(status),
                cols,
            }
        }
        None => Described {
            meta: HashMap::new(),
            status: None,
            cols: Cols {
                location: Location::installed_only().text(),
                mask: "??".to_string(),
                keywords: String::new(),
                repo: e.repo.clone(),
            },
        },
    }
}

/// Whether a candidate prints when the tree was asked for: `-p` alone keeps
/// the main-tree rows, `-o` alone the overlay rows, both (or neither) keep
/// everything.
// Portage: equery/has.py:106-118, display_pkg; equery/hasuse.py:93-105, display_useflags.
pub(super) fn shown(e: &Entry, scope: Scope) -> bool {
    match (scope.want_main, scope.want_overlay) {
        (true, false) => e.in_main,
        (false, true) => e.in_overlay,
        _ => true,
    }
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
    let scope = Scope::of(p);
    let reason = p.has(&["m", "mask-reason"]);
    if scope.empty() {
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
        let mut installed = Vec::new();
        if !scope.exclude {
            for pkg in query::select(db, q, regex)? {
                let repo = db.field(&pkg.key, "repository")?;
                installed.push((pkg, repo));
            }
        }
        let rows = candidates(installed, &tree_hits, &main, scope, &installed_cpvs);
        if rows.is_empty() {
            if !eq.quiet {
                let _ = writeln!(err, "!!! No packages matching '{q}'");
            }
            return Ok(1);
        }
        for e in &rows {
            let described = describe(&vis, e);
            row_with(eq, &e.pkg, &described.cols, tpl, out)?;
            if reason
                && eq.common.output == Output::Text
                && let Some(m) = described.status.as_ref().and_then(|s| s.mask.as_ref())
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
