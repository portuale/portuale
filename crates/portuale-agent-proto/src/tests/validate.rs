//! The closed `emerge` allowlist.
//!
//! The per-class lists are the owner's 2026-12-04 decision, written down in
//! ponte's `docs/architecture.md` §2.1. Portage's `_emerge/main.py` is cited
//! only for the shape of an option (an action, an optional value).

use crate::split_user_extra;
use crate::validate::{QCHECK_OPTIONS, sestante_changes_command, validate_sestante_with};
use crate::{
    ALLOWED, ALLOWLIST_EXAMPLES, InvalidArg, JobClass, Validated, ValidatedOption, validate_argv,
};

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn accepts(applet: &str, words: &[&str]) -> Validated {
    validate_argv(applet, &argv(words), &[]).unwrap_or_else(|error| panic!("{words:?}: {error:?}"))
}

fn refuses(applet: &str, words: &[&str], user_extra: &[usize]) -> InvalidArg {
    validate_argv(applet, &argv(words), user_extra)
        .expect_err(&format!("{words:?} should have been refused"))
}

/// The allowlist is closed: a word the table does not know is refused.
///
/// Portage: lib/_emerge/main.py:295 (`parse_opts`); the closed set is the
/// owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn refuses_unknown_option() {
    assert_eq!(
        refuses("emerge", &["--frobnicate", "sys-apps/portage"], &[]),
        InvalidArg {
            index: 0,
            token: "--frobnicate".to_owned(),
            reason: "unknown option".to_owned(),
        }
    );
    assert_eq!(
        refuses("emerge", &["-Z", "sys-apps/portage"], &[]),
        InvalidArg {
            index: 0,
            token: "-Z".to_owned(),
            reason: "unknown option".to_owned(),
        }
    );
}

/// A user token that selects another command cannot ride in a job.
///
/// Portage: lib/_emerge/main.py:299 (the `actions` set); the class rule is the
/// owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn refuses_action_in_user_extra() {
    assert_eq!(
        refuses("emerge", &["-p", "--sync", "sys-apps/portage"], &[1]),
        InvalidArg {
            index: 1,
            token: "--sync".to_owned(),
            reason: "changes the command".to_owned(),
        }
    );
    assert_eq!(
        refuses("emerge", &["-p", "--unmerge", "sys-apps/portage"], &[1]),
        InvalidArg {
            index: 1,
            token: "--unmerge".to_owned(),
            reason: "changes the command".to_owned(),
        }
    );
}

/// The class comes from the agent's own tokens, so `--unmerge` selects
/// Unmerge and its atoms pass.
///
/// Portage: lib/_emerge/main.py:299 (the `actions` set); the class table is the
/// owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn accepts_unmerge_class_from_agent_tokens() {
    for action in ["--unmerge", "-C", "--rage-clean"] {
        let validated = accepts("emerge", &[action, "sys-apps/portage"]);
        assert_eq!(validated.class, JobClass::Unmerge, "{action}");
        assert_eq!(validated.positionals, ["sys-apps/portage"], "{action}");
    }
}

/// `--ask` would stop the job at a prompt no v0 client can answer.
///
/// Portage: lib/_emerge/main.py:325 (`--ask` is an optional-value option); the
/// refusal is the owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn refuses_ask_short_and_long() {
    for words in [
        &["-a", "sys-apps/portage"][..],
        &["--ask", "sys-apps/portage"][..],
        &["--ask=y", "sys-apps/portage"][..],
    ] {
        assert_eq!(
            refuses("emerge", words, &[]),
            InvalidArg {
                index: 0,
                token: words[0].to_owned(),
                reason: "set by the agent".to_owned(),
            },
            "{words:?}"
        );
    }
}

/// `--color` belongs to the agent's terminal, not the request.
///
/// Portage: lib/_emerge/main.py:325 (the `--color` argument option); the
/// refusal is the owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn refuses_color() {
    assert_eq!(
        refuses("emerge", &["--color", "y", "sys-apps/portage"], &[]),
        InvalidArg {
            index: 0,
            token: "--color".to_owned(),
            reason: "set by the agent".to_owned(),
        }
    );
}

/// The agent appends `--ignore-default-opts` itself; a request cannot.
///
/// Portage: lib/_emerge/main.py:18 (the option list); the rule is the owner's
/// decision (ponte `docs/architecture.md` §2.1).
#[test]
fn refuses_ignore_default_opts() {
    assert_eq!(
        refuses(
            "emerge",
            &["--ignore-default-opts", "-p", "sys-apps/portage"],
            &[]
        ),
        InvalidArg {
            index: 0,
            token: "--ignore-default-opts".to_owned(),
            reason: "set by the agent".to_owned(),
        }
    );
}

