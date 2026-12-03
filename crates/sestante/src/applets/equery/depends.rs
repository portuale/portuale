//! `equery depends`: which packages depend on a name, read from the installed
//! package dependency fields and, with `-a`, the repository tree.

use std::collections::HashSet;
use std::io::Write;

use portage_vdb::EntryKey;

use super::Eq;
use crate::applets::args::{self, Parsed};
use crate::applets::deps::{self, Kind, Node};
use crate::applets::pkgmatch::Pkg;
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: equery depends [-a] [-D] [--depth=N] [-F TEMPLATE] <query>...  : list the packages that depend on a query";
const KNOWN: &[&str] = &[
    "D",
    "indirect",
    "depth",
    "F",
    "format",
    "h",
    "help",
    "d",
    "direct",
    "a",
    "all-packages",
];
const LATER: &[&str] = &[];
/// The dependency fields, in the order their atoms are listed.
const FIELDS: [&str; 5] = ["DEPEND", "RDEPEND", "PDEPEND", "BDEPEND", "IDEPEND"];

/// One atom of a dependency field, with the USE conditions around it.
struct Dep {
    conds: Vec<String>,
    atom: String,
}

/// An installed package and what it depends on.
struct Node1 {
    pkg: Pkg,
    deps: Vec<Dep>,
    repo: String,
    keywords: String,
    location: String,
}

/// One printed row: the package and the atoms of it that name the target.
struct Row<'a> {
    depth: usize,
    node: &'a Node1,
    hits: Vec<&'a Dep>,
}

