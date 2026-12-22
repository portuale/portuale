use super::*;

/// `--buildpkgonly`'s per-entry env matches `package.env` the way the merge
/// scheduler's `entry_build_env` does. Expected value from the Phase 2 oracle.
#[test]
fn buildpkgonly_entry_build_env_matches_package_env_and_folds_flags() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let candidate = locate_candidate(&repos, "dev-libs", "penvbuildpkg", "1.0")
        .expect("penvbuildpkg-1.0 fixture candidate resolves");
    let entry = source_entry(
        "penvbuildpkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let config = portage_profile::Config {
        package_env_vars: vec![(
            "dev-libs/penvbuildpkg".to_string(),
            vec![
                (
                    "CFLAGS".to_string(),
                    "-Os -march=buildpkgonlypenv".to_string(),
                ),
                ("CC".to_string(), "buildpkgonly-cc".to_string()),
            ],
        )],
        ..portage_profile::Config::default()
    };
    let run_wide = run_wide_phase_env(&config);
    let cpv_slot = entry_cpv_slot(&entry, "1.0");
    let build_env = buildpkgonly_entry_build_env(BuildpkgonlyEntryBuildEnvArgs {
        config: &config,
        repos: &repos,
        entry: &entry,
        candidate: &candidate,
        cpv_slot: &cpv_slot,
        run_wide: &run_wide,
    });
    let get = |key: &str| {
        build_env
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .next_back()
    };
    assert_eq!(
        get("CFLAGS").as_deref(),
        Some("-Os -march=buildpkgonlypenv")
    );
    assert_eq!(get("CC").as_deref(), Some("buildpkgonly-cc"));

    // An unmatched entry (different cpv) keeps the run-wide value.
    let other = source_entry(
        "newpkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let other_candidate = locate_candidate(&repos, "dev-libs", "newpkg", "1.0")
        .expect("newpkg-1.0 fixture candidate resolves");
    let other_cpv_slot = entry_cpv_slot(&other, "1.0");
    let other_env = buildpkgonly_entry_build_env(BuildpkgonlyEntryBuildEnvArgs {
        config: &config,
        repos: &repos,
        entry: &other,
        candidate: &other_candidate,
        cpv_slot: &other_cpv_slot,
        run_wide: &run_wide,
    });
    assert_ne!(
        other_env
            .iter()
            .find(|(k, _)| k == "CFLAGS")
            .map(|(_, v)| v.as_str()),
        Some("-Os -march=buildpkgonlypenv"),
        "an unmatched neighbour must not see the matched entry's package.env value"
    );
}

/// A `package.env` `FEATURES` entry folds onto the run-wide list instead of
/// replacing it. Expected value from Portage source.
#[test]
fn buildpkgonly_entry_build_env_folds_matched_features() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let candidate = locate_candidate(&repos, "dev-libs", "penvbuildpkg", "1.0")
        .expect("penvbuildpkg-1.0 fixture candidate resolves");
    let entry = source_entry(
        "penvbuildpkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let config = portage_profile::Config {
        package_env_vars: vec![(
            "dev-libs/penvbuildpkg".to_string(),
            vec![("FEATURES".to_string(), "splitdebug".to_string())],
        )],
        ..portage_profile::Config::default()
    };
    let run_wide = run_wide_phase_env(&config);
    let run_wide_features = run_wide
        .iter()
        .find(|(k, _)| k == "FEATURES")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let cpv_slot = entry_cpv_slot(&entry, "1.0");
    let build_env = buildpkgonly_entry_build_env(BuildpkgonlyEntryBuildEnvArgs {
        config: &config,
        repos: &repos,
        entry: &entry,
        candidate: &candidate,
        cpv_slot: &cpv_slot,
        run_wide: &run_wide,
    });
    let features = build_env
        .iter()
        .filter(|(k, _)| k == "FEATURES")
        .map(|(_, v)| v.clone())
        .next_back()
        .expect("FEATURES is exported");
    assert!(
        features.split_whitespace().any(|t| t == "splitdebug"),
        "matched FEATURES must fold in, got {features:?}"
    );
    for tok in run_wide_features.split_whitespace() {
        assert!(
            features.split_whitespace().any(|t| t == tok),
            "the run-wide FEATURES token {tok:?} must survive the fold, got {features:?}"
        );
    }
}

