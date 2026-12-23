//! Pins for what the agent admits per job class.
//!
//! These lists are a deliberate decision, not an accident of parsing: widening
//! one must break a test here so the docs and the threat model are revisited.

use crate::validate::{DISPATCH_CONF_OPTIONS, ETC_UPDATE_OPTIONS, QCHECK_OPTIONS};
use crate::{ALLOWED, InvalidArg, JobClass, validate_argv};

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn allowlist(class: JobClass) -> &'static [&'static str] {
    ALLOWED
        .iter()
        .find(|(allowed, _)| *allowed == class)
        .map(|(_, names)| *names)
        .unwrap_or_else(|| panic!("{class:?} has no allowlist row"))
}

/// A `--select`/`--deselect` job may only pretend, explain or stay quiet.
///
/// The agent runs whatever `<EPREFIX>/usr/bin/emerge` is installed, so a class
/// stays admitted even when portuale itself does not implement its option.
#[test]
fn select_list_is_exactly_pretend_verbose_quiet() {
    let pinned = ["--pretend", "--verbose", "--quiet"];
    for class in [JobClass::Select, JobClass::Deselect] {
        assert_eq!(allowlist(class), &pinned[..], "{class:?}");
    }

    let select = allowlist(JobClass::Select);
    let mut outside = 0;
    for name in allowlist(JobClass::Update) {
        if select.contains(name) {
            continue;
        }
        outside += 1;
        for action in ["--select", "--deselect"] {
            let error = validate_argv("emerge", &argv(&[action, name, "sys-apps/portage"]), &[])
                .expect_err(&format!("{action} {name} should have been refused"));
            assert_eq!(error.index, 1, "{action} {name}: {error:?}");
            assert_eq!(error.token, *name, "{action} {name}: {error:?}");
        }
    }
    assert!(
        outside > 0,
        "the Update row must hold a name Select does not"
    );

    // `--ask` is in no row at all, so the class is not what refuses it.
    for action in ["--select", "--deselect"] {
        let error = validate_argv("emerge", &argv(&[action, "--ask", "sys-apps/portage"]), &[])
            .expect_err(&format!("{action} --ask should have been refused"));
        assert_eq!(error.index, 1, "{action} --ask: {error:?}");
        assert_eq!(error.token, "--ask", "{action} --ask: {error:?}");
    }
}

/// `qcheck` admits exactly its 13 read-only options in both spellings.
#[test]
fn qcheck_options_are_the_pinned_set() {
    let pinned = [
        ("-A", "--noafk", false),
        ("-B", "--badonly", false),
        ("-H", "--nohash", false),
        ("-T", "--nomtime", false),
        ("-P", "--skip-protected", false),
        ("-p", "--prelink", false),
        ("-v", "--verbose", false),
        ("-q", "--quiet", false),
        ("-C", "--nocolor", false),
        ("-h", "--help", false),
        ("-V", "--version", false),
        ("-F", "--format", true),
        ("-s", "--skip", true),
    ];
    let actual: Vec<_> = QCHECK_OPTIONS
        .iter()
        .map(|option| (option.short, option.long, option.value))
        .collect();
    assert_eq!(actual, pinned);

    for (short, long, value) in pinned {
        for spelling in [short, long] {
            let mut words = vec![spelling];
            if value {
                words.push("value");
            }
            let validated = validate_argv("qcheck", &argv(&words), &[])
                .unwrap_or_else(|error| panic!("{spelling}: {error:?}"));
            assert_eq!(validated.class, JobClass::Sestante("qcheck"), "{spelling}");
        }
    }

    // A neighbour letter is refused; bundles go the same way.
    for word in ["-x", "-qv"] {
        assert_eq!(
            validate_argv("qcheck", &argv(&[word, "sys-apps/portage"]), &[]),
            Err(InvalidArg {
                index: 0,
                token: word.to_owned(),
                reason: "not allowed for this job".to_owned(),
            }),
            "{word}"
        );
    }
}

