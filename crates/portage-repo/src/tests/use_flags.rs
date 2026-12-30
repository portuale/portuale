use super::*;

#[test]
fn use_expand_star_wildcard_strips_the_pseudo_flag_from_the_effective_set() {
    // `effective_use_flags` never returns a `_*`-suffixed token
    // (Portage strips them from PORTAGE_USE). Exercised with the
    // fixture's own `linguas_*` package.use entry against
    // wildexpandpkg's declared IUSE.
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "linguas_en linguas_de",
        use_tokens: &[],
        package_use: &[(
            "dev-libs/wildexpandpkg".to_string(),
            vec!["linguas_*".to_string()],
        )],
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &["amd64".to_string()],
        accept_keywords: &HashSet::from(["amd64".to_string()]),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/wildexpandpkg-1.0:0/0::testrepo",
        build_id: None,
        category: "dev-libs",
        package: "wildexpandpkg",
    });
    assert!(use_flags.contains("linguas_en"));
    assert!(use_flags.contains("linguas_de"));
    assert!(!use_flags.iter().any(|f| f.ends_with("_*")));
}

#[test]
fn effective_use_flags_applies_a_plus_iuse_default_when_nothing_else_says_otherwise() {
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "+foo -bar baz",
        use_tokens: &[],
        package_use: &[],
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/pkg-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "pkg",
    });
    // "+foo" defaults on; "-bar" stays off (same as omission, but a
    // real, explicit marker); "baz" (no marker at all) is genuinely
    // undecided by IUSE itself and stays off too.
    assert_eq!(use_flags, HashSet::from(["foo".to_string()]));
}

#[test]
fn effective_use_flags_lets_use_tokens_add_alongside_a_plus_iuse_default() {
    // `use_tokens` mentioning an entirely different flag doesn't
    // suppress "+foo"'s own default -- the additive half.
    let base = ["other".to_string()].to_vec();
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "+foo",
        use_tokens: &base,
        package_use: &[],
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/pkg-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "pkg",
    });
    assert_eq!(
        use_flags,
        HashSet::from(["foo".to_string(), "other".to_string()])
    );
}

#[test]
fn effective_use_flags_lets_use_tokens_explicitly_cancel_a_plus_iuse_default() {
    // A genuine `-foo` in profile/make.conf cancels an earlier
    // `+foo` IUSE default: one continuous incremental walk.
    let use_tokens = vec!["foo".to_string(), "-foo bar".to_string()];
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "+foo",
        use_tokens: &use_tokens,
        package_use: &[],
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/pkg-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "pkg",
    });
    assert_eq!(use_flags, HashSet::from(["bar".to_string()]));
}

#[test]
fn effective_use_flags_applies_a_use_prefix_wildcard() {
    // Conf-tier USE_EXPAND folding produces `-video_cards_*`, which
    // cancels an ebuild `+video_cards_dummy` default in the same loop.
    let mut config = test_config();
    config.conf_use_tokens = vec!["-video_cards_* video_cards_intel".to_string()];
    let flags = effective_use_flags(EffectiveUseFlagsArgs {
        config: &config,
        iuse: "+video_cards_dummy video_cards_intel",
        keywords: &["amd64".to_string()],
        candidate_str: "dev-libs/pkg-1.0::testrepo",
        build_id: None,
        category: "dev-libs",
        package: "pkg",

        eapi: "",
        masked_use: "",
        restrict: "",
        properties: "",
    });
    assert_eq!(*flags, HashSet::from(["video_cards_intel".to_string()]));
}

#[test]
fn effective_use_flags_lets_package_use_override_a_plus_iuse_default() {
    let package_use = vec![("dev-libs/pkg".to_string(), vec!["-foo".to_string()])];
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "+foo",
        use_tokens: &[],
        package_use: &package_use,
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/pkg-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "pkg",
    });
    assert!(use_flags.is_empty());
}

