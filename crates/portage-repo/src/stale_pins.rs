//! Installed packages built before a dependency they are pinned to.

use crate::{InstalledPackage, all_installed_packages, parse_dep_atom, read_vdb_string};
use portage_dep::{Atom, Operator, SlotOperator};
use std::collections::HashSet;
use std::path::Path;

/// A package with a file made at least this many seconds before a pinned
/// dependency was installed was being built when that dependency changed. The
/// margin keeps two builds that finish together from reading as stale.
const STALE_MARGIN_SECS: i64 = 60;

/// How far before a dependency's install a file can be made and still count
/// as part of a build that was running then. Older files are kept as they
/// were in the source tarball, not made by the build.
const BUILD_WINDOW_SECS: i64 = 6 * 3600;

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

/// The atoms among `tokens` that `keep` accepts, each with its text.
fn atoms_of(
    tokens: impl Iterator<Item = String>,
    keep: impl Fn(&Atom) -> bool,
) -> Vec<(String, Atom)> {
    tokens
        .filter_map(|t| parse_dep_atom(&t, "stale_pins").map(|a| (t, a)))
        .filter(|(_, a)| keep(a))
        .collect()
}

/// The pinning atoms among `tokens`, each with its text.
fn pins_of(tokens: impl Iterator<Item = String>) -> Vec<(String, Atom)> {
    atoms_of(tokens, is_pin)
}

/// When `p` was installed: its recorded `BUILD_TIME`.
fn build_time(root: &Path, p: &InstalledPackage) -> Option<i64> {
    read_vdb_string(root, &p.category, &p.package, &p.version, "BUILD_TIME")
        .trim()
        .parse()
        .ok()
}

/// Whether `p` has a file made shortly before `dep_built`. The newest file
/// cannot tell: the last files a build writes (its libraries) come after the
/// dependency was installed even when the configure step ran before it.
fn has_file_made_before(root: &Path, p: &InstalledPackage, dep_built: i64) -> bool {
    let contents = read_vdb_string(root, &p.category, &p.package, &p.version, "CONTENTS");
    contents
        .lines()
        .filter_map(portage_vdb::parse_line)
        .any(|line| match line {
            portage_vdb::ContentsLine::Obj { mtime, .. } => {
                mtime + STALE_MARGIN_SECS < dep_built && mtime + BUILD_WINDOW_SECS > dep_built
            }
            _ => false,
        })
}

/// The installed packages reached from `dep_tokens` through pinned
/// dependencies with a file made shortly before a pinned dependency was installed,
/// dependencies first.
///
/// A dependency string is already flat (USE reduced). Every installed package
/// the tokens name is checked, but below those only the packages a pin leads
/// to are visited, so a stale package nothing pinned is never
/// reported. This is the stale content the dependency graph cannot see: every
/// version is satisfied, yet the files were compiled against another build.
pub fn stale_pinned_closure(root: &Path, dep_tokens: &[String]) -> Vec<InstalledPackage> {
    let installed = all_installed_packages(root);
    let mut seen: HashSet<String> = HashSet::new();
    let mut stale = Vec::new();
    // The failed package's own dependencies are all visited, pinned or not: the
    // build may use a plain `llvm-core/clang` whose files are the stale ones.
    let pending = atoms_of(dep_tokens.iter().cloned(), |a| {
        a.blocker == portage_dep::Blocker::None
    });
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
                let predates_a_pin = own.iter().any(|(t, a)| {
                    installed_matches(installed, t, a).iter().any(|d| {
                        build_time(root, d).is_some_and(|b| has_file_made_before(root, p, b))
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
