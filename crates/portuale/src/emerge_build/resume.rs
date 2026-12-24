//! `--resume` entries and their repositories.

use crate::emerge_build::*;
use std::collections::{HashMap, HashSet};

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

/// Inputs of [`revalidate_rows`] and [`rows_broken_by_removals`].
pub(crate) struct RevalidateArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) repos: &'a [portage_repo::RepoConfig],
    pub(crate) config: &'a portage_profile::Config,
    /// The local binary pool, for the rows that resume as binary packages.
    pub(crate) binary_index: &'a portage_repo::BinaryIndex,
    /// The saved build of each binary row that has one.
    pub(crate) saved_binpkgs: &'a SavedBinpkgs,
    /// `--nodeps`: a row is only checked for being available and visible.
    pub(crate) nodeps: bool,
    /// Rows whose build order or USE is reduced on purpose; their
    /// dependencies are not checked.
    pub(crate) boot: &'a crate::mtimedb::BootMarks,
    pub(crate) cycle_break: &'a crate::mtimedb::CycleBreakMarks,
}

/// The tree (or binary) candidate of one saved row.
fn row_candidate(
    args: &RevalidateArgs<'_>,
    row: &crate::mtimedb::ResumeCpv,
) -> Option<portage_repo::Candidate> {
    let (kind, category, package, version) = row;
    if *kind == crate::mtimedb::ResumeEntryKind::Binary
        && let Some(found) = args
            .saved_binpkgs
            .get(&format!("{category}/{package}-{version}"))
    {
        return found.found.as_ref().map(|f| f.candidate.clone());
    }
    let candidates = match kind {
        crate::mtimedb::ResumeEntryKind::Binary => std::sync::Arc::new(
            portage_repo::list_binary_candidates(args.binary_index, category, package),
        ),
        crate::mtimedb::ResumeEntryKind::Ebuild => {
            portage_repo::list_candidates(args.repos, category, package).unwrap_or_default()
        }
    };
    candidates
        .iter()
        .filter(|c| c.version == *version)
        .max_by_key(|c| c.repo_priority)
        .cloned()
}

/// Whether the row saved a binary build that is gone or has changed.
fn saved_build_lost(args: &RevalidateArgs<'_>, row: &crate::mtimedb::ResumeCpv) -> bool {
    row.0 == crate::mtimedb::ResumeEntryKind::Binary
        && args
            .saved_binpkgs
            .get(&format!("{}/{}-{}", row.1, row.2, row.3))
            .is_some_and(|saved| saved.found.is_none())
}

/// Whether the row itself can no longer be merged: its ebuild left the tree,
/// the configuration now masks it, or its saved binary build is lost. A binary
/// row saved without a build identity whose package is not in the local pool
/// is kept: it may still be fetched.
fn row_unavailable(args: &RevalidateArgs<'_>, row: &crate::mtimedb::ResumeCpv) -> bool {
    if saved_build_lost(args, row) {
        return true;
    }
    match row_candidate(args, row) {
        Some(candidate) => !portage_repo::is_visible(&candidate, &row.1, &row.2, args.config),
        None => row.0 == crate::mtimedb::ResumeEntryKind::Ebuild,
    }
}

/// One dependency of a row, with its `||` structure kept.
enum Need {
    Atom(String),
    All(Vec<Need>),
    Any(Vec<Need>),
}

fn parse_needs<'a>(tokens: &mut impl Iterator<Item = &'a str>) -> Vec<Need> {
    let mut needs = Vec::new();
    while let Some(token) = tokens.next() {
        match token {
            ")" => break,
            "(" => needs.push(Need::All(parse_needs(tokens))),
            "||" => {
                // The token after `||` is its opening parenthesis.
                tokens.next();
                needs.push(Need::Any(parse_needs(tokens)));
            }
            atom => needs.push(Need::Atom(atom.to_string())),
        }
    }
    needs
}

/// The atoms of `need` that `served` rejects. An any-of group is met by one
/// met alternative.
fn unmet(need: &Need, served: &dyn Fn(&str) -> bool) -> Vec<String> {
    match need {
        Need::Atom(atom) if served(atom) => Vec::new(),
        Need::Atom(atom) => vec![atom.clone()],
        Need::All(needs) => needs.iter().flat_map(|n| unmet(n, served)).collect(),
        Need::Any(needs) => {
            let missing: Vec<Vec<String>> = needs.iter().map(|n| unmet(n, served)).collect();
            if missing.is_empty() || missing.iter().any(Vec::is_empty) {
                Vec::new()
            } else {
                missing.concat()
            }
        }
    }
}

/// `category/package` -> the `cpv` and match string of each row of it.
type RowIndex = HashMap<(String, String), Vec<(String, String)>>;

