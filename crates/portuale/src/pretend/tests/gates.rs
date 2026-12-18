use super::*;

#[test]
fn nonpretend_merge_list_shown_only_when_portage_shows_it() {
    // Portage: actions.py, mergelist_shown branch. Non-pretend shows only with
    // `--ask`/`--tree`/`--verbose`, never under `--quiet` unless `--ask` too.
    // (pretend, ask, tree, verbose, quiet) -> shown
    assert!(merge_list_shown(MergeListShownArgs {
        pretend: true,
        ask: false,
        tree: false,
        verbose: false,
        quiet: false,
        fetching: false,
    }));
    assert!(merge_list_shown(MergeListShownArgs {
        pretend: true,
        ask: false,
        tree: false,
        verbose: false,
        quiet: true,
        fetching: false,
    }));
    assert!(!merge_list_shown(MergeListShownArgs {
        pretend: false,
        ask: false,
        tree: false,
        verbose: false,
        quiet: false,
        fetching: false,
    }));
    assert!(merge_list_shown(MergeListShownArgs {
        pretend: false,
        ask: true,
        tree: false,
        verbose: false,
        quiet: false,
        fetching: false,
    }));
    assert!(merge_list_shown(MergeListShownArgs {
        pretend: false,
        ask: false,
        tree: true,
        verbose: false,
        quiet: false,
        fetching: false,
    }));
    assert!(merge_list_shown(MergeListShownArgs {
        pretend: false,
        ask: false,
        tree: false,
        verbose: true,
        quiet: false,
        fetching: false,
    }));
    assert!(!merge_list_shown(MergeListShownArgs {
        pretend: false,
        ask: false,
        tree: false,
        verbose: false,
        quiet: true,
        fetching: false,
    }));
    assert!(!merge_list_shown(MergeListShownArgs {
        pretend: false,
        ask: false,
        tree: false,
        verbose: true,
        quiet: true,
        fetching: false,
    }));
    assert!(merge_list_shown(MergeListShownArgs {
        pretend: false,
        ask: true,
        tree: false,
        verbose: false,
        quiet: true,
        fetching: false,
    }));
}

#[test]
fn autounmask_only_reshows_the_merge_list_under_pretend() {
    // Portage: depgraph.py, _display_autounmask. Re-shows only with changes
    // on the `--pretend --autounmask-only` early-return path.
    // (pretend, autounmask_only, has_changes) -> re-shown.
    assert!(autounmask_only_reshows_merge_list(
        AutounmaskOnlyReshowsMergeListArgs {
            pretend: true,
            autounmask_only: true,
            has_changes: true
        }
    ));
    assert!(!autounmask_only_reshows_merge_list(
        AutounmaskOnlyReshowsMergeListArgs {
            pretend: true,
            autounmask_only: true,
            has_changes: false
        }
    ));
    assert!(!autounmask_only_reshows_merge_list(
        AutounmaskOnlyReshowsMergeListArgs {
            pretend: true,
            autounmask_only: false,
            has_changes: true
        }
    ));
    assert!(!autounmask_only_reshows_merge_list(
        AutounmaskOnlyReshowsMergeListArgs {
            pretend: true,
            autounmask_only: false,
            has_changes: false
        }
    ));
    // Non-pretend keeps the old suppression (a cut: unprobed this slice).
    assert!(!autounmask_only_reshows_merge_list(
        AutounmaskOnlyReshowsMergeListArgs {
            pretend: false,
            autounmask_only: true,
            has_changes: true
        }
    ));
    assert!(!autounmask_only_reshows_merge_list(
        AutounmaskOnlyReshowsMergeListArgs {
            pretend: false,
            autounmask_only: true,
            has_changes: false
        }
    ));
    assert!(!autounmask_only_reshows_merge_list(
        AutounmaskOnlyReshowsMergeListArgs {
            pretend: false,
            autounmask_only: false,
            has_changes: true
        }
    ));
}

#[test]
fn nothing_to_merge_fires_only_for_a_shown_nonpretend_empty_plan() {
    // Portage: actions.py. The early return fires only inside the display-flag
    // branch of a non-pretend run, and only when `mergecount == 0`.
    // (pretend, show_merge_list, mergecount) -> early return.
    assert!(nothing_to_merge(false, true, 0));
    assert!(!nothing_to_merge(true, true, 0));
    assert!(!nothing_to_merge(false, false, 0));
    assert!(!nothing_to_merge(false, true, 1));
    assert!(!nothing_to_merge(false, true, 7));
    assert!(!nothing_to_merge(true, false, 3));
}

