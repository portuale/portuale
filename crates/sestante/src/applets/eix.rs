//! `eix`: search the index written by `eix-update`.

use std::collections::HashMap;
use std::fs;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;

use chrono::{Local, TimeZone};
use regex::{Regex, RegexBuilder};

use super::args::{self, Parsed};
use super::eix_update::default_file;
use super::eixdb::{self, Db, Package, Version};
use super::eixprofile;
use super::eixview::{self, Setting};
use super::pkgmatch::Pkg;
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: eix [options] [PATTERN]...  : search the eix database";
const KNOWN: &[&str] = &[
    "n",
    "nocolor",
    "F",
    "force-color",
    "color",
    "q",
    "quiet",
    "c",
    "compact",
    "N",
    "normal",
    "l",
    "versionlines",
    "I",
    "installed",
    "s",
    "name",
    "S",
    "description",
    "A",
    "category-name",
    "C",
    "category",
    "H",
    "homepage",
    "L",
    "license",
    "r",
    "regex",
    "regex-case",
    "e",
    "exact",
    "z",
    "substring",
    "b",
    "begin",
    "end",
    "cache-file",
    "format",
    "*",
    "pure-packages",
    "#",
    "only-names",
    "nowarn",
    "h",
    "help",
    "V",
    "version",
];
const LATER: &[&str] = &[
    "y",
    "any",
    "v",
    "verbose",
    "x",
    "versionsort",
    "p",
    "pattern",
    "f",
    "fuzzy",
    "t",
    "T",
    "i",
    "d",
    "D",
    "u",
    "1",
    "2",
    "O",
    "J",
    "U",
    "a",
    "o",
    "!",
    "xml",
    "proto",
    "0",
    "brief",
    "brief2",
    "stable",
    "testing",
    "non-masked",
    "system",
    "profile",
    "world",
    "selected",
    "binary",
    "overlay",
    "slot",
    "fullslot",
    "eapi",
    "use",
    "deps",
    "depend",
    "rdepend",
    "pdepend",
    "bdepend",
    "idepend",
    "src-uri",
    "dump",
    "print",
    "R",
    "Z",
    "Q",
    "care",
    "set",
    "multi-installed",
    "dup-packages",
    "dup-versions",
    "slotted",
    "slots",
    "upgrade",
    "test-obsolete",
    "pipe",
    "test-non-matching",
    "installed-unstable",
    "installed-testing",
    "installed-masked",
    "world-file",
    "world-set",
    "selected-file",
    "selected-set",
    "restrict-fetch",
    "restrict-mirror",
    "properties-live",
    "properties-interactive",
    "properties-virtual",
    "open",
    "close",
    "and",
    "not",
    "in-overlay",
    "only-in-overlay",
];
const WITH_VALUE: &[&str] = &["cache-file", "format", "color"];

/// What kind of text the pattern is.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Regex,
    RegexCase,
    Exact,
    Substring,
    Begin,
    End,
}

/// One installed version of a package.
struct Inst {
    version: String,
    slot: String,
    time: Option<i64>,
    flags: String,
    marks: String,
    /// `[?]` when the repository the package came from is not known.
    origin: &'static str,
}

/// Runs `eix`; 0 when something was shown, 1 when nothing matched.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, WITH_VALUE) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if p.has(&["V", "version"]) {
        let _ = writeln!(out, "eix (sestante) {}", env!("CARGO_PKG_VERSION"));
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        let name = bad.trim_start_matches('-');
        let why = if LATER.contains(&name) {
            "is not implemented yet"
        } else {
            "is not an option of eix"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    match search(common, &p, argv, out) {
        Ok(Some(true)) => 0,
        Ok(Some(false)) => {
            let _ = writeln!(err, "No matches found");
            1
        }
        Ok(None) => 0,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "eix: {msg}");
    crate::EXIT_ERROR
}

