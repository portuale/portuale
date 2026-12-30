//! Installed packages that a plan's blocker removals leave unmet.

use crate::resolve::feedback::co_upgrade::refusal_text;
use crate::resolve::feedback::*;
use std::collections::HashSet;

/// An installed package that loses a runtime dependency to a removal in the plan.
pub struct Orphan {
    pub consumer: InstalledPackage,
    /// `cat/pkg-ver` of the removed package it needs.
    pub provider: String,
    /// The blocker owners that ordered the removal, as `(category, package)`.
    pub anchors: Vec<(String, String)>,
}

/// The orphans of a plan, split by what a `--depclean` would do with them.
#[derive(Default)]
pub struct RemovalOrphans {
    /// A depclean removes these anyway; the plan may unmerge them in the same run.
    pub removable: Vec<Orphan>,
    /// A depclean keeps these: the plan must not leave them unmet.
    pub kept: Vec<Orphan>,
}

/// What [`plan_removal_orphans`] reads: a plan given as facts, not as resolver rows.
pub struct PlanRemovals<'a> {
    pub root: &'a Path,
    pub config: &'a portage_profile::Config,
    pub repos: &'a [RepoConfig],
    /// The live-overlay switch (`--dynamic-deps`, default on): the
    /// keeps-check reads installed `*DEPEND` through the live ebuild, as
    /// `--depclean` does.
    pub dynamic_deps: bool,
    pub ignore_built_slot_operator_deps: bool,
    /// The world atoms: the roots a depclean keeps packages for.
    pub seeds: &'a [String],
    /// The versions the plan merges, as `cat/pkg-ver:slot/sub`.
    pub merged: &'a [String],
    /// `(category, package)` of every package the plan merges.
    pub walked: &'a HashSet<(String, String)>,
    /// The installed packages the plan removes, each with the blocker owners
    /// that ordered it, as `(category, package)`.
    pub removed: Vec<(InstalledPackage, Vec<(String, String)>)>,
    /// Installed `cat/pkg-ver`s the plan replaces with another version. A
    /// depclean of the end state does not follow their dependencies.
    pub replaced: HashSet<String>,
    /// Installed `cat/pkg-ver`s the plan keeps because its walk needs them.
    pub needed: HashSet<String>,
}

/// The orphans of a plan given as facts ([`removal_orphans`] for a plan that is
/// not a list of resolver rows).
#[must_use]
pub fn plan_removal_orphans(plan: PlanRemovals<'_>) -> RemovalOrphans {
    let installed = all_installed_packages(plan.root);
    orphans_core(plan, &installed)
}

/// What [`removal_orphans`] reads.
pub(crate) struct RemovalOrphansArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) dynamic_deps: bool,
    pub(crate) ignore_built_slot_operator_deps: bool,
    /// The world atoms: the roots a depclean keeps packages for.
    pub(crate) seeds: &'a [String],
    pub(crate) entries: &'a [GraphEntry],
}

/// Whether `atoms` (the atoms one consumer records on a cp) are met by `remaining`
/// (`cat/pkg-ver:slot/sub` candidates). A `:slot/sub=` binding counts without its
/// sub-slot: a rebuild mends that, a missing package it does not.
fn met(atoms: &[String], remaining: &[String]) -> bool {
    let ok = |atom: &String| {
        let bound = crate::depclean::strip_slot_operator_one(atom);
        let bare = portage_dep::without_use(&bound);
        remaining.iter().any(|c| {
            portage_dep::match_from_list(bare, &[c.as_str()]).is_some_and(|m| !m.is_empty())
        })
    };
    let (versioned, plain): (Vec<&String>, Vec<&String>) = atoms
        .iter()
        .partition(|a| parse_dep_atom(a, "removal_orphans").is_some_and(|p| p.version.is_some()));
    plain.iter().all(|a| ok(a)) && (versioned.is_empty() || versioned.iter().any(|a| ok(a)))
}

