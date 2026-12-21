//! `--resume` entries and their repositories.

use crate::emerge_build::*;
use std::collections::HashSet;

/// This entry's `mtimedb["resume"]` mergelist item, or `None` for an entry
/// that never merges (an installed no-op, a blocker removal, or an entry
/// with no visible candidate). The kind tag matches what `unmerged_for_resume_save`
/// writes on the failure path.
// Portage: Scheduler.py, _save_resume_list
pub(crate) fn resume_cpv(entry: &GraphEntry) -> Option<crate::mtimedb::ResumeCpv> {
    let version = entry_version(entry)?;
    let kind = match entry.source {
        CandidateSource::Ebuild => crate::mtimedb::ResumeEntryKind::Ebuild,
        CandidateSource::Binary => crate::mtimedb::ResumeEntryKind::Binary,
    };
    Some((
        kind,
        entry.category.clone(),
        entry.package.clone(),
        version.to_string(),
    ))
}

/// The charter 2a boot marks of a plan: `<cat>/<pf>` -> reduced flag for
/// each boot row, saved inside `mtimedb["resume"]` so a resume keeps it.
pub(crate) fn boot_marks(entries: &[GraphEntry]) -> crate::mtimedb::BootMarks {
    entries
        .iter()
        .filter_map(|e| {
            let boot = e.bootstrap.as_ref()?;
            let (_, cat, pkg, ver) = resume_cpv(e)?;
            Some((format!("{cat}/{pkg}-{ver}"), boot.reduced_flag.clone()))
        })
        .collect()
}