/// Whether text output is colourised. `--color=always` and `-F` force colour
/// on (even piped, even with `NO_COLOR`); `--color=never` and `-n` force it
/// off; otherwise colour needs a terminal without `NO_COLOR`. Between `-F`
/// and `-n` the last one wins; `--color` overrides both. Precedence probed on
/// host eix 0.36.9 (GPL-2, behaviour only); a bad `--color` value is exit 2
/// by sestante decision (the host accepts it) — see the `eix.md` note.
fn colour_on(p: &Parsed, no_color: bool, is_tty: bool) -> Result<bool, String> {
    if let Some(mode) = p.value(&["color"]) {
        return match mode {
            "always" => Ok(true),
            "never" => Ok(false),
            "auto" => Ok(is_tty && !no_color),
            other => Err(format!("--color {other:?}: want always, never or auto")),
        };
    }
    let mut on: Option<bool> = None;
    for (name, _) in &p.opts {
        match name.as_str() {
            "F" | "force-color" => on = Some(true),
            "n" | "nocolor" => on = Some(false),
            _ => {}
        }
    }
    Ok(match on {
        Some(true) => true,
        Some(false) => false,
        None => is_tty && !no_color,
    })
}

/// A compiled test for one pattern.
struct Matcher {
    kind: Kind,
    text: String,
    re: Option<Regex>,
}

impl Matcher {
    fn new(pat: &str, kind: Kind) -> Result<Matcher, String> {
        let re = match kind {
            Kind::Regex | Kind::RegexCase => Some(
                RegexBuilder::new(pat)
                    .case_insensitive(kind == Kind::Regex)
                    .build()
                    .map_err(|e| format!("bad pattern {pat:?}: {e}"))?,
            ),
            _ => None,
        };
        Ok(Matcher {
            kind,
            text: pat.to_string(),
            re,
        })
    }

    fn is_match(&self, s: &str) -> bool {
        match self.kind {
            Kind::Regex | Kind::RegexCase => self.re.as_ref().is_some_and(|r| r.is_match(s)),
            Kind::Exact => s == self.text,
            Kind::Substring => s.contains(&self.text),
            Kind::Begin => s.starts_with(&self.text),
            Kind::End => s.ends_with(&self.text),
        }
    }
}

/// `Some(shown_any)`, or `None` when nothing is printed by design (`--version`-like).
fn search(
    common: &Common,
    p: &Parsed,
    argv: &[String],
    out: &mut dyn Write,
) -> Result<Option<bool>, String> {
    let file = p
        .value(&["cache-file"])
        .map_or_else(|| default_file(&common.root), PathBuf::from);
    let bytes = fs::read(&file)
        .map_err(|e| format!("cannot read {}: {e} (run eix-update first)", file.display()))?;
    let db = eixdb::read(&bytes).map_err(|e| format!("{}: {e}", file.display()))?;
    let chain = eixprofile::chain(&common.root);
    let setting = Setting {
        arch: eixprofile::variable(&chain, "ARCH").unwrap_or_default(),
        expand: eixprofile::incremental(&chain, "USE_EXPAND"),
    };
    let repo_names: Vec<&str> = db.overlays.iter().map(|o| o.1.as_str()).collect();
    let installed = load_installed(common, &setting, &repo_names);
    let masks = Masks::load(common, &db, p.has(&["l", "versionlines"]));
    let tests = tests(argv)?;
    let only_installed = p.has(&["I", "installed"]);
    let quiet = p.has(&["q", "quiet"]);
    let colour = colour_on(
        p,
        std::env::var_os("NO_COLOR").is_some(),
        std::io::stdout().is_terminal(),
    )?;
    let mut count = 0usize;
    let mut text = Vec::new();
    for cat in &db.categories {
        for pkg in &cat.packages {
            let key = format!("{}/{}", cat.name, pkg.name);
            let inst = installed.get(&key);
            if only_installed && inst.is_none() {
                continue;
            }
            if !tests.iter().all(|(f, m)| f.matches(m, &cat.name, pkg)) {
                continue;
            }
            count += 1;
            if !quiet {
                let view = View {
                    db: &db,
                    category: &cat.name,
                    pkg,
                    inst: inst.map_or(&[][..], Vec::as_slice),
                    setting: &setting,
                    masks: &masks,
                };
                show(&view, p, common.output, colour, &mut text)?;
            }
        }
    }
    if !quiet {
        out.write_all(&text).map_err(|e| e.to_string())?;
        let pure = p.has(&["*", "pure-packages", "#", "only-names"]);
        if count > 1 && !pure && common.output == Output::Text {
            writeln!(out, "Found {count} matches").map_err(|e| e.to_string())?;
        }
    }
    Ok(Some(count > 0))
}