/// The installed packages outside the walk whose recorded runtime dependencies no
/// remaining instance meets once the plan's `Uninstall` rows are gone, following
/// the chain (a removed consumer may orphan its own consumers). Each is `kept`
/// when a `--depclean` on the installed set keeps it (it is in the closure of the
/// world, system and profile sets), else `removable`.
pub(crate) fn removal_orphans(args: RemovalOrphansArgs<'_>) -> RemovalOrphans {
    let installed = all_installed_packages(args.root);
    let removed: Vec<(InstalledPackage, Vec<(String, String)>)> = args
        .entries
        .iter()
        .filter_map(|e| match &e.outcome {
            PretendOutcome::Uninstall { version } => installed
                .iter()
                .find(|i| {
                    (&i.category, &i.package, &i.version) == (&e.category, &e.package, version)
                })
                .map(|i| (i.clone(), e.required_by.clone())),
            _ => None,
        })
        .collect();
    orphans_of_removals(args, &installed, removed)
}

/// [`removal_orphans`] for an explicit list of removals, each with the owners
/// that ordered it.
fn orphans_of_removals(
    args: RemovalOrphansArgs<'_>,
    installed: &[InstalledPackage],
    removed: Vec<(InstalledPackage, Vec<(String, String)>)>,
) -> RemovalOrphans {
    // A package the plan merges has its dependencies resolved by the walk; one it
    // only keeps is judged by what is left of its providers.
    let walked: HashSet<(String, String)> = args
        .entries
        .iter()
        .filter(|e| merge_bound_version(&e.outcome).is_some())
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let merged: Vec<String> = args
        .entries
        .iter()
        .filter_map(|e| {
            let version = merge_bound_version(&e.outcome)?;
            let slot = e.slot.as_deref().unwrap_or("0");
            let sub = e.sub_slot.as_deref().unwrap_or(slot);
            let (cat, pkg) = (&e.category, &e.package);
            // match-str-ok: merge-list entry (Option slot/sub-slot), not a Candidate
            Some(format!("{cat}/{pkg}-{version}:{slot}/{sub}"))
        })
        .collect();
    let (replaced, needed) = plan_end(args.entries);
    orphans_core(
        PlanRemovals {
            replaced,
            needed,
            root: args.root,
            config: args.config,
            repos: args.repos,
            dynamic_deps: args.dynamic_deps,
            ignore_built_slot_operator_deps: args.ignore_built_slot_operator_deps,
            seeds: args.seeds,
            merged: &merged,
            walked: &walked,
            removed,
        },
        installed,
    )
}

/// The end state of a plan as a depclean reads it: the installed packages it
/// replaces no longer keep their dependencies, and those its walk keeps are roots.
fn plan_end(entries: &[GraphEntry]) -> (HashSet<String>, HashSet<String>) {
    let replaced = entries
        .iter()
        .filter_map(|e| match &e.outcome {
            PretendOutcome::Upgrade { from, .. } | PretendOutcome::Downgrade { from, .. } => {
                Some(format!("{}/{}-{from}", e.category, e.package))
            }
            _ => None,
        })
        .collect();
    let needed = entries
        .iter()
        .filter_map(|e| match &e.outcome {
            PretendOutcome::AlreadyInstalled { version } => {
                Some(format!("{}/{}-{version}", e.category, e.package))
            }
            _ => None,
        })
        .collect();
    (replaced, needed)
}