/// `marks` restricted to the cpvs still in `mergelist`: a mark lives until
/// the definitive row of its cpv is gone from the list.
pub(crate) fn marks_in(
    marks: &crate::mtimedb::BootMarks,
    mergelist: &[crate::mtimedb::ResumeCpv],
) -> crate::mtimedb::BootMarks {
    marks
        .iter()
        .filter(|(cpv, _)| {
            mergelist
                .iter()
                .any(|(_, c, p, v)| format!("{c}/{p}-{v}") == **cpv)
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// The `--cycle-break` records of a plan: one per transient row, carrying
/// its reduced USE changes in `mtimedb["resume"]["cycle_break"]`.
pub(crate) fn cycle_break_marks(
    root: &Path,
    entries: &[GraphEntry],
) -> crate::mtimedb::CycleBreakMarks {
    entries
        .iter()
        .filter_map(|e| {
            let changes = e.cycle_use_changes.as_ref()?;
            let (_, cat, pkg, ver) = resume_cpv(e)?;
            Some(crate::mtimedb::CycleBreakRecord {
                root: root.display().to_string(),
                package: format!("{cat}/{pkg}-{ver}"),
                use_changes: changes.iter().map(|(f, on)| (f.clone(), *on)).collect(),
            })
        })
        .collect()
}

/// [`cycle_break_marks`] for the entries at `indices`.
pub(crate) fn cycle_break_marks_for_indices(
    root: &Path,
    entries: &[GraphEntry],
    indices: &[usize],
) -> crate::mtimedb::CycleBreakMarks {
    let selected: Vec<GraphEntry> = indices.iter().map(|&i| entries[i].clone()).collect();
    cycle_break_marks(root, &selected)
}

/// `marks` restricted to packages still listed more than once in
/// `mergelist`: a record belongs to a transient build that has not been
/// merged yet, which is the first of the two equal entries.
pub(crate) fn cycle_break_marks_in(
    marks: &crate::mtimedb::CycleBreakMarks,
    mergelist: &[crate::mtimedb::ResumeCpv],
    root: &Path,
) -> crate::mtimedb::CycleBreakMarks {
    let root = root.display().to_string();
    marks
        .iter()
        .filter(|record| {
            record.root == root
                && mergelist
                    .iter()
                    .filter(|(kind, cat, pkg, ver)| {
                        *kind == crate::mtimedb::ResumeEntryKind::Ebuild
                            && format!("{cat}/{pkg}-{ver}") == record.package
                    })
                    .count()
                    > 1
        })
        .cloned()
        .collect()
}

/// Marks the first ebuild row of each `cycle_break` record as transient,
/// applying its reduced USE to the display flags for a resumed build.
pub(crate) fn apply_cycle_break_marks(
    entries: &mut [GraphEntry],
    marks: &crate::mtimedb::CycleBreakMarks,
) {
    for record in marks {
        let Some(entry) = entries.iter_mut().find(|e| {
            e.cycle_use_changes.is_none()
                && resume_cpv(e).is_some_and(|(kind, cat, pkg, ver)| {
                    kind == crate::mtimedb::ResumeEntryKind::Ebuild
                        && format!("{cat}/{pkg}-{ver}") == record.package
                })
        }) else {
            continue;
        };
        let changes: Vec<(String, bool)> = record
            .use_changes
            .iter()
            .map(|(f, on)| (f.clone(), *on))
            .collect();
        for (flag, state) in &changes {
            if let Some(slot) = entry.use_flags_display.iter_mut().find(|(f, _)| f == flag) {
                slot.1 = *state;
            } else {
                entry.use_flags_display.push((flag.clone(), *state));
            }
        }
        entry
            .use_flags_display
            .sort_by_key(|p| portage_repo::alnum_sort_key(&p.0));
        entry.cycle_use_changes = Some(changes);
    }
}

/// A marked cpv listed twice has the reduced-flag boot row first and the
/// definitive build second; listed once, the boot row merged already and
/// the row is the pending definitive build, so it carries no marker. The
/// saved list has no other room for the marker.
pub(crate) fn apply_boot_marks(entries: &mut [GraphEntry], marks: &crate::mtimedb::BootMarks) {
    let key = |e: &GraphEntry| resume_cpv(e).map(|(_, c, p, v)| format!("{c}/{p}-{v}"));
    for (cpv, flag) in marks {
        let rows: Vec<usize> = (0..entries.len())
            .filter(|&i| key(&entries[i]).as_deref() == Some(cpv))
            .collect();
        let [first, _, ..] = rows[..] else {
            continue;
        };
        let entry = &mut entries[first];
        for (name, on) in &mut entry.use_flags_display {
            if name == flag {
                *on = false;
            }
        }
        entry.bootstrap = Some(portage_use_reduce::BootstrapUse {
            reduced_flag: flag.clone(),
            declared_use: Vec::new(),
        });
    }
}

/// The entry's `::repo` for the progress lines. An empty fallback keeps a
/// would-be `None` loud (a visibly wrong `cpv::`) rather than silently
/// reshaping the line.
pub(crate) fn entry_repo(entry: &GraphEntry) -> &str {
    entry.repo_name.as_deref().unwrap_or("")
}

/// Arguments of [`resume_binary_repo`].
pub(crate) struct ResumeBinaryRepoArgs<'a> {
    pub(crate) local: &'a portage_repo::BinaryIndex,
    pub(crate) binrepos: &'a [portage_profile::BinRepo],
    pub(crate) root: &'a Path,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
}

/// A resumed *binary* entry's `::repo` for the merge progress lines: the
/// *binary's* repository, never the ebuild repo. Mirrors the resolver's
/// pool order (local `$PKGDIR` index first, then remote binhosts); a record
/// without `REPO` yields `"__unknown__"`. `None` when no binary pool lists
/// the version: the caller keeps the ebuild-repo fallback.
// Portage: depgraph.py, _loadResumeCommand
pub(crate) fn resume_binary_repo(args: ResumeBinaryRepoArgs<'_>) -> Option<String> {
    let ResumeBinaryRepoArgs {
        local,
        binrepos,
        root,
        category,
        package,
        version,
    } = args;
    if let Some(cand) = portage_repo::list_binary_candidates(local, category, package)
        .into_iter()
        .find(|c| c.version == version)
    {
        return Some(cand.repo_name);
    }
    let (_, record) = portage_repo::find_remote_binpkg(binrepos, root, category, package, version)?;
    Some(
        record
            .get("REPO")
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| "__unknown__".to_string()),
    )
}

/// Arguments of [`resume_entry`].
pub(crate) struct ResumeEntryArgs<'a> {
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
    pub(crate) source: CandidateSource,
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) binary_repo: Option<&'a str>,
}

