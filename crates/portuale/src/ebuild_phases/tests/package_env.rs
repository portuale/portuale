use super::*;

/// The overlay repo of a scratch `main`/`overlay` pair whose
/// `overlay/cat-a/pkg` is a symlink to `main/cat-b/pkg`, with one real
/// md5-cache entry per repo so both the repository and the category are
/// observable from the lookup result.
fn symlinked_package_overlay(tmp: &Path) -> PathBuf {
    use md5::Digest as _;
    let main = tmp.join("main");
    let target = main.join("cat-b/pkg");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::create_dir_all(main.join("profiles")).unwrap();
    std::fs::write(main.join("profiles/repo_name"), "main\n").unwrap();
    let ebuild_text = "EAPI=8\nSLOT=\"0\"\n";
    std::fs::write(target.join("pkg-1.ebuild"), ebuild_text).unwrap();
    let digest = portage_util::hex_lower(&md5::Md5::digest(ebuild_text.as_bytes()));
    let main_cache = main.join("metadata/md5-cache/cat-b");
    std::fs::create_dir_all(&main_cache).unwrap();
    std::fs::write(
        main_cache.join("pkg-1"),
        format!("EAPI=8\nKEYWORDS=amd64\nSLOT=0\n_md5_={digest}\n"),
    )
    .unwrap();

    let overlay = tmp.join("overlay");
    std::fs::create_dir_all(overlay.join("profiles")).unwrap();
    std::fs::create_dir_all(overlay.join("cat-a")).unwrap();
    std::fs::write(overlay.join("profiles/repo_name"), "overlay\n").unwrap();
    std::os::unix::fs::symlink("../../main/cat-b/pkg", overlay.join("cat-a/pkg")).unwrap();
    let overlay_cache = overlay.join("metadata/md5-cache/cat-a");
    std::fs::create_dir_all(&overlay_cache).unwrap();
    std::fs::write(
        overlay_cache.join("pkg-1"),
        format!("EAPI=8\nKEYWORDS=amd64\nSLOT=0\n_md5_={digest}\n"),
    )
    .unwrap();
    overlay
}

