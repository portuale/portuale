//! `eshowkw`: the keywords of every version of a package as a table.
//! `equery keywords` shows the same table.

use std::collections::HashSet;
use std::io::{IsTerminal, Write};

use super::args;
use super::atom_split::Split;
use super::eixview::paint;
use super::equery::vis::Vis;
use super::treekw::{Keywords, Kw, groups, table_arches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: eshowkw [-a ARCH[,ARCH...]] [-A {top,bottom}] [-T {archlist,versionlist}] [-B] [-C] [-P] [-O] [-S] [-v] <package>...  : show the keywords of each version of a package";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "a",
    "arch",
    "A",
    "align",
    "T",
    "top-position",
    "B",
    "bold",
    "C",
    "color",
    "P",
    "prefix",
    "O",
    "overlays",
    "S",
    "ignore-slot",
    "v",
    "version",
];

/// The header alignment: letters read from the first row (`Top`) or end on the last one.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Align {
    Top,
    Bottom,
}

/// Which axis the table is transposed on.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Layout {
    Archlist,
    Versions,
}

/// What the table shows.
pub(crate) struct Opts<'a> {
    /// The command's name, for messages.
    pub who: &'a str,
    /// Only these architectures; empty for all.
    pub archs: Vec<String>,
    /// Prefix architectures too.
    pub prefix: bool,
    /// Redundancy is judged over all slots together.
    pub ignore_slot: bool,
    /// Whether the header reads from the top.
    pub align: Align,
    /// Whether versions go across the top instead of the arches.
    pub layout: Layout,
    /// Every other column in bold, when coloured.
    pub bold: bool,
    /// Colour (the bold medium) is on: forced, or a terminal without `NO_COLOR`.
    pub colour: bool,
}

/// Runs `eshowkw`.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    run_as("eshowkw", common, argv, out, err)
}