/// The installed `cat/pkg-ver`s a depclean keeps once `args.entries`, the rows of
/// one root, are merged. `args.seeds` are that root's sets and the requested atoms;
/// what the merged packages need is added to them.
pub(crate) fn kept_at_end(args: RemovalOrphansArgs<'_>) -> HashSet<String> {
    let mut seeds = args.seeds.to_vec();
    seeds.extend(merge_bound_dep_atoms(args.entries));
    seeds.sort();
    seeds.dedup();
    let (mut replaced, needed) = plan_end(args.entries);
    replaced.extend(args.entries.iter().filter_map(|e| match &e.outcome {
        PretendOutcome::Uninstall { version } => {
            Some(format!("{}/{}-{version}", e.category, e.package))
        }
        _ => None,
    }));
    kept_at_end_of(PlanEndFacts {
        root: args.root,
        config: args.config,
        repos: args.repos,
        dynamic_deps: args.dynamic_deps,
        ignore_built_slot_operator_deps: args.ignore_built_slot_operator_deps,
        seeds: &seeds,
        replaced: &replaced,
        needed: &needed,
    })
}

/// What [`kept_at_end_of`] reads: the end of a plan given as facts.
pub struct PlanEndFacts<'a> {
    pub root: &'a Path,
    pub config: &'a portage_profile::Config,
    pub repos: &'a [RepoConfig],
    /// `--dynamic-deps`: installed `*DEPEND` is read through the live ebuild.
    pub dynamic_deps: bool,
    pub ignore_built_slot_operator_deps: bool,
    /// The sets, the requested atoms and what the merged packages need.
    pub seeds: &'a [String],
    /// Installed `cat/pkg-ver`s the plan replaces or unmerges.
    pub replaced: &'a HashSet<String>,
    /// Installed `cat/pkg-ver`s the plan keeps because its walk needs them.
    pub needed: &'a HashSet<String>,
}

/// The installed `cat/pkg-ver`s a `--depclean` keeps once the plan is done.
/// Any other installed package is abandoned.
#[must_use]
pub fn kept_at_end_of(end: PlanEndFacts<'_>) -> HashSet<String> {
    depclean_kept(
        end.root,
        end.config,
        end.repos,
        end.dynamic_deps,
        end.ignore_built_slot_operator_deps,
        end.seeds,
        &DepcleanPlanEnd {
            replaced: end.replaced,
            needed: end.needed,
        },
    )
}

/// The chain of orphans of `plan.removed` over `installed`.
fn orphans_core(plan: PlanRemovals<'_>, installed: &[InstalledPackage]) -> RemovalOrphans {
    // The vdb is read in directory order; the plan must not depend on it.
    let mut installed = installed.to_vec();
    installed.sort_by_key(InstalledPackage::cpv);
    let PlanRemovals {
        root,
        config,
        repos,
        dynamic_deps,
        ignore_built_slot_operator_deps,
        seeds,
        merged,
        walked,
        mut removed,
        replaced,
        needed,
    } = plan;
    if removed.is_empty() {
        return RemovalOrphans::default();
    }
    let remaining =
        |provider: &InstalledPackage, removed: &[(InstalledPackage, _)]| -> Vec<String> {
            let mut out: Vec<String> = installed
                .iter()
                .filter(|i| (&i.category, &i.package) == (&provider.category, &provider.package))
                .filter(|i| !removed.iter().any(|(r, _)| r.cpv() == i.cpv()))
                .map(|i| i.match_str(root))
                .collect();
            let prefix = format!("{}/{}-", provider.category, provider.package);
            out.extend(merged.iter().filter(|m| m.starts_with(&prefix)).cloned());
            out
        };
    let mut found = RemovalOrphans::default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut depclean_keeps: Option<HashSet<String>> = None;
    let mut next = 0;
    while next < removed.len() {
        let (provider, anchors) = removed[next].clone();
        next += 1;
        let cp = (provider.category.clone(), provider.package.clone());
        let left = remaining(&provider, &removed);
        for consumer in installed.iter() {
            if seen.contains(&consumer.cpv())
                || removed.iter().any(|(r, _)| r.cpv() == consumer.cpv())
                || walked.contains(&(consumer.category.clone(), consumer.package.clone()))
            {
                continue;
            }
            let (texts, use_flags) = recorded_runtime(root, consumer);
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            let wanted = tree_route_atoms(&texts, &use_flags, &cp);
            if wanted.is_empty() || met(&wanted, &left) {
                continue;
            }
            seen.insert(consumer.cpv());
            let keeps = depclean_keeps.get_or_insert_with(|| {
                depclean_kept(
                    root,
                    config,
                    repos,
                    dynamic_deps,
                    ignore_built_slot_operator_deps,
                    seeds,
                    &DepcleanPlanEnd {
                        replaced: &replaced,
                        needed: &needed,
                    },
                )
            });
            let orphan = Orphan {
                consumer: consumer.clone(),
                provider: provider.cpv(),
                anchors: anchors.clone(),
            };
            if keeps.contains(&consumer.cpv()) {
                found.kept.push(orphan);
            } else {
                removed.push((consumer.clone(), anchors.clone()));
                found.removable.push(orphan);
            }
        }
    }
    found
}