/// Options that move the target system are refused in every class.
///
/// Portage: lib/_emerge/main.py:325 (`--root`, `--config-root`, `--sysroot`,
/// `--prefix`); the refusal is the owner's decision (ponte
/// `docs/architecture.md` §2.1).
#[test]
fn refuses_root_config_root_sysroot_prefix() {
    for words in [
        &["--root=/x", "sys-apps/portage"][..],
        &["--root", "/x", "sys-apps/portage"][..],
        &["--config-root=/x", "sys-apps/portage"][..],
        &["--sysroot=/x", "sys-apps/portage"][..],
        &["--prefix=/x", "sys-apps/portage"][..],
    ] {
        assert_eq!(
            refuses("emerge", words, &[]),
            InvalidArg {
                index: 0,
                token: words[0].to_owned(),
                reason: "moves the target system".to_owned(),
            },
            "{words:?}"
        );
    }
}

/// A job cannot ask for more than the agent's own ceiling.
///
/// Portage: lib/_emerge/main.py:325 (`--jobs` is an optional integer); the
/// ceiling is the owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn refuses_jobs_above_max() {
    for words in [&["--jobs=17"][..], &["-j17"][..], &["--jobs=0"][..]] {
        assert_eq!(
            refuses("emerge", words, &[]),
            InvalidArg {
                index: 0,
                token: words[0].to_owned(),
                reason: "above the agent's maximum".to_owned(),
            },
            "{words:?}"
        );
    }
    assert_eq!(
        refuses("emerge", &["--jobs", "17", "sys-apps/portage"], &[]),
        InvalidArg {
            index: 1,
            token: "17".to_owned(),
            reason: "above the agent's maximum".to_owned(),
        }
    );
}

/// `--jobs` needs a value in range; bare forms are refused.
///
/// Portage: lib/_emerge/main.py:295 (`insert_optional_args`) and :325
/// (`--jobs`); the requirement is the owner's decision (ponte
/// `docs/architecture.md` §2.1).
#[test]
fn refuses_bare_jobs() {
    for words in [&["-j"][..], &["--jobs"][..], &["-uDj"][..]] {
        assert_eq!(
            refuses("emerge", words, &[]),
            InvalidArg {
                index: 0,
                token: words[0].to_owned(),
                reason: "above the agent's maximum".to_owned(),
            },
            "{words:?}"
        );
    }
}

/// A closed per-class set: known to `emerge`, still refused here.
///
/// Portage: lib/_emerge/main.py:299 and :325 (the actions and argument
/// options); the per-class set is the owner's decision (ponte
/// `docs/architecture.md` §2.1).
#[test]
fn refuses_known_options_outside_the_class() {
    let cases: &[(&[&str], usize, &str)] = &[
        (&["--autounmask-write=y"], 0, "not allowed for this job"),
        (&["--autounmask-continue"], 0, "not allowed for this job"),
        (&["--accept-properties=*"], 0, "not allowed for this job"),
        (&["--accept-restrict=*"], 0, "not allowed for this job"),
        (&["--quickpkg-direct-root=/"], 0, "not allowed for this job"),
        (&["--nodeps"], 0, "not allowed for this job"),
        (&["--backtrack=1000"], 0, "above the agent's maximum"),
        (&["--autounmask=y"], 0, "not allowed for this job"),
        (&["--autounmask", "y"], 1, "not allowed for this job"),
        (
            &["--unmerge", "--update", "sys-apps/portage"],
            1,
            "not allowed for this job",
        ),
    ];
    for (words, index, reason) in cases {
        assert_eq!(
            refuses("emerge", words, &[]),
            InvalidArg {
                index: *index,
                token: words[*index].to_owned(),
                reason: (*reason).to_owned(),
            },
            "{words:?}"
        );
    }
    // The one accepted spelling of `--autounmask`.
    assert_eq!(
        accepts("emerge", &["--autounmask=n", "sys-apps/portage"]).class,
        JobClass::Update
    );
}

