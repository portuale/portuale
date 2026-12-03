//! `equery meta`: what `metadata.xml` and the cache say about a package.

use std::collections::BTreeMap;
use std::io::Write;

use super::Eq;
use super::list::{Spec, fail, options};
use super::vis::{Vis, select};
use crate::common::Output;
use crate::json;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: equery meta [-d] [-k] [-l] [-m] [-r] [-S] [-u] [-U] [-x] <query>...  : show metadata of a package";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "H",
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
];

/// What is printed for a field that is empty.
const NONE: &str = "None specified";

/// Runs `equery meta`.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let spec = Spec {
        module: "meta",
        with_value: &[],
        known: KNOWN,
        later: &[],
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
    let tree = match Tree::open(&eq.common.root) {
        Ok(t) => t,
        Err(e) => return fail(err, "meta", &e),
    };
    let all = tree.ebuilds();
    let vis = Vis::load(&eq.common.root, &all);
    let mut first = true;
    let mut rc = 0;
    for q in &p.pos {
        let found = match select(&all, q, false) {
            Ok(f) => f,
            Err(e) => return fail(err, "meta", &e),
        };
        if found.is_empty() {
            let _ = writeln!(err, "!!! No packages matching '{q}'");
            rc = 1;
            continue;
        }
        let mut by_cp: BTreeMap<String, Vec<&Ebuild>> = BTreeMap::new();
        for e in found {
            by_cp.entry(e.cp()).or_default().push(e);
        }
        for versions in by_cp.values() {
            if !first && eq.common.output == Output::Text {
                let _ = writeln!(out);
            }
            first = false;
            let mut versions = versions.clone();
            if p.has(&["r", "reverse"]) {
                versions.reverse();
            }
            show(eq, &vis, &p, &versions, out);
        }
    }
    rc
}

/// Prints the report for the versions of one package.
fn show(
    eq: &Eq,
    vis: &Vis,
    p: &crate::applets::args::Parsed,
    versions: &[&Ebuild],
    out: &mut dyn Write,
) {
    if eq.common.output == Output::Json {
        let _ = writeln!(out, "{}", report_json(vis, p, versions));
        return;
    }
    let best = best(vis, versions);
    let meta = best.metadata();
    let dir = best.location.join(&best.category).join(&best.pn);
    let xml = std::fs::read_to_string(dir.join("metadata.xml")).unwrap_or_default();
    let flag = |s: &[&str]| p.has(s);
    let want_maint = flag(&["m", "maintainer"]);
    let want_up = flag(&["U", "upstream"]);
    let want_kw = flag(&["k", "keywords"]);
    let want_lic = flag(&["l", "license"]);
    let want_desc = flag(&["d", "description"]);
    let want_use = flag(&["u", "useflags"]);
    let want_xml = flag(&["x", "xml"]);
    let want_stab = flag(&["S", "stablereq"]);
    let picked = want_maint
        || want_up
        || want_kw
        || want_lic
        || want_desc
        || want_use
        || want_xml
        || want_stab;
    if !eq.quiet {
        let _ = writeln!(out, " * {} [{}]", best.cp(), best.repo);
    }
    if want_maint || !picked {
        let mut lines = maintainers(&xml, !eq.quiet);
        if lines.is_empty() {
            lines.push(NONE.to_string());
        }
        if want_maint {
            for l in lines {
                let _ = writeln!(out, "{l}");
            }
        } else {
            for l in lines {
                let _ = writeln!(out, "Maintainer:  {l}");
            }
        }
    }
    if want_up || !picked {
        let mut up = upstream(&xml, !eq.quiet);
        if up.is_empty() {
            up.push(NONE.to_string());
        }
        for (i, l) in up.iter().enumerate() {
            if want_up {
                let _ = writeln!(out, "{l}");
            } else {
                let _ = writeln!(
                    out,
                    "{}{l}",
                    if i == 0 {
                        "Upstream:    "
                    } else {
                        "             "
                    }
                );
            }
        }
        for page in meta
            .get("HOMEPAGE")
            .map_or("", String::as_str)
            .split_whitespace()
        {
            let _ = writeln!(out, "Homepage:    {page}");
        }
    }
    if !picked {
        let _ = writeln!(out, "Location:    {}", dir.display());
    }
    if want_kw || !picked {
        let filtered = filtered_keywords(versions);
        for (e, kws) in versions.iter().zip(filtered) {
            let slot = e.metadata().remove("SLOT").unwrap_or_default();
            let line = format!("{}:{slot}: {}", e.pv, kws.join(" "));
            let _ = writeln!(out, "{}{line}", if want_kw { "" } else { "Keywords:    " });
        }
    }
    if want_desc {
        match tag_body(&xml, "longdescription") {
            Some(text) if !text.trim().is_empty() => {
                for para in paragraphs(&text) {
                    let _ = writeln!(out, "{para}");
                }
            }
            _ => {
                let _ = writeln!(
                    out,
                    "{}",
                    meta.get("DESCRIPTION").map_or("", String::as_str)
                );
            }
        }
    }
    if want_use {
        let flags = use_flags(&xml);
        if flags.is_empty() {
            let _ = writeln!(out, "{NONE}");
        }
        for (name, desc) in flags {
            let _ = writeln!(out, "{name}\n{desc}\n");
        }
    }
    if want_lic || !picked {
        let lic = meta.get("LICENSE").map_or(NONE, String::as_str);
        let lic = if lic.is_empty() { NONE } else { lic };
        let _ = writeln!(out, "{}{lic}", if want_lic { "" } else { "License:     " });
    }
    if want_xml {
        let _ = write!(out, "{xml}");
    }
    if want_stab {
        for e in versions {
            let slot = e.metadata().remove("SLOT").unwrap_or_default();
            let ccs = stablereq_ccs(e);
            let _ = writeln!(out, "{}:{slot}: {}", e.pv, ccs.join(","));
        }
    }
}

