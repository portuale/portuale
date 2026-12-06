//! `imlate`: packages whose newest version is not yet stable (or keyworded)
//! on the main architecture although the target architecture has it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::time::SystemTime;

use super::args;
use super::treekw::{Keywords, Kw, arch_list, groups, maintainers, read_xml};
use crate::applets::equery::vis::Vis;
use crate::common::Common;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: imlate [-m ARCH] [-t ARCH] [--mtime DAYS] [-s] [-k] [-M MAINTAINER] [-C CATEGORIES] [-f FILE] [package]...  : find packages that are late on an architecture
  -f, --file FILE        write the result into FILE [stdout]
  -m, --main ARCH        set the main architecture [amd64]
  -t, --target ARCH      set the target architecture [x86]
  --mtime DAYS           minimum age of the ebuild in days [30]
  -s, --stable           show only stable candidates
  -k, --keyword          show only keyword candidates (-s and -k together is the default)
  -M, --maintainer M     show only packages of that maintainer
  -C, --category, --categories CATS  only these categories (comma separated)
  --version              show the version
  -h, --help             show this help";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "f",
    "file",
    "m",
    "main",
    "t",
    "target",
    "mtime",
    "s",
    "stable",
    "k",
    "keyword",
    "M",
    "maintainer",
    "C",
    "category",
    "categories",
    "version",
];

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "imlate: {msg}");
    crate::EXIT_ERROR
}

/// A candidate: `(best version of the target, our newest stable version)`.
type Found = BTreeMap<String, BTreeMap<String, (String, String)>>;

/// Runs `imlate`.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(
        argv,
        &[
            "f",
            "file",
            "m",
            "main",
            "t",
            "target",
            "mtime",
            "M",
            "maintainer",
            "C",
            "category",
            "categories",
        ],
    ) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if p.has(&["version"]) {
        let _ = writeln!(out, "imlate (sestante)");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of imlate"));
    }
    let mtime: i64 = match p.value(&["mtime"]).map(str::parse) {
        Some(Ok(n)) => n,
        Some(Err(_)) => return fail(err, "--mtime needs a number of days"),
        None => 30,
    };
    let tree = match Tree::open(&common.root) {
        Ok(t) => t,
        Err(e) => return fail(err, &e),
    };
    let all = tree.ebuilds();
    let archs = arch_list(&all);
    let vis = Vis::load_repository_only(&common.root, &all);
    let (main, target) = resolve_archs(
        p.value(&["m", "main"]).unwrap_or("amd64"),
        p.value(&["t", "target"]).unwrap_or("x86"),
        &vis.accept_keywords(),
    );
    let main_base = main.trim_start_matches('~');
    if !archs.iter().any(|a| a == main_base) {
        return fail(err, "invalid MAIN ARCH defined!");
    }
    if !archs.iter().any(|a| a == target.trim_start_matches('~')) {
        return fail(err, "invalid TARGET ARCH defined!");
    }
    let (mut want_stable, mut want_keyword) = (p.has(&["s", "stable"]), p.has(&["k", "keyword"]));
    if !want_stable && !want_keyword {
        (want_stable, want_keyword) = (true, true);
    }
    let cats: Vec<String> = p
        .value(&["C", "category", "categories"])
        .map(|c| {
            c.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let known = categories(&all);
    for c in &cats {
        if !known.contains(c) {
            return fail(err, &format!("invalid category for -C switch '{c}'"));
        }
    }
    let maint = p.value(&["M", "maintainer"]);
    let sel = Sel {
        main: main_base,
        main_testing: main.starts_with('~'),
        target: &target,
        mtime,
        vis: &vis,
    };
    let (mut found, mut n_stable, mut n_keyword): (Found, usize, usize) = (Found::new(), 0, 0);
    for g in groups(&all) {
        let first = g[0];
        let known = p.pos.is_empty() || p.pos.iter().any(|a| *a == first.cp() || *a == first.pn);
        if !known || (!cats.is_empty() && !cats.contains(&first.category)) {
            continue;
        }
        if let Some(m) = maint
            && !is_maintainer(m, first)
        {
            continue;
        }
        for c in late(&g, &sel) {
            let slot = if c.slot == "0" {
                String::new()
            } else {
                format!(":{}", c.slot)
            };
            if c.testing && want_stable {
                n_stable += 1;
                found
                    .entry(first.category.clone())
                    .or_default()
                    .insert(format!("{}{slot}", first.pn), (c.version, c.ours));
            } else if !c.testing && want_keyword {
                n_keyword += 1;
                found
                    .entry(first.category.clone())
                    .or_default()
                    .insert(format!("~{}{slot}", first.pn), (c.version, c.ours));
            }
        }
    }
    let text = report(
        &main,
        &found,
        (want_stable, want_keyword),
        (n_stable, n_keyword),
    );
    match p.value(&["f", "file"]) {
        None | Some("stdout") => {
            let _ = out.write_all(text.as_bytes());
        }
        Some("stderr") => {
            let _ = err.write_all(text.as_bytes());
        }
        Some(f) => {
            if let Err(e) = fs::write(f, text) {
                return fail(err, &format!("{f}: {e}"));
            }
        }
    }
    0
}

struct Sel<'a> {
    /// The main architecture without a leading `~`.
    main: &'a str,
    /// `-m ~ARCH`: the main architecture accepts testing keywords too.
    main_testing: bool,
    target: &'a str,
    mtime: i64,
    vis: &'a Vis,
}