/// The owner admitted the binpkg switches in Update.
///
/// Portage: lib/_emerge/main.py:325 (`--getbinpkg`, `--getbinpkgonly`); the
/// admission is the owner's 2026-12-04 decision (ponte
/// `docs/architecture.md` §2.1).
#[test]
fn accepts_getbinpkg_in_update() {
    for flag in [
        "--getbinpkg",
        "-g",
        "--getbinpkg=y",
        "--getbinpkgonly",
        "-G",
    ] {
        let validated = accepts("emerge", &[flag, "sys-apps/portage"]);
        assert_eq!(validated.class, JobClass::Update, "{flag}");
        assert_eq!(validated.positionals, ["sys-apps/portage"], "{flag}");
    }
}

/// A sync job names repositories, not atoms.
///
/// Portage: lib/_emerge/main.py:299 (`--sync` is an action); the positional
/// rule is the owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn sync_takes_repository_names_only() {
    for name in ["gentoo", "gentoo_overlay-1"] {
        let validated = accepts("emerge", &["--sync", name]);
        assert_eq!(validated.class, JobClass::Sync);
        assert_eq!(validated.positionals, [name]);
    }
    for name in ["gentoo/x", "@world", "gentoo.overlay", "a b"] {
        assert_eq!(
            refuses("emerge", &["--sync", name], &[]),
            InvalidArg {
                index: 1,
                token: name.to_owned(),
                reason: "not a repository name".to_owned(),
            },
            "{name}"
        );
    }
}

/// Every allowed long name is a row in the shared table, so a typo or a
/// removed row fails here.
///
/// Portage: lib/_emerge/main.py:18 (the option list); the table is the owner's
/// decision (ponte `docs/architecture.md` §2.1).
#[test]
fn every_allowed_name_exists_in_the_shared_table() {
    for (class, names) in ALLOWED {
        for name in *names {
            assert!(
                portage_emerge_args::lookup_long(name).is_some(),
                "{class:?} allows {name}, which is not in OPTIONS"
            );
        }
    }
    for class in [
        JobClass::Update,
        JobClass::Unmerge,
        JobClass::Depclean,
        JobClass::Sync,
        JobClass::Select,
        JobClass::Deselect,
    ] {
        assert!(
            ALLOWED.iter().any(|(allowed, _)| *allowed == class),
            "{class:?} has no row"
        );
    }
}

/// The program word is not part of the checked argv.
///
/// Portage: lib/_emerge/main.py:295 (`parse_opts` reads the words after the
/// program); the program list is the owner's decision (ponte
/// `docs/architecture.md` §2.1).
#[test]
fn refuses_an_unknown_program() {
    assert_eq!(
        refuses("bash", &["-c", "true"], &[]),
        InvalidArg {
            index: 0,
            token: "bash".to_owned(),
            reason: "program not allowed".to_owned(),
        }
    );
}

/// Environment assignments do not travel as positionals.
///
/// Portage: lib/_emerge/main.py:295 (`parse_opts` takes atoms, not
/// assignments); the refusal is the owner's decision (ponte
/// `docs/architecture.md` §2.1).
#[test]
fn refuses_env_assignment() {
    assert_eq!(
        refuses("emerge", &["MAKEOPTS=-j2", "sys-apps/portage"], &[]),
        InvalidArg {
            index: 0,
            token: "MAKEOPTS=-j2".to_owned(),
            reason: "environment assignment".to_owned(),
        }
    );
}

/// A path could name an ebuild or a binary package, which is arbitrary code
/// from root.
///
/// Portage: lib/_emerge/main.py:295 (`parse_opts` takes atoms); the refusal is
/// the owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn refuses_path_positionals() {
    for word in ["/x", "./x", "x.ebuild", "x.tbz2", "x.xpak", "x.gpkg.tar"] {
        assert_eq!(
            refuses("emerge", &[word], &[]),
            InvalidArg {
                index: 0,
                token: word.to_owned(),
                reason: "path argument not allowed".to_owned(),
            },
            "{word}"
        );
    }
}

/// Shell syntax stays a literal token and fails the atom check.
///
/// Portage: lib/_emerge/main.py:295 (`parse_opts` takes atoms); no shell is
/// involved (ponte `docs/architecture.md` §2.1).
#[test]
fn metacharacters_stay_literal_and_fail() {
    for word in [";", "|", "&", ">", "`", "$(", "$HOME", "*"] {
        assert_eq!(
            refuses("emerge", &[word], &[]),
            InvalidArg {
                index: 0,
                token: word.to_owned(),
                reason: "not a valid atom for this job".to_owned(),
            },
            "{word}"
        );
    }
}