/// `dispatch-conf` admits exactly its six options and no config directory.
#[test]
fn dispatch_conf_options_are_exactly_the_applets_six() {
    let pinned = [
        ("-h", "--help", false),
        ("", "--version", false),
        ("", "--list", false),
        ("", "--auto", false),
        ("", "--protect-mask", true),
        ("", "--answers", true),
    ];
    let actual: Vec<_> = DISPATCH_CONF_OPTIONS
        .iter()
        .map(|option| (option.short, option.long, option.value))
        .collect();
    assert_eq!(actual, pinned);
    for (short, long, value) in pinned {
        for spelling in [short, long].into_iter().filter(|word| !word.is_empty()) {
            let mut words = vec![spelling];
            if value {
                words.push("value");
            }
            let validated = validate_argv("dispatch-conf", &argv(&words), &[])
                .unwrap_or_else(|error| panic!("{spelling}: {error:?}"));
            assert_eq!(validated.class, JobClass::Sestante("dispatch-conf"));
        }
    }
}

/// `etc-update` admits exactly its seven options and no scan path.
#[test]
fn etc_update_options_are_exactly_the_applets_seven() {
    let pinned = [
        ("-p", "--preen", false),
        ("-q", "--quiet", false),
        ("-v", "--verbose", false),
        ("-h", "--help", false),
        ("-V", "--version", false),
        ("", "--automode", true),
        ("", "--protect-mask", true),
    ];
    let actual: Vec<_> = ETC_UPDATE_OPTIONS
        .iter()
        .map(|option| (option.short, option.long, option.value))
        .collect();
    assert_eq!(actual, pinned);
    for (short, long, value) in pinned {
        for spelling in [short, long].into_iter().filter(|word| !word.is_empty()) {
            let words = match (value, long) {
                (false, _) => vec![spelling],
                (true, "--automode") => vec![spelling, "-5"],
                (true, _) => vec![spelling, "value"],
            };
            let validated = validate_argv("etc-update", &argv(&words), &[])
                .unwrap_or_else(|error| panic!("{spelling}: {error:?}"));
            assert_eq!(validated.class, JobClass::Sestante("etc-update"));
        }
    }
    // `-9` asks for confirmation in the original; a word that is no mode is refused.
    for mode in ["-9", "-1", "x"] {
        let refused = validate_argv("etc-update", &argv(&["--automode", mode]), &[]).unwrap_err();
        assert_eq!(refused.index, 1, "{mode}");
    }
}

/// A config directory would widen the scan beyond the protected tree.
#[test]
fn a_positional_is_refused_for_both_config_applets() {
    for applet in ["dispatch-conf", "etc-update"] {
        assert_eq!(
            validate_argv(applet, &argv(&["/etc/portage"]), &[]),
            Err(InvalidArg {
                index: 0,
                token: "/etc/portage".to_owned(),
                reason: "not a valid atom for this job".to_owned(),
            }),
            "{applet}"
        );
        // The `=` spelling and `--root` are not in the table.
        for word in ["--answers=u", "--protect-mask=/etc", "--root"] {
            let refused = validate_argv(applet, &argv(&[word]), &[]).unwrap_err();
            assert_eq!(
                refused.reason, "not allowed for this job",
                "{applet} {word}"
            );
        }
    }
}

/// A `revdep-rebuild` without `--pretend` would run gentoolkit's program.
#[test]
fn revdep_rebuild_without_pretend_is_refused() {
    assert_eq!(
        validate_argv("revdep-rebuild", &argv(&[]), &[]),
        Err(InvalidArg {
            index: 0,
            token: "revdep-rebuild".to_owned(),
            reason: "needs --pretend".to_owned(),
        })
    );
    assert_eq!(
        validate_argv("revdep-rebuild", &argv(&["-v"]), &[]),
        Err(InvalidArg {
            index: 0,
            token: "-v".to_owned(),
            reason: "not allowed for this job".to_owned(),
        })
    );
    assert_eq!(
        validate_argv("revdep-rebuild", &argv(&["-p", "-x"]), &[]),
        Err(InvalidArg {
            index: 1,
            token: "-x".to_owned(),
            reason: "not allowed for this job".to_owned(),
        })
    );
    for words in [&["-p"][..], &["--pretend"][..], &["-h"][..]] {
        validate_argv("revdep-rebuild", &argv(words), &[])
            .unwrap_or_else(|error| panic!("{words:?}: {error:?}"));
    }
}