/// Which fields a pattern is tried on.
#[derive(Default, Clone)]
struct Fields {
    name: bool,
    description: bool,
    category_name: bool,
    category: bool,
    homepage: bool,
    license: bool,
}

impl Fields {
    fn matches(&self, m: &Matcher, cat: &str, p: &Package) -> bool {
        let none = !(self.name
            || self.description
            || self.category_name
            || self.category
            || self.homepage
            || self.license);
        ((self.name || none) && m.is_match(&p.name))
            || (self.description && m.is_match(&p.description))
            || (self.category_name && m.is_match(&format!("{cat}/{}", p.name)))
            || (self.category && m.is_match(cat))
            || (self.homepage && m.is_match(&p.homepage))
            || (self.license && m.is_match(&p.licenses))
    }
}

/// The tests on the command line, in order. A pattern ends a test: the field
/// and match options before it belong to it, and the next test starts afresh.
/// A package must pass all of them.
fn tests(argv: &[String]) -> Result<Vec<(Fields, Matcher)>, String> {
    let mut out = Vec::new();
    let (mut fields, mut kind) = (Fields::default(), Kind::Regex);
    let apply = |name: &str, fields: &mut Fields, kind: &mut Kind| match name {
        "s" | "name" => fields.name = true,
        "S" | "description" => fields.description = true,
        "A" | "category-name" => fields.category_name = true,
        "C" | "category" => fields.category = true,
        "H" | "homepage" => fields.homepage = true,
        "L" | "license" => fields.license = true,
        "r" | "regex" => *kind = Kind::Regex,
        "regex-case" => *kind = Kind::RegexCase,
        "e" | "exact" => *kind = Kind::Exact,
        "z" | "substring" => *kind = Kind::Substring,
        "b" | "begin" => *kind = Kind::Begin,
        "end" => *kind = Kind::End,
        _ => {}
    };
    let mut it = argv.iter();
    let mut only_patterns = false;
    while let Some(a) = it.next() {
        let pattern = if only_patterns {
            Some(a.as_str())
        } else if a == "--" {
            only_patterns = true;
            None
        } else if let Some(long) = a.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or(long);
            if WITH_VALUE.contains(&name) && !long.contains('=') {
                it.next();
            }
            apply(name, &mut fields, &mut kind);
            None
        } else if a.len() > 1 && a.starts_with('-') {
            for c in a[1..].chars() {
                apply(&c.to_string(), &mut fields, &mut kind);
            }
            None
        } else {
            Some(a.as_str())
        };
        if let Some(pat) = pattern {
            out.push((std::mem::take(&mut fields), Matcher::new(pat, kind)?));
            kind = Kind::Regex;
        }
    }
    Ok(out)
}