/// A short letter and its long spelling are the same option.
///
/// Portage: lib/_emerge/main.py:18 (the short/long table); the accepted set is
/// the owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn short_and_long_forms_both_accepted() {
    let pairs = [
        ("-p", "--pretend"),
        ("-v", "--verbose"),
        ("-q", "--quiet"),
        ("-u", "--update"),
        ("-N", "--newuse"),
        ("-U", "--changed-use"),
        ("-g", "--getbinpkg"),
        ("-G", "--getbinpkgonly"),
        ("-k", "--usepkg"),
        ("-K", "--usepkgonly"),
        ("-1", "--oneshot"),
        ("-t", "--tree"),
        ("-e", "--emptytree"),
        ("-b", "--buildpkg"),
        ("-f", "--fetchonly"),
        ("-F", "--fetch-all-uri"),
    ];
    for (short, long) in pairs {
        let short_form = accepts("emerge", &[short, "sys-apps/portage"]);
        let long_form = accepts("emerge", &[long, "sys-apps/portage"]);
        assert_eq!(short_form.class, long_form.class, "{short} vs {long}");
        assert_eq!(
            short_form.positionals, long_form.positionals,
            "{short} vs {long}"
        );
    }
}

/// A request reports every option it used, with its index, and never the
/// class's own action word.
#[test]
fn validate_argv_reports_the_accepted_options() {
    let validated = accepts("emerge", &["--pretend", "--verbose", "sys-apps/portage"]);
    assert_eq!(
        validated.options,
        [
            ValidatedOption {
                long: "--pretend".to_owned(),
                index: 0,
            },
            ValidatedOption {
                long: "--verbose".to_owned(),
                index: 1,
            },
        ]
    );

    let action = accepts("emerge", &["--unmerge", "-p", "sys-apps/portage"]);
    assert_eq!(action.class, JobClass::Unmerge);
    assert_eq!(
        action.options,
        [ValidatedOption {
            long: "--pretend".to_owned(),
            index: 1,
        }]
    );

    let qcheck = accepts("qcheck", &["-q", "sys-apps/portage"]);
    assert_eq!(
        qcheck.options,
        [ValidatedOption {
            long: "--quiet".to_owned(),
            index: 0,
        }]
    );

    let revdep = accepts("revdep-rebuild", &["--pretend"]);
    assert_eq!(
        revdep.options,
        [ValidatedOption {
            long: "--pretend".to_owned(),
            index: 0,
        }]
    );
}

/// A bundle is read letter by letter, and one bad letter refuses the whole
/// word at its own index.
///
/// Portage: lib/_emerge/main.py:295 (`insert_optional_args` and argparse
/// clusters short flags); the accepted letters are the owner's decision
/// (ponte `docs/architecture.md` §2.1).
#[test]
fn bundles_are_validated_letter_by_letter() {
    let validated = accepts("emerge", &["-uDvN", "sys-apps/portage"]);
    assert_eq!(validated.class, JobClass::Update);
    assert_eq!(validated.positionals, ["sys-apps/portage"]);
    assert_eq!(
        refuses("emerge", &["-uDa", "sys-apps/portage"], &[]),
        InvalidArg {
            index: 0,
            token: "-uDa".to_owned(),
            reason: "set by the agent".to_owned(),
        }
    );
}

/// An optional value is consumed only when it is one of its spellings.
///
/// Portage: lib/_emerge/main.py:295 (`insert_optional_args`) and :325
/// (`--usepkg`); the option is in the owner's set (ponte
/// `docs/architecture.md` §2.1).
#[test]
fn optional_value_with_and_without_value() {
    let bare = accepts("emerge", &["--usepkg", "sys-apps/portage"]);
    assert_eq!(bare.positionals, ["sys-apps/portage"]);
    let valued = accepts("emerge", &["--usepkg", "n", "sys-apps/portage"]);
    assert_eq!(valued.positionals, ["sys-apps/portage"]);
}

/// A user word that an agent option consumes is its value, exactly as
/// `emerge` reads it.
///
/// Portage: lib/_emerge/main.py:295 (`parse_opts` gives `--exclude` the next
/// word); the rule is the owner's decision (ponte `docs/architecture.md`
/// §2.1).
#[test]
fn user_text_consumed_as_value_is_judged_as_value() {
    let validated = validate_argv(
        "emerge",
        &argv(&["--exclude", "--root=/x", "sys-apps/portage"]),
        &[1],
    )
    .expect("the root-looking word is the exclude value");
    assert_eq!(validated.class, JobClass::Update);
    assert_eq!(validated.positionals, ["sys-apps/portage"]);

    // The same word on its own is an option and moves the target system.
    assert_eq!(
        validate_argv("emerge", &argv(&["--root=/x", "sys-apps/portage"]), &[0]),
        Err(InvalidArg {
            index: 0,
            token: "--root=/x".to_owned(),
            reason: "moves the target system".to_owned(),
        })
    );
}

