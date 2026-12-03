//! `quse`: which packages use a USE flag, in the tree or installed.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::args::{self, Parsed};
use super::pkgmatch::{Pkg, matches};
use super::useflags::{repos, tree_matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::Tree;

const USAGE: &str = "usage: quse [-a] [-e] [-L] [-D] [-I] [-p ATOM] [-R] [-F FORMAT] [-v] [-q] <useflag>... : find pkgs using useflags";
const KNOWN: &[&str] = &[
    "a",
    "all",
    "e",
    "exact",
    "L",
    "license",
    "D",
    "describe",
    "I",
    "installed",
    "p",
    "package",
    "R",
    "repo",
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

/// Runs `quse`; 0 when something matched, 1 when nothing did.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["p", "package", "F", "format"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "quse", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of quse"));
    }
    let restrict = p.value(&["p", "package"]);
    let mut do_all = p.has(&["a", "all"]);
    // With a package but no flags the original lists the whole package.
    if p.pos.is_empty() && !do_all {
        if restrict.is_some() {
            do_all = true;
        } else {
            let _ = writeln!(err, "{USAGE}");
            return 1;
        }
    }
    if p.has(&["D", "describe"]) && restrict.is_none() {
        return match describe_flags(common, &p, out) {
            Ok(true) => 0,
            Ok(false) => 1,
            Err(e) => fail(err, &e),
        };
    }
    let r = if p.has(&["I", "installed"]) {
        installed_search(common, &p, do_all, out)
    } else {
        tree_search(common, &p, do_all, out)
    };
    match r {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "quse: {msg}");
    crate::EXIT_ERROR
}

/// The flag name of an `IUSE` word: without its `+`, `-` or `@` marker.
fn flag(word: &str) -> &str {
    word.trim_start_matches(['+', '-', '@'])
}

/// Whether an `IUSE` or `LICENSE` word matches one of the queries: exactly
/// without its marker with `-e`, otherwise as a substring of the bare word.
fn word_hit(word: &str, queries: &[String], exact: bool) -> bool {
    let w = flag(word);
    queries.iter().any(|q| {
        if exact {
            w == q
        } else {
            w.contains(q.as_str())
        }
    })
}

/// The atom parts a `-F` format string can name.
struct Parts<'a> {
    cat: &'a str,
    pn: &'a str,
    /// The version without its revision (`4.10`).
    pv: &'a str,
    /// The full version (`4.10-r1`).
    pvr: &'a str,
    /// The revision with its `r` (`r1`), when the version has one.
    pr: Option<&'a str>,
    slot: &'a str,
    subslot: Option<&'a str>,
    repo: &'a str,
}

impl<'a> Parts<'a> {
    /// `category/name-version`.
    fn pf(&self) -> String {
        format!("{}-{}", self.pn, self.pvr)
    }

    /// `category/name-base_version`.
    fn p(&self) -> String {
        format!("{}-{}", self.pn, self.pv)
    }
}

/// Splits `4.10-r1` into `("4.10", Some("r1"))`; anything else is unrevised.
fn split_rev(pv: &str) -> (&str, Option<&str>) {
    if let Some((base, rev)) = pv.rsplit_once("-r")
        && !base.is_empty()
        && !rev.is_empty()
        && rev.bytes().all(|b| b.is_ascii_digit())
    {
        (base, Some(&pv[base.len() + 1..]))
    } else {
        (pv, None)
    }
}

