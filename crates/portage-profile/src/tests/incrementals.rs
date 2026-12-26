use super::*;

#[test]
fn use_tokens_capture_the_ordered_raw_use_values_that_produced_use_flags() {
    // `use_tokens` keeps each raw USE contribution separately, in accumulation
    // order (profile chain, then conf tier), so callers can replay them onto
    // a different seed (e.g. a package's IUSE defaults) via apply_incremental.
    let root = TempDir::new("portage-profile-test-use-tokens");
    let repo = root.join("repo");
    let repo_profiles = repo.join("profiles");
    let base = repo_profiles.join("base");
    let leaf = root.join("leaf-profile");
    fs::create_dir_all(&base).unwrap();
    fs::create_dir_all(&leaf).unwrap();

    fs::write(base.join("make.defaults"), "USE=\"foo\"\n").unwrap();
    fs::write(leaf.join("parent"), "../repo/profiles/base\n").unwrap();
    fs::write(leaf.join("make.defaults"), "USE=\"-foo bar\"\n").unwrap();

    let portage_dir = root.join("etc/portage");
    fs::create_dir_all(&portage_dir).unwrap();
    let make_profile = portage_dir.join("make.profile");
    let _ = fs::remove_file(&make_profile);
    #[cfg(unix)]
    std::os::unix::fs::symlink(&leaf, &make_profile).unwrap();
    fs::write(portage_dir.join("make.conf"), "USE=\"baz\"\n").unwrap();

    let config = resolve_config(ResolveConfigArgs {
        config_root: &root,
        main_repo_location: &repo,
        overlay_repos: &[],
        repo_aliases: &[],
        main_repo_name: "testrepo",
        repo_masters: &HashMap::new(),
        eroot: &root,
    })
    .expect("config must resolve");
    assert_eq!(
        config.use_tokens,
        vec!["foo".to_string(), "-foo bar".to_string()]
    );
    assert_eq!(config.conf_use_tokens, vec!["baz".to_string()]);
    let mut replayed = HashSet::new();
    for token in config.use_tokens.iter().chain(&config.conf_use_tokens) {
        apply_use_incremental(token, &mut replayed);
    }
    assert_eq!(replayed, config.use_flags);
}

#[test]
fn apply_incremental_is_reusable_for_per_package_use_overrides() {
    let mut set = HashSet::from(["foo".to_string()]);
    apply_incremental("flag1 -foo +flag2", &mut set);
    assert_eq!(
        set,
        HashSet::from(["flag1".to_string(), "flag2".to_string()])
    );
}

#[test]
fn apply_use_incremental_removes_a_prefix_wildcard() {
    // `-video_cards_*` drops every accumulated `video_cards_` flag (Portage
    // config.py prefix-wildcard removal). Tokens arrive already prefixed by the
    // USE_EXPAND fold, so the positive token here is the full flag name.
    let mut set = HashSet::from([
        "X".to_string(),
        "video_cards_dummy".to_string(),
        "video_cards_intel".to_string(),
    ]);
    apply_use_incremental("-video_cards_* video_cards_intel", &mut set);
    assert_eq!(
        set,
        HashSet::from(["X".to_string(), "video_cards_intel".to_string()])
    );

    // No accumulated match -> no-op (the literal `video_cards_*` is
    // discarded, not added).
    let mut set = HashSet::from(["X".to_string()]);
    apply_use_incremental("-video_cards_*", &mut set);
    assert_eq!(set, HashSet::from(["X".to_string()]));

    // The generic applier keeps its exact-removal semantics: it must
    // NOT expand `_*` (the wildcard arm is USE-scoped in Portage).
    let mut set = HashSet::from(["video_cards_dummy".to_string()]);
    apply_incremental("-video_cards_*", &mut set);
    assert_eq!(set, HashSet::from(["video_cards_dummy".to_string()]));

    // Plain tokens are unchanged: `-*` clears, `-flag` removes,
    // `+flag`/`flag` add.
    let mut set = HashSet::from(["a".to_string(), "b".to_string()]);
    apply_use_incremental("-* b +c d", &mut set);
    assert_eq!(
        set,
        HashSet::from(["b".to_string(), "c".to_string(), "d".to_string()])
    );
    apply_use_incremental("-b -c", &mut set);
    assert_eq!(set, HashSet::from(["d".to_string()]));

    // The iter variant behaves identically.
    let mut set = HashSet::from([
        "sane_backends_hp".to_string(),
        "sane_backends_hp3500".to_string(),
    ]);
    apply_use_incremental_iter(&["-sane_backends_*", "sane_backends_hp"], &mut set);
    assert_eq!(set, HashSet::from(["sane_backends_hp".to_string()]));
}