/// The report may be asked for as JSON, still only with `--pretend`.
#[test]
fn revdep_rebuild_options_are_pretend_help_and_json() {
    assert_eq!(
        crate::rule_options("revdep-rebuild"),
        ["--pretend", "--help", "--json"]
    );
    for words in [
        &["-p", "--json"][..],
        &["--json", "-p"],
        &["--pretend", "--json"],
    ] {
        validate_argv("revdep-rebuild", &argv(words), &[])
            .unwrap_or_else(|error| panic!("{words:?}: {error:?}"));
    }
    assert_eq!(
        validate_argv("revdep-rebuild", &argv(&["--json"]), &[]),
        Err(InvalidArg {
            index: 0,
            token: "--json".to_owned(),
            reason: "needs --pretend".to_owned(),
        })
    );
}

/// A remote run may carry on past a failed package.
#[test]
fn mrg_admits_keep_going() {
    let words = [
        "--keep-going",
        "--getbinpkgonly",
        "--remote-hostname",
        "h",
        "@world",
    ];
    validate_argv("mrg", &argv(&words), &[]).unwrap_or_else(|error| panic!("{error:?}"));
    assert!(crate::rule_options("mrg").contains(&"--keep-going"));
}

/// The (short, long) spellings of every option the four writing applets admit.
#[test]
fn the_writing_applets_options_are_the_pinned_sets() {
    let pinned: [(&str, &[&str]); 4] = [
        (
            "euse",
            &[
                "--enable",
                "--disable",
                "--remove",
                "--prune",
                "--package",
                "--pretend",
                "--json",
            ],
        ),
        ("eix-update", &["--quiet"]),
        (
            "eclean-pkg",
            &[
                "--pretend",
                "--deep",
                "--package-names",
                "--time-limit",
                "--quiet",
                "--destructive",
                "--nocolor",
                "--ignore-failure",
            ],
        ),
        (
            "eclean-dist",
            &[
                "--pretend",
                "--deep",
                "--package-names",
                "--time-limit",
                "--quiet",
                "--destructive",
                "--nocolor",
                "--size-limit",
                "--fetch-restricted",
            ],
        ),
    ];
    for (applet, longs) in pinned {
        assert_eq!(crate::rule_options(applet), longs, "{applet}");
        assert!(crate::RULES.contains(&applet), "{applet}");
    }
}

fn admitted(applet: &'static str, words: &[&str]) -> crate::Validated {
    let validated = validate_argv(applet, &argv(words), &[])
        .unwrap_or_else(|error| panic!("{applet} {words:?}: {error:?}"));
    assert_eq!(validated.class, JobClass::Sestante(applet), "{words:?}");
    validated
}

fn refused(applet: &str, words: &[&str], index: usize, reason: &str) {
    let token = words.get(index).copied().unwrap_or(applet);
    assert_eq!(
        validate_argv(applet, &argv(words), &[]),
        Err(InvalidArg {
            index,
            token: token.to_owned(),
            reason: reason.to_owned(),
        }),
        "{applet} {words:?}"
    );
}

#[test]
fn euse_edits_one_packages_flags() {
    for mode in [
        "-E",
        "-D",
        "-R",
        "-P",
        "--enable",
        "--disable",
        "--remove",
        "--prune",
    ] {
        for package in ["-p", "--package"] {
            admitted("euse", &[mode, package, "dev-lang/python", "sqlite"]);
        }
    }
    let validated = admitted(
        "euse",
        &[
            "--pretend",
            "-D",
            "-p",
            "=dev-lang/python-3.13.0",
            "abi_x86_32",
            "x264",
            "a+b@c-d",
            "3dnow",
        ],
    );
    assert_eq!(
        validated.positionals,
        ["abi_x86_32", "x264", "a+b@c-d", "3dnow"]
    );
}

