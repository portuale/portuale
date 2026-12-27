use super::*;

/// A `--rebuild-if-*` seed skips binary candidates so it is built from source.
#[test]
fn force_source_skips_a_binary_candidate() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let mut config = test_config();
    config.scanned_binpkgs = Some(vec![HashMap::from([
        ("CPV".to_string(), "dev-libs/forceonly-1.0".to_string()),
        ("EAPI".to_string(), "8".to_string()),
        ("KEYWORDS".to_string(), "amd64".to_string()),
        ("SLOT".to_string(), "0".to_string()),
        ("REPO".to_string(), "testrepo".to_string()),
        ("BUILD_ID".to_string(), "1".to_string()),
        ("BUILD_TIME".to_string(), "100".to_string()),
    ])]);
    let local_binpkg = build_local_binpkg_index(&config);
    let call = |force_source: bool| {
        resolve_pretend(
            &SelectSource {
                root: &root,
                config: &config,
                local_binpkg: &local_binpkg,
                gate: crate::test_gate(&repos),
            },
            "dev-libs/forceonly",
            &SelectOptions {
                is_top_level: true,
                usepkg: true,
                force_source,
                ..SelectOptions::default()
            },
        )
        .expect("resolve_pretend(dev-libs/forceonly) failed")
    };
    assert_eq!(
        call(false),
        PretendOutcome::New {
            version: "1.0".to_string()
        }
    );
    assert_eq!(
        call(true),
        PretendOutcome::NoVisibleCandidate,
        "the binary is skipped for a rebuild seed"
    );
}

/// Under `--usepkgonly` a dependency satisfied only by an installed
/// version with no binpkg still resolves `AlreadyInstalled`.
#[test]
fn usepkgonly_dependency_satisfied_by_an_installed_version_with_no_binpkg() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    // dev-libs/samepkg: installed (vdb), has an ebuild, has no binpkg.
    let call = |usepkgonly: bool, is_top_level: bool| {
        resolve_pretend(
            &SelectSource {
                root: &root,
                config: &test_config(),
                local_binpkg: &build_local_binpkg_index(&test_config()),
                gate: crate::test_gate(&repos),
            },
            "dev-libs/samepkg",
            &SelectOptions {
                selective: false,
                is_top_level,
                usepkgonly,
                ..SelectOptions::default()
            },
        )
        .expect("resolve_pretend(dev-libs/samepkg) failed")
    };
    assert_eq!(
        call(true, false),
        PretendOutcome::AlreadyInstalled {
            version: "1.0".to_string()
        }
    );
    // A top-level atom still reports the missing binary.
    assert_eq!(call(true, true), PretendOutcome::NoVisibleCandidate);
    assert_eq!(
        call(false, false),
        PretendOutcome::AlreadyInstalled {
            version: "1.0".to_string()
        }
    );
}

/// A dependency atom `foo[bar]` whose installed `foo` lacks `bar`
/// reinstalls instead of resolving `AlreadyInstalled`.
#[test]
fn installed_dep_missing_a_use_flag_reinstalls_not_already_installed() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    // flipinstdep installed at 1.0 without `wantflag`; flipinstconsumer RDEPENDs `flipinstdep[wantflag]`.
    let call = |autounmask_use: bool| {
        resolve_pretend(
            &SelectSource {
                root: &root,
                config: &test_config(),
                local_binpkg: &build_local_binpkg_index(&test_config()),
                gate: crate::test_gate(&repos),
            },
            "dev-libs/flipinstdep[wantflag]",
            &SelectOptions {
                selective: false,
                usepkg: false,
                autounmask_use,
                ..SelectOptions::default()
            },
        )
        .expect("resolve_pretend(flipinstdep[wantflag]) failed")
    };
    assert_eq!(
        call(true),
        PretendOutcome::Reinstall {
            version: "1.0".to_string(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        }
    );
    // `--autounmask-use=n`: the `matched` filter drops the candidate entirely instead.
    assert_eq!(call(false), PretendOutcome::NoVisibleCandidate);
}

