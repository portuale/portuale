//! `equery uses`: the USE flags of a package in the repositories, with their
//! final setting and whether the installed copy has them on.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

use super::Eq;
use super::list::{Spec, fail, options};
use crate::applets::useflags::{
    PkgRef, Settings, global_descs, iuse_flags, local_descs, repos, tree_matches,
};
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: equery uses [-a] [-f] [-i] <query>...  : show the USE flags of a package: final setting and installed setting";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "a",
    "all",
    "f",
    "forced-masked",
    "i",
    "ignore-l10n",
];

/// Runs `equery uses`.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match options(
        &Spec {
            module: "uses",
            with_value: &[],
            known: KNOWN,
            later: &[],
            usage: USAGE,
        },
        argv,
        out,
        err,
    ) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let tree = match Tree::open(&eq.common.root) {
        Ok(t) => t,
        Err(e) => return fail(err, "uses", &e),
    };
    let ebuilds = tree.ebuilds();
    let ctx = Ctx {
        rs: repos(&eq.common.root),
        db: ReadDb::open(eq.common).ok(),
        all: p.has(&["a", "all"]),
        forced: p.has(&["f", "forced-masked"]),
        no_l10n: p.has(&["i", "ignore-l10n"]),
    };
    let settings = Settings::load(&eq.common.root);
    let descs = global_descs(&ctx.rs);
    let mut rc = 0;
    let mut legend = false;
    for q in &p.pos {
        let picked = pick(q, &ebuilds, ctx.all);
        if picked.is_empty() {
            let _ = writeln!(err, "!!! No packages matching '{q}'");
            rc = 1;
            continue;
        }
        let cps: BTreeSet<String> = picked.iter().map(|e| e.cp()).collect();
        let locals = local_descs(&ctx.rs, &cps);
        for e in picked {
            if !eq.quiet && !legend && eq.common.output != Output::Json {
                legend = true;
                let _ = writeln!(
                    out,
                    "[ Legend : U - final flag setting for installation]\n\
                     [        : I - package is installed with flag     ]\n\
                     [ Colors : set, unset                             ]"
                );
            }
            if let Err(m) = show(eq, &ctx, &settings, &descs, &locals, e, out, err) {
                return fail(err, "uses", &m);
            }
        }
    }
    rc
}

/// What the options and the machine give every package.
struct Ctx {
    rs: Vec<(String, std::path::PathBuf)>,
    db: Option<ReadDb>,
    all: bool,
    forced: bool,
    no_l10n: bool,
}

/// The ebuilds query `q` stands for: every match with `-a`, otherwise the
/// best version of each package (the highest one that has a stable or testing
/// keyword; a live ebuild only when nothing else exists).
fn pick<'a>(q: &str, ebuilds: &'a [Ebuild], all: bool) -> Vec<&'a Ebuild> {
    let matched: Vec<&Ebuild> = ebuilds
        .iter()
        .filter(|e| {
            let slot = e.metadata().get("SLOT").cloned().unwrap_or_default();
            tree_matches(q, &e.category, &e.pn, &e.pv, &slot)
        })
        .collect();
    if all {
        return matched;
    }
    let mut best: BTreeMap<String, &Ebuild> = BTreeMap::new();
    for e in matched {
        let visible = e
            .metadata()
            .get("KEYWORDS")
            .is_some_and(|k| k.split_whitespace().any(|w| !w.starts_with('-')));
        let cur = best.get(&e.cp()).copied();
        let cur_visible = cur.is_some_and(|c| {
            c.metadata()
                .get("KEYWORDS")
                .is_some_and(|k| k.split_whitespace().any(|w| !w.starts_with('-')))
        });
        // Ebuilds arrive sorted by version, so a later one is higher.
        if cur.is_none() || visible || !cur_visible {
            best.insert(e.cp(), e);
        }
    }
    best.into_values().collect()
}

