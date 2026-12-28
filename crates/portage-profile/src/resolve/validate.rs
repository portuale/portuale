//! Portage `Settings.validate()` warning-only checks.

use crate::resolve::*;

/// Inputs of [`fold_validation_warnings`].
pub(crate) struct ValidateArgs<'a> {
    pub(crate) config: &'a Config,
    pub(crate) chain: &'a [PathBuf],
    pub(crate) config_root: &'a Path,
    pub(crate) all_repos: &'a [(String, PathBuf)],
    pub(crate) warnings: &'a mut Vec<ProfileWarning>,
}

/// `BINPKG_FORMAT` values Portage accepts (`portage.const.py:297`).
const BINPKG_FORMATS: &[&str] = &["xpak", "gpkg"];
/// Keys of Portage's `_compressors` table (`compression_probe.py`).
const BINPKG_COMPRESSORS: &[&str] = &["bzip2", "gzip", "lz4", "lzip", "lzop", "xz", "zstd"];

/// Portage `Settings.validate()` warning-only checks: `ACCEPT_KEYWORDS`,
/// a broken `make.profile`, and invalid `BINPKG_FORMAT`/`BINPKG_COMPRESS`.
// Portage: package/ebuild/config.py, validate
pub(crate) fn fold_validation_warnings(args: ValidateArgs<'_>) {
    let ValidateArgs {
        config,
        chain,
        config_root,
        all_repos,
        warnings,
    } = args;
    validate_accept_keywords(config, warnings);
    validate_profile(config, chain, config_root, all_repos, warnings);
    validate_binpkg(config, warnings);
}

fn validate_accept_keywords(config: &Config, warnings: &mut Vec<ProfileWarning>) {
    if config.archlist.is_empty() {
        return;
    }
    let in_archlist = |token: &str| {
        config.archlist.contains(token)
            || token
                .strip_prefix('~')
                .is_some_and(|arch| config.archlist.contains(arch))
    };
    let mut keywords: Vec<&String> = config.accept_keywords.iter().collect();
    keywords.sort();
    for group in keywords {
        let valid = in_archlist(group)
            || group.strip_prefix('-').is_some_and(in_archlist)
            || matches!(group.as_str(), "*" | "~*" | "**");
        if !valid {
            warnings.push(ProfileWarning {
                rank: WARN_RANK_VALIDATE,
                text: format!("!!! INVALID ACCEPT_KEYWORDS: {group}"),
            });
        }
    }
}

fn validate_profile(
    config: &Config,
    chain: &[PathBuf],
    config_root: &Path,
    all_repos: &[(String, PathBuf)],
    warnings: &mut Vec<ProfileWarning>,
) {
    let arch_present = config
        .other_vars
        .get("ARCH")
        .is_some_and(|arch| !arch.is_empty());
    let profile_has_file = chain.last().is_some_and(|leaf| {
        [
            "make.defaults",
            "parent",
            "packages",
            "use.force",
            "use.mask",
        ]
        .iter()
        .any(|name| leaf.join(name).exists())
    });
    if arch_present && profile_has_file {
        return;
    }
    let candidates = [
        config_root.join("etc/portage/make.profile"),
        config_root.join("etc/make.profile"),
    ];
    let profile = candidates
        .iter()
        .find(|path| path.symlink_metadata().is_ok())
        .unwrap_or(&candidates[0]);
    let portdir = all_repos
        .first()
        .map(|(_, location)| location.display().to_string())
        .unwrap_or_default();
    let state = match profile.symlink_metadata() {
        Err(_) => "does not exist",
        Ok(meta) if meta.is_symlink() => "does not lead to a profile",
        Ok(_) => "holds no profile",
    };
    warnings.push(ProfileWarning {
        rank: WARN_RANK_VALIDATE,
        text: format!(
            "!!! No profile is selected: {} {state}.\n\
             !!! Most merges will fail. Make it a symlink to a profile in\n\
             !!! {portdir}/profiles/ (\"eselect profile list\" shows them).",
            profile.display()
        ),
    });
}

fn validate_binpkg(config: &Config, warnings: &mut Vec<ProfileWarning>) {
    if let Some(format) = config.other_vars.get("BINPKG_FORMAT")
        && !format.is_empty()
        && !BINPKG_FORMATS.contains(&format.as_str())
    {
        warnings.push(ProfileWarning {
            rank: WARN_RANK_VALIDATE,
            text: format!("!!! BINPKG_FORMAT contains invalid or unsupported format: {format}"),
        });
    }
    if let Some(compress) = config.other_vars.get("BINPKG_COMPRESS")
        && !compress.is_empty()
        && !BINPKG_COMPRESSORS.contains(&compress.as_str())
    {
        warnings.push(ProfileWarning {
            rank: WARN_RANK_VALIDATE,
            text: format!(
                "!!! BINPKG_COMPRESS contains invalid or unsupported compression method: {compress}"
            ),
        });
    }
}