/// Runs the table command under the name `who` (`equery keywords` shares it).
pub(crate) fn run_as(
    who: &str,
    common: &Common,
    argv: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let p = match args::parse(argv, &["a", "arch", "A", "align", "T", "top-position"]) {
        Ok(p) => p,
        Err(e) => return fail(err, who, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if p.has(&["v", "version"]) {
        let _ = writeln!(out, "{who} (sestante) {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, who, &format!("{bad} is not an option of this command"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let align = match p.value(&["A", "align"]) {
        None | Some("bottom") => Align::Bottom,
        Some("top") => Align::Top,
        Some(_) => {
            let _ = writeln!(err, "{USAGE}");
            return crate::EXIT_ERROR;
        }
    };
    let layout = match p.value(&["T", "top-position"]) {
        None | Some("archlist") => Layout::Archlist,
        Some("versionlist") => Layout::Versions,
        Some(_) => {
            let _ = writeln!(err, "{USAGE}");
            return crate::EXIT_ERROR;
        }
    };
    let opts = Opts {
        who,
        archs: p
            .value(&["a", "arch"])
            .map(|v| v.split(',').map(str::to_string).collect())
            .unwrap_or_default(),
        prefix: p.has(&["P", "prefix"]),
        ignore_slot: p.has(&["S", "ignore-slot"]),
        align,
        layout,
        bold: p.has(&["B", "bold"]),
        colour: p.has(&["C", "color"])
            || (std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()),
    };
    query(common, &p.pos, &opts, out, err)
}

fn fail(err: &mut dyn Write, who: &str, msg: &str) -> u8 {
    let _ = writeln!(err, "{who}: {msg}");
    crate::EXIT_ERROR
}

/// Shows the table of each package in `names`; 1 when one is unknown.
pub(crate) fn query(
    common: &Common,
    names: &[String],
    o: &Opts,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let tree = match Tree::open(&common.root) {
        Ok(t) => t,
        Err(e) => return fail(err, o.who, &e),
    };
    let all = tree.ebuilds();
    let installed = installed(common);
    let vis = Vis::load(&common.root, &all);
    let mut arches = table_arches(&all, o.prefix);
    let wanted: Vec<String> = arches
        .iter()
        .filter(|a| o.archs.contains(a))
        .cloned()
        .collect();
    if !wanted.is_empty() {
        arches = wanted;
    }
    for name in names {
        let cp = match resolve(&all, name) {
            Ok(cp) => cp,
            Err(m) => {
                let _ = writeln!(err, "{m}");
                return 1;
            }
        };
        let mut vers: Vec<&Ebuild> = groups(&all)
            .into_iter()
            .filter(|g| g[0].cp() == cp)
            .flatten()
            .collect();
        vers.sort_by(|a, b| {
            portage_versions::vercmp(&a.pv, &b.pv)
                .unwrap_or(0)
                .cmp(&0)
                .then_with(|| a.repo.cmp(&b.repo))
        });
        let rows = rows(&vers, &installed, &vis, o.ignore_slot);
        if common.output == Output::Json {
            for r in &rows {
                let kws: Vec<(&str, String)> = arches
                    .iter()
                    .map(|a| (a.as_str(), json::string(&cell(&r.kw, a).to_string())))
                    .collect();
                let _ = writeln!(
                    out,
                    "{}",
                    json::object(&[
                        ("package", json::string(&cp)),
                        ("version", json::string(&r.e.pv)),
                        ("slot", json::string(&r.slot)),
                        ("repository", json::string(&r.e.repo)),
                        ("eapi", json::string(&r.eapi)),
                        ("installed", r.installed.to_string()),
                        ("masked", r.masked.to_string()),
                        ("redundant", r.redundant.to_string()),
                        ("keywords", json::object(&kws)),
                    ])
                );
            }
        } else {
            let _ = write!(out, "{}", render(&cp, &arches, &rows, o));
        }
    }
    0
}

/// The installed `category/pf::repo` strings; empty when the database cannot be read.
fn installed(common: &Common) -> HashSet<String> {
    let mut s = HashSet::new();
    if let Ok(db) = ReadDb::open(common)
        && let Ok(keys) = db.entries()
    {
        for k in keys {
            let repo = db.field(&k, "repository").unwrap_or_default();
            s.insert(format!("{}/{}::{}", k.category, k.pf, repo.trim()));
        }
    }
    s
}

/// The `category/name` a command-line name stands for.
fn resolve(all: &[Ebuild], name: &str) -> Result<String, String> {
    let bad = || format!("No such package \"{name}\"");
    let a = Split::parse(name).map_err(|_| bad())?;
    let mut cps: Vec<String> = all
        .iter()
        .filter(|e| e.pn == a.pn && a.category.as_ref().is_none_or(|c| *c == e.category))
        .map(Ebuild::cp)
        .collect();
    cps.dedup();
    match cps.len() {
        0 => Err(bad()),
        1 => Ok(cps.remove(0)),
        _ => Err(format!(
            "Ambiguous package name \"{name}\".\nPossibilities: {}",
            cps.join(", ")
        )),
    }
}

/// One version of the package.
struct Row<'a> {
    e: &'a Ebuild,
    kw: Keywords,
    slot: String,
    eapi: String,
    installed: bool,
    masked: bool,
    redundant: bool,
}

fn rows<'a>(
    vers: &[&'a Ebuild],
    installed: &HashSet<String>,
    vis: &Vis,
    ignore_slot: bool,
) -> Vec<Row<'a>> {
    let mut rows: Vec<Row> = vers
        .iter()
        .map(|e| {
            let m = e.metadata();
            let slot = m.get("SLOT").cloned().unwrap_or_else(|| "0".into());
            Row {
                e,
                kw: Keywords::parse(m.get("KEYWORDS").map_or("", String::as_str)),
                eapi: m.get("EAPI").cloned().unwrap_or_default(),
                installed: installed.contains(&format!("{}::{}", e.cpv(), e.repo))
                    || installed.contains(&format!("{}::", e.cpv())),
                masked: vis.status(e, &m).mask.is_some(),
                slot,
                redundant: false,
            }
        })
        .collect();
    let words: Vec<Vec<String>> = vers
        .iter()
        .map(|e| {
            let m = e.metadata();
            m.get("KEYWORDS")
                .map_or("", String::as_str)
                .split_whitespace()
                .filter(|w| !w.starts_with('-'))
                .map(str::to_string)
                .collect()
        })
        .collect();
    for i in 0..rows.len() {
        let rest = (i + 1..rows.len())
            .filter(|&j| ignore_slot || rows[j].slot == rows[i].slot)
            .map(|j| (&words[j], rows[j].masked));
        rows[i].redundant = shadowed(&words[i], rest);
    }
    rows
}

/// Whether newer versions (`rest`, unmasked ones with keywords) cover every
/// keyword of `own`; a stable `arch` of the newer one covers a `~arch` too.
fn shadowed<'a>(own: &[String], rest: impl Iterator<Item = (&'a Vec<String>, bool)>) -> bool {
    let mut left: Vec<&String> = own.iter().collect();
    for (new, masked) in rest {
        if !new.is_empty() && !masked {
            left.retain(|k| {
                !new.contains(*k)
                    && !k
                        .strip_prefix('~')
                        .is_some_and(|a| new.iter().any(|n| n == a))
            });
        }
        if left.is_empty() {
            return true;
        }
    }
    false
}

