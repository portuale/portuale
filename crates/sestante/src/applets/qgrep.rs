//! `qgrep`: search the ebuilds of a repository, the ebuilds recorded in the
//! installed-package database (`-J`), or a repository's eclasses (`-E`).
//!
//! Portage: qgrep.c, `qgrep_main` and `qgrep_cache_cb`.

use std::fs;
use std::io::Write;
use std::path::Path;

use portage_vdb::EntryKey;
use regex::{Regex, RegexBuilder};

use super::args::{self, Parsed};
use super::atom_split::Split;
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::Tree;

const USAGE: &str = "usage: qgrep [-J|-E] [-I] [-i] [-e|-x] [-N] [-c|-l|-L] [-s] [-S SKIP] [-B N] [-A N] [-R] [-v] [-q] <pattern> [pkgname]...  : grep ebuilds, installed ebuilds (-J) or eclasses (-E)";
const KNOWN: &[&str] = &[
    "I",
    "invert-match",
    "i",
    "ignore-case",
    "N",
    "atom-name",
    "c",
    "count",
    "l",
    "list",
    "L",
    "invert-list",
    "e",
    "regexp",
    "x",
    "extended",
    "J",
    "installed",
    "E",
    "eclass",
    "s",
    "skip-comments",
    "R",
    "repo",
    "S",
    "skip",
    "B",
    "before",
    "A",
    "after",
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
const MAX_CONTEXT: usize = 254;

/// A line test: a plain substring or a regular expression.
enum Pattern {
    Text { needle: String, fold: bool },
    Regex(Regex),
}

impl Pattern {
    fn new(text: &str, regex: bool, fold: bool) -> Result<Pattern, String> {
        if regex {
            RegexBuilder::new(text)
                .case_insensitive(fold)
                .build()
                .map(Pattern::Regex)
                .map_err(|e| format!("{text}: {e}"))
        } else {
            let needle = if fold {
                text.to_lowercase()
            } else {
                text.to_string()
            };
            Ok(Pattern::Text { needle, fold })
        }
    }

    fn found(&self, line: &str) -> bool {
        match self {
            Pattern::Text { needle, fold: true } => line.to_lowercase().contains(needle),
            Pattern::Text { needle, .. } => line.contains(needle.as_str()),
            Pattern::Regex(r) => r.is_match(line),
        }
    }
}

/// Where the files to grep come from.
#[derive(Clone, Copy)]
enum Mode {
    /// The ebuild of every repository package.
    Tree,
    /// The ebuild stored in each installed-package entry.
    Installed,
    /// The `.eclass` files of every repository.
    Eclasses,
}

/// Runs `qgrep`; 0 when a line (or file, with `-l`/`-L`) was reported.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["S", "skip", "B", "before", "A", "after"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "qgrep", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qgrep"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    let mode = match mode(&p) {
        Ok(m) => m,
        Err(e) => return fail(err, &e),
    };
    let opts = match Opts::new(&p) {
        Ok(o) => o,
        Err(e) => return fail(err, &e),
    };
    match search(common, mode, &opts, common.output, out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

/// `-J` and `-E` name different sources, so together they are a mistake
/// rather than a silent preference for one of them.
fn mode(p: &Parsed) -> Result<Mode, String> {
    match (p.has(&["J", "installed"]), p.has(&["E", "eclass"])) {
        (true, true) => Err("--installed and --eclass cannot be combined".to_string()),
        (true, false) => Ok(Mode::Installed),
        (false, true) => Ok(Mode::Eclasses),
        (false, false) => Ok(Mode::Tree),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qgrep: {msg}");
    crate::EXIT_ERROR
}

/// The options turned into what the search needs.
struct Opts {
    pattern: Pattern,
    skip: Option<Pattern>,
    /// Package names that narrow the search; empty when it takes them all.
    atoms: Vec<String>,
    invert: bool,
    comments: bool,
    before: usize,
    after: usize,
    /// `-N` or `-R`: label with the atom instead of the file name.
    by_atom: bool,
    /// `-R`: add `::repository` to the atom label.
    with_repo: bool,
    quiet: bool,
    /// `-vv`: put the line number in front of the text.
    lineno: bool,
    list: bool,
    unlist: bool,
    count: bool,
}

fn number(p: &Parsed, names: &[&str]) -> Result<usize, String> {
    match p.value(names) {
        None => Ok(0),
        Some(v) => {
            let n: usize = v.parse().map_err(|_| format!("{v}: not a valid integer"))?;
            if n > MAX_CONTEXT {
                return Err(format!("{n}: silly value!"));
            }
            Ok(n)
        }
    }
}

impl Opts {
    fn new(p: &Parsed) -> Result<Opts, String> {
        let regex = p.has(&["e", "regexp", "x", "extended"]);
        let fold = p.has(&["i", "ignore-case"]);
        let skip = p
            .value(&["S", "skip"])
            .map(|s| Pattern::new(s, regex, fold))
            .transpose()?;
        Ok(Opts {
            pattern: Pattern::new(&p.pos[0], regex, fold)?,
            skip,
            atoms: p.pos[1..].to_vec(),
            invert: p.has(&["I", "invert-match"]),
            comments: p.has(&["s", "skip-comments"]),
            before: number(p, &["B", "before"])?,
            after: number(p, &["A", "after"])?,
            by_atom: p.has(&["N", "atom-name", "R", "repo"]),
            with_repo: p.has(&["R", "repo"]),
            quiet: p.has(&["q", "quiet"]),
            lineno: p.count(&["v", "verbose"]) > 1,
            list: p.has(&["l", "list"]),
            unlist: p.has(&["L", "invert-list"]),
            count: p.has(&["c", "count"]),
        })
    }

    /// Whether `line` is one the search ignores.
    fn skipped(&self, line: &str) -> bool {
        (self.comments && line.trim_start_matches([' ', '\t']).starts_with('#'))
            || self.skip.as_ref().is_some_and(|s| s.found(line))
    }

    /// Whether any package-name filter is set.
    fn filters(&self) -> bool {
        !self.atoms.is_empty()
    }

    /// The label of a package's ebuild: `cat/pn/pf.ebuild`, or the atom
    /// `cat/pf` with `-N`/`-R`.
    fn ebuild_label(&self, category: &str, pn: &str, pf: &str, repo: &str) -> String {
        let mut label = if self.by_atom {
            format!("{category}/{pf}")
        } else {
            format!("{category}/{pn}/{pf}.ebuild")
        };
        if self.with_repo && !repo.is_empty() {
            label.push_str("::");
            label.push_str(repo);
        }
        label
    }
}

/// One grepped file with what its JSON record calls it.
struct Grepper<'a> {
    o: &'a Opts,
    output: Output,
    out: &'a mut dyn Write,
}

impl Grepper<'_> {
    /// Greps one file; true when something was reported for it.
    fn file(&mut self, label: &str, key: (&str, &str), text: &str) -> Result<bool, String> {
        let lines: Vec<&str> = text
            .lines()
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        let chosen: Vec<bool> = lines
            .iter()
            .map(|l| !self.o.skipped(l) && self.o.pattern.found(l) != self.o.invert)
            .collect();
        let n = chosen.iter().filter(|c| **c).count();
        let record = |extra: &[(&str, String)]| {
            let mut f = vec![(key.0, json::string(key.1))];
            f.extend(extra.iter().map(|(k, v)| (*k, v.clone())));
            json::object(&f)
        };
        if self.o.list || self.o.unlist {
            let report = (n > 0) == self.o.list;
            if report {
                let line = if self.output == Output::Json {
                    record(&[])
                } else {
                    label.to_string()
                };
                writeln!(self.out, "{line}").map_err(|e| e.to_string())?;
            }
            return Ok(report);
        }
        if self.o.count {
            if n == 0 {
                return Ok(false);
            }
            let line = if self.output == Output::Json {
                record(&[("count", n.to_string())])
            } else if self.o.quiet {
                n.to_string()
            } else {
                format!("{label}:{n}")
            };
            writeln!(self.out, "{line}").map_err(|e| e.to_string())?;
            return Ok(true);
        }
        if n == 0 {
            return Ok(false);
        }
        let mut last: Option<usize> = None;
        for i in 0..lines.len() {
            let hit = chosen[i];
            // A line is shown when chosen, or within the context of a chosen one.
            let context = !hit
                && ((i + 1..lines.len().min(i + 1 + self.o.before)).any(|j| chosen[j])
                    || (i.saturating_sub(self.o.after)..i).any(|j| chosen[j]));
            if !hit && !context {
                continue;
            }
            if (self.o.before > 0 || self.o.after > 0) && last.is_some_and(|l| i > l + 1) {
                writeln!(self.out, "--").map_err(|e| e.to_string())?;
            }
            last = Some(i);
            let sep = if hit { ':' } else { '-' };
            let text = lines[i];
            let line = if self.output == Output::Json {
                record(&[
                    ("line", (i + 1).to_string()),
                    ("text", json::string(text)),
                    ("match", hit.to_string()),
                ])
            } else {
                let mut s = String::new();
                if !self.o.quiet {
                    s.push_str(label);
                    s.push(sep);
                    if self.o.lineno {
                        s.push_str(&format!("{}{sep}", i + 1));
                    }
                }
                s.push_str(text);
                s
            };
            writeln!(self.out, "{line}").map_err(|e| e.to_string())?;
        }
        Ok(true)
    }
}