#[test]
fn effective_use_flags_defaults_walk_is_per_profile_level() {
    // The defaults walk is per profile level: a child's
    // make.defaults can cancel a parent's package.use.
    let layers = vec![
        portage_profile::ProfileUseLayer {
            make_defaults_use: vec![],
            package_use: pu("foo"),
        },
        portage_profile::ProfileUseLayer {
            make_defaults_use: vec!["-foo".to_string()],
            package_use: vec![],
        },
    ];
    let flags = {
        let cfg = portage_profile::Config {
            profile_use_layers: layers.to_vec(),
            accept_keywords: HashSet::from(["amd64".to_string()]),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &cfg,
            iuse: "foo",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    assert!(
        !flags.contains("foo"),
        "child make.defaults -foo cancels parent package.use foo"
    );
    // Reversed order (child's -foo first, parent's package.use foo
    // last) would leave it on -- proving order matters.
    let reversed: Vec<_> = layers.into_iter().rev().collect();
    let flags = {
        let cfg = portage_profile::Config {
            profile_use_layers: reversed.to_vec(),
            accept_keywords: HashSet::from(["amd64".to_string()]),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &cfg,
            iuse: "foo",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    assert!(flags.contains("foo"));
}

#[test]
fn effective_use_flags_repo_make_defaults_use_is_the_weakest_repo_layer() {
    let euf = |iuse: &str, repo_md: &[(String, Vec<String>)], repo_pu: &[(String, Vec<String>)]| {
        let cfg = portage_profile::Config {
            repo_make_defaults_use: repo_md.to_vec(),
            package_use_repo: repo_pu.to_vec(),
            accept_keywords: HashSet::from(["amd64".to_string()]),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &cfg,
            iuse,
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    let md = |t: &str| vec![(String::new(), vec![t.to_string()])];
    // repo make.defaults USE decides an unmarked IUSE flag...
    assert!(euf("foo", &md("foo"), &[]).contains("foo"));
    // ...but loses to the ebuild's own IUSE default (applied after)...
    assert!(!euf("-foo", &md("foo"), &[]).contains("foo"));
    // ...and to a repo package.use entry (also applied after, same tier).
    assert!(!euf("foo", &md("foo"), &pu("-foo")).contains("foo"));
    // A named (overlay) entry only applies to a candidate from that
    // repo -- `candidate_str` here is `::testrepo`, so `::other` is inert.
    assert!(
        !euf(
            "foo",
            &[("other".to_string(), vec!["foo".to_string()])],
            &[]
        )
        .contains("foo")
    );
    assert!(
        euf(
            "foo",
            &[("testrepo".to_string(), vec!["foo".to_string()])],
            &[]
        )
        .contains("foo")
    );
}

#[test]
fn effective_use_flags_features_use_enables_test_between_repo_and_pkginternal() {
    let euf = |iuse: &str, features_use: &[String]| {
        let cfg = portage_profile::Config {
            features_use: features_use.to_vec(),
            accept_keywords: HashSet::from(["amd64".to_string()]),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &cfg,
            iuse,
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    let test_on = vec!["test".to_string()];
    // `FEATURES=test` enables `test` for a package that declares it...
    assert!(euf("test", &test_on).contains("test"));
    // ...and, being a weaker tier than `pkginternal`, an explicit
    // IUSE `-test` default (applied right after) still wins.
    assert!(!euf("-test", &test_on).contains("test"));
    // No `FEATURES=test` -> nothing added here.
    assert!(!euf("test", &[]).contains("test"));
    // A use.mask on `test` drops it even with FEATURES=test.
    let masked = {
        let cfg = portage_profile::Config {
            features_use: test_on.to_vec(),
            use_mask: HashSet::from(["test".to_string()]),
            use_mask_force_levels: vec![portage_profile::UseMaskForceLevel {
                use_mask: vec!["test".to_string()],
                ..Default::default()
            }],
            accept_keywords: HashSet::from(["amd64".to_string()]),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &cfg,
            iuse: "test",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    assert!(!masked.contains("test"));
}

#[test]
fn effective_use_flags_package_env_features_sets_and_clears_test() {
    // Portage `setcpv` reads `self.features` after `_grab_pkg_env`:
    // a matched `package.env` `FEATURES=test` enables the `features` tier,
    // while `FEATURES="-test"` cancels global `FEATURES=test`.
    let call = |config: &portage_profile::Config| {
        effective_use_flags(EffectiveUseFlagsArgs {
            config,
            iuse: "test",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/penv-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "penv",
            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    let pkg_features = |value: &str| {
        vec![(
            "dev-libs/penv".to_string(),
            vec![("FEATURES".to_string(), value.to_string())],
        )]
    };
    let enabled = portage_profile::Config {
        accept_keywords: HashSet::from(["amd64".to_string()]),
        package_env_vars: pkg_features("test"),
        ..Default::default()
    };
    assert!(call(&enabled).contains("test"));
    let disabled = portage_profile::Config {
        accept_keywords: HashSet::from(["amd64".to_string()]),
        features_use: vec!["test".to_string()],
        package_env_vars: pkg_features("-test"),
        ..Default::default()
    };
    assert!(!call(&disabled).contains("test"));
    // User `package.use` sits above the `features` tier.
    let package_use_wins = portage_profile::Config {
        accept_keywords: HashSet::from(["amd64".to_string()]),
        package_env_vars: pkg_features("test"),
        package_use_user: vec![("dev-libs/penv".to_string(), vec!["-test".to_string()])],
        ..Default::default()
    };
    assert!(!call(&package_use_wins).contains("test"));
}

#[test]
fn effective_use_flags_restrict_test_turns_off_feature_test_below_higher_tiers() {
    // Portage `setcpv` adds `-test` to the `pkginternal` tier when the
    // evaluated `RESTRICT` has `test` and the package's `FEATURES` has
    // `test`; higher USE tiers and `ALLOW_TEST` exceptions still win.
    let config = |overrides: portage_profile::Config| portage_profile::Config {
        accept_keywords: HashSet::from(["amd64".to_string()]),
        features_use: vec!["test".to_string()],
        ..overrides
    };
    let call = |config: &portage_profile::Config, restrict: &str, properties: &str| {
        effective_use_flags(EffectiveUseFlagsArgs {
            config,
            iuse: "test",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/prestrict-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "prestrict",
            eapi: "",
            masked_use: "",
            restrict,
            properties,
        })
    };
    let plain = config(Default::default());
    assert!(!call(&plain, "test", "").contains("test"));
    // An explicit make.conf USE=test sits above `features`.
    let explicit = config(portage_profile::Config {
        conf_use_tokens: vec!["test".to_string()],
        ..Default::default()
    });
    assert!(call(&explicit, "test", "").contains("test"));
    // `ALLOW_TEST=network` lifts a `test_network` package's restriction.
    let allowed = config(portage_profile::Config {
        other_vars: HashMap::from([("ALLOW_TEST".to_string(), "network".to_string())]),
        ..Default::default()
    });
    assert!(call(&allowed, "test", "test_network").contains("test"));
    // A conditional RESTRICT is evaluated with the feature `test` on.
    assert!(call(&plain, "!test? ( test )", "").contains("test"));
}

#[test]
fn effective_use_flags_repo_package_use_is_weaker_than_an_iuse_default() {
    // Portage applies `repo` before `pkginternal`, so an ebuild IUSE
    // default overrides repo `package.use`.
    let a = euf_layers(EufLayersArgs {
        iuse: "-foo",
        use_tokens: &[],
        conf_use_tokens: &[],
        package_use_repo: &pu("foo"),
        package_use: &[],
        package_use_user: &[],
    });
    assert!(
        !a.contains("foo"),
        "IUSE `-foo` cancels repo package.use `foo`"
    );
    let b = euf_layers(EufLayersArgs {
        iuse: "+foo",
        use_tokens: &[],
        conf_use_tokens: &[],
        package_use_repo: &pu("-foo"),
        package_use: &[],
        package_use_user: &[],
    });
    assert!(
        b.contains("foo"),
        "IUSE `+foo` overrides repo package.use `-foo`"
    );
    // ...but a repo `package.use` still takes effect on a flag the
    // ebuild's IUSE leaves undecided (no `+`/`-` marker).
    let c = euf_layers(EufLayersArgs {
        iuse: "foo",
        use_tokens: &[],
        conf_use_tokens: &[],
        package_use_repo: &pu("foo"),
        package_use: &[],
        package_use_user: &[],
    });
    assert!(
        c.contains("foo"),
        "repo package.use decides an unmarked IUSE flag"
    );
}

#[test]
fn effective_use_flags_profile_package_use_loses_to_make_conf() {
    // Profile `package.use` sits below `conf`, so make.conf wins.
    let flags = euf_layers(EufLayersArgs {
        iuse: "foo",
        use_tokens: &[],
        conf_use_tokens: &["-foo".to_string()],
        package_use_repo: &[],
        package_use: &pu("foo"),
        package_use_user: &[],
    });
    assert!(
        !flags.contains("foo"),
        "make.conf -foo beats profile package.use"
    );
}

#[test]
fn effective_use_flags_package_env_use_is_pkg_layer_and_loses_to_user_package_use() {
    // package.env USE sits in the `pkg` layer: beats make.conf but
    // loses to user package.use.
    let with_env = {
        let cfg = portage_profile::Config {
            conf_use_tokens: vec!["-foo".to_string()],
            package_env_use: pu("foo").to_vec(),
            accept_keywords: HashSet::from(["amd64".to_string()]),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &cfg,
            iuse: "foo",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    assert!(
        with_env.contains("foo"),
        "package.env foo beats make.conf -foo"
    );

    // ...but a user package.use `-foo` still wins over package.env `foo`.
    let user_wins = {
        let cfg = portage_profile::Config {
            package_env_use: pu("foo").to_vec(),
            package_use_user: pu("-foo").to_vec(),
            accept_keywords: HashSet::from(["amd64".to_string()]),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &cfg,
            iuse: "foo",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    assert!(
        !user_wins.contains("foo"),
        "user package.use -foo beats package.env foo"
    );
}

#[test]
fn effective_use_flags_env_use_is_the_highest_tier_and_beats_user_package_use() {
    // Env USE is the highest tier: beats user package.use.
    let with_env_use = |env_tokens: &[String], user_pu: &[(String, Vec<String>)]| {
        let cfg = portage_profile::Config {
            package_use_user: user_pu.to_vec(),
            env_use_tokens: env_tokens.to_vec(),
            accept_keywords: HashSet::from(["amd64".to_string()]),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &cfg,
            iuse: "foo",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    // user package.use enables `foo`, env `USE="-foo"` cancels it.
    assert!(!with_env_use(&["-foo".to_string()], &pu("foo")).contains("foo"));
    // ...and the other way: env `USE="foo"` beats user package.use `-foo`.
    assert!(with_env_use(&["foo".to_string()], &pu("-foo")).contains("foo"));
    // no env tokens -> user package.use stands.
    assert!(with_env_use(&[], &pu("foo")).contains("foo"));
}

#[test]
fn effective_use_flags_envd_is_the_lowest_tier() {
    // env.d is the lowest tier: anything higher overrides it.
    let euf = |envd: &[String], repo_pu: &[(String, Vec<String>)]| {
        let cfg = portage_profile::Config {
            package_use_repo: repo_pu.to_vec(),
            accept_keywords: HashSet::from(["amd64".to_string()]),
            envd_use_tokens: envd.to_vec(),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &cfg,
            iuse: "foo bar",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    // env.d `USE="foo bar"` with nothing else -> both on.
    let both = euf(&["foo bar".to_string()], &[]);
    assert!(both.contains("foo") && both.contains("bar"));
    // a repo `package.use -foo` (a higher tier) cancels env.d's `foo`.
    assert!(!euf(&["foo bar".to_string()], &pu("-foo")).contains("foo"));
    // ...leaving `bar`, which nothing higher touched.
    assert!(euf(&["foo bar".to_string()], &pu("-foo")).contains("bar"));
}

#[test]
fn effective_use_flags_user_package_use_wins_over_make_conf() {
    // User package.use sits above `conf`.
    let flags = euf_layers(EufLayersArgs {
        iuse: "foo",
        use_tokens: &[],
        conf_use_tokens: &["foo".to_string()],
        package_use_repo: &[],
        package_use: &[],
        package_use_user: &pu("-foo"),
    });
    assert!(
        !flags.contains("foo"),
        "user package.use -foo beats make.conf foo"
    );
}

#[test]
fn effective_use_flags_layer_precedence_is_repo_then_profile_then_user() {
    // All three sources touch `foo`; the walk order repo -> profile
    // -> user means the user entry is the last word.
    let flags = euf_layers(EufLayersArgs {
        iuse: "foo",
        use_tokens: &[],
        conf_use_tokens: &[],
        package_use_repo: &pu("-foo"),
        package_use: &pu("-foo"),
        package_use_user: &pu("foo"),
    });
    assert!(flags.contains("foo"));
    // ...and with the user entry disabling, it stays off regardless
    // of repo/profile enabling it.
    let flags = euf_layers(EufLayersArgs {
        iuse: "foo",
        use_tokens: &[],
        conf_use_tokens: &[],
        package_use_repo: &pu("foo"),
        package_use: &pu("foo"),
        package_use_user: &pu("-foo"),
    });
    assert!(!flags.contains("foo"));
}

#[test]
fn effective_use_flags_layers_a_matching_package_use_entry_on_top_of_base() {
    let base = ["foo".to_string()].to_vec();
    let package_use = vec![(
        "dev-libs/bar".to_string(),
        vec!["baz".to_string(), "-foo".to_string()],
    )];
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "",
        use_tokens: &base,
        package_use: &package_use,
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/bar-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "bar",
    });
    assert_eq!(use_flags, HashSet::from(["baz".to_string()]));
}

#[test]
fn effective_use_flags_does_not_affect_a_non_matching_package() {
    let base = ["foo".to_string()].to_vec();
    let package_use = vec![("dev-libs/bar".to_string(), vec!["baz".to_string()])];
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "",
        use_tokens: &base,
        package_use: &package_use,
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/unrelated-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "unrelated",
    });
    assert_eq!(use_flags, HashSet::from(["foo".to_string()]));
}

#[test]
fn effective_use_flags_matches_a_wildcard_package_use_entry() {
    let base: Vec<String> = Vec::new();
    let package_use = vec![("*/bar".to_string(), vec!["baz".to_string()])];
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "",
        use_tokens: &base,
        package_use: &package_use,
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/bar-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "bar",
    });
    assert_eq!(use_flags, HashSet::from(["baz".to_string()]));
}

/// The `resolved_use_mask_or_force` memo is transparent: a second
/// identical call shares the allocation.
#[test]
fn resolved_use_mask_or_force_memo_shares_the_allocation() {
    // A masked flag, so the mask and force answers differ: equal sets
    // share one allocation whatever their key.
    let config = portage_profile::Config {
        use_mask_force_levels: vec![portage_profile::UseMaskForceLevel {
            use_mask: vec!["masked".to_string()],
            ..Default::default()
        }],
        ..Default::default()
    };
    let a = resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Mask,
        config: &config,
        candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
        build_id: None,
        category: "dev-libs",
        package: "pkg",
        stable: true,
    });
    let b = resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Mask,
        config: &config,
        candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
        build_id: None,
        category: "dev-libs",
        package: "pkg",
        stable: true,
    });
    assert!(Rc::ptr_eq(&a, &b));
    // A different `which` is a different entry.
    let c = resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Force,
        config: &config,
        candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
        build_id: None,
        category: "dev-libs",
        package: "pkg",
        stable: true,
    });
    assert!(!Rc::ptr_eq(&a, &c));
    // `category`/`package` are key components on their own, not
    // merely implied by `candidate_str`.
    let config = portage_profile::Config {
        use_mask_force_levels: vec![portage_profile::UseMaskForceLevel {
            package_use_mask: vec![("dev-libs/pkg".to_string(), vec!["special".to_string()])],
            ..Default::default()
        }],
        ..Default::default()
    };
    let s = "dev-libs/pkg-1.0:0/0::testrepo";
    let for_pkg = resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Mask,
        config: &config,
        candidate_str: s,
        build_id: None,
        category: "dev-libs",
        package: "pkg",
        stable: false,
    });
    assert!(for_pkg.contains("special"));
    let for_other = resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
        which: MaskOrForce::Mask,
        config: &config,
        candidate_str: s,
        build_id: None,
        category: "dev-libs",
        package: "other",
        stable: false,
    });
    assert!(!for_other.contains("special"));
    assert!(!Rc::ptr_eq(&for_pkg, &for_other));
}

#[test]
fn effective_use_flags_applies_package_use_force_and_mask() {
    let base: Vec<String> = Vec::new();
    let package_use_force = vec![("dev-libs/bar".to_string(), vec!["forceflag".to_string()])];
    let package_use_mask = vec![("dev-libs/bar".to_string(), vec!["maskflag".to_string()])];
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "",
        use_tokens: &base,
        package_use: &[],
        package_use_force: &package_use_force,
        package_use_mask: &package_use_mask,
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/bar-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "bar",
    });
    assert_eq!(use_flags, HashSet::from(["forceflag".to_string()]));
}

#[test]
fn effective_use_flags_package_use_mask_wins_over_force_on_conflict() {
    // Same flag forced and masked at the same tier: mask wins
    // (force-then-mask order).
    let base: Vec<String> = Vec::new();
    let package_use_force = vec![("dev-libs/bar".to_string(), vec!["bothflag".to_string()])];
    let package_use_mask = vec![("dev-libs/bar".to_string(), vec!["bothflag".to_string()])];
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "",
        use_tokens: &base,
        package_use: &[],
        package_use_force: &package_use_force,
        package_use_mask: &package_use_mask,
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/bar-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "bar",
    });
    assert!(!use_flags.contains("bothflag"));
}

#[test]
fn effective_use_flags_global_use_force_wins_over_a_package_use_disable() {
    // Global use.force applies last in the walk, so a package.use
    // `-flag` can never turn off a globally forced flag.
    let use_force = HashSet::from(["forceflag".to_string()]);
    let package_use = vec![("dev-libs/bar".to_string(), vec!["-forceflag".to_string()])];
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "",
        use_tokens: &[],
        package_use: &package_use,
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &use_force,
        use_mask: &HashSet::new(),
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/bar-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "bar",
    });
    assert!(use_flags.contains("forceflag"));
}

