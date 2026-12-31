//! `freeze`: writes the `package.*` files that keep another system on the
//! versions and USE flags installed here, so it can use the binary packages
//! built here. Reads the installed packages; writes only below `--output`.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io::Write;
use std::path::Path;

use portage_dep::{match_from_list, parse_atom};
use portage_vdb::EntryKey;
use portage_world::SetResolver;

use super::args;
use super::deps::{self, Kind, Node};
use super::pkgmatch::Pkg;
use super::useflags;
use crate::common::{self, Common};
use crate::ctx::ReadDb;

const USAGE: &str = "usage: freeze --output DIR [--with-bdeps] <@set|atom>...";
const KNOWN: &[&str] = &["h", "help", "V", "version", "output", "with-bdeps"];
const FILE: &str = "zz-freeze";
const HEADER: &str = "# Written by sestante freeze; changes here are overwritten.\n";
const RUNTIME: &[&str] = &["RDEPEND", "PDEPEND", "IDEPEND"];
const BUILD: &[&str] = &["DEPEND", "BDEPEND"];

/// Runs `freeze`; 0 when the files were written, 1 when nothing named is
/// installed, 2 on a usage, set, database or write error.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    match freeze(common, argv, out, err) {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(err, "freeze: {e}");
            crate::EXIT_ERROR
        }
    }
}

fn freeze(
    common: &Common,
    argv: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, String> {
    let p = args::parse(argv, &["output"])?;
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return Ok(0);
    }
    if let Some(rc) = args::write_version(&p, "freeze", out) {
        return Ok(rc);
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return Err(format!("{bad} is not an option of freeze"));
    }
    let dir = p.value(&["output"]).ok_or(USAGE)?;
    if p.pos.is_empty() {
        return Err(USAGE.to_string());
    }
    let config = useflags::settings_config(&common::config_root(common), &common.root)?;
    let arch = config.other_vars.get("ARCH").cloned().unwrap_or_default();
    if arch.is_empty() {
        return Err("ARCH is not set; check the profile".to_string());
    }
    let repos = portage_repo::find_repos(&common.root).unwrap_or_default();
    let sets = SetResolver::new(&common.root, &common.root, &repos, &config);
    let mut roots = Vec::new();
    for arg in &p.pos {
        match arg.strip_prefix('@') {
            Some(name) => roots.extend(sets.expand_set(name).map_err(|e| e.to_string())?.atoms),
            None => roots.push(arg.clone()),
        }
    }

    let db = ReadDb::open(common)?;
    let installed = Installed::load(&db)?;
    let mut queue = Vec::new();
    for atom in &roots {
        let found = installed.matching(atom);
        if found.is_empty() {
            let _ = writeln!(err, "freeze: {atom} is not installed");
        }
        queue.extend(found);
    }
    if queue.is_empty() {
        return Ok(1);
    }
    let classes: Vec<&str> = if p.has(&["with-bdeps"]) {
        RUNTIME.iter().chain(BUILD).copied().collect()
    } else {
        RUNTIME.to_vec()
    };
    let frozen = installed.closure(&db, queue, &classes)?;

    let mut uses = Vec::new();
    let mut unmask = Vec::new();
    let mut keywords = Vec::new();
    let mut names = BTreeSet::new();
    for pkg in frozen.iter().map(|&i| &installed.pkgs[i]) {
        let atom = format!("={}", pkg.cpv());
        names.insert(pkg.name(false));
        unmask.push(atom.clone());
        uses.extend(use_line(&db, &pkg.key, &atom)?);
        let stable = db.field(&pkg.key, "KEYWORDS")?;
        if !stable.split_whitespace().any(|k| k == arch) {
            keywords.push(format!("{atom} **"));
        }
    }
    let mask: Vec<String> = names.into_iter().collect();
    for (name, lines) in [
        ("package.use", &uses),
        ("package.mask", &mask),
        ("package.unmask", &unmask),
        ("package.accept_keywords", &keywords),
    ] {
        write_file(&Path::new(dir).join(name), lines)?;
    }
    let _ = writeln!(out, "freeze: {} packages written to {dir}", unmask.len());
    Ok(0)
}