/// The table character of one architecture.
fn cell(k: &Keywords, arch: &str) -> char {
    match k.written(arch) {
        Kw::Testing => '~',
        Kw::Minus => '-',
        Kw::Stable => '+',
        Kw::None if k.has_star() => '*',
        Kw::None => 'o',
    }
}

/// The table, transposed when `-T versionlist` asks for versions across the top.
fn render(cp: &str, arches: &[String], rows: &[Row], o: &Opts) -> String {
    match o.layout {
        Layout::Archlist => arch_table(cp, arches, rows, o),
        Layout::Versions => version_table(cp, arches, rows, o),
    }
}

/// Whether the bold wash reaches `s`: only `-B` with colour, as in `eshowkw`.
fn wash(o: &Opts, on: bool, s: &str) -> String {
    paint(o.bold && o.colour && on, s)
}

/// The version column: `[M]`/`[I]` flags, then the version, revisions lined up.
fn version_strings(rows: &[Row]) -> Vec<String> {
    let rev_len = rows
        .iter()
        .map(|r| r.e.pv.split_once("-r").map_or(0, |(_, r)| r.len() + 2))
        .max()
        .unwrap_or(0);
    rows.iter()
        .map(|r| {
            let own = r.e.pv.split_once("-r").map_or(0, |(_, r)| r.len() + 2);
            let flags = format!(
                "{}{}",
                if r.masked { "[M]" } else { "" },
                if r.installed { "[I]" } else { "" }
            );
            format!("{flags}{}{}", r.e.pv, " ".repeat(rev_len - own))
        })
        .collect()
}

