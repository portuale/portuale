use super::*;

/// Resolves a scratch config root whose `make.conf` is a directory.
fn resolve_with_make_conf_dir(name: &str, files: &[(&str, &str)]) -> Config {
    let root = TempDir::new(name);
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let dir = root.join("etc/portage/make.conf");
    fs::create_dir_all(&dir).unwrap();
    for (name, text) in files {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, text).unwrap();
    }
    with_test_env(&[], || {
        resolve_config(ResolveConfigArgs {
            config_root: &root,
            main_repo_location: &repo,
            overlay_repos: &[],
            repo_aliases: &[],
            main_repo_name: "testrepo",
            repo_masters: &HashMap::new(),
            eroot: &root,
        })
        .expect("resolves")
    })
}

/// Portage reads `etc/portage/make.conf` as a directory when it is one
/// (`config.py:404-417` `getconfig(..., recursive=True)`; one `getconfig`
/// per file of `_recursive_file_list`, `mykeys.update`, so the last file
/// wins).
#[test]
fn make_conf_directory_last_file_wins() {
    let config = resolve_with_make_conf_dir(
        "portage-profile-test-make-conf-dir-last",
        &[("00-a", "FOO=\"1\"\n"), ("10-b", "FOO=\"2\"\n")],
    );
    assert_eq!(config.other_vars.get("FOO").map(String::as_str), Some("2"));
}

/// The expansion map is shared across the files of the directory: a later
/// file sees an earlier one's value (`util/__init__.py:756-776`, one
/// `getconfig` with a shared `expand` map).
#[test]
fn make_conf_directory_expands_across_files() {
    let config = resolve_with_make_conf_dir(
        "portage-profile-test-make-conf-dir-expand",
        &[("00-a", "FOO=\"1\"\n"), ("10-b", "BAR=\"${FOO}x\"\n")],
    );
    assert_eq!(config.other_vars.get("BAR").map(String::as_str), Some("1x"));
}

/// Editor backups, hidden files and VCS directories are never config, and
/// a nested directory is walked (`_recursive_basename_filter`,
/// `VCS_DIRS`).
#[test]
fn make_conf_directory_skips_backups_hidden_and_vcs_dirs() {
    let config = resolve_with_make_conf_dir(
        "portage-profile-test-make-conf-dir-filter",
        &[
            ("00-a", "KEPT=\"yes\"\n"),
            ("00-a~", "SKIPPED_BACKUP=\"x\"\n"),
            (".hidden", "SKIPPED_HIDDEN=\"x\"\n"),
            ("nested/50-c", "NESTED=\"yes\"\n"),
            ("CVS/60-d", "SKIPPED_CVS=\"x\"\n"),
        ],
    );
    let get = |k: &str| config.other_vars.get(k).map(String::as_str);
    assert_eq!(get("KEPT"), Some("yes"));
    assert_eq!(get("NESTED"), Some("yes"));
    assert_eq!(get("SKIPPED_BACKUP"), None);
    assert_eq!(get("SKIPPED_HIDDEN"), None);
    assert_eq!(get("SKIPPED_CVS"), None);
}

#[test]
fn logical_lines_joins_multiline_quotes_and_skips_apostrophe_comments() {
    // A `#` comment containing a lone `'` must not open a quote that
    // swallows the rest of the file (the real cnf/make.globals bug).
    let text = "# Don't edit this\n\
                FEATURES=\"a b\n\
                c d\"\n\
                # it's fine\n\
                X=\"y\" # trailing note\n\
                Z=1\n";
    let lines = logical_lines(text);
    assert_eq!(lines, vec!["FEATURES=\"a b\nc d\"", "X=\"y\"", "Z=1"]);
}