/// The sestante applets take only their own exact options, with no bundling.
///
/// The applet rows are the owner's decision (ponte `docs/architecture.md`
/// §2.1); their option shape is sestante's, not `emerge`'s.
#[test]
fn sestante_applets_take_only_their_options() {
    assert_eq!(
        accepts("revdep-rebuild", &["-p"]).class,
        JobClass::Sestante("revdep-rebuild")
    );
    assert!(validate_argv("revdep-rebuild", &argv(&[]), &[]).is_err());
    assert_eq!(
        refuses("revdep-rebuild", &["-q"], &[]).reason,
        "not allowed for this job"
    );
    assert_eq!(
        accepts("qcheck", &["-q", "sys-apps/portage"]).class,
        JobClass::Sestante("qcheck")
    );
    assert_eq!(
        refuses("qcheck", &["-qv", "sys-apps/portage"], &[]).reason,
        "not allowed for this job"
    );
}

/// A leading `--help` must not hide a word the applet would still receive.
///
/// Sestante's `applets/revdep_rebuild.rs` scans the whole argv before acting;
/// the applet rows are the owner's decision (ponte `docs/architecture.md`
/// §2.1).
#[test]
fn revdep_help_does_not_hide_refused_words() {
    assert_eq!(
        refuses("revdep-rebuild", &["-h", "--root=/x", "atom"], &[]),
        InvalidArg {
            index: 1,
            token: "--root=/x".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
    assert_eq!(
        refuses("revdep-rebuild", &["-h", "atom"], &[]),
        InvalidArg {
            index: 1,
            token: "atom".to_owned(),
            reason: "not a valid atom for this job".to_owned(),
        }
    );
    accepts("revdep-rebuild", &["-p", "-h"]);
    accepts("revdep-rebuild", &["-h"]);
}

/// A typed option of a sestante applet is admitted exactly like an agent one.
///
/// The applet rows are the owner's decision (ponte `docs/architecture.md`
/// §2.1); a typed word is a word the user wrote, and only a command-changing
/// option of the applet's table may not ride in the job.
#[test]
fn sestante_typed_option_is_accepted() {
    for (applet, words, typed) in [
        ("revdep-rebuild", &["--pretend"][..], &[0][..]),
        ("qcheck", &["-v", "sys-apps/portage"][..], &[0, 1][..]),
    ] {
        let with_typed = validate_argv(applet, &argv(words), typed)
            .unwrap_or_else(|error| panic!("{applet} {words:?}: {error:?}"));
        let without_typed = accepts(applet, words);
        assert_eq!(with_typed, without_typed, "{applet} {words:?}");
    }
}

/// A typed option the applet's table does not know is refused as before.
///
/// The refusal must not depend on which side of the request typed the word;
/// ponte `docs/architecture.md` §2.1 (a closed set per applet).
#[test]
fn sestante_typed_unknown_option_is_refused() {
    assert_eq!(
        refuses("qcheck", &["--bogus"], &[0]),
        InvalidArg {
            index: 0,
            token: "--bogus".to_owned(),
            reason: "not allowed for this job".to_owned(),
        }
    );
    assert_eq!(
        refuses("revdep-rebuild", &["--pretend", "x"], &[1]),
        InvalidArg {
            index: 1,
            token: "x".to_owned(),
            reason: "not a valid atom for this job".to_owned(),
        }
    );
}

/// No option of today's sestante applets changes the command.
///
/// A future applet or option must decide in the helper, so widening it breaks
/// this test and the decision is revisited.
#[test]
fn sestante_changes_command_is_only_the_euse_modes() {
    for long in ["--enable", "--disable", "--remove", "--prune"] {
        assert!(sestante_changes_command("euse", long), "{long}");
    }
    assert!(!sestante_changes_command("euse", "--pretend"));
    for option in QCHECK_OPTIONS {
        assert!(
            !sestante_changes_command("qcheck", option.long),
            "{}",
            option.long
        );
    }
    for long in ["--pretend", "--help"] {
        assert!(!sestante_changes_command("revdep-rebuild", long), "{long}");
    }
}

/// A typed option that the applet's table marks as changing the command is
/// refused at its own index.
///
/// The predicate is a parameter so this test can stand in for a future applet
/// without adding one to the public table.
#[test]
fn sestante_typed_option_that_changes_the_command_is_refused() {
    fn quiet_changes_command(applet: &str, long: &str) -> bool {
        applet == "qcheck" && long == "--quiet"
    }
    assert_eq!(
        validate_sestante_with("qcheck", &argv(&["--quiet"]), &[0], quiet_changes_command),
        Err(InvalidArg {
            index: 0,
            token: "--quiet".to_owned(),
            reason: "changes the command".to_owned(),
        })
    );
    // The same word untyped stays accepted: only a typed option is judged by
    // the predicate.
    validate_sestante_with("qcheck", &argv(&["--quiet"]), &[], quiet_changes_command)
        .expect("an untyped option is not checked against the predicate");

    fn pretend_changes_command(applet: &str, long: &str) -> bool {
        applet == "revdep-rebuild" && long == "--pretend"
    }
    assert_eq!(
        validate_sestante_with(
            "revdep-rebuild",
            &argv(&["--pretend"]),
            &[0],
            pretend_changes_command
        ),
        Err(InvalidArg {
            index: 0,
            token: "--pretend".to_owned(),
            reason: "changes the command".to_owned(),
        })
    );
}

/// The examples ponte copies are all accepted by this validator.
///
/// Portage: lib/_emerge/main.py:295 (`parse_opts`); the examples are the
/// owner's decision (ponte `docs/architecture.md` §2.1).
#[test]
fn every_allowlist_example_is_accepted() {
    for (applet, words) in ALLOWLIST_EXAMPLES {
        validate_argv(applet, &argv(words), &[])
            .unwrap_or_else(|error| panic!("{applet} {words:?}: {error:?}"));
    }
}

/// Quotes and a backslash group words; an unterminated quote is an error.
///
/// No shell is involved (ponte `docs/architecture.md` §2.1).
#[test]
fn split_handles_quotes_and_backslash() {
    assert_eq!(
        split_user_extra(r#"a 'b c' "d e" f\ g"#).unwrap(),
        ["a", "b c", "d e", "f g"]
    );
    assert_eq!(split_user_extra("'' \"\"").unwrap(), ["", ""]);
    assert_eq!(split_user_extra(r#"'a\b'"#).unwrap(), [r"a\b"]);
    assert_eq!(split_user_extra(r#""a\"b""#).unwrap(), [r#"a"b"#]);
    assert!(split_user_extra("'open").is_err());
    assert!(split_user_extra("\"open").is_err());
    assert!(split_user_extra("open\\").is_err());
}

/// Splitting expands nothing: no variables, no tilde, no globs.
///
/// ponte `docs/architecture.md` §2.1 (a shell is never involved).
#[test]
fn split_expands_nothing() {
    assert_eq!(split_user_extra("$HOME ~ *").unwrap(), ["$HOME", "~", "*"]);
    assert_eq!(split_user_extra("$(id)").unwrap(), ["$(id)"]);
    assert_eq!(split_user_extra("`id`").unwrap(), ["`id`"]);
}

/// `--select` takes a bare or `y`/`n` value, so the next word is either its
/// value or a positional, exactly as `emerge` reads it.
///
/// Portage: lib/_emerge/main.py:145 (`--select` is in `default_arg_opts`) and
/// :295 (`insert_optional_args`); the class is the owner's decision (ponte
/// `docs/architecture.md` §2.1).
#[test]
fn select_takes_bare_and_valued_forms() {
    for words in [
        &["--select", "sys-apps/portage"][..],
        &["--select", "y", "sys-apps/portage"][..],
        &["--select=y", "sys-apps/portage"][..],
        &["-w", "sys-apps/portage"][..],
    ] {
        let validated = accepts("emerge", words);
        assert_eq!(validated.class, JobClass::Select, "{words:?}");
        assert_eq!(validated.positionals, ["sys-apps/portage"], "{words:?}");
    }
    assert_eq!(
        refuses(
            "emerge",
            &["--select", "--root=/x", "sys-apps/portage"],
            &[]
        ),
        InvalidArg {
            index: 1,
            token: "--root=/x".to_owned(),
            reason: "moves the target system".to_owned(),
        }
    );
}
