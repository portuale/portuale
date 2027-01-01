use super::*;

/// A scratch `main`/`overlay` pair whose `overlay/cat-a/pkg` is a symlink to
/// `main/cat-b/pkg`, with one real md5-cache entry per repo. The overlay is
/// thin, like a crossdev overlay, so the merge needs no tree Manifest.
fn symlinked_package_repos(tmp: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    use md5::Digest as _;
    let main = tmp.join("main");
    let target = main.join("cat-b/pkg");
    fs::create_dir_all(&target).unwrap();
    fs::create_dir_all(main.join("profiles")).unwrap();
    fs::write(main.join("profiles/repo_name"), "main\n").unwrap();
    let ebuild_text = "EAPI=8\nDESCRIPTION=\"symlinked package\"\nSLOT=\"0\"\n\
                       KEYWORDS=\"amd64\"\nS=\"${WORKDIR}\"\n\
                       src_install() {\n\
                       \t{ echo \"CATEGORY=${CATEGORY}\";\n\
                       \t  echo \"PORTAGE_BUILDDIR=${PORTAGE_BUILDDIR}\";\n\
                       \t  echo \"WORKDIR=${WORKDIR}\"; } > \"${T}/phase.txt\"\n\
                       \tdodir /usr/share/pkg\n\
                       \techo marker > \"${D}/usr/share/pkg/marker\"\n\
                       }\n";
    let ebuild = target.join("pkg-1.ebuild");
    fs::write(&ebuild, ebuild_text).unwrap();
    let digest = portage_util::hex_lower(&md5::Md5::digest(ebuild_text.as_bytes()));
    let main_cache = main.join("metadata/md5-cache/cat-b");
    fs::create_dir_all(&main_cache).unwrap();
    fs::write(
        main_cache.join("pkg-1"),
        format!("EAPI=8\nKEYWORDS=amd64\nSLOT=0\n_md5_={digest}\n"),
    )
    .unwrap();

    let overlay = tmp.join("overlay");
    fs::create_dir_all(overlay.join("profiles")).unwrap();
    fs::create_dir_all(overlay.join("metadata")).unwrap();
    fs::create_dir_all(overlay.join("cat-a")).unwrap();
    fs::write(overlay.join("profiles/repo_name"), "overlay\n").unwrap();
    fs::write(
        overlay.join("metadata/layout.conf"),
        "masters = main\nthin-manifests = true\n",
    )
    .unwrap();
    std::os::unix::fs::symlink("../../main/cat-b/pkg", overlay.join("cat-a/pkg")).unwrap();
    let overlay_cache = overlay.join("metadata/md5-cache/cat-a");
    fs::create_dir_all(&overlay_cache).unwrap();
    fs::write(
        overlay_cache.join("pkg-1"),
        format!("EAPI=8\nKEYWORDS=amd64\nSLOT=0\n_md5_={digest}\n"),
    )
    .unwrap();
    (main, overlay)
}