/// The table: one column per architecture, then eapi, unused and slot, then the repository.
fn arch_table(cp: &str, arches: &[String], rows: &[Row], o: &Opts) -> String {
    let versions = version_strings(rows);
    let vw = versions.iter().map(String::len).max().unwrap_or(0);
    let ew = rows.iter().map(|r| r.eapi.len()).max().unwrap_or(1).max(1);
    // The slot is written on the first row of each run of equal slots.
    let slots: Vec<String> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            if i > 0 && rows[i - 1].slot == r.slot {
                String::new()
            } else {
                r.slot.clone()
            }
        })
        .collect();
    let sw = slots.iter().map(String::len).max().unwrap_or(0).max(1);
    let rw = rows
        .iter()
        .map(|r| r.e.repo.len())
        .max()
        .unwrap_or(0)
        .max(1);
    let height = arches
        .iter()
        .map(String::len)
        .chain([4, 6, 4, 4])
        .max()
        .unwrap_or(6);
    // A header word reads downwards, ending on the last header line;
    // `-A top` reads from the first line instead.
    // A dash reads as a bar when turned, as in `eshowkw`.
    let letter = |w: &str, line: usize| {
        let c = match o.align {
            Align::Bottom => w.chars().nth((line + w.len()).checked_sub(height)?),
            Align::Top => w.chars().nth(line),
        }?;
        Some(if c == '-' { '|' } else { c })
    };
    // `-B` bolds the even arch columns and, of the single words, `unused`
    // with an odd arch count (`eapi` and `slot` with an even one) and `repo`
    // always; the words come after one separator, `repo` after a fresh one.
    // Portage: display_pretty.py, `string_rotator.__getChar`.
    let n = arches.len();
    let even = |i: usize| o.bold && i.is_multiple_of(2);
    let mut text = format!("Keywords for {cp}:\n");
    for line in 0..height {
        let cells: Vec<String> = arches
            .iter()
            .enumerate()
            .map(|(j, a)| wash(o, even(j), &letter(a, line).unwrap_or(' ').to_string()))
            .collect();
        let pad = |w: &str, width: usize, bold: bool| {
            let s = format!(
                "{:<width$}",
                letter(w, line).map_or(String::new(), |c| c.to_string())
            );
            wash(o, bold, &s)
        };
        text.push_str(&format!(
            "{} |{}| {} {} {} | {}\n",
            " ".repeat(vw),
            group(&cells),
            pad("eapi", ew, even(n)),
            pad("unused", 1, even(n + 1)),
            pad("slot", sw, even(n + 2)),
            wash(o, true, &letter("repo", line).unwrap_or(' ').to_string())
        ));
    }
    let acw = (arches.len() * 2).max(1) + 1;
    let rule = format!(
        "{}+{}+{}+{}\n",
        "-".repeat(vw + 1),
        "-".repeat(acw),
        "-".repeat(ew + sw + 5),
        "-".repeat(rw + 1)
    );
    text.push_str(&rule);
    for (i, r) in rows.iter().enumerate() {
        if i > 0 && rows[i - 1].slot != r.slot {
            text.push_str(&rule);
        }
        let cells: Vec<String> = arches
            .iter()
            .enumerate()
            .map(|(j, a)| wash(o, even(j), &cell(&r.kw, a).to_string()))
            .collect();
        // `-A top` left aligns the versions, bottom right aligns them.
        let version = match o.align {
            Align::Top => format!("{:<vw$}", versions[i]),
            Align::Bottom => format!("{:>vw$}", versions[i]),
        };
        text.push_str(&format!(
            "{version} |{}| {:<ew$} {} {:<sw$} | {}\n",
            group(&cells),
            r.eapi,
            if r.redundant { '#' } else { 'o' },
            slots[i],
            r.e.repo
        ));
    }
    text
}

/// The cells of a column group as the table writes them: spaced, with a space on each side.
fn group(cells: &[String]) -> String {
    format!(" {} ", cells.join(" "))
}