#[test]
fn emptytree_reinstalls_an_installed_dependency_that_would_otherwise_be_hidden() {
    // Under --emptytree an installed dep becomes a bare Reinstall
    // instead of AlreadyInstalled.
    assert_eq!(
        graph_empty("dev-libs/deeppkg")
            .into_iter()
            .find(|(name, _)| name == "dev-libs/deeppkg2")
            .map(|(_, o)| o),
        Some(PretendOutcome::Reinstall {
            version: "1.0".to_string(),
            changed_flags: vec![],
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        })
    );
}

#[test]
fn resolve_pretend_matches_a_sub_slot_restricted_atom_against_the_real_sub_slot() {
    // Exact sub-slot match on the plain PMS 8.3.3 `:slot/sub-slot`
    // form (unlike `:slot=` atoms, this needs candidate sub-slot data).
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let outcome = resolve_pretend(
        &SelectSource {
            root: &root,
            config: &test_config(),
            local_binpkg: &build_local_binpkg_index(&test_config()),
            gate: crate::test_gate(&repos),
        },
        "dev-libs/subslotpkg:0/2",
        &SelectOptions {
            is_top_level: true,
            ..SelectOptions::default()
        },
    )
    .expect("resolve_pretend must succeed");
    assert_eq!(
        outcome,
        PretendOutcome::New {
            version: "1.0".to_string()
        }
    );
}

#[test]
fn resolve_pretend_rejects_a_sub_slot_restricted_atom_that_does_not_match() {
    // Same candidate (SLOT "0/2") but sub-slot "3": a genuine
    // mismatch, not an always-accept path.
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let outcome = resolve_pretend(
        &SelectSource {
            root: &root,
            config: &test_config(),
            local_binpkg: &build_local_binpkg_index(&test_config()),
            gate: crate::test_gate(&repos),
        },
        "dev-libs/subslotpkg:0/3",
        &SelectOptions {
            is_top_level: true,
            ..SelectOptions::default()
        },
    )
    .expect("resolve_pretend must succeed");
    assert_eq!(outcome, PretendOutcome::NoVisibleCandidate);
}

/// Only a binary-marked negative hides a binary candidate, and one that names a
/// build hides that build only (Portage masks one package object). A build
/// time in the tag tells apart two builds sharing a `BUILD_ID`.
#[test]
fn binary_mask_hides_reads_only_marked_negatives_and_honours_the_build_id() {
    let mut c = candidate("1.0", &["amd64"]);
    c.build_id = Some("4".to_string());
    c.build_time = Some(2000);
    let hides = |neg: &str| binary_mask_hides(neg, "dev-libs", "maskchild", &c);
    assert!(hides("!=dev-libs/maskchild-1.0[binary]"));
    assert!(hides("!=dev-libs/maskchild-1.0[binary:4]"));
    assert!(hides("!=dev-libs/maskchild-1.0[binary:4@2000]"));
    assert!(!hides("!=dev-libs/maskchild-1.0[binary:4@1000]"));
    assert!(!hides("!=dev-libs/maskchild-1.0[binary:3]"));
    assert!(!hides("!=dev-libs/maskchild-1.0"));
    assert!(!hides("!=dev-libs/other-1.0[binary]"));
    assert!(!hides("!=dev-libs/maskchild-2.0[binary]"));
    assert!(!hides("=dev-libs/maskchild-1.0[binary]"));
    assert_eq!(
        binary_mask_neg("dev-libs", "maskchild", "1.0", Some("4")),
        "!=dev-libs/maskchild-1.0[binary:4]"
    );
    assert!(is_binary_only_mask("!=dev-libs/maskchild-1.0[binary]"));
    assert!(is_binary_only_mask("!=dev-libs/maskchild-1.0[binary:4]"));
    assert!(!is_binary_only_mask("!=dev-libs/maskchild-1.0"));
    assert!(!is_binary_only_mask("=dev-libs/maskchild-1.0[binary]"));
}

