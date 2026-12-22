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
