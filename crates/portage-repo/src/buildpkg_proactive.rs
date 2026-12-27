//! `FEATURES="buildpkg-proactive"`: an installed instance whose ebuild would
//! get a binary package, but which has no usable binary package, is rebuilt.

use crate::*;

/// The `FEATURES`/`--buildpkg-exclude` inputs of Portage's `binpkg_wanted`,
/// present on a request only when `buildpkg-proactive` is enabled.
#[derive(Debug, Clone, Default)]
pub struct BuildpkgProactive {
    /// `--buildpkg` or `FEATURES=buildpkg`.
    pub buildpkg: bool,
    /// `FEATURES=buildsyspkg`: wanted for `@system` members when `buildpkg` is off.
    pub buildsyspkg: bool,
    /// `FEATURES=buildpkg-live` (default on): live ebuilds are wanted too.
    pub buildpkg_live: bool,
    /// `--buildpkg-exclude` atoms.
    pub exclude: Vec<String>,
}

/// Arguments of [`proactive_rebuild_wanted`].
pub(crate) struct ProactiveRebuildArgs<'a> {
    pub(crate) rule: &'a BuildpkgProactive,
    pub(crate) root: &'a Path,
    pub(crate) config: &'a portage_profile::Config,
    pub(crate) gate: CategoryGate<'a>,
    pub(crate) local_binpkg: &'a BinaryIndex,
    pub(crate) category: &'a str,
    pub(crate) package: &'a str,
    /// The installed version whose instance is being weighed.
    pub(crate) version: &'a str,
    pub(crate) newuse: bool,
    pub(crate) changed_use: bool,
    pub(crate) respect_use: bool,
    pub(crate) respect_user_patches: bool,
    pub(crate) changed_deps_active: bool,
    pub(crate) with_bdeps: bool,
    pub(crate) getbinpkg: bool,
}

/// Whether Portage would build a binary package for this ebuild.
// Portage: Package.py, binpkg_wanted and syspkg_wanted
fn binpkg_wanted(
    rule: &BuildpkgProactive,
    ebuild: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> bool {
    let candidate_str = ebuild.match_str(category, package);
    if rule
        .exclude
        .iter()
        .any(|atom| matches_cli_option_atom(atom, &candidate_str))
    {
        return false;
    }
    if !rule.buildpkg_live && is_live(ebuild, category, package, config) {
        return false;
    }
    rule.buildpkg
        || (rule.buildsyspkg
            && config.system_packages.iter().any(|atom| {
                portage_dep::match_from_list(
                    atom.trim_start_matches('*'),
                    &[candidate_str.as_str()],
                )
                .is_some_and(|m| !m.is_empty())
            }))
}

/// Whether the ebuild's `PROPERTIES`, reduced with its USE, has `live`.
fn is_live(
    ebuild: &Candidate,
    category: &str,
    package: &str,
    config: &portage_profile::Config,
) -> bool {
    if ebuild.properties.trim().is_empty() {
        return false;
    }
    let use_flags = candidate_iuse_and_use(ebuild, category, package, config)
        .map(|(_, use_flags)| (*use_flags).clone())
        .unwrap_or_default();
    let tokens: Vec<String> = ebuild
        .properties
        .split_whitespace()
        .map(String::from)
        .collect();
    portage_use_reduce::use_reduce_flat(&tokens, &use_flags, portage_use_reduce::MatchMode::Normal)
        .map(|flat| flat.iter().any(|t| t == "live"))
        .unwrap_or(false)
}

/// Whether the installed instance at `version` must be rejected so the ebuild
/// is rebuilt: the ebuild is visible and wanted as a binary package, and no
/// binary package of that exact version is visible, matches the ebuild's USE,
/// has unchanged deps and carries the local user-patch digest.
///
/// Binary packages are listed from `$PKGDIR` (and the binhosts with
/// `--getbinpkg`) whether or not `--usepkg` is given.
// Portage: depgraph.py, _wrapped_select_pkg_highest_available_imp (buildpkg-proactive)
pub(crate) fn proactive_rebuild_wanted(args: ProactiveRebuildArgs<'_>) -> bool {
    let ProactiveRebuildArgs {
        rule,
        root,
        config,
        gate,
        local_binpkg,
        category,
        package,
        version,
        newuse,
        changed_use,
        respect_use,
        respect_user_patches,
        changed_deps_active,
        with_bdeps,
        getbinpkg,
    } = args;
    let Ok(tree) = gate.repo_candidates(category, package) else {
        return false;
    };
    let Some(ebuild) = tree
        .iter()
        .filter(|c| {
            c.source == CandidateSource::Ebuild
                && c.version == version
                && is_visible(c, category, package, config)
        })
        .max_by_key(|c| c.repo_priority)
    else {
        return false;
    };
    if !binpkg_wanted(rule, ebuild, category, package, config) {
        return false;
    }
    let mut binaries = list_binary_candidates(local_binpkg, category, package);
    if getbinpkg {
        binaries.extend(list_remote_binary_candidates(
            &config.binrepos,
            root,
            local_binpkg,
            category,
            package,
        ));
    }
    !binaries.iter().any(|binary| {
        binary.version == version
            && is_visible(binary, category, package, config)
            && binpkg_respect_use_ok(BinpkgRespectUseOkArgs {
                asked_use: &[],
                candidate: binary,
                ebuild_at_version: Some(ebuild),
                category,
                package,
                config,
                newuse,
                changed_use,
                respect_use,
            })
            && !(changed_deps_active
                && binary_deps_changed(BinaryDepsChangedArgs {
                    root,
                    candidate: binary,
                    category,
                    package,
                    with_bdeps,
                    gate,
                }))
            && !(respect_user_patches && !binary_user_patches_ok(binary, category, package, config))
    })
}