/// A minimal source `GraphEntry` for `emerge --resume`: the saved `mtimedb`
/// resume list records only `cat/pkg-ver`, so display/USE/blocker fields are
/// empty and `required_by` is empty (the resume mergelist is already in
/// dependency-first merge order).
///
/// `repo_name` is re-derived from `repos` (highest-priority repo carrying
/// the version); `None` when no repo carries it anymore. For a resumed
/// *binary* entry the caller passes the binary's own repository in
/// `binary_repo`, which wins over the ebuild lookup.
pub(crate) fn resume_entry(args: ResumeEntryArgs<'_>) -> GraphEntry {
    let ResumeEntryArgs {
        category,
        package,
        version,
        source,
        repos,
        binary_repo,
    } = args;
    let repo_name = if source == CandidateSource::Binary {
        binary_repo.map(str::to_string).or_else(|| {
            portage_repo::list_candidates(repos, category, package)
                .ok()
                .and_then(|cs| {
                    cs.iter()
                        .filter(|c| c.version == version)
                        .max_by_key(|c| c.repo_priority)
                        .map(|c| c.repo_name.clone())
                })
        })
    } else {
        portage_repo::list_candidates(repos, category, package)
            .ok()
            .and_then(|cs| {
                cs.iter()
                    .filter(|c| c.version == version)
                    .max_by_key(|c| c.repo_priority)
                    .map(|c| c.repo_name.clone())
            })
    };
    GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: category.to_string(),
        package: package.to_string(),
        outcome: PretendOutcome::New {
            version: version.to_string(),
        },
        blockers: Vec::new(),
        slot: None,
        sub_slot: None,
        repo_name,
        oldbest: Vec::new(),
        use_flags_display: Vec::new(),
        use_expand_display: Vec::new(),
        use_expand_display_p: Vec::new(),
        keyword_mask: None,
        new_slot: false,
        interactive: false,
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: Vec::new(),
        required_by: Vec::new(),
        source,
        provenance: Default::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: false,
        build_id: None,
        build_time: None,
        deps: Vec::new(),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    }
}

/// The removals of a plan, as the diagnostic record `--resume` compares with
/// its own computation. Nothing replays it.
pub(crate) fn planned_removals(entries: &[GraphEntry]) -> Vec<crate::mtimedb::PlannedRemoval> {
    let merge_version = |e: &GraphEntry| match &e.outcome {
        PretendOutcome::New { version } | PretendOutcome::Reinstall { version, .. } => {
            version.clone()
        }
        PretendOutcome::Upgrade { to, .. } | PretendOutcome::Downgrade { to, .. } => to.clone(),
        _ => String::new(),
    };
    let mut planned = Vec::new();
    for removed in entries {
        let PretendOutcome::Uninstall { version } = &removed.outcome else {
            continue;
        };
        let cpv = format!("{}/{}-{version}", removed.category, removed.package);
        // The row that ordered the removal: a blocker of a merging package
        // names the installed package it removes; one of an installed package
        // names that package itself.
        let ordering = entries
            .iter()
            .chain(std::iter::once(removed))
            .find_map(|e| {
                e.blockers.iter().find_map(|b| match &b.satisfied_by {
                    Some(portage_repo::BlockerSatisfiedBy::Uninstall { cpv: c, .. })
                        if *c == cpv =>
                    {
                        Some((e, b))
                    }
                    _ => None,
                })
            });
        let (reason, by, by_version) = match ordering {
            Some((owner, b))
                if b.matched_category == removed.category
                    && b.matched_package == removed.package
                    && (owner.category.as_str(), owner.package.as_str())
                        != (removed.category.as_str(), removed.package.as_str()) =>
            {
                (
                    "blocker",
                    format!("{}/{}", owner.category, owner.package),
                    merge_version(owner),
                )
            }
            Some((_, b)) => (
                "blocker",
                format!("{}/{}", b.matched_category, b.matched_package),
                b.matched_version.clone(),
            ),
            None => {
                let anchor = removed.required_by.first();
                let by = anchor.map(|(c, p)| format!("{c}/{p}")).unwrap_or_default();
                let by_version = anchor
                    .and_then(|(c, p)| {
                        entries
                            .iter()
                            .find(|e| e.category == *c && e.package == *p)
                            .map(merge_version)
                    })
                    .unwrap_or_default();
                ("orphan", by, by_version)
            }
        };
        planned.push(crate::mtimedb::PlannedRemoval {
            cpv,
            reason: reason.to_string(),
            by,
            by_version,
        });
    }
    planned
}

