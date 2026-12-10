use super::*;

/// `has_usable_md5_cache` is the per-repo "cache format available?" bit.
#[test]
fn has_usable_md5_cache_is_the_presence_of_the_cache_dir() {
    assert!(has_usable_md5_cache(&fixtures_root().join("repo")));
    let bare = TempDir::new("portage-repo-has-usable-md5-cache-test");
    assert!(!has_usable_md5_cache(&bare));
}

/// With no provider registered a present-but-stale entry is returned as-is.
#[test]
fn stale_md5_cache_entry_is_returned_without_a_provider() {
    let repo = masters_test_root("stale-md5");
    std::fs::create_dir_all(repo.join("dev-libs/pkg")).unwrap();
    std::fs::write(repo.join("dev-libs/pkg/pkg-1.0.ebuild"), "EAPI=8\n").unwrap();
    let cache_dir = repo.join("metadata/md5-cache/dev-libs");
    std::fs::create_dir_all(&cache_dir).unwrap();
    std::fs::write(
        cache_dir.join("pkg-1.0"),
        "EAPI=8\nKEYWORDS=~amd64\nSLOT=0\n_md5_=00000000000000000000000000000000\n",
    )
    .unwrap();
    let map = repo_aux_metadata(&repo, "dev-libs", "pkg-1.0").unwrap();
    assert_eq!(map.get("KEYWORDS").map(String::as_str), Some("~amd64"));
}

/// An entry whose ebuild is gone is trusted outright.
#[test]
fn md5_cache_entry_without_an_ebuild_is_returned() {
    let repo = masters_test_root("no-ebuild-md5");
    let cache_dir = repo.join("metadata/md5-cache/dev-libs");
    std::fs::create_dir_all(&cache_dir).unwrap();
    std::fs::write(cache_dir.join("pkg-1.0"), "EAPI=8\nSLOT=0\n").unwrap();
    let map = repo_aux_metadata(&repo, "dev-libs", "pkg-1.0").unwrap();
    assert_eq!(map.get("SLOT").map(String::as_str), Some("0"));
}

