//! `epkginfo`: what the tree knows about a package: maintainers, upstream,
//! homepage, location, keywords per version and license.

use std::collections::{HashMap, HashSet};
use std::io::Write;

use regex::Regex;

use super::args;
use super::treekw::{Keywords, maintainers, names, read_xml, remote_ids, use_flags};
use crate::common::{Common, Output};
use crate::json;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: epkginfo [-d] [-k] [-l] [-m] [-r] [-u] [-U] [-x] <package>...  : show information about a package";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "d",
    "description",
    "k",
    "keywords",
    "l",
    "license",
    "m",
    "maintainer",
    "r",
    "reverse",
    "S",
    "stablereq",
    "u",
    "useflags",
    "U",
    "upstream",
    "x",
    "xml",
    "q",
    "quiet",
    "N",
    "no-pipe",
    "C",
    "nocolor",
    "color",
];

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "epkginfo: {msg}");
    crate::EXIT_ERROR
}

/// Runs `epkginfo`; 1 when a name matches no package.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &[]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        let why = if bad == "-S" || bad == "--stablereq" {
            "needs the bug tracker data and is not implemented yet"
        } else {
            "is not an option of epkginfo"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    if p.has(&["S", "stablereq"]) {
        return fail(
            err,
            "-S needs the bug tracker data and is not implemented yet",
        );
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let tree = match Tree::open(&common.root) {
        Ok(t) => t,
        Err(e) => return fail(err, &e),
    };
    let all = tree.ebuilds();
    let want = Want {
        description: p.has(&["d", "description"]),
        keywords: p.has(&["k", "keywords"]),
        license: p.has(&["l", "license"]),
        maintainer: p.has(&["m", "maintainer"]),
        useflags: p.has(&["u", "useflags"]),
        upstream: p.has(&["U", "upstream"]),
        xml: p.has(&["x", "xml"]),
        reverse: p.has(&["r", "reverse"]),
    };
    let mut status = 0;
    for name in &p.pos {
        let matches: Vec<&Ebuild> = all
            .iter()
            .filter(|e| names(name, e, &e.metadata()))
            .collect();
        if matches.is_empty() {
            let _ = writeln!(err, "epkginfo: no packages matching '{name}'");
            status = 1;
            continue;
        }
        let mut cps: Vec<String> = matches.iter().map(|e| e.cp()).collect();
        cps.dedup();
        for cp in &cps {
            let of: Vec<&Ebuild> = matches.iter().copied().filter(|e| &e.cp() == cp).collect();
            if common.output == Output::Json {
                let _ = writeln!(out, "{}", info_json(cp, &of));
                continue;
            }
            if cps.len() > 1 {
                let _ = writeln!(out, " * {cp}");
            }
            let _ = out.write_all(info(&of, &want).as_bytes());
        }
    }
    status
}

struct Want {
    description: bool,
    keywords: bool,
    license: bool,
    maintainer: bool,
    useflags: bool,
    upstream: bool,
    xml: bool,
    reverse: bool,
}

impl Want {
    fn any(&self) -> bool {
        self.description
            || self.keywords
            || self.license
            || self.maintainer
            || self.useflags
            || self.upstream
            || self.xml
    }
}

/// The version the package is shown by: the newest with a keyword, else the newest.
fn best<'a>(of: &[&'a Ebuild]) -> &'a Ebuild {
    of.iter()
        .rev()
        .find(|e| {
            Keywords::parse(e.metadata().get("KEYWORDS").map_or("", String::as_str)).any_keyworded()
        })
        .or(of.last())
        .copied()
        .expect("a package has a version")
}

/// The text of one package; `of` is oldest first.
fn info(of: &[&Ebuild], w: &Want) -> String {
    let best = best(of);
    let meta = best.metadata();
    let xml = read_xml(best).unwrap_or_default();
    let any = w.any();
    let mut o = String::new();
    let line = |o: &mut String, label: &str, text: &str| {
        o.push_str(&format!("{label}{text}\n"));
    };
    if w.maintainer || !any {
        let emails = maintainers(&xml);
        if w.maintainer {
            emails.iter().for_each(|m| line(&mut o, "", m));
        } else if emails.is_empty() {
            line(&mut o, "Maintainer:  ", "");
        } else {
            emails.iter().for_each(|m| line(&mut o, "Maintainer:  ", m));
        }
    }
    if w.upstream || !any {
        for (i, l) in upstream_lines(&xml).iter().enumerate() {
            let label = if w.upstream {
                ""
            } else if i == 0 {
                "Upstream:    "
            } else {
                "             "
            };
            line(&mut o, label, l);
        }
        for h in meta
            .get("HOMEPAGE")
            .map_or("", String::as_str)
            .split_whitespace()
        {
            line(&mut o, "Homepage:    ", h);
        }
    }
    if !any {
        let dir = best.location.join(&best.category).join(&best.pn);
        line(&mut o, "Location:    ", &dir.display().to_string());
    }
    if w.keywords || !any {
        for (e, slot, kws) in keyword_rows(of, w.reverse) {
            let text = format!("{}:{slot}: {}", e.pv, kws.join(" "));
            line(&mut o, if w.keywords { "" } else { "Keywords:    " }, &text);
        }
    }
    if w.description {
        let long = long_description(&xml);
        line(
            &mut o,
            "",
            &long.unwrap_or_else(|| meta.get("DESCRIPTION").cloned().unwrap_or_default()),
        );
    }
    if w.useflags {
        for (f, d) in use_flags(&xml) {
            o.push_str(&format!("{f}\n{d}\n\n"));
        }
    }
    if w.license || !any {
        let lic = meta.get("LICENSE").map_or("", String::as_str);
        line(&mut o, if w.license { "" } else { "License:     " }, lic);
    }
    if w.xml {
        o.push_str(&xml);
    }
    o
}

