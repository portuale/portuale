use super::*;

use crate::visibility_use_flip::{FlagIsSettableArgs, flag_is_settable, suggested_use_flip};

fn masked_git(eapi: &str) -> (TempDir, Candidate) {
    let py12 = "python_single_target_python3_12";
    let py13 = "python_single_target_python3_13";
    let root = TempDir::new("portage-repo-masked-git");
    let repo = root.join("repo");
    let cache = repo.join("metadata/md5-cache/dev-vcs");
    std::fs::create_dir_all(&cache).unwrap();
    let masked_use = format!("!perforce? ( {py12} {py13} )");
    std::fs::write(
        cache.join("git-1"),
        format!(
            "EAPI={eapi}\nKEYWORDS=amd64\nSLOT=0\nIUSE=perforce {py12} {py13}\nMASKED_USE={masked_use}\n"
        ),
    )
    .unwrap();
    let mut c = candidate("1", &["amd64"]);
    c.repo_location = repo;
    c.iuse = format!("perforce {py12} {py13}");
    c.eapi = eapi.to_string();
    c.masked_use = masked_use;
    (root, c)
}

#[test]
fn use_dependency_on_a_masked_flag_is_not_satisfied() {
    let py13 = "python_single_target_python3_13";
    let mut config = test_config();
    config.conf_use_tokens = vec![py13.to_string()];
    let (_root, c) = masked_git("10-pre");
    let (iuse, use_flags) = candidate_iuse_and_use(&c, "dev-vcs", "git", &config).unwrap();
    let deps = portage_dep::parse_atom(&format!("dev-vcs/git[{py13}]"))
        .unwrap()
        .use_deps
        .unwrap();
    assert!(!portage_dep::use_deps_satisfied_union(
        &deps,
        &iuse,
        &[&config.iuse_effective],
        &use_flags,
    ));
    let (_root9, c9) = masked_git("9");
    let (iuse9, use9) = candidate_iuse_and_use(&c9, "dev-vcs", "git", &config).unwrap();
    assert!(portage_dep::use_deps_satisfied_union(
        &deps,
        &iuse9,
        &[&config.iuse_effective],
        &use9,
    ));
}

#[test]
fn autounmask_does_not_offer_to_enable_a_masked_flag() {
    let py13 = "python_single_target_python3_13";
    let config = test_config();
    let (_root, c) = masked_git("10-pre");
    assert!(!flag_is_settable(FlagIsSettableArgs {
        candidate: &c,
        category: "dev-vcs",
        package: "git",
        flag: py13,
        desired: true,
        config: &config,
    }));
    // The controlling flag itself is settable; both together still fail
    // because enabling perforce alone does not unmask the target.
    assert!(flag_is_settable(FlagIsSettableArgs {
        candidate: &c,
        category: "dev-vcs",
        package: "git",
        flag: "perforce",
        desired: true,
        config: &config,
    }));
    let deps_one = portage_dep::parse_atom(&format!("dev-vcs/git[{py13}]"))
        .unwrap()
        .use_deps
        .unwrap();
    assert!(suggested_use_flip(&c, "dev-vcs", "git", &deps_one, &config).is_none());
    let deps_both = portage_dep::parse_atom(&format!("dev-vcs/git[perforce,{py13}]"))
        .unwrap()
        .use_deps
        .unwrap();
    assert!(suggested_use_flip(&c, "dev-vcs", "git", &deps_both, &config).is_none());
    // EAPI 9 ignores MASKED_USE, so the target is settable.
    let (_root9, c9) = masked_git("9");
    assert!(flag_is_settable(FlagIsSettableArgs {
        candidate: &c9,
        category: "dev-vcs",
        package: "git",
        flag: py13,
        desired: true,
        config: &config,
    }));
    assert!(suggested_use_flip(&c9, "dev-vcs", "git", &deps_one, &config).is_some());
}