#[test]
fn euse_refuses_everything_else() {
    let not_allowed = "not allowed for this job";
    // Without a package `euse` writes `make.conf`.
    refused("euse", &["-E", "sqlite"], 0, "needs --package");
    refused(
        "euse",
        &["-p", "a/b", "sqlite"],
        0,
        "needs -E, -D, -R or -P",
    );
    refused("euse", &["-E", "-p", "a/b"], 0, "needs a USE flag");
    refused("euse", &["-E", "-D", "-p", "a/b", "x"], 1, not_allowed);
    refused(
        "euse",
        &["-E", "-p", "a/b", "-p", "c/d", "x"],
        3,
        not_allowed,
    );
    refused("euse", &["-E", "-p"], 1, "missing value");
    // A word starting with `-` is read by the applet as options, never as a flag.
    for word in [
        "-sqlite",
        "--sqlite",
        "-i",
        "-I",
        "-a",
        "-g",
        "-l",
        "-h",
        "-V",
        "-v",
        "--json=x",
        "--root",
        "--root=/x",
        "--host",
        "--vdb",
        "--package=a/b",
        "-pa/b",
        "-ED",
        "-",
    ] {
        refused("euse", &["-E", "-p", "a/b", "x", word], 4, not_allowed);
    }
    let bad = "not a USE flag";
    for word in [
        "+x", "_x", "@x", "a=b", "a b", "a/b", "../x", "x\ny", "x#", "",
    ] {
        refused("euse", &["-E", "-p", "a/b", word], 3, bad);
    }
    let atom = "not a valid atom for this job";
    for word in ["@world", "python", "a/b x", "a/b\nc/d x", "!a/b", "-E"] {
        refused("euse", &["-E", "-p", word, "x"], 2, atom);
    }
    for word in ["/etc/passwd", "./x", "a/b.ebuild"] {
        refused(
            "euse",
            &["-E", "-p", word, "x"],
            2,
            "path argument not allowed",
        );
    }
}

#[test]
fn euse_takes_upper_case_flags_and_json() {
    let validated = admitted(
        "euse",
        &["--json", "-E", "-p", "a/b", "l10n_pt-BR", "Sqlite"],
    );
    assert_eq!(validated.positionals, ["l10n_pt-BR", "Sqlite"]);
    admitted("euse", &["-E", "-p", "a/b", "x", "--json"]);
}

/// After `--` the applet reads every word as a flag, so a `-flag` word is
/// admitted there and nowhere else.
#[test]
fn euse_takes_a_negative_flag_after_the_end_of_options() {
    let validated = admitted(
        "euse",
        &["-E", "-p", "a/b", "x", "--", "-nls", "-l10n_pt-BR", "ssl"],
    );
    assert_eq!(validated.positionals, ["x", "-nls", "-l10n_pt-BR", "ssl"]);
    // After `--` there are no options, only flags.
    for word in [
        "--nls",
        "--json",
        "--root=/x",
        "-",
        "-+x",
        "a/b",
        "/x",
        "",
        "--",
    ] {
        refused(
            "euse",
            &["-E", "-p", "a/b", "--", word],
            4,
            "not a USE flag",
        );
    }
    refused("euse", &["-E", "--", "-p", "a/b"], 3, "not a USE flag");
    refused("euse", &["-E", "--", "x"], 0, "needs --package");
    refused("euse", &["-E", "-p", "a/b", "--"], 0, "needs a USE flag");
    refused(
        "euse",
        &["-E", "-p", "--", "x"],
        2,
        "not a valid atom for this job",
    );
    for applet in ["eix-update", "eclean-pkg", "eclean-dist"] {
        refused(applet, &["--"], 0, "not allowed for this job");
    }
}

#[test]
fn a_typed_euse_mode_changes_the_command() {
    let words = argv(&["-E", "-p", "a/b", "x"]);
    let refused = validate_argv("euse", &words, &[0]).unwrap_err();
    assert_eq!(refused.reason, "changes the command");
    validate_argv("euse", &words, &[3]).unwrap();
}