#[test]
fn effective_use_flags_global_use_mask_wins_over_a_package_use_enable() {
    // Mirror: global use.mask beats a package.use `+flag`.
    let use_mask = HashSet::from(["maskflag".to_string()]);
    let package_use = vec![("dev-libs/bar".to_string(), vec!["maskflag".to_string()])];
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "",
        use_tokens: &[],
        package_use: &package_use,
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &use_mask,
        use_stable_force: &HashSet::new(),
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &[],
        accept_keywords: &HashSet::new(),
        package_accept_keywords: &[],
        candidate_str: "dev-libs/bar-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "bar",
    });
    assert!(!use_flags.contains("maskflag"));
}

#[test]
fn effective_use_flags_applies_stable_force_and_mask_only_when_stable() {
    // `amd64` is stable in this synthetic config, so the stable-only
    // sources all apply.
    let base: Vec<String> = Vec::new();
    let use_stable_force = HashSet::from(["globalstableforce".to_string()]);
    let use_stable_mask = HashSet::from(["globalstablemask".to_string()]);
    let package_use_stable_force = vec![(
        "dev-libs/bar".to_string(),
        vec!["pkgstableforce".to_string()],
    )];
    let package_use_stable_mask = vec![(
        "dev-libs/bar".to_string(),
        vec!["pkgstablemask".to_string()],
    )];
    let accept_keywords = HashSet::from(["amd64".to_string()]);
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "",
        use_tokens: &base,
        package_use: &[],
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &use_stable_force,
        use_stable_mask: &use_stable_mask,
        package_use_stable_force: &package_use_stable_force,
        package_use_stable_mask: &package_use_stable_mask,
        keywords: &["amd64".to_string()],
        accept_keywords: &accept_keywords,
        package_accept_keywords: &[],
        candidate_str: "dev-libs/bar-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "bar",
    });
    assert_eq!(
        use_flags,
        HashSet::from([
            "globalstableforce".to_string(),
            "pkgstableforce".to_string()
        ])
    );
}