/// The standalone `ebuild <file>` identity is the lexical package path, so
/// a symlinked package directory keeps the overlay's category.
#[test]
fn standalone_lookup_keeps_the_overlay_category_for_a_symlinked_package() {
    let tmp = TempDir::new("ebuild-phases-test-standalone-symlinked-package");
    let _ = std::fs::remove_dir_all(&tmp);
    let overlay = symlinked_package_overlay(&tmp);
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let (_, cpv_slot) = standalone_package_env_lookup(
        &overlay.join("cat-a/pkg/pkg-1.ebuild"),
        &fixtures,
        &fixtures,
    )
    .expect("the symlinked package resolves");
    assert_eq!(cpv_slot, "cat-a/pkg-1:0/0");
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Every non-`USE` key is accepted unless blacklisted, filtered,
/// profile-only, or portuale-computed; see notes for the matrix source.
#[test]
fn package_env_accepts_real_scalars_and_rejects_non_user_variables() {
    let profile_only = vec![
        "ARCH".to_string(),
        "ELIBC".to_string(),
        "IUSE_IMPLICIT".to_string(),
        "USE_EXPAND".to_string(),
    ];
    let vars: Vec<(String, String)> = [
        ("CC", "clang"),
        ("CXX", "clang++"),
        ("CPP", "clang-cpp"),
        ("AR", "llvm-ar"),
        ("NM", "llvm-nm"),
        ("RANLIB", "llvm-ranlib"),
        ("LD", "ld.lld"),
        ("RUSTFLAGS", "-C target-cpu=znver3"),
        ("CGO_CFLAGS", "-O2"),
        ("GOFLAGS", "-mod=mod"),
        ("NINJAOPTS", "-j13"),
        ("COMMON_FLAGS", "-O2"),
        ("INSTALL_MASK", "/usr/share/mask"),
        ("PORTAGE_NICENESS", "7"),
        ("__PROBE_LOCAL", "secret"),
        ("SLOT", "bogus"),
        ("DEPEND", "dev-libs/bogus"),
        ("RDEPEND", "dev-libs/bogus"),
        ("EAPI", "8"),
        ("ROOT", "/"),
        ("PKGUSE", "x"),
        ("CONFIG_PROTECT", "/protect"),
        ("ACCEPT_KEYWORDS", "~amd64"),
        ("CONFIG_PROTECT_MASK", "/mask"),
        ("USE_ORDER", "env"),
        ("USE", "lto"),
        ("ARCH", "x86"),
        ("ELIBC", "musl"),
        ("IUSE_IMPLICIT", "x"),
        ("USE_EXPAND", "VIDEO_CARDS"),
        ("FEATURES", "probe-feature"),
        ("PORTAGE_TMPDIR", "/tmp/probe"),
        ("DISTDIR", "/d"),
        ("PATH", "/bin"),
        ("D", "/d"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let out = match_package_env_vars(
        &[("dev-libs/penvccpkg".to_string(), vars)],
        "dev-libs/penvccpkg-1.0:0/0",
        &profile_only,
        &[],
        &[],
    );
    let keys: Vec<&str> = out.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(
        keys,
        vec![
            "CC",
            "CXX",
            "CPP",
            "AR",
            "NM",
            "RANLIB",
            "LD",
            "RUSTFLAGS",
            "CGO_CFLAGS",
            "GOFLAGS",
            "NINJAOPTS",
            "COMMON_FLAGS",
            "INSTALL_MASK",
            "PORTAGE_NICENESS",
            "__PROBE_LOCAL",
        ]
    );
    assert_eq!(
        out.iter().find(|(k, _)| k == "CC").map(|(_, v)| v.as_str()),
        Some("clang")
    );
}

/// Incrementals fold `[lower layers, pkg, calling-env]` with `-tok`
/// pruning and a sorted union; the calling env folds last.
#[test]
fn package_env_incrementals_fold_onto_the_base_like_regenerate() {
    let cpv = "dev-libs/penvccpkg-1.0:0/0";
    let base = vec![(
        "ENV_UNSET".to_string(),
        "BASE_UNSET PROFILE_UNSET".to_string(),
    )];
    let one_file = |v: &str| {
        vec![(
            "dev-libs/penvccpkg".to_string(),
            vec![("ENV_UNSET".to_string(), v.to_string())],
        )]
    };
    let out = match_package_env_vars(&one_file("-PROFILE_UNSET PKG_UNSET"), cpv, &[], &base, &[]);
    assert_eq!(
        out,
        vec![("ENV_UNSET".to_string(), "BASE_UNSET PKG_UNSET".to_string())]
    );
    let out = match_package_env_vars(&one_file("-* ONLY"), cpv, &[], &base, &[]);
    assert_eq!(out, vec![("ENV_UNSET".to_string(), "ONLY".to_string())]);
    let two_files = vec![(
        "dev-libs/penvccpkg".to_string(),
        vec![
            ("ENV_UNSET".to_string(), "ONE".to_string()),
            ("ENV_UNSET".to_string(), "TWO".to_string()),
        ],
    )];
    let out = match_package_env_vars(&two_files, cpv, &[], &[], &[]);
    assert_eq!(out, vec![("ENV_UNSET".to_string(), "ONE TWO".to_string())]);
    let calling = vec![("ENV_UNSET".to_string(), "-PKG_UNSET".to_string())];
    let out = match_package_env_vars(&one_file("PKG_UNSET"), cpv, &[], &base, &calling);
    assert_eq!(
        out,
        vec![(
            "ENV_UNSET".to_string(),
            "BASE_UNSET PROFILE_UNSET".to_string()
        )]
    );
    let calling = vec![("ENV_UNSET".to_string(), "KEEP".to_string())];
    let out = match_package_env_vars(&one_file("-KEEP PKG_UNSET"), cpv, &[], &base, &calling);
    assert_eq!(
        out,
        vec![(
            "ENV_UNSET".to_string(),
            "BASE_UNSET KEEP PKG_UNSET PROFILE_UNSET".to_string()
        )]
    );
}

/// Scalars are set, not appended: a later file replaces, an empty
/// value blanks the variable, and a non-matching atom adds nothing.
#[test]
fn package_env_scalars_last_wins_and_empty_blanks() {
    let cpv = "dev-libs/penvccpkg-1.0:0/0";
    let files = vec![
        (
            "dev-libs/otherpkg".to_string(),
            vec![("CC".to_string(), "not-me".to_string())],
        ),
        (
            "dev-libs/penvccpkg".to_string(),
            vec![
                ("CC".to_string(), "first".to_string()),
                ("CC".to_string(), String::new()),
                ("CXX".to_string(), "clang++".to_string()),
            ],
        ),
    ];
    let out = match_package_env_vars(&files, cpv, &[], &[], &[]);
    assert_eq!(
        out,
        vec![
            ("CC".to_string(), String::new()),
            ("CXX".to_string(), "clang++".to_string()),
        ]
    );
}

/// A package.env scalar is dropped when the calling environment
/// carries the same key, so the caller-layered value wins.
#[test]
fn package_env_scalar_loses_to_the_calling_environment() {
    let cpv = "dev-libs/penvccpkg-1.0:0/0";
    let files = vec![(
        "dev-libs/penvccpkg".to_string(),
        vec![
            ("CFLAGS".to_string(), "-Os -march=pkg".to_string()),
            ("CC".to_string(), "pkg-cc".to_string()),
        ],
    )];
    let calling = vec![("CFLAGS".to_string(), "-O2 -pipe".to_string())];
    let out = match_package_env_vars(&files, cpv, &[], &[], &calling);
    assert_eq!(out, vec![("CC".to_string(), "pkg-cc".to_string())]);
}

/// The raw single-key matchers behind the `PORTUALE_COMPUTED`
/// recomputes: scalars replace, incrementals append, other keys add nothing.
#[test]
fn package_env_raw_matchers_follow_the_container_semantics() {
    let cpv = "dev-libs/penvccpkg-1.0:0/0";
    let files = vec![
        (
            "dev-libs/otherpkg".to_string(),
            vec![
                ("FEATURES".to_string(), "not-me".to_string()),
                ("PORTAGE_TMPDIR".to_string(), "/not-me".to_string()),
            ],
        ),
        (
            "dev-libs/penvccpkg".to_string(),
            vec![
                ("FEATURES".to_string(), "ONE".to_string()),
                ("PORTAGE_TMPDIR".to_string(), "/first".to_string()),
                ("CC".to_string(), "ignored".to_string()),
            ],
        ),
        (
            "dev-libs/penvccpkg".to_string(),
            vec![
                ("FEATURES".to_string(), "TWO".to_string()),
                ("PORTAGE_TMPDIR".to_string(), "/second".to_string()),
            ],
        ),
    ];
    assert_eq!(
        match_package_env_scalar_raw(&files, cpv, "PORTAGE_TMPDIR"),
        Some("/second".to_string())
    );
    assert_eq!(
        match_package_env_incremental_raw(&files, cpv, "FEATURES"),
        "ONE TWO".to_string()
    );
    assert_eq!(match_package_env_scalar_raw(&files, cpv, "MISSING"), None);
    assert_eq!(
        match_package_env_incremental_raw(&files, cpv, "MISSING"),
        String::new()
    );
    assert_eq!(
        match_package_env_scalar_raw(&files, "dev-libs/other-1.0:0/0", "PORTAGE_TMPDIR"),
        None
    );
}

/// The slot text -> `cat/pf:slot/sub` identity used when there is no graph
/// entry (vdb entries, fetch/pretend targets).
#[test]
fn cpv_slot_from_slot_follows_the_match_identity_shape() {
    assert_eq!(
        cpv_slot_from_slot("dev-libs/a-1", "0/2"),
        "dev-libs/a-1:0/2"
    );
    assert_eq!(cpv_slot_from_slot("dev-libs/a-1", "0"), "dev-libs/a-1:0/0");
    assert_eq!(cpv_slot_from_slot("dev-libs/a-1", ""), "dev-libs/a-1:0/0");
    assert_eq!(
        cpv_slot_from_slot("dev-libs/a-1", " 3 \n"),
        "dev-libs/a-1:3/3"
    );
}