/// The installed packages (`cat/pkg-ver`) a blocker the plan could not resolve
/// would leave unmet if it were resolved by unmerging, and that a `--depclean`
/// keeps. `seeds` are the world atoms.
// Six inputs ride an explicit allow instead of a one-use args struct.
#[allow(clippy::too_many_arguments)]
pub(crate) fn blocked_orphans(
    root: &Path,
    config: &portage_profile::Config,
    repos: &[RepoConfig],
    dynamic_deps: bool,
    ignore_built_slot_operator_deps: bool,
    seeds: &[String],
    entries: &[GraphEntry],
    orphan_blockers: &[OrphanBlocker],
) -> Vec<String> {
    let installed = all_installed_packages(root);
    let owned = entries
        .iter()
        .flat_map(|e| {
            e.blockers
                .iter()
                .map(move |b| (e.category.clone(), e.package.clone(), b))
        })
        .chain(orphan_blockers.iter().map(|o| {
            (
                o.owner_category.clone(),
                o.owner_package.clone(),
                &o.conflict,
            )
        }));
    let mut removed: Vec<(InstalledPackage, Vec<(String, String)>)> = Vec::new();
    for (cat, pkg, b) in owned.filter(|(_, _, b)| b.unsolvable) {
        let target = installed.iter().find(|i| {
            (&i.category, &i.package, &i.version)
                == (&b.matched_category, &b.matched_package, &b.matched_version)
        });
        if let Some(t) = target
            && !removed.iter().any(|(r, _)| r.cpv() == t.cpv())
        {
            removed.push((t.clone(), vec![(cat, pkg)]));
        }
    }
    if removed.is_empty() {
        return Vec::new();
    }
    let orphans = orphans_of_removals(
        RemovalOrphansArgs {
            root,
            config,
            repos,
            dynamic_deps,
            ignore_built_slot_operator_deps,
            seeds,
            entries,
        },
        &installed,
        removed,
    );
    orphans.kept.iter().map(|o| o.consumer.cpv()).collect()
}

/// The planned rows (`(category, package, version)`) that an unresolved blocker
/// of an installed package matches: the package stays installed, so the row is
/// the one that has to give way.
fn held_rows(result: &GraphResult) -> Vec<(String, String, String)> {
    let installed_owner = |cat: &str, pkg: &str| {
        !result.entries.iter().any(|e| {
            (e.category.as_str(), e.package.as_str()) == (cat, pkg)
                && merge_bound_version(&e.outcome).is_some()
        })
    };
    let owned = result
        .entries
        .iter()
        .flat_map(|e| {
            e.blockers
                .iter()
                .map(move |b| (e.category.as_str(), e.package.as_str(), b))
        })
        .chain(result.orphan_blockers.iter().map(|o| {
            (
                o.owner_category.as_str(),
                o.owner_package.as_str(),
                &o.conflict,
            )
        }));
    let mut rows: Vec<(String, String, String)> = owned
        .filter(|(cat, pkg, b)| {
            b.unsolvable
                && installed_owner(cat, pkg)
                && (*cat, *pkg) != (b.matched_category.as_str(), b.matched_package.as_str())
        })
        .filter(|(_, _, b)| {
            result.entries.iter().any(|e| {
                (&e.category, &e.package) == (&b.matched_category, &b.matched_package)
                    && merge_bound_version(&e.outcome).is_some_and(|v| *v == b.matched_version)
            })
        })
        .map(|(_, _, b)| {
            (
                b.matched_category.clone(),
                b.matched_package.clone(),
                b.matched_version.clone(),
            )
        })
        .collect();
    rows.sort();
    rows.dedup();
    rows
}