/// `cache-formats` handling: only the first known format is kept.
#[test]
fn pregen_md5_cache_follows_the_first_known_cache_format() {
    let root = masters_test_root("cache-formats");
    std::fs::create_dir_all(root.join("etc/portage")).unwrap();
    std::fs::write(
        root.join("etc/portage/repos.conf"),
        "[DEFAULT]\nmain-repo = main\n\n[main]\nlocation = main\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("main/metadata")).unwrap();
    let layout = root.join("main/metadata/layout.conf");
    let formats = || {
        let repos = hermetic_find_repos(&root).expect("repos.conf resolves");
        let main = repos.iter().find(|r| r.is_main).unwrap();
        (main.cache_formats.clone(), pregen_md5_cache_enabled(main))
    };

    // Cell a: no key, `metadata/md5-cache` present -> auto `md5-dict`.
    std::fs::create_dir_all(root.join("main/metadata/md5-cache")).unwrap();
    std::fs::write(&layout, "masters = \n").unwrap();
    assert_eq!(formats(), (vec!["md5-dict".to_string()], true));
    // Both directories present -> `md5-dict` still first.
    std::fs::create_dir_all(root.join("main/metadata/cache")).unwrap();
    assert_eq!(
        formats(),
        (vec!["md5-dict".to_string(), "pms".to_string()], true)
    );
    // Only `metadata/cache` -> auto `pms`, no md5-cache read.
    std::fs::remove_dir_all(root.join("main/metadata/md5-cache")).unwrap();
    assert_eq!(formats(), (vec!["pms".to_string()], false));
    // Neither directory -> empty list, no pregen cache at all.
    std::fs::remove_dir_all(root.join("main/metadata/cache")).unwrap();
    assert_eq!(formats(), (Vec::<String>::new(), false));

    // Cells b/e: explicit `md5-dict`, and `md5-dict pms` -> used
    // (`MD5-DICT` proves the value is lowercased first).
    std::fs::write(&layout, "cache-formats = MD5-DICT\n").unwrap();
    assert_eq!(formats(), (vec!["md5-dict".to_string()], true));
    std::fs::write(&layout, "cache-formats = md5-dict pms\n").unwrap();
    assert_eq!(
        formats(),
        (vec!["md5-dict".to_string(), "pms".to_string()], true)
    );
    // Cells c/d: `pms` first -> Portage reads `metadata/cache`; portuale (no pms
    // reader) falls through to depcache/depend.
    std::fs::write(&layout, "cache-formats = pms\n").unwrap();
    assert_eq!(formats(), (vec!["pms".to_string()], false));
    std::fs::write(&layout, "cache-formats = pms md5-dict\n").unwrap();
    assert_eq!(
        formats(),
        (vec!["pms".to_string(), "md5-dict".to_string()], false)
    );
    // Cell f: only unknown names -> kept in the list (Portage skips
    // them at yield time) and no pregen cache.
    std::fs::write(&layout, "cache-formats = foo\n").unwrap();
    assert_eq!(formats(), (vec!["foo".to_string()], false));
}

/// `FEATURES=metadata-transfer` in the resolved config disables the pregen cache.
#[test]
fn metadata_transfer_is_read_from_the_resolved_features() {
    let root = masters_test_root("metadata-transfer");
    std::fs::create_dir_all(root.join("etc/portage")).unwrap();
    std::fs::write(
        root.join("etc/portage/repos.conf"),
        "[DEFAULT]\nmain-repo = main\n\n[main]\nlocation = main\n",
    )
    .unwrap();
    std::fs::write(
        root.join("etc/portage/make.conf"),
        "FEATURES=\"metadata-transfer -parallel-fetch\"\n",
    )
    .unwrap();
    // A missing directory drops the repo, so `main` must
    // exist; the repos are injected (not discovered) so the host's
    // absolute global repos.conf cannot add repos to the resolution.
    std::fs::create_dir_all(root.join("main")).unwrap();
    let repos = hermetic_find_repos(&root).expect("repos.conf resolves");
    assert!(metadata_transfer_in_repos(&root, &root, &repos));
    std::fs::write(
        root.join("etc/portage/make.conf"),
        "FEATURES=\"parallel-fetch\"\n",
    )
    .unwrap();
    assert!(!metadata_transfer_in_repos(&root, &root, &repos));
}

/// `--regen` writes the md5-cache half exactly when `md5-dict` is resolved.
#[test]
fn regen_writes_md5_cache_when_md5_dict_is_among_the_resolved_formats() {
    let root = masters_test_root("regen-formats");
    std::fs::create_dir_all(root.join("etc/portage")).unwrap();
    std::fs::write(
        root.join("etc/portage/repos.conf"),
        "[DEFAULT]\nmain-repo = main\n\n[main]\nlocation = main\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("main/metadata")).unwrap();
    let layout = root.join("main/metadata/layout.conf");
    let writes = |root: &Path| {
        let repos = hermetic_find_repos(root).expect("repos.conf resolves");
        let main = repos.iter().find(|r| r.is_main).unwrap();
        regen_writes_md5_cache(main)
    };
    for (value, expected) in [
        ("pms", false),
        ("pms md5-dict", true),
        ("md5-dict pms", true),
        ("md5-dict", true),
        ("foo", false),
        ("foo md5-dict", true),
    ] {
        std::fs::write(&layout, format!("cache-formats = {value}\n")).unwrap();
        assert_eq!(writes(&root), expected, "cache-formats = {value}");
    }
    // No key, no directories -> empty list -> the `force=True` default still
    // writes the cache (unlike the reader).
    std::fs::write(&layout, "masters = \n").unwrap();
    assert!(writes(&root));
    // An auto-detected `pms` (the directory, no key) is the skip case again.
    std::fs::create_dir_all(root.join("main/metadata/cache")).unwrap();
    assert!(!writes(&root));
}

/// A depcachedir entry or phase pipe is `KEY=value` lines; the value keeps
/// any further `=`, and a line without one is dropped.
#[test]
fn parse_aux_entry_splits_at_the_first_equals_only() {
    let map = parse_aux_entry("EAPI=8\nIUSE=a b\nbroken line\nDESCRIPTION=x=y\n");
    assert_eq!(map.len(), 3);
    assert_eq!(map["EAPI"], "8");
    assert_eq!(map["DESCRIPTION"], "x=y");
}

/// The flat depcachedir path carries the repository location without its
/// leading slash, then category and pf.
#[test]
fn depcache_entry_path_is_the_flat_hash_layout() {
    let path = depcache_entry_path(Path::new("/.gentoo/repos/ovl/"), "dev-util", "foo-1");
    assert_eq!(path, depcachedir().join(".gentoo/repos/ovl/dev-util/foo-1"));
}

/// The cache-read rung alone refuses what it cannot serve, with a reason.
#[test]
fn depcache_aux_metadata_errors_on_a_bad_name_a_missing_ebuild_and_no_entry() {
    let repo = masters_test_root("depcache-rung");
    assert!(depcache_aux_metadata(&repo, "dev-libs", "noversion").is_err());
    let missing = depcache_aux_metadata(&repo, "dev-libs", "pkg-1.0").unwrap_err();
    assert!(missing.contains("no ebuild"), "{missing}");
    std::fs::create_dir_all(repo.join("dev-libs/pkg")).unwrap();
    std::fs::write(repo.join("dev-libs/pkg/pkg-1.0.ebuild"), "EAPI=8\n").unwrap();
    let none = depcache_aux_metadata(&repo, "dev-libs", "pkg-1.0").unwrap_err();
    assert!(none.contains("no fresh depcachedir entry"), "{none}");
}

/// A depcachedir entry that is fresh but has lost its `SLOT` (a torn write)
/// is refused; the same entry with its `SLOT` is served.
#[test]
fn a_fresh_depcache_entry_without_slot_is_refused() {
    use md5::{Digest as _, Md5};
    let repo = masters_test_root("depcache-no-slot");
    std::fs::create_dir_all(repo.join("dev-libs/pkg")).unwrap();
    let ebuild = repo.join("dev-libs/pkg/pkg-1.0.ebuild");
    std::fs::write(&ebuild, "EAPI=8\nSLOT=0\n").unwrap();
    let md5 = portage_util::hex_lower(&Md5::digest(std::fs::read(&ebuild).unwrap()));
    let entry = repo.join("entry");

    std::fs::write(&entry, format!("EAPI=8\n_md5_={md5}\n")).unwrap();
    let torn = read_depcache_entry(&entry, &ebuild, &repo).unwrap_err();
    assert!(torn.contains("no SLOT"), "{torn}");

    std::fs::write(&entry, format!("EAPI=8\nSLOT=0\n_md5_={md5}\n")).unwrap();
    let whole = read_depcache_entry(&entry, &ebuild, &repo).unwrap();
    assert_eq!(whole["SLOT"], "0");
}
