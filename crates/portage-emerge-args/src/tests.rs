//! Tests for the option table and the tokeniser.

use super::*;

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_string()).collect()
}

fn spec(name: &str) -> &'static OptSpec {
    lookup_long(name).unwrap_or_else(|| panic!("{name} is missing from OPTIONS"))
}

fn opt<'a>(
    spec: &'static OptSpec,
    value: Option<&'a str>,
    index: usize,
    value_index: Option<usize>,
) -> Token<'a> {
    Token::Opt {
        spec,
        value,
        index,
        value_index,
    }
}

/// Portage: lib/_emerge/main.py:295 (`parse_opts`; argparse clusters short
/// boolean flags and applies them left to right).
#[test]
fn bundle_expands_in_order() {
    let args = argv(&["-uDvN"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--update"), None, 0, None),
            opt(spec("--deep"), None, 0, None),
            opt(spec("--verbose"), None, 0, None),
            opt(spec("--newuse"), None, 0, None),
        ]
    );
}

/// Portage: lib/_emerge/main.py:99 (`insert_optional_args` only inserts a
/// separate value for `--ask` when the next word is `y` or `n`).
#[test]
fn separate_true_stays_positional() {
    let args = argv(&["--ask", "True", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--ask"), None, 0, None),
            Token::Positional {
                text: "True",
                index: 1,
            },
            Token::Positional {
                text: "foo",
                index: 2,
            },
        ]
    );
}

/// Portage: lib/_emerge/main.py:325 (`argument_options` gives `--ask` the
/// choices `True`, `y` and `n`; only `y` and `n` are inserted as words).
#[test]
fn inline_true_is_a_value() {
    let args = argv(&["--ask=True"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--ask"), Some("True"), 0, None)]
    );
}

/// Portage: lib/_emerge/main.py:99 (`insert_optional_args` inserts a separate
/// `n` for an optional-value option).
#[test]
fn separate_n_is_consumed() {
    let args = argv(&["--ask", "n", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--ask"), Some("n"), 0, Some(1)),
            Token::Positional {
                text: "foo",
                index: 2,
            },
        ]
    );
}

/// Portage: lib/_emerge/main.py:99 (`insert_optional_args` only consumes a
/// `y` or `n`, so `--usepkg foo` leaves `foo` as an atom).
#[test]
fn usepkg_without_value_keeps_atom() {
    let args = argv(&["--usepkg", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--usepkg"), None, 0, None),
            Token::Positional {
                text: "foo",
                index: 1,
            },
        ]
    );
}

/// Portage: lib/_emerge/main.py:107 (`valid_integers` in
/// `insert_optional_args`: only a non-negative integer is a value).
#[test]
fn jobs_takes_integer_only() {
    let args = argv(&["--jobs", "4", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--jobs"), Some("4"), 0, Some(1)),
            Token::Positional {
                text: "foo",
                index: 2,
            },
        ]
    );

    let args = argv(&["--jobs", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--jobs"), None, 0, None),
            Token::Positional {
                text: "foo",
                index: 1,
            },
        ]
    );
}

/// Portage: lib/_emerge/main.py:325 (`--exclude` is an `append` argument, so
/// it takes the rest of a short bundle as its value).
#[test]
fn x_takes_rest_of_bundle() {
    let args = argv(&["-Xfoo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--exclude"), Some("foo"), 0, None)]
    );
}

/// Portage: lib/_emerge/main.py:325 (`--exclude` takes the next word when the
/// bundle ends at the value letter).
#[test]
fn x_takes_next_word() {
    let args = argv(&["-pX", "foo", "-v"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--pretend"), None, 0, None),
            opt(spec("--exclude"), Some("foo"), 0, Some(1)),
            opt(spec("--verbose"), None, 2, None),
        ]
    );
}

/// Portage: lib/_emerge/main.py:295 (`parse_opts` reports an unknown cluster
/// as the whole cluster; a later unknown letter is reported alone).
#[test]
fn unknown_letter_report_form() {
    let args = argv(&["-Zp"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "-Zp".to_string(),
        }
    );

    let args = argv(&["-pZ"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "-Z".to_string(),
        }
    );
}