#[test]
fn effective_use_flags_skips_stable_force_and_mask_when_not_stable() {
    // `~amd64` is not stable, so no stable-only source applies.
    let base: Vec<String> = Vec::new();
    let use_stable_force = HashSet::from(["globalstableforce".to_string()]);
    let accept_keywords = HashSet::from(["~amd64".to_string()]);
    let use_flags = euf_flat(EufFlatArgs {
        iuse: "",
        use_tokens: &base,
        package_use: &[],
        package_use_force: &[],
        package_use_mask: &[],
        use_force: &HashSet::new(),
        use_mask: &HashSet::new(),
        use_stable_force: &use_stable_force,
        use_stable_mask: &HashSet::new(),
        package_use_stable_force: &[],
        package_use_stable_mask: &[],
        keywords: &["~amd64".to_string()],
        accept_keywords: &accept_keywords,
        package_accept_keywords: &[],
        candidate_str: "dev-libs/bar-1.0:0",
        build_id: None,
        category: "dev-libs",
        package: "bar",
    });
    assert!(use_flags.is_empty());
}

#[test]
fn specificity_ordered_flags_puts_the_more_specific_atom_last() {
    // The more specific atom is applied last and wins whatever its line.
    let specific_first = vec![
        (">=dev-libs/bar-1".to_string(), vec!["flag".to_string()]),
        ("dev-libs/bar".to_string(), vec!["-flag".to_string()]),
    ];
    assert!(
        specificity_ordered_flags(
            &specific_first,
            "dev-libs/bar-1.0:0",
            None,
            "dev-libs",
            "bar",
            HashSet::new(),
        )
        .contains("flag"),
        "the more specific atom must win even when written first"
    );

    let specific_last = vec![
        ("dev-libs/bar".to_string(), vec!["-flag".to_string()]),
        (">=dev-libs/bar-1".to_string(), vec!["flag".to_string()]),
    ];
    assert!(
        specificity_ordered_flags(
            &specific_last,
            "dev-libs/bar-1.0:0",
            None,
            "dev-libs",
            "bar",
            HashSet::new(),
        )
        .contains("flag")
    );

    // Equal specificity keeps line order: the later line wins.
    let equal_specificity = vec![
        (">=dev-libs/bar-1".to_string(), vec!["flag".to_string()]),
        ("<=dev-libs/bar-2".to_string(), vec!["-flag".to_string()]),
    ];
    assert!(
        !specificity_ordered_flags(
            &equal_specificity,
            "dev-libs/bar-1.0:0",
            None,
            "dev-libs",
            "bar",
            HashSet::new(),
        )
        .contains("flag"),
        "equal specificity keeps line order"
    );

    let equal_specificity_reversed = vec![
        ("<=dev-libs/bar-2".to_string(), vec!["-flag".to_string()]),
        (">=dev-libs/bar-1".to_string(), vec!["flag".to_string()]),
    ];
    assert!(
        specificity_ordered_flags(
            &equal_specificity_reversed,
            "dev-libs/bar-1.0:0",
            None,
            "dev-libs",
            "bar",
            HashSet::new(),
        )
        .contains("flag")
    );
}