/// The notice for a resume whose recomputed removals differ from the ones the
/// original plan recorded: what the plan removed that this run no longer does,
/// and what this run removes that the plan did not. Empty when they agree, and
/// when the file has no record (`None`; an empty list is a record). A planned
/// removal that is already done is not reported.
pub(crate) fn planned_removals_notice(
    root: &Path,
    planned: &crate::mtimedb::PlannedRemovals,
    now: &[portage_repo::RemovalCause],
) -> Vec<String> {
    let Some(planned) = planned else {
        return Vec::new();
    };
    // A package that is already gone was removed by an earlier run: no news.
    let installed = |cpv: &str| {
        portage_repo::split_cpv(cpv).is_some_and(|(c, p, v)| {
            portage_repo::installed_candidates(root, &c, &p)
                .iter()
                .any(|(iv, _, _)| *iv == v)
        })
    };
    let mut lines = Vec::new();
    for old in planned {
        if installed(&old.cpv) && !now.iter().any(|n| n.cpv == old.cpv) {
            lines.push(format!(
                "*** The original plan removed {}, now not because {}.",
                old.cpv,
                old.gone_cause()
            ));
        }
    }
    for new in now {
        if !planned.iter().any(|o| o.cpv == new.cpv) {
            let record = crate::mtimedb::PlannedRemoval {
                cpv: new.cpv.clone(),
                reason: if new.orphan { "orphan" } else { "blocker" }.to_string(),
                by: new.by.clone(),
                by_version: new.by_version.clone(),
            };
            lines.push(format!(
                "*** Now also removing {} ({}), which was not in the original plan.",
                new.cpv,
                record.cause()
            ));
        }
    }
    lines
}

/// Puts each blocker removal right after the last merge row it has to
/// follow (its `required_by` names those rows by package), or at the end when
/// none of them is in the list.
pub(crate) fn place_removals(entries: &mut Vec<GraphEntry>, removals: Vec<GraphEntry>) {
    for removal in removals {
        let after = entries.iter().rposition(|e| {
            removal
                .required_by
                .iter()
                .any(|(c, p)| *c == e.category && *p == e.package)
        });
        match after {
            Some(i) => entries.insert(i + 1, removal),
            None => entries.push(removal),
        }
    }
}

/// Portage's `PORTAGE_LOG_FILE` resolution: `${T}/build.log` (`${T}` gains
/// the `.gz` suffix under `compress-build-logs`). Takes the resolved
/// `FEATURES` when the caller resolved a config, else the raw process env.
/// Also used by the binary-merge digest-failure path.
pub(crate) fn resolved_features(options: &ebuild_merge::MergeOptions) -> String {
    if options.features.is_empty() {
        std::env::var("FEATURES").unwrap_or_default()
    } else {
        options.features.clone()
    }
}

