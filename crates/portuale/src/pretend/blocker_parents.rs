//! Who needs the packages of a blocker that nothing resolves.

use super::*;
use portage_repo::{BlockerConflict, installed_reverse_dependents};

/// What [`blocker_parents`] reads.
pub(crate) struct BlockerParents<'a> {
    pub(crate) result: &'a GraphResult,
    pub(crate) root: &'a Path,
    /// The requested atoms, sets expanded.
    pub(crate) requested: &'a [String],
    /// The sets each requested atom came from (`@world @selected`).
    pub(crate) argument_sets: &'a HashMap<String, String>,
}

impl BlockerParents<'_> {
    /// Both packages of every unresolved blocker, each with what needs it. The
    /// merge list names the two packages, but not the choice that led to them.
    // Portage: depgraph.py, _show_unsatisfied_blockers
    pub(crate) fn render(&self) -> String {
        let mut out = String::new();
        for (category, package, version) in self.blocked_and_blocking() {
            let subject = Subject::of(self, category, package, version);
            let needed_by = self.needed_by(&subject);
            if needed_by.is_empty() {
                continue;
            }
            out.push_str(&format!("  ({}) pulled in by\n", subject.description));
            for line in needed_by {
                out.push_str(&format!("    {line}\n"));
            }
            out.push('\n');
        }
        out
    }

    /// The packages of the unresolved blockers, each once: the blocked one, then
    /// the one that blocks it.
    fn blocked_and_blocking(&self) -> Vec<(&str, &str, &str)> {
        let owned = self.result.entries.iter().flat_map(|entry| {
            let version = entry_display_version(entry);
            entry
                .blockers
                .iter()
                .filter(|conflict| conflict.unsolvable)
                .map(move |conflict| (conflict, (&*entry.category, &*entry.package, version)))
        });
        let orphans = self.result.orphan_blockers.iter().map(|orphan| {
            let owner = (
                &*orphan.owner_category,
                &*orphan.owner_package,
                &*orphan.owner_version,
            );
            (&orphan.conflict, owner)
        });
        let mut packages = Vec::new();
        for (conflict, owner) in owned.chain(orphans) {
            for package in [blocked_package(conflict), owner] {
                if !packages.contains(&package) {
                    packages.push(package);
                }
            }
        }
        packages
    }

    /// One line for each request, planned package, world entry and installed
    /// package that needs `subject`.
    fn needed_by(&self, subject: &Subject<'_>) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        for atom in self.requested.iter().filter(|atom| subject.meets(atom)) {
            lines.push(match self.argument_sets.get(atom) {
                Some(sets) => {
                    let set = sets.rsplit(' ').next().unwrap_or(sets);
                    format!("{atom} required by {set}")
                }
                None => format!("{atom} (argument)"),
            });
        }
        for parent in &self.result.entries {
            let version = entry_display_version(parent);
            for dep in parent
                .deps
                .iter()
                .filter(|dep| dep.is_followed() && subject.meets(&dep.evaluated))
            {
                let parent = Subject::of(self, &parent.category, &parent.package, version);
                lines.push(format!("{} required by ({})", dep.atom, parent.description));
            }
        }
        if subject.installed {
            lines.extend(self.kept_by(subject));
        }
        let mut seen = HashSet::new();
        lines.retain(|line| seen.insert(line.clone()));
        lines
    }

    /// Why an installed package is not simply removed: the world entries and the
    /// installed packages that need it.
    fn kept_by(&self, subject: &Subject<'_>) -> Vec<String> {
        let world = read_world_atoms(self.root).unwrap_or_default();
        let selected = world
            .iter()
            .filter(|atom| subject.meets(atom))
            .map(|atom| format!("{atom} required by @selected"));
        let (category, package, version) = subject.cpv;
        let replaced = |cpv: &str| {
            portage_repo::split_cpv(cpv).is_some_and(|(category, package, _)| {
                self.result.entries.iter().any(|entry| {
                    merge_bound_version(entry).is_some()
                        && (&*entry.category, &*entry.package) == (&*category, &*package)
                })
            })
        };
        let dependents = installed_reverse_dependents(self.root, category, package, version)
            .into_iter()
            .filter(|cpv| !replaced(cpv))
            .map(|cpv| format!("({cpv}, installed{})", installed_in_root(self.root)));
        selected.chain(dependents).collect()
    }
}

/// One package of a blocker.
struct Subject<'a> {
    cpv: (&'a str, &'a str, &'a str),
    /// What atoms are matched against.
    candidate: String,
    /// The package and whether it is planned or installed.
    description: String,
    installed: bool,
}

impl<'a> Subject<'a> {
    fn of(run: &BlockerParents<'_>, category: &'a str, package: &'a str, version: &'a str) -> Self {
        let planned = run.result.entries.iter().find(|entry| {
            (&*entry.category, &*entry.package) == (category, package)
                && merge_bound_version(entry) == Some(version)
        });
        let (candidate, state) = match planned {
            Some(entry) => {
                let part = |value: &'_ Option<String>| value.clone().unwrap_or_default();
                let (slot, sub_slot) = (part(&entry.slot), part(&entry.sub_slot));
                let repo = part(&entry.repo_name);
                (
                    // match-str-ok: a plan row, not a Candidate
                    format!("{category}/{package}-{version}:{slot}/{sub_slot}::{repo}"),
                    scheduled_kind(entry.source).to_string(),
                )
            }
            None => {
                let at_slot = portage_repo::all_installed_packages(run.root)
                    .iter()
                    .find(|p| {
                        (&*p.category, &*p.package, &*p.version) == (category, package, version)
                    })
                    .map(|p| p.match_str(run.root))
                    .unwrap_or_else(|| format!("{category}/{package}-{version}"));
                let repo = portage_repo::installed_pkg_repo(run.root, category, package, version);
                (
                    format!("{at_slot}::{repo}"),
                    format!("installed{}", installed_in_root(run.root)),
                )
            }
        };
        Subject {
            cpv: (category, package, version),
            description: format!("{candidate}, {state}"),
            candidate,
            installed: planned.is_none(),
        }
    }

    fn meets(&self, atom: &str) -> bool {
        portage_dep::match_from_list(portage_dep::without_use(atom), &[&self.candidate])
            .is_some_and(|found| !found.is_empty())
    }
}

fn blocked_package(conflict: &BlockerConflict) -> (&str, &str, &str) {
    (
        &conflict.matched_category,
        &conflict.matched_package,
        &conflict.matched_version,
    )
}