#[test]
fn selective_noop_deferred_only_for_selective_non_oneshot_world_runs() {
    // Portage: actions.py. Deferred only for a selective run with world
    // candidates and neither `--oneshot` nor `--onlydeps`.
    // (selective, oneshot_or_onlydeps, has_world_candidates) -> deferred.
    assert!(selective_noop_deferred(SelectiveNoopDeferredArgs {
        selective: true,
        oneshot_or_onlydeps: false,
        has_world_candidates: true
    }));
    assert!(!selective_noop_deferred(SelectiveNoopDeferredArgs {
        selective: true,
        oneshot_or_onlydeps: true,
        has_world_candidates: true
    }));
    assert!(!selective_noop_deferred(SelectiveNoopDeferredArgs {
        selective: true,
        oneshot_or_onlydeps: true,
        has_world_candidates: false
    }));
    assert!(!selective_noop_deferred(SelectiveNoopDeferredArgs {
        selective: false,
        oneshot_or_onlydeps: false,
        has_world_candidates: true
    }));
    assert!(!selective_noop_deferred(SelectiveNoopDeferredArgs {
        selective: true,
        oneshot_or_onlydeps: false,
        has_world_candidates: false
    }));
    assert!(!selective_noop_deferred(SelectiveNoopDeferredArgs {
        selective: false,
        oneshot_or_onlydeps: true,
        has_world_candidates: false
    }));
}

#[test]
fn nonpretend_resolution_display_splits_header_from_notice_under_nodeps() {
    // Portage: depgraph.py, _start_resolution_display. The header ignores
    // `--nodeps`; the notice and timing need neither `--nodeps` nor `--quiet`.
    // (ask, tree, verbose, quiet) -> header shown.
    assert!(resolution_header_shown(ResolutionHeaderShownArgs {
        ask: false,
        tree: false,
        verbose: true,
        quiet: false
    }));
    assert!(!resolution_header_shown(ResolutionHeaderShownArgs {
        ask: false,
        tree: false,
        verbose: true,
        quiet: true
    }));
    assert!(!resolution_header_shown(ResolutionHeaderShownArgs {
        ask: true,
        tree: false,
        verbose: false,
        quiet: true
    }));
    assert!(resolution_header_shown(ResolutionHeaderShownArgs {
        ask: false,
        tree: true,
        verbose: false,
        quiet: false
    }));
    assert!(!resolution_header_shown(ResolutionHeaderShownArgs {
        ask: false,
        tree: false,
        verbose: false,
        quiet: false
    }));
    // (quiet, nodeps) -> notice + timing shown.
    assert!(resolution_notice_shown(false, false));
    assert!(!resolution_notice_shown(false, true));
    assert!(!resolution_notice_shown(true, false));
    assert!(!resolution_notice_shown(true, true));
    assert!(resolution_header_shown(ResolutionHeaderShownArgs {
        ask: false,
        tree: false,
        verbose: true,
        quiet: false
    }));
    assert!(!resolution_notice_shown(false, true));
    assert!(resolution_header_shown(ResolutionHeaderShownArgs {
        ask: false,
        tree: false,
        verbose: true,
        quiet: false
    }));
    assert!(resolution_notice_shown(false, false));
    assert!(!resolution_header_shown(ResolutionHeaderShownArgs {
        ask: false,
        tree: false,
        verbose: true,
        quiet: true
    }));
    assert!(!resolution_notice_shown(true, false));
}