#[test]
fn stack_accept_token_layers_keeps_order_negatives_and_prune_cut() {
    // Layers stack in order; a lone `-token` stays for the acceptance step
    // instead of being collapsed into a set while `*` is still symbolic.
    let layers = vec![
        vec!["*".to_string(), "-interactive".to_string()],
        vec!["-live".to_string()],
    ];
    assert_eq!(
        stack_accept_token_layers(&layers),
        vec![
            "*".to_string(),
            "-interactive".to_string(),
            "-live".to_string()
        ]
    );
    // `prune_incremental` drops noise before the last `*`/`-*`, keeping that
    // boundary and everything after it; a trailing `-*` survives alone.
    let layers = vec![
        vec!["-*".to_string(), "@FREE".to_string()],
        vec!["MyEULA".to_string()],
    ];
    assert_eq!(
        stack_accept_token_layers(&layers),
        vec!["@FREE".to_string(), "MyEULA".to_string()]
    );
    assert_eq!(
        stack_accept_token_layers(&[vec!["*".to_string(), "-*".to_string()]]),
        vec!["-*".to_string()]
    );
}

#[test]
fn accept_value_layers_take_the_last_assignment_per_layer_in_order() {
    let raw = vec![
        (
            AcceptRawLayer::Defaults,
            "ACCEPT_PROPERTIES".to_string(),
            vec!["*".to_string()],
        ),
        (
            AcceptRawLayer::Conf,
            "ACCEPT_PROPERTIES".to_string(),
            vec!["-old".to_string()],
        ),
        (
            AcceptRawLayer::Conf,
            "ACCEPT_PROPERTIES".to_string(),
            vec!["-interactive".to_string()],
        ),
        (
            AcceptRawLayer::Env,
            "ACCEPT_PROPERTIES".to_string(),
            vec!["live".to_string()],
        ),
    ];
    assert_eq!(
        accept_value_layers(
            &raw,
            "ACCEPT_PROPERTIES",
            &[
                AcceptRawLayer::Globals,
                AcceptRawLayer::Defaults,
                AcceptRawLayer::Conf,
                AcceptRawLayer::Env,
            ]
        ),
        vec![
            vec!["*".to_string()],
            vec!["-interactive".to_string()],
            vec!["live".to_string()]
        ]
    );
}

#[test]
fn resolved_incremental_folds_stacked_sources_with_negation_and_sorts() {
    let mut config = Config::default();
    note_incremental(&mut config, "FEATURES", "b a merge-sync");
    note_incremental(&mut config, "FEATURES", "c -merge-sync");
    note_incremental(&mut config, "FEATURES", "-a d");
    assert_eq!(
        config.resolved_incremental("FEATURES"),
        Some(vec!["b".to_string(), "c".to_string(), "d".to_string()])
    );
    assert_eq!(config.resolved_incremental("CONFIG_PROTECT"), None);
}

/// A file's incremental layer is its final assignment: a second `FEATURES=`
/// line replaces the first, while earlier files' layers still stack.
/// Expected value from Portage's sourced-file semantics.
#[test]
fn a_files_incremental_layer_is_its_final_assignment() {
    let mut config = Config::default();
    note_incremental(&mut config, "FEATURES", "a b");
    let snapshot = IncrementalSnapshot::take(&config);
    note_incremental(&mut config, "FEATURES", "c");
    note_incremental(&mut config, "FEATURES", "-a d");
    snapshot.restore(&mut config);
    // The second file contributed only its final "-a d"; the first
    // file's "a b" still stacks first -> b d.
    assert_eq!(
        config.resolved_incremental("FEATURES"),
        Some(vec!["b".to_string(), "d".to_string()])
    );
    // A file that assigned nothing leaves the previous layers alone.
    let snapshot = IncrementalSnapshot::take(&config);
    snapshot.restore(&mut config);
    assert_eq!(
        config.resolved_incremental("FEATURES"),
        Some(vec!["b".to_string(), "d".to_string()])
    );
}