/// Expands a `-F` format string over `a`, following `atom_format`: `%[X]`
/// prints the part or nothing, `%{X}` prints it or `<unset>`, an unknown
/// field prints `<BAD:X>`, and `%[REPO]`, `%[SLOT]` and `%[SUBSLOT]` carry
/// their `::`, `:` and `/` separators only when directly adjacent to another
/// `%[...]` placeholder (start of format counts as adjacent). Anything else,
/// including a lone `%`, is literal.
fn expand(fmt: &str, a: &Parts) -> String {
    let mut o = String::new();
    let mut rest = fmt;
    while let Some(i) = rest.find('%') {
        o.push_str(&rest[..i]);
        // `connected` in `atom_format`: no literal text right before this `%`.
        let mut connected = i == 0;
        rest = &rest[i + 1..];
        let (close, unset) = match rest.chars().next() {
            Some('{') => ('}', "<unset>"),
            Some('[') => (']', ""),
            _ => continue,
        };
        // `%{X}` shows `<unset>` for missing parts (and never connects).
        let brace = close == '}';
        connected &= close == ']';
        let Some(end) = rest.find(close) else {
            // No closing bracket: the rest is literal, as in `atom_format`.
            o.push_str(rest);
            return o;
        };
        let name = &rest[1..end];
        // A longer keyword wins over its prefixes (`PN` over `P`): the
        // first prefix hit in this order names the field.
        let v: Option<String> = if "CATEGORY".starts_with(name) {
            connected = rest.as_bytes().get(end + 1) == Some(&b'%') && close == ']';
            Some(if connected {
                format!("{}/", a.cat)
            } else {
                a.cat.to_string()
            })
        } else if "P".starts_with(name) {
            Some(a.p())
        } else if "PN".starts_with(name) {
            Some(a.pn.to_string())
        } else if "PV".starts_with(name) {
            Some(a.pv.to_string())
        } else if "PVR".starts_with(name) {
            Some(a.pvr.to_string())
        } else if "PF".starts_with(name) {
            Some(a.pf())
        } else if "PR".starts_with(name) {
            Some(a.pr.map_or_else(
                || {
                    if brace {
                        // PMS: `PR` is `r0` when the version has no revision.
                        "r0".to_string()
                    } else {
                        unset.to_string()
                    }
                },
                str::to_string,
            ))
        } else if "SLOT".starts_with(name) {
            Some(if a.slot.is_empty() {
                unset.to_string()
            } else if connected {
                format!(":{}", a.slot)
            } else {
                a.slot.to_string()
            })
        } else if "SUBSLOT".starts_with(name) {
            Some(match a.subslot {
                Some(s) if connected => format!("/{s}"),
                Some(s) => s.to_string(),
                None => unset.to_string(),
            })
        } else if "REPO".starts_with(name) {
            Some(if a.repo.is_empty() {
                unset.to_string()
            } else if connected {
                format!("::{}", a.repo)
            } else {
                a.repo.to_string()
            })
        } else if ["pfx", "sfx", "USE", "BUILDID"]
            .iter()
            .any(|k| k.starts_with(name))
        {
            Some(unset.to_string())
        } else if name == "#" {
            None
        } else {
            Some(format!("<BAD:{name}>"))
        };
        if let Some(v) = v {
            o.push_str(&v);
        }
        rest = &rest[end + 1..];
    }
    o.push_str(rest);
    o
}

/// The default name when `-F` is absent: `category/name` or
/// `category/name-version`, with `::repo` when `-R` named a repository.
fn default_name(a: &Parts, verbose: bool, repo: bool) -> String {
    let mut name = if verbose {
        format!("{}/{}", a.cat, a.pf())
    } else {
        format!("{}/{}", a.cat, a.pn)
    };
    if repo && !a.repo.is_empty() {
        name.push_str("::");
        name.push_str(a.repo);
    }
    name
}

/// The display name: the `-F` expansion, or the default for `-v`/`-R`.
fn display(p: &Parsed, a: &Parts) -> String {
    match p.value(&["F", "format"]) {
        Some(f) => expand(f, a),
        None => default_name(a, p.has(&["v", "verbose"]), p.has(&["R", "repo"])),
    }
}

/// One `profiles/desc` file: the upper-cased stem, the stem, and its lines.
type DescFile = (String, String, Vec<(String, String)>);

