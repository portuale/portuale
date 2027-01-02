//! `--deselect`.

use crate::pretend::*;

/// `emerge --deselect <atom-or-bare-name> [...]`: preview (`Would remove`
/// under `--pretend`) or rewrite (`Removing ...`) both `world` and
/// `world_sets` with the discarded entries dropped. Needs no repo/config
/// resolution -- only the world files and the vdb.
/// Portage: actions.py, action_deselect
///
/// A `@name` target only ever matches a `world_sets` entry by exact name; see
/// [`atoms_named_by`] for the others. Exits 0 even with no matches or targets.
pub(crate) fn run_deselect(
    targets: &[&str],
    root: &Path,
    pretend: bool,
    ask: bool,
    color: &Colorizer,
) -> ExitCode {
    // Held over the prompt too, as Portage's `action_deselect` does. A
    // preview takes no lock.
    let _world = match (!pretend)
        .then(|| portage_vdb::WorldLock::acquire(root))
        .transpose()
    {
        Ok(lock) => lock,
        Err(e) => {
            eprintln!("emerge: {e}");
            return ExitCode::from(1);
        }
    };
    let world_atoms = match read_world_atoms(root) {
        Ok(atoms) => atoms,
        Err(e) => {
            eprintln!("emerge: {e}");
            return ExitCode::from(1);
        }
    };
    let world_sets = match read_world_sets(root) {
        Ok(sets) => sets,
        Err(e) => {
            eprintln!("emerge: {e}");
            return ExitCode::from(1);
        }
    };

    // A `@name` target only names a set.
    let set_targets: HashSet<&str> = targets.iter().filter_map(|t| t.strip_prefix('@')).collect();
    let mut expanded: Vec<Atom> = Vec::new();
    for target in targets.iter().filter(|t| !t.starts_with('@')) {
        match atoms_named_by(target, &world_atoms, root) {
            Some(atoms) => expanded.extend(atoms),
            None => {
                eprintln!("emerge: invalid atom {target:?}");
                return ExitCode::from(1);
            }
        }
    }

    // `(entry text, source file)` pairs, sorted together into one list.
    let mut discard: Vec<(String, &'static str)> = world_atoms
        .iter()
        .filter(|world_atom_str| {
            let Some(w) = parse_atom(world_atom_str) else {
                return false;
            };
            expanded.iter().any(|arg_atom| {
                portage_dep::atom_intersects(arg_atom, &w)
                    && !(arg_atom.repo.is_some() && w.repo.is_none())
            })
        })
        .map(|s| (s.clone(), "world"))
        .collect();
    discard.extend(
        world_sets
            .iter()
            .filter(|name| set_targets.contains(name.as_str()))
            .map(|name| (format!("@{name}"), "world_sets")),
    );

    if discard.is_empty() {
        println!(">>> No matching atoms found in \"world\" favorites file...");
        return ExitCode::SUCCESS;
    }
    discard.sort_by(|a, b| a.0.cmp(&b.0));
    let verb = if pretend { "Would remove" } else { "Removing" };
    for (entry, filename) in &discard {
        println!(">>> {verb} {entry} from \"{filename}\" favorites file...");
    }

    // `--ask` prompts once, after the lines, before either file is rewritten.
    if ask
        && !pretend
        && !ask_confirm(
            color,
            "Would you like to remove these packages from your world favorites?",
        )
    {
        return ExitCode::from(130);
    }

    if !pretend {
        // Both files rewritten: sorted, one per line, comments dropped.
        let drop_world: HashSet<&str> = discard
            .iter()
            .filter(|(_, f)| *f == "world")
            .map(|(e, _)| e.as_str())
            .collect();
        let drop_sets: HashSet<&str> = discard
            .iter()
            .filter(|(_, f)| *f == "world_sets")
            .map(|(e, _)| e.as_str())
            .collect();

        let mut remaining_world: Vec<String> = world_atoms
            .into_iter()
            .filter(|a| !drop_world.contains(a.as_str()))
            .collect();
        remaining_world.sort();
        remaining_world.dedup();

        let mut remaining_sets: Vec<String> = world_sets
            .into_iter()
            .map(|n| format!("@{n}"))
            .filter(|s| !drop_sets.contains(s.as_str()))
            .collect();
        remaining_sets.sort();
        remaining_sets.dedup();

        // One transaction: `world`, then `world_sets`.
        let db = portage_vdb::for_root(root);
        let rewritten = db.begin_write().and_then(|mut txn| {
            txn.set_world(&portage_vdb::World {
                atoms: remaining_world,
            })?;
            txn.set_world_sets(&portage_vdb::WorldSets {
                sets: remaining_sets
                    .into_iter()
                    .map(|s| s.strip_prefix('@').unwrap_or(&s).to_string())
                    .collect(),
            })?;
            txn.commit()
        });
        if let Err(e) = rewritten {
            eprintln!("emerge: {e}");
            return ExitCode::from(1);
        }
    }
    ExitCode::SUCCESS
}

/// The atoms a `--deselect` target stands for; `None` when it is not valid.
///
/// A bare name takes the category of the world entries with that name, and a
/// wildcard (`cat/*`) stands for the entries it matches. A full atom stands
/// for itself, and for the slot of each installed version it matches.
fn atoms_named_by(target: &str, world_atoms: &[String], root: &Path) -> Option<Vec<Atom>> {
    let entries = world_atoms.iter().filter_map(|w| parse_atom(w));
    if !target.contains('/') {
        return Some(
            entries
                .filter(|w| w.package == target)
                .filter_map(|w| parse_atom(&format!("{}/{target}", w.category)))
                .collect(),
        );
    }
    let matches = |candidate: String| {
        match_from_list(target, &[candidate.as_str()]).is_some_and(|m| !m.is_empty())
    };
    if let Some(atom) = parse_atom(target) {
        let cp = format!("{}/{}", atom.category, atom.package);
        let slots = portage_repo::installed_candidates(root, &atom.category, &atom.package)
            .into_iter()
            // match-str-ok: the repository is compared by the caller
            .filter(|(version, slot, _)| matches(format!("{cp}-{version}:{slot}")))
            .filter_map(|(_, slot, _)| parse_atom(&format!("{cp}:{slot}")));
        let mut atoms: Vec<Atom> = slots.collect();
        atoms.push(atom);
        return Some(atoms);
    }
    is_wildcard_atom(target).then(|| {
        entries
            .filter(|w| {
                let slot = w.slot.as_ref().map(|s| format!(":{s}")).unwrap_or_default();
                // match-str-ok: a world entry names no version, so any will do
                matches(format!("{}/{}-0{slot}", w.category, w.package))
            })
            .collect()
    })
}

/// Whether `target` is a wildcard atom such as `cat/*`.
fn is_wildcard_atom(target: &str) -> bool {
    let options = portage_dep::AtomOptions {
        eapi: portage_dep::AtomEapi::None,
        allow_wildcard: true,
        allow_repo: Some(true),
        allow_build_id: None,
    };
    target.contains('*') && portage_dep::parse_atom_with(target, &options, "").is_ok()
}
