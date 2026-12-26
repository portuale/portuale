use super::*;

/// A root with a valid profile leaf (`make.defaults` + `make.profile`).
fn with_valid_profile(tag: &str) -> (TempDir, PathBuf) {
    let root = TempDir::new(tag);
    let leaf = root.join("repo/profiles/default");
    fs::create_dir_all(&leaf).unwrap();
    fs::write(leaf.join("make.defaults"), "ARCH=\"amd64\"\n").unwrap();
    fs::create_dir_all(root.join("etc/portage")).unwrap();
    std::os::unix::fs::symlink(&leaf, root.join("etc/portage/make.profile")).unwrap();
    (root, leaf)
}

fn warnings_of(config: &Config, chain: &[PathBuf], root: &Path) -> Vec<String> {
    let all_repos = [("testrepo".to_string(), root.join("repo"))];
    let mut warnings = Vec::new();
    fold_validation_warnings(ValidateArgs {
        config,
        chain,
        config_root: root,
        all_repos: &all_repos,
        warnings: &mut warnings,
    });
    warnings.into_iter().map(|w| w.text).collect()
}

fn arch_config() -> HashMap<String, String> {
    HashMap::from([("ARCH".to_string(), "amd64".to_string())])
}

#[test]
fn validate_accept_keywords_checks_against_the_arch_list() {
    let (root, leaf) = with_valid_profile("portage-profile-test-validate-keywords");
    let config = Config {
        other_vars: arch_config(),
        archlist: HashSet::from(["x86".to_string(), "amd64".to_string()]),
        accept_keywords: HashSet::from([
            "x86".to_string(),
            "~amd64".to_string(),
            "-x86".to_string(),
            "amd4".to_string(),
        ]),
        ..Config::default()
    };
    assert_eq!(
        warnings_of(&config, &[leaf], &root),
        vec!["!!! INVALID ACCEPT_KEYWORDS: amd4".to_string()]
    );
}

#[test]
fn validate_accept_keywords_is_silent_without_an_arch_list() {
    let (root, leaf) = with_valid_profile("portage-profile-test-validate-keywords-empty");
    let config = Config {
        other_vars: arch_config(),
        accept_keywords: HashSet::from(["amd4".to_string()]),
        ..Config::default()
    };
    assert!(warnings_of(&config, &[leaf], &root).is_empty());
}

#[test]
fn validate_profile_warns_when_the_profile_has_no_profile_file_or_arch() {
    let (root, leaf) = with_valid_profile("portage-profile-test-validate-profile");
    let config = Config {
        other_vars: arch_config(),
        ..Config::default()
    };
    assert!(warnings_of(&config, std::slice::from_ref(&leaf), &root).is_empty());

    let config_no_arch = Config::default();
    let warnings = warnings_of(&config_no_arch, &[leaf], &root);
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings[0].contains("is not a symlink and will probably prevent most merges."),
        "{warnings:?}"
    );
}

#[test]
fn validate_binpkg_warns_on_unknown_format_or_compressor_only() {
    let (root, leaf) = with_valid_profile("portage-profile-test-validate-binpkg");
    let config = Config {
        other_vars: HashMap::from([
            ("ARCH".to_string(), "amd64".to_string()),
            ("BINPKG_FORMAT".to_string(), "zip".to_string()),
            ("BINPKG_COMPRESS".to_string(), "zstdd".to_string()),
        ]),
        ..Config::default()
    };
    assert_eq!(
        warnings_of(&config, std::slice::from_ref(&leaf), &root),
        vec![
            "!!! BINPKG_FORMAT contains invalid or unsupported format: zip".to_string(),
            "!!! BINPKG_COMPRESS contains invalid or unsupported compression method: zstdd"
                .to_string(),
        ]
    );

    let valid = Config {
        other_vars: HashMap::from([
            ("ARCH".to_string(), "amd64".to_string()),
            ("BINPKG_FORMAT".to_string(), "gpkg".to_string()),
            ("BINPKG_COMPRESS".to_string(), "zstd".to_string()),
        ]),
        ..Config::default()
    };
    assert!(warnings_of(&valid, &[leaf], &root).is_empty());
}