/// A stale built slot-operator dep with no ebuild reports
/// `NoVisibleCandidate` at this level; the walk rewrites the
/// dependency case one layer up.
#[test]
fn stale_built_slot_operator_dep_with_no_ebuild_reports_at_this_level() {
    // The L1-a gate stands here: no usable ebuild means
    // `NoVisibleCandidate` even when the vdb could satisfy it.
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let call = |is_top_level: bool| {
        resolve_pretend(
            &SelectSource {
                root: &root,
                config: &test_config(),
                local_binpkg: &build_local_binpkg_index(&test_config()),
                gate: crate::test_gate(&repos),
            },
            "dev-libs/reinstslottarget:0/1=",
            &SelectOptions {
                newuse: true,
                update: true,
                with_bdeps: false,
                changed_slot: true,
                is_top_level,
                ..SelectOptions::default()
            },
        )
        .expect("resolve_pretend(dev-libs/reinstslottarget:0/1=) failed")
    };
    assert_eq!(call(false), PretendOutcome::NoVisibleCandidate);
    assert_eq!(call(true), PretendOutcome::NoVisibleCandidate);
}

/// Portage `_too_deep` (`depgraph.py:7359-7375`) as S2 defines it directly:
/// with no `--deep` every dep depth is too deep, unlimited `--deep` never
/// is, `--deep=N` draws the line past `N`. Deliberately not negated
/// `Deep::recurses_at` (that answers whether an installed package's own
/// deps are walked — a different question with a different default).
#[test]
fn update_too_deep_matches_the_portage_depth_rule() {
    assert!(!update_too_deep(Deep::NotRequested, 0));
    assert!(update_too_deep(Deep::NotRequested, 1));
    assert!(!update_too_deep(Deep::Unlimited, 1));
    assert!(!update_too_deep(Deep::Unlimited, 99));
    assert!(!update_too_deep(Deep::Bounded(1), 1));
    assert!(update_too_deep(Deep::Bounded(1), 2));
}

/// The `_iter_atoms_for_pkg` argument match behind the depth reset: a bare
/// argument names every installed version, anything else must really match.
#[test]
fn installed_matches_argument_names_only_matching_arguments() {
    let arg = |arg_atoms: &[String],
               category: &str,
               package: &str,
               version: &str,
               slot: &str,
               sub_slot: &str,
               repo_name: &str| {
        installed_matches_argument(InstalledArgumentMatchArgs {
            arg_atoms,
            category,
            package,
            version,
            slot,
            sub_slot,
            repo_name,
        })
    };
    let args = ["dev-libs/pg34-dlib".to_string()];
    assert!(arg(
        &args,
        "dev-libs",
        "pg34-dlib",
        "1",
        "0",
        "0",
        "testrepo"
    ));
    assert!(!arg(
        &args,
        "dev-libs",
        "pg34-dtop",
        "1",
        "0",
        "0",
        "testrepo"
    ));
    assert!(!arg(
        &[">=dev-libs/pg34-dlib-2.0".to_string()],
        "dev-libs",
        "pg34-dlib",
        "1",
        "0",
        "0",
        "testrepo"
    ));
    assert!(!arg(
        &["dev-libs/pg34-dlib:1".to_string()],
        "dev-libs",
        "pg34-dlib",
        "1",
        "0",
        "0",
        "testrepo"
    ));
}

/// A plain dependency under `--update` without `--deep` is not wanted for
/// update: the installed instance is kept (Portage's `:8445-8458` return,
/// whose rows the S0 `362-dtop-pvu` capture pins to `N pg34-dtop` alone).
#[test]
fn update_without_deep_keeps_an_installed_dependency() {
    assert_eq!(
        resolve_dep_update("dev-libs/pg34-dlib"),
        PretendOutcome::AlreadyInstalled {
            version: "1".to_string()
        }
    );
}