/// Runs `equery depends`; 0 when something depends on a query, 1 when not.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["F", "format", "depth"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        let name = bad.trim_start_matches('-');
        let why = if LATER.contains(&name) {
            "needs the repository tree and is not implemented yet"
        } else {
            "is not an option of equery depends"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    if let Some(d) = p.value(&["depth"]).filter(|d| d.parse::<usize>().is_err()) {
        return fail(err, &format!("--depth needs a whole number, got '{d}'"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    let db = match ReadDb::open(eq.common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match report(eq, &db, &p, out, err) {
        Ok(found) => u8::from(!found),
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "equery depends: {msg}");
    crate::EXIT_ERROR
}

/// Every installed package (and, with `-a`, every tree version first) with its
/// atoms, sorted by category, name, version.
/// With `-a`, every tree version joins in first and the installed-only
/// packages follow, the way gentoolkit's `get_cpvs` merges them.
// Portage: gentoolkit/equery/depends.py, `get_cpvs` via helpers.py.
fn load(db: &ReadDb, eq: &Eq, all_packages: bool) -> Result<Vec<Node1>, String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut all = Vec::new();
    if all_packages {
        let main = super::vis::main_repo(&eq.common.root);
        for e in crate::tree::Tree::open(&eq.common.root)?.ebuilds() {
            let meta = e.metadata();
            let cpv = e.cpv();
            if !seen.insert(cpv) {
                continue;
            }
            all.push(Node1 {
                pkg: Pkg {
                    key: EntryKey::new(&e.category, e.pf()),
                    pn: e.pn.clone(),
                    pv: e.pv.clone(),
                    slot: meta.get("SLOT").cloned().unwrap_or_default(),
                },
                deps: dep_fields(|f| Ok(meta.get(f).cloned().unwrap_or_default()))?,
                repo: e.repo.clone(),
                keywords: meta.get("KEYWORDS").cloned().unwrap_or_default(),
                location: super::list_tree::Location::tree(e.repo == main).text(),
            });
        }
    }
    for pkg in Pkg::all(db)? {
        if all_packages && !seen.insert(pkg.cpv()) {
            continue;
        }
        let deps = dep_fields(|f| db.field(&pkg.key, f))?;
        let repo = db.field(&pkg.key, "repository")?;
        let keywords = db.field(&pkg.key, "KEYWORDS")?;
        all.push(Node1 {
            pkg,
            deps,
            repo,
            keywords,
            location: super::list_tree::Location::installed_only().text(),
        });
    }
    all.sort_by(|a, b| {
        (&a.pkg.key.category, &a.pkg.pn)
            .cmp(&(&b.pkg.key.category, &b.pkg.pn))
            .then_with(|| {
                portage_versions::vercmp(&a.pkg.pv, &b.pkg.pv)
                    .unwrap_or(0)
                    .cmp(&0)
            })
    });
    Ok(all)
}

/// The atoms of the dependency fields, from `get` (`FIELDS` in order).
fn dep_fields(get: impl Fn(&str) -> Result<String, String>) -> Result<Vec<Dep>, String> {
    let mut deps: Vec<Dep> = Vec::new();
    for field in FIELDS {
        // A string that does not parse is skipped, like the other applets.
        let Ok(tree) = deps::parse(&get(field)?) else {
            continue;
        };
        let start = deps.len();
        collect(&tree, &mut Vec::new(), &mut deps, start);
    }
    Ok(deps)
}

/// Adds the atoms of `nodes` to `out`: blockers are left out, `||` groups
/// are flattened, and a USE group adds its flag as a condition.
fn collect(nodes: &[Node], conds: &mut Vec<String>, out: &mut Vec<Dep>, start: usize) {
    for n in nodes {
        match n {
            Node::Atom(a) if a.starts_with('!') => {}
            Node::Atom(a) => {
                if !out[start..]
                    .iter()
                    .any(|d| d.conds == *conds && d.atom == *a)
                {
                    out.push(Dep {
                        conds: conds.clone(),
                        atom: a.clone(),
                    });
                }
            }
            Node::Group(Kind::Use(u), c) => {
                conds.push(u.trim_end_matches('?').to_string());
                collect(c, conds, out, start);
                conds.pop();
            }
            Node::Group(_, c) => collect(c, conds, out, start),
        }
    }
}

fn report(
    eq: &Eq,
    db: &ReadDb,
    p: &Parsed,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, String> {
    let depth = p
        .value(&["depth"])
        .and_then(|d| d.parse().ok())
        .unwrap_or(0);
    let all = load(db, eq, p.has(&["a", "all-packages"]))?;
    let template = p.value(&["F", "format"]);
    let w = |e: std::io::Error| e.to_string();
    let mut found = false;
    for (i, arg) in p.pos.iter().enumerate() {
        if !eq.quiet && template.is_none() {
            if i > 0 {
                writeln!(out).map_err(w)?;
            }
            // The heading is not part of the result, so it goes to stderr.
            writeln!(err, " * These packages depend on {arg}:").map_err(w)?;
        }
        let mut walk = Walk {
            all: &all,
            max: if p.has(&["D", "indirect"]) {
                Some(depth)
            } else {
                None
            },
            done: HashSet::new(),
            rows: Vec::new(),
        };
        walk.search(arg, 0);
        found |= !walk.rows.is_empty();
        for r in &walk.rows {
            write_row(eq, r, template, out).map_err(w)?;
        }
    }
    Ok(found)
}

/// One search: the packages and the rows found so far.
struct Walk<'a> {
    all: &'a [Node1],
    /// `None` when only direct dependents are wanted, else the levels beyond
    /// the first (0 for no limit).
    max: Option<usize>,
    /// Packages already searched for their own dependents.
    done: HashSet<String>,
    rows: Vec<Row<'a>>,
}

impl<'a> Walk<'a> {
    /// The packages whose atoms name `target`, then, with `-D`, those that
    /// depend on each of them.
    fn search(&mut self, target: &str, level: usize) {
        let all = self.all;
        for node in all {
            let hits: Vec<&Dep> = node
                .deps
                .iter()
                .filter(|d| deps::names(target, &d.atom))
                .collect();
            if hits.is_empty() {
                continue;
            }
            self.rows.push(Row {
                depth: level,
                node,
                hits,
            });
            let more = self.max.is_some_and(|m| m == 0 || level < m);
            if more && self.done.insert(node.pkg.cpv()) {
                let cp = format!("{}/{}", node.pkg.key.category, node.pkg.pn);
                self.search(&cp, level + 1);
            }
        }
    }
}

fn write_row(eq: &Eq, r: &Row, template: Option<&str>, out: &mut dyn Write) -> std::io::Result<()> {
    let pkg = &r.node.pkg;
    if eq.common.output == crate::common::Output::Json {
        let atoms: Vec<String> = r.hits.iter().map(|d| json::string(&show(d))).collect();
        return writeln!(
            out,
            "{}",
            json::object(&[
                ("cpv", json::string(&pkg.cpv())),
                ("depth", r.depth.to_string()),
                ("atoms", json::array(&atoms)),
            ])
        );
    }
    if let Some(t) = template {
        for _ in &r.hits {
            writeln!(out, "{}", render(t, r.node))?;
        }
        return Ok(());
    }
    let indent = " ".repeat(r.depth);
    if eq.quiet {
        return writeln!(out, "{indent}{}", pkg.cpv());
    }
    let cpv = pkg.cpv();
    let pad = " ".repeat(r.depth + cpv.len() + 1);
    for (i, d) in r.hits.iter().enumerate() {
        if i == 0 {
            writeln!(out, "{indent}{cpv} ({})", show(d))?;
        } else {
            writeln!(out, "{pad}({})", show(d))?;
        }
    }
    Ok(())
}

/// `flag ? atom`, `a & !b ? atom`, or the bare atom.
fn show(d: &Dep) -> String {
    if d.conds.is_empty() {
        d.atom.clone()
    } else {
        format!("{} ? {}", d.conds.join(" & "), d.atom)
    }
}

/// Fills a `$name` / `${name}` template; `$$` is a dollar and an unknown
/// name stays as written.
fn render(t: &str, node: &Node1) -> String {
    let pkg = &node.pkg;
    let (version, revision) = match pkg.pv.rsplit_once("-r") {
        Some((v, r)) if r.chars().all(|c| c.is_ascii_digit()) && !r.is_empty() => {
            (v.to_string(), format!("r{r}"))
        }
        _ => (pkg.pv.clone(), "r0".to_string()),
    };
    let cat = &pkg.key.category;
    let lookup = |name: &str| -> Option<String> {
        Some(match name {
            "cpv" => pkg.cpv(),
            "cp" => format!("{cat}/{}", pkg.pn),
            "category" => cat.clone(),
            "name" => pkg.pn.clone(),
            "version" => version.clone(),
            "revision" => revision.clone(),
            "fullversion" => pkg.pv.clone(),
            "slot" => pkg.slot_only().to_string(),
            "repo" => node.repo.clone(),
            "keywords" => node.keywords.clone(),
            "location" => node.location.clone(),
            "mask" | "mask2" => "  ".to_string(),
            _ => return None,
        })
    };
    let mut o = String::new();
    let b: Vec<char> = t.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] != '$' {
            o.push(b[i]);
            i += 1;
            continue;
        }
        if b.get(i + 1) == Some(&'$') {
            o.push('$');
            i += 2;
            continue;
        }
        let braced = b.get(i + 1) == Some(&'{');
        let from = i + 1 + usize::from(braced);
        let mut j = from;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == '_') {
            j += 1;
        }
        let name: String = b[from..j].iter().collect();
        let closed = !braced || b.get(j) == Some(&'}');
        match lookup(&name).filter(|_| !name.is_empty() && closed) {
            Some(v) => {
                o.push_str(&v);
                i = j + usize::from(braced);
            }
            None => {
                o.push('$');
                i += 1;
            }
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collect_drops_blockers_and_keeps_conditions() {
        let t = deps::parse("a/b !c/d x? ( !y? ( e/f ) ) || ( g/h i/j )").unwrap();
        let mut v = Vec::new();
        collect(&t, &mut Vec::new(), &mut v, 0);
        let rows: Vec<String> = v.iter().map(show).collect();
        assert_eq!(rows, ["a/b", "x & !y ? e/f", "g/h", "i/j"]);
    }
}
