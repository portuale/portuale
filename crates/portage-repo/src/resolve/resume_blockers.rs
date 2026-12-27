//! Blocker removals for `emerge --resume`: the `[uninstall]` rows of the
//! loaded merge rows, computed against the current tree and vdb.

use crate::*;

/// Why one installed package is removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovalCause {
    /// The removed `category/package-version`.
    pub cpv: String,
    /// It lost a runtime dependency to another removal, rather than being
    /// blocked.
    pub orphan: bool,
    /// `category/package` of the package behind the removal.
    pub by: String,
    /// The version of that package.
    pub by_version: String,
}

/// What [`resume_blocker_removals`] found for a loaded merge list.
#[derive(Debug, Default)]
pub struct ResumeBlockerRemovals {
    /// One `Uninstall` entry per installed package to remove. `required_by`
    /// names the merge rows the removal has to follow.
    pub removals: Vec<GraphEntry>,
    /// The cause of each removal.
    pub causes: Vec<RemovalCause>,
    /// One line per block no removal can solve: the blocked package is still
    /// needed by the world or system sets.
    pub unresolved: Vec<String>,
}

/// Arguments of [`resume_blocker_removals`].
pub struct ResumeBlockerRemovalsArgs<'a> {
    pub root: &'a Path,
    pub config_root: &'a Path,
    pub config: &'a portage_profile::Config,
    pub repos: &'a [RepoConfig],
    /// The local binary pool, for the rows that resume as binary packages.
    pub binary_index: &'a BinaryIndex,
    /// The loaded merge rows, in merge order.
    pub entries: &'a [GraphEntry],
    /// The world and selected-set atoms: the roots of the required set.
    pub seed_atoms: &'a [String],
}

/// The packages `entries` block or are blocked by, read from the current tree
/// and the current vdb. The merge rows carry only `cat/pkg-ver`, so their
/// blockers are re-read from the tree (or from the binary package) now: a
/// blocker that left the tree removes nothing, a new one removes its target.
// Portage: depgraph.py, _resume_depgraph, _validate_blockers
#[must_use]
pub fn resume_blocker_removals(args: ResumeBlockerRemovalsArgs<'_>) -> ResumeBlockerRemovals {
    let ResumeBlockerRemovalsArgs {
        root,
        config_root,
        config,
        repos,
        binary_index,
        entries,
        seed_atoms,
    } = args;
    let mut work: Vec<GraphEntry> = entries.to_vec();
    let mut pending: Vec<PendingBlocker> = Vec::new();
    for entry in &mut work {
        let Some(version) = merge_bound_version(&entry.outcome).cloned() else {
            continue;
        };
        let candidates = if entry.source == CandidateSource::Binary {
            std::sync::Arc::new(list_binary_candidates(
                binary_index,
                &entry.category,
                &entry.package,
            ))
        } else {
            list_candidates(repos, &entry.category, &entry.package).unwrap_or_default()
        };
        // A resumed binary row names its build.
        let Some(candidate) = candidates.iter().find(|c| {
            c.version == version
                && entry
                    .build_id
                    .as_ref()
                    .is_none_or(|id| c.build_id.as_ref() == Some(id))
                && entry
                    .build_time
                    .is_none_or(|time| c.build_time == Some(time))
        }) else {
            continue;
        };
        entry.slot = Some(candidate.slot.clone());
        entry.sub_slot = Some(candidate.sub_slot.clone());
        let (deps, use_set) = if let Some(baked) = &candidate.binary_use {
            (candidate.binary_deps.clone(), baked.clone())
        } else {
            let pf = format!("{}-{version}", entry.package);
            let Ok(metadata) = repo_aux_metadata(&candidate.repo_location, &entry.category, &pf)
            else {
                continue;
            };
            // The full set: `elibc_*` and other hidden flags gate dependencies.
            let flags = candidate_effective_use_flags(
                repos,
                config,
                &entry.category,
                &entry.package,
                &version,
            )
            .into_iter()
            .collect();
            ((*metadata).clone(), flags)
        };
        collect_row_blockers(
            &deps,
            &use_set,
            (&entry.category, &entry.package, &version),
            &mut pending,
        );
    }
    let categories = Categories::load_quiet(repos, config_root);
    let mut installed_meta_memo = HashMap::new();
    collect_unwalked_installed_blockers(CollectUnwalkedInstalledBlockersArgs {
        root,
        config,
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        disj_constraints: &HashMap::new(),
        root_deps_running_root: None,
        entries: &work,
        left_out: &HashSet::new(),
        pending_blockers: &mut pending,
        installed_meta_memo: &mut installed_meta_memo,
        gate: CategoryGate::new(repos, &categories, config_root),
    });
    let merge_rows = work.len();
    let mut pass = removals_from_pending(root, config, &pending, work.clone(), seed_atoms);
    // An installed package that loses a runtime dependency to a removal goes
    // with it when a depclean would remove it anyway; one the world keeps
    // makes the block unsolvable.
    if !seed_atoms.is_empty() && !pass.removals.is_empty() {
        let mut all = work;
        all.append(&mut pass.removals);
        let orphans = removal_orphans(RemovalOrphansArgs {
            root,
            config,
            repos,
            dynamic_deps: true,
            ignore_built_slot_operator_deps: false,
            seeds: seed_atoms,
            entries: &all,
        });
        if let Some(message) = orphans_refusal(&all, &orphans) {
            pass.unresolved.push(message);
        }
        for orphan in &orphans.removable {
            let (by, by_version) = split_cpv(&orphan.provider)
                .map(|(c, p, v)| (format!("{c}/{p}"), v))
                .unwrap_or_default();
            pass.causes.push(RemovalCause {
                cpv: orphan.consumer.cpv(),
                orphan: true,
                by,
                by_version,
            });
        }
        insert_orphan_removals(root, &mut all, &orphans.removable);
        pass.removals = all.split_off(merge_rows);
    }
    pass
}