/// One repository's flag descriptions in file order.
struct RepoDescs {
    name: String,
    /// `use.desc` lines.
    global: Vec<(String, String)>,
    /// `use.local.desc` lines: `(package, flag, description)`.
    local: Vec<(String, String, String)>,
    /// `profiles/desc` files in filename order.
    stars: Vec<DescFile>,
}

/// Splits `flag - description` lines; the flag ends at the first space and
/// the description starts after `" - "`.
fn split_desc(line: &str) -> Option<(String, String)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let (flag, rest) = line.split_once(' ')?;
    let desc = rest.strip_prefix("- ")?;
    if flag.is_empty() {
        return None;
    }
    Some((flag.to_string(), desc.to_string()))
}

/// Reads the description files of every configured repository. Only
/// `use.desc`, `use.local.desc` and `profiles/desc` are consulted; package
/// metadata is not, as in the original.
fn load_descs(root: &Path) -> Vec<RepoDescs> {
    let mut out = Vec::new();
    for (name, loc) in repos(root) {
        let read = |p: PathBuf| fs::read_to_string(p).unwrap_or_default();
        let global: Vec<(String, String)> = read(loc.join("profiles/use.desc"))
            .lines()
            .filter_map(split_desc)
            .collect();
        let mut local = Vec::new();
        for line in read(loc.join("profiles/use.local.desc")).lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((cp, rest)) = line.split_once(':') else {
                continue;
            };
            if !cp.contains('/') {
                continue;
            }
            let Some(i) = rest.find(' ') else { continue };
            if rest.as_bytes().get(i + 1) != Some(&b'-') {
                continue;
            }
            let desc = rest.get(i + 3..).unwrap_or("").to_string();
            local.push((cp.to_string(), rest[..i].to_string(), desc));
        }
        let mut files: Vec<PathBuf> = fs::read_dir(loc.join("profiles/desc"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|f| f.extension().is_some_and(|e| e == "desc"))
            .collect();
        files.sort();
        let mut stars = Vec::new();
        for f in files {
            let stem = f
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_string();
            let lines: Vec<(String, String)> = read(f).lines().filter_map(split_desc).collect();
            stars.push((stem.to_ascii_uppercase(), stem, lines));
        }
        out.push(RepoDescs {
            name,
            global,
            local,
            stars,
        });
    }
    out
}

/// The `-D` form without `-p`: one line per matching description.
fn describe_flags(common: &Common, p: &Parsed, out: &mut dyn Write) -> Result<bool, String> {
    let exact = p.has(&["e", "exact"]);
    let need_repo = p.has(&["R", "repo"]) || p.value(&["F", "format"]).is_some();
    let fmt = p.value(&["F", "format"]);
    let mut found = false;
    for rd in load_descs(&common.root) {
        let repo = if need_repo {
            rd.name.clone()
        } else {
            String::new()
        };
        for (flag, desc) in &rd.global {
            if !hit_query(flag, &p.pos, exact) {
                continue;
            }
            found = true;
            if common.output == Output::Json {
                let line = json::object(&[
                    ("scope", json::string("global")),
                    ("package", json::string("global")),
                    ("flag", json::string(flag)),
                    ("description", json::string(desc)),
                ]);
                let _ = writeln!(out, "{line}");
            } else {
                let _ = writeln!(out, "global{repo}[{flag}] {desc}");
            }
        }
        for (cp, flag, desc) in &rd.local {
            if !hit_query(flag, &p.pos, exact) {
                continue;
            }
            found = true;
            if common.output == Output::Json {
                let line = json::object(&[
                    ("scope", json::string("local")),
                    ("package", json::string(cp)),
                    ("flag", json::string(flag)),
                    ("description", json::string(desc)),
                ]);
                let _ = writeln!(out, "{line}");
            } else {
                let name = match fmt {
                    Some(f) => {
                        let (cat, pn) = cp.split_once('/').unwrap_or(("", cp));
                        expand(
                            f,
                            &Parts {
                                cat,
                                pn,
                                pv: "",
                                pvr: "",
                                pr: None,
                                slot: "",
                                subslot: None,
                                repo: "",
                            },
                        )
                    }
                    None => cp.clone(),
                };
                let _ = writeln!(out, "{name}[{flag}] {desc}");
            }
        }
        for (upper, stem, lines) in &rd.stars {
            for (flag, desc) in lines {
                let compound = p.pos.iter().any(|q| q == &format!("{stem}_{flag}"));
                if !compound && !hit_query(flag, &p.pos, exact) {
                    continue;
                }
                found = true;
                if common.output == Output::Json {
                    let line = json::object(&[
                        ("scope", json::string("local")),
                        ("package", json::string(upper)),
                        ("flag", json::string(flag)),
                        ("description", json::string(desc)),
                    ]);
                    let _ = writeln!(out, "{line}");
                } else {
                    let _ = writeln!(out, "{upper}{repo}[{flag}] {desc}");
                }
            }
        }
    }
    Ok(found)
}