/// A keyword-masked installed dependency under `--update` is kept without
/// any visibility check (Portage's `:7972-7979` keep, whose rows the S0
/// `dbg-needskeywordmasked-pu` capture pins to `N needskeywordmasked`).
#[test]
fn update_without_deep_keeps_a_masked_installed_dependency() {
    assert_eq!(
        resolve_dep_update("dev-libs/keywordmaskedpkg"),
        PretendOutcome::AlreadyInstalled {
            version: "2.0".to_string()
        }
    );
}

/// A USE-dep satisfied by the installed instance's own recorded USE still
/// counts as installed (Portage's vdb-side check; the S0 `s0-a-maskedusedrift`
/// capture pins the parent-only rows for this shape).
#[test]
fn update_without_deep_keeps_an_installed_use_dep_satisfier() {
    assert_eq!(
        resolve_dep_update("dev-libs/keywordmaskedusepkg[flag]"),
        PretendOutcome::AlreadyInstalled {
            version: "2.0".to_string()
        }
    );
}

/// An installed version with no tree candidate at all is still kept when
/// not wanted (Portage walks the vardb independently of the ebuild pool;
/// the S0 `s0-b-toolchainroot` capture pins `N plainleaf N toolchainroot`,
/// and the `360-gapp-pv` capture pins `N pg34-gapp` for the same shape).
#[test]
fn update_without_deep_keeps_an_installed_version_with_no_ebuild() {
    assert_eq!(
        resolve_dep_update("virtual/libc"),
        PretendOutcome::AlreadyInstalled {
            version: "1.0".to_string()
        }
    );
    assert_eq!(
        resolve_dep_update("dev-libs/pg34-gone"),
        PretendOutcome::AlreadyInstalled {
            version: "1".to_string()
        }
    );
}

/// Naming the dependency as an argument resets its depth to 0, so it
/// updates after all (Portage's `reset_depth`; the S0 `362-dtop-pvu-argdlib`
/// capture pins `U pg34-dlib-2 N pg34-dtop`).
#[test]
fn an_argument_names_its_dependency_wanted_for_update() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let args = vec![
        "dev-libs/pg34-dtop".to_string(),
        "dev-libs/pg34-dlib".to_string(),
    ];
    assert_eq!(
        resolve_pretend(
            &SelectSource {
                root: &root,
                config: &test_config(),
                local_binpkg: &build_local_binpkg_index(&test_config()),
                gate: crate::test_gate(&repos),
            },
            "dev-libs/pg34-dlib",
            &SelectOptions {
                update: true,
                depth: 1,
                arg_atoms: &args,
                ..SelectOptions::default()
            },
        )
        .expect("resolve_pretend(dev-libs/pg34-dlib) failed"),
        PretendOutcome::Upgrade {
            from: "1".to_string(),
            to: "2".to_string(),
        }
    );
}

/// `--deep=1` reaches a depth-1 dependency, so it updates (Portage's
/// `_too_deep`; the reused `362-dtop-pvu-deep1` capture pins
/// `U pg34-dlib-2 N pg34-dtop`).
#[test]
fn deep_one_reaches_a_depth_one_dependency() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    assert_eq!(
        resolve_pretend(
            &SelectSource {
                root: &root,
                config: &test_config(),
                local_binpkg: &build_local_binpkg_index(&test_config()),
                gate: crate::test_gate(&repos),
            },
            "dev-libs/pg34-dlib",
            &SelectOptions {
                update: true,
                depth: 1,
                deep: Deep::Bounded(1),
                ..SelectOptions::default()
            },
        )
        .expect("resolve_pretend(dev-libs/pg34-dlib) failed"),
        PretendOutcome::Upgrade {
            from: "1".to_string(),
            to: "2".to_string(),
        }
    );
}