struct Late {
    slot: String,
    version: String,
    ours: String,
    /// `~main` (a stable candidate) rather than no keyword (a keyword candidate).
    testing: bool,
}

/// Whether `maintainer` (comma separated e-mail starts) names a maintainer of the package.
fn is_maintainer(maintainer: &str, e: &Ebuild) -> bool {
    let emails = read_xml(e).map(|x| maintainers(&x)).unwrap_or_default();
    if emails.is_empty() {
        return maintainer.is_empty();
    }
    emails
        .iter()
        .any(|a| maintainer.split(',').any(|c| a.starts_with(c)))
}

/// The late versions of one package; `g` is oldest first.
fn late(g: &[&Ebuild], s: &Sel) -> Vec<Late> {
    let target = s.target.trim_start_matches('~');
    let with_testing = s.target.starts_with('~');
    let info: Vec<(&Ebuild, Keywords, String)> = g
        .iter()
        .map(|e| {
            let m = e.metadata();
            (
                *e,
                Keywords::parse(m.get("KEYWORDS").map_or("", String::as_str)),
                full_slot(&m),
            )
        })
        .filter(|(e, _, _)| s.vis.status(e, &e.metadata()).mask.is_none())
        .collect();
    // The best version of each slot the target arch can see.
    let mut best: BTreeMap<&str, &(&Ebuild, Keywords, String)> = BTreeMap::new();
    for i in &info {
        let seen = match i.1.written(target) {
            Kw::Stable => true,
            Kw::Testing => with_testing,
            _ => false,
        };
        if seen {
            best.insert(&i.2, i);
        }
    }
    let mut v = Vec::new();
    for (slot, (e, kw, _)) in best.iter().map(|(s, i)| (*s, *i)) {
        let testing = match kw.written(s.main) {
            Kw::Stable | Kw::Minus => continue,
            Kw::Testing => true,
            Kw::None if kw.has_star() => continue,
            Kw::None => false,
        };
        if testing && age_days(e) < s.mtime {
            continue;
        }
        let ours = info
            .iter()
            .filter(|(_, k, sl)| {
                let ours = match k.written(s.main) {
                    Kw::Stable => true,
                    Kw::Testing => s.main_testing,
                    _ => false,
                };
                ours && (slot == "0" || sl == slot)
            })
            .map(|(e, _, _)| e.pv.clone())
            .next_back()
            .unwrap_or_default();
        if !ours.is_empty() && portage_versions::vercmp(&ours, &e.pv).unwrap_or(0) >= 0 {
            continue;
        }
        v.push(Late {
            slot: slot.to_string(),
            version: e.pv.clone(),
            ours,
            testing,
        });
    }
    v
}

