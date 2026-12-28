//! `--buildpkgonly` execution, without `--pretend`: builds a binary
//! package for every entry the pretend gate proved safe to build.
//! Reuses `ebuild_package::run_package`; `locate_candidate` re-derives
//! the winning candidate's repo via `portage_repo::list_candidates`.

use crate::ebuild_merge;

mod buildpkgonly;
mod cgroup;
mod emerge_log;
mod entry_env;
mod failure;
mod fetchonly;
mod installed_bridge;
mod logs;
mod merge_wait;
mod pretend_pass;
mod resume;
mod resume_binpkgs;
mod scheduler;
mod source_merge;
mod stale_heal;
mod status;
mod uninstall;

#[cfg(test)]
mod tests;

pub use buildpkgonly::*;
pub(crate) use cgroup::*;
pub(crate) use emerge_log::*;
pub(crate) use entry_env::*;
pub(crate) use failure::*;
pub use fetchonly::*;
pub(crate) use logs::*;
pub(crate) use merge_wait::*;
pub(crate) use pretend_pass::*;
pub(crate) use resume::*;
pub(crate) use resume_binpkgs::*;
pub(crate) use scheduler::*;
pub use source_merge::*;
pub(crate) use status::*;
pub(crate) use uninstall::*;

use crate::ebuild_package::{self, PackageOptions};

use crate::ebuild_phases;

use portage_repo::{Candidate, CandidateSource, GraphEntry, PretendOutcome, RepoConfig};

use std::path::{Path, PathBuf};

/// The version this entry would actually build at, or `None` for an
/// outcome `--buildpkgonly` never builds anything for.
pub(crate) fn entry_version(entry: &GraphEntry) -> Option<&str> {
    match &entry.outcome {
        PretendOutcome::New { version } => Some(version),
        PretendOutcome::Upgrade { to, .. } => Some(to),
        PretendOutcome::Downgrade { to, .. } => Some(to),
        PretendOutcome::Reinstall { version, .. } => Some(version),
        // A removal builds nothing.
        PretendOutcome::AlreadyInstalled { .. }
        | PretendOutcome::NoVisibleCandidate
        | PretendOutcome::Uninstall { .. } => None,
    }
}

/// Re-finds the winning candidate for `category/package` at exactly
/// `version`. When more than one repo carries it, prefers the
/// highest-priority repo, the same tie-break resolving uses.
pub(crate) fn locate_candidate(
    repos: &[RepoConfig],
    category: &str,
    package: &str,
    version: &str,
) -> Option<Candidate> {
    let candidates = portage_repo::list_candidates(repos, category, package).ok()?;
    candidates
        .iter()
        .filter(|c| c.version == version)
        .max_by_key(|c| c.repo_priority)
        .cloned()
}

/// Portage's `<repo>/<category>/<package>/<package>-<version>.ebuild`
/// path convention.
pub(crate) fn ebuild_path(
    candidate: &Candidate,
    category: &str,
    package: &str,
    version: &str,
) -> PathBuf {
    candidate
        .repo_location
        .join(category)
        .join(package)
        .join(format!("{package}-{version}.ebuild"))
}

/// Arguments of [`verify_source_manifests`].
pub(crate) struct VerifySourceManifestsArgs<'a> {
    pub(crate) entries: &'a [GraphEntry],
    pub(crate) repos: &'a [RepoConfig],
    pub(crate) options: &'a ebuild_merge::MergeOptions,
}