/// The escape matrix of real `getconfig` + `varexpand`, captured with
/// `portage.util.getconfig` on portage 3.0.82.2 (2026-09-16); the
/// `expand` map held `B=HELLO`. `\"`/`\\` lose their backslash in
/// the shlex stage, `\$` survives it and becomes a literal `$`, and
/// a quote that survives shlex (here from the opposite quote kind)
/// suspends expansion.
#[test]
fn shlex_and_varexpand_escape_handling_matches_portage_getconfig() {
    let scalars: HashMap<String, String> = [("B".to_string(), "HELLO".to_string())]
        .into_iter()
        .collect();
    let expand = |line: &str| {
        let (_, raw) = parse_kv_line(line).expect("kv line");
        substitute(&raw, &scalars)
    };
    assert_eq!(expand(r##"A="x \$y""##), "x $y");
    assert_eq!(expand(r##"A="x \"y\"""##), "x \"y\"");
    assert_eq!(expand(r##"A="x \\y""##), "x \\y");
    assert_eq!(expand(r##"A="x \\${B} z""##), "x ${B} z");
    assert_eq!(expand(r##"A='x \$y'"##), "x $y");
    assert_eq!(expand(r##"A='${B}'"##), "HELLO");
    assert_eq!(expand(r##"A="'${B}'""##), "'${B}'");
    assert_eq!(expand(r##"A=${B}"##), "HELLO");
    assert_eq!(expand(r##"A=$B"##), "HELLO");
    assert_eq!(expand(r##"A="$B""##), "HELLO");
    assert_eq!(expand(r##"A="\$""##), "$");
    assert_eq!(expand(r##"A="\\""##), "\\");
    assert_eq!(expand(r##"A="\$B""##), "$B");
    assert_eq!(expand(r##"A="\\$B""##), "$B");
    assert_eq!(expand(r##"A="a\nb""##), "a\\nb");
}

/// `\`+newline inside quotes, captured with `portage.util.getconfig`
/// (expand=True) on Portage 3.0.82.2 / Python 3.14.8 (2026-10-18,
/// `LLM/evidence/2026-10-18-409-s0/oracle.txt`): the pair vanishes and
/// the text on both sides is kept as is; a bare newline becomes a space.
#[test]
fn backslash_newline_in_quotes_is_removed_like_portage_getconfig() {
    let scalars = HashMap::new();
    let value = |text: &str| {
        let lines = logical_lines(text);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let (_, raw) = parse_kv_line(&lines[0]).expect("kv line");
        substitute(&raw, &scalars)
    };
    assert_eq!(value("A=\"a \\\nb\"\n"), "a b");
    assert_eq!(value("B='a \\\nb'\n"), "a b");
    assert_eq!(value("D=\"x\\\n\"\n"), "x");
    assert_eq!(value("E=\"p\\\\\nq\"\n"), "pq");
    assert_eq!(value("G=\"a\nb\"\n"), "a b");
    assert_eq!(value("H=\"a  \\\n   b\"\n"), "a     b");
}

/// Unquoted `C=a\<newline>b`: the same capture, case C, reads `a b`; the
/// token must not stop at the joined space.
#[test]
fn backslash_newline_in_an_unquoted_word_reads_as_a_space() {
    let scalars = HashMap::new();
    let value = |text: &str| {
        let lines = logical_lines(text);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let (_, raw) = parse_kv_line(&lines[0]).expect("kv line");
        substitute(&raw, &scalars)
    };
    assert_eq!(value("C=a\\\nb\n"), "a b");
}

/// The owner's `llvm-lto` env file: `package.env` values keep no
/// stray `\` from a continued `RUSTFLAGS`.
#[test]
fn env_file_continuation_lines_expand_like_portage() {
    let dir = portage_util::TempDir::new("portage-profile-test-env-continuation");
    let env = dir.path().join("llvm-lto");
    fs::write(
        &env,
        "COMMON_FLAGS=\"-O3\"\nCFLAGS=\"${COMMON_FLAGS}\"\n\
         RUSTFLAGS=\"-C target-cpu=znver3 -C opt-level=3 \\\n\
         -Clinker=clang -Clinker-plugin-lto \\\n\
         -Clink-arg=-fuse-ld=lld\"\n",
    )
    .unwrap();
    let out = expand_package_env_files(
        dir.path(),
        &["llvm-lto".to_string()],
        dir.path(),
        &HashMap::new(),
    )
    .expect("env files expand");
    let get = |k: &str| out.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
    assert_eq!(get("CFLAGS"), Some("-O3"));
    assert_eq!(
        get("RUSTFLAGS"),
        Some(
            "-C target-cpu=znver3 -C opt-level=3 -Clinker=clang -Clinker-plugin-lto -Clink-arg=-fuse-ld=lld"
        )
    );
}

fn resolve_root(
    name: &str,
    config_root: &Path,
    eroot: &Path,
    repo: &Path,
) -> Result<Config, Error> {
    resolve_config(ResolveConfigArgs {
        config_root,
        main_repo_location: repo,
        overlay_repos: &[],
        repo_aliases: &[],
        main_repo_name: name,
        repo_masters: &HashMap::new(),
        eroot,
    })
}

#[test]
fn parse_kv_line_handles_export_and_rejects_trailing_words() {
    assert_eq!(
        parse_kv_line("export FOO=\"a b\""),
        Some(("FOO", "a b".to_string()))
    );
    assert_eq!(
        parse_kv_line("export\tFOO=1"),
        Some(("FOO", "1".to_string()))
    );
    assert_eq!(
        parse_kv_line("exportFOO=keep"),
        Some(("exportFOO", "keep".to_string()))
    );
    assert_eq!(parse_kv_line("CFLAGS=-O2 -g"), None);
    assert_eq!(parse_kv_line("USE= foo bar"), None);
    assert_eq!(parse_kv_line("if true; then X=1; fi"), None);
}

#[test]
fn make_conf_export_and_eroot_portdir_expansion() {
    let root = TempDir::new("portage-profile-test-export-eroot");
    let repo = root.join("repo");
    let eroot = root.join("eroot");
    fs::create_dir_all(&repo).unwrap();
    let portage_dir = root.join("etc/portage");
    fs::create_dir_all(&portage_dir).unwrap();
    fs::write(
        portage_dir.join("make.conf"),
        "export ACCEPT_KEYWORDS=\"~amd64\"\nexport CFLAGS=\"-O3\"\nXX=\"${EROOT}|${PORTDIR}\"\n",
    )
    .unwrap();
    let config = with_test_env(&[], || {
        resolve_root("testrepo", &root, &eroot, &repo).expect("resolves")
    });
    assert_eq!(
        config.other_vars.get("CFLAGS").map(String::as_str),
        Some("-O3")
    );
    assert!(config.accept_keywords.contains("~amd64"));
    let eroot_str = eroot
        .display()
        .to_string()
        .trim_end_matches('/')
        .to_string();
    assert_eq!(
        config.other_vars.get("XX").map(String::as_str),
        Some(format!("{eroot_str}/|{}", repo.display()).as_str())
    );
    assert_eq!(config.other_vars.get("EROOT"), None);
    assert_eq!(config.other_vars.get("PORTDIR"), None);
}

#[test]
fn make_conf_syntax_and_missing_source_errors_carry_file_and_line() {
    let root = TempDir::new("portage-profile-test-mc-errors");
    let repo = root.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let portage_dir = root.join("etc/portage");
    fs::create_dir_all(&portage_dir).unwrap();
    let mc = portage_dir.join("make.conf");

    for (text, line_no, needle) in [
        (
            "# comment\n\nUSE=\"foo\nCFLAGS=-O2\n",
            3,
            "No closing quotation",
        ),
        ("\nUSE= foo bar\n", 2, "Invalid token 'bar' (not '=')"),
        (
            "source /etc/portage/nothere_c1.conf\n",
            1,
            "No such file or directory",
        ),
        ("if true; then X=1; fi\n", 1, "Invalid variable name"),
    ] {
        fs::write(&mc, text).unwrap();
        let err = with_test_env(&[], || {
            resolve_root("testrepo", &root, &root, &repo).expect_err("must fail")
        });
        assert!(
            matches!(err, Error::ConfigSyntax { line, ref detail, .. } if line == line_no && detail.contains(needle)),
            "text={text:?} err={err:?}"
        );
        assert_eq!(
            err.to_string(),
            format!("\"{}\", line {line_no}: ", mc.display())
                + match &err {
                    Error::ConfigSyntax { detail, .. } => detail.as_str(),
                    _ => unreachable!(),
                }
        );
    }
}

#[test]
fn valid_source_and_missing_package_env_files_and_env_export() {
    let root = TempDir::new("portage-profile-test-env-export-source");
    let repo = root.join("repo");
    let env_dir = root.join("etc/portage/env");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&env_dir).unwrap();
    fs::write(
        root.join("etc/portage/make.conf"),
        "source extra.conf\nXX=\"${PORTDIR}\"\n",
    )
    .unwrap();
    fs::write(root.join("etc/portage/extra.conf"), "CFLAGS=\"-O3\"\n").unwrap();
    fs::write(
        env_dir.join("e"),
        "export USE=\"foo\"\nCXXFLAGS=\"${XX}/flags\"\n",
    )
    .unwrap();
    fs::write(
        root.join("etc/portage/package.env"),
        "app-misc/b e gone\napp-misc/c missingonly\n",
    )
    .unwrap();

    let config = with_test_env(&[], || {
        resolve_root("testrepo", &root, &root, &repo)
            .expect("valid sources and missing env files resolve")
    });
    assert_eq!(
        config.other_vars.get("CFLAGS").map(String::as_str),
        Some("-O3")
    );
    assert!(
        config
            .package_env_vars
            .iter()
            .any(|(atom, vars)| atom == "app-misc/b"
                && vars.contains(&("CXXFLAGS".to_string(), format!("{}/flags", repo.display()))))
    );

    fs::write(env_dir.join("e"), "source missing_inner\n").unwrap();
    let err = with_test_env(&[], || {
        resolve_root("testrepo", &root, &root, &repo)
            .expect_err("missing sourced file in env file must fail")
    });
    match &err {
        Error::ConfigSyntax { path, line, detail } => {
            assert_eq!(
                path,
                &env_dir
                    .join("e")
                    .canonicalize()
                    .unwrap()
                    .display()
                    .to_string()
            );
            assert_eq!(*line, 1);
            assert!(
                detail.contains("missing_inner: No such file or directory"),
                "{detail}"
            );
        }
        other => panic!("unexpected error: {other:?}"),
    }
}
