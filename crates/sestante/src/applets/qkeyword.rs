//! `qkeyword`: keyword queries over the tree, one action per run.

use std::io::Write;

use super::args::{self, Parsed};
use super::atom_split::Split;
use super::equery::vis::Vis;
use super::format::expand;
use super::treekw::{Keywords, Kw, arch_list, groups, maintainers, read_xml, slot_of, system_arch};
use crate::common::{Common, Output};
use crate::json;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: qkeyword [-p NAME] [-c CATEGORY] [-m MAINTAINER] [-F FORMAT] [-v] [-q] <-a|-n|-i|-d|-t|-S|-T|-s|-A> [ARCH]  : list packages by keyword";
const KNOWN: &[&str] = &[
    "p",
    "matchpkg",
    "c",
    "matchcat",
    "m",
    "matchmaint",
    "A",
    "showarch",
    "i",
    "imlate",
    "d",
    "dropped",
    "t",
    "needsstable",
    "s",
    "stats",
    "a",
    "all",
    "n",
    "not",
    "S",
    "stable",
    "T",
    "testing",
    "F",
    "format",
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
const ACTIONS: &[(char, &str)] = &[
    ('i', "imlate"),
    ('d', "dropped"),
    ('t', "needsstable"),
    ('s', "stats"),
    ('a', "all"),
    ('n', "not"),
    ('S', "stable"),
    ('T', "testing"),
];

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qkeyword: {msg}");
    crate::EXIT_ERROR
}

/// One version of a package with what is needed to judge it.
struct Ver<'a> {
    e: &'a Ebuild,
    kw: Keywords,
}

struct Ctx<'a> {
    archs: &'a [String],
    arch: &'a str,
    output: Output,
    fmt: &'a str,
    verbose: bool,
    vis: Vis,
}

/// Runs `qkeyword`; 0 when something was printed, 1 when nothing was.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(
        argv,
        &[
            "p",
            "matchpkg",
            "c",
            "matchcat",
            "m",
            "matchmaint",
            "F",
            "format",
        ],
    ) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "qkeyword", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qkeyword"));
    }
    let named: Vec<char> = ACTIONS
        .iter()
        .filter(|(c, l)| p.has(&[&c.to_string(), l]))
        .map(|(c, _)| *c)
        .collect();
    let show_arch = p.has(&["A", "showarch"]);
    if named.len() > 1 || p.pos.len() > 1 || (named.is_empty() && !show_arch) {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let arch = p.pos.first().cloned().or_else(|| system_arch(&common.root));
    if show_arch {
        return match arch {
            Some(a) => {
                let _ = writeln!(out, "{a}");
                0
            }
            None => fail(err, "no architecture: name one or set a profile"),
        };
    }
    let action = named[0];
    let tree = match Tree::open(&common.root) {
        Ok(t) => t,
        Err(e) => return fail(err, &e),
    };
    let all = tree.ebuilds();
    let archs = arch_list(&all);
    let arch = arch.unwrap_or_default();
    if action != 's' {
        if arch.is_empty() {
            return fail(err, "no architecture: name one or set a profile");
        }
        if !archs.contains(&arch) {
            return fail(
                err,
                &format!("{arch} is not an architecture of the repositories"),
            );
        }
    }
    let fmt = p.value(&["F", "format"]).unwrap_or("%[CATEGORY]%[PF]");
    let ctx = Ctx {
        archs: &archs,
        arch: &arch,
        output: common.output,
        fmt,
        verbose: p.has(&["v", "verbose"]),
        vis: Vis::load(&common.root, &all),
    };
    let mut hits = 0;
    let mut stats = Stats::new(archs.len());
    for g in groups(&all) {
        let first = g[0];
        if !wanted(&p, first) {
            continue;
        }
        let mut vers: Vec<Ver> = g
            .iter()
            .map(|e| Ver {
                e,
                kw: Keywords::parse(e.metadata().get("KEYWORDS").map_or("", String::as_str)),
            })
            .collect();
        vers.reverse();
        if action == 's' {
            stats.add(&vers, &archs, &first.category);
            continue;
        }
        match walk(action, &vers, &ctx) {
            Ok(lines) => {
                for l in lines {
                    hits += 1;
                    let _ = writeln!(out, "{l}");
                }
            }
            Err(m) => return fail(err, &m),
        }
    }
    if action == 's' {
        stats.print(&archs, out);
        return 0;
    }
    u8::from(hits == 0)
}