#[test]
fn eix_update_takes_only_quiet() {
    for words in [&[][..], &["-q"], &["--quiet"]] {
        admitted("eix-update", words);
    }
    for word in [
        "-o",
        "--output",
        "-o/x",
        "--output=/x",
        "-qo",
        "--root",
        "--json",
        "-h",
    ] {
        refused("eix-update", &["-q", word], 1, "not allowed for this job");
    }
    refused(
        "eix-update",
        &["sys-apps/portage"],
        0,
        "not allowed for this job",
    );
}

#[test]
fn eclean_takes_no_path_and_no_argument() {
    for applet in ["eclean-pkg", "eclean-dist"] {
        admitted(applet, &[]);
        admitted(applet, &["-p", "-d", "-n", "-t", "2w", "-q"]);
        admitted(
            applet,
            &[
                "--pretend",
                "--deep",
                "--package-names",
                "--time-limit",
                "10D",
                "--quiet",
            ],
        );
        for word in [
            "-e",
            "--exclude-file",
            "--exclude-file=/x",
            "-e/x",
            "-pd",
            "-h",
            "--root",
            "--root=/x",
            "--vdb=sqlite:/x",
            "--host",
            "--json",
            "sys-apps/portage",
            "/var/cache/distfiles",
        ] {
            refused(applet, &["-p", word], 1, "not allowed for this job");
        }
        admitted(applet, &["-p", "-D", "-C"]);
        admitted(applet, &["--destructive", "--nocolor"]);
        refused(applet, &["-t"], 0, "missing value");
        for value in ["2", "w", "-2w", "+2w", "2x", "--root", "/x", ""] {
            refused(applet, &["-t", value], 1, "not allowed for this job");
        }
    }
    // `-i` is interactive for distfiles, which sestante never is.
    admitted("eclean-pkg", &["-p", "-i"]);
    admitted("eclean-pkg", &["--ignore-failure"]);
    for word in ["-i", "--interactive", "--ignore-failure"] {
        refused("eclean-dist", &[word], 0, "not allowed for this job");
    }
    admitted("eclean-dist", &["-f", "-s", "10M"]);
    admitted(
        "eclean-dist",
        &["--fetch-restricted", "--size-limit", "100"],
    );
    for value in ["M", "-1M", "1T", "--root", "/x", ""] {
        refused("eclean-dist", &["-s", value], 1, "not allowed for this job");
    }
    for word in ["-f", "-s", "--size-limit", "--fetch-restricted"] {
        refused("eclean-pkg", &[word, "10M"], 0, "not allowed for this job");
    }
}

#[test]
fn profile_takes_an_action_and_for_set_one_target() {
    admitted("profile", &["show"]);
    admitted("profile", &["list"]);
    for target in [
        "1",
        "42",
        "default/linux/amd64/23.0",
        "buildovl:vivo/desktop",
        "my_repo-2:a.b+c",
    ] {
        admitted("profile", &["set", target]);
    }
    for target in [
        "", "--force", "-f", "/etc", "../x", "a/../b", "a..b", ":a", "repo:", "re.po:a", "a:b:c",
        "repo:/a", "a b", "a;id",
    ] {
        refused("profile", &["set", target], 1, "not allowed for this job");
    }
    refused("profile", &["set"], 0, "missing value");
    refused("profile", &["set", "1", "2"], 2, "not allowed for this job");
    refused(
        "profile",
        &["set", "--force", "1"],
        1,
        "not allowed for this job",
    );
    for word in ["--brief", "--root", "--json", "x"] {
        refused("profile", &["list", word], 1, "not allowed for this job");
        refused("profile", &[word], 0, "not allowed for this job");
    }
    refused("profile", &[], 0, "not allowed for this job");
    let added = validate_argv("profile", &argv(&["set", "1"]), &[0]).unwrap_err();
    assert_eq!(added.reason, "changes the command");
    assert!(crate::RULES.contains(&"profile"));
    assert!(crate::rule_options("profile").is_empty());
}
