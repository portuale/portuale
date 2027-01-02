//! The world and world_sets files.

use crate::pretend::*;
use portage_world::{SetError, SetResolver, world_read_error};

/// Reads `<root>/var/lib/portage/world`, one atom per line. A missing file is
/// empty, not an error. `@`-prefixed lines are dropped here; nested sets live
/// in `world_sets` (see `read_world_sets`).
/// Portage: files.py, WorldSelectedPackagesSet.
pub(crate) fn read_world_atoms(root: &Path) -> Result<Vec<String>, String> {
    portage_vdb::for_root(root)
        .world()
        .map(|w| w.atoms)
        .map_err(world_read_error)
}

/// The package sets of this run: the shipped `portage.conf`, sets installed by
/// packages, `sets.conf` and `etc/portage/sets`.
pub(crate) fn package_sets<'a>(
    root: &'a Path,
    config_root: &'a Path,
    repos: &'a [RepoConfig],
    config: &'a portage_profile::Config,
) -> SetResolver<'a> {
    let shipped = crate::ebuild_phases::package_sets_conf();
    SetResolver::with_default_config(root, config_root, repos, config, shipped.as_deref())
}

/// The `@selected` atoms a merge must not break. A set that no longer exists
/// is named on stderr and left out, so that a stale `world_sets` line does not
/// block every merge.
///
/// # Errors
/// The world files or an existing set cannot be read.
pub(crate) fn protected_selected(
    sets: &SetResolver<'_>,
    root: &Path,
) -> Result<Vec<String>, String> {
    let mut atoms = read_world_atoms(root)?;
    atoms.retain(|a| is_valid_set_atom(a));
    for name in read_world_sets(root)? {
        match sets.expand_set(name.trim_start_matches('@')) {
            Ok(set) => atoms.extend(set.atoms),
            Err(e @ SetError::Missing(_)) => eprintln!("emerge: {e}"),
            Err(e) => return Err(e.to_string()),
        }
    }
    Ok(atoms)
}

/// What decides how a requested atom is written in the world file.
#[derive(Clone, Copy)]
pub(crate) struct WorldFacts<'a> {
    pub(crate) root: &'a Path,
    pub(crate) system_atoms: &'a [String],
    pub(crate) repos: &'a [portage_repo::RepoConfig],
}

/// One merged package's identity for the world record: the fields
/// `world_file_additions` reads from a `GraphEntry`.
pub(crate) struct MergedPackage<'a> {
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    /// The entry's own main slot (`"0"` for `"0/6"`).
    pub(crate) slot: Option<&'a str>,
}

/// The new world atoms in argument order, for the pre-record `--ask` prompt.
/// `@set` targets belong in `world_sets`, not here.
/// Portage: depgraph.py, saveNomergeFavorites.
pub(crate) fn world_file_additions(
    current: &[String],
    target_atoms: &[&str],
    entries: &[GraphEntry],
    facts: WorldFacts<'_>,
) -> Vec<String> {
    let triples: Vec<MergedPackage<'_>> = entries
        .iter()
        .map(|e| MergedPackage {
            category: &e.category,
            package: &e.package,
            slot: e.slot.as_deref(),
        })
        .collect();
    world_file_additions_for_merged(current, target_atoms, &triples, facts)
}

/// The single slot `atom` identifies when the package is slotted, or `None`
/// when the atom is a bare name or matches several slots. A `merged` slot
/// that no ebuild has any more is looked up in the installed versions.
/// Portage: create_world_atom.py, create_world_atom
fn identified_slot(
    atom: &Atom,
    cands: &[portage_repo::Candidate],
    merged: &str,
    installed: impl FnOnce() -> Vec<(String, String, String)>,
) -> Option<String> {
    let scoped: Vec<&portage_repo::Candidate> = cands
        .iter()
        .filter(|c| atom.repo.as_deref().is_none_or(|r| c.repo_name == r))
        .collect();
    let mut slots: HashSet<&str> = scoped.iter().map(|c| c.slot.as_str()).collect();
    let only_installed = !slots.contains(merged);
    slots.insert(merged);
    let slotted = slots.len() > 1 || (slots.len() == 1 && !slots.contains("0"));
    let precise = atom.version.is_some()
        || atom.slot.is_some()
        || atom.sub_slot.is_some()
        || atom.slot_operator.is_some()
        || atom.use_deps.is_some()
        || atom.build_id.is_some()
        || atom.extended;
    if !slotted || !precise {
        return None;
    }
    if only_installed {
        let cp = format!("{}/{}", atom.category, atom.package);
        let other_slot = installed().into_iter().any(|(version, slot, sub_slot)| {
            // match-str-ok: an installed version, there is no Candidate
            let candidate = format!("{cp}-{version}:{slot}/{sub_slot}");
            slot != merged && portage_dep::match_atom_matches_candidate(atom, &candidate, None)
        });
        return (!other_slot).then(|| merged.to_string());
    }
    let matched: HashSet<&str> = scoped
        .into_iter()
        .filter(|c| {
            portage_dep::match_atom_matches_candidate(
                atom,
                &c.match_str(&atom.category, &atom.package),
                c.build_id.as_deref(),
            )
        })
        .map(|c| c.slot.as_str())
        .collect();
    (matched.len() == 1).then(|| matched.into_iter().next().unwrap().to_string())
}