/// Whether the package passes `-p`, `-c` and `-m`.
fn wanted(p: &Parsed, e: &Ebuild) -> bool {
    if let Some(c) = p.value(&["c", "matchcat"])
        && c != e.category
    {
        return false;
    }
    if let Some(n) = p.value(&["p", "matchpkg"]) {
        let (cat, pn) = n.split_once('/').map_or((None, n), |(c, n)| (Some(c), n));
        if pn != e.pn || cat.is_some_and(|c| c != e.category) {
            return false;
        }
    }
    if let Some(m) = p.value(&["m", "matchmaint"]) {
        return read_xml(e).is_some_and(|x| maintainers(&x).iter().any(|a| a == m));
    }
    true
}

/// The output lines of one action for one package; `vers` is newest first.
fn walk(action: char, vers: &[Ver], c: &Ctx) -> Result<Vec<String>, String> {
    let status = |v: &Ver| v.kw.get(c.arch);
    let others = |v: &Ver| {
        c.archs
            .iter()
            .any(|a| matches!(v.kw.get(a), Kw::Stable | Kw::Testing))
    };
    let mut lines = Vec::new();
    match action {
        'a' | 'n' | 'i' | 'S' | 'T' => {
            for v in vers {
                let hit = match action {
                    'a' => matches!(status(v), Kw::Stable | Kw::Testing),
                    'n' => matches!(status(v), Kw::None | Kw::Minus) && others(v),
                    'i' => {
                        status(v) == Kw::Testing
                            && c.archs.iter().any(|a| v.kw.get(a) == Kw::Stable)
                    }
                    'S' => status(v) == Kw::Stable,
                    _ => status(v) == Kw::Testing,
                };
                if !hit {
                    continue;
                }
                if matches!(action, 'S' | 'T') {
                    let meta = v.e.metadata();
                    let slot = slot_of(&meta);
                    if let Some(m) = c.vis.status(v.e, &meta).mask {
                        if c.verbose {
                            lines.push(format!(
                                "masked by {}: {}",
                                m.atom,
                                format_atom(c, v.e, &slot)?
                            ));
                        }
                        continue;
                    }
                    lines.push(if c.output == Output::Json {
                        row_json(c, v)
                    } else {
                        format_atom(c, v.e, &slot)?
                    });
                } else {
                    lines.push(row(c, v));
                }
                break;
            }
        }
        'd' => {
            // The newest version without the arch while others have it, if an
            // older version still has it: the keyword was dropped.
            let mut candidate: Option<&Ver> = None;
            for v in vers {
                match status(v) {
                    Kw::Minus => {}
                    Kw::Stable | Kw::Testing => {
                        if let Some(cv) = candidate {
                            lines.push(row(c, cv));
                        }
                        break;
                    }
                    Kw::None => {
                        if candidate.is_none() && others(v) {
                            candidate = Some(v);
                        }
                    }
                }
            }
        }
        _ => {
            // The newest keyworded version is only ~arch.
            if let Some(v) = vers
                .iter()
                .find(|v| matches!(status(v), Kw::Stable | Kw::Testing))
                && status(v) == Kw::Testing
            {
                lines.push(row(c, v));
            }
        }
    }
    Ok(lines)
}

fn format_atom(c: &Ctx, e: &Ebuild, slot: &str) -> Result<String, String> {
    let atom = Split::parse(&format!("{}:{slot}::{}", e.cpv(), e.repo))?;
    Ok(expand(c.fmt, &atom))
}