/// The `pv`, slot and keywords of each version, keywords a newer version of
/// the same slot already has left out, a stable one covering `~arch` too.
fn keyword_rows<'a>(of: &[&'a Ebuild], reverse: bool) -> Vec<(&'a Ebuild, String, Vec<String>)> {
    let mut seen: HashMap<String, HashSet<String>> = HashMap::new();
    let mut rows = Vec::new();
    // The filter starts from the last version shown, so `-r` changes what is kept.
    let mut order: Vec<&'a Ebuild> = of.to_vec();
    if reverse {
        order.reverse();
    }
    for e in order.iter().rev() {
        let m = e.metadata();
        let slot = m.get("SLOT").cloned().unwrap_or_else(|| "0".into());
        let words: Vec<String> = m
            .get("KEYWORDS")
            .map_or("", String::as_str)
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let known = seen.entry(slot.clone()).or_default();
        let mut shown: Vec<String> = words
            .iter()
            .filter(|k| !known.contains(*k))
            .cloned()
            .collect();
        for k in words.iter().filter(|k| !k.starts_with('-')) {
            known.insert(k.clone());
            if !k.starts_with('~') {
                known.insert(format!("~{k}"));
            }
        }
        // Ordered by architecture, plain ones before `~arch`.
        shown.sort_by_key(|k| k.split('-').next().unwrap_or("").to_string());
        rows.push((*e, slot, shown));
    }
    rows.reverse();
    rows
}

/// The lines about upstream in a `metadata.xml`.
fn upstream_lines(xml: &str) -> Vec<String> {
    let block = Regex::new(r"(?s)<upstream>.*?</upstream>").unwrap();
    let m = Regex::new(r"(?s)<maintainer\b.*?</maintainer>").unwrap();
    let email = Regex::new(r"(?s)<email>(.*?)</email>").unwrap();
    let mut v = Vec::new();
    for b in block.find_iter(xml) {
        let b = b.as_str();
        for x in m.find_iter(b) {
            if let Some(c) = email.captures(x.as_str()) {
                v.push(format!("Maintainer:  {}", c[1].trim()));
            }
        }
        for (tag, label) in [
            ("changelog", "ChangeLog:   "),
            ("doc", "Docs:        "),
            ("bugs-to", "Bugs-to:     "),
        ] {
            let re = Regex::new(&format!(r"(?s)<{tag}(?:\s[^>]*)?>(.*?)</{tag}>")).unwrap();
            for c in re.captures_iter(b) {
                v.push(format!("{label}{}", c[1].trim()));
            }
        }
        for (kind, id) in remote_ids(b) {
            v.push(format!("Remote-ID:   {id} ({kind})"));
        }
    }
    v
}

/// The `longdescription` of a `metadata.xml`, white space collapsed.
fn long_description(xml: &str) -> Option<String> {
    let re = Regex::new(r"(?s)<longdescription(?:\s[^>]*)?>(.*?)</longdescription>").unwrap();
    let tag = Regex::new(r"<[^>]*>").unwrap();
    let c = re.captures(xml)?;
    let plain = tag.replace_all(&c[1], "");
    let text = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

fn info_json(cp: &str, of: &[&Ebuild]) -> String {
    let best = best(of);
    let meta = best.metadata();
    let xml = read_xml(best).unwrap_or_default();
    let strs = |v: Vec<String>| json::array(&v.iter().map(|s| json::string(s)).collect::<Vec<_>>());
    let versions: Vec<String> = keyword_rows(of, false)
        .into_iter()
        .map(|(e, slot, kws)| {
            json::object(&[
                ("version", json::string(&e.pv)),
                ("slot", json::string(&slot)),
                ("keywords", strs(kws)),
            ])
        })
        .collect();
    let ids: Vec<String> = remote_ids(&xml)
        .iter()
        .map(|(t, i)| json::object(&[("type", json::string(t)), ("id", json::string(i))]))
        .collect();
    json::object(&[
        ("package", json::string(cp)),
        ("maintainers", strs(maintainers(&xml))),
        ("remote_ids", json::array(&ids)),
        (
            "homepage",
            strs(
                meta.get("HOMEPAGE")
                    .map_or("", String::as_str)
                    .split_whitespace()
                    .map(str::to_string)
                    .collect(),
            ),
        ),
        (
            "description",
            json::opt(meta.get("DESCRIPTION").map(String::as_str)),
        ),
        (
            "license",
            json::opt(meta.get("LICENSE").map(String::as_str)),
        ),
        (
            "location",
            json::string(
                &best
                    .location
                    .join(&best.category)
                    .join(&best.pn)
                    .display()
                    .to_string(),
            ),
        ),
        ("versions", json::array(&versions)),
    ])
}