/// The version the report describes: the highest visible one, else the highest.
fn best<'a>(vis: &Vis, versions: &[&'a Ebuild]) -> &'a Ebuild {
    let newest =
        |a: &&&Ebuild, b: &&&Ebuild| portage_versions::vercmp(&a.pv, &b.pv).unwrap_or(0).cmp(&0);
    versions
        .iter()
        .filter(|e| vis.status(e, &e.metadata()).visible())
        .max_by(newest)
        .or_else(|| versions.iter().max_by(newest))
        .copied()
        .unwrap_or(versions[0])
}

/// The report as one JSON object. Without a part flag it is the sibling
/// `epkginfo` object; with one, `package` plus only the requested fields.
// Portage: gentoolkit 0.8.2, epkginfo.rs:308-361 (the shared report shape).
fn report_json(vis: &Vis, p: &crate::applets::args::Parsed, versions: &[&Ebuild]) -> String {
    let best = best(vis, versions);
    let meta = best.metadata();
    let dir = best.location.join(&best.category).join(&best.pn);
    let xml = std::fs::read_to_string(dir.join("metadata.xml")).unwrap_or_default();
    let flag = |s: &[&str]| p.has(s);
    let want_maint = flag(&["m", "maintainer"]);
    let want_up = flag(&["U", "upstream"]);
    let want_kw = flag(&["k", "keywords"]);
    let want_lic = flag(&["l", "license"]);
    let want_desc = flag(&["d", "description"]);
    let want_use = flag(&["u", "useflags"]);
    let want_xml = flag(&["x", "xml"]);
    let want_stab = flag(&["S", "stablereq"]);
    let picked = want_maint
        || want_up
        || want_kw
        || want_lic
        || want_desc
        || want_use
        || want_xml
        || want_stab;
    let strs = |v: &[String]| json::array(&v.iter().map(|s| json::string(s)).collect::<Vec<_>>());
    let words = |text: &str| {
        strs(
            &text
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
    };
    let version_rows: Vec<String> = versions
        .iter()
        .zip(filtered_keywords(versions))
        .map(|(e, kws)| {
            let slot = e.metadata().remove("SLOT").unwrap_or_default();
            json::object(&[
                ("version", json::string(&e.pv)),
                ("slot", json::string(&slot)),
                ("keywords", strs(&kws)),
            ])
        })
        .collect();
    let ids: Vec<String> = crate::applets::treekw::remote_ids(&xml)
        .iter()
        .map(|(t, i)| json::object(&[("type", json::string(t)), ("id", json::string(i))]))
        .collect();
    let mut fields: Vec<(&str, String)> = vec![("package", json::string(&best.cp()))];
    if !picked {
        fields.push(("maintainers", strs(&maintainers(&xml, false))));
        fields.push(("remote_ids", json::array(&ids)));
        fields.push((
            "homepage",
            words(meta.get("HOMEPAGE").map_or("", String::as_str)),
        ));
        fields.push((
            "description",
            json::opt(meta.get("DESCRIPTION").map(String::as_str)),
        ));
        fields.push((
            "license",
            json::opt(meta.get("LICENSE").map(String::as_str)),
        ));
        fields.push(("location", json::string(&dir.display().to_string())));
        fields.push(("versions", json::array(&version_rows)));
    } else {
        if want_maint {
            fields.push(("maintainers", strs(&maintainers(&xml, false))));
        }
        if want_up {
            fields.push(("remote_ids", json::array(&ids)));
            fields.push((
                "homepage",
                words(meta.get("HOMEPAGE").map_or("", String::as_str)),
            ));
        }
        if want_desc {
            fields.push((
                "description",
                json::opt(meta.get("DESCRIPTION").map(String::as_str)),
            ));
        }
        if want_lic {
            fields.push((
                "license",
                json::opt(meta.get("LICENSE").map(String::as_str)),
            ));
        }
        if want_kw {
            fields.push(("versions", json::array(&version_rows)));
        }
        if want_use {
            let flags: Vec<String> = use_flags(&xml)
                .into_iter()
                .map(|(name, description)| {
                    json::object(&[
                        ("name", json::string(&name)),
                        ("description", json::string(&description)),
                    ])
                })
                .collect();
            fields.push(("use_flags", json::array(&flags)));
        }
        if want_xml {
            fields.push(("xml", json::string(&xml)));
        }
        if want_stab {
            let rows: Vec<String> = versions
                .iter()
                .map(|e| {
                    let slot = e.metadata().remove("SLOT").unwrap_or_default();
                    json::object(&[
                        ("version", json::string(&e.pv)),
                        ("slot", json::string(&slot)),
                        ("ccs", strs(&stablereq_ccs(e))),
                    ])
                })
                .collect();
            fields.push(("stablereq", json::array(&rows)));
        }
    }
    json::object(&fields)
}

/// The stable arches and the address a `STABLEREQ` bug for them is copied to.
// Portage: gentoolkit 0.8.2, equery/meta.py, STABLEREQ_arches.
const STABLE_CC: &[(&str, &str)] = &[
    ("alpha", "alpha@gentoo.org"),
    ("amd64", "amd64@gentoo.org"),
    ("arm", "arm@gentoo.org"),
    ("hppa", "hppa@gentoo.org"),
    ("ia64", "ia64@gentoo.org"),
    ("m68k", "m68k@gentoo.org"),
    ("ppc64", "ppc64@gentoo.org"),
    ("ppc", "ppc@gentoo.org"),
    ("s390", "s390@gentoo.org"),
    ("sh", "sh@gentoo.org"),
    ("sparc", "sparc@gentoo.org"),
    ("x86", "x86@gentoo.org"),
];

/// The sorted cc addresses of one version: its unstable `~arch` keywords
/// that name a stable arch.
// Portage: gentoolkit 0.8.2, equery/meta.py, stablereq.
fn stablereq_ccs(e: &Ebuild) -> Vec<String> {
    let mut ccs: Vec<String> = e
        .metadata()
        .get("KEYWORDS")
        .map_or("", String::as_str)
        .split_whitespace()
        .filter_map(|w| w.strip_prefix('~'))
        .filter_map(|a| STABLE_CC.iter().find(|(arch, _)| *arch == a))
        .map(|(_, mail)| mail.to_string())
        .collect();
    ccs.sort();
    ccs.dedup();
    ccs
}

/// The keywords of each version, minus the ones a newer version of the same
/// slot already has (stable keywords also cover their `~` form; arch masks
/// are always kept).
fn filtered_keywords(versions: &[&Ebuild]) -> Vec<Vec<String>> {
    let mut seen: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut result = vec![Vec::new(); versions.len()];
    for (i, e) in versions.iter().enumerate().rev() {
        let m = e.metadata();
        let words: Vec<String> = m
            .get("KEYWORDS")
            .map_or("", String::as_str)
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let slot = m.get("SLOT").cloned().unwrap_or_default();
        let known = seen.entry(slot).or_default();
        let mut mine: Vec<String> = words
            .iter()
            .filter(|w| !known.contains(w))
            .cloned()
            .collect();
        for w in &words {
            if !w.starts_with('-') {
                known.push(w.clone());
                if !w.starts_with('~') {
                    known.push(format!("~{w}"));
                }
            }
        }
        // Arch-masked words first, then stable, then testing; each group by name.
        mine.sort_by_key(|w| {
            let rank = if w.starts_with('-') {
                0
            } else if w.starts_with('~') {
                2
            } else {
                1
            };
            (rank, w.trim_start_matches(['~', '-']).to_string())
        });
        result[i] = mine;
    }
    result
}

/// The text of the first `<tag>...</tag>` in `s`, with entities resolved and
/// inner tags removed.
fn tag_body(s: &str, tag: &str) -> Option<String> {
    blocks(s, tag).into_iter().next().map(|(_, b)| b)
}

/// The `(attributes, text)` of every `<tag ...>text</tag>` in `s`.
fn blocks(s: &str, tag: &str) -> Vec<(String, String)> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        if !after.starts_with([' ', '>', '\t', '\n', '/']) {
            rest = after;
            continue;
        }
        let Some(gt) = after.find('>') else { break };
        let attrs = &after[..gt];
        if attrs.ends_with('/') {
            rest = &after[gt + 1..];
            continue;
        }
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else { break };
        out.push((attrs.to_string(), strip_tags(&body[..end])));
        rest = &body[end + close.len()..];
    }
    out
}