fn row_index(args: &RevalidateArgs<'_>, rows: &[crate::mtimedb::ResumeCpv]) -> RowIndex {
    let mut index = RowIndex::new();
    for row in rows {
        if let Some(candidate) = row_candidate(args, row) {
            index
                .entry((row.1.clone(), row.2.clone()))
                .or_default()
                .push((
                    format!("{}/{}-{}", row.1, row.2, row.3),
                    candidate.match_str(&row.1, &row.2),
                ));
        }
    }
    index
}

/// The dependency atoms of `row` that neither a package of `rows` nor an
/// installed package outside `removed` can serve. Blockers are left out.
/// A source row is checked for all its dependency keys, a binary row for the
/// ones it needs at run time.
fn unserved_atoms(
    args: &RevalidateArgs<'_>,
    rows: &RowIndex,
    row: &crate::mtimedb::ResumeCpv,
    removed: &HashSet<String>,
) -> Vec<String> {
    let cpv = format!("{}/{}-{}", row.1, row.2, row.3);
    if args.boot.contains_key(&cpv) || args.cycle_break.iter().any(|r| r.package == cpv) {
        return Vec::new();
    }
    let Some(candidate) = row_candidate(args, row) else {
        return Vec::new();
    };
    let (metadata, use_flags): (HashMap<String, String>, HashSet<String>) = if let Some(baked) =
        &candidate.binary_use
    {
        (candidate.binary_deps.clone(), baked.clone())
    } else {
        let pf = format!("{}-{}", row.2, row.3);
        let Ok(metadata) = portage_repo::repo_aux_metadata(&candidate.repo_location, &row.1, &pf)
        else {
            return Vec::new();
        };
        // The full set: `elibc_*` and other hidden flags gate dependencies.
        let flags = portage_repo::candidate_effective_use_flags(
            args.repos,
            args.config,
            &row.1,
            &row.2,
            &row.3,
        )
        .into_iter()
        .collect();
        ((*metadata).clone(), flags)
    };
    let provided: Vec<&str> = args
        .config
        .package_provided
        .iter()
        .map(String::as_str)
        .collect();

    let source = row.0 == crate::mtimedb::ResumeEntryKind::Ebuild;
    let running_root = Path::new("/");
    let mut unserved = Vec::new();
    // The flag marks the keys installed on the running root.
    for (key, build_only, on_running_root) in [
        ("DEPEND", true, false),
        ("BDEPEND", true, true),
        ("RDEPEND", false, false),
        ("IDEPEND", false, true),
        ("PDEPEND", false, false),
    ] {
        if build_only && !source {
            continue;
        }
        let Some(raw) = metadata.get(key) else {
            continue;
        };
        let tokens: Vec<String> = raw.split_whitespace().map(String::from).collect();
        let Ok(reduced) = portage_use_reduce::use_reduce_structured(
            &tokens,
            &use_flags,
            portage_use_reduce::MatchMode::Normal,
        ) else {
            continue;
        };
        let served = |token: &str| -> bool {
            let Some(atom) = portage_repo::parse_dep_atom(token, "resume revalidation") else {
                return true;
            };
            if atom.blocker != portage_dep::Blocker::None || atom.category == "__const__" {
                return true;
            }
            let evaluated = portage_dep::evaluate_atom_conditionals(token, &use_flags)
                .unwrap_or_else(|| token.to_string());
            // Rows and `package.provided` carry no USE, so match without it.
            let bare = evaluated.split('[').next().unwrap_or(&evaluated);
            let listed = |refs: &[&str]| {
                portage_dep::match_from_list(bare, refs).is_some_and(|m| !m.is_empty())
            };
            let others: Vec<&str> = rows
                .get(&(atom.category.clone(), atom.package.clone()))
                .into_iter()
                .flatten()
                .filter(|(other, _)| *other != cpv)
                .map(|(_, match_str)| match_str.as_str())
                .collect();
            if listed(&others) || listed(&provided) {
                return true;
            }
            let installed_at = |root: &Path| {
                portage_repo::best_installed_match(root, &evaluated, Some(token), &|| {
                    args.config.iuse_effective.clone()
                })
                .is_some_and(|v| {
                    !removed.contains(&format!("{}/{}-{v}", atom.category, atom.package))
                })
            };
            installed_at(args.root) || (on_running_root && installed_at(running_root))
        };
        let needs = Need::All(parse_needs(&mut reduced.iter().map(String::as_str)));
        unserved.extend(unmet(&needs, &served));
    }
    unserved.sort();
    unserved.dedup();
    unserved
}

