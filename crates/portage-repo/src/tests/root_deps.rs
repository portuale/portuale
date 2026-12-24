use super::*;

#[test]
fn without_root_deps_a_bdepend_on_an_installed_only_package_is_kept() {
    // Without `--root-deps` a BDEPEND on an installed-only package is kept
    // from the installed db (Portage consults it for every dep kind of a
    // package being merged): `AlreadyInstalled`, not a miss. Oracle:
    // Portage 3.0.82.2 S0 `s0-e-gbapp-pvuD` (`N gextra + N gbapp`
    // for a `BDEPEND` on installed-only `pg34-gone`).
    assert_eq!(
        graph_root_deps("dev-libs/rootdepspkg", None),
        vec![
            (
                "dev-libs/rootdepsprovider".to_string(),
                PretendOutcome::AlreadyInstalled {
                    version: "1.0".to_string()
                }
            ),
            (
                "dev-libs/rootdepspkg".to_string(),
                PretendOutcome::New {
                    version: "1.0".to_string()
                }
            )
        ]
    );
}

#[test]
fn root_deps_drops_a_bdepend_already_satisfied_by_the_running_root() {
    // With `--root-deps` pointed at a root where the provider is
    // installed, no NoVisibleCandidate entry is produced (see
    // `running_root_satisfies_atom`: resolution never reads a vdb).
    let root = fixtures_root();
    assert_eq!(
        graph_root_deps("dev-libs/rootdepspkg", Some(&root)),
        vec![(
            "dev-libs/rootdepspkg".to_string(),
            PretendOutcome::New {
                version: "1.0".to_string()
            }
        ),]
    );
}

#[test]
fn root_deps_feeds_running_root_satisfiability_into_disjunctive_branch_selection() {
    // Neither `||` branch has an ebuild, but the installed branch
    // outranks (`other_installed` over `other`) so only it is queued — and
    // the queued installed-only branch is kept from the installed db, like
    // any other installed-only dep (Portage `dep_zapdeps` all-installed
    // pick plus the vardb match; oracle for the keep: Portage 3.0.82.2 S0
    // `s0-e-gbapp-pvuD`).
    assert_eq!(
        graph_root_deps("dev-libs/rootdepsorpkg", None),
        vec![
            (
                "dev-libs/rootdepsprovider".to_string(),
                PretendOutcome::AlreadyInstalled {
                    version: "1.0".to_string()
                }
            ),
            (
                "dev-libs/rootdepsorpkg".to_string(),
                PretendOutcome::New {
                    version: "1.0".to_string()
                }
            )
        ],
        "other_installed outranks other even without --root-deps, so only the \
         genuinely-installed branch is ever queued"
    );

    // With `--root-deps` the running-root-satisfied branch is selected
    // and then dropped as already-satisfied; the other is never queued.

    let root = fixtures_root();
    assert_eq!(
        graph_root_deps("dev-libs/rootdepsorpkg", Some(&root)),
        vec![(
            "dev-libs/rootdepsorpkg".to_string(),
            PretendOutcome::New {
                version: "1.0".to_string()
            }
        ),],
        "the running-root-satisfied branch is selected and then dropped as already-satisfied"
    );
}

#[test]
fn stale_built_slot_operator_dep_of_an_installed_package_settles_installed() {
    // A stale built slot-operator dep of an installed package settles
    // `AlreadyInstalled` via the queue loop's runtime-keyed rewrite.
    // Portage: depgraph.py, _wrapped_select_pkg_highest_available_imp
    assert_eq!(
        graph_root_deps("dev-libs/reinstslotbound", None),
        vec![
            (
                "dev-libs/reinstslottarget".to_string(),
                PretendOutcome::AlreadyInstalled {
                    version: "1.0".to_string()
                }
            ),
            (
                "dev-libs/reinstslotbound".to_string(),
                PretendOutcome::AlreadyInstalled {
                    version: "1.0".to_string()
                }
            ),
        ]
    );
}

#[test]
fn unsatisfied_root_deps_counts_an_unparseable_token_as_dropped() {
    // The `root_deps` site is a production literal, so other parallel tests may
    // also count against it: assert it rose, not an exact value.
    use crate::tests::globals::site_count;
    let before = site_count("root_deps");
    let metadata = HashMap::from([(
        "RDEPEND".to_string(),
        "dev-libs/rdpgood >>>bad[".to_string(),
    )]);
    let got = unsatisfied_root_deps_atoms(UnsatisfiedRootDepsAtomsArgs {
        metadata: &metadata,
        use_flags: &HashSet::new(),
        config: &test_config(),
        running_root: Path::new("/nonexistent-root-for-this-test"),
        dep_keys: &["RDEPEND"],
        empty_groups_always_true: false,
        gate: crate::test_gate(&[]),
    });
    assert!(!got.iter().any(|t| t.contains("bad")), "got {got:?}");
    assert!(site_count("root_deps") > before);
}

#[test]
fn root_deps_leaves_a_binarys_build_deps_out_when_bdeps_are_off() {
    // A binary's BDEPEND joins the `--root-deps` split only with bdeps on.
    let root = fixtures_root();
    let mut config = test_config();
    config.scanned_binpkgs = Some(vec![HashMap::from(
        [
            ("CPV", "dev-libs/rootdepsbin-1"),
            ("SLOT", "0"),
            ("EAPI", "8"),
            ("KEYWORDS", "amd64"),
            ("BDEPEND", "dev-libs/pg367-top"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string())),
    )]);
    let planned = |with_bdeps: bool| -> Vec<String> {
        ResolveRequest {
            usepkg: true,
            with_bdeps,
            root_deps_running_root: Some(root.clone()),
            ..ResolveRequest::new(
                &root,
                &root,
                &["dev-libs/rootdepsbin".to_string()],
                &config,
                &root.join("distfiles"),
            )
        }
        .resolve()
        .expect("resolves")
        .entries
        .into_iter()
        .map(|e| format!("{}/{}", e.category, e.package))
        .collect()
    };
    assert_eq!(planned(false), ["dev-libs/rootdepsbin"]);
    assert!(planned(true).contains(&"dev-libs/pg367-top".to_string()));
}