/// The installed packages by `category/name`; empty when there is no database.
fn load_installed(common: &Common, s: &Setting, db_repos: &[&str]) -> HashMap<String, Vec<Inst>> {
    let mut map: HashMap<String, Vec<Inst>> = HashMap::new();
    let Ok(db) = ReadDb::open(common) else {
        return map;
    };
    for pkg in Pkg::all(&db).unwrap_or_default() {
        let field = |n: &str| db.field(&pkg.key, n).unwrap_or_default();
        let iuse = field("IUSE");
        let use_on = field("USE");
        let on: Vec<&str> = use_on.split_whitespace().collect();
        let mut items: Vec<(String, &str)> = Vec::new();
        let names: std::collections::BTreeSet<&str> = iuse
            .split_whitespace()
            .map(|w| w.trim_start_matches(['+', '-']))
            .collect();
        for n in names {
            items.push((n.to_string(), if on.contains(&n) { "" } else { "-" }));
        }
        map.entry(format!("{}/{}", pkg.key.category, pkg.pn))
            .or_default()
            .push(Inst {
                version: pkg.pv.clone(),
                slot: pkg.slot.clone(),
                time: field("BUILD_TIME").trim().parse().ok(),
                flags: installed_flags(&items, &s.expand),
                origin: if db_repos.iter().any(|r| *r == field("repository").trim()) {
                    ""
                } else {
                    "[?]"
                },
                marks: eixview::marks_of_words(&field("PROPERTIES"), &field("RESTRICT")),
            });
    }
    for v in map.values_mut() {
        v.sort_by(|a, b| {
            portage_versions::vercmp(&a.version, &b.version)
                .unwrap_or(0)
                .cmp(&0)
        });
    }
    map
}

/// Enabled flags first, then disabled ones with a `-`, expanded variables last.
fn installed_flags(items: &[(String, &str)], expand: &[String]) -> String {
    // Enabled come before disabled inside every group, each sorted by name.
    let mut ordered: Vec<(String, &str)> = items.to_vec();
    ordered.sort_by(|a, b| {
        a.1.is_empty()
            .cmp(&b.1.is_empty())
            .reverse()
            .then_with(|| eixview::natural(&a.0, &b.0))
    });
    eixview::flag_list_keep_order(&ordered, expand)
}

struct View<'a> {
    db: &'a Db,
    category: &'a str,
    pkg: &'a Package,
    inst: &'a [Inst],
    setting: &'a Setting,
    /// The `package.mask` entries by `category/name`, with their comments.
    masks: &'a Masks,
}

/// What `package.mask` says about each package.
struct Masks(HashMap<String, Vec<(portage_dep::Atom, Vec<String>)>>);

impl Masks {
    /// Reads the mask files, but only when `wanted`.
    fn load(common: &Common, db: &Db, wanted: bool) -> Masks {
        let mut map: HashMap<String, Vec<(portage_dep::Atom, Vec<String>)>> = HashMap::new();
        if !wanted {
            return Masks(map);
        }
        let mut paths: Vec<PathBuf> = db
            .overlays
            .iter()
            .map(|(path, _)| PathBuf::from(path).join("profiles/package.mask"))
            .collect();
        paths.extend(
            eixprofile::chain(&common.root)
                .iter()
                .map(|d| d.join("package.mask")),
        );
        for (atom, comment) in eixprofile::mask_entries(&paths) {
            if let Some(a) = portage_dep::parse_match_atom(&atom) {
                map.entry(format!("{}/{}", a.category, a.package))
                    .or_default()
                    .push((a, comment));
            }
        }
        Masks(map)
    }
}

