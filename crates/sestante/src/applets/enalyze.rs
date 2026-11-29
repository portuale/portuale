//! `enalyze`: analyse the installed packages' USE flags and keywords. It only
//! reads; whatever would save a file is refused.

mod data;
mod print;

use std::collections::BTreeMap;
use std::io::Write;

use super::args::{self, Parsed};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use data::{Flags, Installed, System, analyse, installed, keyword_of};
use print::wrap;

const USAGE: &str = "usage: enalyze [-h] [-q] [-V] analyze|rebuild [options] TARGET
  analyze (a)  use | keywords | packages    report how installed packages use USE flags and keywords
    -u, --unset         also list unset USE flags
    -v, --verbose       list the packages too
    -P, --prepend STR   put STR in front of every line (use and keywords reports: not the packages one)
    -W, --width N       wrap `packages` lines at N columns [80]
  rebuild (r)  use | keywords               show the package.use / package.keywords lines the installed packages need
    -p, --pretend       required: this tool never writes a file
    -e, --exact         write =cat/pkg-version atoms
    -s, --slot          write cat/pkg:slot atoms
    -v, --verbose       more counts";
const GLOBAL: &[&str] = &[
    "h", "help", "q", "quiet", "C", "nocolor", "no-color", "N", "no-pipe", "V", "version", "debug",
];
const ANALYZE: &[&str] = &[
    "u", "unset", "v", "verbose", "P", "prepend", "W", "width", "G",
];
const ANALYZE_LATER: &[&str] = &["p", "prefix"];
const REBUILD: &[&str] = &["p", "pretend", "e", "exact", "s", "slot", "v", "verbose"];

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "enalyze: {msg}");
    crate::EXIT_ERROR
}

/// Runs `enalyze`.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["P", "prepend", "W", "width"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if p.has(&["V", "version"]) {
        let _ = writeln!(out, "enalyze (sestante)");
        return 0;
    }
    let Some(module) = p.pos.first() else {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    };
    let analyze = match module.as_str() {
        "a" | "analyze" => true,
        "r" | "rebuild" => false,
        other => return fail(err, &format!("unknown module '{other}'")),
    };
    let known: Vec<&str> = [
        GLOBAL,
        if analyze { ANALYZE } else { REBUILD },
        ANALYZE_LATER,
    ]
    .concat()
    .into_iter()
    .filter(|n| analyze || !ANALYZE_LATER.contains(n) || REBUILD.contains(n))
    .collect();
    if let Some(bad) = p.unknown(&known) {
        return fail(err, &format!("{bad} is not an option of enalyze {module}"));
    }
    if analyze && p.has(ANALYZE_LATER) {
        return fail(err, "--prefix is not implemented yet");
    }
    let width = match p.value(&["W", "width"]).map(str::parse::<usize>) {
        Some(Ok(w)) => w,
        Some(Err(_)) => return fail(err, "-W needs a whole number"),
        None if analyze => 80,
        None => 79,
    };
    let valid: &[&str] = if analyze {
        &["use", "pkguse", "keywords", "packages", "unmask"]
    } else {
        &["use", "keywords", "unmask"]
    };
    let Some(target) = p.pos[1..].iter().find(|t| valid.contains(&t.as_str())) else {
        let _ = writeln!(err, "enalyze: no valid target given\n{USAGE}");
        return crate::EXIT_ERROR;
    };
    if matches!(target.as_str(), "pkguse" | "unmask") {
        return fail(err, &format!("{target} is not implemented yet"));
    }
    if !analyze && !p.has(&["p", "pretend"]) {
        return fail(
            err,
            "rebuild without --pretend writes files: not implemented yet",
        );
    }
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    let sys = System::load(common);
    let pkgs = match installed(common, &db) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    let mut cx = Cx {
        sys: &sys,
        pkgs: &pkgs,
        p: &p,
        quiet: p.has(&["q", "quiet"]),
        verbose: p.has(&["v", "verbose"]),
        json: common.output == Output::Json,
        width,
        out,
    };
    match (analyze, target.as_str()) {
        (true, "use") => cx.analyse_use(),
        (true, "keywords") => {
            if sys.use_flags.contains("prefix") {
                return fail(err, "keywords on a prefix system is not implemented yet");
            }
            cx.analyse_keywords();
        }
        (true, _) => cx.analyse_packages(),
        (false, "use") => cx.rebuild_use(),
        (false, _) => {
            if sys.use_flags.contains("prefix") {
                return fail(err, "keywords on a prefix system is not implemented yet");
            }
            cx.rebuild_keywords();
        }
    }
    0
}

