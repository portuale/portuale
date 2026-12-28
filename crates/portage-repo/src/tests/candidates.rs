use super::*;

/// A scratch repo with one real md5-cache entry for `cat/pf`, so
/// `list_candidates` sees the ebuild instead of dropping it for missing
/// metadata. `cat` is the layout category, not the target's.
fn write_cached_package(repo: &Path, cat: &str, pkg: &str) {
    use md5::Digest as _;
    let dir = repo.join(cat).join(pkg);
    std::fs::create_dir_all(&dir).unwrap();
    let text = "EAPI=8\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\n";
    std::fs::write(dir.join(format!("{pkg}-1.ebuild")), text).unwrap();
    let digest = portage_util::hex_lower(&md5::Md5::digest(text.as_bytes()));
    let cache = repo.join("metadata/md5-cache").join(cat);
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(
        cache.join(format!("{pkg}-1")),
        format!("EAPI=8\nKEYWORDS=amd64\nSLOT=0\n_md5_={digest}\n"),
    )
    .unwrap();
}

pub(super) fn bare_repo(name: &str, location: PathBuf, masters: Vec<PathBuf>) -> RepoConfig {
    RepoConfig {
        name: name.to_string(),
        location,
        priority: 50,
        is_main: false,
        masters,
        eclass_overrides: Vec::new(),
        profile_formats: vec![],
        cache_formats: vec![],
        aliases: vec![],
        sync_type: None,
        sync_uri: None,
        volatile: false,
        module_specific_options: vec![],
    }
}

/// A package-directory symlink resolves symmetrically to code, but
/// discovery only admits one whose target stays inside the configured
/// repository set (the repo itself plus its masters). A target elsewhere is
/// skipped, so one repository cannot smuggle in another tree.
#[test]
fn package_dir_symlink_outside_the_repos_is_refused() {
    let base = TempDir::new("portage-repo-1010-outside");
    let main = base.join("main");
    write_cached_package(&main, "cat-b", "pkg");
    let outside = base.join("outside");
    write_cached_package(&outside, "cat-c", "pkg");
    let overlay = base.join("overlay");
    std::fs::create_dir_all(overlay.join("cat-x")).unwrap();
    std::os::unix::fs::symlink("../../outside/cat-c/pkg", overlay.join("cat-x/pkg")).unwrap();
    write_cached_package(&overlay, "cat-x", "pkg");
    let repos = vec![
        bare_repo("main", main.clone(), vec![]),
        bare_repo("overlay", overlay.clone(), vec![main]),
    ];

    let candidates = list_candidates(&repos, "cat-x", "pkg").expect("list_candidates");
    assert!(
        candidates.is_empty(),
        "a target outside the repo set must be refused: {candidates:?}"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// The crossdev shape: the symlink target is the repository's declared
/// master, so the package stays visible under the overlay category.
#[test]
fn package_dir_symlink_to_a_master_repo_is_accepted() {
    let base = TempDir::new("portage-repo-1010-master");
    let main = base.join("main");
    write_cached_package(&main, "cat-b", "pkg");
    let overlay = base.join("overlay");
    std::fs::create_dir_all(overlay.join("cat-a")).unwrap();
    std::os::unix::fs::symlink("../../main/cat-b/pkg", overlay.join("cat-a/pkg")).unwrap();
    write_cached_package(&overlay, "cat-a", "pkg");
    let repos = vec![
        bare_repo("main", main.clone(), vec![]),
        bare_repo("overlay", overlay.clone(), vec![main]),
    ];

    let candidates = list_candidates(&repos, "cat-a", "pkg").expect("list_candidates");
    assert_eq!(
        candidates
            .iter()
            .map(|c| c.version.as_str())
            .collect::<Vec<_>>(),
        ["1"],
        "a target inside a master is accepted"
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// The public splitter's advertised disambiguation, pinned
/// for the first time -- a digit-led word belongs to the name
/// (`foo-1bar-2.0` -> `foo-1bar`) and a `-r<digits>` word is not a
/// version on its own (`foo-r1-2.0` must not mis-split as
/// `("foo", "r1-2.0")`). Expected values are real `_pkgsplit`
/// (`pkgsplit('foo-1bar-2.0') == ('foo-1bar', '2.0', 'r0')`,
/// `pkgsplit('foo-r1-2.0') == ('foo-r1', '2.0', 'r0')`, system
/// Portage 2026-09-23).
#[test]
fn split_pf_keeps_a_digit_led_word_in_the_package_name() {
    assert_eq!(
        split_pf("foo-1bar-2.0"),
        Some(("foo-1bar".to_string(), "2.0".to_string()))
    );
}

#[test]
fn split_pf_does_not_mis_split_a_revision_led_name() {
    assert_eq!(
        split_pf("foo-r1-2.0"),
        Some(("foo-r1".to_string(), "2.0".to_string()))
    );
}

#[test]
fn list_candidates_reads_the_real_sub_slot_not_just_the_main_slot() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let candidates = list_candidates(&repos, "dev-libs", "subslotpkg").expect("list_candidates");
    let c = candidates
        .iter()
        .find(|c| c.version == "1.0")
        .expect("subslotpkg-1.0 must be listed");
    assert_eq!(c.slot, "0");
    assert_eq!(c.sub_slot, "2");
}

/// An ebuild with an unsupported head EAPI and no usable cache entry is
/// still listed — as a masked candidate carrying the head EAPI — while a
/// supported EAPI without metadata stays invisible.
/// Portage: getmaskingstatus.py (`EAPI` reason), porttree.py
/// (`_pull_valid_cache` disregards the entry but the cp stays).
#[test]
fn list_candidates_keeps_unsupported_eapi_ebuilds_as_masked() {
    // No `metadata/md5-cache` dir at all (and no depend-phase provider in
    // this test binary), so `repo_aux_metadata` fails outright and the
    // head-EAPI fallback decides.
    let base = TempDir::new("portage-repo-348-list");
    let repo = base.join("repo");
    let dir = repo.join("app-misc/eapi99pkg");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("eapi99pkg-1.ebuild"), "EAPI=99\nSLOT=\"0\"\n").unwrap();
    let repos = vec![RepoConfig {
        name: "t348".to_string(),
        location: repo.clone(),
        priority: 50,
        is_main: false,
        masters: vec![],
        profile_formats: vec![],
        cache_formats: vec![],
        aliases: vec![],
        sync_type: None,
        sync_uri: None,
        volatile: false,
        module_specific_options: vec![],
        eclass_overrides: Vec::new(),
    }];
    let candidates = list_candidates(&repos, "app-misc", "eapi99pkg").expect("list");
    let c = candidates
        .iter()
        .find(|c| c.version == "1")
        .expect("EAPI-99 ebuild stays listed");
    assert_eq!(c.eapi, "99");
    // Supported EAPI, same absence of metadata: invisible, as before.
    let dir = repo.join("app-misc/okpkg");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("okpkg-1.ebuild"), "EAPI=8\nSLOT=\"0\"\n").unwrap();
    let candidates = list_candidates(&repos, "app-misc", "okpkg").expect("list");
    assert!(candidates.is_empty());
    let _ = std::fs::remove_dir_all(&base);
}

/// `unreadable_ebuilds` lists a supported-EAPI ebuild with no metadata and
/// neither an unsupported-EAPI one (already a masked candidate) nor one the
/// cache can read. Source: PMS, metadata cache (an entry may be missing).
#[test]
fn unreadable_ebuilds_lists_only_what_list_candidates_loses() {
    let base = TempDir::new("portage-repo-692-unreadable");
    let repo = base.join("repo");
    let dir = repo.join("app-misc/pkg");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("pkg-1.ebuild"), "EAPI=8\nSLOT=\"0\"\n").unwrap();
    std::fs::write(dir.join("pkg-2.ebuild"), "EAPI=99\nSLOT=\"0\"\n").unwrap();
    std::fs::write(dir.join("pkg-bar-3.ebuild"), "EAPI=8\n").unwrap();
    let repos = vec![RepoConfig {
        name: "t692".to_string(),
        location: repo,
        priority: 50,
        is_main: false,
        masters: vec![],
        profile_formats: vec![],
        cache_formats: vec![],
        aliases: vec![],
        sync_type: None,
        sync_uri: None,
        volatile: false,
        module_specific_options: vec![],
        eclass_overrides: Vec::new(),
    }];
    assert_eq!(
        unreadable_ebuilds(&repos, "app-misc", "pkg"),
        ["app-misc/pkg-1"]
    );
    assert!(unreadable_ebuilds(&repos, "app-misc", "absent").is_empty());
    let _ = std::fs::remove_dir_all(&base);
}