impl View<'_> {
    /// The comment lines of the `package.mask` entries that mask `v`.
    fn reasons(&self, v: &Version) -> Vec<String> {
        if v.mask & 1 == 0 {
            return Vec::new();
        }
        let repo = self
            .db
            .overlays
            .get(v.overlay as usize)
            .map_or("", |o| o.1.as_str());
        let cand = format!("{}-{}:{}::{repo}", self.cp(), v.string(), v.slot);
        self.masks
            .0
            .get(&self.cp())
            .into_iter()
            .flatten()
            .filter(|(a, _)| portage_dep::match_atom_matches_candidate(a, &cand, None))
            .map(|(_, c)| c.clone())
            .filter(|c| !c.is_empty())
            .collect::<Vec<_>>()
            .join(&String::new())
    }

    fn cp(&self) -> String {
        format!("{}/{}", self.category, self.pkg.name)
    }

    /// The slots of the package in order of their oldest version, each with its
    /// best version and the installed versions in it.
    fn slots(&self) -> Vec<(Option<&Version>, Vec<&Inst>)> {
        let name = |s: &str| s.split('/').next().unwrap_or("").to_string();
        let mut names: Vec<String> = Vec::new();
        for v in &self.pkg.versions {
            if !names.contains(&name(&v.slot)) {
                names.push(name(&v.slot));
            }
        }
        names
            .iter()
            .map(|n| {
                let vs: Vec<&Version> = self
                    .pkg
                    .versions
                    .iter()
                    .filter(|v| name(&v.slot) == *n)
                    .collect();
                let have: Vec<&Inst> = self.inst.iter().filter(|i| name(&i.slot) == *n).collect();
                (eixview::best(&vs, self.setting), have)
            })
            .collect()
    }

    /// Whether some slot should move to a better version (`Greater`) or back to
    /// an older or less testing one (`Less`).
    fn recommends(&self, what: std::cmp::Ordering) -> bool {
        use std::cmp::Ordering::{Equal, Greater, Less};
        if self.inst.is_empty() {
            return false;
        }
        self.slots().iter().any(|(best, have)| {
            let Some(b) = best else {
                // Installed, but no version on offer at all.
                return what == Less && !have.is_empty();
            };
            let stable = eixview::is_stable_visible(b, &self.setting.arch);
            let Some(top) = have.iter().max_by(|x, y| {
                portage_versions::vercmp(&x.version, &y.version)
                    .unwrap_or(0)
                    .cmp(&0)
            }) else {
                // A slot that is not installed yet counts when its stable version is
                // newer than everything installed.
                let newest = self
                    .inst
                    .iter()
                    .map(|i| i.version.as_str())
                    .max_by(|x, y| portage_versions::vercmp(x, y).unwrap_or(0).cmp(&0));
                return what == Greater
                    && stable
                    && newest.is_some_and(|n| {
                        portage_versions::vercmp(&b.string(), n).unwrap_or(0) > 0
                    });
            };
            // Only testing versions on offer count as a step back, whatever their number.
            if !stable {
                return what == Less;
            }
            match portage_versions::vercmp(&b.string(), &top.version)
                .unwrap_or(0)
                .cmp(&0)
            {
                Greater => what == Greater,
                Less => what == Less,
                Equal => false,
            }
        })
    }
}

fn date(t: Option<i64>, fmt: &str) -> Option<String> {
    Local
        .timestamp_opt(t?, 0)
        .single()
        .map(|d| d.format(fmt).to_string())
}

/// Writes one package in the form the options ask for.
fn show(
    v: &View,
    p: &Parsed,
    output: Output,
    colour: bool,
    out: &mut Vec<u8>,
) -> Result<(), String> {
    let mut text = String::new();
    if output == Output::Json {
        text = package_json(v);
    } else if p.has(&["#", "only-names"]) {
        text = format!("{}\n", v.cp());
    } else if let Some(f) = p.value(&["format"]) {
        text = format_text(f, v)?;
    } else if p.has(&["c", "compact"]) && !p.has(&["N", "normal"]) {
        text = compact(v, colour);
    } else {
        normal(v, p, colour, &mut text);
    }
    out.extend(text.as_bytes());
    Ok(())
}

fn mark(v: &View, compact: bool) -> &'static str {
    if v.inst.is_empty() {
        if compact { "[N]" } else { "*" }
    } else if v.recommends(std::cmp::Ordering::Greater) {
        if v.recommends(std::cmp::Ordering::Less) {
            "[U?]"
        } else {
            "[U]"
        }
    } else if v.recommends(std::cmp::Ordering::Less) {
        "[?]"
    } else {
        "[I]"
    }
}

