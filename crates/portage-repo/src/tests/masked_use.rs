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
