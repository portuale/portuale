//! Record one installed version for the changed-deps report.

use crate::resolve::pass::*;

/// The values [`changed_deps_report_entry`] reads from its caller.
pub(crate) struct ChangedDepsReportArgs<'a> {
    pub(crate) root: &'a Path,
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) with_bdeps: bool,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    pub(crate) version: &'a str,
}

/// The report line for one installed version the run reaches: its
/// dependencies differ from the ones of the visible ebuild of that version in
/// the repository it came from. Every solver builds its report from this.
// Portage: depgraph.py, _changed_deps_report
pub(crate) fn changed_deps_report_entry(
    args: ChangedDepsReportArgs<'_>,
) -> Option<ChangedDepsReportEntry> {
    let ChangedDepsReportArgs {
        root,
        gate,
        config,
        with_bdeps,
        category,
        package,
        version,
    } = args;
    if !deps_changed(DepsChangedArgs {
        root,
        category,
        package,
        version,
        with_bdeps,
        gate,
    }) {
        return None;
    }
    let repo = read_vdb_string(root, category, package, version, "repository");
    let candidates = gate.repo_candidates(category, package).ok()?;
    candidates.iter().find(|c| {
        c.version == version && c.repo_name == repo && is_visible(c, category, package, config)
    })?;
    Some(ChangedDepsReportEntry {
        category: category.to_string(),
        package: package.to_string(),
        version: version.to_string(),
        repo_name: repo,
    })
}

/// Record one installed version for the changed-deps report.
pub(crate) fn record_changed_deps_report(
    ctx: &ResolveCtx<'_>,
    outcome: &PretendOutcome,
    key: &(String, String),
    state: &mut PassState,
) {
    if ctx.changed_deps_report && !ctx.changed_deps {
        let (PretendOutcome::AlreadyInstalled { version }
        | PretendOutcome::Reinstall { version, .. }) = outcome
        else {
            return;
        };
        let dedup_key = (key.0.clone(), key.1.clone(), version.clone());
        if state.changed_deps_report_seen.insert(dedup_key)
            && let Some(entry) = changed_deps_report_entry(ChangedDepsReportArgs {
                root: ctx.root,
                gate: ctx.gate(),
                config: ctx.config,
                with_bdeps: ctx.with_bdeps,
                category: &key.0,
                package: &key.1,
                version,
            })
        {
            state.changed_deps_report_entries.push(entry);
        }
    }
}
