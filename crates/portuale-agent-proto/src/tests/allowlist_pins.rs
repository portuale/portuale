//! Pins for what the agent admits per job class.
//!
//! These lists are a deliberate decision, not an accident of parsing: widening
//! one must break a test here so the docs and the threat model are revisited.

use crate::validate::QCHECK_OPTIONS;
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