/// `MASKED_USE` reaches an ebuild candidate from its md5-cache entry.
#[test]
fn list_candidates_reads_masked_use_from_md5_cache() {
    use md5::Digest as _;
    let base = TempDir::new("portage-repo-masked-use");
    let repo = base.join("main");
    let dir = repo.join("dev-vcs/git");
    std::fs::create_dir_all(&dir).unwrap();
    let text = "EAPI=10-pre\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nIUSE=\"perforce python_single_target_python3_13\"\nMASKED_USE=\"!perforce? ( python_single_target_python3_13 )\"\n";
    std::fs::write(dir.join("git-1.ebuild"), text).unwrap();
    let digest = portage_util::hex_lower(&md5::Md5::digest(text.as_bytes()));
    let cache = repo.join("metadata/md5-cache/dev-vcs");
    std::fs::create_dir_all(&cache).unwrap();
    std::fs::write(
        cache.join("git-1"),
        format!(
            "EAPI=10-pre\nKEYWORDS=amd64\nSLOT=0\nIUSE=perforce python_single_target_python3_13\nMASKED_USE=!perforce? ( python_single_target_python3_13 )\n_md5_={digest}\n"
        ),
    )
    .unwrap();
    let repos = vec![bare_repo("main", repo, vec![])];
    let got = list_candidates(&repos, "dev-vcs", "git").expect("list_candidates");
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].masked_use,
        "!perforce? ( python_single_target_python3_13 )"
    );
    assert_eq!(got[0].eapi, "10-pre");
    let _ = std::fs::remove_dir_all(&base);
}