fn world_file_additions_for_merged(
    current: &[String],
    target_atoms: &[&str],
    merged: &[MergedPackage<'_>],
    facts: WorldFacts<'_>,
) -> Vec<String> {
    let WorldFacts {
        root,
        system_atoms,
        repos,
    } = facts;
    let before: std::collections::HashSet<String> = current.iter().cloned().collect();
    let entry_cps: Vec<String> = merged
        .iter()
        .map(|e| format!("{}/{}", e.category, e.package))
        .collect();
    let mut added = Vec::new();

    for raw in target_atoms {
        if raw.starts_with('@') {
            // A `@set` target belongs in `world_sets`, not `world`.
            continue;
        }
        let Some(atom) = parse_atom(raw).or_else(|| match dep_expand_token(raw, &entry_cps) {
            DepExpand::Qualified(q) => parse_atom(&q),
            _ => None,
        }) else {
            continue;
        };
        // The arg's slot is kept only when it identifies one slot and the
        // package is slotted (several SLOTs, or one non-`"0"` SLOT).
        let cands =
            portage_repo::list_candidates(repos, &atom.category, &atom.package).unwrap_or_default();
        let recorded = merged.iter().find_map(|e| {
            if e.category != atom.category.as_str() || e.package != atom.package.as_str() {
                return None;
            }
            let own = e.slot.unwrap_or("0");
            let slot = identified_slot(&atom, &cands, own, || {
                portage_repo::installed_candidates(root, &atom.category, &atom.package)
            });
            slot.as_deref()
                .is_none_or(|s| s == own)
                .then_some((e, slot))
        });
        let Some((entry, slot_suffix)) = recorded else {
            continue;
        };
        // Unslotted `@system` members are never recorded.
        let cpv_any = format!("{}/{}-0", atom.category, atom.package);
        let in_system = system_atoms
            .iter()
            .any(|a| match_from_list(a, &[cpv_any.as_str()]).is_some_and(|m| !m.is_empty()));
        let unslotted = entry.slot.unwrap_or("0") == "0";
        if in_system && unslotted && atom.repo.is_none() {
            continue;
        }

        let mut world_atom = format!("{}/{}", atom.category, atom.package);
        if let Some(slot) = &slot_suffix {
            world_atom.push(':');
            world_atom.push_str(slot);
        }
        if let Some(repo) = &atom.repo {
            world_atom.push_str("::");
            world_atom.push_str(repo);
        }
        if before.contains(&world_atom) {
            continue;
        }
        added.push(world_atom);
    }
    added
}

/// Records one merged package's world atoms right after its install. The
/// caller prints the `>>> Recording ...` status lines between `Installing`
/// and `Completed` like any other status message.
pub type WorldRecorder =
    std::sync::Arc<dyn for<'a> Fn(&MergedPackage<'a>) -> Vec<String> + Send + Sync>;

/// Builds the per-entry recorder for an `emerge` run; `None` when the run
/// records nothing (`--oneshot`, `--onlydeps`, `--buildpkgonly`).
// Portage: Scheduler.py, _world_atom
pub(crate) fn world_recorder(
    root: &Path,
    opts: &EmergeOpts<'_>,
    system_atoms: &[String],
    repos: &[portage_repo::RepoConfig],
) -> Option<WorldRecorder> {
    if opts.oneshot || opts.onlydeps || opts.buildpkgonly {
        return None;
    }
    let root = root.to_path_buf();
    let target_atoms: Vec<String> = opts.atom_args.iter().map(|a| a.to_string()).collect();
    let system_atoms = system_atoms.to_vec();
    let repos = repos.to_vec();
    Some(std::sync::Arc::new(move |merged: &MergedPackage| {
        let targets: Vec<&str> = target_atoms.iter().map(String::as_str).collect();
        match record_world_for_merged(RecordWorldForMergedArgs {
            root: &root,
            target_atoms: &targets,
            system_atoms: &system_atoms,
            repos: &repos,
            oneshot: false,
            onlydeps: false,
            category: merged.category,
            package: merged.package,
            slot: merged.slot,
        }) {
            Ok(added) => added,
            Err(e) => {
                eprintln!("emerge: {e}");
                Vec::new()
            }
        }
    }))
}