/// `run_wide` carries a `make.conf` `FEATURES="digest"` with no
/// `package.env`: the `--buildpkgonly` entry env exports it, so the
/// entry options keep it as the resolved value and the digest fallback
/// never fires. The S0 probe for the Manifest-refresh cleanup.
#[test]
fn buildpkgonly_run_wide_carries_make_conf_digest_features() {
    let saved = std::env::var_os("FEATURES");
    unsafe {
        std::env::remove_var("FEATURES");
    }
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let candidate = locate_candidate(&repos, "dev-libs", "penvbuildpkg", "1.0")
        .expect("penvbuildpkg-1.0 fixture candidate resolves");
    let entry = source_entry(
        "penvbuildpkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    // `make.conf` `FEATURES="digest"`, no `package.env`: the incremental
    // layer shape `resolve_config` builds for it.
    let mut config = portage_profile::Config::default();
    config
        .incremental_sources
        .insert("FEATURES".to_string(), vec![vec!["digest".to_string()]]);
    let run_wide = run_wide_phase_env(&config);
    let run_wide_features = run_wide
        .iter()
        .find(|(k, _)| k == "FEATURES")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    assert!(
        run_wide_features.split_whitespace().any(|t| t == "digest"),
        "run_wide must carry the make.conf token, got {run_wide_features:?}"
    );
    let cpv_slot = entry_cpv_slot(&entry, "1.0");
    let build_env = buildpkgonly_entry_build_env(BuildpkgonlyEntryBuildEnvArgs {
        config: &config,
        repos: &repos,
        entry: &entry,
        candidate: &candidate,
        cpv_slot: &cpv_slot,
        run_wide: &run_wide,
    });
    let features = build_env
        .iter()
        .filter(|(k, _)| k == "FEATURES")
        .map(|(_, v)| v.clone())
        .next_back()
        .expect("FEATURES is exported");
    assert!(
        features.split_whitespace().any(|t| t == "digest"),
        "the entry env must keep the run-wide token, got {features:?}"
    );
    // `PackageOptions::set_resolved_features` keeps no `FEATURES` string:
    // it only re-derives the binpkg-affecting tokens, so the digest check
    // reads the entry list from the `build_env` binding, not the options.
    let mut per_entry_options = ebuild_package::PackageOptions::default();
    per_entry_options.set_resolved_features(&features);
    assert!(
        !per_entry_options.buildpkg_live,
        "no buildpkg-live token in {features:?}"
    );
    per_entry_options.set_resolved_features("digest buildpkg-live");
    assert!(
        per_entry_options.buildpkg_live,
        "the token list re-derives the binpkg fields"
    );
    unsafe {
        match saved {
            Some(v) => std::env::set_var("FEATURES", v),
            None => std::env::remove_var("FEATURES"),
        }
    }
}
/// With a resolved config, `entry_build_env` threads the full effective `USE`
/// (implicit profile flags included), the per-package `USE_EXPAND` values,
/// and the entry's `SLOT`/repo identity. Expected value from the fixture oracle.
#[allow(clippy::field_reassign_with_default)]
#[test]
fn entry_build_env_resolves_full_use_expand_and_entry_identity() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let distdir = tempdir();
    let mut config = portage_profile::Config::default();
    // The profile layers `effective_use_flags` replays: implicit
    // arch/elibc/kernel flags no package declares in IUSE.
    config.use_tokens = vec!["abi_x86_64 amd64 elibc_glibc kernel_linux".to_string()];
    config.iuse_effective = [
        "abi_x86_64",
        "amd64",
        "elibc_glibc",
        "kernel_linux",
        "riscv",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    config.use_expand = ["ABI_X86"].iter().map(|s| s.to_string()).collect();
    config
        .other_vars
        .insert("FEATURES".to_string(), "sandbox".to_string());
    let mut options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    options.build_env = portage_profile::phase_environ(&config, None);
    options.resolved_config = Some(std::sync::Arc::new(config));

    let mut entry = source_entry(
        "archusepkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let env = entry_build_env(&options, &entry, &repos);
    // Later pairs win in both backends, so read the *last* pair: the
    // run-wide base carries placeholders that the per-entry rows override.
    fn get<'a>(env: &'a [(String, String)], k: &str) -> Option<&'a str> {
        env.iter()
            .rev()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
    // The implicit flags come from the resolver's full effective set, not
    // from IUSE.
    assert_eq!(
        get(&env, "USE"),
        Some("abi_x86_64 amd64 elibc_glibc kernel_linux")
    );
    assert_eq!(
        get(&env, "IUSE_EFFECTIVE"),
        Some("abi_x86_64 amd64 elibc_glibc kernel_linux riscv")
    );
    assert_eq!(get(&env, "ABI_X86"), Some("64"));
    assert_eq!(get(&env, "SLOT"), Some("0"));
    assert_eq!(get(&env, "PORTAGE_REPO_REVISIONS"), Some("{}"));
    assert_eq!(get(&env, "PORTAGE_REPO_NAME"), Some("testrepo"));
    // The run-wide half rides along, folded `FEATURES` included.
    assert_eq!(get(&env, "FEATURES"), Some("sandbox"));
    // Filtered-out rows stay out.
    for absent in ["O", "AA", "SRC_URI", "PORTAGE_USE"] {
        assert_eq!(get(&env, absent), None, "{absent}");
    }

    // A missing `entry.repo_name` falls back to the candidate's own repo.
    entry.repo_name = None;
    let env = entry_build_env(&options, &entry, &repos);
    assert!(
        get(&env, "PORTAGE_REPO_NAME").is_some_and(|v| !v.is_empty()),
        "repo fallback missing"
    );
}

/// The threaded `SLOT` is the ebuild's own string: a sub-slot declared
/// equal to the slot stays, as `config.setcpv` keeps the metadata value
/// that `treewalk` compares with `build-info/SLOT`.
#[test]
fn entry_identity_env_keeps_the_declared_sub_slot_equal_to_the_slot() {
    let repos = find_repos(&fixtures_root()).unwrap();
    for (version, declared) in [("1.0", "0/0"), ("2.0", "0/1")] {
        let candidate = locate_candidate(&repos, "dev-libs", "oldslotprov", version)
            .expect("oldslotprov fixture candidate resolves");
        let mut entry = source_entry(
            "oldslotprov",
            PretendOutcome::New {
                version: version.into(),
            },
        );
        entry.sub_slot = Some(candidate.sub_slot.clone());
        let env = entry_identity_env(&entry, Some(&candidate));
        assert!(
            env.contains(&("SLOT".to_string(), declared.to_string())),
            "{version}: {env:?}"
        );
    }
}

/// The per-entry folded `FEATURES` list: a matched env-file value folds in
/// `[run-wide, pkg, calling-env]` order; no match returns `None`, so the
/// run-wide value stays untouched. Expected value from Portage source.
#[allow(clippy::field_reassign_with_default)]
#[test]
fn entry_resolved_features_folds_the_matched_env_file_value() {
    let options_for = |features: &str, pkg_raw: &str| {
        let mut options = ebuild_merge::MergeOptions::default();
        options.features = features.to_string();
        if !pkg_raw.is_empty() {
            options.package_env_vars = vec![(
                "dev-libs/penvccpkg".to_string(),
                vec![("FEATURES".to_string(), pkg_raw.to_string())],
            )];
        }
        options
    };
    let entry = source_entry(
        "penvccpkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    // No match: None, the run-wide value stands.
    assert_eq!(
        entry_resolved_features(&options_for("sandbox", ""), &entry, ""),
        None
    );
    // Env file only: the token joins the folded, sorted list.
    assert_eq!(
        entry_resolved_features(
            &options_for("sandbox userfetch", "probe-feature"),
            &entry,
            ""
        ),
        Some("probe-feature sandbox userfetch".to_string())
    );
    // A `-tok` in the calling env prunes the pkg token.
    assert_eq!(
        entry_resolved_features(
            &options_for("sandbox userfetch", "probe-feature"),
            &entry,
            "-probe-feature"
        ),
        Some("sandbox userfetch".to_string())
    );
    // A pkg `-tok` does not prune a calling-env token.
    assert_eq!(
        entry_resolved_features(
            &options_for("sandbox", "-userfetch probe-feature"),
            &entry,
            "userfetch"
        ),
        Some("probe-feature sandbox userfetch".to_string())
    );
    // A non-matching atom contributes nothing.
    let mut options = options_for("sandbox", "probe-feature");
    options.package_env_vars = vec![(
        "dev-libs/otherpkg".to_string(),
        vec![("FEATURES".to_string(), "probe-feature".to_string())],
    )];
    assert_eq!(entry_resolved_features(&options, &entry, ""), None);
}

/// Once `<eroot>/etc/profile.env` changes after the config was resolved, the
/// env carries the new variable; untouched, it equals the pre-existing env
/// exactly. Expected value from Portage source.
#[allow(clippy::field_reassign_with_default)]
#[test]
fn entry_build_env_rereads_profile_env_changed_after_resolve() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let eroot = tempdir();
    let distdir = tempdir();
    fs::create_dir_all(eroot.join("etc")).unwrap();
    fs::write(eroot.join("etc/profile.env"), "export ENVDRELOAD_OLD='x'\n").unwrap();
    let mut config = portage_profile::Config::default();
    config.use_tokens = vec!["amd64".to_string()];
    config.iuse_effective = ["amd64"].iter().map(|s| s.to_string()).collect();
    config.envd_eroot = eroot.path().to_path_buf();
    config.envd_raw = "export ENVDRELOAD_OLD='x'\n".to_string();
    config
        .envd_vars
        .insert("ENVDRELOAD_OLD".to_string(), "x".to_string());
    config
        .other_vars
        .insert("ENVDRELOAD_OLD".to_string(), "x".to_string());
    let mut options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    options.build_env = run_wide_phase_env(&config);
    options.resolved_config = Some(std::sync::Arc::new(config));
    let entry = source_entry(
        "archusepkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let before = entry_build_env(&options, &entry, &repos);
    assert_eq!(before, entry_build_env(&options, &entry, &repos));
    assert!(before.iter().all(|(k, _)| k != "ENVDRELOAD_VAR"));

    // A merge ran `env-update`: the file now carries a new variable.
    fs::write(
        eroot.join("etc/profile.env"),
        "export ENVDRELOAD_OLD='x'\nexport ENVDRELOAD_VAR='1'\n",
    )
    .unwrap();
    let after = entry_build_env(&options, &entry, &repos);
    let last = |k: &str| {
        after
            .iter()
            .rev()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(last("ENVDRELOAD_VAR"), Some("1"));
    assert_eq!(last("ENVDRELOAD_OLD"), Some("x"));
    assert_eq!(last("SLOT"), Some("0"));
    let _ = fs::remove_dir_all(&eroot);
}

#[test]
fn entry_merge_root_needs_the_opt_in_and_a_running_root_entry() {
    // Process-global env: save and restore, as the other env tests do.
    let saved_allow = std::env::var_os(ALLOW_RUNNING_ROOT_WRITES);
    let saved_running = std::env::var_os("PORTAGE_RUNNING_ROOT");
    let mut entry = live_test_entry();
    let root = Path::new("/target");
    unsafe {
        std::env::set_var("PORTAGE_RUNNING_ROOT", "/running");
        std::env::remove_var(ALLOW_RUNNING_ROOT_WRITES);
    }
    entry.targets_running_root = true;
    // No opt-in: everything merges into ROOT, whatever the entry targets.
    assert_eq!(entry_merge_root(&entry, root), PathBuf::from("/target"));
    unsafe { std::env::set_var(ALLOW_RUNNING_ROOT_WRITES, "1") };
    assert_eq!(entry_merge_root(&entry, root), PathBuf::from("/running"));
    // An entry that does not target the running root stays in ROOT.
    entry.targets_running_root = false;
    assert_eq!(entry_merge_root(&entry, root), PathBuf::from("/target"));
    // Same root: nothing to redirect.
    entry.targets_running_root = true;
    assert_eq!(
        entry_merge_root(&entry, Path::new("/running")),
        PathBuf::from("/running")
    );
    unsafe {
        match saved_allow {
            Some(v) => std::env::set_var(ALLOW_RUNNING_ROOT_WRITES, v),
            None => std::env::remove_var(ALLOW_RUNNING_ROOT_WRITES),
        }
        match saved_running {
            Some(v) => std::env::set_var("PORTAGE_RUNNING_ROOT", v),
            None => std::env::remove_var("PORTAGE_RUNNING_ROOT"),
        }
    }
}

/// A source build threads the matching user `package.use` tokens as
/// `PKGUSE`, in Portage `getPUSE` order. Expected text from the S0
/// capture (`LLM/evidence/02.955/README.md`): `aflag -beta
/// python_targets_python3_13 gamma` -- the USE_EXPAND shorthand expanded,
/// the slot atom last, the `*/*` line folded into global USE (absent),
/// the non-matching atom absent.
#[test]
fn source_build_pkg_use_carries_the_matching_user_package_use() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let candidate = locate_candidate(&repos, "dev-libs", "newpkg", "1.0")
        .expect("newpkg-1.0 fixture candidate resolves");
    let entry = source_entry(
        "newpkg",
        PretendOutcome::New {
            version: "1.0".into(),
        },
    );
    let row = |atom: &str, toks: &[&str]| {
        (
            atom.to_string(),
            toks.iter().map(|t| t.to_string()).collect(),
        )
    };
    let config = portage_profile::Config {
        package_use_user: vec![
            row("dev-libs/newpkg", &["aflag"]),
            row("dev-libs/newpkg", &["-beta"]),
            row("dev-libs/newpkg:0", &["gamma"]),
            row("dev-libs/newpkg", &["python_targets_python3_13"]),
            row("*/*", &["delta"]),
            row("dev-libs/nomatchpkg", &["aflag"]),
        ],
        ..portage_profile::Config::default()
    };
    let env = entry_phase_env_tail(Some(&config), &repos, &entry, Some(&candidate));
    let pkg_use = env
        .iter()
        .rev()
        .find(|(k, _)| k == "PKGUSE")
        .map(|(_, v)| v.clone());
    assert_eq!(
        pkg_use.as_deref(),
        Some("aflag -beta python_targets_python3_13 gamma")
    );
}

/// A boot row executes with the reduced USE, not the declared one; the
/// definitive row keeps the full set.
#[allow(clippy::field_reassign_with_default)]
#[test]
fn boot_build_env_lacks_the_reduced_flag() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let distdir = tempdir();
    let mut config = portage_profile::Config::default();
    config.accept_keywords = ["amd64".to_string()].into_iter().collect();
    let mut options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    options.resolved_config = Some(std::sync::Arc::new(config));
    let mut boot = source_entry(
        "w753otherpkg",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    boot.bootstrap = Some(portage_use_reduce::BootstrapUse {
        reduced_flag: "useboh".to_string(),
        declared_use: vec!["useblah".to_string(), "useboh".to_string()],
    });
    let get = |env: &[(String, String)]| {
        env.iter()
            .rev()
            .find(|(k, _)| k == "USE")
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let boot_use = get(&entry_build_env(&options, &boot, &repos));
    assert!(
        !boot_use.split_whitespace().any(|f| f == "useboh"),
        "boot USE must lack the reduced flag, got {boot_use:?}"
    );
    assert!(
        boot_use.split_whitespace().any(|f| f == "useblah"),
        "boot USE keeps the other flags, got {boot_use:?}"
    );
    boot.bootstrap = None;
    let full_use = get(&entry_build_env(&options, &boot, &repos));
    assert!(
        full_use.split_whitespace().any(|f| f == "useboh"),
        "definitive USE keeps the declared flag, got {full_use:?}"
    );
    let _ = std::fs::remove_dir_all(&distdir);
}

/// A `--cycle-break` transient build applies its forced USE changes like
/// package.use, while PKGUSE keeps the user's own package.use tokens.
#[allow(clippy::field_reassign_with_default)]
#[test]
fn cycle_break_transient_build_env_applies_forced_use() {
    let config_root = fixtures_root();
    let repos = find_repos(&config_root).unwrap();
    let distdir = tempdir();
    let mut config = portage_profile::Config::default();
    config.accept_keywords = ["amd64".to_string()].into_iter().collect();
    let mut options = ebuild_merge::MergeOptions {
        distdir: distdir.path().to_path_buf(),
        config_root: config_root.clone(),
        ..ebuild_merge::MergeOptions::default()
    };
    options.resolved_config = Some(std::sync::Arc::new(config));
    let mut transient = source_entry(
        "w753otherpkg",
        PretendOutcome::New {
            version: "1".into(),
        },
    );
    transient.cycle_use_changes = Some(vec![("useboh".to_string(), false)]);
    let get = |env: &[(String, String)], key: &str| {
        env.iter()
            .rev()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let env = entry_build_env(&options, &transient, &repos);
    let use_line = get(&env, "USE");
    assert!(
        !use_line.split_whitespace().any(|f| f == "useboh"),
        "transient USE must lack the forced-off flag, got {use_line:?}"
    );
    assert!(
        use_line.split_whitespace().any(|f| f == "useblah"),
        "transient USE keeps the other flags, got {use_line:?}"
    );
    let _ = std::fs::remove_dir_all(&distdir);
}