/// (351-ABORT): a non-`--pretend` run that aborts on a
/// top-level all-masked target prints the resolution notice on its way
/// out; the `--pretend` arm stays silent (Q6) and every other resolve
/// error shape is out of scope. Oracle: Portage 3.0.82.2 A cells
/// `LLM/evidence/2026-10-15-346-s0/a/` (`a01` and `a02` -p both print).
#[test]
fn top_level_all_masked_abort_prints_the_notice_on_and_off_pretend() {
    // A cell a01's report shape (the `for <root>.` suffix Portage adds
    // to the header line is omitted per the fixture-miss-message
    // convention, but the matched prefix is identical on both sides).
    let masked = "\n!!! All ebuilds that could satisfy \
        \"dev-libs/bareacceptkeywordspkg\" have been masked.\n\
        !!! One of the following masked packages is required to complete your request:\n\
        - dev-libs/bareacceptkeywordspkg-1.0::testrepo (masked by: ~amd64 keyword)\n\
        \n\
        For more information, see the MASKED PACKAGES section in the emerge\n\
        man page or refer to the Gentoo Handbook.\n";
    assert!(top_level_abort_notice_shown(masked));
    // A plain miss prints the notice too; the USE-flag
    // variant keeps today's silence.
    assert!(top_level_abort_notice_shown(
        "there are no ebuilds to satisfy \"dev-libs/foo\"."
    ));
    assert!(!top_level_abort_notice_shown(
        "there are no ebuilds built with USE flags to satisfy \"dev-libs/foo\"."
    ));
}

/// D: the mid-resolve abort preamble opens with Portage's
/// leading blank line (`_start_resolution_display` writes `"\n" + banner`).
/// Oracle: Portage 3.0.82.2 non-tty capture of `--pretend
/// dev-libs/missingdep` (staged fixtures).
#[test]
fn abort_preamble_opens_with_the_banner_blank_line() {
    let plain = Colorizer::new(false);
    // The clock is unset in the test process, so the always-present value
    // prints as `0.00`.
    assert_eq!(
        abort_preamble(false, false, 0, 20, &plain),
        "\nThese are the packages that would be merged, in order:\n\n\
         Calculating dependencies ... done!\n\
         Dependency resolution took 0.00 s (backtrack: 0/20).\n\n"
    );
    // Under `--quiet` Portage prints no resolution display at
    // all -- `_start_resolution_display` skips the banner
    // (`depgraph.py:12219`: `"--quiet" not in myopts`) and forces the
    // spinner QUIET (`:12259-12260`), so `end_notice()` is false and
    // neither the notice completion nor the report prints. Oracle:
    // Portage 3.0.83 `--pretend --quiet dev-libs/missingdep` on the
    // fixture tree: empty stdout, rc 1.
    assert_eq!(abort_preamble(true, false, 0, 20, &plain), "");
    // A: with colour on, the banner is `darkgreen` and the value sits inside
    // the same `darkgreen` codes.
    let colour = Colorizer::new(true);
    assert_eq!(
        abort_preamble(false, false, 0, 20, &colour),
        "\n\x1b[32mThese are the packages that would be merged, in order:\x1b[39;49;00m\n\n\
         Calculating dependencies ... done!\n\
         Dependency resolution took \x1b[32m0.00\x1b[39;49;00m s (backtrack: 0/20).\n\n"
    );
    // `--debug` sets PORTAGE_DEBUG=1, which puts the spinner in
    // QUIET mode; neither the notice completion nor the report is printed,
    // only the banner.
    assert_eq!(
        abort_preamble(false, true, 0, 20, &plain),
        "\nThese are the packages that would be merged, in order:\n\n"
    );
}

/// The timing line prints the seconds it is handed, both with and without
/// the backtrack suffix.
#[test]
fn timing_line_prints_seconds_when_given() {
    let plain = Colorizer::new(false);
    let colour = Colorizer::new(true);
    assert_eq!(
        timing_line_with(&plain, Some((2, 20)), 1.334),
        "Dependency resolution took 1.33 s (backtrack: 2/20).\n\n"
    );
    assert_eq!(
        timing_line_with(&plain, None, 0.5),
        "Dependency resolution took 0.50 s.\n\n"
    );
    assert_eq!(
        timing_line_with(&colour, Some((0, 20)), 1.33),
        "Dependency resolution took \x1b[32m1.33\x1b[39;49;00m s (backtrack: 0/20).\n\n"
    );
}

/// The `N.NN` token a timing line prints, or `None` when the value is missing.
fn printed_seconds(text: &str) -> Option<&str> {
    let (_, rest) = text.split_once("Dependency resolution took ")?;
    let (value, _) = rest.split_once(" s")?;
    let (int, frac) = value.split_once('.')?;
    (int.bytes().all(|b| b.is_ascii_digit())
        && !int.is_empty()
        && frac.len() == 2
        && frac.bytes().all(|b| b.is_ascii_digit()))
    .then_some(value)
}