/// Whether `flag` matches one of the queries: exactly, or as a substring.
fn hit_query(flag: &str, queries: &[String], exact: bool) -> bool {
    queries.iter().any(|q| {
        if exact {
            flag == q
        } else {
            flag.contains(q.as_str())
        }
    })
}

/// The description of `flag` in the package's own repository: `use.local.desc`,
/// then `use.desc`, then `profiles/desc`, exactly like the original's `-D -p`
/// lookup order.
fn lookup_flag(descs: &[RepoDescs], cp: &str, repo: &str, flag: &str) -> Option<String> {
    let here: Vec<&RepoDescs> = {
        let m: Vec<&RepoDescs> = descs.iter().filter(|rd| rd.name == repo).collect();
        if m.is_empty() {
            descs.iter().collect()
        } else {
            m
        }
    };
    for rd in &here {
        if let Some(d) = rd
            .local
            .iter()
            .find(|(c, f, _)| c == cp && f == flag)
            .map(|(_, _, d)| d.clone())
        {
            return Some(d);
        }
    }
    for rd in &here {
        if let Some(d) = rd
            .global
            .iter()
            .find(|(f, _)| f == flag)
            .map(|(_, d)| d.clone())
        {
            return Some(d);
        }
        for (stem, lines) in rd.stars.iter().map(|(_, s, l)| (s, l)) {
            for (f, d) in lines {
                // A full `stem_flag` query names the line, like the
                // original's compound `profiles/desc` check.
                let compound = flag.len() > stem.len()
                    && flag.starts_with(stem.as_str())
                    && flag[stem.len()..].strip_prefix('_') == Some(f.as_str());
                if *f == *flag || compound {
                    return Some(d.clone());
                }
            }
        }
    }
    None
}

/// One matching package: either a single-line row or, with `-D`, the
/// per-package description block.
#[allow(clippy::too_many_arguments)]
fn print_row(
    p: &Parsed,
    output: Output,
    out: &mut dyn Write,
    a: &Parts,
    words: &[&str],
    enabled: Option<&HashSet<String>>,
    descs: &[RepoDescs],
    per_package: bool,
) {
    let name = display(p, a);
    if output == Output::Json {
        if per_package {
            let cp = format!("{}/{}", a.cat, a.pn);
            for w in words {
                let (marker, f) = split_marker(w);
                let line = json::object(&[
                    ("package", json::string(&cp)),
                    ("flag", json::string(f)),
                    ("marker", json::string(&marker.to_string())),
                    (
                        "enabled",
                        enabled.map_or_else(|| "null".to_string(), |e| e.contains(f).to_string()),
                    ),
                    (
                        "description",
                        json::string(
                            &lookup_flag(descs, &cp, a.repo, f)
                                .unwrap_or_else(|| "<no description found>".to_string()),
                        ),
                    ),
                ]);
                let _ = writeln!(out, "{line}");
            }
            return;
        }
        let items: Vec<String> = words.iter().map(|w| json::string(w)).collect();
        let line = json::object(&[
            ("cpv", json::string(&format!("{}/{}", a.cat, a.pf()))),
            ("repo", json::opt((!a.repo.is_empty()).then_some(a.repo))),
            ("iuse", json::array(&items)),
        ]);
        let _ = writeln!(out, "{line}");
        return;
    }
    if p.has(&["q", "quiet"]) {
        let _ = writeln!(out, "{name}");
        return;
    }
    if !per_package {
        writeln!(out, "{name}: {}", words.join(" ")).ok();
        return;
    }
    let cp = format!("{}/{}", a.cat, a.pn);
    let _ = writeln!(out, "{name}");
    let maxlen = words.iter().map(|w| flag(w).len()).max().unwrap_or(0);
    for w in words {
        let (marker, f) = split_marker(w);
        let star = enabled.map_or(' ', |e| if e.contains(f) { '*' } else { ' ' });
        let desc = lookup_flag(descs, &cp, a.repo, f)
            .unwrap_or_else(|| "<no description found>".to_string());
        let _ = writeln!(
            out,
            " {marker}{f}{star}{:pad$}  {desc}",
            "",
            pad = maxlen - f.len()
        );
    }
}