/// The request that asks for the plan again with the versions that cause the
/// refusal masked, so the walk tries the next older one: every blocker owner
/// version of `result`, and every planned row an installed package blocks.
/// `None` unless the plan is refused for a kept orphan (`blocked_orphans`) or
/// an unresolved blocker, and names a version to mask.
pub(crate) fn older_owner_request(
    req: &ResolveRequest,
    result: &GraphResult,
) -> Option<ResolveRequest> {
    // A block between two rows of the plan has no older version to try.
    let planned = |b: &BlockerConflict| {
        result.entries.iter().any(|e| {
            (&e.category, &e.package) == (&b.matched_category, &b.matched_package)
                && merge_bound_version(&e.outcome).is_some_and(|v| *v == b.matched_version)
        })
    };
    // Another slot of the owner's own package is not a version to fall back to.
    let own = |owner: (&str, &str), b: &BlockerConflict| {
        owner == (b.matched_category.as_str(), b.matched_package.as_str())
    };
    let unresolved = result
        .entries
        .iter()
        .flat_map(|e| {
            e.blockers
                .iter()
                .map(move |b| ((e.category.as_str(), e.package.as_str()), b))
        })
        .chain(result.orphan_blockers.iter().map(|o| {
            (
                (o.owner_category.as_str(), o.owner_package.as_str()),
                &o.conflict,
            )
        }))
        .any(|(owner, b)| b.unsolvable && !planned(b) && !own(owner, b));
    if result.blocked_orphans.is_empty() && !unresolved && held_rows(result).is_empty() {
        return None;
    }
    let masks: Vec<String> = result
        .entries
        .iter()
        .filter(|e| e.blockers.iter().any(|b| b.unsolvable))
        .filter_map(|e| {
            let v = merge_bound_version(&e.outcome)?;
            Some(format!("={}/{}-{v}", e.category, e.package))
        })
        .chain(result.orphan_blockers.iter().map(|o| {
            format!(
                "={}/{}-{}",
                o.owner_category, o.owner_package, o.owner_version
            )
        }))
        .chain(
            held_rows(result)
                .into_iter()
                .map(|(c, p, v)| format!("={c}/{p}-{v}")),
        )
        .collect();
    masking_request(req, masks)
}

/// `req` with the exact versions `masks` (`=cat/pkg-ver`) masked; `None` when
/// every one is masked already, which ends the retry.
fn masking_request(req: &ResolveRequest, mut masks: Vec<String>) -> Option<ResolveRequest> {
    masks.sort();
    masks.dedup();
    masks.retain(|m| !req.config.package_mask.contains(m));
    if masks.is_empty() {
        return None;
    }
    let mut older = req.clone();
    older.config.package_mask.extend(masks);
    // The visibility digest was frozen with the old mask list.
    older.config.is_visible_base =
        Some(portage_profile::is_visible_base_fingerprint(&older.config));
    Some(older)
}

/// The blocker owners (`cat/pkg-ver`) whose blocks make the plan unmerge the
/// removable orphans: the plan the walk made is consistent, but an `||` arm or
/// an owner that unmerges nothing would be a smaller one.
pub(crate) fn removal_owners(entries: &[GraphEntry], orphans: &RemovalOrphans) -> Vec<String> {
    let mut owners: Vec<String> = orphans
        .removable
        .iter()
        .flat_map(|o| o.anchors.iter())
        .filter_map(|(cat, pkg)| {
            let version = entries
                .iter()
                .filter(|e| (&e.category, &e.package) == (cat, pkg))
                .find_map(|e| merge_bound_version(&e.outcome))?;
            Some(format!("{cat}/{pkg}-{version}"))
        })
        .collect();
    owners.sort();
    owners.dedup();
    owners
}