#[test]
fn masked_use_display_body_groups_flags_and_use_expand_vars() {
    let py = "python_single_target_python3_";
    let mut config = test_config();
    config.use_expand = HashSet::from(["PYTHON_SINGLE_TARGET".to_string()]);
    let body = |masked_use: &str, pre_use: &[&str], enabled: &[&str], iuse: &str| -> String {
        let declared: HashSet<String> = iuse
            .split_whitespace()
            .map(|t| t.trim_start_matches(['+', '-']).to_string())
            .collect();
        let pre: HashSet<String> = pre_use.iter().map(|s| s.to_string()).collect();
        let enabled: HashSet<String> = enabled.iter().map(|s| s.to_string()).collect();
        let reasons = portage_use_reduce::get_masked_use_reasons(masked_use, &pre);
        let mut filtered = reasons;
        filtered.retain(|f| declared.contains(f) && !enabled.contains(f));
        masked_use_display_body(&filtered, &declared, &config)
    };
    assert_eq!(
        body(
            &format!("!perforce? ( {py}12 {py}13 ) !gui? ( gtk qt6 )"),
            &[],
            &[],
            &format!("gui perforce gtk qt6 tk {py}12 {py}13")
        ),
        format!("-perforce => PYTHON_SINGLE_TARGET, -gui => gtk qt6")
    );
    assert_eq!(
        body(
            &format!("!a? ( {py}12 )"),
            &[],
            &[],
            &format!("a {py}12 {py}13"),
        ),
        format!("-a => {py}12")
    );
    assert_eq!(
        body("a? ( !b? ( c ) ) b? ( c )", &["a", "c"], &["a"], "a b c"),
        "a,-b => c"
    );
    assert_eq!(body("x", &[], &[], "a x"), "x");
    assert_eq!(
        body("a? ( b ) !b? ( c )", &["a", "b", "c"], &["a", "c"], "a b c"),
        "a => b"
    );
}

#[test]
fn required_use_display_shows_masked_flags_separately() {
    let py = "python_single_target_python3_";
    let root = TempDir::new("portage-repo-masked-display");
    let repo_dir = root.join("repo");
    let pkg_dir = repo_dir.join("dev-libs/z");
    std::fs::create_dir_all(&pkg_dir).unwrap();
    let ebuild = format!(
        "EAPI=10-pre\nIUSE=\"python {py}12 {py}13\"\nMASKED_USE=\"!python? ( {py}12 {py}13 )\"\n"
    );
    std::fs::write(pkg_dir.join("z-1.ebuild"), &ebuild).unwrap();
    use md5::Digest as _;
    let digest = portage_util::hex_lower(&md5::Md5::digest(ebuild.as_bytes()));
    let cache = repo_dir.join("metadata/md5-cache/dev-libs");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(
        cache.join("z-1"),
        format!(
            "EAPI=10-pre\nKEYWORDS=amd64\nSLOT=0\nIUSE=python {py}12 {py}13\nMASKED_USE=!python? ( {py}12 {py}13 )\n_md5_={digest}\n"
        ),
    )
    .unwrap();
    let repo = RepoConfig {
        name: "testrepo".to_string(),
        location: repo_dir,
        priority: 0,
        is_main: true,
        masters: Vec::new(),
        profile_formats: Vec::new(),
        cache_formats: Vec::new(),
        aliases: Vec::new(),
        sync_type: None,
        sync_uri: None,
        volatile: false,
        module_specific_options: Vec::new(),
        eclass_overrides: Vec::new(),
    };
    let repos = vec![repo];
    let mut config = test_config();
    config.use_expand = HashSet::from(["PYTHON_SINGLE_TARGET".to_string()]);
    let disp =
        skipped_update_use_display_for(crate::test_gate(&repos), &config, "dev-libs", "z", "1");
    assert_eq!(
        disp,
        vec![
            ("USE".to_string(), "-python".to_string()),
            (
                "MASKED_USE".to_string(),
                "-python => PYTHON_SINGLE_TARGET".to_string()
            )
        ]
    );
    let _ = std::fs::remove_dir_all(&root);
}