/// `cat/pf +arch ~arch ...`, the keywords of one version in architecture order.
fn row(c: &Ctx, v: &Ver) -> String {
    if c.output == Output::Json {
        return row_json(c, v);
    }
    let mut s = format!("{} ", v.e.cpv());
    for a in c.archs {
        match v.kw.get(a) {
            Kw::Stable => s.push_str(&format!("+{a} ")),
            Kw::Testing => s.push_str(&format!("~{a} ")),
            _ => {}
        }
    }
    s
}

fn row_json(c: &Ctx, v: &Ver) -> String {
    let mut kws = Vec::new();
    for a in c.archs {
        match v.kw.get(a) {
            Kw::Stable => kws.push(json::string(a)),
            Kw::Testing => kws.push(json::string(&format!("~{a}"))),
            _ => {}
        }
    }
    json::object(&[
        ("atom", json::string(&v.e.cpv())),
        ("repository", json::string(&v.e.repo)),
        ("keywords", json::array(&kws)),
    ])
}

/// What `-s` counts: ebuilds, packages, categories and per-arch totals.
struct Stats {
    categories: Vec<String>,
    packages: usize,
    ebuilds: usize,
    stable: Vec<usize>,
    testing: Vec<usize>,
}

impl Stats {
    fn new(n: usize) -> Stats {
        Stats {
            categories: Vec::new(),
            packages: 0,
            ebuilds: 0,
            stable: vec![0; n],
            testing: vec![0; n],
        }
    }

    fn add(&mut self, vers: &[Ver], archs: &[String], category: &str) {
        if !self.categories.iter().any(|c| c == category) {
            self.categories.push(category.to_string());
        }
        self.packages += 1;
        self.ebuilds += vers.len();
        for (i, a) in archs.iter().enumerate() {
            if vers.iter().any(|v| v.kw.get(a) == Kw::Stable) {
                self.stable[i] += 1;
            } else if vers.iter().any(|v| v.kw.get(a) == Kw::Testing) {
                self.testing[i] += 1;
            }
        }
    }

    fn print(&self, archs: &[String], out: &mut dyn Write) {
        let bar = "-".repeat(25);
        let _ = writeln!(out, "+{bar}+\n|   general statistics    |\n+{bar}+");
        for (name, n) in [
            ("architectures", archs.len()),
            ("categories", self.categories.len()),
            ("packages", self.packages),
            ("ebuilds", self.ebuilds),
        ] {
            let _ = writeln!(out, "| {name:>13} | {n:>7} |");
        }
        let w = archs.iter().map(String::len).max().unwrap_or(0).max(12);
        let wide = "-".repeat(w + 46);
        let _ = writeln!(out, "+{bar}+\n");
        let _ = writeln!(out, "+{wide}+");
        let _ = writeln!(
            out,
            "|{:w$}keyword distribution                          |",
            ""
        );
        let _ = writeln!(out, "+{wide}+");
        let _ = writeln!(
            out,
            "| {:>w$} |{:>8} |{:>8} |{:>8} | {:>8} |",
            "architecture", "stable", "~arch", "total", "total/#pkgs"
        );
        let _ = writeln!(
            out,
            "| {:>w$} |         |{:>8} |         |             |",
            "", "only"
        );
        let _ = writeln!(out, "+{wide}+");
        for (i, a) in archs.iter().enumerate() {
            let total = self.stable[i] + self.testing[i];
            let pct = if self.packages == 0 {
                0.0
            } else {
                100.0 * total as f64 / self.packages as f64
            };
            let _ = writeln!(
                out,
                "| {a:>w$} |{:>8} |{:>8} |{:>8} |{pct:>11.2}% |",
                self.stable[i], self.testing[i], total
            );
        }
        let _ = writeln!(out, "+{wide}+");
    }
}