/// The request that asks for the plan again with the owners of `result`'s
/// removals masked, so an `||` arm that unmerges nothing can win over an arm
/// that does, even when it comes later (owner decision 2026-11-29, charter
/// property 3). An owner the request names is left alone. `None` when `result`
/// has no such owner.
pub(crate) fn alternative_owner_request(
    req: &ResolveRequest,
    result: &GraphResult,
) -> Option<ResolveRequest> {
    let named = |cat: &str, pkg: &str| named_in(req, cat, pkg);
    let masks = result
        .removal_owners
        .iter()
        .filter(|o| split_cpv(o).is_some_and(|(c, p, _)| !named(&c, &p)))
        .map(|o| format!("={o}"))
        .collect();
    masking_request(req, masks)
}

/// Whether the request names `cat/pkg` (a command-line atom or a world atom).
fn named_in(req: &ResolveRequest, cat: &str, pkg: &str) -> bool {
    req.atoms
        .iter()
        .chain(&req.config.complete_seed_atoms)
        .filter_map(|a| parse_dep_atom(a, "removal_orphans"))
        .any(|a| (a.category.as_str(), a.package.as_str()) == (cat, pkg))
}

/// Whether the plan made with the owners masked replaces `first`: it unmerges
/// no consumer, [`older_owner_plan_ok`] holds, and no masked owner is merged at
/// all (an older version of the same owner is a different question: the walk
/// keeps the newest version, and unmerges what it blocks).
pub(crate) fn alternative_owner_plan_ok(
    alt: &GraphResult,
    first: &GraphResult,
    req: &ResolveRequest,
) -> bool {
    let owner_merged = first.removal_owners.iter().any(|o| {
        split_cpv(o).is_some_and(|(c, p, _)| {
            alt.entries.iter().any(|e| {
                (&e.category, &e.package) == (&c, &p) && merge_bound_version(&e.outcome).is_some()
            })
        })
    });
    // An owner the plan upgrades is not an arm to drop: withholding its update
    // to spare an orphan is a worse plan (charter property 3).
    let owner_withheld = first.removal_owners.iter().any(|o| {
        split_cpv(o).is_some_and(|(c, p, _)| {
            first.entries.iter().any(|e| {
                (&e.category, &e.package) == (&c, &p)
                    && matches!(
                        e.outcome,
                        PretendOutcome::Upgrade { .. } | PretendOutcome::Downgrade { .. }
                    )
            })
        })
    });
    alt.removal_owners.is_empty()
        && !owner_merged
        && !owner_withheld
        && older_owner_plan_ok(alt, first, req)
}