fn search(
    common: &Common,
    mode: Mode,
    o: &Opts,
    output: Output,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let mut g = Grepper { o, output, out };
    match mode {
        Mode::Installed => search_installed(&ReadDb::open(common)?, o, &mut g),
        Mode::Tree => search_tree(&common.root, o, &mut g),
        Mode::Eclasses => search_eclasses(&common.root, o, &mut g),
    }
}

fn search_installed(db: &ReadDb, o: &Opts, g: &mut Grepper) -> Result<bool, String> {
    let mut found = false;
    for pkg in Pkg::all(db)? {
        if o.filters() && !o.atoms.iter().any(|a| matches(a, &pkg, true)) {
            continue;
        }
        let Some(bytes) = db.file(&pkg.key, &format!("{}.ebuild", pkg.key.pf))? else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let repo = db.field(&pkg.key, "repository")?;
        let label = o.ebuild_label(&pkg.key.category, &pkg.pn, &pkg.key.pf, &repo);
        found |= g.file(&label, ("cpv", &pkg.cpv()), &text)?;
    }
    Ok(found)
}

fn search_tree(root: &Path, o: &Opts, g: &mut Grepper) -> Result<bool, String> {
    let tree = Tree::open(root)?;
    // Only an atom with a slot needs the cached metadata, which is a file read.
    let need_slot = o
        .atoms
        .iter()
        .any(|a| Split::parse(a).is_ok_and(|s| s.slot.is_some()));
    let mut found = false;
    for e in tree.ebuilds() {
        let pf = e.pf();
        if o.filters() {
            let slot = if need_slot {
                e.metadata().get("SLOT").cloned().unwrap_or_default()
            } else {
                String::new()
            };
            let pkg = Pkg {
                key: EntryKey::new(e.category.as_str(), pf.as_str()),
                pn: e.pn.clone(),
                pv: e.pv.clone(),
                slot,
            };
            if !o.atoms.iter().any(|a| tree_matches(a, &pkg, &e.repo)) {
                continue;
            }
        }
        let Ok(bytes) = fs::read(e.path()) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let label = o.ebuild_label(&e.category, &e.pn, &pf, &e.repo);
        found |= g.file(&label, ("cpv", &e.cpv()), &text)?;
    }
    Ok(found)
}

