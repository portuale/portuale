//! Installed packages built before a dependency they are pinned to.

use crate::{InstalledPackage, all_installed_packages, parse_dep_atom, read_vdb_string};
use portage_dep::{Atom, Operator, SlotOperator};
use std::collections::HashSet;
use std::path::Path;

/// A package whose newest file is this many seconds older than the build of
/// a pinned dependency counts as built before it. The margin keeps two builds
/// that finish together from reading as stale.
const STALE_MARGIN_SECS: i64 = 60;

/// Whether `atom` ties its owner to one build of the dependency: an exact
/// (`=`, `~`, `=*`) version or a `:=` slot operator.
fn is_pin(atom: &Atom) -> bool {
    atom.blocker == portage_dep::Blocker::None
        && (matches!(
            atom.operator,
            Operator::Eq | Operator::EqGlob | Operator::Tilde
        ) || atom.slot_operator == Some(SlotOperator::Equals))
}

/// The installed packages `atom` names.
fn installed_matches<'a>(
    installed: &'a [InstalledPackage],
    atom_text: &str,
    atom: &Atom,
) -> Vec<&'a InstalledPackage> {
    installed
        .iter()
        .filter(|p| p.category == atom.category && p.package == atom.package)
        .filter(|p| {
            // match-str-ok: partial form (no ::repo) built from the installed record's version and slot
            let candidate = format!("{}:{}", p.cpv(), p.slot);
            portage_dep::match_from_list(atom_text, &[candidate.as_str()])
                .is_some_and(|hits| !hits.is_empty())
        })
        .collect()
}

/// The pinning atoms among `tokens`, each with its text.
fn pins_of(tokens: impl Iterator<Item = String>) -> Vec<(String, Atom)> {
    tokens
        .filter_map(|t| parse_dep_atom(&t, "stale_pins").map(|a| (t, a)))
        .filter(|(_, a)| is_pin(a))
        .collect()
}

/// When `p` was installed: its recorded `BUILD_TIME`.
fn build_time(root: &Path, p: &InstalledPackage) -> Option<i64> {
    read_vdb_string(root, &p.category, &p.package, &p.version, "BUILD_TIME")
        .trim()
        .parse()
        .ok()
}

/// The newest file mtime in `p`'s `CONTENTS`: about when its image was made.
fn newest_file(root: &Path, p: &InstalledPackage) -> Option<i64> {
    let contents = read_vdb_string(root, &p.category, &p.package, &p.version, "CONTENTS");
    contents
        .lines()
        .filter_map(portage_vdb::parse_line)
        .filter_map(|line| match line {
            portage_vdb::ContentsLine::Obj { mtime, .. } => Some(mtime),
            _ => None,
        })
        .max()
}

/// The installed packages reached from `dep_tokens` through pinned
/// dependencies whose files were made before a pinned dependency was built,
/// dependencies first.
///
/// A dependency string is already flat (USE reduced). Only the packages a
/// pin leads to are visited, so a stale package nothing pinned is never
/// reported. This is the stale content the dependency graph cannot see: every
/// version is satisfied, yet the files were compiled against another build.
pub fn stale_pinned_closure(root: &Path, dep_tokens: &[String]) -> Vec<InstalledPackage> {
    let installed = all_installed_packages(root);
    let mut seen: HashSet<String> = HashSet::new();
    let mut stale = Vec::new();
    let pending = pins_of(dep_tokens.iter().cloned());
    // Depth-first so a package comes out after the dependencies found under it.
    fn visit(
        root: &Path,
        installed: &[InstalledPackage],
        pins: Vec<(String, Atom)>,
        seen: &mut HashSet<String>,
        stale: &mut Vec<InstalledPackage>,
    ) {
        for (text, atom) in pins {
            for p in installed_matches(installed, &text, &atom) {
                if !seen.insert(p.cpv()) {
                    continue;
                }
                let own = pins_of(
                    ["DEPEND", "BDEPEND", "RDEPEND"]
                        .iter()
                        .flat_map(|key| {
                            read_vdb_string(root, &p.category, &p.package, &p.version, key)
                                .split_whitespace()
                                .map(String::from)
                                .collect::<Vec<_>>()
                        })
                        .collect::<Vec<_>>()
                        .into_iter(),
                );
                let newest = newest_file(root, p);
                let predates_a_pin = own.iter().any(|(t, a)| {
                    installed_matches(installed, t, a).iter().any(|d| {
                        matches!((newest, build_time(root, d)),
                            (Some(n), Some(b)) if n + STALE_MARGIN_SECS < b)
                    })
                });
                visit(root, installed, own, seen, stale);
                if predates_a_pin {
                    stale.push(p.clone());
                }
            }
        }
    }
    visit(root, &installed, pending, &mut seen, &mut stale);
    stale
}
