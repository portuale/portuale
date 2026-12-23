//! `eix-update`: write the eix index file from the repositories.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::args::{self, Parsed};
use super::eixdb::{self, Category, Db, Package, Version};
use super::eixprofile;
use super::eixsource as sourced;
use crate::common::Common;
use crate::tree::{Ebuild, Tree};

const USAGE: &str =
    "usage: eix-update [-q] [-o FILE]  : write the eix database from the repositories";
const KNOWN: &[&str] = &["q", "quiet", "o", "output", "h", "help"];
const LATER: &[&str] = &[
    "x",
    "m",
    "a",
    "w",
    "H",
    "s",
    "S",
    "r",
    "R",
    "F",
    "L",
    "d",
    "D",
    "t",
    "u",
    "e",
    "U",
    "V",
    "n",
    "exclude-overlay",
    "method",
    "add-overlay",
    "override-method",
    "repo-name",
    "test-non-matching",
];

/// Where `eix` reads the index when no file is given.
pub fn default_file(root: &Path) -> PathBuf {
    root.join("var/cache/eix/portage.eix")
}

/// Runs `eix-update`; 0 when the database was written.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["o", "output"]) {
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
            "is not implemented yet"
        } else {
            "is not an option of eix-update"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    match update(common, &p, out, err) {
        Ok(()) => 0,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "eix-update: {msg}");
    crate::EXIT_ERROR
}

fn update(
    common: &Common,
    p: &Parsed,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), String> {
    let file = p
        .value(&["o", "output"])
        .map_or_else(|| default_file(&common.root), PathBuf::from);
    let db = build(&common.root, err)?;
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    // Write beside the target and rename, so a reader never sees half a file.
    let tmp = file.with_extension("eix.new");
    fs::write(&tmp, eixdb::write(&db)).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, &file).map_err(|e| format!("{}: {e}", file.display()))?;
    if !p.has(&["q", "quiet"]) {
        let n: usize = db.categories.iter().map(|c| c.packages.len()).sum();
        let _ = writeln!(out, "Wrote {n} packages to {}", file.display());
    }
    Ok(())
}

/// The database for the repositories configured under `root`.
///
/// # Errors
/// `repos.conf` cannot be read. Warnings about ebuilds that could not be
/// sourced go to `warn`.
pub fn build(root: &Path, warn: &mut dyn Write) -> Result<Db, String> {
    let mut repos = portage_repo::find_repos(root).map_err(|e| e.to_string())?;
    // The main repository is overlay 0, as eix numbers them.
    repos.sort_by_key(|r| !r.is_main);
    let mut db = Db {
        overlays: repos
            .iter()
            .map(|r| (r.location.display().to_string(), r.name.clone()))
            .collect(),
        saved: eixdb::SAVE_DEPS | eixdb::SAVE_REQUIRED_USE | eixdb::SAVE_SRC_URI,
        ..Db::default()
    };
    let overlay_of = |e: &Ebuild| repos.iter().position(|r| r.name == e.repo).unwrap_or(0) as u64;
    let chain = eixprofile::chain(root)?;
    let masks = Masks::new(
        eixprofile::mask_atoms(
            &repos
                .iter()
                .map(|r| r.location.join("profiles/package.mask"))
                .chain(chain.iter().map(|d| d.join("package.mask")))
                .collect::<Vec<_>>(),
        ),
        system_atoms(&chain),
    );
    let ebuilds = Tree::open(root)?.ebuilds();
    let mut metas: Vec<HashMap<String, String>> = ebuilds.iter().map(Ebuild::metadata).collect();
    sourced::fill(root, &repos, &ebuilds, &mut metas, warn);
    for (e, meta) in ebuilds.into_iter().zip(metas) {
        let get = |k: &str| meta.get(k).cloned().unwrap_or_default();
        let version = Version {
            eapi: get("EAPI"),
            mask: masks.bits(&e.cp(), &format!("{}:{}::{}", e.cpv(), get("SLOT"), e.repo)),
            properties: bits(&get("PROPERTIES"), &["interactive", "live", "virtual"]),
            restrict: u64::from(bits(&get("RESTRICT"), RESTRICT_LOW))
                | u64::from(bits(&get("RESTRICT"), RESTRICT_HIGH)) << 8,
            keywords: get("KEYWORDS"),
            parts: eixdb::split_version(&e.pv),
            slot: get("SLOT"),
            overlay: overlay_of(&e),
            iuse: get("IUSE"),
            required_use: get("REQUIRED_USE"),
            deps: ["DEPEND", "RDEPEND", "PDEPEND", "BDEPEND", "IDEPEND"].map(&get),
            src_uri: get("SRC_URI"),
        };
        if db.categories.last().is_none_or(|c| c.name != e.category) {
            db.categories.push(Category {
                name: e.category.clone(),
                packages: Vec::new(),
            });
        }
        let cat = db.categories.last_mut().expect("just pushed");
        if cat.packages.last().is_none_or(|p| p.name != e.pn) {
            cat.packages.push(Package {
                name: e.pn.clone(),
                ..Package::default()
            });
        }
        let pkg = cat.packages.last_mut().expect("just pushed");
        // The newest version describes the package.
        pkg.description = get("DESCRIPTION");
        pkg.homepage = get("HOMEPAGE");
        pkg.licenses = get("LICENSE");
        pkg.versions.push(version);
    }
    Ok(db)
}