/// The runtime atoms of `entry` that neither an installed copy nor another
/// row of `rows` can serve. `||` groups and blockers are left out: a
/// partly met group is not a reason to drop a row.
fn unserved_runtime_atoms(
    args: &DropUnservedArgs<'_>,
    rows: &[crate::mtimedb::ResumeCpv],
    row: &crate::mtimedb::ResumeCpv,
) -> Vec<String> {
    let (_, category, package, version) = row;
    let Some(candidate) = portage_repo::list_candidates(args.repos, category, package)
        .ok()
        .and_then(|cs| cs.iter().find(|c| c.version == *version).cloned())
    else {
        return Vec::new();
    };
    let pf = format!("{package}-{version}");
    let Ok(metadata) = portage_repo::repo_aux_metadata(&candidate.repo_location, category, &pf)
    else {
        return Vec::new();
    };
    let use_flags: HashSet<String> = portage_repo::candidate_use_flags_display(
        args.repos,
        args.config,
        category,
        package,
        version,
    )
    .into_iter()
    .filter_map(|(flag, on)| on.then_some(flag))
    .collect();
    let tokens: Vec<String> = metadata
        .get("RDEPEND")
        .map(|d| d.split_whitespace().map(String::from).collect())
        .unwrap_or_default();
    let Ok(reduced) = portage_use_reduce::use_reduce_structured(
        &tokens,
        &use_flags,
        portage_use_reduce::MatchMode::Normal,
    ) else {
        return Vec::new();
    };
    let mut unserved = Vec::new();
    let mut skip_depth = 0usize;
    let mut any_of_next = false;
    for token in reduced {
        match token.as_str() {
            "||" => any_of_next = true,
            "(" => {
                if skip_depth > 0 || any_of_next {
                    skip_depth += 1;
                }
                any_of_next = false;
            }
            ")" => skip_depth = skip_depth.saturating_sub(1),
            _ if skip_depth > 0 => {}
            t => {
                let Some(atom) = portage_repo::parse_dep_atom(t, "resume skipfirst") else {
                    continue;
                };
                if atom.blocker != portage_dep::Blocker::None
                    || rows
                        .iter()
                        .any(|(_, c, p, _)| *c == atom.category && *p == atom.package)
                {
                    continue;
                }
                let evaluated = portage_dep::evaluate_atom_conditionals(t, &use_flags)
                    .unwrap_or_else(|| t.to_string());
                if portage_repo::best_installed_match(args.root, &evaluated, Some(t), &|| {
                    args.config.iuse_effective.clone()
                })
                .is_none()
                {
                    unserved.push(t.to_string());
                }
            }
        }
    }
    unserved
}

/// Inputs of [`drop_unserved_rows`].
pub(crate) struct DropUnservedArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) repos: &'a [portage_repo::RepoConfig],
    pub(crate) config: &'a portage_profile::Config,
}

/// After `--skipfirst`, removes every source row of `mergelist` whose runtime
/// dependency is neither installed nor listed later, repeating until the list
/// is stable, and prints Portage's "dropped due to" notice for them.
// Portage: _emerge/actions.py, action_build (dropped_tasks); depgraph.py, _resume_depgraph
pub(crate) fn drop_unserved_rows(
    args: &DropUnservedArgs<'_>,
    mergelist: &mut Vec<crate::mtimedb::ResumeCpv>,
) {
    let mut dropped: Vec<(String, Vec<String>)> = Vec::new();
    loop {
        let found = mergelist.iter().find_map(|row| {
            if row.0 != crate::mtimedb::ResumeEntryKind::Ebuild {
                return None;
            }
            let atoms = unserved_runtime_atoms(args, mergelist, row);
            (!atoms.is_empty()).then(|| (row.clone(), atoms))
        });
        let Some((row, mut atoms)) = found else {
            break;
        };
        mergelist.retain(|r| *r != row);
        atoms.sort();
        atoms.dedup();
        dropped.push((format!("{}/{}-{}", row.1, row.2, row.3), atoms));
    }
    if dropped.is_empty() {
        return;
    }
    eprintln!("!!! One or more packages have been dropped due to");
    eprintln!("!!! masking or unsatisfied dependencies:\n");
    for (cpv, atoms) in dropped {
        eprintln!("  {cpv} requires {}", atoms.join(", "));
    }
    eprintln!();
}
