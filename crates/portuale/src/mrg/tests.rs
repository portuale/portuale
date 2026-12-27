use super::*;

fn parse(args: &[&str]) -> Result<ArgMatches, clap::Error> {
    let joined = join_optional_values(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
    let argv = std::iter::once("mrg").chain(joined.iter().map(String::as_str));
    command().try_get_matches_from(argv)
}

/// Every table short option must be unique, so no Portage short spelling
/// is ever shadowed by a clap-invented duplicate.
#[test]
fn shorts_are_pairwise_distinct() {
    let mut seen = std::collections::HashSet::new();
    for opt in OPTIONS {
        if let Some(short) = opt.short {
            assert!(
                seen.insert(short),
                "duplicate short -{short} on {}",
                opt.long
            );
        }
    }
}

/// `-pv pkg` bundles two flags exactly like argparse does, and forwards
/// independently to the emerge codepath.
#[test]
fn bundled_shorts_parse_independently() {
    let m = parse(&["-pv", "cat/pkg"]).unwrap();
    assert!(m.get_flag("pretend"));
    assert!(m.get_flag("verbose"));
    let atoms: Vec<_> = m.get_many::<String>("package").unwrap().collect();
    assert_eq!(atoms, vec!["cat/pkg"]);
    let argv = to_emerge_argv(&m);
    assert_eq!(argv, ["--pretend", "--verbose", "cat/pkg"]);
}

/// `-j4` (attached), `-j 4`/`--jobs=4` (separate) all carry the value;
/// a bare `-j` falls back to the inserted "True".
#[test]
fn jobs_value_forms_and_bare_default() {
    for args in [
        &["-j4", "-p"][..],
        &["-j", "4", "-p"][..],
        &["--jobs=4", "-p"][..],
    ] {
        let m = parse(args).unwrap();
        assert_eq!(m.get_one::<String>("jobs").map(String::as_str), Some("4"));
        assert!(m.get_flag("pretend"));
    }
    let m = parse(&["-j", "-p"]).unwrap();
    assert_eq!(
        m.get_one::<String>("jobs").map(String::as_str),
        Some("True")
    );
}

/// A bare `-D` matches Portage: a following flag OR a following atom is
/// NOT consumed as the (non-valid) value -- the option stays "True" and
/// the token stays wherever it belongs.
#[test]
fn bare_optional_value_does_not_eat_flags_or_atoms() {
    let m = parse(&["-D", "--pretend", "cat/pkg"]).unwrap();
    assert_eq!(
        m.get_one::<String>("deep").map(String::as_str),
        Some("True")
    );
    assert!(m.get_flag("pretend"));
    let atoms: Vec<_> = m.get_many::<String>("package").unwrap().collect();
    assert_eq!(atoms, vec!["cat/pkg"]);

    let m = parse(&["-D", "cat/a"]).unwrap();
    assert_eq!(
        m.get_one::<String>("deep").map(String::as_str),
        Some("True")
    );
    let atoms: Vec<_> = m.get_many::<String>("package").unwrap().collect();
    assert_eq!(atoms, vec!["cat/a"]);
}

/// `--jobs y`/`--load-average 2.5` join the separate valid-value forms
/// like `insert_optional_args` does.
#[test]
fn optional_value_separate_valid_values_are_consumed() {
    let m = parse(&["-j", "y"]).unwrap();
    assert_eq!(m.get_one::<String>("jobs").map(String::as_str), Some("y"));
    let m = parse(&["-l", "2.5"]).unwrap();
    assert_eq!(
        m.get_one::<String>("load_average").map(String::as_str),
        Some("2.5")
    );
}

/// `--columns` and its `--cols` alias name the same flag.
#[test]
fn longopt_alias_columns() {
    for args in [&["--columns"][..], &["--cols"][..]] {
        let m = parse(args).unwrap();
        assert!(m.get_flag("columns"), "{args:?}");
    }
}

/// `--solver=` (portuale-only) accepts exactly the two solvers and
/// forwards `--solver=<value>` to the emerge codepath; anything else
/// is a clap usage error, and omitting it forwards nothing (the
/// codepath defaults to portage).
#[test]
fn solver_value_forwards_to_the_emerge_codepath() {
    for value in ["portage", "pubgrub"] {
        let m = parse(&["--pretend", &format!("--solver={value}"), "cat/pkg"]).unwrap();
        assert_eq!(
            m.get_one::<String>("solver").map(String::as_str),
            Some(value)
        );
        let argv = to_emerge_argv(&m);
        assert_eq!(argv, ["--pretend", &format!("--solver={value}"), "cat/pkg"]);
    }
    assert!(parse(&["--pretend", "--solver=sat", "cat/pkg"]).is_err());
    let m = parse(&["--pretend", "cat/pkg"]).unwrap();
    assert_eq!(m.get_one::<String>("solver"), None);
    let argv = to_emerge_argv(&m);
    assert_eq!(argv, ["--pretend", "cat/pkg"]);
}

/// A required value missing (bare `--color`) is a clap usage error, and
/// so is any short spelling Portage never defined.
#[test]
fn usage_errors_are_errors() {
    for args in [&["--color"][..], &["-I"][..], &["--bogus"][..]] {
        let err = parse(args).unwrap_err();
        assert_eq!(err.exit_code(), 2, "{args:?}");
    }
}

/// A repeatable option collects its `action: "append"` list.
#[test]
fn append_collects_repeats() {
    let m = parse(&["-X", "cat/a", "--exclude", "cat/b", "--exclude=cat/c"]).unwrap();
    let vals: Vec<&str> = m
        .get_many::<String>("exclude")
        .unwrap()
        .map(String::as_str)
        .collect();
    assert_eq!(vals, vec!["cat/a", "cat/b", "cat/c"]);
}

/// `--help` is clap's own display and exits 0 (via Err kind), never
/// a parse error.
#[test]
fn help_is_ok() {
    let err = parse(&["--help"]).unwrap_err();
    assert_eq!(err.kind(), clap::error::ErrorKind::DisplayHelp);
    assert_eq!(err.exit_code(), 0);
}

/// Nothing is required: `mrg` with no args parses cleanly and
/// forwards an empty argv (the emerge codepath then reports "no
/// targets given", exactly like `emerge` with no args).
#[test]
fn empty_invocation_forwards_nothing() {
    let m = parse(&[]).unwrap();
    assert!(to_emerge_argv(&m).is_empty());
}

/// A `Flag` or toothless option forwards BARE: no `=y` / `=True`
/// spelling is ever invented for the emerge codepath.
#[test]
fn flags_forward_bare() {
    let m = parse(&["-pv", "--update", "cat/pkg"]).unwrap();
    assert_eq!(
        to_emerge_argv(&m),
        ["--pretend", "--update", "--verbose", "cat/pkg"]
    );
}

/// `mrg --read-news` parses and forwards bare to the emerge codepath
/// (which pairs it with `--ask` for the `eselect news read` prompt).
#[test]
fn read_news_forwards_bare() {
    let m = parse(&["--ask", "--read-news", "cat/pkg"]).unwrap();
    assert!(m.get_flag("ask"));
    assert!(m.get_flag("read_news"));
    assert_eq!(to_emerge_argv(&m), ["--ask", "--read-news", "cat/pkg"]);
}

/// Implemented `Value` options forward `--long=<value>`; ones the
/// emerge codepath does not implement yet forward BARE so it can name
/// them honestly.
#[test]
fn value_options_carry_or_shed_their_value() {
    let m = parse(&["--color", "n", "--with-bdeps", "y", "cat/pkg"]).unwrap();
    assert_eq!(
        to_emerge_argv(&m),
        ["--color=n", "--with-bdeps=y", "cat/pkg"]
    );

    let m = parse(&["--root=/x", "--fetchonly", "cat/a"]).unwrap();
    assert_eq!(to_emerge_argv(&m), ["--fetchonly", "--root", "cat/a"]);
}

/// Implemented `Append` options forward one `--long=<value>` per
/// occurrence; unimplemented ones forward BARE exactly once.
#[test]
fn append_repeats_per_occurrence() {
    let m = parse(&["-X", "cat/a", "--exclude", "cat/b", "cat/pkg"]).unwrap();
    assert_eq!(
        to_emerge_argv(&m),
        ["--exclude=cat/a", "--exclude=cat/b", "cat/pkg"]
    );

    let m = parse(&["--getbinpkg-exclude", "cat/a", "cat/b"]).unwrap();
    assert_eq!(to_emerge_argv(&m), ["--getbinpkg-exclude=cat/a", "cat/b"]);
}

/// 347-MRG: `--rebuild-exclude`, `--rebuild-ignore` and
/// `--usepkg-exclude` are repeatable atom lists (`action: "append"`
/// in Portage `_emerge/main.py`), forwarded like `--exclude`.
#[test]
fn rebuild_and_usepkg_exclude_forward_like_exclude() {
    let m = parse(&[
        "--rebuild-exclude",
        "cat/a",
        "--rebuild-ignore",
        "cat/b",
        "--usepkg-exclude",
        "cat/c",
        "cat/pkg",
    ])
    .unwrap();
    assert_eq!(
        to_emerge_argv(&m),
        [
            "--rebuild-exclude=cat/a",
            "--rebuild-ignore=cat/b",
            "--usepkg-exclude=cat/c",
            "cat/pkg"
        ]
    );
}

/// The `OptionalValue` bare/inserted-literal and `-j y|n` unlimited
/// forms forward BARE (the emerge codepath's strict `=` validation
/// would reject `--deep=True` / `--jobs=y`); numeric values forward
/// `--long=N`. This makes `-D`/`-j`/`-j y` mean what Portage means, and
/// `-D 2`/`-j 4` explicit.
#[test]
fn optional_values_bare_or_numeric() {
    let m = parse(&["-D", "-j", "y", "-l", "2.5", "cat/pkg"]).unwrap();
    assert_eq!(
        to_emerge_argv(&m),
        ["--deep", "--jobs", "--load-average=2.5", "cat/pkg"]
    );

    let m = parse(&["-D", "2", "-j", "4", "cat/pkg"]).unwrap();
    assert_eq!(to_emerge_argv(&m), ["--deep=2", "--jobs=4", "cat/pkg"]);
}

/// `--remote-*` parses into `ArgMatches` the remote executor reads:
/// hostname alone selects remote mode, every companion option rides
/// along, and the choice option rejects anything outside its set.
#[test]
fn remote_options_parse_for_the_remote_executor() {
    let m = parse(&[
        "--remote-hostname",
        "client.invalid",
        "--remote-user",
        "root",
        "--remote-port",
        "2222",
        "--remote-key-file",
        "/tmp/key",
        "--remote-timeout",
        "5",
        // A value starting with `-` needs the `=` form (same rule as
        // every other `Value` option: clap never swallows a following
        // flag-looking token).
        "--remote-ssh-args=-o Foo=yes",
        "--remote-strict-host-key-checking=no",
        "--remote-max-clock-skew=60",
        "--remote-root",
        "/target",
        "--remote-workdir",
        "/tmp/work",
        "--remote-portuale-binary",
        "/tmp/static-portuale",
        "--remote-portuale-dir",
        "/srv/bin",
    ])
    .unwrap();
    let get = |id: &str| m.get_one::<String>(id).map(String::as_str);
    assert_eq!(get("remote_hostname"), Some("client.invalid"));
    assert_eq!(get("remote_user"), Some("root"));
    assert_eq!(get("remote_port"), Some("2222"));
    assert_eq!(get("remote_key_file"), Some("/tmp/key"));
    assert_eq!(get("remote_timeout"), Some("5"));
    assert_eq!(get("remote_ssh_args"), Some("-o Foo=yes"));
    assert_eq!(get("remote_strict_host_key_checking"), Some("no"));
    assert_eq!(get("remote_max_clock_skew"), Some("60"));
    assert_eq!(get("remote_root"), Some("/target"));
    assert_eq!(get("remote_workdir"), Some("/tmp/work"));
    assert_eq!(get("remote_portuale_binary"), Some("/tmp/static-portuale"));
    assert_eq!(get("remote_portuale_dir"), Some("/srv/bin"));
    assert_eq!(get("remote_transport"), None);
    assert_eq!(get("remote_binpkg"), None);

    // The choice option rejects anything outside accept-new/yes/no.
    assert!(
        parse(&[
            "--remote-hostname",
            "h",
            "--remote-strict-host-key-checking=sometimes"
        ])
        .is_err()
    );
    use crate::remote::check_remote;
    // Same for the transport choice; the valid spellings parse.
    let m = parse(&["--remote-hostname", "h", "--remote-transport=local"]).unwrap();
    assert_eq!(
        m.get_one::<String>("remote_transport").map(String::as_str),
        Some("local")
    );
    assert!(parse(&["--remote-hostname", "h", "--remote-transport=pigeon"]).is_err());
    let m = parse(&[
        "--remote-hostname",
        "h",
        "--remote-etc-portage=server:/tmp/etc",
    ])
    .unwrap();
    let ctx = check_remote(&m).unwrap().expect("remote mode");
    assert_eq!(
        ctx.etc_portage,
        crate::remote::ConfigPlacement::Server("/tmp/etc".to_string())
    );
    let m = parse(&["--remote-hostname", "h", "--remote-etc-portage=bogus"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("server:<path>"));
    // Absent entirely: local mode, no remote keys set.
    let m = parse(&["--pretend", "cat/pkg"]).unwrap();
    assert_eq!(m.get_one::<String>("remote_hostname"), None);
}

/// Remote options never reach the emerge codepath's argv: remote mode
/// runs the remote executor, not `pretend::run` (so `emerge_handles`
/// needs no `--remote-*` arm and `emerge --remote-hostname` stays an
/// unknown-option error on that applet).
#[test]
fn remote_options_are_never_emerge_argv() {
    assert!(!emerge_handles("--remote-hostname"));
    assert!(!emerge_handles("--remote-user"));
    assert!(!emerge_handles("--remote-vdb"));
    assert!(!emerge_handles("--remote-edb"));
    assert!(!emerge_handles("--remote-ledger-dir"));
    assert!(!emerge_handles("--remote-require-ledger-match"));
    assert!(!emerge_handles("--remote-portuale-binary"));
    assert!(!emerge_handles("--remote-portuale-dir"));
}

/// `check_remote` validation: hostname selects remote mode with
/// documented defaults; companions without it, `user@host`, an empty
/// hostname, and unparsable numerics are usage errors.
#[test]
fn remote_consistency_and_defaults() {
    use crate::remote::{StrictHostKeyChecking, check_remote};

    let m = parse(&["--remote-hostname", "client.invalid"]).unwrap();
    let ctx = check_remote(&m).unwrap().expect("remote mode");
    assert_eq!(ctx.hostname, "client.invalid");
    assert_eq!(ctx.user, None);
    assert_eq!(ctx.port, 22);
    assert_eq!(ctx.timeout_secs, 10);
    assert_eq!(
        ctx.strict_host_key_checking,
        StrictHostKeyChecking::AcceptNew
    );
    assert_eq!(ctx.max_clock_skew_secs, 900);
    assert_eq!(ctx.root, "/");
    assert_eq!(ctx.workdir, "/var/tmp/portage-remote");
    assert_eq!(ctx.transport, crate::remote::RemoteTransport::Ssh);
    assert_eq!(ctx.binpkg, None);
    assert_eq!(
        ctx.etc_portage,
        crate::remote::ConfigPlacement::Client("/etc/portage".to_string())
    );
    // vdb/edb default off the (default) root, no ledger override,
    // protect lists unflagged.
    assert_eq!(
        ctx.vdb,
        crate::remote::ConfigPlacement::Client("/var/db/pkg".to_string())
    );
    assert_eq!(ctx.edb, None);
    assert_eq!(ctx.ledger_dir, None);
    assert!(!ctx.require_ledger_match);
    assert!(!ctx.config_protect_explicit);
    assert!(!ctx.config_protect_mask_explicit);
    // Binary placement: ship this binary, default dirs, unresolved until
    // preflight.
    assert_eq!(ctx.portuale_binary, None);
    assert_eq!(ctx.portuale_dir, None);
    assert_eq!(ctx.bin_plan, crate::remote::ClientBinPlan::Unresolved);

    let m = parse(&["--pretend", "cat/pkg"]).unwrap();
    assert!(check_remote(&m).unwrap().is_none());

    let m = parse(&["--remote-user", "root"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("--remote-hostname"));

    let m = parse(&["--remote-hostname", "root@client.invalid"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("--remote-user"));

    let m = parse(&["--remote-hostname", "h", "--remote-port", "99999"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("--remote-port"));

    let m = parse(&["--remote-hostname", "h", "--remote-timeout", "soon"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("--remote-timeout"));

    let m = parse(&["--remote-hostname", "h", "--remote-max-clock-skew", "x"]).unwrap();
    assert!(
        check_remote(&m)
            .unwrap_err()
            .contains("--remote-max-clock-skew")
    );

    // vdb takes either side, edb only server:, ledger-dir is a plain
    // path, protect flags mark explicitness.
    let m = parse(&[
        "--remote-hostname",
        "h",
        "--remote-root",
        "/client-root",
        "--remote-vdb=server:/srv/vdb",
        "--remote-ledger-dir=/srv/ledgers",
        "--remote-config-protect=/custom",
    ])
    .unwrap();
    let ctx = check_remote(&m).unwrap().expect("remote mode");
    assert_eq!(
        ctx.vdb,
        crate::remote::ConfigPlacement::Server("/srv/vdb".to_string())
    );
    assert_eq!(ctx.edb, None);
    let m = parse(&["--remote-hostname", "h", "--remote-edb=server:/srv/edb"]).unwrap();
    let edb = check_remote(&m).unwrap().expect("remote mode").edb;
    assert_eq!(edb, Some(std::path::PathBuf::from("/srv/edb")));
    assert_eq!(ctx.ledger_dir.as_deref(), Some("/srv/ledgers"));
    assert_eq!(ctx.config_protect, "/custom");
    assert!(ctx.config_protect_explicit);
    assert!(!ctx.config_protect_mask_explicit);

    let m = parse(&["--remote-hostname", "h", "--remote-require-ledger-match"]).unwrap();
    let ctx = check_remote(&m).unwrap().expect("remote mode");
    assert!(ctx.require_ledger_match);

    // Binary placement: the shipped file rides along, the dir must be
    // absolute, and both options require the hostname.
    let m = parse(&[
        "--remote-hostname",
        "h",
        "--remote-portuale-binary=/tmp/static-portuale",
        "--remote-portuale-dir=/srv/bin",
    ])
    .unwrap();
    let ctx = check_remote(&m).unwrap().expect("remote mode");
    assert_eq!(ctx.portuale_binary.as_deref(), Some("/tmp/static-portuale"));
    assert_eq!(ctx.portuale_dir.as_deref(), Some("/srv/bin"));

    let m = parse(&[
        "--remote-hostname",
        "h",
        "--remote-portuale-dir=relative/bin",
    ])
    .unwrap();
    assert!(
        check_remote(&m)
            .unwrap_err()
            .contains("--remote-portuale-dir")
    );
    let m = parse(&["--remote-portuale-binary", "/tmp/x"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("--remote-hostname"));
    let m = parse(&["--remote-portuale-dir", "/srv/bin"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("--remote-hostname"));

    let m = parse(&["--remote-require-ledger-match"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("--remote-hostname"));

    let m = parse(&["--remote-hostname", "h", "--remote-vdb=bogus"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("server:<path>"));
    let m = parse(&["--remote-hostname", "h", "--remote-edb=client:/x"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("no binhosts"));
    let m = parse(&["--remote-vdb", "server:/srv/vdb"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("--remote-hostname"));
    let m = parse(&["--remote-ledger-dir", "/srv/ledgers"]).unwrap();
    assert!(check_remote(&m).unwrap_err().contains("--remote-hostname"));
}

// ---- VDB backend selection ----

fn sel(
    flag_backend: Option<&str>,
    flag_path: Option<&str>,
    env: &[(&str, &str)],
    conf: &[(&str, &str)],
) -> Result<VdbSelection, (String, u8)> {
    let env: std::collections::HashMap<String, String> = env
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let conf: std::collections::HashMap<String, String> = conf
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    resolve_vdb_selection(
        flag_backend,
        flag_path,
        &|k| env.get(k).cloned(),
        &mut |k| conf.get(k).cloned(),
        Path::new("/r"),
    )
}

#[test]
fn vdb_backend_precedence_flag_env_conf_default() {
    let b = |s: Result<VdbSelection, _>| s.unwrap().backend;
    assert_eq!(b(sel(None, None, &[], &[])), BackendKind::Files);
    let conf = [("PORTUALE_VDB_BACKEND", "sqlite")];
    let env = [("PORTUALE_VDB_BACKEND", "redb")];
    assert_eq!(b(sel(None, None, &[], &conf)), BackendKind::Sqlite);
    assert_eq!(b(sel(None, None, &env, &conf)), BackendKind::Redb);
    assert_eq!(b(sel(Some("files"), None, &env, &conf)), BackendKind::Files);
    assert_eq!(b(sel(Some("sqlite"), None, &env, &[])), BackendKind::Sqlite);
    // An empty value is unset.
    let empty = [("PORTUALE_VDB_BACKEND", "")];
    assert_eq!(b(sel(None, None, &empty, &conf)), BackendKind::Sqlite);
    // A bad value is a usage error naming its origin.
    let (msg, code) = sel(None, None, &[("PORTUALE_VDB_BACKEND", "mysql")], &[]).unwrap_err();
    assert_eq!(code, 2);
    assert!(
        msg.contains("environment") && msg.contains("mysql"),
        "{msg}"
    );
    let (msg, _) = sel(None, None, &[], &[("PORTUALE_VDB_BACKEND", "x")]).unwrap_err();
    assert!(msg.contains("make.conf"), "{msg}");
}

#[test]
fn make_conf_is_only_read_when_flag_and_env_leave_the_choice_open() {
    let mut calls = 0;
    let r = resolve_vdb_selection(
        Some("sqlite"),
        Some("/x/db"),
        &|_| None,
        &mut |_| {
            calls += 1;
            None
        },
        Path::new("/r"),
    );
    assert!(r.is_ok());
    assert_eq!(calls, 0);
    let mut calls = 0;
    let _ = resolve_vdb_selection(
        None,
        None,
        &|_| None,
        &mut |_| {
            calls += 1;
            None
        },
        Path::new("/r"),
    );
    assert_eq!(
        calls, 1,
        "files default: one make.conf lookup, no path lookup"
    );
}

#[test]
fn vdb_path_precedence_and_per_backend_default() {
    let p = |s: Result<VdbSelection, _>| s.unwrap().path;
    assert_eq!(
        p(sel(Some("sqlite"), None, &[], &[])),
        Some(PathBuf::from("/r/var/lib/portage/vdb.sqlite"))
    );
    assert_eq!(
        p(sel(Some("redb"), None, &[], &[])),
        Some(PathBuf::from("/r/var/lib/portage/vdb.redb"))
    );
    let conf = [("PORTUALE_VDB_PATH", "/conf/db")];
    let env = [("PORTUALE_VDB_PATH", "/env/db")];
    assert_eq!(
        p(sel(Some("sqlite"), None, &[], &conf)),
        Some(PathBuf::from("/conf/db"))
    );
    assert_eq!(
        p(sel(Some("sqlite"), None, &env, &conf)),
        Some(PathBuf::from("/env/db"))
    );
    assert_eq!(
        p(sel(Some("sqlite"), Some("/flag/db"), &env, &conf)),
        Some(PathBuf::from("/flag/db"))
    );
    // The backend can come from make.conf with the path from the env.
    assert_eq!(
        p(sel(None, None, &env, &[("PORTUALE_VDB_BACKEND", "sqlite")])),
        Some(PathBuf::from("/env/db"))
    );
    // A relative path becomes absolute (children run elsewhere).
    let rel = p(sel(Some("sqlite"), Some("rel/db"), &[], &[])).unwrap();
    assert!(rel.is_absolute() && rel.ends_with("rel/db"), "{rel:?}");
}

#[test]
fn files_backend_ignores_the_path() {
    let s = sel(Some("files"), Some("/flag/db"), &[], &[]).unwrap();
    assert_eq!(s.backend, BackendKind::Files);
    assert_eq!(s.path, None);
    let s = sel(None, None, &[("PORTUALE_VDB_PATH", "/env/db")], &[]).unwrap();
    assert_eq!(s.path, None);
    let root = Path::new("/r");
    assert_eq!(
        open_vdb_backend(&s, root, false).unwrap().map(|_| ()),
        None,
        "files registers nothing"
    );
}

#[cfg(feature = "vdb-redb")]
#[test]
fn a_missing_redb_file_is_refused_with_the_convert_hint_and_not_created() {
    let dir = portage_util::TempDir::new("mrg_vdb_missing_redb");
    let path = dir.join("var/lib/portage/vdb.redb");
    let s = sel(Some("redb"), Some(path.to_str().unwrap()), &[], &[]).unwrap();
    for readonly in [true, false] {
        let e = open_vdb_backend(&s, Path::new("/some/root"), readonly)
            .err()
            .unwrap();
        assert!(
            e.contains("convert first: portuale vdb convert --from files:/some/root --to redb:"),
            "{e}"
        );
        assert!(!path.exists(), "nothing may be created");
    }
}

#[cfg(feature = "vdb-redb")]
#[test]
fn a_held_redb_file_is_busy_in_process() {
    let dir = portage_util::TempDir::new("mrg_vdb_busy_redb");
    let path = dir.join("vdb.redb");
    let held = portage_vdb::RedbDb::open(&path).unwrap();
    let s = sel(Some("redb"), Some(path.to_str().unwrap()), &[], &[]).unwrap();
    for readonly in [true, false] {
        let e = open_vdb_backend(&s, Path::new("/r"), readonly)
            .err()
            .unwrap();
        assert!(e.contains("busy") && e.contains("already open"), "{e}");
    }
    drop(held);
    assert!(open_vdb_backend(&s, Path::new("/r"), false).is_ok());
}

#[cfg(not(feature = "vdb-redb"))]
#[test]
fn redb_without_the_feature_is_refused() {
    let s = sel(Some("redb"), Some("/x/vdb.redb"), &[], &[]).unwrap();
    let e = open_vdb_backend(&s, Path::new("/r"), false).err().unwrap();
    assert!(e.contains("built without the vdb-redb feature"), "{e}");
}

#[cfg(feature = "vdb-sqlite")]
#[test]
fn a_missing_sqlite_file_is_refused_with_the_convert_hint_and_not_created() {
    let dir = portage_util::TempDir::new("mrg_vdb_missing");
    let path = dir.join("var/lib/portage/vdb.sqlite");
    let s = sel(Some("sqlite"), Some(path.to_str().unwrap()), &[], &[]).unwrap();
    let e = open_vdb_backend(&s, Path::new("/some/root"), false)
        .err()
        .unwrap();
    assert!(
        e.contains("convert first: portuale vdb convert --from files:/some/root --to sqlite:"),
        "{e}"
    );
    assert!(e.contains(path.to_str().unwrap()), "{e}");
    assert!(!path.exists(), "nothing may be created");
    assert!(!dir.join("var").exists());
}

#[cfg(not(feature = "vdb-sqlite"))]
#[test]
fn sqlite_without_the_feature_is_refused() {
    let s = sel(Some("sqlite"), Some("/x/db"), &[], &[]).unwrap();
    let e = open_vdb_backend(&s, Path::new("/r"), false).err().unwrap();
    assert!(e.contains("without the vdb-sqlite feature"), "{e}");
}

#[test]
fn vdb_options_never_reach_the_emerge_argv_or_emerge_itself() {
    let plain = parse(&["--pretend", "--update", "--deep", "dev-libs/foo"]).unwrap();
    let with = parse(&[
        "--pretend",
        "--vdb-backend=sqlite",
        "--update",
        "--vdb-path",
        "/x/db",
        "--deep",
        "dev-libs/foo",
    ])
    .unwrap();
    assert_eq!(to_emerge_argv(&plain), to_emerge_argv(&with));
    assert!(!emerge_handles("--vdb-backend"));
    assert!(!emerge_handles("--vdb-path"));
    for spec in portage_emerge_args::OPTIONS {
        assert!(
            !spec.long.contains("vdb"),
            "emerge option table gained {}",
            spec.long
        );
    }
    for (name, _) in portage_emerge_args::BOOLEAN_OPTIONS
        .iter()
        .chain(portage_emerge_args::VALUE_OPTIONS)
        .chain(portage_emerge_args::ACTIONS)
    {
        assert!(!name.contains("vdb"), "emerge option table gained {name}");
    }
    assert!(portage_emerge_args::lookup_reported("--vdb-backend").is_none());
    assert!(portage_emerge_args::lookup_reported("--vdb-path").is_none());
    // Bad backend name is a clap usage error.
    assert!(parse(&["--vdb-backend=mysql"]).is_err());
    // mrg's help names the options and the default.
    let help = command().render_long_help().to_string();
    assert!(help.contains("--vdb-backend") && help.contains("files (default"));
}

#[test]
fn a_client_vdb_refuses_the_backend_options_but_stays_files_otherwise() {
    let m = parse(&["--vdb-backend=sqlite"]).unwrap();
    let (msg, code) = setup_vdb(&m, true).unwrap_err();
    assert_eq!(code, 2);
    assert!(msg.contains("client: VDB"), "{msg}");
    let m = parse(&["--vdb-path=/x"]).unwrap();
    assert!(setup_vdb(&m, true).is_err());
    let m = parse(&["--pretend"]).unwrap();
    assert!(setup_vdb(&m, true).is_ok());
}

/// With `PORTUALE_VDB_BACKEND` / `PORTUALE_VDB_PATH` set only in make.conf,
/// `emerge`, `ebuild` (its phases' `has_version` too) and a standalone
/// `portageq` all read the sqlite database, not the files tree. The
/// database is the fixture root's VDB minus `dev-libs/samepkg`, so each
/// answer shows which one was read; the same commands under the plain
/// fixture config (no variable) read the files tree, where `samepkg` is
/// installed. `mrg` applies the same rule (`resolve_vdb_selection`).
/// Portage has no such setting, so the expectation is portuale's own
/// `mrg` behaviour.
#[cfg(feature = "vdb-sqlite")]
#[test]
fn make_conf_backend_reaches_emerge_ebuild_and_portageq() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .canonicalize()
        .unwrap();
    let tmp = portage_util::TempDir::new("vdb_make_conf_select");
    let _ = std::fs::remove_dir_all(&tmp);
    let sh = |cmd: &str| {
        let ok = std::process::Command::new("sh")
            .args(["-c", cmd])
            .status()
            .unwrap()
            .success();
        assert!(ok, "{cmd}");
    };
    // A config root identical to the fixture one, plus the two
    // make.conf lines.
    let cr = tmp.join("cr");
    std::fs::create_dir_all(cr.join("etc")).unwrap();
    for entry in std::fs::read_dir(&fixtures).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != "etc" {
            std::os::unix::fs::symlink(entry.path(), cr.join(entry.file_name())).unwrap();
        }
    }
    for entry in std::fs::read_dir(fixtures.join("etc")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_name() != "portage" {
            std::os::unix::fs::symlink(entry.path(), cr.join("etc").join(entry.file_name()))
                .unwrap();
        }
    }
    sh(&format!(
        "cp -a {} {}",
        fixtures.join("etc/portage").display(),
        cr.join("etc/portage").display()
    ));
    // The database: the fixture VDB without dev-libs/samepkg.
    let src = tmp.join("src");
    std::fs::create_dir_all(src.join("var/db")).unwrap();
    sh(&format!(
        "cp -a {} {} && rm -r {}",
        fixtures.join("var/db/pkg").display(),
        src.join("var/db/pkg").display(),
        src.join("var/db/pkg/dev-libs/samepkg-1.0").display()
    ));
    let db_path = tmp.join("vdb.sqlite");
    let db = portage_vdb::SqliteDb::open(&db_path).unwrap();
    portage_vdb::copy_all(&portage_vdb::FilesDb::new(&src), &db, false).unwrap();
    drop(db);
    let make_conf = cr.join("etc/portage/make.conf");
    let mut text = std::fs::read_to_string(&make_conf).unwrap();
    text.push_str(&format!(
        "\nPORTUALE_VDB_BACKEND=\"sqlite\"\nPORTUALE_VDB_PATH=\"{}\"\n",
        db_path.display()
    ));
    std::fs::write(&make_conf, text).unwrap();
    // An ebuild whose phase asks has_version.
    let pkg = tmp.join("pkg/dev-libs/hvprobe");
    std::fs::create_dir_all(&pkg).unwrap();
    let out = tmp.join("phase.out");
    let ebuild = pkg.join("hvprobe-1.0.ebuild");
    // One line: the `no_hand_built_vdb_paths` lint strips strings
    // line by line, so a multi-line literal's braces would count.
    let script = "EAPI=8\nSLOT=\"0\"\npkg_pretend() {\n\thas_version -r dev-libs/samepkg && echo yes > OUT || echo no > OUT\n}\n";
    std::fs::write(&ebuild, script.replace("OUT", &out.display().to_string())).unwrap();

    let bin = crate::self_exe::built_portuale_bin();
    let run = |config_root: &Path, root: &Path, args: &[&str]| {
        std::process::Command::new(&bin)
            .args(args)
            .stdin(std::process::Stdio::null())
            .env("PORTAGE_CONFIGROOT", config_root)
            .env("ROOT", root)
            .env("PORTAGE_TMPDIR", tmp.join("pt"))
            .env("PORTUALE_LOGDIR", "")
            .env("PORTAGE_LOGDIR", "")
            .env_remove("PORTUALE_VDB_BACKEND")
            .env_remove("PORTUALE_VDB_PATH")
            .env_remove("PORTUALE_VDB_ROOT")
            .env_remove("PORTUALE_VDB_IPC")
            .output()
            .expect("portuale spawns")
    };
    let root = fixtures.to_str().unwrap();
    // Scratch target roots for the `emerge` calls: the updates run
    // moves entries and records there, so the shared fixtures must
    // not serve as one. The `portageq`/`ebuild` calls stay on the
    // fixtures tree (read-only, phase-only).
    let bare_root = tmp.join("bare-root");
    std::fs::create_dir_all(&bare_root).unwrap();
    let installed_root = tmp.join("installed-root");
    std::fs::create_dir_all(&installed_root).unwrap();
    for dir in ["var", "etc"] {
        sh(&format!(
            "cp -a {} {}",
            fixtures.join(dir).display(),
            installed_root.join(dir).display()
        ));
    }
    for (config_root, installed, target) in [
        (&cr, false, bare_root.as_path()),
        (&fixtures, true, installed_root.as_path()),
    ] {
        let label = if installed {
            "files"
        } else {
            "make.conf sqlite"
        };
        // Standalone portageq.
        let o = run(
            config_root,
            &fixtures,
            &["portageq", "has_version", root, "dev-libs/samepkg"],
        );
        assert_eq!(
            o.status.code(),
            Some(if installed { 0 } else { 1 }),
            "{label}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        // emerge: a reinstall on files, a new install from the database.
        let o = run(
            config_root,
            target,
            &["emerge", "-p", "--nodeps", "dev-libs/samepkg"],
        );
        let stdout = String::from_utf8_lossy(&o.stdout);
        assert_eq!(o.status.code(), Some(0), "{label}: {stdout}");
        let mark = if installed {
            "[ebuild   R"
        } else {
            "[ebuild  N"
        };
        assert!(stdout.contains(mark), "{label}: want {mark:?} in\n{stdout}");
        // ebuild: the phase's has_version.
        let _ = std::fs::remove_dir_all(tmp.join("pt"));
        std::fs::create_dir_all(tmp.join("pt")).unwrap();
        let o = run(
            config_root,
            &fixtures,
            &["ebuild", ebuild.to_str().unwrap(), "pretend"],
        );
        assert_eq!(
            o.status.code(),
            Some(0),
            "{label}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(&out).unwrap().trim(),
            if installed { "yes" } else { "no" },
            "{label}"
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// End to end: the fixture VDB, converted to sqlite, gives the same
/// `mrg --pretend` plan as the files tree. The atoms depend on what
/// is installed (`--update --deep @world`, `--depclean`, a package
/// with dependencies). Needs the built `portuale` binary.
#[cfg(any(feature = "vdb-sqlite", feature = "vdb-redb"))]
#[test]
fn pretend_plan_is_identical_on_files_sqlite_and_redb() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    let tmp = portage_util::TempDir::new("mrg_vdb_parity");
    // A scratch copy of the fixture tree as ROOT: the updates run
    // moves entries and records mtimes on the target root, so the
    // shared fixtures must not serve as one. (`fixtures` itself is a
    // symlink, so the contents copy dereferences it.)
    let sys = tmp.join("sys");
    std::fs::create_dir_all(&sys).unwrap();
    let ok = std::process::Command::new("cp")
        .args([
            "-a",
            &format!("{}/.", fixtures.to_string_lossy()),
            &sys.to_string_lossy(),
        ])
        .status()
        .is_ok_and(|s| s.success());
    assert!(ok, "cp -a {} failed", fixtures.display());
    // (--vdb-backend=..., --vdb-path=...) of every compiled-in database
    // backend, each a conversion of the fixture root.
    #[allow(unused_mut)]
    let mut variants: Vec<[String; 2]> = Vec::new();
    let src = portage_vdb::FilesDb::new(&fixtures);
    #[cfg(feature = "vdb-sqlite")]
    {
        let p = tmp.join("vdb.sqlite");
        let dst = portage_vdb::SqliteDb::open(&p).unwrap();
        portage_vdb::copy_all(&src, &dst, false).unwrap();
        variants.push([
            "--vdb-backend=sqlite".into(),
            format!("--vdb-path={}", p.display()),
        ]);
    }
    #[cfg(feature = "vdb-redb")]
    {
        let p = tmp.join("vdb.redb");
        let dst = portage_vdb::RedbDb::open(&p).unwrap();
        portage_vdb::copy_all(&src, &dst, false).unwrap();
        drop(dst); // redb: one handle per file; mrg must be able to open it
        variants.push([
            "--vdb-backend=redb".into(),
            format!("--vdb-path={}", p.display()),
        ]);
    }
    let bin = crate::self_exe::built_portuale_bin();
    let run = |extra: &[&str], atoms: &[&str]| {
        let out = std::process::Command::new(&bin)
            .arg("mrg")
            .args(extra)
            .args(atoms)
            .stdin(std::process::Stdio::null())
            .env("PORTAGE_CONFIGROOT", &sys)
            .env("ROOT", &sys)
            .env("DISTDIR", fixtures.join("distfiles"))
            .env("PORTAGE_TMPDIR", tmp.join("pt"))
            .env("PORTUALE_DETERMINISTIC", "1")
            .env_remove("PORTUALE_VDB_BACKEND")
            .env_remove("PORTUALE_VDB_PATH")
            .output()
            .expect("portuale mrg spawns");
        assert_eq!(
            out.status.code(),
            Some(0),
            "{atoms:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        (out.stdout, out.stderr)
    };
    // A warm-up run establishes the updates record, so every
    // compared run below skips the block and the ambient repo set
    // behind it.
    run(
        &["--vdb-backend=files"],
        &["--pretend", "dev-libs/withdeps"],
    );
    for atoms in [
        &["--pretend", "--update", "--deep", "@world"][..],
        &["--pretend", "--depclean"][..],
        &["--pretend", "--update", "--deep", "dev-libs/withdeps"][..],
        &["--pretend", "--update", "--deep", "--newuse", "@world"][..],
        &["--pretend", "--noreplace", "--update", "@world"][..],
        &["--pretend", "--emptytree", "dev-libs/keeper"][..],
        &["--pretend", "--tree", "--update", "@world"][..],
        &["--pretend", "--verbose", "--update", "@world"][..],
        &[
            "--pretend",
            "--update",
            "--newuse",
            "dev-libs/changedusepkg",
        ][..],
        &[
            "--pretend",
            "--update",
            "--deep",
            "--verbose",
            "--newuse",
            "@world",
        ][..],
    ] {
        let files = run(&["--vdb-backend=files"], atoms);
        assert!(!files.0.is_empty(), "{atoms:?} printed nothing");
        for [backend, path] in &variants {
            let db = run(&[backend, path], atoms);
            assert_eq!(
                String::from_utf8_lossy(&files.0),
                String::from_utf8_lossy(&db.0),
                "{atoms:?}: files and {backend} plans differ"
            );
            assert_eq!(files.1, db.1, "{atoms:?}: {backend} stderr differs");
        }
    }
    // A missing database is refused (exit 1), not created. The
    // target root is scratch: the updates run records there, never
    // in the shared fixtures.
    for [backend, _] in &variants {
        let missing = tmp.join(format!("missing.{}", backend.rsplit('=').next().unwrap()));
        let target = tmp.join(format!("target-{}", backend.rsplit('=').next().unwrap()));
        std::fs::create_dir_all(&target).unwrap();
        let out = std::process::Command::new(&bin)
            .args(["mrg", "--pretend", backend.as_str()])
            .arg(format!("--vdb-path={}", missing.display()))
            .arg("dev-libs/withdeps")
            .env("PORTAGE_CONFIGROOT", &fixtures)
            .env("ROOT", &target)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1), "{backend}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("convert first"));
        assert!(!missing.exists());
    }
    // redb: a file held by this process is Busy for the mrg child (a
    // genuine cross-process refusal), read-only and read-write alike.
    #[cfg(feature = "vdb-redb")]
    {
        let p = tmp.join("vdb.redb");
        let held = portage_vdb::RedbDb::open(&p).unwrap();
        // Scratch target root: the updates run records there, never
        // in the shared fixtures.
        let target = tmp.join("target-redb");
        std::fs::create_dir_all(&target).unwrap();
        for extra in [&["--pretend"][..], &[][..]] {
            let out = std::process::Command::new(&bin)
                .arg("mrg")
                .args(extra)
                .arg("--vdb-backend=redb")
                .arg(format!("--vdb-path={}", p.display()))
                .arg("dev-libs/withdeps")
                .env("PORTAGE_CONFIGROOT", &fixtures)
                .env("ROOT", &target)
                .env("PORTAGE_TMPDIR", tmp.join("pt"))
                .output()
                .unwrap();
            let err = String::from_utf8_lossy(&out.stderr);
            assert_eq!(out.status.code(), Some(1), "{extra:?}: {err}");
            assert!(
                err.contains("busy") && err.contains("already open"),
                "{err}"
            );
        }
        drop(held);
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

/// End to end: `mrg --vdb-backend=redb` merges (the redb file is held
/// read-write by the merging process for the whole run) whose
/// `pkg_preinst` / `pkg_postinst` call `has_version` / `best_version`.
/// The phases reach the parent over `PORTUALE_VDB_IPC`; without it the
/// helper would get `Busy` and exit 4, failing the merge. ROOT has no
/// `var/db/pkg` at all, so every hit comes from the redb database.
/// Upgrading 1.0 -> 2.0: `pkg_preinst` sees the old instance (1.0
/// installed, 2.0 not yet, best = 1.0), and `pkg_postinst` the new one
/// (the new instance is published between the two). The socket and its
/// private directory are gone after each run.
#[cfg(feature = "vdb-redb")]
#[test]
fn redb_merge_phases_query_the_parent_over_the_pipe() {
    let tmp = portage_util::TempDir::new("vipc");
    let cfg = tmp.join("cfg");
    let repo = tmp.join("repo");
    let root = tmp.join("root");
    let ptmp = tmp.join("ptmp");
    let sock = tmp.join("s");
    for d in [
        cfg.join("etc/portage"),
        repo.join("dev-libs/hvpkg"),
        repo.join("profiles/default"),
        repo.join("metadata"),
        root.join("var/lib/portage"),
        ptmp.clone(),
        sock.clone(),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    // A one-package repository with its own minimal profile.
    std::fs::write(
        cfg.join("etc/portage/repos.conf"),
        format!(
            "[DEFAULT]\nmain-repo = hvrepo\n[hvrepo]\nlocation = {}\n",
            repo.display()
        ),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        repo.join("profiles/default"),
        cfg.join("etc/portage/make.profile"),
    )
    .unwrap();
    std::fs::write(repo.join("profiles/repo_name"), "hvrepo\n").unwrap();
    std::fs::write(
        repo.join("metadata/layout.conf"),
        "masters =\nthin-manifests = true\n",
    )
    .unwrap();
    std::fs::write(
        repo.join("profiles/default/make.defaults"),
        "ARCH=\"amd64\"\nACCEPT_KEYWORDS=\"amd64\"\n",
    )
    .unwrap();
    std::fs::write(repo.join("profiles/default/eapi"), "8\n").unwrap();
    let ebuild = r#"EAPI=8
SLOT="0"
KEYWORDS="amd64"
S="${WORKDIR}"
src_install() { insinto /usr/share/hvpkg; newins - f <<<"${PV}"; }
pkg_preinst() {
	local o="${ROOT}/hv-${PV}.log"
	echo "ipc=${PORTUALE_VDB_IPC}" >> "$o"
	has_version "=dev-libs/hvpkg-1.0" && echo "pre old=yes" >> "$o" || echo "pre old=no" >> "$o"
	has_version "=dev-libs/hvpkg-${PV}" && echo "pre self=yes" >> "$o" || echo "pre self=no" >> "$o"
	echo "pre best=$(best_version dev-libs/hvpkg)" >> "$o"
}
pkg_postinst() {
	local o="${ROOT}/hv-${PV}.log"
	has_version "=dev-libs/hvpkg-${PV}" && echo "post self=yes" >> "$o" || echo "post self=no" >> "$o"
	echo "post best=$(best_version dev-libs/hvpkg)" >> "$o"
}
"#;
    for v in ["1.0", "2.0"] {
        std::fs::write(
            repo.join(format!("dev-libs/hvpkg/hvpkg-{v}.ebuild")),
            ebuild,
        )
        .unwrap();
    }
    // An empty redb database for ROOT.
    let db = root.join("var/lib/portage/vdb.redb");
    drop(portage_vdb::RedbDb::open(&db).unwrap());

    let bin = crate::self_exe::built_portuale_bin();
    let merge = |v: &str| -> String {
        let out = std::process::Command::new(&bin)
            .arg("mrg")
            .arg("--vdb-backend=redb")
            .arg(format!("=dev-libs/hvpkg-{v}"))
            .env_clear()
            .env("EMERGE_LOG_DIR", root.join("log"))
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", std::env::var("HOME").unwrap_or_default())
            .env("TMPDIR", &sock)
            .env("PORTAGE_CONFIGROOT", &cfg)
            .env("ROOT", &root)
            .env("PORTAGE_TMPDIR", &ptmp)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("portuale mrg spawns");
        assert_eq!(
            out.status.code(),
            Some(0),
            "merge {v}:\n{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        std::fs::read_to_string(root.join(format!("hv-{v}.log"))).unwrap()
    };
    let check = |log: &str, expected: &str| {
        let (ipc, rest) = log.split_once('\n').unwrap();
        let socket = Path::new(ipc.strip_prefix("ipc=").unwrap());
        assert!(socket.is_absolute(), "PORTUALE_VDB_IPC exported: {ipc}");
        // Under TMPDIR when the path fits in a socket address, else `/tmp`; judge the
        // full path, not the parent's length (`vdb_ipc::MAX_SOCKET_PATH`).
        assert!(
            socket.as_os_str().len() <= crate::vdb_ipc::MAX_SOCKET_PATH,
            "socket path fits in sun_path: {ipc}"
        );
        if !socket.starts_with(&sock) {
            assert!(socket.starts_with("/tmp"), "{ipc}");
            // The fallback is legitimate only when the very directory
            // name the server built overflows under TMPDIR too.
            let under_tmpdir = sock
                .join(socket.parent().unwrap().file_name().unwrap())
                .join("s");
            assert!(
                under_tmpdir.as_os_str().len() > crate::vdb_ipc::MAX_SOCKET_PATH,
                "TMPDIR was skipped although the path fits: {ipc}"
            );
        }
        assert!(!socket.exists(), "socket removed after the run: {ipc}");
        assert!(
            !socket.parent().unwrap().exists(),
            "directory removed: {ipc}"
        );
        assert_eq!(rest, expected);
    };
    check(
        &merge("1.0"),
        "pre old=no\npre self=no\npre best=\npost self=yes\npost best=dev-libs/hvpkg-1.0\n",
    );
    check(
        &merge("2.0"),
        "pre old=yes\npre self=no\npre best=dev-libs/hvpkg-1.0\n\
             post self=yes\npost best=dev-libs/hvpkg-2.0\n",
    );
    // Every answer came from redb.
    assert!(!root.join("var/db/pkg").exists());
    let db = portage_vdb::RedbDb::open_readonly(&db).unwrap();
    use portage_vdb::InstalledDb;
    let live: Vec<String> = db
        .entries()
        .unwrap()
        .iter()
        .map(|k| k.to_string())
        .collect();
    assert_eq!(live, ["dev-libs/hvpkg-2.0"]);
    assert_eq!(std::fs::read_dir(&sock).unwrap().count(), 0);
}

#[test]
#[cfg(feature = "vdb-sqlite")]
fn test_stale_db_warning() {
    use std::path::PathBuf;
    let db_path = PathBuf::from("/var/lib/portage/vdb.sqlite");
    // No import mark -> None
    assert_eq!(
        stale_db_warning(None, 100, &db_path, BackendKind::Sqlite),
        None
    );
    // Same generation -> None
    assert_eq!(
        stale_db_warning(
            Some((100, "/root".to_string())),
            100,
            &db_path,
            BackendKind::Sqlite
        ),
        None
    );
    // Files generation is 0 (doesn't exist) -> None
    assert_eq!(
        stale_db_warning(
            Some((100, "/root".to_string())),
            0,
            &db_path,
            BackendKind::Sqlite
        ),
        None
    );
    // Different generation -> Some(warning)
    let warning = stale_db_warning(
        Some((100, "/root".to_string())),
        200,
        &db_path,
        BackendKind::Sqlite,
    );
    assert!(warning.is_some());
    let w = warning.unwrap();
    assert!(w.contains("!!!"));
    assert!(w.contains("/root/var/db/pkg"));
    assert!(w.contains("portuale vdb convert --force"));
    assert!(w.contains("--from files:/root"));
    assert!(w.contains("--to sqlite:"));
}

#[test]
#[cfg(feature = "vdb-sqlite")]
fn test_pending_entries_warnings() {
    use std::path::PathBuf;
    let db = PathBuf::from("/var/lib/portage/vdb.sqlite");
    assert!(pending_entries_warnings(&[], &db, BackendKind::Sqlite).is_empty());
    let w = pending_entries_warnings(
        &[portage_vdb::EntryKey::new("dev-libs", "a-1.0")],
        &db,
        BackendKind::Sqlite,
    );
    assert_eq!(w.len(), 1);
    assert!(w[0].starts_with("!!! dev-libs/a-1.0 "), "{}", w[0]);
    assert!(w[0].contains("portuale vdb status sqlite:/var/lib/portage/vdb.sqlite"));
    assert!(
        w[0].contains(
            "portuale vdb sweep --remove dev-libs/a-1.0 sqlite:/var/lib/portage/vdb.sqlite"
        )
    );
}