/// Whether the plan made with the owners masked can replace the refused one:
/// nothing refused, no unresolved blocker, and every package it asked for is
/// still merged. A blocker owner nobody asked for by name (it came through a
/// dependency or a `||`) may be gone: another version or arm took its place.
pub(crate) fn older_owner_plan_ok(
    older: &GraphResult,
    refused: &GraphResult,
    req: &ResolveRequest,
) -> bool {
    let merged = |r: &GraphResult, cat: &str, pkg: &str| {
        r.entries.iter().any(|e| {
            (e.category.as_str(), e.package.as_str()) == (cat, pkg)
                && merge_bound_version(&e.outcome).is_some()
        })
    };
    let named = |cat: &str, pkg: &str| named_in(req, cat, pkg);
    let held = held_rows(refused);
    let owner = |cat: &str, pkg: &str| {
        refused
            .entries
            .iter()
            .filter(|e| e.blockers.iter().any(|b| b.unsolvable))
            .map(|e| (e.category.as_str(), e.package.as_str()))
            .chain(
                refused
                    .orphan_blockers
                    .iter()
                    .map(|o| (o.owner_category.as_str(), o.owner_package.as_str())),
            )
            .any(|o| o == (cat, pkg))
            || refused.removal_owners.iter().any(|o| {
                split_cpv(o).is_some_and(|(c, p, _)| (c.as_str(), p.as_str()) == (cat, pkg))
            })
            || held
                .iter()
                .any(|h| (h.0.as_str(), h.1.as_str()) == (cat, pkg))
    };
    // Another slot of the owner's own package is not a version to fall back to.
    let blocks_itself = |cat: &str, pkg: &str| {
        refused
            .entries
            .iter()
            .filter(|e| (e.category.as_str(), e.package.as_str()) == (cat, pkg))
            .flat_map(|e| e.blockers.iter())
            .any(|b| {
                b.unsolvable
                    && (b.matched_category.as_str(), b.matched_package.as_str()) == (cat, pkg)
            })
    };
    // A package that stays at its installed version is not a dropped one.
    let installed = all_installed_packages(&req.root);
    let stays = |cat: &str, pkg: &str| {
        installed
            .iter()
            .any(|i| (i.category.as_str(), i.package.as_str()) == (cat, pkg))
    };
    older.blocked_orphans.is_empty()
        && !result_failed(older)
        && refused
            .entries
            .iter()
            .filter(|e| merge_bound_version(&e.outcome).is_some())
            .all(|e| {
                merged(older, &e.category, &e.package)
                    || (owner(&e.category, &e.package)
                        && (!named(&e.category, &e.package)
                            || (stays(&e.category, &e.package)
                                && !blocks_itself(&e.category, &e.package))))
            })
}

/// The blockers an installed package records in its runtime dependencies
/// (`RDEPEND`, `PDEPEND`, `IDEPEND`), as `!`-prefixed atoms with the recorded
/// USE applied. Its build-time blockers do not count once it is installed.
// Portage: depgraph.py, _validate_blockers (`Package._runtime_keys`)
#[must_use]
pub fn installed_blockers(root: &Path, pkg: &InstalledPackage) -> Vec<String> {
    let (texts, use_flags) = recorded_runtime(root, pkg);
    texts
        .iter()
        .filter_map(|text| {
            let tokens: Vec<String> = text.split_whitespace().map(String::from).collect();
            portage_use_reduce::use_reduce_flat(
                &tokens,
                &use_flags,
                portage_use_reduce::MatchMode::Normal,
            )
            .ok()
        })
        .flatten()
        .filter(|tok| tok.starts_with('!'))
        .collect()
}

/// The cpvs a `--depclean` of the installed set keeps. When a dependency string
/// cannot be read the closure is unknown, so every installed package counts as kept.
// Six inputs ride an explicit allow instead of a one-use args struct.
#[allow(clippy::too_many_arguments)]
fn depclean_kept(
    root: &Path,
    config: &portage_profile::Config,
    repos: &[RepoConfig],
    dynamic_deps: bool,
    ignore_built_slot_operator_deps: bool,
    seeds: &[String],
    end: &DepcleanPlanEnd<'_>,
) -> HashSet<String> {
    let world: Vec<(String, String)> = seeds
        .iter()
        .map(|a| (a.clone(), "@selected".to_string()))
        .collect();
    let result = depclean_cleanlist_after(
        DepcleanCleanlistArgs {
            root,
            repos,
            dynamic_deps,
            ignore_built_slot_operator_deps,
            world_seeds: &world,
            system_atoms: &config.system_packages,
            profile_atoms: &config.profile_packages,
            args: &[],
            deselect: true,
            lib_protected_providers: &[],
            package_provided: &config.package_provided,
        },
        end,
    );
    let all = all_installed_packages(root);
    if !result.unreadable.is_empty() {
        return all.iter().map(InstalledPackage::cpv).collect();
    }
    let removable: HashSet<String> = result.cleanlist.iter().map(InstalledPackage::cpv).collect();
    all.iter()
        .map(InstalledPackage::cpv)
        .filter(|cpv| !removable.contains(cpv))
        .collect()
}