fn compact(v: &View, colour: bool) -> String {
    let s = v.setting;
    let all: Vec<&Version> = v.pkg.versions.iter().collect();
    let inner = if v.inst.is_empty() {
        match eixview::best(&all, s) {
            Some(b) => eixview::compact_token(b, s),
            None => "--".to_string(),
        }
    } else {
        let have: Vec<String> = v
            .inst
            .iter()
            .map(|i| {
                let d = date(i.time, "%d/%m/%Y").map_or(String::new(), |d| format!("@{d}"));
                format!(
                    "{}{}{}{d}",
                    i.version,
                    eixview::slot_suffix(&i.slot),
                    i.origin
                )
            })
            .collect();
        // When some slot should change, the best version of every installed slot is shown.
        let better: Vec<String> = if v.recommends(std::cmp::Ordering::Greater)
            || v.recommends(std::cmp::Ordering::Less)
        {
            let bests: Vec<&Version> = v.slots().into_iter().filter_map(|(b, _)| b).collect();
            // Testing versions are listed only when no slot has a stable one.
            let stable: Vec<&Version> = bests
                .iter()
                .copied()
                .filter(|b| eixview::is_stable_visible(b, &s.arch))
                .collect();
            let list = if stable.is_empty() { bests } else { stable };
            if list.is_empty() {
                return format!(
                    "{} {} ({} -> ??): {}\n",
                    eixview::paint(colour, mark(v, true)),
                    v.cp(),
                    have.join(" "),
                    v.pkg.description
                );
            }
            list.into_iter()
                .map(|b| format!("{}{}", eixview::compact_token(b, s), eixview::marks(b)))
                .collect()
        } else {
            Vec::new()
        };
        if better.is_empty() {
            have.join(" ")
        } else {
            format!("{} -> {}", have.join(" "), better.join(" "))
        }
    };
    format!(
        "{} {} ({inner}): {}\n",
        eixview::paint(colour, mark(v, true)),
        v.cp(),
        v.pkg.description
    )
}

fn normal(v: &View, p: &Parsed, colour: bool, text: &mut String) {
    let s = v.setting;
    const TITLE: usize = 21;
    let line =
        |label: &str, value: &str| format!("     {:<w$}{value}\n", format!("{label}:"), w = TITLE);
    text.push_str(&format!(
        "{} {}\n",
        eixview::paint(colour, mark(v, false)),
        v.cp()
    ));
    let avail = if p.has(&["l", "versionlines"]) {
        eixview::version_lines(v.pkg, s, &|ver| v.reasons(ver))
    } else {
        eixview::available(v.pkg, s)
    };
    text.push_str(&line("Available versions", &avail));
    if !v.inst.is_empty() {
        let items: Vec<String> = v
            .inst
            .iter()
            .map(|i| {
                let marks = &i.marks;
                let when =
                    date(i.time, "%H:%M:%S %d/%m/%Y").map_or(String::new(), |d| format!("({d})"));
                let flags = if i.flags.is_empty() {
                    String::new()
                } else {
                    format!("({})", i.flags)
                };
                format!(
                    "{}{}{marks}{}{when}{flags}",
                    i.version,
                    eixview::slot_suffix(&i.slot),
                    i.origin
                )
            })
            .collect();
        // Several versions share the line, or one per line with `-l`.
        let sep = if p.has(&["l", "versionlines"]) {
            format!("\n{}", " ".repeat(5 + TITLE))
        } else {
            " ".to_string()
        };
        text.push_str(&line("Installed versions", &items.join(&sep)));
    }
    if !v.pkg.homepage.is_empty() {
        text.push_str(&line("Homepage", &v.pkg.homepage));
    }
    if !v.pkg.description.is_empty() {
        text.push_str(&line("Description", &v.pkg.description));
    }
    text.push('\n');
}

