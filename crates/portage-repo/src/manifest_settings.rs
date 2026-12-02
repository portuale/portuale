//! The `Manifest` keys of a repo's `metadata/layout.conf`.
// Portage: repository/config.py:1554-1610

use std::path::Path;

/// What a repo's `layout.conf` says about Manifests, with Portage's defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestSettings {
    /// `thin-manifests` (default false): the Manifest holds `DIST` lines only.
    pub thin: bool,
    /// `use-manifests` is not `false`: Manifests are written at all.
    pub use_manifests: bool,
    /// `manifest-hashes` (default `BLAKE2B SHA512`).
    pub hashes: Vec<String>,
    /// `sign-manifests`: `ebuild digest` clear-signs the package Manifest.
    /// Opt-in (default false): Portage defaults the key to true, but its
    /// `digest` path never signs, so only an explicit `true` requests it.
    pub sign_manifests: bool,
}

/// Reads the Manifest settings of the repo at `repo_location`.
// Portage: repository/config.py, parse_layout_conf; const.py:266
pub fn manifest_settings(repo_location: &Path) -> ManifestSettings {
    let conf = crate::repo_config::parse_layout_conf(repo_location);
    let is_true = |key: &str| {
        conf.get(key)
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    };
    let mut hashes: Vec<String> = conf
        .get("manifest-hashes")
        .map(|v| v.split_whitespace().map(str::to_uppercase).collect())
        .unwrap_or_default();
    if hashes.is_empty() {
        hashes = vec!["BLAKE2B".into(), "SHA512".into()];
    }
    ManifestSettings {
        thin: is_true("thin-manifests"),
        use_manifests: !conf
            .get("use-manifests")
            .is_some_and(|v| v.eq_ignore_ascii_case("false")),
        hashes,
        sign_manifests: is_true("sign-manifests"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo_with(layout: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        if let Some(text) = layout {
            std::fs::create_dir_all(dir.path().join("metadata")).unwrap();
            std::fs::write(dir.path().join("metadata/layout.conf"), text).unwrap();
        }
        dir
    }

    #[test]
    fn no_layout_keys_means_thick_strict_both_hashes() {
        let repo = repo_with(Some("profile-formats = portage-2\n"));
        let s = manifest_settings(repo.path());
        assert!(!s.thin && s.use_manifests);
        assert_eq!(s.hashes, ["BLAKE2B", "SHA512"]);
        assert_eq!(manifest_settings(repo_with(None).path()), s);
    }

    #[test]
    fn thin_manifests_and_hash_list_are_read() {
        let repo = repo_with(Some("thin-manifests = true\nmanifest-hashes = SHA512\n"));
        let s = manifest_settings(repo.path());
        assert!(s.thin);
        assert_eq!(s.hashes, ["SHA512"]);
    }

    #[test]
    fn use_manifests_false_is_read() {
        let repo = repo_with(Some("use-manifests = false\n"));
        assert!(!manifest_settings(repo.path()).use_manifests);
    }

    #[test]
    fn sign_manifests_is_opt_in() {
        assert!(!manifest_settings(repo_with(None).path()).sign_manifests);
        let repo = repo_with(Some("profile-formats = portage-2\n"));
        assert!(!manifest_settings(repo.path()).sign_manifests);
        let repo = repo_with(Some("sign-manifests = true\n"));
        assert!(manifest_settings(repo.path()).sign_manifests);
        let repo = repo_with(Some("sign-manifests = false\n"));
        assert!(!manifest_settings(repo.path()).sign_manifests);
    }
}