/// Replaces `auto` in `-m` and `-t`. Main is the first stable word of
/// `accept` (else the first word without its `~`) and target is `~` and that
/// main; with no `ACCEPT_KEYWORDS` they stay `amd64` and `x86`.
fn resolve_archs(main: &str, target: &str, accept: &[String]) -> (String, String) {
    let auto_main = accept
        .iter()
        .find(|w| !w.starts_with('~') && !w.starts_with('-'))
        .or_else(|| accept.first())
        .map(|w| w.trim_start_matches('~').to_string());
    let main = match (main, &auto_main) {
        ("auto", Some(m)) => m.clone(),
        ("auto", None) => "amd64".to_string(),
        (m, _) => m.to_string(),
    };
    let target = match (target, &auto_main) {
        ("auto", Some(_)) => format!("~{}", main.trim_start_matches('~')),
        ("auto", None) => "x86".to_string(),
        (t, _) => t.to_string(),
    };
    (main, target)
}

/// The categories `-C` accepts: every repository's `profiles/categories`
/// and the categories the tree has ebuilds in.
fn categories(all: &[Ebuild]) -> BTreeSet<String> {
    let mut known: BTreeSet<String> = all.iter().map(|e| e.category.clone()).collect();
    let locations: BTreeSet<&std::path::Path> = all.iter().map(|e| e.location.as_path()).collect();
    for loc in locations {
        let text = fs::read_to_string(loc.join("profiles/categories")).unwrap_or_default();
        known.extend(
            text.lines()
                .map(|l| l.split('#').next().unwrap_or("").trim())
                .filter(|w| !w.is_empty())
                .map(str::to_string),
        );
    }
    known
}

/// The whole `SLOT` value, sub-slot included, `0` when the ebuild has none.
fn full_slot(meta: &std::collections::HashMap<String, String>) -> String {
    meta.get("SLOT").map_or("0", String::as_str).to_string()
}

/// Days since the ebuild file was last changed.
fn age_days(e: &Ebuild) -> i64 {
    let modified = fs::metadata(e.path())
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::now());
    let secs = SystemTime::now()
        .duration_since(modified)
        .map_or(0, |d| d.as_secs());
    i64::try_from(secs / 86400).unwrap_or(i64::MAX)
}

fn fill(width: usize, s: &str) -> String {
    format!("{s:<width$}")
}

fn report(main: &str, found: &Found, want: (bool, bool), n: (usize, usize)) -> String {
    // The columns are at least as wide as their headings.
    let mut col1 = "category/package[:SLOT])".len() + 1;
    let mut col2 = "our version".len() + 1;
    for (cat, pkgs) in found {
        for (pkg, (_, ours)) in pkgs {
            col1 = col1.max(cat.len() + 1 + pkg.len() + 1);
            col2 = col2.max(ours.len() + 1);
        }
    }
    let count = match want {
        (true, true) => format!("{} Stable and {} Keyword(~)", n.0, n.1),
        (true, false) => format!("{} Stable", n.0),
        _ => format!("{} Keyword(~)", n.1),
    };
    let header = format!("{count} candidates for 'gentoo' on '{main}'");
    let helper = format!(
        "{}{}best version",
        fill(col1, "category/package[:SLOT])"),
        fill(col2, "our version")
    );
    let now = chrono::Utc::now().format("%a %b %d %H:%M:%S GMT %Y");
    let bar = "=".repeat(header.len());
    let mut o = format!(
        "Generated on: {now}\n{bar}\n{header}\n{bar}\n\n{helper}\n{}\n",
        "-".repeat(helper.len())
    );
    for (cat, pkgs) in found {
        for (pkg, (best, ours)) in pkgs {
            o.push_str(&format!(
                "{}{}{best}\n",
                fill(col1, &format!("{cat}/{pkg}")),
                fill(col2, ours)
            ));
        }
    }
    o
}