/// A USE-dep flag no tree candidate carries in IUSE never resolves to the
/// installed instance, even when the vdb-recorded USE has it: Portage
/// reports the dep unsatisfiable (`Missing IUSE`) instead. Oracle: host
/// Portage 3.0.82.2 `s2-c-needsbuilt-pu` in `LLM/evidence/2026-10-16-359-exec/`
/// (rc 1, `no ebuilds built with USE flags ... [divergedflag]`).
#[test]
fn update_skips_an_installed_use_dep_satisfier_unknown_to_the_tree() {
    assert_eq!(
        resolve_dep_update("dev-libs/builtusedivergedep[divergedflag]"),
        PretendOutcome::NoVisibleCandidate
    );
}

/// An installed dependency whose recorded USE satisfies a `[iflag]` USE-dep
/// stays when the same version in the tree carries `iflag` in IUSE but off
/// (the `mime-types[nginx]` shape of `emerge -uDpvN @world`). Oracle: host
/// Portage 3.0.82.2, container L0 fixture oracle, case
/// `-pu --deep=1 dev-libs/instusedepconsumer` (rc 0, no `instusedep` row).
#[test]
fn update_keeps_an_installed_use_dep_satisfier_the_tree_version_lacks() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let outcome = resolve_pretend(
        &SelectSource {
            root: &root,
            config: &test_config(),
            local_binpkg: &build_local_binpkg_index(&test_config()),
            gate: crate::test_gate(&repos),
        },
        "dev-libs/instusedep[iflag]",
        &SelectOptions {
            update: true,
            depth: 1,
            deep: Deep::Bounded(1),
            ..SelectOptions::default()
        },
    )
    .expect("resolve_pretend(dev-libs/instusedep[iflag]) failed");
    assert_eq!(
        outcome,
        PretendOutcome::AlreadyInstalled {
            version: "1.0".to_string()
        }
    );
}

/// The installed-only fallback keys on the cp having no tree or binary
/// candidate at all (masked or not, crate::test_gate(masked or not)): `pg34-gone` is installed-only, while
/// `pg34-gapp` and the keyword-masked `keywordmaskedpkg` both have ebuilds.
#[test]
fn tree_or_binary_candidate_probe_sees_ebuilds_but_not_installed_only() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let index = build_local_binpkg_index(&test_config());
    let probe = |package: &str| {
        cp_has_tree_or_binary_candidate(crate::test_gate(&repos), &index, "dev-libs", package)
    };
    assert!(!probe("pg34-gone"));
    assert!(probe("pg34-gapp"));
    assert!(probe("keywordmaskedpkg"));
}

/// A build-time-only edge to an installed-only package satisfies from the
/// installed instance too (Portage consults the installed db for every dep
/// kind; the S0 `s0-e-gbapp-pvuD` capture pins `N gextra + N gbapp` for a
/// `BDEPEND` on installed-only `pg34-gone`).
#[test]
fn update_without_deep_keeps_an_installed_only_build_time_dependency() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let outcome = resolve_pretend(
        &SelectSource {
            root: &root,
            config: &test_config(),
            local_binpkg: &build_local_binpkg_index(&test_config()),
            gate: crate::test_gate(&repos),
        },
        "dev-libs/pg34-gone",
        &SelectOptions {
            update: true,
            depth: 1,
            buildtime_hard: true,
            ..SelectOptions::default()
        },
    )
    .expect("resolve_pretend(dev-libs/pg34-gone) failed");
    assert_eq!(
        outcome,
        PretendOutcome::AlreadyInstalled {
            version: "1".to_string()
        }
    );
}

