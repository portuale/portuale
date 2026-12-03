//! `equery depgraph`: the dependencies of a tree package, as a tree.

use std::collections::{HashMap, HashSet};
use std::io::Write;

use super::Eq;
use super::list::{Spec, fail, heading, options};
use super::vis::{Vis, pkg_of, select};
use crate::applets::atom_split::Split;
use crate::applets::deps;
use crate::applets::pkgmatch::matches;
use crate::common::Output;
use crate::json;
use crate::tree::{Ebuild, Tree};

const USAGE: &str = "usage: equery depgraph [-A] [-M] [-U] [-l] [--depth=N] <query>...  : show the dependency graph of a package";
const KNOWN: &[&str] = &[
    "h",
    "help",
    "A",
    "no-atom",
    "M",
    "no-mask",
    "U",
    "no-useflags",
    "l",
    "linear",
    "depth",
];
/// The dependency variables, in the order they are read.
const KINDS: [&str; 5] = ["DEPEND", "RDEPEND", "BDEPEND", "PDEPEND", "IDEPEND"];

/// What the rows show.
struct Look {
    atom: bool,
    mask: bool,
    use_flags: bool,
    linear: bool,
}

/// The walk over one package's dependencies.
struct Walk<'a> {
    by_cp: &'a HashMap<String, Vec<&'a Ebuild>>,
    vis: &'a Vis,
    look: Look,
    max_depth: usize,
    seen: HashSet<String>,
    resolved: HashMap<String, Option<&'a Ebuild>>,
    rows: Vec<String>,
    count: usize,
    deepest: usize,
    /// The query as written, for each JSON row.
    query: String,
    /// Whether the rows are JSON objects rather than text.
    json: bool,
}

/// Runs `equery depgraph`.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let spec = Spec {
        module: "depgraph",
        with_value: &["depth"],
        known: KNOWN,
        later: &[],
        usage: USAGE,
    };
    let p = match options(&spec, argv, out, err) {
        Ok(p) => p,
        Err(rc) => return rc,
    };
    let max_depth = match p.value(&["depth"]).map(str::parse::<usize>) {
        None => 1,
        Some(Ok(n)) => n,
        Some(Err(_)) => {
            return fail(err, "depgraph", "--depth needs a whole number");
        }
    };
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let tree = match Tree::open(&eq.common.root) {
        Ok(t) => t,
        Err(e) => return fail(err, "depgraph", &e),
    };
    let all = tree.ebuilds();
    let vis = Vis::load(&eq.common.root, &all);
    let mut by_cp: HashMap<String, Vec<&Ebuild>> = HashMap::new();
    for e in &all {
        by_cp.entry(e.cp()).or_default().push(e);
    }
    let on = |s: &[&str]| !p.has(s);
    let json = eq.common.output == Output::Json;
    for q in &p.pos {
        let found = match select(&all, q, false) {
            Ok(f) => f,
            Err(e) => return fail(err, "depgraph", &e),
        };
        heading(eq, out, &format!("{q} ..."));
        if found.is_empty() {
            let _ = writeln!(err, "!!! No packages matching '{q}'");
            return 1;
        }
        for root in found {
            let look = Look {
                // JSON shows a field unless the matching -A/-M/-U drops it;
                // quiet only shapes the text layout.
                atom: on(&["A", "no-atom"]) && (json || !eq.quiet),
                mask: on(&["M", "no-mask"]) && (json || !eq.quiet),
                use_flags: on(&["U", "no-useflags"]) && (json || !eq.quiet),
                linear: !json && (eq.quiet || p.has(&["l", "linear"])),
            };
            let mut w = Walk {
                by_cp: &by_cp,
                vis: &vis,
                look,
                max_depth,
                seen: HashSet::new(),
                resolved: HashMap::new(),
                rows: Vec::new(),
                count: 1,
                deepest: 0,
                query: q.clone(),
                json,
            };
            w.row(0, root, None);
            w.descend(root, 1);
            if json {
                for r in &w.rows {
                    let _ = writeln!(out, "{r}");
                }
                continue;
            }
            let _ = writeln!(out);
            if eq.quiet {
                let _ = writeln!(out, "{}:", root.cpv());
            } else {
                let _ = writeln!(out, " * dependency graph for {}", root.cpv());
            }
            for r in &w.rows {
                let _ = writeln!(out, "{r}");
            }
            if !eq.quiet {
                let _ = writeln!(
                    out,
                    "[ {} stats: packages ({}), max depth ({}) ]",
                    root.cpv(),
                    w.count,
                    w.deepest
                );
            }
        }
    }
    0
}

impl<'a> Walk<'a> {
    /// The dependency atoms of `e`, blockers left out.
    fn atoms(e: &Ebuild) -> Vec<String> {
        let meta = e.metadata();
        let mut v = Vec::new();
        for k in KINDS {
            if let Ok(nodes) = deps::parse(meta.get(k).map_or("", String::as_str)) {
                v.extend(
                    deps::atoms(&nodes)
                        .into_iter()
                        .filter(|a| !a.starts_with('!')),
                );
            }
        }
        v
    }