/// There is no cut form: the seconds print whether or not stdout is a
/// terminal, and with or without the backtrack suffix.
#[test]
fn timing_line_never_prints_the_cut_form() {
    let plain = Colorizer::new(false);
    for backtrack in [None, Some((0, 20))] {
        let line = timing_line(&plain, backtrack);
        assert!(printed_seconds(&line).is_some(), "no value in {line:?}");
    }
}

/// The value keeps the `darkgreen` codes in both the fixed and the measured
/// case.
#[test]
fn timing_value_is_coloured_in_both_modes() {
    let colour = Colorizer::new(true);
    assert_eq!(
        timing_line_with(&colour, Some((0, 20)), 0.0),
        "Dependency resolution took \x1b[32m0.00\x1b[39;49;00m s (backtrack: 0/20).\n\n"
    );
    assert_eq!(
        timing_line_with(&colour, Some((0, 20)), 1.33),
        "Dependency resolution took \x1b[32m1.33\x1b[39;49;00m s (backtrack: 0/20).\n\n"
    );
}

/// A `--pretend` run whose resolve completed with autounmask
/// changes prints the resolution header before the rows (Portage's
/// `_show_merge_list` before the change blocks). `--json` keeps stdout
/// machine-readable; an aborted resolve keeps its own preamble arms; a
/// non-pretend run goes through the existing `!pretend` arm.
#[test]
fn pretend_changes_show_header_only_for_completed_pretend_text_runs() {
    let args = |pretend, json, complete, list_shown| PretendChangesShowHeaderArgs {
        pretend,
        json,
        complete,
        list_shown,
    };
    assert!(pretend_changes_show_header(args(true, false, true, true)));
    assert!(!pretend_changes_show_header(args(true, true, true, true)));
    assert!(!pretend_changes_show_header(args(true, false, false, true)));
    assert!(!pretend_changes_show_header(args(true, false, true, false)));
    assert!(!pretend_changes_show_header(args(false, false, true, true)));
}

/// `--pretend --fetchonly` prints URIs instead of the merge list, whatever else is asked;
/// a real fetch with `--ask`/`--verbose` still shows it. Portage: actions.py:541-543.
#[test]
fn pretend_fetchonly_shows_no_merge_list() {
    let args = |pretend, verbose, fetching| MergeListShownArgs {
        pretend,
        ask: false,
        tree: false,
        verbose,
        quiet: false,
        fetching,
    };
    assert!(!merge_list_shown(args(true, false, true)));
    assert!(!merge_list_shown(args(true, true, true)));
    assert!(merge_list_shown(args(false, true, true)));
    assert!(merge_list_shown(args(true, false, false)));
}

/// The warning names each package merged ahead of a runtime dependency and
/// the dependency it needs, sorted as the resolver recorded them.
/// Portage: depgraph.py, _show_ignored_runtime_deps
#[test]
fn ignored_runtime_deps_warning_names_packages_and_their_requirements() {
    assert_eq!(ignored_runtime_deps_warning(&[]), None);
    let deps = vec![portage_repo::IgnoredRuntimeDep {
        package: "app-misc/A-1".to_string(),
        requires: vec!["app-misc/B-1".to_string()],
    }];
    assert_eq!(
        ignored_runtime_deps_warning(&deps).unwrap(),
        "\n!!! The following packages will be merged before their runtime\n!!! dependencies, in order to break a circular dependency. They\n!!! may not work until the packages listed below them are merged:\n  app-misc/A-1\n    requires app-misc/B-1\n"
    );
}