/// The raw inside of the first `<tag>` block, inner tags kept.
fn raw_block(s: &str, tag: &str) -> Vec<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find(&open) {
        let after = &rest[i + open.len()..];
        let Some(gt) = after.find('>') else { break };
        let body = &after[gt + 1..];
        let Some(end) = body.find(&close) else { break };
        out.push(body[..end].to_string());
        rest = &body[end + close.len()..];
    }
    out
}

/// `text` without tags, entities resolved.
fn strip_tags(text: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in text.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The value of attribute `name` in the attribute text of a tag.
fn attr(attrs: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let i = attrs.find(&key)?;
    let v = &attrs[i + key.len()..];
    Some(strip_tags(&v[..v.find('"')?]))
}

/// Collapses a long description into one line per paragraph.
fn paragraphs(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for l in text.lines() {
        let l = l.trim();
        if l.is_empty() {
            if !cur.is_empty() {
                out.push(cur.join(" "));
                cur.clear();
            }
        } else {
            cur.push(l);
        }
    }
    if !cur.is_empty() {
        out.push(cur.join(" "));
    }
    out
}

/// The maintainers of the package, one line each; `long` adds name and
/// description. Parsed by the shared reader; `<upstream>` entries are not
/// the package's, so they are stripped first.
fn maintainers(xml: &str, long: bool) -> Vec<String> {
    maintainer_lines(&portage_repo::without_upstream(xml), long)
}

/// One [`portage_repo::Maintainer::line`] per `<maintainer>` block of `xml`.
fn maintainer_lines(xml: &str, long: bool) -> Vec<String> {
    portage_repo::maintainers(xml)
        .iter()
        .map(|m| m.line(long))
        .collect()
}

/// The upstream information: maintainers, changelogs, docs, bug trackers and
/// remote ids, each line labelled.
fn upstream(xml: &str, long: bool) -> Vec<String> {
    let mut v = Vec::new();
    for body in raw_block(xml, "upstream") {
        for m in maintainer_lines(&body, long) {
            v.push(format!("Maintainer:  {m}"));
        }
        for (_, t) in blocks(&body, "changelog") {
            v.push(format!("ChangeLog:   {}", t.trim()));
        }
        for (a, t) in blocks(&body, "doc") {
            match attr(&a, "lang") {
                Some(l) => v.push(format!("Docs:        {} ({l})", t.trim())),
                None => v.push(format!("Docs:        {}", t.trim())),
            }
        }
        for (_, t) in blocks(&body, "bugs-to") {
            v.push(format!("Bugs-to:     {}", t.trim()));
        }
        for (a, t) in blocks(&body, "remote-id") {
            let ty = attr(&a, "type").unwrap_or_default();
            v.push(format!("Remote-ID:   {} ({ty})", t.trim()));
        }
    }
    v
}

/// The `(flag, description)` pairs of the `<use>` blocks.
fn use_flags(xml: &str) -> Vec<(String, String)> {
    let mut v = Vec::new();
    for body in raw_block(xml, "use") {
        for (a, t) in blocks(&body, "flag") {
            let desc = t.split_whitespace().collect::<Vec<_>>().join(" ");
            v.push((attr(&a, "name").unwrap_or_default(), desc));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "<pkgmetadata>\n<maintainer type=\"person\" restrict=\"x\"><email>a@b</email><name>A &amp; B</name></maintainer>\n<use><flag name=\"x\">Does <pkg>x</pkg>\n thing</flag></use>\n<upstream><maintainer><email>u@v</email></maintainer><remote-id type=\"github\">o/r</remote-id></upstream></pkgmetadata>";

    #[test]
    fn reads_maintainers_flags_and_upstream() {
        assert_eq!(maintainers(XML, true), ["a@b (A & B)"]);
        assert_eq!(maintainers(XML, false), ["a@b"]);
        assert_eq!(
            use_flags(XML),
            [("x".to_string(), "Does x thing".to_string())]
        );
        assert_eq!(
            upstream(XML, false),
            ["Maintainer:  u@v", "Remote-ID:   o/r (github)"]
        );
    }

    #[test]
    fn paragraphs_join_lines() {
        assert_eq!(paragraphs("\n a\n b\n\n c\n"), ["a b", "c"]);
    }
}