/// The `--format` text with the package fields filled in.
fn format_text(f: &str, v: &View) -> Result<String, String> {
    let mut out = String::new();
    let mut it = f.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\\' => match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            },
            '<' => {
                let mut name = String::new();
                for n in it.by_ref() {
                    if n == '>' {
                        break;
                    }
                    name.push(n);
                }
                out.push_str(&match name.as_str() {
                    "category" => v.category.to_string(),
                    "name" => v.pkg.name.clone(),
                    "description" => v.pkg.description.clone(),
                    "homepage" => v.pkg.homepage.clone(),
                    "licenses" => v.pkg.licenses.clone(),
                    other => {
                        return Err(format!("--format field <{other}> is not implemented yet"));
                    }
                });
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

fn package_json(v: &View) -> String {
    let versions: Vec<String> = v
        .pkg
        .versions
        .iter()
        .map(|x| {
            let repo = v.db.overlays.get(x.overlay as usize).map(|o| o.1.as_str());
            json::object(&[
                ("version", json::string(&x.string())),
                ("slot", json::string(&x.slot)),
                ("keywords", json::string(&x.keywords)),
                ("eapi", json::string(&x.eapi)),
                ("repo", json::opt(repo)),
                ("masked", (x.mask & 3 != 0).to_string()),
            ])
        })
        .collect();
    let installed: Vec<String> = v
        .inst
        .iter()
        .map(|i| {
            json::object(&[
                ("version", json::string(&i.version)),
                ("slot", json::string(&i.slot)),
            ])
        })
        .collect();
    let line = json::object(&[
        ("category", json::string(v.category)),
        ("name", json::string(&v.pkg.name)),
        ("description", json::string(&v.pkg.description)),
        ("homepage", json::string(&v.pkg.homepage)),
        ("licenses", json::string(&v.pkg.licenses)),
        ("versions", json::array(&versions)),
        ("installed", json::array(&installed)),
    ]);
    format!("{line}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(args: &[&str]) -> Parsed {
        args::parse(
            &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            WITH_VALUE,
        )
        .unwrap()
    }

    /// The colour matrix: forced on wins over a pipe and over `NO_COLOR`,
    /// forced off wins, otherwise a terminal without `NO_COLOR` is needed.
    /// Flag behaviour probed on host eix 0.36.9 (GPL-2, behaviour only).
    #[test]
    fn colour_matrix() {
        assert!(!colour_on(&parsed(&[]), false, false).unwrap());
        assert!(colour_on(&parsed(&[]), false, true).unwrap());
        assert!(!colour_on(&parsed(&[]), true, true).unwrap());
        assert!(colour_on(&parsed(&["-F"]), false, false).unwrap());
        assert!(colour_on(&parsed(&["-F"]), true, false).unwrap());
        assert!(!colour_on(&parsed(&["-n"]), false, true).unwrap());
        assert!(!colour_on(&parsed(&["-F", "-n"]), false, false).unwrap());
        assert!(colour_on(&parsed(&["-n", "-F"]), false, false).unwrap());
        assert!(colour_on(&parsed(&["--color=always"]), true, false).unwrap());
        assert!(!colour_on(&parsed(&["--color=never"]), false, true).unwrap());
        assert!(colour_on(&parsed(&["--color=auto"]), false, true).unwrap());
        assert!(!colour_on(&parsed(&["--color=auto"]), false, false).unwrap());
        assert!(colour_on(&parsed(&["--color", "always"]), true, false).unwrap());
        assert!(colour_on(&parsed(&["--color=always", "-n"]), false, false).unwrap());
        assert!(!colour_on(&parsed(&["-F", "--color=never"]), false, false).unwrap());
        assert!(colour_on(&parsed(&["--color=bogus"]), false, false).is_err());
    }
}