/// The marker of an `IUSE` word and the bare flag.
fn split_marker(word: &str) -> (char, &str) {
    match word.strip_prefix(['+', '-', '@']) {
        Some(f) => (word.as_bytes()[0] as char, f),
        None => (' ', word),
    }
}

/// Newest version first, like `tree_foreach_pkg_sorted`: its comparator
/// orders categories and names ascending and versions descending.
fn ver_desc(a: &str, b: &str) -> std::cmp::Ordering {
    portage_versions::vercmp(b, a).unwrap_or(0).cmp(&0)
}

/// The installed packages whose `IUSE` (or `LICENSE`) matches.
fn installed_search(
    common: &Common,
    p: &Parsed,
    do_all: bool,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let db = ReadDb::open(common)?;
    let descs = load_descs(&common.root);
    let exact = p.has(&["e", "exact"]);
    let licence = p.has(&["L", "license"]);
    let per_package = p.has(&["D", "describe"]) && !licence;
    let restrict = p.value(&["p", "package"]);
    let mut pkgs = Pkg::all(&db)?;
    pkgs.sort_by(|a, b| {
        (&a.key.category, &a.pn)
            .cmp(&(&b.key.category, &b.pn))
            .then_with(|| ver_desc(&a.pv, &b.pv))
    });
    let mut found = false;
    for pkg in &pkgs {
        if restrict.is_some_and(|r| !matches(r, pkg, true)) {
            continue;
        }
        let Some(field) = db.file(&pkg.key, if licence { "LICENSE" } else { "IUSE" })? else {
            continue;
        };
        let text = String::from_utf8_lossy(&field).into_owned();
        let words: Vec<&str> = text.split_whitespace().collect();
        if !(do_all || words.iter().any(|w| word_hit(w, &p.pos, exact))) {
            continue;
        }
        found = true;
        let repo = db.field(&pkg.key, "repository")?;
        let use_words: HashSet<String> = db
            .field(&pkg.key, "USE")?
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let slot = pkg.slot.split('/').next().unwrap_or("");
        let subslot = pkg.slot.split('/').nth(1);
        let (pv, pr) = split_rev(&pkg.pv);
        let a = Parts {
            cat: &pkg.key.category,
            pn: &pkg.pn,
            pv,
            pvr: &pkg.pv,
            pr,
            slot,
            subslot,
            repo: &repo,
        };
        print_row(
            p,
            common.output,
            out,
            &a,
            &words,
            per_package.then_some(&use_words),
            &descs,
            per_package,
        );
    }
    Ok(found)
}