/// The failed-search cause block: header with the attempt count, packages by
/// summed cause count, each cause with its own count and a blank line after
/// every package. Portage counts ties in first-seen order.
/// Portage: depgraph.py, _show_backtrack_restart_causes
#[test]
fn backtrack_restart_causes_render_like_portage() {
    let info = portage_repo::BacktrackRestartCauses {
        backtracked: 4,
        causes: vec![
            portage_repo::BacktrackRestartCause {
                root: "/".to_string(),
                category: "dev-libs".to_string(),
                package: "C".to_string(),
                description: "slot conflict for dev-libs/C:0".to_string(),
                count: 1,
            },
            portage_repo::BacktrackRestartCause {
                root: "/".to_string(),
                category: "dev-libs".to_string(),
                package: "C".to_string(),
                description: "=dev-libs/C-1 required by app-misc/A-1 is unsatisfied".to_string(),
                count: 1,
            },
            portage_repo::BacktrackRestartCause {
                root: "/".to_string(),
                category: "dev-libs".to_string(),
                package: "C".to_string(),
                description: "=dev-libs/C-2 required by app-misc/B-1 is unsatisfied".to_string(),
                count: 1,
            },
        ],
    };
    assert_eq!(
        render_backtrack_restart_causes(&info, Path::new("/")),
        "\n!!! Backtracking did not find a solution in 4 attempts. It was\n!!! restarted most often because of the following packages, which may\n!!! indicate the actual problem:\n\n  dev-libs/C (3 attempts)\n    slot conflict for dev-libs/C:0 (1 attempt)\n    =dev-libs/C-1 required by app-misc/A-1 is unsatisfied (1 attempt)\n    =dev-libs/C-2 required by app-misc/B-1 is unsatisfied (1 attempt)\n\n"
    );
    let other_root = portage_repo::BacktrackRestartCauses {
        backtracked: 1,
        causes: vec![portage_repo::BacktrackRestartCause {
            root: "/tmp/root".to_string(),
            category: "dev-libs".to_string(),
            package: "C".to_string(),
            description: "slot conflict for dev-libs/C:0".to_string(),
            count: 1,
        }],
    };
    assert!(
        render_backtrack_restart_causes(&other_root, Path::new("/"))
            .contains("  dev-libs/C for /tmp/root (1 attempt)\n")
    );
    // The sentence is absent under --quiet and when there are no causes.
    assert!(backtrack_restart_causes_text(true, Some(&info), Path::new("/")).is_none());
    assert!(backtrack_restart_causes_text(false, Some(&info), Path::new("/")).is_some());
    assert!(backtrack_restart_causes_text(false, None, Path::new("/")).is_none());
}

/// The circular-dependency skipped-update warning: header, slot line, then
/// each masked package and the other cycle members (sorted by CPV).
/// Portage: depgraph.py, _show_missed_update_circular_dep
#[test]
fn circular_dependency_skips_render_like_portage() {
    let pkg = portage_repo::CircularPackageRef {
        category: "dev-libs".to_string(),
        package: "A".to_string(),
        version: "2".to_string(),
        slot: Some("0".to_string()),
        sub_slot: Some("0".to_string()),
        repo_name: Some("testrepo".to_string()),
        source: portage_repo::CandidateSource::Ebuild,
        build_id: None,
    };
    let member = portage_repo::CircularPackageRef {
        category: "dev-libs".to_string(),
        package: "B".to_string(),
        version: "1".to_string(),
        slot: Some("0".to_string()),
        sub_slot: Some("0".to_string()),
        repo_name: Some("testrepo".to_string()),
        source: portage_repo::CandidateSource::Ebuild,
        build_id: None,
    };
    let skips = vec![portage_repo::CircularDependencySkip {
        package: pkg,
        members: vec![member],
    }];
    assert_eq!(
        render_circular_dependency_skips(&skips, Path::new("/"), &Colorizer::new(false)).unwrap(),
        "\nWARNING: One or more updates have been skipped in order to break a circular dependency:\n\ndev-libs/A:0\n\n  (dev-libs/A-2:0/0::testrepo, ebuild scheduled for merge) is in a circular dependency with\n    (dev-libs/B-1:0/0::testrepo, ebuild scheduled for merge)\n\n"
    );
    assert!(
        render_circular_dependency_skips(&[], Path::new("/"), &Colorizer::new(false)).is_none()
    );
}

/// Cycle members sort as plain `cpv` strings, so 1.10 comes before 1.9.
#[test]
fn circular_dependency_skip_members_sort_as_cpv_strings() {
    let make = |package: &str, version: &str| portage_repo::CircularPackageRef {
        category: "dev-libs".to_string(),
        package: package.to_string(),
        version: version.to_string(),
        slot: Some("0".to_string()),
        sub_slot: Some("0".to_string()),
        repo_name: Some("testrepo".to_string()),
        source: portage_repo::CandidateSource::Ebuild,
        build_id: None,
    };
    let skips = vec![portage_repo::CircularDependencySkip {
        package: make("A", "2"),
        members: vec![make("B", "1.9"), make("B", "1.10")],
    }];
    let text =
        render_circular_dependency_skips(&skips, Path::new("/"), &Colorizer::new(false)).unwrap();
    let first = text.find("B-1.10").unwrap();
    let second = text.find("B-1.9").unwrap();
    assert!(first < second, "{text}");
}