/// The transposed table: versions across the top, arches down the side.
///
/// Portage rotates the version rows over the side labels
/// (`eshowkw/__init__.py`, `process_display` with another `topper`); the shape
/// that falls out is one value column per version, the versions rotated where
/// the header was, the `repo` values still upright, and a rule after the
/// header, the arches and the slot row. Several slots still print an aligned
/// table, but without the host's extra rules in the version columns.
fn version_table(cp: &str, arches: &[String], rows: &[Row], o: &Opts) -> String {
    let vers = version_strings(rows);
    let vw = vers.iter().map(String::len).max().unwrap_or(0);
    let pad_v = |s: &str| match o.align {
        Align::Top => format!("{s:<vw$}"),
        Align::Bottom => format!("{:>vw$}", s),
    };
    let pv: Vec<Vec<char>> = vers.iter().map(|v| pad_v(v).chars().collect()).collect();
    // A header position survives when some version has ink there; wholly blank
    // ones are dropped, as the rotation strips them.
    // Portage: display_pretty.py, `string_rotator.rotateContent`.
    let mut head: Vec<Vec<char>> = Vec::new();
    for p in 0..vw {
        let col: Vec<char> = pv.iter().map(|v| v[p]).collect();
        if col.iter().any(|c| *c != ' ' && *c != '|') || col.contains(&'-') {
            head.push(col);
        }
    }
    // The side labels share the header alignment; the values never do.
    let label_w = arches
        .iter()
        .map(String::len)
        .chain(["eapi", "unused", "slot", "repo"].iter().map(|s| s.len()))
        .max()
        .unwrap_or(0);
    let lab = |s: &str| match o.align {
        Align::Top => format!("{s:<label_w$}"),
        Align::Bottom => format!("{:>label_w$}", s),
    };
    let mut text = format!("Keywords for {cp}:\n");
    let corner = " ".repeat(label_w + 1);
    for col in &head {
        // `-B` bolds the even versions up here, never the cells below.
        let cells: Vec<String> = col
            .iter()
            .enumerate()
            .map(|(k, c)| wash(o, k.is_multiple_of(2), &c.to_string()))
            .collect();
        text.push_str(&format!("{corner}| {}\n", cells.join(" ")));
    }
    let rule = format!(
        "{}+{}\n",
        "-".repeat(label_w + 1),
        "-".repeat(2 * rows.len())
    );
    text.push_str(&rule);
    let side = |label: String, vals: Vec<String>| format!("{label} | {}\n", vals.join(" "));
    for a in arches {
        let vals: Vec<String> = rows.iter().map(|r| cell(&r.kw, a).to_string()).collect();
        text.push_str(&side(lab(a), vals));
    }
    text.push_str(&rule);
    text.push_str(&side(
        lab("eapi"),
        rows.iter().map(|r| r.eapi.clone()).collect(),
    ));
    text.push_str(&side(
        lab("unused"),
        rows.iter()
            .map(|r| if r.redundant { '#' } else { 'o' }.to_string())
            .collect(),
    ));
    // The slot shows on the first row of each run, as in the plain table.
    let mut slot = String::new();
    text.push_str(&side(
        lab("slot"),
        rows.iter()
            .map(|r| {
                if slot == r.slot {
                    " ".to_string()
                } else {
                    slot = r.slot.clone();
                    r.slot.clone()
                }
            })
            .collect(),
    ));
    text.push_str(&rule);
    let rw = rows
        .iter()
        .map(|r| r.e.repo.len())
        .max()
        .unwrap_or(0)
        .max(1);
    let repos: Vec<Vec<char>> = rows
        .iter()
        .map(|r| format!("{:<rw$}", r.e.repo).chars().collect())
        .collect();
    let mut named = false;
    for p in 0..rw {
        let col: Vec<char> = repos.iter().map(|r| r[p]).collect();
        if col.iter().all(|c| *c == ' ' || *c == '|') && !col.contains(&'-') {
            continue;
        }
        let label = if named {
            " ".repeat(label_w)
        } else {
            named = true;
            lab("repo")
        };
        text.push_str(&format!(
            "{label} | {}\n",
            col.iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn an_older_version_is_redundant_when_newer_ones_cover_it() {
        let newer = w("amd64 ~arm");
        let rest = || std::iter::once((&newer, false));
        assert!(shadowed(&w("amd64"), rest()));
        // A stable keyword is covered by a stable one only, a testing one by either.
        assert!(shadowed(&w("~arm"), rest()) && shadowed(&w("~amd64"), rest()));
        assert!(!shadowed(&w("arm"), rest()));
        assert!(!shadowed(&w("amd64"), std::iter::once((&newer, true))));
        assert!(!shadowed(&w("amd64"), std::iter::empty()));
    }
}