/// The blocker atoms of one merge row's dependency strings, USE applied.
fn collect_row_blockers(
    deps: &HashMap<String, String>,
    use_set: &HashSet<String>,
    owner: (&str, &str, &str),
    pending: &mut Vec<PendingBlocker>,
) {
    // `DEPEND` and `BDEPEND` are the build-time keys.
    for (key, buildtime) in [
        ("DEPEND", true),
        ("RDEPEND", false),
        ("BDEPEND", true),
        ("PDEPEND", false),
        ("IDEPEND", false),
    ] {
        let Some(raw) = deps.get(key) else { continue };
        let tokens: Vec<String> = raw.split_whitespace().map(str::to_string).collect();
        let Ok(flat) = portage_use_reduce::use_reduce_flat(
            &tokens,
            use_set,
            portage_use_reduce::MatchMode::Normal,
        ) else {
            continue;
        };
        for tok in flat {
            let atom = portage_dep::evaluate_atom_conditionals(&tok, use_set).unwrap_or(tok);
            let Some(parsed) = parse_dep_atom(&atom, "resume blockers") else {
                continue;
            };
            if parsed.blocker == portage_dep::Blocker::None
                || pending
                    .iter()
                    .any(|p| p.owner_version == owner.2 && p.atom_str == atom)
            {
                continue;
            }
            pending.push(PendingBlocker {
                strong: parsed.blocker == portage_dep::Blocker::Strong,
                buildtime,
                target_category: parsed.category,
                target_package: parsed.package,
                running: false,
                owner_key: (owner.0.to_string(), owner.1.to_string()),
                owner_version: owner.2.to_string(),
                owner_merging: true,
                owner_installed: false,
                atom_str: atom,
            });
        }
    }
}

/// Resolves `pending` against the merge rows `entries` and the vdb, and
/// returns the removals it asks for. A block on a package the required set
/// still reaches is unsolvable and reported, not removed.
pub(crate) fn removals_from_pending(
    root: &Path,
    config: &portage_profile::Config,
    pending: &[PendingBlocker],
    mut entries: Vec<GraphEntry>,
    seed_atoms: &[String],
) -> ResumeBlockerRemovals {
    let system = &config.system_packages;
    let closure = required_set_reachable_cps(root, seed_atoms, system);
    let roots = ClosureRoots {
        seeds: seed_atoms.to_vec(),
        system: system.clone(),
        with_bdeps: false,
    };
    let conflicts = resolve_blockers_with_seeds(ResolveBlockersWithSeedsArgs {
        root,
        pending,
        entries: &entries,
        blocker_retry_closure: &closure,
        buildpkgonly: false,
        set_seed_atoms: seed_atoms,
        roots: Some(&roots),
    });
    let unresolved: Vec<String> = conflicts
        .iter()
        .filter(|f| f.conflict.unsolvable)
        .map(|f| {
            format!(
                "{}/{}-{} blocks {}/{}-{} ({})",
                f.owner.0,
                f.owner.1,
                f.owner_version,
                f.conflict.matched_category,
                f.conflict.matched_package,
                f.conflict.matched_version,
                f.conflict.atom_str
            )
        })
        .collect();
    let mut causes: Vec<RemovalCause> = Vec::new();
    for filed in &conflicts {
        let Some(BlockerSatisfiedBy::Uninstall { cpv, .. }) = &filed.conflict.satisfied_by else {
            continue;
        };
        if causes.iter().any(|c| c.cpv == *cpv) {
            continue;
        }
        let c = &filed.conflict;
        let blocked = format!(
            "{}/{}-{}",
            c.matched_category, c.matched_package, c.matched_version
        );
        // A merging owner removes what it blocks; an installed owner removes
        // itself for the merging package it blocks.
        let (by, by_version) = if *cpv == blocked {
            (
                format!("{}/{}", filed.owner.0, filed.owner.1),
                filed.owner_version.clone(),
            )
        } else {
            (
                format!("{}/{}", c.matched_category, c.matched_package),
                c.matched_version.clone(),
            )
        };
        causes.push(RemovalCause {
            cpv: cpv.clone(),
            orphan: false,
            by,
            by_version,
        });
    }
    let merge_rows = entries.len();
    file_blocker_conflicts(&mut entries, root, false, conflicts, &mut Vec::new());
    fill_uninstall_displays(&mut entries[merge_rows..], root, config);
    ResumeBlockerRemovals {
        removals: entries.split_off(merge_rows),
        causes,
        unresolved,
    }
}