/// Arguments of [`update_world_file`].
pub(crate) struct UpdateWorldFileArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) target_atoms: &'a [&'a str],
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) system_atoms: &'a [String],
    pub(crate) repos: &'a [portage_repo::RepoConfig],
    pub(crate) oneshot: bool,
    pub(crate) onlydeps: bool,
}

/// Record directly-requested plain targets in the world file after a successful
/// run. `--oneshot`/`--onlydeps` suppress it. Prints `>>> Recording ...` per addition.
/// Portage: depgraph.py, saveNomergeFavorites.
pub(crate) fn update_world_file(args: UpdateWorldFileArgs<'_>) -> Result<(), String> {
    for world_atom in record_world_atoms(args)? {
        println!("{}", recording_line(&world_atom));
    }
    Ok(())
}

/// The `>>> Recording <atom> in "world" favorites file...` status line.
pub(crate) fn recording_line(world_atom: &str) -> String {
    format!(">>> Recording {world_atom} in \"world\" favorites file...")
}

/// Adds the new atoms to the world file and returns them, sorted; prints nothing.
pub(crate) fn record_world_atoms(args: UpdateWorldFileArgs<'_>) -> Result<Vec<String>, String> {
    let UpdateWorldFileArgs {
        root,
        target_atoms,
        entries,
        system_atoms,
        repos,
        oneshot,
        onlydeps,
    } = args;
    if oneshot || onlydeps {
        return Ok(Vec::new());
    }
    let _world = portage_vdb::WorldLock::acquire(root).map_err(|e| e.to_string())?;
    let current = read_world_atoms(root)?;
    let facts = WorldFacts {
        root,
        system_atoms,
        repos,
    };
    let added = world_file_additions(&current, target_atoms, entries, facts);
    commit_world_atoms(root, current, added)
}

/// Writes the atoms of `atoms` the world file does not have yet.
pub(crate) fn add_world_atoms(root: &Path, atoms: &[String]) -> Result<(), String> {
    let _world = portage_vdb::WorldLock::acquire(root).map_err(|e| e.to_string())?;
    let current = read_world_atoms(root)?;
    let added = atoms
        .iter()
        .filter(|atom| !current.contains(atom))
        .cloned()
        .collect();
    commit_world_atoms(root, current, added).map(|_| ())
}

/// Writes `added` (computed against `current`) into the world file and
/// returns the atoms, sorted; prints nothing.
fn commit_world_atoms(
    root: &Path,
    current: Vec<String>,
    mut added: Vec<String>,
) -> Result<Vec<String>, String> {
    // Sorted before printing, like Portage.
    added.sort();
    let mut current = current;
    current.extend(added.iter().cloned());

    if !added.is_empty() {
        current.sort();
        current.dedup();
        let db = portage_vdb::for_root(root);
        let mut txn = db.begin_write().map_err(|e| e.to_string())?;
        txn.set_world(&portage_vdb::World { atoms: current })
            .map_err(|e| e.to_string())?;
        txn.commit().map_err(|e| e.to_string())?;
    }
    Ok(added)
}

/// Arguments of [`record_world_for_merged`].
pub(crate) struct RecordWorldForMergedArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) target_atoms: &'a [&'a str],
    pub(crate) system_atoms: &'a [String],
    pub(crate) repos: &'a [portage_repo::RepoConfig],
    pub(crate) oneshot: bool,
    pub(crate) onlydeps: bool,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    /// The merged entry's own main slot (`"0"` for `"0/6"`).
    pub(crate) slot: Option<&'a str>,
}

/// Record one just-merged package in the world file, inside the merge's
/// critical section, and return the added atoms. Same rules as
/// [`update_world_file`]; the caller prints the status lines.
/// Portage: Scheduler.py, _world_atom
pub(crate) fn record_world_for_merged(
    args: RecordWorldForMergedArgs<'_>,
) -> Result<Vec<String>, String> {
    let RecordWorldForMergedArgs {
        root,
        target_atoms,
        system_atoms,
        repos,
        oneshot,
        onlydeps,
        category,
        package,
        slot,
    } = args;
    if oneshot || onlydeps {
        return Ok(Vec::new());
    }
    let _world = portage_vdb::WorldLock::acquire(root).map_err(|e| e.to_string())?;
    let current = read_world_atoms(root)?;
    let merged = [MergedPackage {
        category,
        package,
        slot,
    }];
    let facts = WorldFacts {
        root,
        system_atoms,
        repos,
    };
    let added = world_file_additions_for_merged(&current, target_atoms, &merged, facts);
    commit_world_atoms(root, current, added)
}

