//! The `[uninstall]` rows of a merge plan: an installed package that a
//! blocker or the plan's end state removes, unmerged at its place in the
//! merge list.

use crate::ebuild_merge;
use portage_repo::{BlockerConflict, BlockerSatisfiedBy, GraphEntry, PretendOutcome};
use std::collections::BTreeMap;
use std::path::Path;

/// Whether `entry` is an `[uninstall]` row.
pub(crate) fn is_uninstall(entry: &GraphEntry) -> bool {
    matches!(entry.outcome, PretendOutcome::Uninstall { .. })
}

/// Whether an `[uninstall]` row must stay undone because a package it is
/// ordered after (its blocker owner, or the package replacing what kept an
/// orphan) failed or was dropped: that package's old version is still
/// installed and may still need the one this row removes.
pub(crate) fn uninstall_waits_on_gone(
    entry: &GraphEntry,
    gone: impl Fn(&(String, String)) -> bool,
) -> bool {
    is_uninstall(entry) && entry.required_by.iter().any(gone)
}

/// The blocker of `entry` whose planned resolution `--keep-going` lost: the
/// package replacing the blocked version failed, or the removal of the blocked
/// package is skipped. `entry` must then not merge.
pub(crate) fn blocker_left_standing<'a>(
    entry: &'a GraphEntry,
    entries: &[GraphEntry],
    gone: impl Fn(&(String, String)) -> bool,
) -> Option<&'a BlockerConflict> {
    entry.blockers.iter().find(|b| match &b.satisfied_by {
        Some(BlockerSatisfiedBy::Replacement { cp, .. }) => gone(cp),
        Some(BlockerSatisfiedBy::Uninstall { cpv, .. }) => entries.iter().any(|row| {
            matches!(&row.outcome, PretendOutcome::Uninstall { version }
                if *cpv == format!("{}/{}-{version}", row.category, row.package))
                && uninstall_waits_on_gone(row, &gone)
        }),
        None => false,
    })
}

/// The installed package `blocker` matched, as `category/package-version`.
pub(crate) fn blocked_cpv(blocker: &BlockerConflict) -> String {
    format!(
        "{}/{}-{}",
        blocker.matched_category, blocker.matched_package, blocker.matched_version
    )
}

/// Arguments of [`run_uninstall_entry`].
pub(crate) struct RunUninstallEntryArgs<'a> {
    pub(crate) entry: &'a GraphEntry,
    pub(crate) root: &'a Path,
    pub(crate) portage_tmpdir: &'a Path,
    pub(crate) options: &'a ebuild_merge::MergeOptions,
}

/// Unmerges the installed version an `[uninstall]` row names: `pkg_prerm`,
/// its files, `pkg_postrm`, then its VDB entry. A row whose package is
/// already gone does nothing. The world file is left alone. Any other row
/// is a no-op.
///
/// # Errors
///
/// The unmerge's own error.
// Portage: _emerge/PackageUninstall.py, _start
pub(crate) fn run_uninstall_entry(args: RunUninstallEntryArgs<'_>) -> Result<(), String> {
    let RunUninstallEntryArgs {
        entry,
        root,
        portage_tmpdir,
        options,
    } = args;
    let PretendOutcome::Uninstall { version } = &entry.outcome else {
        return Ok(());
    };
    let category = entry.category.as_str();
    let package = entry.package.as_str();
    let pf = format!("{package}-{version}");
    let key = portage_vdb::EntryKey::new(category, &pf);
    if !portage_vdb::for_root(root)
        .has_entry(&key)
        .map_err(|e| format!("{category}/{pf}: {e}"))?
    {
        return Ok(());
    }
    println!(">>> Unmerging {category}/{pf}...");
    let features = super::resolved_features(options);
    let mut options = options.clone();
    options.log_file = Some(super::build_log_path(
        portage_tmpdir,
        category,
        package,
        version,
        &features,
    ));
    let scratch = portage_tmpdir.join("portage").join("_unmerge_src");
    // Hold the signal watcher off until the files and the VDB entry are both gone.
    let section = crate::ebuild_phases::merge_critical_section();
    let removed = ebuild_merge::unmerge_one_installed(ebuild_merge::UnmergeOneInstalledArgs {
        root,
        category,
        package,
        pf: &pf,
        also_keep: &[],
        scratch_dir: &scratch,
        portage_tmpdir,
        options: &options,
        backup: None,
        is_replacement: false,
        replaced_by_version: None,
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
        deferred_delete: None,
    });
    drop(section);
    removed?;
    // The removed package's `pkg_prerm`/`pkg_postrm` elog output reaches the
    // modules, as for `emerge -C`.
    let t_dir = crate::ebuild_phases::unmerge_build_prefix(portage_tmpdir)
        .join(category)
        .join(&pf)
        .join("temp");
    crate::elog::process_batch(crate::elog::ProcessBatchArgs {
        logdir: &crate::elog::logdir(root),
        root_display: &root.display().to_string(),
        items: &[crate::elog::ElogTarget::new(
            format!("{category}/{pf}"),
            t_dir,
            Some(crate::emerge_build::entry_cpv_slot(entry, version)),
        )],
        phases: Some(&["prerm", "postrm"]),
        split_elog: features.split_whitespace().any(|t| t == "split-elog"),
    });
    Ok(())
}
