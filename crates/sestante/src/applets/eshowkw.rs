//! `eshowkw`: the keywords of every version of a package as a table.
//! `equery keywords` shows the same table.

use std::collections::HashSet;
use std::io::Write;

use super::args;
use super::atom_split::Split;
use super::treekw::{Keywords, Kw, groups, masked_by, package_masks, table_arches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: eshowkw [-a ARCH[,ARCH...]] [-P] [-O] [-S] <package>...  : show the keywords of each version of a package";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "a",
    "arch",
    "P",
    "prefix",
    "O",
    "overlays",
    "S",
    "ignore-slot",
    "C",
    "color",
];
const LATER: &[&str] = &["A", "align", "T", "top-position", "B", "bold"];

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
    if let Some(bad) = p.unknown(KNOWN) {
        let name = bad.trim_start_matches('-');
        let why = if LATER.contains(&name) {
            "is not implemented yet"
        } else {
            "is not an option of this command"
        };
        return fail(err, who, &format!("{bad} {why}"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let opts = Opts {
        who,
        archs: p
            .value(&["a", "arch"])
            .map(|v| v.split(',').map(str::to_string).collect())
            .unwrap_or_default(),
        prefix: p.has(&["P", "prefix"]),
        ignore_slot: p.has(&["S", "ignore-slot"]),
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
    let masks = package_masks(&all);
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
        let rows = rows(&vers, &installed, &masks, o.ignore_slot);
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
            let _ = write!(out, "{}", render(&cp, &arches, &rows));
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
    masks: &[String],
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
                masked: masked_by(masks, e, slot.split('/').next().unwrap_or("0")).is_some(),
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

/// The table: one column per architecture, then eapi, unused and slot, then the repository.
fn render(cp: &str, arches: &[String], rows: &[Row]) -> String {
    let rev_len = rows
        .iter()
        .map(|r| r.e.pv.split_once("-r").map_or(0, |(_, r)| r.len() + 2))
        .max()
        .unwrap_or(0);
    let versions: Vec<String> = rows
        .iter()
        .map(|r| {
            let own = r.e.pv.split_once("-r").map_or(0, |(_, r)| r.len() + 2);
            let flags = format!(
                "{}{}",
                if r.masked { "[M]" } else { "" },
                if r.installed { "[I]" } else { "" }
            );
            format!("{flags}{}{}", r.e.pv, " ".repeat(rev_len - own))
        })
        .collect();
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
    // A header word reads downwards, ending on the last header line.
    // A dash reads as a bar when turned, as in `eshowkw`.
    let letter = |w: &str, line: usize| {
        w.chars()
            .nth((line + w.len()).checked_sub(height)?)
            .map(|c| if c == '-' { '|' } else { c })
    };
    let mut o = format!("Keywords for {cp}:\n");
    for line in 0..height {
        let cells: Vec<String> = arches
            .iter()
            .map(|a| letter(a, line).unwrap_or(' ').to_string())
            .collect();
        let pad = |w: &str, width: usize| {
            format!(
                "{:<width$}",
                letter(w, line).map_or(String::new(), |c| c.to_string())
            )
        };
        o.push_str(&format!(
            "{} |{}| {} {} {} | {}\n",
            " ".repeat(vw),
            group(&cells),
            pad("eapi", ew),
            pad("unused", 1),
            pad("slot", sw),
            letter("repo", line).unwrap_or(' ')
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
    o.push_str(&rule);
    for (i, r) in rows.iter().enumerate() {
        if i > 0 && rows[i - 1].slot != r.slot {
            o.push_str(&rule);
        }
        let cells: Vec<String> = arches.iter().map(|a| cell(&r.kw, a).to_string()).collect();
        o.push_str(&format!(
            "{:>vw$} |{}| {:<ew$} {} {:<sw$} | {}\n",
            versions[i],
            group(&cells),
            r.eapi,
            if r.redundant { '#' } else { 'o' },
            slots[i],
            r.e.repo
        ));
    }
    o
}

/// The cells of a column group as the table writes them: spaced, with a space on each side.
fn group(cells: &[String]) -> String {
    format!(" {} ", cells.join(" "))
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