/// GLEP 74 tree verification for every source entry in the plan, run
/// before the first merge so a bad Manifest stops the run with nothing
/// installed. Thin repositories, entries with `digest` in `FEATURES`,
/// and unlisted package-directory files are left to the build's own
/// check.
pub(crate) fn verify_source_manifests(args: VerifySourceManifestsArgs<'_>) -> Result<(), String> {
    let mut errors = Vec::new();
    for entry in args.entries {
        if entry.source != CandidateSource::Ebuild {
            continue;
        }
        let Some(version) = entry_version(entry) else {
            continue;
        };
        let Some(candidate) =
            locate_candidate(args.repos, &entry.category, &entry.package, version)
        else {
            continue;
        };
        let path = ebuild_path(&candidate, &entry.category, &entry.package, version);
        let build_env = entry_build_env(args.options, entry, args.repos);
        if crate::manifest_check::features_has_digest(entry_features(&build_env, args.options)) {
            continue;
        }
        let Some(pkg_dir) = path.parent() else {
            continue;
        };
        if let Err(tree) =
            crate::manifest_check::check_tree_digests(pkg_dir, &pkg_dir.join("Manifest"))
        {
            let cp = format!("{}/{}-{version}", entry.category, entry.package);
            errors.extend(
                tree.into_iter()
                    .filter(|error| {
                        !matches!(
                            error,
                            crate::manifest_check::TreeDigestError::Unlisted { .. }
                        )
                    })
                    .map(|error| format!("{cp}: {error}")),
            );
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

/// A merge-list entry's match string, `cat/pkg-version:slot/sub-slot`
/// (no `::repo`), or `None` when it resolves to no version.
pub(crate) fn entry_match_string(entry: &GraphEntry) -> Option<String> {
    let version = entry_version(entry)?;
    let slot = entry.slot.as_deref().unwrap_or("0");
    let sub_slot = entry.sub_slot.as_deref().unwrap_or(slot);
    // match-str-ok: merge-list entry (Option slot, no repo), not a Candidate
    Some(format!(
        "{}/{}-{version}:{slot}/{sub_slot}",
        entry.category, entry.package
    ))
}

/// Whether `entry`'s resolved cpv (+ slot) matches any of `atoms`.
// Portage: InternalPackageSet.py, findAtomForPackage
pub(crate) fn entry_matches_any(entry: &GraphEntry, atoms: &[String]) -> bool {
    if atoms.is_empty() {
        return false;
    }
    let Some(cpv_slot) = entry_match_string(entry) else {
        return false;
    };
    atoms.iter().any(|atom| {
        portage_dep::match_from_list(atom, &[cpv_slot.as_str()]).is_some_and(|m| !m.is_empty())
    })
}

/// Whether this candidate wants a binpkg: excluded atoms always win;
/// otherwise a `PROPERTIES=live` build is skipped unless `buildpkg_live`.
// Portage: Package.py, binpkg_wanted
fn entry_is_live(candidate: &Candidate, entry: &GraphEntry) -> bool {
    if candidate.properties.trim().is_empty() {
        return false;
    }
    let use_flags: std::collections::HashSet<String> = entry
        .use_flags_display
        .iter()
        .filter(|(_, on)| *on)
        .map(|(f, _)| f.clone())
        .collect();
    let tokens: Vec<String> = candidate
        .properties
        .split_whitespace()
        .map(String::from)
        .collect();
    portage_use_reduce::use_reduce_flat(&tokens, &use_flags, portage_use_reduce::MatchMode::Normal)
        .map(|flat| flat.iter().any(|t| t == "live"))
        .unwrap_or(false)
}

/// Whether this entry wants a binpkg: `--buildpkg-exclude` always wins;
/// otherwise a `PROPERTIES=live` build needs `buildpkg_live`. An
/// unlocatable candidate falls through to `true`; the build path reports
/// the missing ebuild itself.
// Portage: Package.py, binpkg_wanted
pub(crate) fn entry_buildpkg_wanted(
    entry: &GraphEntry,
    repos: &[RepoConfig],
    buildpkg_exclude: &[String],
    buildpkg_live: bool,
) -> bool {
    if entry.cycle_use_changes.is_some() {
        // Its USE configuration was not requested by anyone.
        return false;
    }
    if entry_matches_any(entry, buildpkg_exclude) {
        return false;
    }
    if buildpkg_live {
        return true;
    }
    let Some(version) = entry_version(entry) else {
        return true;
    };
    match locate_candidate(repos, &entry.category, &entry.package, version) {
        Some(candidate) => !entry_is_live(&candidate, entry),
        None => true,
    }
}