/// A source merge of a symlinked package directory builds and installs
/// under the overlay category: phase `CATEGORY`, the work directory and the
/// VDB key all say `cat-a`, and no `cat-b` entry appears.
#[test]
fn run_source_merge_installs_a_symlinked_package_under_the_overlay_category() {
    let tmp = TempDir::new("emerge-build-test-symlinked-package");
    let _ = fs::remove_dir_all(&tmp);
    let (_main, overlay) = symlinked_package_repos(&tmp);
    let repos = vec![RepoConfig {
        name: "overlay".to_string(),
        location: overlay.clone(),
        priority: 1,
        is_main: false,
        masters: vec![tmp.join("main")],
        eclass_overrides: Vec::new(),
        profile_formats: vec![],
        cache_formats: vec![],
        aliases: vec![],
        sync_type: None,
        sync_uri: None,
        volatile: false,
        module_specific_options: vec![],
    }];
    let config_root = fixtures_root();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let mut entry = source_entry(
        "pkg",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    entry.category = "cat-a".into();
    entry.repo_name = Some("overlay".into());

    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        features: "noclean".to_string(),
        ..ebuild_merge::MergeOptions::default()
    };
    run_source_merge(RunSourceMergeArgs {
        entries: &[entry],
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect("the symlinked source merge succeeds");

    let phase = fs::read_to_string(portage_tmpdir.join("portage/cat-a/pkg-1/temp/phase.txt"))
        .expect("the phase file lives under the overlay category");
    assert!(phase.contains("CATEGORY=cat-a"), "{phase}");
    assert!(
        phase.contains("PORTAGE_BUILDDIR=") && phase.contains("portage/cat-a/pkg-1"),
        "{phase}"
    );
    assert!(
        phase.contains("WORKDIR=") && phase.contains("portage/cat-a/pkg-1/work"),
        "{phase}"
    );
    assert!(
        root.join("var/db/pkg/cat-a/pkg-1").is_dir(),
        "the VDB key must use the overlay category"
    );
    assert!(
        !root.join("var/db/pkg/cat-b/pkg-1").exists(),
        "no main-tree VDB key may be created"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// A source merge with a resolved config threads the full effective `USE`, the
/// resolved (folded) `FEATURES`, and the entry's `SLOT` into the phase, under
/// **both** backends. Expected value from Portage source.
#[allow(clippy::field_reassign_with_default)]
#[test]
fn source_merge_with_resolved_config_threads_use_and_slot_into_the_phase() {
    for (shell, label) in [
        (ebuild_phases::ShellBackend::Bash, "bash"),
        (ebuild_phases::ShellBackend::Brush, "brush"),
    ] {
        let config_root = fixtures_root();
        let repos = find_repos(&config_root).unwrap();
        let root = tempdir();
        let distdir = tempdir();
        let portage_tmpdir = tempdir();
        let mut config = portage_profile::Config::default();
        config.use_tokens = vec!["abi_x86_64 amd64 elibc_glibc kernel_linux".to_string()];
        config.iuse_effective = ["abi_x86_64", "amd64", "elibc_glibc", "kernel_linux"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let mut config_env = config.clone();
        config_env.other_vars.insert(
            "FEATURES".to_string(),
            "resolved features token".to_string(),
        );
        let mut options = ebuild_merge::MergeOptions {
            distdir: distdir.path().to_path_buf(),
            config_root: config_root.clone(),
            shell,
            ..ebuild_merge::MergeOptions::default()
        };
        options.build_env = portage_profile::phase_environ(&config_env, None);
        options.resolved_config = Some(std::sync::Arc::new(config));
        // The `${T}`/`build-info` files asserted below are the subject; keep
        // the builddir via `FEATURES=noclean` (the default post-merge clean
        // is pinned separately).
        options.features = "noclean".to_string();

        let entries = vec![source_entry(
            "phaseenvpkg",
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )];
        run_source_merge(RunSourceMergeArgs {
            entries: &entries,
            repos: &repos,
            root: &root,
            portage_tmpdir: &portage_tmpdir,
            options: &options,
            keep_going: false,
            buildpkg: None,
            buildpkg_exclude: &[],
            jobs: 1,
            load_average: None,
            capture_log: false,
            mode: StatusMode::for_tests(),
        })
        .unwrap_or_else(|e| panic!("{label}: source merge succeeds: {e}"));

        let keep = root.join("var/lib/phaseenvtest/.keep_dev-libs_phaseenvpkg-0");
        assert!(
            keep.exists(),
            "{label}: keepdir marker missing: {}",
            keep.display()
        );
        let t_dir = portage_tmpdir.join("portage/dev-libs/phaseenvpkg-1.0/temp");
        assert_eq!(
            fs::read_to_string(t_dir.join("phase-env-use.txt")).unwrap(),
            "USE=abi_x86_64 amd64 elibc_glibc kernel_linux\n",
            "{label}: USE"
        );
        assert_eq!(
            fs::read_to_string(t_dir.join("phase-env-slot.txt")).unwrap(),
            "SLOT=0\n",
            "{label}: SLOT"
        );
        assert_eq!(
            fs::read_to_string(t_dir.join("phase-env-features.txt")).unwrap(),
            "FEATURES=resolved features token\n",
            "{label}: the resolved FEATURES must win over the raw process-env base"
        );
        let build_use = fs::read_to_string(
            portage_tmpdir.join("portage/dev-libs/phaseenvpkg-1.0/build-info/USE"),
        )
        .expect("build-info/USE should be written by the real __dyn_install");
        assert_eq!(
            build_use.trim(),
            "abi_x86_64 amd64 elibc_glibc kernel_linux",
            "{label}: build-info/USE"
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&portage_tmpdir);
    }
}

/// `envdreload-a` installs `/etc/env.d/99envdreload`; `envdreload-b`, built
/// afterwards in the same run, must see the variable in its `src_install`.
/// Expected value from Portage source.
#[allow(clippy::field_reassign_with_default)]
#[test]
fn source_merge_second_package_sees_env_d_installed_by_the_first() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let mut config = portage_profile::Config::default();
    config.use_tokens = vec!["amd64".to_string()];
    config.iuse_effective = ["amd64"].iter().map(|s| s.to_string()).collect();
    config.envd_eroot = root.path().to_path_buf();
    let mut options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    options.build_env = run_wide_phase_env(&config);
    options.resolved_config = Some(std::sync::Arc::new(config));
    options.features = "noclean".to_string();
    let entries = vec![
        source_entry(
            "envdreload-a",
            PretendOutcome::New {
                version: "1.0".into(),
            },
        ),
        source_entry(
            "envdreload-b",
            PretendOutcome::New {
                version: "1.0".into(),
            },
        ),
    ];
    run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect("source merge succeeds");
    let seen = portage_tmpdir.join("portage/dev-libs/envdreload-b-1.0/temp/envdreload-seen.txt");
    assert_eq!(fs::read_to_string(seen).unwrap(), "ENVDRELOAD_VAR=1\n");
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// A two-entry merge with `CONFIG_PROTECT` from the config: `cfgprotlate-a`
/// installs an `env.d` entry adding a `CONFIG_PROTECT` path and `cfgprotlate-b`
/// installs over locally modified copies. Both local files must survive with
/// `._cfg0000_*` siblings. Expected value from Portage in the bed image.
#[allow(clippy::field_reassign_with_default)]
#[test]
fn source_merge_protects_the_config_fold_and_env_d_added_paths() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    for (dir, name) in [("usr/share/cfgprotme", "x"), ("usr/share/cfgprotlate", "y")] {
        fs::create_dir_all(root.join(dir)).unwrap();
        fs::write(root.join(dir).join(name), "local\n").unwrap();
    }
    let mut config = portage_profile::Config::default();
    config.use_tokens = vec!["amd64".to_string()];
    config.iuse_effective = ["amd64"].iter().map(|s| s.to_string()).collect();
    config.envd_eroot = root.path().to_path_buf();
    config.incremental_sources.insert(
        "CONFIG_PROTECT".to_string(),
        vec![vec!["/etc".to_string(), "/usr/share/cfgprotme".to_string()]],
    );
    let mut options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    options.apply_config_protect(&config);
    options.build_env = run_wide_phase_env(&config);
    options.resolved_config = Some(std::sync::Arc::new(config));
    options.features = "noclean".to_string();
    let entries = ["cfgprotlate-a", "cfgprotlate-b"].map(|p| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    });
    run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect("source merge succeeds");
    let read = |p: &str| fs::read_to_string(root.join(p)).unwrap_or_else(|e| format!("<{e}>"));
    assert_eq!(read("usr/share/cfgprotme/x"), "local\n");
    assert_eq!(read("usr/share/cfgprotme/._cfg0000_x"), "from-package\n");
    assert_eq!(read("usr/share/cfgprotlate/y"), "local\n");
    assert_eq!(read("usr/share/cfgprotlate/._cfg0000_y"), "from-package\n");
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// A variable the ebuild `unset` in an earlier phase stays unset in later
/// phases: `unsetcflagspkg`'s `src_compile` unsets `CFLAGS`, so no vdb `CFLAGS`
/// row is written while `CXXFLAGS` (never unset) keeps its row as the control.
/// Expected value from Portage source.
#[allow(clippy::field_reassign_with_default)]
#[test]
fn source_merge_omits_a_vdb_aux_file_the_ebuild_unset_in_an_earlier_phase() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let mut options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        shell: ebuild_phases::ShellBackend::Bash,
        ..ebuild_merge::MergeOptions::default()
    };
    // Point `PORTAGE_GRPNAME` at this process's own gid, so the per-phase
    // `chgrp` of `${T}/environment` is a permitted no-op instead of a
    // per-phase "Operation not permitted" line on harness stderr.
    let gid = unsafe { libc::getegid() };
    options.build_env = vec![
        ("CFLAGS".to_string(), "-O2 -pipe".to_string()),
        ("CXXFLAGS".to_string(), "-O2 -pipe".to_string()),
        ("PORTAGE_GRPNAME".to_string(), gid.to_string()),
    ];
    // Keep the builddir (`FEATURES=noclean`): the observed `${T}` file is
    // copied into the merged image, and the vdb read below happens on the
    // final tree.
    options.features = "noclean".to_string();

    let entries = vec![source_entry(
        "unsetcflagspkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    )];
    run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect("source merge succeeds");

    let observed = fs::read_to_string(root.join("usr/share/unsetcflagspkg/unset-observed.txt"))
        .expect("the install phase ran and merged its observation");
    assert_eq!(
        observed, "CFLAGS=<unset>\nCXXFLAGS=-O2 -pipe\n",
        "src_install must still see the `unset CFLAGS` from src_compile (bug #189417)"
    );

    let vdb = root.join("var/db/pkg/dev-libs/unsetcflagspkg-1.0");
    assert!(
        !vdb.join("CFLAGS").exists(),
        "#160: real omits the vdb CFLAGS row its ebuild unset"
    );
    assert_eq!(
        fs::read_to_string(vdb.join("CXXFLAGS")).unwrap().trim(),
        "-O2 -pipe",
        "an aux file the package still has a value for must stay"
    );

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// A byte-identical installed file survives a re-merge when the ebuild's
/// `pkg_preinst` helper is gated on `REPLACING_VERSIONS`: the preinst returns
/// early and the destination keeps its inode. Expected value from Portage source.
#[test]
fn reinstall_leaves_a_byte_identical_file_a_preinst_helper_would_remove() {
    use std::os::unix::fs::MetadataExt;

    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let merge = |outcome: PretendOutcome| {
        run_source_merge(RunSourceMergeArgs {
            entries: &[source_entry("identicalownerpkg", outcome)],
            repos: &repos,
            root: &root,
            portage_tmpdir: &portage_tmpdir,
            options: &options,
            keep_going: false,
            buildpkg: None,
            buildpkg_exclude: &[],
            jobs: 1,
            load_average: None,
            capture_log: false,
            mode: StatusMode::for_tests(),
        })
        .expect("merge succeeds");
    };

    // First merge: no same-slot instance yet, so the fixture's preinst
    // `rm` is a no-op and the image's file lands.
    merge(PretendOutcome::New {
        version: "4".into(),
    });
    let dest = root.join("usr/share/identicalownerpkg/identical.txt");
    let before = fs::symlink_metadata(&dest)
        .expect("the fixture installed its file")
        .ino();

    // Re-merge the same version: `REPLACING_VERSIONS=4` is set for the
    // preinst, the fixture returns early, and the byte-identical
    // destination is left in place (same inode, same owner).
    merge(PretendOutcome::Reinstall {
        version: "4".into(),
        changed_flags: vec![],
        deps_changed: false,
        slot_changed: false,
        rebuilt_binary: true,
        new_repo: false,
        slot_operator_rebuild: false,
    });
    let after = fs::symlink_metadata(&dest).expect("still installed").ino();
    assert_eq!(
        before, after,
        "#158: a byte-identical file must keep its inode (and owner) through a re-merge"
    );

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

#[test]
fn run_source_merge_builds_and_merges_a_new_package_end_to_end() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();

    // `samepkg` is already installed, so it is skipped silently.
    let entries = vec![
        source_entry(
            "samepkg",
            PretendOutcome::AlreadyInstalled {
                version: "1.0".into(),
            },
        ),
        source_entry(
            "packagepkg",
            PretendOutcome::New {
                version: "1.0".into(),
            },
        ),
    ];

    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect("source merge succeeds");

    assert_eq!(
        fs::read_to_string(root.join("usr/share/packagepkg/hello.txt"))
            .unwrap()
            .trim(),
        "hello from packagepkg"
    );
    let vdb = root.join("var/db/pkg/dev-libs/packagepkg-1.0");
    assert!(vdb.join("CONTENTS").is_file());
    assert_eq!(
        fs::read_to_string(vdb.join("RDEPEND")).unwrap().trim(),
        "dev-libs/samepkg"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// `merge_one_source_entry` pre-cleans before every build: with a stale
/// `.installed` marker and a tampered `${D}` left by an earlier build (kept via
/// `noclean`), the next run must discard them and rebuild. Expected value from
/// Portage source.
#[test]
fn source_merge_pre_cleans_a_stale_installed_image() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();
    let entry = source_entry(
        "packagepkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );

    // First merge with noclean: the build state survives.
    let options = ebuild_merge::MergeOptions {
        features: "noclean".to_string(),
        ..ebuild_merge::MergeOptions::default()
    };
    merge_one_source_entry(MergeOneSourceEntryArgs {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        buildpkg: None,
        progress: mrg_director::MergeProgress::single(),
        display: &StatusDisplay::for_tests(),
        skip_pretend: false,
    })
    .expect("first merge succeeds");
    let builddir = portage_tmpdir.join("portage/dev-libs/packagepkg-1.0");
    assert!(
        builddir.join(".installed").exists(),
        "noclean must keep the first build's state"
    );

    // Tamper: replace the image file with a stale one, keeping the
    // `.installed` marker -- the state the missing pre-clean treated as
    // "already built".
    let image = builddir.join("image/usr/share/packagepkg");
    std::fs::remove_file(image.join("hello.txt")).unwrap();
    std::fs::write(image.join("stale.txt"), "stale\n").unwrap();

    // Second merge, no noclean: the pre-clean drops the stale state, so
    // `install` really re-runs.
    let options = ebuild_merge::MergeOptions {
        features: "sandbox".to_string(),
        ..ebuild_merge::MergeOptions::default()
    };
    merge_one_source_entry(MergeOneSourceEntryArgs {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        buildpkg: None,
        progress: mrg_director::MergeProgress::single(),
        display: &StatusDisplay::for_tests(),
        skip_pretend: false,
    })
    .expect("second merge succeeds");
    assert!(root.join("usr/share/packagepkg/hello.txt").is_file());
    assert!(
        !root.join("usr/share/packagepkg/stale.txt").exists(),
        "the stale image must not be merged"
    );

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

#[test]
fn run_build_scheduler_builds_two_leaves_in_parallel_then_the_parent() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();

    // schedparent depends on both leaves; the scheduler builds the leaves
    // first (concurrently under jobs=2) and the parent only after both merge.
    let leaf_a = source_entry(
        "schedleaf-a",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let mut leaf_a = leaf_a;
    leaf_a.required_by = vec![("dev-libs".into(), "schedparent".into())];
    let mut leaf_b = source_entry(
        "schedleaf-b",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    leaf_b.required_by = vec![("dev-libs".into(), "schedparent".into())];
    let parent = source_entry(
        "schedparent",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let entries = vec![leaf_a, leaf_b, parent];

    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 2,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect("parallel source merge succeeds");

    for pkg in ["schedleaf-a-1.0", "schedleaf-b-1.0", "schedparent-1.0"] {
        assert!(
            root.join(format!("var/db/pkg/dev-libs/{pkg}/CONTENTS"))
                .is_file(),
            "{pkg} should be merged"
        );
    }
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

#[test]
fn run_build_scheduler_with_a_high_load_average_never_throttles() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();

    let mut leaf_a = source_entry(
        "schedleaf-a",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    leaf_a.required_by = vec![("dev-libs".into(), "schedparent".into())];
    let mut leaf_b = source_entry(
        "schedleaf-b",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    leaf_b.required_by = vec![("dev-libs".into(), "schedparent".into())];
    let parent = source_entry(
        "schedparent",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let entries = vec![leaf_a, leaf_b, parent];

    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    // A load average of 1e9 can never be exceeded, so the throttle is a
    // no-op and every package still builds and merges.
    run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 2,
        load_average: Some(1e9),
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect("high --load-average must not stall the scheduler");
    for pkg in ["schedleaf-a-1.0", "schedleaf-b-1.0", "schedparent-1.0"] {
        assert!(
            root.join(format!("var/db/pkg/dev-libs/{pkg}/CONTENTS"))
                .is_file()
        );
    }
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

#[test]
fn run_build_scheduler_keep_going_skips_a_failed_builds_dependents() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();

    // schedbad's install fails; schedbaddep depends on it (must be skipped);
    // schedok is independent (must still merge).
    let mut bad = source_entry(
        "schedbad",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    bad.required_by = vec![("dev-libs".into(), "schedbaddep".into())];
    let baddep = source_entry(
        "schedbaddep",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let ok = source_entry(
        "schedok",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let entries = vec![bad, baddep, ok];

    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let err = run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: true,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 2,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect_err("a failed build must make the whole run fail under --keep-going");
    assert!(is_reported_failure(&err.message), "{err}");

    assert!(
        root.join("var/db/pkg/dev-libs/schedok-1.0/CONTENTS")
            .is_file(),
        "the independent schedok must still merge"
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/schedbaddep-1.0").exists(),
        "schedbaddep depends on the failed schedbad and must be skipped"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

#[test]
fn a_hard_failure_lets_running_builds_finish_and_merges_them() {
    // Without `--keep-going`, a failure stops new dispatch but running builds
    // finish and merge. `schedbad` fails almost instantly, `schedcycb` builds
    // for two seconds, and `schedok` waits for a slot that must not open.
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();

    let bad = source_entry(
        "schedbad",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let running = source_entry(
        "schedcycb",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let later = source_entry(
        "schedok",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let entries = vec![bad, running, later];

    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let err = run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 2,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect_err("schedbad's own failure must fail the whole run");
    assert!(is_reported_failure(&err.message), "{err}");
    assert!(
        root.join("var/db/pkg/dev-libs/schedcycb-1.0/CONTENTS")
            .is_file(),
        "the running schedcycb build must finish and merge"
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/schedbad-1.0").exists(),
        "the failed schedbad must not merge"
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/schedok-1.0").exists(),
        "no new build may start after the failure"
    );

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

#[test]
fn run_source_merge_rejects_a_binary_entry() {
    // The error is raised before any execution, so nonexistent paths are
    // safe here.
    let bogus = PathBuf::from("/nonexistent/does/not/exist");
    let options = ebuild_merge::MergeOptions::default();

    let mut binary = source_entry(
        "packagepkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    binary.source = CandidateSource::Binary;
    let err = run_source_merge(RunSourceMergeArgs {
        entries: &[binary],
        repos: &[],
        root: &bogus,
        portage_tmpdir: &bogus,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .unwrap_err();
    assert!(err.message.contains("binary package"), "{err}");
}

#[test]
fn run_merge_loop_without_keep_going_stops_at_the_first_failure() {
    let a = source_entry(
        "aaa",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    let b = source_entry(
        "bbb",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    let mut seen: Vec<String> = Vec::new();
    // No resume list under this fresh root, so the per-merge shrink
    // is a silent no-op.
    let root = tempdir();
    let no_paths = |_: &GraphEntry| None;
    let report = FailReport {
        root: &root,
        source_paths: &no_paths,
        features: String::new(),
        quiet: false,
        background: false,
        quiet_fail: false,
        implicit_iuse: Default::default(),
    };
    let err = run_merge_loop(&[a, b], false, &report, |_, e, _| {
        seen.push(e.package.clone());
        Err(format!("{} boom", e.package))
    })
    .unwrap_err();
    assert_eq!(err.message, "aaa boom");
    assert_eq!(seen, vec!["aaa".to_string()]);
}

#[test]
fn run_merge_loop_keep_going_skips_the_failed_packages_transitive_dependents() {
    // dep <- mid <- top   (top depends on mid depends on dep);
    // `other` is independent. `dep` fails, so `mid` and `top` are
    // dropped, `other` still merges, and the combined Err names all.
    let mut dep = source_entry(
        "dep",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    dep.required_by = vec![("dev-libs".into(), "mid".into())];
    let mut mid = source_entry(
        "mid",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    mid.required_by = vec![("dev-libs".into(), "top".into())];
    let top = source_entry(
        "top",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    let other = source_entry(
        "other",
        PretendOutcome::New {
            version: "1".into(),
        },
    );

    let mut merged: Vec<String> = Vec::new();
    // No resume list under this fresh root, so the per-merge shrink
    // is a silent no-op.
    let root = tempdir();
    let no_paths = |_: &GraphEntry| None;
    let report = FailReport {
        root: &root,
        source_paths: &no_paths,
        features: String::new(),
        quiet: false,
        background: false,
        quiet_fail: false,
        implicit_iuse: Default::default(),
    };
    let err = run_merge_loop(&[dep, mid, top, other], true, &report, |_, e, _| {
        if e.package == "dep" {
            return Err("dep boom".into());
        }
        merged.push(e.package.clone());
        Ok(())
    })
    .unwrap_err();

    assert_eq!(merged, vec!["other".to_string()]);
    // The failure is not a phase failure, so it is returned for the `emerge:`
    // line; the dropped dependents are announced, not folded into the message.
    assert_eq!(err.message, "dep boom");
}

#[test]
fn run_merge_loop_after_pretend_drops_the_failed_package_and_dependents() {
    let mut bad = source_entry(
        "bad",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    bad.required_by = vec![("dev-libs".into(), "child".into())];
    let child = source_entry(
        "child",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    let good = source_entry(
        "good",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    let root = tempdir();
    let no_paths = |_: &GraphEntry| None;
    let report = FailReport {
        root: &root,
        source_paths: &no_paths,
        features: String::new(),
        quiet: false,
        background: false,
        quiet_fail: false,
        implicit_iuse: Default::default(),
    };
    let mut merged: Vec<String> = Vec::new();
    let err = run_merge_loop_after_pretend(
        &[bad, child, good],
        true,
        &report,
        &[(0, "bad: pkg_pretend failed (1)".into())],
        |_, e, _| {
            merged.push(e.package.clone());
            Ok(())
        },
    )
    .unwrap_err();
    assert_eq!(merged, vec!["good".to_string()]);
    assert_eq!(err.message, "bad: pkg_pretend failed (1)");
}

/// A real `@world` plan holds every installed package the deep walk touched, so
/// `required_by` chains run through rows that are not part of the merge. A failed
/// upgrade must drop only the packages that themselves merge *and* depend on it
/// (directly or through other merging rows); an installed row that depends on it
/// keeps its old, working copy and drags nothing else down.
///
/// Field case, run 2026-12-04T10:00:07: `openmp` failed, its installed parents
/// (`portage-utils`, `llama-cpp`, ...) pulled in 2066 of 2229 rows, and every
/// independent merging package (`noto`, `xapian`, `firefox`, ...) was dropped.
fn installed_row(package: &str, required_by: &[&str]) -> GraphEntry {
    let mut entry = source_entry(
        package,
        PretendOutcome::AlreadyInstalled {
            version: "1".into(),
        },
    );
    entry.required_by = required_by
        .iter()
        .map(|p| ("dev-libs".to_string(), (*p).to_string()))
        .collect();
    entry
}

#[test]
fn run_merge_loop_keep_going_does_not_drop_through_an_installed_row() {
    // bad <- installed (already satisfied, not merging) <- unrelated (merging).
    // `unrelated` needs `installed`, which keeps its old copy: it must merge.
    let mut bad = source_entry(
        "bad",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    bad.required_by = vec![("dev-libs".into(), "installed".into())];
    let installed = installed_row("installed", &["unrelated"]);
    let unrelated = source_entry(
        "unrelated",
        PretendOutcome::New {
            version: "1".into(),
        },
    );

    let mut merged: Vec<String> = Vec::new();
    let root = tempdir();
    let no_paths = |_: &GraphEntry| None;
    let report = FailReport {
        root: &root,
        source_paths: &no_paths,
        features: String::new(),
        quiet: false,
        background: false,
        quiet_fail: false,
        implicit_iuse: Default::default(),
    };
    let _ = run_merge_loop(&[bad, installed, unrelated], true, &report, |_, e, _| {
        if e.package == "bad" {
            return Err("bad boom".into());
        }
        merged.push(e.package.clone());
        Ok(())
    });

    assert!(
        merged.contains(&"unrelated".to_string()),
        "`unrelated` only depends on an installed row and must still merge; merged: {merged:?}"
    );
}

#[test]
fn run_merge_loop_keep_going_drops_only_dependents_the_installed_copy_cannot_serve() {
    // `bad` is an upgrade 1 -> 2 that fails, so version 1 stays installed. Portage's
    // resume (`_resume_depgraph`) keeps a dependent whose atom the installed copy
    // meets and drops one that needs the new version. Observed in the field: `lldb`
    // was kept and tried by Portage while `openmp` had failed.
    let edge = |atom: &str| portage_repo::DepEdge {
        atom: atom.into(),
        evaluated: atom.into(),
        category: "dev-libs".into(),
        package: "bad".into(),
        priority: portage_repo::DepPriority {
            runtime: true,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 0,
        walk_chosen: false,
    };
    let mut bad = source_entry(
        "bad",
        PretendOutcome::Upgrade {
            from: "1".into(),
            to: "2".into(),
        },
    );
    bad.required_by = vec![
        ("dev-libs".into(), "served".into()),
        ("dev-libs".into(), "needsnew".into()),
    ];
    let mut served = source_entry(
        "served",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    served.deps = vec![edge(">=dev-libs/bad-1")];
    let mut needsnew = source_entry(
        "needsnew",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    needsnew.deps = vec![edge(">=dev-libs/bad-2")];

    let mut merged: Vec<String> = Vec::new();
    let root = tempdir();
    // The resume consults the vdb, so the root must hold the `1` copy the
    // failed upgrade would have replaced.
    let vdb = root.join("var/db/pkg/dev-libs/bad-1");
    fs::create_dir_all(&vdb).unwrap();
    for (name, value) in [
        ("SLOT", "0/1"),
        ("repository", "testrepo"),
        ("USE", ""),
        ("IUSE", ""),
    ] {
        fs::write(vdb.join(name), value).unwrap();
    }
    let no_paths = |_: &GraphEntry| None;
    let report = FailReport {
        root: &root,
        source_paths: &no_paths,
        features: String::new(),
        quiet: false,
        background: false,
        quiet_fail: false,
        implicit_iuse: Default::default(),
    };
    let _ = run_merge_loop(&[bad, served, needsnew], true, &report, |_, e, _| {
        if e.package == "bad" {
            return Err("bad boom".into());
        }
        merged.push(e.package.clone());
        Ok(())
    });

    assert_eq!(
        merged,
        vec!["served".to_string()],
        "needsnew must be dropped, served kept"
    );
}

#[test]
fn run_build_scheduler_keep_going_does_not_drop_through_an_installed_row() {
    // Same shape through the parallel scheduler: schedbad fails, its installed
    // parent `schedinstalled` is satisfied, and `schedok` (which only needs the
    // installed row) must still build and merge.
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();

    let mut bad = source_entry(
        "schedbad",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    bad.required_by = vec![("dev-libs".into(), "schedinstalled".into())];
    let installed = installed_row("schedinstalled", &["schedok"]);
    let ok = source_entry(
        "schedok",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let entries = vec![bad, installed, ok];

    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let _ = run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: true,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 2,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect_err("the failed schedbad must still fail the run");

    assert!(
        root.join("var/db/pkg/dev-libs/schedok-1.0/CONTENTS")
            .is_file(),
        "schedok only depends on an installed row and must still merge"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

#[test]
fn run_build_scheduler_keep_going_builds_dependents_the_installed_copy_serves() {
    // The upgrade of `schedbad` fails, so 0.9 stays installed. `schedok` waits
    // on that row and accepts 0.9: it must build, not stay behind unnamed.
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let vdb = root.join("var/db/pkg/dev-libs/schedbad-0.9");
    fs::create_dir_all(&vdb).unwrap();
    for (name, value) in [
        ("SLOT", "0"),
        ("repository", "testrepo"),
        ("USE", ""),
        ("IUSE", ""),
    ] {
        fs::write(vdb.join(name), value).unwrap();
    }

    let mut bad = source_entry(
        "schedbad",
        PretendOutcome::Upgrade {
            from: "0.9".into(),
            to: "1.0".into(),
        },
    );
    bad.required_by = vec![("dev-libs".into(), "schedok".into())];
    let mut served = source_entry(
        "schedok",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    served.deps = vec![portage_repo::DepEdge {
        atom: ">=dev-libs/schedbad-0.9".into(),
        evaluated: ">=dev-libs/schedbad-0.9".into(),
        category: "dev-libs".into(),
        package: "schedbad".into(),
        priority: portage_repo::DepPriority {
            buildtime: true,
            ..portage_repo::DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 0,
        walk_chosen: false,
    }];

    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let _ = run_source_merge(RunSourceMergeArgs {
        entries: &[bad, served],
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: true,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 2,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect_err("the failed schedbad must still fail the run");

    assert!(
        root.join("var/db/pkg/dev-libs/schedok-1.0/CONTENTS")
            .is_file(),
        "the installed schedbad-0.9 serves schedok, so it must still merge"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

#[test]
fn a_failed_row_in_a_dependency_cycle_is_not_also_dropped() {
    // `lib` has PDEPEND on `mime`, and `mime` depends on `lib`. When `lib`
    // fails, the walk goes through `mime` back to `lib`: only `mime` is
    // dropped, `lib` is already reported as failed.
    let new = || PretendOutcome::New {
        version: "1".into(),
    };
    let mut lib = source_entry("lib", new());
    lib.required_by = vec![("dev-libs".into(), "mime".into())];
    let mut mime = source_entry("mime", new());
    mime.required_by = vec![("dev-libs".into(), "lib".into())];
    let entries = vec![lib, mime];
    let cp_to_idx = entries
        .iter()
        .enumerate()
        .map(|(i, e)| ((e.category.clone(), e.package.clone()), i))
        .collect();
    let root = tempdir();
    let no_paths = |_: &GraphEntry| None;
    let report = FailReport {
        root: &root,
        source_paths: &no_paths,
        features: String::new(),
        quiet: false,
        background: false,
        quiet_fail: false,
        implicit_iuse: Default::default(),
    };
    let mut skip = std::collections::HashSet::new();
    scheduler_skip_dependents(SchedulerSkipDependentsArgs {
        idx: 0,
        entries: &entries,
        cp_to_idx: &cp_to_idx,
        report: &report,
        skip: &mut skip,
        skipped: &mut Vec::new(),
    });
    let gone = std::collections::HashSet::from([0]);
    assert_eq!(dropped_rows(&skip, &Default::default(), &gone), vec![1]);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn run_merge_loop_keep_going_restarts_the_progress_counter() {
    // bad <- top; `good` is independent. After `bad` fails and `top` is dropped,
    // `good` is the only package left: Portage prints `(1 of 1)`, not `(2 of 3)`.
    let mut bad = source_entry(
        "bad",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    bad.required_by = vec![("dev-libs".into(), "top".into())];
    let good = source_entry(
        "good",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    let top = source_entry(
        "top",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    let root = tempdir();
    let no_paths = |_: &GraphEntry| None;
    let report = FailReport {
        root: &root,
        source_paths: &no_paths,
        features: String::new(),
        quiet: false,
        background: false,
        quiet_fail: false,
        implicit_iuse: Default::default(),
    };
    let mut seen: Vec<(String, usize, usize)> = Vec::new();
    let _ = run_merge_loop(&[bad, good, top], true, &report, |_, e, p| {
        seen.push((e.package.clone(), p.cur, p.max));
        if e.package == "bad" {
            return Err("bad boom".into());
        }
        Ok(())
    });
    assert_eq!(
        seen,
        vec![("bad".to_string(), 1, 3), ("good".to_string(), 1, 1),]
    );
}

#[test]
fn wrap_words_breaks_like_textwrap() {
    // Expected lines are Python 3's `textwrap.wrap(text, width)` (which splits
    // after a hyphen that follows two letters and cuts words longer than a line).
    let cases: [(&str, usize, &[&str]); 8] = [
        (
            "emerge --keep-going: dev-libs/schedbaddep-1.0 for /var/tmp/w0/bt-final1/test_emerge_keep_going_endgame0/root dropped because it requires dev-libs/schedbad",
            75,
            &[
                "emerge --keep-going: dev-libs/schedbaddep-1.0 for /var/tmp/w0/bt-",
                "final1/test_emerge_keep_going_endgame0/root dropped because it requires",
                "dev-libs/schedbad",
            ],
        ),
        (
            "emerge --keep-going: dev-util/top-1 for /var/tmp/b423/root/ dropped because it requires dev-util/bad",
            75,
            &[
                "emerge --keep-going: dev-util/top-1 for /var/tmp/b423/root/ dropped because",
                "it requires dev-util/bad",
            ],
        ),
        (
            "The following 2 packages have failed to build, install, or execute postinst:",
            72,
            &[
                "The following 2 packages have failed to build, install, or execute",
                "postinst:",
            ],
        ),
        (
            "aaaa-bbbb-cccc dddd-eeee-ffff-gggg-hhhh-iiii-jjjj-kkkk-llll-mmmm-nnnn-oooo-pppp-qqqq-rrrr-ssss-tttt-uuuu-vvvv-wwww-xxxx-yyyy zzzz",
            40,
            &[
                "aaaa-bbbb-cccc dddd-eeee-ffff-gggg-hhhh-",
                "iiii-jjjj-kkkk-llll-mmmm-nnnn-oooo-pppp-",
                "qqqq-rrrr-ssss-tttt-uuuu-vvvv-wwww-xxxx-",
                "yyyy zzzz",
            ],
        ),
        (
            "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx tail",
            30,
            &[
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
                "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxx",
                "xxxxxxxxxx tail",
            ],
        ),
        (
            // A word longer than the room left is cut at its last hyphen that
            // fits (`TextWrapper._handle_long_word`), not at the column.
            "emerge --keep-going: dev-libs/schedbaddep-1.0 for /var/tmp/p715-backlog-700-705-2026-11-11-evidence-x/test_emerge_keep_going_endgame0/root/ dropped because it requires dev-libs/schedbad",
            75,
            &[
                "emerge --keep-going: dev-libs/schedbaddep-1.0 for /var/tmp/p715-backlog-",
                "700-705-2026-11-11-evidence-x/test_emerge_keep_going_endgame0/root/ dropped",
                "because it requires dev-libs/schedbad",
            ],
        ),
        ("ab x-y-zz-qq", 6, &["ab", "x-y-", "zz-qq"]),
        ("ab q-r_s tt", 4, &["ab q", "-r_s", "tt"]),
    ];
    for (text, width, expected) in cases {
        assert_eq!(wrap_words(text, width), expected, "{text}");
    }
}

#[test]
fn run_source_merge_upgrade_replaces_the_installed_version() {
    // Merges 1.0 (`New`), then 2.0 (`Upgrade`): 2.0's files land, 1.0's file
    // is unmerged, 1.0's vdb entry is gone, and 1.0's `pkg_prerm`/`pkg_postrm`
    // run from its saved vdb env (each fixture hook appends `<phase>-<PVR>`).
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };

    run_source_merge(RunSourceMergeArgs {
        entries: &[source_entry(
            "binpkgrmpkg",
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )],
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect("1.0 merges");
    run_source_merge(RunSourceMergeArgs {
        entries: &[source_entry(
            "binpkgrmpkg",
            PretendOutcome::Upgrade {
                from: "1.0".into(),
                to: "2.0".into(),
            },
        )],
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect("2.0 upgrade merges");

    assert!(
        root.join("var/db/pkg/dev-libs/binpkgrmpkg-2.0/CONTENTS")
            .is_file()
    );
    assert!(!root.join("var/db/pkg/dev-libs/binpkgrmpkg-1.0").exists());
    assert!(root.join("usr/share/binpkgrmpkg/payload-2.0.txt").is_file());
    assert!(!root.join("usr/share/binpkgrmpkg/payload-1.0.txt").exists());
    assert_eq!(
        fs::read_to_string(root.join("var/lib/binpkgrmpkg.log")).unwrap(),
        "setup-1.0\npreinst-1.0\npostinst-1.0\n\
         setup-2.0\npreinst-2.0\nprerm-1.0\npostrm-1.0\npostinst-2.0\n"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// A `pkg_postinst` that dies after an otherwise successful merge: the vdb
/// entry and files land, the builddir is kept, and the error carries the
/// `Failed to install` endgame instead of `Failed to emerge`. Expected
/// value: `LLM/evidence/2026-10-21-b444` (host `emerge` 3.0.82.2, the
/// lone-postinstfail cell).
fn postinstfail_entry() -> GraphEntry {
    let mut entry = source_entry(
        "postinstfail",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    entry.category = "dev-util".into();
    entry
}

#[test]
fn run_source_merge_postinst_failure_matches_the_portage_endgame() {
    // The fused serial loop (`capture_log: false`), the captured serial
    // split (`capture_log: true`) and the parallel scheduler (`jobs: 2`)
    // share the endgame through `failure.rs`.
    for (jobs, capture_log) in [(1usize, false), (1, true), (2, false)] {
        let config_root = fixtures_root();
        let repos = find_repos(&config_root).unwrap();
        let root = tempdir();
        let distdir = tempdir();
        let portage_tmpdir = tempdir();
        let options = ebuild_merge::MergeOptions {
            distdir: distdir.path().to_path_buf(),
            config_root: config_root.clone(),
            ..ebuild_merge::MergeOptions::default()
        };
        let err = run_source_merge(RunSourceMergeArgs {
            entries: &[postinstfail_entry()],
            repos: &repos,
            root: &root,
            portage_tmpdir: &portage_tmpdir,
            options: &options,
            keep_going: false,
            buildpkg: None,
            buildpkg_exclude: &[],
            jobs,
            load_average: None,
            capture_log,
            mode: StatusMode::for_tests(),
        })
        .expect_err("a dying pkg_postinst must fail the run");
        assert!(
            is_reported_failure(&err.message),
            "jobs={jobs} capture_log={capture_log}: {}",
            err.message
        );
        assert_eq!(
            err.report.postinst_failed,
            vec![("dev-util".to_string(), "postinstfail".to_string())],
            "jobs={jobs} capture_log={capture_log}: the pass report names the postinst failure"
        );

        // The merge landed: vdb entry and files, like Portage's
        // `_postinst_failure` (which only skips the world record, the
        // clean, and the `>>> <cpv> merged.` line).
        assert!(
            root.join("var/db/pkg/dev-util/postinstfail-1/CONTENTS")
                .is_file(),
            "jobs={jobs} capture_log={capture_log}: the vdb entry must land"
        );
        assert!(
            root.join("opt/postinstfail").exists(),
            "jobs={jobs} capture_log={capture_log}: the files must land"
        );
        // The builddir is kept (Portage bug #704866 rule), never cleaned.
        assert!(
            portage_tmpdir
                .join("portage/dev-util/postinstfail-1")
                .is_dir(),
            "jobs={jobs} capture_log={capture_log}: the builddir must be kept"
        );
        // The elog heads the phase file (Portage merges the python-side
        // elog before the shell-side die block), so the `Messages` summary
        // shows `FAILED postinst` first.
        let logging = fs::read_to_string(
            portage_tmpdir.join("portage/dev-util/postinstfail-1/temp/logging/postinst"),
        )
        .expect("logging/postinst is written");
        assert!(
            logging.starts_with("ERROR FAILED postinst:"),
            "jobs={jobs} capture_log={capture_log}: unexpected logging/postinst:\n{logging}"
        );
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&portage_tmpdir);
    }
}

#[test]
fn run_source_merge_postinst_failure_keep_going_merges_dependents() {
    // `postinstfail` <- `postinsttop`, `postinstgood` independent: under
    // `--keep-going` every package still merges (a postinst failure
    // satisfies dependents through the live vdb entry) and only the failed
    // package is reported. Expected value: `LLM/evidence/2026-10-21-b444`
    // (host `emerge` 3.0.82.2, the keep-going cells).
    for jobs in [1usize, 2] {
        let config_root = fixtures_root();
        let repos = find_repos(&config_root).unwrap();
        let root = tempdir();
        let distdir = tempdir();
        let portage_tmpdir = tempdir();
        let options = ebuild_merge::MergeOptions {
            distdir: distdir.path().to_path_buf(),
            config_root: config_root.clone(),
            ..ebuild_merge::MergeOptions::default()
        };
        let mut failed = postinstfail_entry();
        failed.required_by = vec![("dev-util".into(), "postinsttop".into())];
        let mut good = source_entry(
            "postinstgood",
            PretendOutcome::New {
                version: "1".into(),
            },
        );
        good.category = "dev-util".into();
        let mut top = source_entry(
            "postinsttop",
            PretendOutcome::New {
                version: "1".into(),
            },
        );
        top.category = "dev-util".into();
        let entries = vec![failed, good, top];

        let err = run_source_merge(RunSourceMergeArgs {
            entries: &entries,
            repos: &repos,
            root: &root,
            portage_tmpdir: &portage_tmpdir,
            options: &options,
            keep_going: true,
            buildpkg: None,
            buildpkg_exclude: &[],
            jobs,
            load_average: None,
            capture_log: false,
            mode: StatusMode::for_tests(),
        })
        .expect_err("jobs={jobs}: a dying pkg_postinst must fail the run");
        assert!(
            is_reported_failure(&err.message),
            "jobs={jobs}: {}",
            err.message
        );
        assert_eq!(
            err.report.postinst_failed,
            vec![("dev-util".to_string(), "postinstfail".to_string())],
            "jobs={jobs}: the pass report names the postinst failure"
        );
        for pkg in ["postinstfail-1", "postinstgood-1", "postinsttop-1"] {
            assert!(
                root.join(format!("var/db/pkg/dev-util/{pkg}/CONTENTS"))
                    .is_file(),
                "jobs={jobs}: {pkg} must merge"
            );
        }
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&portage_tmpdir);
    }
}

/// The serial loop runs `pkg_pretend` up front, in order, before any
/// build -- like Portage's `_run_pkg_pretend` with `max_jobs=1`. A dying
/// pretend aborts with the reported failure (no `emerge:` line) and
/// nothing builds, exactly like the parallel pass.
#[test]
fn serial_pretend_failure_aborts_before_anything_builds() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let new = |p: &str| {
        source_entry(
            p,
            PretendOutcome::New {
                version: "1.0".into(),
            },
        )
    };
    let entries = vec![new("schedppfail"), new("schedwait")];
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let err = run_source_merge(RunSourceMergeArgs {
        entries: &entries,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        load_average: None,
        capture_log: false,
        mode: StatusMode::for_tests(),
    })
    .expect_err("a dying pretend fails the serial run");
    assert!(
        is_reported_failure(&err.message),
        "serial pretend failure is already reported, like the parallel pass: {}",
        err.message
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/schedppfail-1.0").exists(),
        "nothing merges after a pretend failure"
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/schedwait-1.0").exists(),
        "the slow entry never builds"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// The serial loop runs `pkg_pretend` up front, so the build starts at
/// `setup`. With `skip_pretend: false` a dying pretend fails the entry;
/// with `true` the same entry merges fine (the pass already ran).
#[test]
fn merge_one_source_entry_skip_pretend_skips_a_dying_pretend() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let portage_tmpdir2 = tempdir();
    let entry = source_entry(
        "schedppfail",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let err = merge_one_source_entry(MergeOneSourceEntryArgs {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        buildpkg: None,
        progress: mrg_director::MergeProgress::single(),
        display: &StatusDisplay::for_tests(),
        skip_pretend: false,
    })
    .expect_err("a dying pretend fails without the up-front pass");
    assert!(err.contains("build failed"), "{err}");
    merge_one_source_entry(MergeOneSourceEntryArgs {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir2,
        options: &options,
        buildpkg: None,
        progress: mrg_director::MergeProgress::single(),
        display: &StatusDisplay::for_tests(),
        // The up-front pass already replayed `pretend`: the merge skips it
        // and lands the package.
        skip_pretend: true,
    })
    .expect("skipped pretend merges");
    assert!(
        root.join("var/db/pkg/dev-libs/schedppfail-1.0/CONTENTS")
            .is_file(),
        "the entry merges once pretend is skipped"
    );
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&portage_tmpdir);
}

/// The merge-plan hook publishes snapshots while the merge runs: a two-entry
/// `run_source_merge_plan` with `observability` in its resolved `FEATURES`
/// serves an `emerge-<pid>` row to the real `portageq jobs` reader mid-run
/// (the file is deleted first, so the row must come from the socket), and
/// both files are gone once the plan returns. The run is parallel (`-j2`),
/// so every build is a scheduler task: the snapshots polled meanwhile carry
/// a task row for the package with the phase it is in. (The monitor is
/// process-wide, so other merge tests running at the same time also write
/// to it: only the row of this test's own package is asserted.)
#[allow(clippy::field_reassign_with_default)]
#[test]
fn source_merge_plan_publishes_a_socket_row_and_cleans_up() {
    /// Saves `EPREFIX` on entry and restores it on drop: the monitor reads
    /// it from the process environment, and nothing else in this binary does.
    struct RestoreEprefix {
        saved: Option<std::ffi::OsString>,
    }
    impl RestoreEprefix {
        fn set(dir: &std::path::Path) -> Self {
            let saved = std::env::var_os("EPREFIX");
            // SAFETY: no other test in this binary writes `EPREFIX`; the
            // only in-process readers are the monitor under test and the
            // `jobs` entry it is paired with.
            unsafe {
                std::env::set_var("EPREFIX", dir);
            }
            Self { saved }
        }
    }
    impl Drop for RestoreEprefix {
        fn drop(&mut self) {
            // SAFETY: same single-writer env mutation as `set`.
            unsafe {
                match self.saved.take() {
                    Some(value) => std::env::set_var("EPREFIX", value),
                    None => std::env::remove_var("EPREFIX"),
                }
            }
        }
    }

    let _serial = crate::portageq::TEST_ACTIVE
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    let eprefix =
        portage_util::TempDir::new_in(std::path::Path::new("/tmp/opencode"), "monitor-plan");
    let _eprefix_guard = RestoreEprefix::set(eprefix.path());
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let distdir = tempdir();
    let portage_tmpdir = tempdir();
    let mut config = portage_profile::Config::default();
    config.use_tokens = vec!["amd64".to_string()];
    config.iuse_effective = ["amd64"].iter().map(|s| s.to_string()).collect();
    config.envd_eroot = root.path().to_path_buf();
    let mut options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    options.build_env = run_wide_phase_env(&config);
    options.resolved_config = Some(std::sync::Arc::new(config));
    options.features = "noclean observability".to_string();
    let entries = vec![
        source_entry(
            "envdreload-a",
            PretendOutcome::New {
                version: "1.0".into(),
            },
        ),
        source_entry(
            "envdreload-b",
            PretendOutcome::New {
                version: "1.0".into(),
            },
        ),
    ];
    let opts = crate::pretend::EmergeOpts::default();
    let pid = std::process::id();
    let run_dir = eprefix.join("run/portage");
    let json_path = run_dir.join(format!("emerge-{pid}.json"));
    let sock_path = run_dir.join(format!("emerge-{pid}.sock"));
    let bin = crate::self_exe::built_portuale_bin();
    std::thread::scope(|scope| {
        let merge = scope.spawn(|| {
            crate::pretend::run_source_merge_plan(crate::pretend::RunSourceMergePlanArgs {
                opts: &opts,
                jobs: 2,
                entries: &entries,
                root: &root,
                repos: &repos,
                portage_tmpdir: &portage_tmpdir,
                merge_options: &options,
                buildpkg: None,
                status_mode: StatusMode::for_tests(),
            })
        });
        // Reads the socket directly until the merge is over.
        let polled = scope.spawn(|| {
            let mut lines: Vec<String> = Vec::new();
            // Bounded: the scope joins this thread even when the test panics.
            let give_up = std::time::Instant::now() + std::time::Duration::from_secs(120);
            while !sock_path.exists() && std::time::Instant::now() < give_up {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            while sock_path.exists() {
                if let Ok(stream) = std::os::unix::net::UnixStream::connect(&sock_path) {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut line = String::new();
                    let _ = std::io::BufRead::read_line(
                        &mut std::io::BufReader::new(stream),
                        &mut line,
                    );
                    if !line.is_empty() && lines.last() != Some(&line) {
                        lines.push(line);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            lines
        });
        // The monitor publishes before the first build starts; wait for the
        // socket, drop the file, then the only way the reader can see the
        // row is over the socket.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
        while !sock_path.exists() {
            assert!(
                std::time::Instant::now() < deadline,
                "the merge plan must publish its socket"
            );
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = fs::remove_file(&json_path);
        let mut row_seen = false;
        while !row_seen {
            let output = std::process::Command::new(&bin)
                .args(["portageq", "jobs"])
                .env("EPREFIX", eprefix.path())
                .output()
                .expect("portageq jobs spawns");
            let stdout = String::from_utf8_lossy(&output.stdout);
            row_seen = stdout.contains(&format!("emerge[{pid}]"));
            assert!(
                row_seen || std::time::Instant::now() < deadline,
                "the reader must see the socket row mid-run: {stdout:?}"
            );
            if !row_seen {
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
        let failed = merge.join().expect("the merge plan thread stays up");
        assert!(failed.is_none(), "the two-entry merge succeeds");
        assert!(!json_path.exists(), "the plan removes the status file");
        assert!(!sock_path.exists(), "the plan removes the socket");
        let lines = polled.join().expect("the poller stays up");
        // One task object at a time: tests running beside this one share the
        // process and put their own tasks, without a phase, on the same line.
        let with_phase = lines.iter().flat_map(|l| l.split('}')).any(|task| {
            task.contains("\"cpv\": \"dev-libs/envdreload-a-1.0\"")
                && task.contains("\"kind\": \"build\"")
                && !task.contains("\"phase\": null")
        });
        assert!(with_phase, "a build row must carry its phase: {lines:?}");
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&portage_tmpdir);
    });
}

/// GLEP 74 rule 3 on the merge path: a source merge from the
/// dedicated thick fixture with an unlisted file stops with rc 1 and the
/// Manifest message before any build phase runs. The foreground serial
/// funnel (`merge_one_source_entry`) is the default `emerge` path; the
/// `-jN`/captured funnel shares the same guard in `build_one_source_entry`.
#[test]
fn source_merge_from_a_thick_repo_with_an_unlisted_file_aborts_before_setup() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();

    let entry = source_entry(
        "treecheckabort",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let options = ebuild_merge::MergeOptions {
        distdir: portage_tmpdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    let err = merge_one_source_entry(MergeOneSourceEntryArgs {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        buildpkg: None,
        progress: mrg_director::MergeProgress::single(),
        display: &StatusDisplay::for_tests(),
        skip_pretend: false,
    })
    .expect_err("an unlisted tree file must fail the merge");
    assert!(
        err.contains("treecheckabort-1.0") && err.contains("not listed in the Manifest"),
        "{err}"
    );
    // No build phase ran: no image, no vdb entry. `pkg_setup` is inside
    // the `install` chain this guard precedes.
    let builddir = portage_tmpdir.join("portage/dev-libs/treecheckabort-1.0");
    assert!(
        !builddir.join("image").exists(),
        "the install chain must not run"
    );
    assert!(
        !builddir.join(".installed").exists(),
        "the install chain must not run"
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/treecheckabort-1.0").exists(),
        "nothing may merge"
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}

/// The control for the abort above: a thick package whose
/// tree the Manifest lists completely merges unchanged through the same
/// guarded funnel. No successful-merge output changes for a complete
/// thick repository.
#[test]
fn source_merge_from_a_thick_repo_with_a_complete_tree_still_merges() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let root = tempdir();
    let portage_tmpdir = tempdir();

    let entry = source_entry(
        "treecheckok",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let options = ebuild_merge::MergeOptions {
        distdir: portage_tmpdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    merge_one_source_entry(MergeOneSourceEntryArgs {
        entry: &entry,
        repos: &repos,
        root: &root,
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        buildpkg: None,
        progress: mrg_director::MergeProgress::single(),
        display: &StatusDisplay::for_tests(),
        skip_pretend: false,
    })
    .expect("a complete thick tree must merge");
    assert!(root.join("usr/share/treecheckok/hello.txt").is_file());
    assert!(
        root.join("var/db/pkg/dev-libs/treecheckok-1.0/CONTENTS")
            .is_file()
    );
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&portage_tmpdir);
}