/// What one run works with.
struct Cx<'a> {
    sys: &'a System,
    pkgs: &'a [Installed],
    p: &'a Parsed,
    quiet: bool,
    verbose: bool,
    json: bool,
    width: usize,
    out: &'a mut dyn Write,
}

/// The packages that use a flag or keyword in each way.
#[derive(Default)]
struct Users {
    /// `(sign, packages)`: `+`, `-`, `unset` for flags; ` `, `~`, `-` for keywords.
    by_sign: BTreeMap<&'static str, Vec<String>>,
}

impl<'a> Cx<'a> {
    fn line(&mut self, s: &str) {
        let _ = writeln!(self.out, "{s}");
    }

    fn prepend(&self) -> String {
        self.p
            .value(&["P", "prepend"])
            .unwrap_or_default()
            .to_string()
    }

    fn non_virtual(&self) -> impl Iterator<Item = &Installed> {
        self.pkgs.iter().filter(|p| p.pkg.key.category != "virtual")
    }

    /// One row of the flag and keyword reports.
    fn row(&mut self, name: &str, sign: &str, (dots, default): (usize, bool), pkgs: &[String]) {
        let mut pkgs = pkgs.to_vec();
        pkgs.sort();
        let key = match sign {
            "unset" | " " => format!(" {name}"),
            s => format!("{s}{name}"),
        };
        let marker = if default { "default" } else { "......." };
        let head = format!(
            "{}{key} {} {marker} {:>5}",
            self.prepend(),
            ".".repeat(dots.saturating_sub(name.chars().count())),
            pkgs.len()
        );
        if !self.verbose {
            self.line(&head);
            return;
        }
        let pad = " ".repeat(if dots == 35 { 52 } else { 37 });
        for (i, cpv) in pkgs.iter().enumerate() {
            if i == 0 {
                self.line(&format!("{head} {cpv}"));
            } else {
                self.line(&format!("{pad}{cpv}"));
            }
        }
    }