fn search_eclasses(root: &Path, o: &Opts, g: &mut Grepper) -> Result<bool, String> {
    let repos = portage_repo::find_repos(root).map_err(|e| e.to_string())?;
    let mut found = false;
    for repo in &repos {
        let dir = repo.location.join("eclass");
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            // A repository need not have eclasses of its own.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter(|e| e.path().is_file())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".eclass"))
            .collect();
        names.sort();
        for name in names {
            if o.filters() && !o.atoms.iter().any(|a| eclass_matches(a, &name)) {
                continue;
            }
            let Ok(bytes) = fs::read(dir.join(&name)) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            let stem = name.strip_suffix(".eclass").unwrap_or(&name);
            let label = if o.quiet {
                String::new()
            } else if o.by_atom {
                // The original appends no repository here, even with -R.
                stem.to_string()
            } else {
                format!("eclass/{name}")
            };
            found |= g.file(&label, ("eclass", stem), &text)?;
        }
    }
    Ok(found)
}

/// Whether `arg` names `pkg` from `repo`; a `::repo` suffix must match too.
fn tree_matches(arg: &str, pkg: &Pkg, repo: &str) -> bool {
    if let Some((_, r)) = arg.rsplit_once("::")
        && r != repo
    {
        return false;
    }
    matches(arg, pkg, true)
}

/// Whether `arg` selects the eclass file `name`. The original compares the
/// atom's name as a prefix of the file name, so `fo` takes `foo.eclass`.
fn eclass_matches(arg: &str, name: &str) -> bool {
    Split::parse(arg).is_ok_and(|s| name.starts_with(&s.pn))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_patterns_are_substrings_and_fold_case_on_request() {
        let t = Pattern::new("Inherit", false, false).unwrap();
        assert!(t.found("Inherit foo") && !t.found("inherit foo"));
        let f = Pattern::new("Inherit", false, true).unwrap();
        assert!(f.found("inherit foo"));
        let r = Pattern::new("^EAPI=[0-9]$", true, false).unwrap();
        assert!(r.found("EAPI=8") && !r.found(" EAPI=8"));
    }

    fn opts() -> Opts {
        Opts {
            pattern: Pattern::new("x", false, false).unwrap(),
            skip: Some(Pattern::new("zz", false, false).unwrap()),
            atoms: Vec::new(),
            invert: false,
            comments: true,
            before: 0,
            after: 0,
            by_atom: false,
            with_repo: false,
            quiet: false,
            lineno: false,
            list: false,
            unlist: false,
            count: false,
        }
    }

    #[test]
    fn comment_and_skip_lines_are_ignored() {
        let o = opts();
        assert!(o.skipped("  # x"));
        assert!(o.skipped("x zz"));
        assert!(!o.skipped("x # trailing"));
    }

    #[test]
    fn eclass_names_match_by_prefix() {
        assert!(eclass_matches("foo", "foo.eclass"));
        assert!(eclass_matches("fo", "foo.eclass"));
        assert!(eclass_matches("foo", "foobar.eclass"));
        assert!(!eclass_matches("bar", "foobar.eclass"));
        assert!(!eclass_matches("-bad", "foo.eclass"));
    }
}
