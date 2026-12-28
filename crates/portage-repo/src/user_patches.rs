//! `--binpkg-respect-user-patches`: a binary whose recorded
//! `USER_PATCHES` differs from the local patch-set digest is not a merge
//! candidate, exactly like `--binpkg-respect-use` rejects a wrong-USE build.
//! Default on (also with `--usepkgonly`); `=n` disables the comparison.
//! An index entry without the key counts as `""` (the `-r1` empty default,
//! bug 984255), so a binary built without patches is trusted when the local
//! configuration has no patches either.
//! Portage: depgraph.py (the `pkg.user_patches != pkgsettings.userPatchDigest`
//! gate; the notice is in `binary_gate.rs`),
//! Package.py (`user_patches`), config.py (`userPatchDigest`/`userPatchFiles`).

use crate::*;
use portage_profile::Config;

/// The local patch-set digest for one binary's package (`""` when no patch
/// set matches, or the configuration has no patches directory at all):
/// the half the index entry's `USER_PATCHES` is compared against.
// Portage: config.py, `userPatchDigest`
pub(crate) fn local_user_patch_digest(
    config: &Config,
    category: &str,
    package: &str,
    version: &str,
    slot: &str,
) -> String {
    config
        .user_patches
        .as_ref()
        .map(|set| set.digest(category, package, version, slot))
        .unwrap_or_default()
}

/// Whether the binary survives the filter: its recorded digest equals the
/// local one (both `""` when neither side has patches).
// Portage: depgraph.py, `binpkg_respect_user_patches and pkg.user_patches != digest`
pub(crate) fn binary_user_patches_ok(
    candidate: &Candidate,
    category: &str,
    package: &str,
    config: &Config,
) -> bool {
    candidate.user_patches
        == local_user_patch_digest(
            config,
            category,
            package,
            &candidate.version,
            &candidate.slot,
        )
}

/// The patch files Portage would apply for the package, as `cat/dir/file`
/// paths: the `--verbose` tail of the ignored-binaries block.
// Portage: config.py, `userPatchFiles`
pub(crate) fn user_patch_files_for(
    config: &Config,
    category: &str,
    package: &str,
    version: &str,
    slot: &str,
) -> Vec<String> {
    config
        .user_patches
        .as_ref()
        .map(|set| set.files(category, package, version, slot))
        .unwrap_or_default()
}