/// The refusal text when a depclean would keep orphans: one message naming
/// every consumer and the one action that lets the plan go on. `None` when no
/// orphan is kept.
pub(crate) fn orphans_refusal(entries: &[GraphEntry], orphans: &RemovalOrphans) -> Option<String> {
    let kept: Vec<(String, String, String)> = orphans
        .kept
        .iter()
        .map(|o| {
            let blocker = o
                .anchors
                .first()
                .map(|(cat, pkg)| {
                    entries
                        .iter()
                        .find(|e| (&e.category, &e.package) == (cat, pkg))
                        .and_then(|e| merge_bound_version(&e.outcome))
                        .map_or_else(|| format!("{cat}/{pkg}"), |v| format!("{cat}/{pkg}-{v}"))
                })
                .unwrap_or_default();
            (blocker, o.consumer.cpv(), o.provider.clone())
        })
        .collect();
    blocker_refusal(&kept)
}

/// The refusal text for blocker owners whose removal of a provider leaves
/// installed consumers unmet while a depclean would keep them. `kept` holds
/// `(blocker cat/pkg-ver, consumer cat/pkg-ver, provider cat/pkg-ver)`; the
/// consumers of one blocker and provider share one message, a message per
/// pair. `None` when `kept` is empty.
#[must_use]
pub fn blocker_refusal(kept: &[(String, String, String)]) -> Option<String> {
    let mut groups: Vec<(&str, &str, Vec<&str>)> = Vec::new();
    for (blocker, consumer, provider) in kept {
        match groups
            .iter_mut()
            .find(|(b, p, _)| (*b, *p) == (blocker.as_str(), provider.as_str()))
        {
            Some((_, _, consumers)) => consumers.push(consumer),
            None => groups.push((blocker, provider, vec![consumer])),
        }
    }
    let texts: Vec<String> = groups
        .iter()
        .map(|(blocker, provider, consumers)| {
            let cp = split_cpv(blocker).map_or_else(
                || (*blocker).to_string(),
                |(cat, pkg, _)| format!("{cat}/{pkg}"),
            );
            refusal_text(
                blocker,
                Some(&cp),
                consumers,
                provider,
                &format!("{blocker} blocks it, which a depclean would keep"),
            )
        })
        .collect();
    (!texts.is_empty()).then(|| texts.join("\n"))
}

/// The removals of a plan in unmerge order: each removable orphan just before
/// the removal of what it needs, so a consumer goes before its provider.
#[must_use]
pub fn removal_order(
    removals: Vec<InstalledPackage>,
    removable: &[Orphan],
) -> Vec<InstalledPackage> {
    let mut out = removals;
    for orphan in removable {
        let at = out.iter().position(|r| r.cpv() == orphan.provider);
        match at {
            Some(i) => out.insert(i, orphan.consumer.clone()),
            None => out.push(orphan.consumer.clone()),
        }
    }
    out
}

/// Adds an `Uninstall` row for each removable orphan, just before the row that
/// removes what it needs, so a consumer is unmerged before its provider.
pub(crate) fn insert_orphan_removals(
    root: &Path,
    entries: &mut Vec<GraphEntry>,
    removable: &[Orphan],
) {
    for orphan in removable {
        let c = &orphan.consumer;
        let row = uninstall_entry(
            root,
            c.category.clone(),
            c.package.clone(),
            c.version.clone(),
            orphan.anchors.clone(),
        );
        let at = entries.iter().position(|e| {
            matches!(&e.outcome, PretendOutcome::Uninstall { version }
                if format!("{}/{}-{version}", e.category, e.package) == orphan.provider)
        });
        match at {
            Some(i) => entries.insert(i, row),
            None => entries.push(row),
        }
    }
}