/// The `package.mask` atoms of the repositories and the profile (bit 1), by name.
struct Masks {
    by_cp: HashMap<String, Vec<(portage_dep::Atom, u8)>>,
    wild: Vec<(portage_dep::Atom, u8)>,
    /// The profile's `*atom` lines: the versions of a package that are system.
    system: HashMap<String, Vec<portage_dep::Atom>>,
}

/// The `*atom` lines of the profile's `packages` files.
fn system_atoms(chain: &[PathBuf]) -> Vec<String> {
    let mut atoms: Vec<String> = Vec::new();
    for d in chain {
        for l in eixprofile::lines(&d.join("packages")) {
            if let Some(a) = l.strip_prefix('*') {
                atoms.push(a.to_string());
            } else if let Some(a) = l.strip_prefix("-*") {
                atoms.retain(|x| x != a);
            }
        }
    }
    atoms
}

impl Masks {
    fn new(masked: Vec<String>, system: Vec<String>) -> Masks {
        let mut m = Masks {
            by_cp: HashMap::new(),
            wild: Vec::new(),
            system: HashMap::new(),
        };
        for a in system {
            if let Some(atom) = portage_dep::parse_match_atom(&a) {
                let cp = format!("{}/{}", atom.category, atom.package);
                m.system.entry(cp).or_default().push(atom);
            }
        }
        for (atoms, bit) in [(masked, 1u8)] {
            for a in atoms {
                let Some(atom) = portage_dep::parse_match_atom(&a) else {
                    continue;
                };
                if atom.extended {
                    m.wild.push((atom, bit));
                } else {
                    let cp = format!("{}/{}", atom.category, atom.package);
                    m.by_cp.entry(cp).or_default().push((atom, bit));
                }
            }
        }
        m
    }

    /// The mask bits for the candidate `cat/pf:slot::repo` of package `cp`.
    fn bits(&self, cp: &str, candidate: &str) -> u8 {
        let masked = self
            .by_cp
            .get(cp)
            .into_iter()
            .flatten()
            .chain(&self.wild)
            .filter(|(a, _)| portage_dep::match_atom_matches_candidate(a, candidate, None))
            .fold(0, |acc, (_, b)| acc | b);
        // A package with system atoms keeps only the matching versions in @system;
        // the others count as masked by the profile.
        let system = match self.system.get(cp) {
            Some(atoms)
                if atoms
                    .iter()
                    .any(|a| portage_dep::match_atom_matches_candidate(a, candidate, None)) =>
            {
                4
            }
            Some(_) => 2,
            None => 0,
        };
        masked | system
    }
}

/// `RESTRICT` words for bits 0x01 to 0x80.
const RESTRICT_LOW: &[&str] = &[
    "binchecks",
    "strip",
    "test",
    "userpriv",
    "installsources",
    "fetch",
    "mirror",
    "primaryuri",
];
/// `RESTRICT` words for bits 0x100 and up.
const RESTRICT_HIGH: &[&str] = &["bindist", "parallel"];

/// A bit per word of `names` that occurs in `value`.
fn bits(value: &str, names: &[&str]) -> u8 {
    value
        .split_whitespace()
        .filter_map(|w| names.iter().position(|n| n == &w))
        .fold(0, |acc, i| acc | 1 << i)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_set_their_bits() {
        assert_eq!(bits("test fetch foo", RESTRICT_LOW), 0x04 | 0x20);
        assert_eq!(bits("live", &["interactive", "live"]), 2);
    }
}