/// The ebuilds whose `IUSE` (or `LICENSE`) matches.
fn tree_search(
    common: &Common,
    p: &Parsed,
    do_all: bool,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let tree = Tree::open(&common.root)
        .map_err(|e| format!("searching the tree needs configured repositories: {e}"))?;
    let descs = load_descs(&common.root);
    let exact = p.has(&["e", "exact"]);
    let licence = p.has(&["L", "license"]);
    let per_package = p.has(&["D", "describe"]) && !licence;
    let restrict = p.value(&["p", "package"]);
    let mut found = false;
    let mut ebuilds = tree.ebuilds();
    // The tree helper sorts versions ascending; `quse` shows newest first.
    ebuilds.sort_by(|a, b| {
        (&a.category, &a.pn)
            .cmp(&(&b.category, &b.pn))
            .then_with(|| ver_desc(&a.pv, &b.pv))
            .then_with(|| a.repo.cmp(&b.repo))
    });
    for e in &ebuilds {
        let meta = e.metadata();
        let slot = meta.get("SLOT").map_or("", String::as_str);
        if restrict.is_some_and(|r| !tree_matches(r, &e.category, &e.pn, &e.pv, slot)) {
            continue;
        }
        let Some(field) = meta.get(if licence { "LICENSE" } else { "IUSE" }) else {
            continue;
        };
        let words: Vec<&str> = field.split_whitespace().collect();
        if !(do_all || words.iter().any(|w| word_hit(w, &p.pos, exact))) {
            continue;
        }
        found = true;
        let (pv, pr) = split_rev(&e.pv);
        let (slot_only, subslot) = match slot.split_once('/') {
            Some((s, sub)) => (s, Some(sub)),
            None => (slot, None),
        };
        let a = Parts {
            cat: &e.category,
            pn: &e.pn,
            pv,
            pvr: &e.pv,
            pr,
            slot: slot_only,
            subslot,
            repo: &e.repo,
        };
        print_row(p, common.output, out, &a, &words, None, &descs, per_package);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_markers_are_not_part_of_the_flag() {
        assert_eq!(flag("+readline"), "readline");
        assert_eq!(flag("-doc"), "doc");
        assert_eq!(flag("@live"), "live");
        assert_eq!(flag("nls"), "nls");
    }

    #[test]
    fn revisions_split_off_the_version() {
        assert_eq!(split_rev("4.10-r1"), ("4.10", Some("r1")));
        assert_eq!(split_rev("3.12.1"), ("3.12.1", None));
        assert_eq!(split_rev("1.0-rb"), ("1.0-rb", None));
    }

    #[test]
    fn adjacent_placeholders_connect_separators() {
        let a = Parts {
            cat: "sys-apps",
            pn: "sed",
            pv: "4.10",
            pvr: "4.10-r1",
            pr: Some("r1"),
            slot: "0",
            subslot: None,
            repo: "gentoo",
        };
        assert_eq!(expand("%[CATEGORY]%[PN]", &a), "sys-apps/sed");
        assert_eq!(expand("%[CATEGORY]/%[PN]", &a), "sys-apps/sed");
        assert_eq!(expand("%[PN]%[REPO]", &a), "sed::gentoo");
        assert_eq!(expand("a%[REPO]", &a), "agentoo");
        assert_eq!(expand("%[REPO]a", &a), "::gentooa");
        assert_eq!(
            expand("%[CATEGORY]/%[PF]::%[REPO]", &a),
            "sys-apps/sed-4.10-r1::gentoo"
        );
        assert_eq!(
            expand("%[CATEGORY]/%[PF]%[REPO]", &a),
            "sys-apps/sed-4.10-r1::gentoo"
        );
        assert_eq!(expand("%[CAT]/%[P]", &a), "sys-apps/sed-4.10");
        assert_eq!(expand("%{PN}-%{SLOT}", &a), "sed-0");
        assert_eq!(expand("%[BOGUS]", &a), "<BAD:BOGUS>");
        assert_eq!(expand("a%b", &a), "ab");
        assert_eq!(expand("%[SUBSLOT]", &a), "");
        assert_eq!(expand("%{SUBSLOT}", &a), "<unset>");
        assert_eq!(expand("%{PR}", &Parts { pr: None, ..a }), "r0");
    }
}
