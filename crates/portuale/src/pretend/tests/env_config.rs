use super::*;

#[test]
fn buildpkg_comes_from_the_cli_then_the_resolved_features() {
    // Portage: create_depgraph_params.py. An explicit CLI flag wins over FEATURES.
    let mut config = portage_profile::Config::default();
    config.other_vars.insert(
        "FEATURES".to_string(),
        "buildpkg binpkg-multi-instance".to_string(),
    );
    assert!(buildpkg_from_config(None, &config));
    assert!(!buildpkg_from_config(Some(false), &config));
    assert!(buildpkg_from_config(Some(true), &config));
    let mut off = portage_profile::Config::default();
    off.other_vars
        .insert("FEATURES".to_string(), "-buildpkg sandbox".to_string());
    assert!(!buildpkg_from_config(None, &off));
}

#[test]
fn pkgdir_index_trusted_folds_the_resolved_features_chain() {
    // Portage: bintree.py, populate. Trusted unless the folded chain negates the token.
    let layered = |layers: Vec<Vec<&str>>| {
        let mut config = portage_profile::Config::default();
        config.incremental_sources.insert(
            "FEATURES".to_string(),
            layers
                .into_iter()
                .map(|l| l.into_iter().map(String::from).collect())
                .collect(),
        );
        config
    };
    assert!(pkgdir_index_trusted(&portage_profile::Config::default()));
    assert!(pkgdir_index_trusted(&layered(vec![vec![
        "sandbox",
        "pkgdir-index-trusted"
    ]])));
    assert!(!pkgdir_index_trusted(&layered(vec![
        vec!["pkgdir-index-trusted"],
        vec!["-pkgdir-index-trusted"],
    ])));
    assert!(pkgdir_index_trusted(&layered(vec![
        vec!["pkgdir-index-trusted", "-*"],
        vec!["pkgdir-index-trusted"],
    ])));
    assert!(!pkgdir_index_trusted(&layered(vec![
        vec!["pkgdir-index-trusted"],
        vec!["-*"],
    ])));
    // Q3: a base layer silent on the token (the synthetic base
    // seeded when no `make.globals` is read) is not a negation.
    assert!(pkgdir_index_trusted(&layered(vec![vec![
        "unmerge-orphans"
    ]])));
    assert!(pkgdir_index_trusted(&layered(vec![
        vec!["unmerge-orphans"],
        vec!["-sandbox"],
    ])));
    let mut fallback_on = portage_profile::Config::default();
    fallback_on.other_vars.insert(
        "FEATURES".to_string(),
        "sandbox pkgdir-index-trusted".to_string(),
    );
    assert!(pkgdir_index_trusted(&fallback_on));
    let mut fallback_off = portage_profile::Config::default();
    fallback_off.other_vars.insert(
        "FEATURES".to_string(),
        "sandbox -pkgdir-index-trusted".to_string(),
    );
    assert!(!pkgdir_index_trusted(&fallback_off));
}

#[test]
fn shell_split_handles_quotes_and_escapes() {
    assert_eq!(
        shell_split("ionice -c 3 -p ${PID}"),
        ["ionice", "-c", "3", "-p", "${PID}"]
    );
    assert_eq!(
        shell_split("/bin/sh -c 'exit 7' x"),
        ["/bin/sh", "-c", "exit 7", "x"]
    );
    assert_eq!(shell_split(r#"a "b c" d"#), ["a", "b c", "d"]);
    assert_eq!(shell_split(r#"a\ b c"#), ["a b", "c"]);
    assert_eq!(shell_split("   "), Vec::<String>::new());
    // An unterminated quote consumes the rest.
    assert_eq!(shell_split("foo 'bar baz"), ["foo", "bar baz"]);
}

#[test]
fn emerge_default_opts_are_prepended_to_argv() {
    // Portage: main.py. Defaults come first so argv wins.
    let config = portage_profile::Config {
        other_vars: [(
            "EMERGE_DEFAULT_OPTS".to_string(),
            "--usepkg=n --getbinpkg=y".to_string(),
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let args: Vec<String> = ["-uDpvN", "@world"].iter().map(|s| s.to_string()).collect();
    assert_eq!(
        args_with_emerge_defaults(&config, &args),
        ["--usepkg=n", "--getbinpkg=y", "-uDpvN", "@world"]
    );

    // Same shlex-shaped splitter as `PORTAGE_IONICE_COMMAND`, so quoting is honoured.
    let quoted = portage_profile::Config {
        other_vars: [(
            "EMERGE_DEFAULT_OPTS".to_string(),
            "--exclude 'dev-libs/a b'".to_string(),
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let bare: Vec<String> = vec!["--pretend".to_string()];
    assert_eq!(
        args_with_emerge_defaults(&quoted, &bare),
        ["--exclude", "dev-libs/a b", "--pretend"]
    );

    let unset = portage_profile::Config::default();
    assert_eq!(args_with_emerge_defaults(&unset, &args), args);

    // `--ignore-default-opts` skips the variable entirely.
    let with_ignore: Vec<String> = ["--ignore-default-opts", "@world"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(
        args_with_emerge_defaults(&config, &with_ignore),
        with_ignore
    );
}

#[test]
fn default_opts_prepend_reaches_the_parser() {
    // The env words are joined before argv and parsed by the same function, so
    // an argv option wins for last-wins options. Portage: _emerge/main.py,
    // parse_opts second pass.
    let config = portage_profile::Config {
        other_vars: [(
            "EMERGE_DEFAULT_OPTS".to_string(),
            "--jobs=2 --ask".to_string(),
        )]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let argv: Vec<String> = ["--jobs=4", "--ask=n", "foo"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let effective = args_with_emerge_defaults(&config, &argv);
    let opts = parse_emerge_args(&effective).expect("parses");
    assert_eq!(opts.jobs, 4);
    assert!(!opts.ask);
    assert_eq!(opts.atom_args, ["foo"]);
}

#[test]
fn config_bzip2_command_prefers_the_placed_config() {
    // A configured compressor wins; unset or empty falls back to `bzip2`.
    let configured = portage_profile::Config {
        other_vars: [("PORTAGE_BZIP2_COMMAND".to_string(), "lbzip2".to_string())]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    assert_eq!(config_bzip2_command(&configured), "lbzip2");
    assert_eq!(
        config_bzip2_command(&portage_profile::Config::default()),
        "bzip2"
    );
    let empty = portage_profile::Config {
        other_vars: [("PORTAGE_BZIP2_COMMAND".to_string(), String::new())]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    assert_eq!(config_bzip2_command(&empty), "bzip2");
}

#[test]
fn root_deps_running_root_is_none_only_when_flag_off_and_roots_coincide() {
    use std::path::{Path, PathBuf};
    let slash = || PathBuf::from("/");
    let stage = || PathBuf::from("/mnt/stage3");

    assert_eq!(
        resolve_root_deps_running_root(false, Path::new("/"), slash()),
        None
    );
    // Cross-root without the flag routes to the running root (Portage BDEPEND/IDEPEND behavior).
    assert_eq!(
        resolve_root_deps_running_root(false, Path::new("/mnt/stage3"), slash()),
        Some(slash())
    );
    // `--root-deps` forces it even when the roots coincide.
    assert_eq!(
        resolve_root_deps_running_root(true, Path::new("/"), slash()),
        Some(slash())
    );
    assert_eq!(
        resolve_root_deps_running_root(true, Path::new("/"), stage()),
        Some(stage())
    );
}