/// Portage: lib/_emerge/main.py:325 (`argument_options` marks a required
/// value; there is no word left to take).
#[test]
fn value_option_at_end_is_missing_value() {
    let args = argv(&["--exclude"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::MissingValue {
            index: 0,
            long: "--exclude",
        }
    );

    let args = argv(&["-X"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::MissingValue {
            index: 0,
            long: "--exclude",
        }
    );
}

/// Portage: lib/_emerge/main.py:52 (`shortmapping`; every letter names one
/// option).
#[test]
fn every_short_letter_is_unique() {
    for (position, spec) in OPTIONS.iter().enumerate() {
        if let Some(letter) = spec.short {
            for earlier in &OPTIONS[..position] {
                assert!(
                    earlier.short != Some(letter),
                    "-{letter} is on both {} and {}",
                    earlier.long,
                    spec.long
                );
            }
        }
    }
}

/// Portage: lib/_emerge/main.py:18 (the `options` list; each long name
/// appears once).
#[test]
fn every_long_name_is_unique() {
    for (position, spec) in OPTIONS.iter().enumerate() {
        assert!(
            spec.long.starts_with("--"),
            "{} has no leading dashes",
            spec.long
        );
        for earlier in &OPTIONS[..position] {
            assert_ne!(earlier.long, spec.long, "{} appears twice", spec.long);
        }
    }
}

/// portuale accepts the version short only inside a bundle (`-pV`); a
/// standalone `-V` still reaches the reporter, as it did before.
#[test]
fn version_short_is_bundle_only() {
    let args = argv(&["-V"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "-V".to_string(),
        }
    );

    let args = argv(&["-pV"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--pretend"), None, 0, None),
            opt(spec("--version"), None, 0, None),
        ]
    );
}

/// Portage: lib/_emerge/main.py:295 (`parse_opts` has no end-of-options
/// marker; `--` and `-` are unknown words).
#[test]
fn separator_tokens_are_unknown() {
    let args = argv(&["--"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "--".to_string(),
        }
    );

    let args = argv(&["-"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "-".to_string(),
        }
    );
}

/// Portage: lib/_emerge/main.py:18 (a row Portage knows but portuale does not
/// implement is still only recognized, so the caller reports it, not the
/// tokeniser).
#[test]
fn not_implemented_options_are_unknown() {
    let args = argv(&["--digest"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "--digest".to_string(),
        }
    );

    let args = argv(&["-A"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "-A".to_string(),
        }
    );

    let args = argv(&["-pA"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "-A".to_string(),
        }
    );
}

/// Portage: lib/_emerge/main.py:295 (`parse_opts` matches a flag without a
/// value, so an inline value leaves the whole word unknown).
#[test]
fn inline_value_on_a_flag_is_unknown() {
    let args = argv(&["--pretend=1"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "--pretend=1".to_string(),
        }
    );
}

/// Portage: lib/_emerge/main.py:107 (`valid_integers`; `-j` with a
/// non-numeric rest is re-read as more flags).
#[test]
fn jobs_bundle_falls_back_to_flags() {
    let args = argv(&["-jabc"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--jobs"), None, 0, None),
            opt(spec("--ask"), None, 0, None),
            opt(spec("--buildpkg"), None, 0, None),
            opt(spec("--depclean"), None, 0, None),
        ]
    );

    let args = argv(&["-jZbc"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "-Zbc".to_string(),
        }
    );

    let args = argv(&["-pj"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "-j".to_string(),
        }
    );
}

/// Portage: lib/_emerge/main.py:107 (`valid_integers`; `--deep` and `-D`
/// consume a non-negative integer, and leave anything else alone).
#[test]
fn deep_takes_a_separate_integer() {
    let args = argv(&["--deep", "3", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--deep"), Some("3"), 0, Some(1)),
            Token::Positional {
                text: "foo",
                index: 2,
            },
        ]
    );

    let args = argv(&["-D", "3"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--deep"), Some("3"), 0, Some(1))]
    );

    let args = argv(&["-D", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--deep"), None, 0, None),
            Token::Positional {
                text: "foo",
                index: 1,
            },
        ]
    );
}

/// Portage: lib/_emerge/main.py:123 (`valid_floats` accepts zero, and the
/// caller then rejects it as a load average).
#[test]
fn load_average_zero_is_a_value() {
    let args = argv(&["--load-average", "0"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--load-average"), Some("0"), 0, Some(1))]
    );
}

/// Portage: lib/_emerge/main.py:99 (`insert_optional_args`; an inline value
/// outside the option's choices is an invalid choice, not an unknown word).
#[test]
fn optional_inline_choices_are_validated() {
    let args = argv(&["--onlydeps-with-rdeps=maybe"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::InvalidChoice {
            index: 0,
            long: "--onlydeps-with-rdeps",
            value: "maybe".to_string(),
        }
    );

    let args = argv(&["--circular-deps-report=json"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--circular-deps-report"), Some("json"), 0, None)]
    );
}

/// Portage: lib/_emerge/main.py:325 (`--root-deps` is a store-true option
/// whose `=True` and `=rdeps` spellings are accepted).
#[test]
fn root_deps_inline_spellings_are_values() {
    let args = argv(&["--root-deps"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--root-deps"), None, 0, None)]
    );

    let args = argv(&["--root-deps=True"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--root-deps"), Some("True"), 0, None)]
    );
}

/// Portage: lib/_emerge/main.py:170 (`--keep-going` accepts the separate
/// `y`/`n` words and the inline `True`/`y`/`n` spellings).
#[test]
fn keep_going_takes_an_optional_boolean() {
    let args = argv(&["--keep-going", "y", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--keep-going"), Some("y"), 0, Some(1)),
            Token::Positional {
                text: "foo",
                index: 2,
            },
        ]
    );

    for (word, value) in [
        ("--keep-going", None),
        ("--keep-going=n", Some("n")),
        ("--keep-going=True", Some("True")),
    ] {
        let args = argv(&[word]);
        assert_eq!(
            parse(&args).unwrap(),
            vec![opt(spec("--keep-going"), value, 0, None)]
        );
    }

    let args = argv(&["--keep-going=maybe"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::InvalidChoice {
            index: 0,
            long: "--keep-going",
            value: "maybe".to_string(),
        }
    );
}

/// Portage: lib/_emerge/main.py:184 (`--root-deps` takes the separate word
/// `rdeps`, and no other following word is its value).
#[test]
fn root_deps_takes_separate_rdeps() {
    let args = argv(&["--root-deps", "rdeps", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--root-deps"), Some("rdeps"), 0, Some(1)),
            Token::Positional {
                text: "foo",
                index: 2,
            },
        ]
    );

    let args = argv(&["--root-deps", "y"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--root-deps"), None, 0, None),
            Token::Positional {
                text: "y",
                index: 1,
            },
        ]
    );
}

/// Portage: lib/_emerge/main.py:168 (`--jobs` accepts `y`/`n` beside an
/// integer, inline and as a separate word).
#[test]
fn jobs_accepts_y_or_n() {
    let args = argv(&["--jobs", "y", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--jobs"), Some("y"), 0, Some(1)),
            Token::Positional {
                text: "foo",
                index: 2,
            },
        ]
    );

    let args = argv(&["--jobs=n"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--jobs"), Some("n"), 0, None)]
    );
}

/// Portage: lib/_emerge/main.py:240 (`-av n` takes the trailing optional
/// value from the next word; a bundle that shares a plain flag does not).
#[test]
fn bundle_trailing_optional_takes_next_word() {
    let args = argv(&["-av", "n", "foo"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--ask"), None, 0, None),
            opt(spec("--verbose"), Some("n"), 0, Some(1)),
            Token::Positional {
                text: "foo",
                index: 2,
            },
        ]
    );

    let args = argv(&["-pv", "n"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--pretend"), None, 0, None),
            opt(spec("--verbose"), None, 0, None),
            Token::Positional {
                text: "n",
                index: 1,
            },
        ]
    );
}

/// Portage: lib/_emerge/main.py:99 (`-D2` reads `2` as the attached value of
/// the first short option).
#[test]
fn deep_short_takes_attached_integer() {
    let args = argv(&["-D2"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--deep"), Some("2"), 0, None)]
    );
}

/// Portage: lib/_emerge/main.py:788 (argparse accepts a unique long-option
/// abbreviation and refuses an ambiguous one).
#[test]
fn unique_long_abbreviations_resolve() {
    let args = argv(&["--pret"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--pretend"), None, 0, None)]
    );

    let args = argv(&["--dee=2"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![opt(spec("--deep"), Some("2"), 0, None)]
    );

    let args = argv(&["--pre"]);
    assert_eq!(
        parse(&args).unwrap_err(),
        ParseError::Unknown {
            index: 0,
            shown: "--pre".to_string(),
        }
    );
}

/// Every row `parse` rejects as not implemented is in the reporting tables, so
/// the caller can name it instead of calling it unrecognized.
/// Portage: lib/_emerge/main.py:18 (the `options` list).
#[test]
fn not_implemented_rows_match_portage_lists() {
    for spec in OPTIONS.iter().filter(|spec| !spec.implemented) {
        let found = lookup_reported(spec.long)
            .unwrap_or_else(|| panic!("{} is missing from the reporting tables", spec.long));
        assert_eq!(found.canonical, spec.long);
        if let Some(short) = spec.short {
            let found = lookup_reported(&format!("-{short}"))
                .unwrap_or_else(|| panic!("-{short} is missing from the reporting tables"));
            assert_eq!(found.canonical, spec.long);
        }
    }
}

// The reporting tables: what the caller says when the parser did not claim a
// word. A change here changes printed output.

/// Portage: lib/_emerge/main.py:18 (the `options` list).
#[test]
fn recognizes_a_long_boolean_option() {
    let found = lookup_reported("--debug").unwrap();
    assert_eq!(found.category, Category::Boolean);
    assert_eq!(found.canonical, "--debug");
}

/// Portage: lib/_emerge/main.py:52 (the `shortmapping` aliases).
#[test]
fn recognizes_a_short_boolean_option_and_reports_the_canonical_long_name() {
    let found = lookup_reported("-d").unwrap();
    assert_eq!(found.category, Category::Boolean);
    assert_eq!(found.canonical, "--debug");
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn recognizes_a_long_value_option() {
    let found = lookup_reported("--jobs").unwrap();
    assert_eq!(found.category, Category::Value);
    assert_eq!(found.canonical, "--jobs");
}

/// Portage: lib/_emerge/main.py:325 (`argument_options` carries a `shortopt`).
#[test]
fn recognizes_a_short_value_option() {
    let found = lookup_reported("-j").unwrap();
    assert_eq!(found.category, Category::Value);
    assert_eq!(found.canonical, "--jobs");
}

/// Portage: lib/_emerge/main.py:325 (an inline `=value` still names the option).
#[test]
fn recognizes_the_inline_equals_form_of_a_value_option() {
    let found = lookup_reported("--jobs=4").unwrap();
    assert_eq!(found.category, Category::Value);
    assert_eq!(found.canonical, "--jobs");
}

/// Portage: lib/_emerge/main.py:299 (the `actions` frozenset).
#[test]
fn recognizes_an_action_and_its_short_alias() {
    let found = lookup_reported("--depclean").unwrap();
    assert_eq!(found.category, Category::Action);
    let found_short = lookup_reported("-c").unwrap();
    assert_eq!(found_short.category, Category::Action);
    assert_eq!(found_short.canonical, "--depclean");
}

/// Portage: lib/_emerge/main.py:18 (the options list).
#[test]
fn does_not_recognize_pretend_itself() {
    assert!(lookup_reported("--pretend").is_none());
    assert!(lookup_reported("-p").is_none());
}

/// Portage: lib/_emerge/main.py:18 (the options list).
#[test]
fn does_not_recognize_newuse_itself() {
    assert!(lookup_reported("--newuse").is_none());
    assert!(lookup_reported("-N").is_none());
}

/// Portage: lib/_emerge/main.py:18 (the options list).
#[test]
fn does_not_recognize_changed_use_itself() {
    assert!(lookup_reported("--changed-use").is_none());
    assert!(lookup_reported("-U").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_with_test_deps_itself() {
    assert!(lookup_reported("--with-test-deps").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_read_news_itself() {
    assert!(lookup_reported("--read-news").is_none());
}

/// Portage: lib/_emerge/main.py:18 (the options list).
#[test]
fn does_not_recognize_onlydeps_itself() {
    assert!(lookup_reported("--onlydeps").is_none());
    assert!(lookup_reported("-o").is_none());
}

/// Portage: lib/_emerge/main.py:18 (the options list).
#[test]
fn does_not_recognize_oneshot_itself() {
    assert!(lookup_reported("--oneshot").is_none());
    assert!(lookup_reported("-1").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_deep_itself() {
    assert!(lookup_reported("--deep").is_none());
    assert!(lookup_reported("-D").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_exclude_itself() {
    assert!(lookup_reported("--exclude").is_none());
    assert!(lookup_reported("-X").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_deselect_itself() {
    assert!(lookup_reported("--deselect").is_none());
    assert!(lookup_reported("-W").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_with_bdeps_or_with_bdeps_auto_either() {
    assert!(lookup_reported("--with-bdeps").is_none());
    assert!(lookup_reported("--with-bdeps-auto").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_changed_deps_or_changed_deps_report_either() {
    assert!(lookup_reported("--changed-deps").is_none());
    assert!(lookup_reported("--changed-deps-report").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_changed_slot_itself() {
    assert!(lookup_reported("--changed-slot").is_none());
}

/// Portage: lib/_emerge/main.py:18 (the options list).
#[test]
fn does_not_recognize_noreplace_or_selective_either() {
    assert!(lookup_reported("--noreplace").is_none());
    assert!(lookup_reported("--selective").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_the_2026_09_02_batch_flags() {
    for flag in [
        "--ask",
        "-a",
        "--autounmask-only",
        "--fuzzy-search",
        "--regex-search-auto",
        "--search-similarity",
    ] {
        assert!(
            lookup_reported(flag).is_none(),
            "{flag} should not be recognized here"
        );
    }
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_ignore_world_itself() {
    // Implemented: handled by the caller. No short alias; `=n` strips before lookup.
    assert!(lookup_reported("--ignore-world").is_none());
    assert!(lookup_reported("--ignore-world=n").is_none());
}

/// Portage: lib/_emerge/main.py:18 (the options list).
#[test]
fn does_not_recognize_nospinner_itself() {
    // Implemented as a no-op (portuale never animates): handled by the
    // caller, no short alias.
    assert!(lookup_reported("--nospinner").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict).
#[test]
fn does_not_recognize_the_three_3_0_83_options() {
    // Accepted by the caller, so excluded here.
    for flag in [
        "--binpkg-respect-user-patches",
        "--circular-deps-report=json",
        "--merge-wait-scope=none",
    ] {
        assert!(lookup_reported(flag).is_none(), "{flag}");
    }
}

/// Portage: lib/portage/dbapi/vartree.py, dblink._protect (`NOCONFMEM`).
#[test]
fn noconfmem_parses_as_a_flag() {
    let args = argv(&["--noconfmem", "cat/pkg"]);
    assert_eq!(
        parse(&args).unwrap(),
        vec![
            opt(spec("--noconfmem"), None, 0, None),
            Token::Positional {
                text: "cat/pkg",
                index: 1,
            },
        ]
    );
}

/// Portage: lib/_emerge/main.py:18 (the options list).
#[test]
fn does_not_recognize_a_bundled_short_flag() {
    assert!(lookup_reported("-pv").is_none());
}

/// Portage: lib/_emerge/main.py:18 (the options list).
#[test]
fn does_not_recognize_a_fake_option() {
    assert!(lookup_reported("--this-is-not-a-real-emerge-option").is_none());
}

/// Portage: lib/_emerge/main.py:325 (the `argument_options` dict); the agent
/// validates against the real `emerge`, so it must see the rows this tree does
/// not implement yet.
#[test]
fn recognized_but_unimplemented_options_parse_when_asked() {
    let args = argv(&["--root", "/tmp/root", "sys-apps/portage"]);
    assert!(parse(&args).is_err());
    assert_eq!(
        parse_recognized(&args).unwrap(),
        vec![
            opt(spec("--root"), Some("/tmp/root"), 0, Some(1)),
            Token::Positional {
                text: "sys-apps/portage",
                index: 2,
            },
        ]
    );
    assert_eq!(
        parse_recognized(&argv(&["-w", "y", "cat/pkg"])).unwrap(),
        vec![
            opt(spec("--select"), Some("y"), 0, Some(1)),
            Token::Positional {
                text: "cat/pkg",
                index: 2,
            },
        ]
    );
}

/// Portage: lib/_emerge/main.py:295 (`insert_optional_args` gives `--select`
/// its `y`/`n` value or a default `True`, leaving the next atom positional).
#[test]
fn select_optional_value_leaves_an_atom_positional() {
    assert_eq!(
        parse_recognized(&argv(&["--select", "cat/pkg"])).unwrap(),
        vec![
            opt(spec("--select"), None, 0, None),
            Token::Positional {
                text: "cat/pkg",
                index: 1,
            },
        ]
    );
    assert_eq!(
        parse_recognized(&argv(&["--select", "y", "cat/pkg"])).unwrap(),
        vec![
            opt(spec("--select"), Some("y"), 0, Some(1)),
            Token::Positional {
                text: "cat/pkg",
                index: 2,
            },
        ]
    );
}