#[test]
fn effective_use_flags_orders_package_use_and_package_env_by_specificity() {
    let flags = |package_use_user: &[(String, Vec<String>)],
                 package_env_use: &[(String, Vec<String>)]| {
        let config = portage_profile::Config {
            package_use_user: package_use_user.to_vec(),
            package_env_use: package_env_use.to_vec(),
            accept_keywords: HashSet::from(["amd64".to_string()]),
            ..Default::default()
        };
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &config,
            iuse: "foo",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",
            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
        .contains("foo")
    };
    let specific_first = || {
        vec![
            ("dev-libs/pkg".to_string(), vec!["-foo".to_string()]),
            ("dev-libs/*".to_string(), vec!["foo".to_string()]),
        ]
    };
    let specific_second = || {
        vec![
            ("dev-libs/*".to_string(), vec!["foo".to_string()]),
            ("dev-libs/pkg".to_string(), vec!["-foo".to_string()]),
        ]
    };
    for entries in [specific_first(), specific_second()] {
        assert!(!flags(&entries, &[]), "user package.use: specific wins");
        assert!(!flags(&[], &entries), "package.env USE: specific wins");
    }
    // Equal specificity keeps line order (the later line wins).
    let equal_later_off = || {
        vec![
            (">=dev-libs/pkg-0".to_string(), vec!["foo".to_string()]),
            ("<=dev-libs/pkg-2".to_string(), vec!["-foo".to_string()]),
        ]
    };
    let equal_later_on = || {
        vec![
            ("<=dev-libs/pkg-2".to_string(), vec!["-foo".to_string()]),
            (">=dev-libs/pkg-0".to_string(), vec!["foo".to_string()]),
        ]
    };
    assert!(!flags(&equal_later_off(), &[]));
    assert!(!flags(&[], &equal_later_off()));
    assert!(flags(&equal_later_on(), &[]));
    assert!(flags(&[], &equal_later_on()));
}