    /// The best ebuild for `atom`: the highest visible one, else the highest.
    fn resolve(&self, atom: &str) -> Option<&'a Ebuild> {
        let clean = clean_atom(atom);
        let sp = Split::parse(&clean).ok()?;
        let cp = format!("{}/{}", sp.category?, sp.pn);
        let list = self.by_cp.get(&cp)?;
        let hits: Vec<&&Ebuild> = list
            .iter()
            .filter(|e| {
                let slot = e.metadata().remove("SLOT").unwrap_or_default();
                matches(&clean, &pkg_of(e, slot), true)
            })
            .collect();
        hits.iter()
            .rev()
            .find(|e| self.vis.status(e, &e.metadata()).visible())
            .or(hits.last())
            .map(|e| **e)
    }

    /// Adds the dependencies of `parent`, depth first.
    fn descend(&mut self, parent: &Ebuild, depth: usize) {
        for atom in Self::atoms(parent) {
            let best = match self.resolved.get(&atom) {
                Some(_) => continue,
                None => self.resolve(&atom),
            };
            self.resolved.insert(atom.clone(), best);
            let Some(e) = best else { continue };
            if self.seen.contains(&e.cpv()) {
                continue;
            }
            if depth <= self.max_depth || self.max_depth == 0 {
                self.row(depth, e, Some(&atom));
                self.count += 1;
                self.deepest = self.deepest.max(depth);
                self.seen.insert(e.cpv());
                if depth < self.max_depth || self.max_depth == 0 {
                    self.descend(e, depth + 1);
                }
            }
        }
    }

    /// Adds the row of one package.
    fn row(&mut self, depth: usize, e: &Ebuild, dep: Option<&str>) {
        if self.json {
            let atom = dep.filter(|_| self.look.atom).map(|d| shown(d).to_string());
            let use_flags = dep.filter(|_| self.look.use_flags).map(|d| {
                json::array(
                    &use_deps(d)
                        .iter()
                        .map(|s| json::string(s))
                        .collect::<Vec<_>>(),
                )
            });
            let mask = self
                .look
                .mask
                .then(|| self.vis.label(&self.vis.status(e, &e.metadata())));
            self.rows.push(json::object(&[
                ("query", json::string(&self.query)),
                ("depth", depth.to_string()),
                ("cpv", json::string(&e.cpv())),
                ("atom", json::opt(atom.as_deref())),
                ("mask", json::opt(mask.as_deref())),
                ("use_flags", use_flags.unwrap_or_else(|| "null".to_string())),
            ]));
            return;
        }
        let initial = dep.is_none();
        let indent = if self.look.linear || initial {
            String::new()
        } else {
            format!(" {}", " ".repeat(depth))
        };
        let deco = if self.look.linear {
            format!("[{depth:3}] ")
        } else {
            "`-- ".to_string()
        };
        let (mut atom, mut use_text, mut mask) = (String::new(), String::new(), String::new());
        if let Some(d) = dep {
            if self.look.atom {
                atom = format!(" ({})", shown(d));
            }
            if self.look.use_flags
                && let Some((_, u)) = d.split_once('[')
            {
                use_text = format!(" [{}]", u.trim_end_matches(']').replace(',', " "));
            }
        }
        if self.look.mask {
            mask = self.vis.label(&self.vis.status(e, &e.metadata()));
        }
        self.rows
            .push([indent, deco, e.cpv(), atom, mask, use_text].join(" "));
    }
}

/// The `[x,y(+)]` part of a dependency atom as its flag tokens.
fn use_deps(atom: &str) -> Vec<String> {
    atom.split_once('[')
        .map(|(_, u)| {
            u.trim_end_matches(']')
                .split(',')
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// The atom as the row shows it: no slot, repository or USE dependencies.
fn shown(atom: &str) -> &str {
    let a = portage_dep::without_use(atom);
    a.split(':').next().unwrap_or(a)
}

/// The atom as the matcher takes it: no USE dependencies or repository, and
/// no slot operator.
fn clean_atom(atom: &str) -> String {
    let a = portage_dep::without_use(atom);
    let a = a.split("::").next().unwrap_or(a);
    match a.split_once(':') {
        Some((base, slot)) => {
            let slot = slot.trim_end_matches(['=', '*']);
            if slot.is_empty() {
                base.to_string()
            } else {
                format!("{base}:{slot}")
            }
        }
        None => a.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atoms_are_shown_and_matched_without_slot_operators() {
        assert_eq!(shown(">=a/b-1:0=[x,y(+)]"), ">=a/b-1");
        assert_eq!(clean_atom(">=a/b-1:0/1=[x]::r"), ">=a/b-1:0/1");
        assert_eq!(clean_atom("a/b:="), "a/b");
        assert_eq!(clean_atom("a/b:*"), "a/b");
    }
}