/// The cached argument index follows the argument list: a changed list is
/// re-indexed, not answered from the previous one.
#[test]
fn installed_matches_argument_index_tracks_changed_arguments() {
    let hit = |args: &[String], package: &str| {
        installed_matches_argument(InstalledArgumentMatchArgs {
            arg_atoms: args,
            category: "dev-libs",
            package,
            version: "1",
            slot: "0",
            sub_slot: "0",
            repo_name: "testrepo",
        })
    };
    let a = ["dev-libs/aaa".to_string(), "bad atom".to_string()];
    let b = ["dev-libs/bbb".to_string()];
    assert!(hit(&a, "aaa") && !hit(&a, "bbb"));
    assert!(hit(&b, "bbb") && !hit(&b, "aaa"));
    assert!(hit(&a, "aaa") && !hit(&[], "aaa"));
}

/// The dependency outcome for `atom` with `category/package-version` installed
/// (empty `USE`) and `constraints` from the backtracking node.
fn resolve_masked(
    installed: &str,
    atom: &str,
    constraints: &[&str],
    empty: bool,
    is_top_level: bool,
) -> PretendOutcome {
    let repo_root = fixtures_root();
    let repos = find_repos(&repo_root).expect("fixture repos.conf must resolve");
    let root = tmp_vdb("dev-libs", installed, &[("USE", b"\n")]);
    let constraints: Vec<String> = constraints.iter().map(ToString::to_string).collect();
    resolve_pretend(
        &SelectSource {
            root: &root,
            config: &test_config(),
            local_binpkg: &build_local_binpkg_index(&test_config()),
            gate: crate::test_gate(&repos),
        },
        atom,
        &SelectOptions {
            extra_constraints: &constraints,
            empty,
            is_top_level,
            update: true,
            ..SelectOptions::default()
        },
    )
    .expect("resolve_pretend failed")
}

fn installed(version: &str) -> PretendOutcome {
    PretendOutcome::AlreadyInstalled {
        version: version.to_string(),
    }
}

/// A mask on the ebuild of the installed version leaves the installed package,
/// with or without `--emptytree`.
#[test]
fn masked_ebuild_keeps_the_installed_package_for_a_dependency() {
    let masked = &["!=dev-libs/samepkg-1.0"];
    for empty in [false, true] {
        assert_eq!(
            resolve_masked("samepkg-1.0", "dev-libs/samepkg", masked, empty, false),
            installed("1.0")
        );
    }
    // Asked for by name under `--emptytree` it must be merged: no fallback.
    assert_eq!(
        resolve_masked("samepkg-1.0", "dev-libs/samepkg", masked, true, true),
        PretendOutcome::NoVisibleCandidate
    );
    // The installed package itself is masked too.
    let both = &[
        "!=dev-libs/samepkg-1.0",
        "!=dev-libs/samepkg-1.0[installed]",
    ];
    assert_eq!(
        resolve_masked("samepkg-1.0", "dev-libs/samepkg", both, false, false),
        PretendOutcome::NoVisibleCandidate
    );
    // A required version the installed one does not meet.
    let newer = &["!=dev-libs/samepkg-1.0", ">=dev-libs/samepkg-2"];
    assert_eq!(
        resolve_masked("samepkg-1.0", "dev-libs/samepkg", newer, false, false),
        PretendOutcome::NoVisibleCandidate
    );
}

/// The installed version is preferred to an older ebuild, not to a newer one.
#[test]
fn masked_ebuild_prefers_installed_to_a_downgrade_only() {
    assert_eq!(
        resolve_masked(
            "whblocker-2.0",
            "dev-libs/whblocker",
            &["!=dev-libs/whblocker-2.0"],
            false,
            false,
        ),
        installed("2.0")
    );
    assert_eq!(
        resolve_masked(
            "whblocker-1.0",
            "dev-libs/whblocker",
            &["!=dev-libs/whblocker-1.0"],
            false,
            false,
        ),
        PretendOutcome::Upgrade {
            from: "1.0".to_string(),
            to: "2.0".to_string()
        }
    );
}