/// Removes every row of `mergelist` that can no longer be merged, or whose
/// dependencies neither the other rows nor the installed packages serve,
/// repeating until the list is stable, and prints the "dropped due to"
/// notice for them.
// Portage: depgraph.py, _resume_depgraph
pub(crate) fn revalidate_rows(
    args: &RevalidateArgs<'_>,
    mergelist: &mut Vec<crate::mtimedb::ResumeCpv>,
) {
    let mut dropped: Vec<(String, Vec<String>)> = Vec::new();
    let cpv = |row: &crate::mtimedb::ResumeCpv| format!("{}/{}-{}", row.1, row.2, row.3);
    mergelist.retain(|row| {
        let gone = row_unavailable(args, row);
        if gone && !dropped.iter().any(|(c, _)| *c == cpv(row)) {
            dropped.push((cpv(row), Vec::new()));
        }
        !gone
    });
    if !args.nodeps {
        loop {
            let index = row_index(args, mergelist);
            let found: Vec<(crate::mtimedb::ResumeCpv, Vec<String>)> = mergelist
                .iter()
                .filter_map(|row| {
                    let atoms = unserved_atoms(args, &index, row, &HashSet::new());
                    (!atoms.is_empty()).then(|| (row.clone(), atoms))
                })
                .collect();
            if found.is_empty() {
                break;
            }
            for (row, atoms) in found {
                mergelist.retain(|r| *r != row);
                if !dropped.iter().any(|(c, _)| *c == cpv(&row)) {
                    dropped.push((cpv(&row), atoms));
                }
            }
        }
    }
    if dropped.is_empty() {
        return;
    }
    eprintln!("!!! One or more packages have been dropped due to");
    eprintln!("!!! masking or unsatisfied dependencies:\n");
    for (cpv, atoms) in dropped {
        if let Some(saved) = args.saved_binpkgs.get(&cpv).filter(|s| s.found.is_none()) {
            let build = saved
                .build_id
                .map(|id| format!(" (BUILD_ID {id})"))
                .unwrap_or_default();
            eprintln!(
                "  {cpv}: the saved binary package{build} is gone or no longer matches its index record"
            );
        } else if atoms.is_empty() {
            eprintln!("  {cpv} is masked or unavailable");
        } else {
            eprintln!("  {cpv} requires {}", atoms.join(", "));
        }
    }
    eprintln!();
}

/// One line per source row whose `REQUIRED_USE` the configured USE no longer
/// satisfies.
// Portage: depgraph.py, _add_pkg
pub(crate) fn rows_breaking_required_use(
    args: &RevalidateArgs<'_>,
    mergelist: &[crate::mtimedb::ResumeCpv],
) -> Vec<String> {
    if args.nodeps {
        return Vec::new();
    }
    mergelist
        .iter()
        .filter_map(|row| {
            let cpv = format!("{}/{}-{}", row.1, row.2, row.3);
            if row.0 != crate::mtimedb::ResumeEntryKind::Ebuild
                || args.boot.contains_key(&cpv)
                || args.cycle_break.iter().any(|r| r.package == cpv)
            {
                return None;
            }
            let candidate = row_candidate(args, row)?;
            let pf = format!("{}-{}", row.2, row.3);
            let metadata =
                portage_repo::repo_aux_metadata(&candidate.repo_location, &row.1, &pf).ok()?;
            let required = metadata.get("REQUIRED_USE")?;
            let iuse: HashSet<String> = metadata
                .get("IUSE")
                .map(|i| {
                    i.split_whitespace()
                        .map(|t| t.trim_start_matches(['+', '-']).to_string())
                        .collect()
                })
                .unwrap_or_default();
            let enabled = portage_repo::candidate_effective_use_flags(
                args.repos,
                args.config,
                &row.1,
                &row.2,
                &row.3,
            )
            .into_iter()
            .collect();
            // A malformed expression is left for the build to report.
            portage_required_use::check_required_use(required, &enabled, &iuse)
                .is_ok_and(|met| !met)
                .then(|| {
                    format!(
                        "{cpv} no longer satisfies REQUIRED_USE: {}",
                        portage_required_use::human_readable(required)
                    )
                })
        })
        .collect()
}

/// One line per row that needs a package the removals of the plan take away.
pub(crate) fn rows_broken_by_removals(
    args: &RevalidateArgs<'_>,
    mergelist: &[crate::mtimedb::ResumeCpv],
    removed: &HashSet<String>,
) -> Vec<String> {
    if args.nodeps || removed.is_empty() {
        return Vec::new();
    }
    let index = row_index(args, mergelist);
    mergelist
        .iter()
        .filter_map(|row| {
            let atoms = unserved_atoms(args, &index, row, removed);
            (!atoms.is_empty()).then(|| {
                format!(
                    "{}/{}-{} requires {}, which the plan removes",
                    row.1,
                    row.2,
                    row.3,
                    atoms.join(", ")
                )
            })
        })
        .collect()
}