    fn analyse_use(&mut self) {
        let mut users: BTreeMap<String, Users> = BTreeMap::new();
        for p in self.non_virtual() {
            let Flags { plus, minus, unset } = analyse(self.sys, p, false);
            let mut add = |set: &std::collections::BTreeSet<String>, sign: &'static str| {
                for f in set {
                    users
                        .entry(f.clone())
                        .or_default()
                        .by_sign
                        .entry(sign)
                        .or_default()
                        .push(p.cpv.clone());
                }
            };
            add(&plus, "+");
            add(&minus, "-");
            if self.p.has(&["u", "unset"]) {
                add(&unset, "unset");
            }
        }
        if self.json {
            for (flag, u) in &users {
                for (sign, pkgs) in &u.by_sign {
                    let mut pkgs = pkgs.clone();
                    pkgs.sort();
                    let state = match *sign {
                        "+" => "enabled",
                        "-" => "disabled",
                        _ => "unset",
                    };
                    let default = *sign == "+" && self.sys.use_flags.contains(flag);
                    self.line(&json::object(&[
                        ("flag", json::string(flag)),
                        ("state", json::string(state)),
                        ("default", default.to_string()),
                        ("count", pkgs.len().to_string()),
                        (
                            "packages",
                            json::array(&pkgs.iter().map(|c| json::string(c)).collect::<Vec<_>>()),
                        ),
                    ]));
                }
            }
            return;
        }
        if self.verbose {
            self.line(" Flag                                 System  #pkgs   cat/pkg-ver");
        } else if !self.quiet {
            self.line(" Flag                                 System  #pkgs");
        }
        for (flag, u) in &users {
            for sign in ["+", "-", "unset"] {
                if let Some(pkgs) = u.by_sign.get(sign).filter(|v| !v.is_empty()) {
                    let default = sign == "+" && self.sys.use_flags.contains(flag);
                    self.row(flag, sign, (35, default), pkgs);
                }
            }
        }
        if !self.quiet {
            self.line(&"=".repeat(51));
            self.line(&format!(
                "Total number of flags in report = {}",
                users.len()
            ));
            if self.verbose {
                self.line(&format!(
                    "Total number of installed ebuilds = {}",
                    self.pkgs.len()
                ));
            }
            self.line("");
        }
    }

    /// The keyword each non-virtual package was installed with.
    fn keywords(&self) -> (Vec<(&'a Installed, String)>, Vec<String>) {
        let mut all = Vec::new();
        let mut mismatched = Vec::new();
        for p in self.pkgs.iter().filter(|p| p.pkg.key.category != "virtual") {
            let (k, bad) = keyword_of(self.sys, p);
            if bad {
                mismatched.push(p.cpv.clone());
            }
            all.push((p, k));
        }
        (all, mismatched)
    }

    fn analyse_keywords(&mut self) {
        let (all, mismatched) = self.keywords();
        let mut users: BTreeMap<String, Users> = BTreeMap::new();
        for (p, k) in &all {
            let (sign, name) = match k.chars().next() {
                Some('~') => ("~", &k[1..]),
                Some('-') => ("-", &k[1..]),
                _ => (" ", k.as_str()),
            };
            users
                .entry(name.to_string())
                .or_default()
                .by_sign
                .entry(sign)
                .or_default()
                .push(p.cpv.clone());
        }
        let in_system = |sign: &str, name: &str| {
            let key = if sign == " " {
                name.to_string()
            } else {
                format!("{sign}{name}")
            };
            self.sys.accept.contains(&key)
        };
        if self.json {
            for (name, u) in &users {
                for (sign, pkgs) in &u.by_sign {
                    let mut pkgs = pkgs.clone();
                    pkgs.sort();
                    let state = match *sign {
                        "~" => "testing",
                        "-" => "missing",
                        _ => "stable",
                    };
                    let default = in_system(sign, name);
                    self.line(&json::object(&[
                        ("keyword", json::string(name)),
                        ("state", json::string(state)),
                        ("default", default.to_string()),
                        ("count", pkgs.len().to_string()),
                        (
                            "packages",
                            json::array(&pkgs.iter().map(|c| json::string(c)).collect::<Vec<_>>()),
                        ),
                    ]));
                }
            }
            return;
        }
        self.line("");
        if self.verbose {
            self.line(&format!("Current system ARCH = {}", self.sys.arch));
            self.line(&format!(
                "Current system ACCEPT_KEYWORDS = {}",
                self.sys.accept.join(" ")
            ));
            self.line(" Keyword               System  #pkgs   cat/pkg-ver");
        } else if !self.quiet {
            self.line(" Keyword               System  #pkgs");
        }
        for (name, u) in &users {
            for sign in [" ", "~", "-"] {
                if let Some(pkgs) = u.by_sign.get(sign).filter(|v| !v.is_empty()) {
                    let default = in_system(sign, name);
                    self.row(name, sign, (20, default), pkgs);
                    if self.verbose && sign != "-" {
                        self.line("");
                        self.line("");
                    }
                }
            }
        }
        if !self.quiet {
            self.mismatch_block(&mismatched);
            self.line(&"=".repeat(51));
            self.line(&format!(
                "Total number of keywords in report = {}",
                users.len()
            ));
            if self.verbose {
                self.line(&format!(
                    "Total number of installed ebuilds = {}",
                    self.pkgs.len()
                ));
            }
            self.line("");
        }
    }

    fn mismatch_block(&mut self, mismatched: &[String]) {
        if mismatched.is_empty() {
            return;
        }
        self.line(&"_".repeat(49));
        self.line("The following packages were found to have a ");
        self.line("different recorded ARCH than the current system ARCH");
        for cpv in mismatched {
            self.line(&format!("\t {cpv}"));
        }
    }

    fn analyse_packages(&mut self) {
        let key_width: usize = if self.verbose { 45 } else { 1 };
        let unset = self.p.has(&["u", "unset"]);
        if self.json {
            for p in self.pkgs {
                let f = analyse(self.sys, p, false);
                let list = |s: &std::collections::BTreeSet<String>| {
                    json::array(&s.iter().map(|x| json::string(x)).collect::<Vec<_>>())
                };
                let un = if unset { list(&f.unset) } else { "[]".into() };
                let row = json::object(&[
                    ("package", json::string(&p.cpv)),
                    ("enabled", list(&f.plus)),
                    ("disabled", list(&f.minus)),
                    ("unset", un),
                ]);
                let _ = writeln!(self.out, "{row}");
            }
            return;
        }
        self.line("   cat/pkg-ver                             USE Flags");
        let prepend = self.prepend();
        for p in self.pkgs {
            let f = analyse(self.sys, p, false);
            let mut words: Vec<String> = f.plus.iter().cloned().collect();
            words.extend(f.minus.iter().map(|x| format!("-{x}")));
            if unset {
                words.extend(f.unset.iter().map(|x| format!("-{x}")));
            }
            let key = format!("{prepend}{}", p.cpv);
            let text = words.join(", ");
            let line = if key_width > 1 {
                let head = format!("{key}{}", ".".repeat(key_width.saturating_sub(key.len())));
                if text.is_empty() {
                    head
                } else {
                    wrap(&text, self.width, &head, &" ".repeat(key_width + 1))
                }
            } else if text.is_empty() {
                format!("{key} ")
            } else {
                wrap(
                    &text,
                    self.width,
                    &format!("{key} "),
                    &" ".repeat(key.len() + 1),
                )
            };
            let _ = writeln!(self.out, "{line}");
        }
        if !self.quiet {
            self.line(&"=".repeat(51));
            self.line(&format!(
                "Total number of installed ebuilds = {}",
                self.pkgs.len()
            ));
            self.line("");
        }
    }

    /// The name a rebuild line uses: `=cat/pkg-ver`, `cat/pkg:slot` or `cat/pkg`.
    fn atom(&self, p: &Installed, many: bool) -> String {
        if self.p.has(&["e", "exact"]) {
            format!("={}", p.cpv)
        } else if self.p.has(&["s", "slot"]) || many {
            format!("{}:{}", p.cp(), p.pkg.slot_only())
        } else {
            p.cp()
        }
    }

    fn rebuild_intro(&mut self, plural: &str, singular: &str) {
        if !self.quiet {
            self.line("");
            self.line(&format!(
                "  -- These are the installed packages & {plural} that were detected"
            ));
            self.line(&format!(
                "     to need {singular} settings other than the defaults."
            ));
            self.line("");
        }
    }

    fn rebuild_use(&mut self) {
        // Per package name: the installed versions that differ from the defaults.
        let mut data: BTreeMap<String, Vec<(&Installed, Vec<String>)>> = BTreeMap::new();
        for p in self.pkgs {
            let f = analyse(self.sys, p, true);
            let mut flags: Vec<String> = f.plus.into_iter().collect();
            flags.extend(f.minus.into_iter().map(|m| format!("-{m}")));
            flags.sort();
            if !flags.is_empty() {
                data.entry(p.cp()).or_default().push((p, flags));
            }
        }
        if self.json {
            for list in data.values() {
                for (p, flags) in list {
                    let many = list.len() > 1;
                    let row = json::object(&[
                        ("package", json::string(&self.atom(p, many))),
                        (
                            "use",
                            json::array(&flags.iter().map(|f| json::string(f)).collect::<Vec<_>>()),
                        ),
                    ]);
                    self.line(&row);
                }
            }
            return;
        }
        if !self.quiet {
            self.line("");
            self.line("  -- Scanning installed packages for USE flag settings that");
            self.line("     do not match the default settings");
        }
        if self.verbose {
            self.line("");
            self.line(&format!(
                "  -- Found {} packages that need entries",
                data.len()
            ));
        }
        if data.is_empty() {
            return;
        }
        self.rebuild_intro("use flags", "use flag");
        for list in data.values() {
            for (p, flags) in list {
                let key = format!("  {}", self.atom(p, list.len() > 1));
                let text = wrap(
                    &flags.join(" "),
                    self.width,
                    &format!("{key} "),
                    &" ".repeat(key.len() + 1),
                );
                self.line(&text);
            }
        }
        if self.verbose {
            self.line("");
            self.line("  -- Totals");
            self.line(&format!("     {} different packages", data.len()));
        }
    }

    fn rebuild_keywords(&mut self) {
        let (all, mismatched) = self.keywords();
        let mut data: BTreeMap<String, Vec<(&Installed, String)>> = BTreeMap::new();
        for (p, k) in all {
            if !(k.starts_with('~') || k.starts_with('-')) || self.sys.accept.contains(&k) {
                continue;
            }
            let word = if k.starts_with('~') {
                k
            } else {
                "**".to_string()
            };
            data.entry(p.cp()).or_default().push((p, word));
        }
        if self.json {
            for list in data.values() {
                for (p, k) in list {
                    let row = json::object(&[
                        ("package", json::string(&self.atom(p, list.len() > 1))),
                        ("keyword", json::string(k)),
                    ]);
                    self.line(&row);
                }
            }
            return;
        }
        if self.verbose {
            self.line(&format!("Current system ARCH = {}", self.sys.arch));
            self.line(&format!(
                "Current system ACCEPT_KEYWORDS = {}",
                self.sys.accept.join(" ")
            ));
        }
        if !data.is_empty() {
            self.rebuild_intro("keywords", "keyword");
            for list in data.values() {
                for (p, k) in list {
                    let key = self.atom(p, list.len() > 1);
                    let text = wrap(
                        k,
                        self.width,
                        &format!("{key} "),
                        &" ".repeat(key.len() + 1),
                    );
                    self.line(&text);
                }
            }
        }
        if !self.quiet {
            self.mismatch_block(&mismatched);
            self.line(&"=".repeat(51));
            self.line(&format!(
                "Total number of entries in report = {}",
                data.len()
            ));
            if self.verbose {
                self.line(&format!(
                    "Total number of installed ebuilds = {}",
                    self.pkgs.len()
                ));
            }
            self.line("");
        }
    }
}