/// Drop atoms a merge just added when its `pkg_postinst` fails, so the
/// world file reads as if the record never happened. Only atoms this
/// merge added are removed; pre-existing ones stay.
/// Portage: Scheduler.py, _world_atom
pub(crate) fn remove_world_atoms(root: &Path, atoms: &[String]) -> Result<(), String> {
    if atoms.is_empty() {
        return Ok(());
    }
    let _world = portage_vdb::WorldLock::acquire(root).map_err(|e| e.to_string())?;
    let current = read_world_atoms(root)?;
    let doomed: HashSet<&str> = atoms.iter().map(String::as_str).collect();
    if !current.iter().any(|a| doomed.contains(a.as_str())) {
        return Ok(());
    }
    let kept: Vec<String> = current
        .into_iter()
        .filter(|a| !doomed.contains(a.as_str()))
        .collect();
    let db = portage_vdb::for_root(root);
    let mut txn = db.begin_write().map_err(|e| e.to_string())?;
    txn.set_world(&portage_vdb::World { atoms: kept })
        .map_err(|e| e.to_string())?;
    txn.commit().map_err(|e| e.to_string())?;
    Ok(())
}

/// The new `@set` lines in argument order, for the same pre-record `--ask`
/// prompt as `world_file_additions`.
/// Portage: depgraph.py, saveNomergeFavorites.
pub(crate) fn world_sets_additions(current: &[String], set_names: &[String]) -> Vec<String> {
    let before: std::collections::HashSet<String> = current.iter().cloned().collect();
    let mut added = Vec::new();
    for name in set_names {
        let line = format!("@{name}");
        if before.contains(&line) {
            continue;
        }
        added.push(line);
    }
    added
}

/// Record directly-given set args in `world_sets` after a successful run.
/// Prints `>>> Recording ...` per addition.
/// Portage: depgraph.py, saveNomergeFavorites.
pub(crate) fn update_world_sets_file(
    root: &Path,
    set_names: &[String],
    oneshot: bool,
    onlydeps: bool,
) -> Result<(), String> {
    if oneshot || onlydeps || set_names.is_empty() {
        return Ok(());
    }
    let _world = portage_vdb::WorldLock::acquire(root).map_err(|e| e.to_string())?;
    let mut current: Vec<String> = read_world_sets(root)?
        .into_iter()
        .map(|n| format!("@{n}"))
        .collect();
    let mut added = world_sets_additions(&current, set_names);
    // Sorted before printing, like Portage.
    added.sort();
    for line in &added {
        println!(">>> Recording {line} in \"world_sets\" favorites file...");
        current.push(line.clone());
    }
    if !added.is_empty() {
        current.sort();
        current.dedup();
        let db = portage_vdb::for_root(root);
        let mut txn = db.begin_write().map_err(|e| e.to_string())?;
        txn.set_world_sets(&portage_vdb::WorldSets {
            sets: current
                .into_iter()
                .map(|l| l.strip_prefix('@').unwrap_or(&l).to_string())
                .collect(),
        })
        .map_err(|e| e.to_string())?;
        txn.commit().map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The `@name` set references in `world_sets`, with the `@` stripped. A missing
/// file is empty, not an error.
/// Portage: files.py, WorldSelectedSetsSet.
pub(crate) fn read_world_sets(root: &Path) -> Result<Vec<String>, String> {
    portage_vdb::for_root(root)
        .world_sets()
        .map(|w| w.sets)
        .map_err(world_read_error)
}

/// Every selected set with its own atoms, for the unmerge "still listed"
/// warning. Missing sets are dropped.
/// Portage: unmerge.py, _unmerge_display.
pub(crate) fn collect_installed_sets(
    sets: &SetResolver<'_>,
    root: &Path,
) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut queue: Vec<String> = read_world_sets(root)?;
    while let Some(name) = queue.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        let lines = match sets.members(&name) {
            Ok(members) => members.lines,
            Err(SetError::Missing(_)) => continue,
            Err(e) => return Err(e.to_string()),
        };
        let (nested, direct): (Vec<String>, Vec<String>) =
            lines.into_iter().partition(|l| l.starts_with('@'));
        queue.extend(nested.iter().map(|n| n[1..].to_string()));
        out.push((name, direct));
    }
    Ok(out)
}