/// The architecture words of a `KEYWORDS` value.
fn arches(keywords: &str) -> BTreeSet<String> {
    keywords
        .split_whitespace()
        .map(|w| w.trim_start_matches(['~', '-']).to_string())
        .filter(|w| w != "*")
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn show(
    eq: &Eq,
    ctx: &Ctx,
    st: &Settings,
    descs: &BTreeMap<String, String>,
    locals: &[crate::applets::useflags::LocalDesc],
    e: &Ebuild,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let md = e.metadata();
    let slot = md.get("SLOT").cloned().unwrap_or_default();
    let arch = arches(md.get("KEYWORDS").map_or("", String::as_str));
    let installed = installed_use(ctx, e, &slot)?;
    let mut rows: Vec<(String, bool, bool, Option<char>, String)> = Vec::new();
    for (flag, _) in iuse_flags(md.get("IUSE").map_or("", String::as_str)) {
        if ctx.no_l10n && flag.starts_with("l10n_") {
            continue;
        }
        let pkg = PkgRef {
            cat: &e.category,
            pn: &e.pn,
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
        let (forced, masked) = st.forced_masked(&flag, pkg);
        if !ctx.forced && (forced || masked || arch.contains(&flag)) {
            continue;
        }
        let on = st.final_for(&flag, pkg);
        let was = installed.as_ref().is_some_and(|u| u.contains(&flag));
        let restricted = if masked {
            Some('M')
        } else {
            forced.then_some('F')
        };
        let desc = locals
            .iter()
            .find(|l| l.cp == e.cp() && l.flag == flag)
            .map(|l| l.desc.clone())
            .or_else(|| descs.get(&flag).cloned())
            .unwrap_or_else(|| "<unknown>".to_string());
        rows.push((flag, on, was, restricted, desc));
    }
    rows.sort();
    rows.dedup_by(|a, b| a.0 == b.0);
    if eq.common.output == Output::Json {
        for (flag, on, was, _, desc) in &rows {
            let line = json::object(&[
                ("cpv", json::string(&e.cpv())),
                ("flag", json::string(flag)),
                ("final", on.to_string()),
                ("installed", was.to_string()),
                ("description", json::string(desc)),
            ]);
            writeln!(out, "{line}").map_err(|x| x.to_string())?;
        }
        return Ok(());
    }
    if rows.is_empty() {
        let _ = writeln!(err, "!!! No USE flags found for {}", e.cpv());
        return Ok(());
    }
    if !eq.quiet {
        let _ = writeln!(out, " * Found these USE flags for {}:", e.cpv());
    }
    let width = rows.iter().map(|r| r.0.len()).max().unwrap_or(0);
    if !eq.quiet {
        let _ = writeln!(out, " U I");
    }
    for (flag, on, was, restricted, desc) in rows {
        let line = if eq.quiet {
            let sign = if on { '+' } else { '-' };
            if restricted.is_some() {
                format!("({sign}{flag})")
            } else {
                format!("{sign}{flag}")
            }
        } else {
            let (mut u, mut i) = (if on { '+' } else { '-' }, if was { '+' } else { '-' });
            if let Some(m) = restricted {
                (u, i) = (m, m);
            }
            format!(" {u} {i} {flag:<width$} : {desc}")
        };
        let _ = writeln!(out, "{line}");
    }
    Ok(())
}

/// The `USE` the installed copy was built with: the same version, or else
/// another copy in the same slot. `None` when no such copy is installed.
fn installed_use(ctx: &Ctx, e: &Ebuild, slot: &str) -> Result<Option<BTreeSet<String>>, String> {
    let Some(db) = &ctx.db else {
        return Ok(None);
    };
    let mut same_slot = None;
    for k in db.entries()? {
        if k.category != e.category || !k.pf.starts_with(&format!("{}-", e.pn)) {
            continue;
        }
        let Some((n, ..)) = crate::applets::atom_split::split_pnv(&k.pf) else {
            continue;
        };
        if n != e.pn {
            continue;
        }
        let words = |db: &ReadDb| -> Result<BTreeSet<String>, String> {
            Ok(db
                .field(&k, "USE")?
                .split_whitespace()
                .map(str::to_string)
                .collect())
        };
        if k.pf == e.pf() {
            return Ok(Some(words(db)?));
        }
        if db.field(&k, "SLOT")?.split('/').next() == slot.split('/').next() {
            same_slot = Some(words(db)?);
        }
    }
    Ok(same_slot)
}
