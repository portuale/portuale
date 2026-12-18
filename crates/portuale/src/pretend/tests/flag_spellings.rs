use super::*;

fn verbose_level_of(args: &[&str]) -> u32 {
    let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    parse_emerge_args(&owned).expect("parses").verbose
}

/// Portage 3.0.84 counts repeated `--verbose`/`-v` options and resets the
/// count on `--verbose=n`; combined short bundles keep every `-v`.
#[test]
fn repeated_verbose_raises_the_level() {
    for (args, expected) in [
        (&["dev-libs/A"][..], 0),
        (&["-v", "dev-libs/A"], 1),
        (&["--verbose", "dev-libs/A"], 1),
        (&["--verbose", "y", "dev-libs/A"], 1),
        (&["-vv", "dev-libs/A"], 2),
        (&["-v", "-v", "dev-libs/A"], 2),
        (&["-v", "--verbose", "dev-libs/A"], 2),
        (&["-avv", "dev-libs/A"], 2),
        (&["-pvv", "dev-libs/A"], 2),
        (&["-vpv", "dev-libs/A"], 2),
        (&["-vvv", "dev-libs/A"], 3),
    ] {
        assert_eq!(verbose_level_of(args), expected, "{args:?}");
    }
}

#[test]
fn verbose_n_resets_the_level() {
    for (args, expected) in [
        (&["-vv", "--verbose", "n", "dev-libs/A"][..], 0),
        (&["-vv", "--verbose=n", "dev-libs/A"], 0),
        (&["-vv", "--verbose", "n", "-v", "dev-libs/A"], 1),
    ] {
        assert_eq!(verbose_level_of(args), expected, "{args:?}");
    }
}

#[test]
fn other_short_options_survive_repeated_v() {
    let args: Vec<String> = ["-pvv", "dev-libs/A"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let opts = parse_emerge_args(&args).expect("-pvv parses");
    assert!(opts.pretend);
    assert_eq!(opts.verbose, 2);
}

#[test]
fn default_opts_and_cmdline_take_the_higher_verbose_level() {
    let words = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
    for (default_opts, cmdline, expected) in [
        ("-v", "-v", 1),
        ("-v", "-vv", 2),
        ("-vv", "-v", 2),
        ("-v", "", 1),
        ("", "-vv", 2),
        ("-vv", "--verbose=n -v", 1),
        ("-vv", "--verbose=n", 0),
    ] {
        let mut combined_words = words(default_opts);
        combined_words.extend(words(cmdline));
        let combined = parse_emerge_args(&combined_words)
            .map(|o| o.verbose)
            .unwrap_or(0);
        let cmdline_level = parse_emerge_args(&words(cmdline))
            .map(|o| o.verbose)
            .unwrap_or(0);
        let level = if combined > 0 {
            verbose_level(combined, cmdline_level)
        } else {
            combined
        };
        assert_eq!(
            level, expected,
            "default={default_opts:?} cmdline={cmdline:?}"
        );
        if combined > 0 {
            assert_eq!(command_line_verbose_level(&words(cmdline)), cmdline_level);
        }
    }
}

#[test]
fn verbose_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `--verbose=True` behaves like bare `--verbose`.
    true_spelling_matches_bare("--verbose=True", "--verbose", "dev-libs/newpkg", 0);
}

#[test]
fn quiet_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `--quiet=True` behaves like bare `--quiet`.
    true_spelling_matches_bare("--quiet=True", "--quiet", "dev-libs/newpkg", 0);
}

#[test]
fn deselect_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `--deselect=True` behaves like bare `--deselect`.
    true_spelling_matches_bare("--deselect=True", "--deselect", "dev-libs/foo", 0);
}

#[test]
fn changed_deps_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `--changed-deps=True` behaves like the bare flag.
    true_spelling_matches_bare(
        "--changed-deps=True",
        "--changed-deps",
        "dev-libs/changeddepspkg",
        0,
    );
}

#[test]
fn changed_deps_report_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `--changed-deps-report=True` behaves like the bare flag.
    true_spelling_matches_bare(
        "--changed-deps-report=True",
        "--changed-deps-report",
        "dev-libs/changeddepspkg",
        0,
    );
}

#[test]
fn selective_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `--selective=True` behaves like bare `--selective`.
    true_spelling_matches_bare("--selective=True", "--selective", "dev-libs/samepkg", 0);
}

#[test]
fn changed_slot_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `--changed-slot=True` behaves like the bare flag.
    true_spelling_matches_bare(
        "--changed-slot=True",
        "--changed-slot",
        "dev-libs/changedslotpkg",
        0,
    );
}

#[test]
fn quiet_build_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `--quiet-build=True` behaves like the bare flag.
    true_spelling_matches_bare("--quiet-build=True", "--quiet-build", "dev-libs/newpkg", 0);
}

#[test]
fn with_test_deps_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `--with-test-deps=True` behaves like the bare flag.
    true_spelling_matches_bare(
        "--with-test-deps=True",
        "--with-test-deps",
        "dev-libs/withtestdeppkg",
        0,
    );
}

#[test]
fn autounmask_keep_keywords_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `=True` keeps keywords, resolving to the older stable.
    true_spelling_matches_bare(
        "--autounmask-keep-keywords=True",
        "--autounmask-keep-keywords",
        "dev-libs/akk0a",
        0,
    );
}

#[test]
fn autounmask_keep_masks_true_spelling_behaves_like_the_bare_flag() {
    // Portage `true_y_or_n`: `=True` keeps the mask, so the masked target stays fatal.
    true_spelling_matches_bare(
        "--autounmask-keep-masks=True",
        "--autounmask-keep-masks",
        "dev-libs/hardmaskedpkg",
        1,
    );
}

#[test]
fn nospinner_is_accepted_and_changes_nothing() {
    // B: Portage accepts `--nospinner` (`_emerge/main.py:37`);
    // portuale never animates, so it parses as a no-op.
    let args = ["--pretend", "--nospinner", "dev-libs/newpkg"]
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    assert!(parse_emerge_args(&args).is_ok());
}