#[test]
fn resolved_use_mask_interleaves_per_level_across_sources() {
    use portage_profile::UseMaskForceLevel;
    // Per-level interleave: a later level's global `-xmc` cancels an
    // earlier level's `package.use.mask xmc`.
    let config = portage_profile::Config {
        accept_keywords: HashSet::from(["amd64".to_string()]),
        use_mask_force_levels: vec![
            UseMaskForceLevel {
                package_use_mask: vec![("dev-libs/bar".to_string(), vec!["xmc".to_string()])],
                ..Default::default()
            },
            UseMaskForceLevel {
                use_mask: vec!["-xmc".to_string()],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert!(
        !resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
            which: MaskOrForce::Mask,
            config: &config,
            candidate_str: "dev-libs/bar-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "bar",
            stable: true
        })
        .contains("xmc"),
        "a later level's global -xmc must cancel an earlier level's package.use.mask xmc"
    );
    assert!(
        !forced_or_masked_flags(ForcedOrMaskedFlagsArgs {
            iuse: "xmc",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/bar-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "bar",
            config: &config
        })
        .contains("xmc")
    );
    // Reverse level order keeps it masked (last level wins).
    let config_rev = portage_profile::Config {
        accept_keywords: HashSet::from(["amd64".to_string()]),
        use_mask_force_levels: vec![
            UseMaskForceLevel {
                use_mask: vec!["-xmc".to_string()],
                ..Default::default()
            },
            UseMaskForceLevel {
                package_use_mask: vec![("dev-libs/bar".to_string(), vec!["xmc".to_string()])],
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    assert!(
        resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
            which: MaskOrForce::Mask,
            config: &config_rev,
            candidate_str: "dev-libs/bar-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "bar",
            stable: true
        })
        .contains("xmc")
    );
}

#[test]
fn atom_specificity_ranks_exact_version_above_bare_above_wildcard() {
    assert!(atom_specificity("=dev-libs/bar-1.0") > atom_specificity("dev-libs/bar:0"));
    assert!(atom_specificity("dev-libs/bar:0") > atom_specificity("dev-libs/bar"));
    assert!(atom_specificity("dev-libs/bar") > atom_specificity("*/*"));
}

// Portage `best_match_to_list` (dep:2796-2884; oracle `probe_match.py`
// `best_match_to_list` rows, re-run live 2026-10-12):
// extended `=*` ranks 0, extended slotted −1, extended plain −2 — all below
// a bare non-extended atom (1), which is why `dev-libs/foo` keeps winning
// until `dev-libs/foo:0` (3) and `=dev-libs/foo-1*` (4) appear.
#[test]
fn atom_specificity_ranks_extended_glob_above_extended_slot_above_extended_plain() {
    assert_eq!(atom_specificity("=*/bar-*1*"), 0);
    assert_eq!(atom_specificity("*/*:0"), -1);
    assert_eq!(atom_specificity("*/*"), -2);
    assert_eq!(atom_specificity("dev-libs/*"), -2);
    assert!(atom_specificity("dev-libs/bar") > atom_specificity("=*/bar-*1*"));
    assert!(atom_specificity("=*/bar-*1*") > atom_specificity("*/*:0"));
    assert!(atom_specificity("*/*:0") > atom_specificity("*/*"));
    // Unparseable stays −2, as before.
    assert_eq!(atom_specificity("dev-libs/bar-1"), -2);
}

#[test]
fn effective_use_flags_memo_does_not_leak_between_differing_configs() {
    // The fingerprint must see a differing middle `package_use`
    // entry (same length, same first + last).
    let base = |mid_flag: &str| portage_profile::Config {
        package_use: vec![
            ("dev-libs/other".to_string(), vec!["x".to_string()]),
            ("dev-libs/pkg".to_string(), vec![mid_flag.to_string()]),
            ("dev-libs/last".to_string(), vec!["z".to_string()]),
        ],
        accept_keywords: HashSet::from(["amd64".to_string()]),
        ..Default::default()
    };
    let call = |cfg: &portage_profile::Config| {
        effective_use_flags(EffectiveUseFlagsArgs {
            config: cfg,
            iuse: "foo bar",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",

            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    let with_foo = call(&base("foo"));
    let with_bar = call(&base("bar"));
    assert!(with_foo.contains("foo") && !with_foo.contains("bar"));
    assert!(with_bar.contains("bar") && !with_bar.contains("foo"));
    // And the memo is transparent: a second call matches the uncached body.
    assert_eq!(
        call(&base("foo")).as_ref(),
        &effective_use_flags_uncached(EffectiveUseFlagsUncachedArgs {
            config: &base("foo"),
            iuse: "foo bar",
            keywords: &["amd64".to_string()],
            candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
            build_id: None,
            category: "dev-libs",
            package: "pkg",
            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    );
}

/// The fingerprint uses the frozen `use_context_base` when present
/// (the production path) and still separates `autounmask_use`.
#[test]
fn use_context_fingerprint_uses_the_frozen_base_and_separates_autounmask_use() {
    let base_config = portage_profile::Config::default();
    let frozen = portage_profile::Config {
        use_context_base: Some(portage_profile::use_context_base_fingerprint(&base_config)),
        ..base_config
    };
    let plain = use_context_fingerprint(&frozen);
    // A clone carrying the frozen base is identical...
    assert_eq!(plain, use_context_fingerprint(&frozen.clone()));
    // ...until `autounmask_use` changes, which the key must see.
    let mut with_autounmask = frozen.clone();
    with_autounmask.autounmask_use = vec![("dev-libs/foo".to_string(), vec!["flag".to_string()])];
    assert_ne!(plain, use_context_fingerprint(&with_autounmask));

    // No base (hand-built config): full content hash, content-sensitive.
    let mut unfrozen = portage_profile::Config {
        accept_keywords: HashSet::from(["amd64".to_string()]),
        ..Default::default()
    };
    let before = use_context_fingerprint(&unfrozen);
    unfrozen.accept_keywords.insert("~amd64".to_string());
    assert_ne!(before, use_context_fingerprint(&unfrozen));
}

/// The fingerprint debug-asserts on post-freeze mutation instead of
/// silently poisoning the memo.
#[test]
#[should_panic(expected = "mutated after resolve_config")]
#[cfg(debug_assertions)]
fn use_context_fingerprint_debug_asserts_on_post_freeze_mutation() {
    let base_config = portage_profile::Config::default();
    let mut frozen = portage_profile::Config {
        use_context_base: Some(portage_profile::use_context_base_fingerprint(&base_config)),
        ..base_config
    };
    frozen.accept_keywords.insert("~amd64".to_string());
    let _ = use_context_fingerprint(&frozen);
}

#[test]
fn effective_use_flags_applies_the_user_profile_level_last() {
    // The user profile is Portage's last profile node, so its
    // `package.use` and force/mask entries win over the chain levels in
    // the per-level walks. Replays S0 u04 (`package.use` enables `x`)
    // and u06/u07 (force/mask decide `(x)`/`(-x)`) at the unit level;
    // the contract pins replay the full cells against Portage 3.0.82.2.
    let user_use_level = portage_profile::ProfileUseLayer {
        make_defaults_use: vec![],
        package_use: vec![("dev-libs/pkg".to_string(), vec!["foo".to_string()])],
    };
    let user_mask_force_level = portage_profile::UseMaskForceLevel {
        use_force: vec!["bar".to_string()],
        use_mask: vec!["baz".to_string()],
        package_use_force: vec![("dev-libs/pkg".to_string(), vec!["qux".to_string()])],
        ..Default::default()
    };
    let cfg = portage_profile::Config {
        profile_use_layers: vec![
            portage_profile::ProfileUseLayer {
                make_defaults_use: vec![],
                package_use: vec![("dev-libs/pkg".to_string(), vec!["-foo".to_string()])],
            },
            user_use_level,
        ],
        use_mask_force_levels: vec![
            portage_profile::UseMaskForceLevel::default(),
            user_mask_force_level,
        ],
        accept_keywords: HashSet::from(["amd64".to_string()]),
        ..Default::default()
    };
    let flags = effective_use_flags(EffectiveUseFlagsArgs {
        config: &cfg,
        iuse: "foo bar baz qux",
        keywords: &["amd64".to_string()],
        candidate_str: "dev-libs/pkg-1.0:0/0::testrepo",
        build_id: None,
        category: "dev-libs",
        package: "pkg",

        eapi: "",
        masked_use: "",
        restrict: "",
        properties: "",
    });
    // The chain's `-foo` loses to the user level's `foo`; the user
    // level forces `bar`/`qux` and masks `baz`.
    assert!(flags.contains("foo"));
    assert!(flags.contains("bar"));
    assert!(flags.contains("qux"));
    assert!(!flags.contains("baz"));
}

/// `MASKED_USE` disables the masked flags for EAPI 10-pre only; the same
/// metadata under EAPI 9 is ignored. Portage 3.0.84 `config.setcpv()`.
#[test]
fn effective_use_flags_applies_masked_use_only_for_supporting_eapi() {
    let py12 = "python_single_target_python3_12";
    let py13 = "python_single_target_python3_13";
    let mut config = test_config();
    config.conf_use_tokens = vec![py13.to_string()];
    let args = |eapi: &'static str, masked_use: &'static str, conf: &portage_profile::Config| {
        let iuse = format!("perforce {py12} {py13}");
        effective_use_flags(EffectiveUseFlagsArgs {
            config: conf,
            iuse: &iuse,
            keywords: &["amd64".to_string()],
            candidate_str: "dev-vcs/git-1:0/0::testrepo",
            build_id: None,
            eapi,
            masked_use,
            category: "dev-vcs",
            package: "git",
            restrict: "",
            properties: "",
        })
    };
    let masked_use =
        "!perforce? ( python_single_target_python3_12 python_single_target_python3_13 )";
    let ten = args("10-pre", masked_use, &config);
    assert!(!ten.contains(py12) && !ten.contains(py13), "{ten:?}");
    let nine = args("9", masked_use, &config);
    assert!(nine.contains(py13), "EAPI 9 ignores MASKED_USE: {nine:?}");
    // Enabling the controlling flag unmasks the targets.
    config.package_use_user = vec![("dev-vcs/git".to_string(), vec!["perforce".to_string()])];
    let unmasked = args("10-pre", masked_use, &config);
    assert!(unmasked.contains(py13) && unmasked.contains("perforce"));
}

/// `candidate_masked_use_decision` reports both the conditional usemask and
/// the reasons mapping, dropping flags the profile already masks.
#[test]
fn masked_use_decision_reports_conditional_mask_and_reasons() {
    let py = "python_single_target_python3_13";
    let mut config = test_config();
    config.conf_use_tokens = vec![py.to_string()];
    let mut c = candidate("1", &["amd64"]);
    c.eapi = "10-pre".to_string();
    c.iuse = format!("perforce {}", py);
    c.masked_use = format!("!perforce? ( {} )", py);
    let decision = candidate_masked_use_decision(&c, "dev-vcs", "git", &config);
    assert_eq!(
        decision.conditional_usemask,
        HashSet::from([py.to_string()])
    );
    assert_eq!(
        decision.reasons.get(py),
        Some(&["-perforce".to_string()][..])
    );
    // A flag the profile masks keeps its profile-mask display, not a reason.
    config.use_mask = HashSet::from([py.to_string()]);
    config.use_mask_force_levels = vec![portage_profile::UseMaskForceLevel {
        use_mask: vec![py.to_string()],
        ..Default::default()
    }];
    let decision = candidate_masked_use_decision(&c, "dev-vcs", "git", &config);
    assert!(!decision.reasons.contains_key(py));
    assert!(decision.conditional_usemask.contains(py));
}

#[test]
fn candidates_with_equal_use_and_mask_sets_share_one_allocation() {
    let mut config = test_config();
    config.conf_use_tokens = vec!["shared".to_string()];
    let keywords = ["amd64".to_string()];
    let euf = |package: &str| {
        effective_use_flags(EffectiveUseFlagsArgs {
            config: &config,
            iuse: "shared other",
            keywords: &keywords,
            candidate_str: &format!("dev-libs/{package}-1.0:0/0::testrepo"),
            build_id: None,
            category: "dev-libs",
            package,
            eapi: "",
            masked_use: "",
            restrict: "",
            properties: "",
        })
    };
    let (first, second) = (euf("sharea"), euf("shareb"));
    assert_eq!(*first, HashSet::from(["shared".to_string()]));
    assert!(Rc::ptr_eq(&first, &second), "equal effective USE sets");

    let mask = |package: &str| {
        resolved_use_mask_or_force(ResolvedUseMaskOrForceArgs {
            which: MaskOrForce::Mask,
            config: &config,
            candidate_str: &format!("dev-libs/{package}-1.0:0/0::testrepo"),
            build_id: None,
            category: "dev-libs",
            package,
            stable: false,
        })
    };
    assert!(
        Rc::ptr_eq(&mask("sharea"), &mask("shareb")),
        "equal mask sets"
    );
}