/// `=cat/pf -* flag...` with the `IUSE` flags that are on; `None` when the
/// package has no `IUSE`.
fn use_line(db: &ReadDb, key: &EntryKey, atom: &str) -> Result<Option<String>, String> {
    let iuse: BTreeSet<String> = useflags::iuse_flags(&db.field(key, "IUSE")?)
        .into_iter()
        .map(|(flag, _)| flag)
        .collect();
    if iuse.is_empty() {
        return Ok(None);
    }
    let enabled = db.field(key, "USE")?;
    let enabled: HashSet<&str> = enabled.split_whitespace().collect();
    let mut line = format!("{atom} -*");
    for flag in iuse.iter().filter(|f| enabled.contains(f.as_str())) {
        line.push(' ');
        line.push_str(flag);
    }
    Ok(Some(line))
}

fn write_file(dir: &Path, lines: &[String]) -> Result<(), String> {
    let path = dir.join(FILE);
    let mut text = HEADER.to_string();
    for line in lines {
        text.push_str(line);
        text.push('\n');
    }
    fs::create_dir_all(dir)
        .and_then(|()| fs::write(&path, text))
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// The installed packages, indexed by `category/name`.
struct Installed {
    pkgs: Vec<Pkg>,
    by_name: BTreeMap<String, Vec<usize>>,
}

impl Installed {
    fn load(db: &ReadDb) -> Result<Installed, String> {
        let pkgs = Pkg::all(db)?;
        let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (i, pkg) in pkgs.iter().enumerate() {
            by_name.entry(pkg.name(false)).or_default().push(i);
        }
        Ok(Installed { pkgs, by_name })
    }

    /// The installed packages `atom` matches. USE dependencies and the
    /// sub-slot are not compared: the package is installed as it is.
    fn matching(&self, atom: &str) -> Vec<usize> {
        let atom = atom.split('[').next().unwrap_or("");
        let atom = match atom.split_once(':') {
            Some((head, slot)) => match slot.split(['/', '=', '*']).next().unwrap_or("") {
                "" => head.to_string(),
                slot => format!("{head}:{slot}"),
            },
            None => atom.to_string(),
        };
        let Some(parsed) = parse_atom(&atom) else {
            return Vec::new();
        };
        let name = format!("{}/{}", parsed.category, parsed.package);
        let Some(candidates) = self.by_name.get(&name) else {
            return Vec::new();
        };
        candidates
            .iter()
            .copied()
            .filter(|&i| {
                let pkg = &self.pkgs[i];
                let cand = format!("{}:{}", pkg.cpv(), pkg.slot);
                match_from_list(&atom, &[cand.as_str()]).is_some_and(|m| !m.is_empty())
            })
            .collect()
    }

    /// `queue`, every installed version of those names (the mask covers the
    /// name), and what they depend on through the `classes` fields. Sorted.
    fn closure(
        &self,
        db: &ReadDb,
        mut queue: Vec<usize>,
        classes: &[&str],
    ) -> Result<BTreeSet<usize>, String> {
        let mut seen = BTreeSet::new();
        while let Some(i) = queue.pop() {
            if !seen.insert(i) {
                continue;
            }
            let pkg = &self.pkgs[i];
            queue.extend(&self.by_name[&pkg.name(false)]);
            let enabled = db.field(&pkg.key, "USE")?;
            let enabled: HashSet<&str> = enabled.split_whitespace().collect();
            for class in classes {
                let nodes = deps::parse(&db.field(&pkg.key, class)?)
                    .map_err(|e| format!("{} {class}: {e}", pkg.cpv()))?;
                let mut atoms = Vec::new();
                active_atoms(&nodes, &enabled, &mut atoms);
                for atom in atoms.iter().filter(|a| !a.starts_with('!')) {
                    queue.extend(self.matching(atom));
                }
            }
        }
        Ok(seen)
    }
}

/// The atoms whose USE conditionals hold. Every branch of `||` counts: only
/// the installed ones can match.
fn active_atoms<'a>(nodes: &'a [Node], enabled: &HashSet<&str>, out: &mut Vec<&'a str>) {
    for node in nodes {
        match node {
            Node::Atom(atom) => out.push(atom),
            Node::Group(Kind::Use(cond), children) => {
                let cond = cond.trim_end_matches('?');
                let holds = match cond.strip_prefix('!') {
                    Some(flag) => !enabled.contains(flag),
                    None => enabled.contains(cond),
                };
                if holds {
                    active_atoms(children, enabled, out);
                }
            }
            Node::Group(_, children) => active_atoms(children, enabled, out),
        }
    }
}
