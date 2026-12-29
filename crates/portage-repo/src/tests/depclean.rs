use super::*;

#[test]
fn depclean_cleanlist_keeps_the_required_closure_and_lists_the_rest() {
    // dcworld (world) -> dcdep -> dcsub, dcworld -[bar?]-> dccond; dcorphan chain
    // orphaned; systempkg required as a root.
    let root = masters_test_root("depclean");
    let install = |name: &str, rdepend: &str, use_str: &str, depend: &str, bdepend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
        if !depend.is_empty() {
            std::fs::write(d.join("DEPEND"), format!("{depend}\n")).unwrap();
        }
        if !bdepend.is_empty() {
            std::fs::write(d.join("BDEPEND"), format!("{bdepend}\n")).unwrap();
        }
        if !use_str.is_empty() {
            std::fs::write(d.join("USE"), format!("{use_str}\n")).unwrap();
        }
    };
    install(
        "dcworld",
        "dev-libs/dcdep bar? ( dev-libs/dccond )",
        "bar",
        "dev-libs/dcbuilddep",
        "",
    );
    install("dcdep", "dev-libs/dcsub", "", "", "dev-libs/dcbdep");
    install("dcsub", "", "", "", "");
    install("dccond", "", "", "", "");
    install("dcbuilddep", "", "", "", "");
    install("dcbdep", "", "", "", "");
    install("dcorphan", "dev-libs/dcorphandep", "", "", "");
    install("dcorphandep", "", "", "", "");
    install("systempkg", "", "", "", "");

    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/dcworld".to_string(), "@selected".to_string())],
        system_atoms: &["dev-libs/systempkg".to_string()],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    let clean: Vec<String> = result.cleanlist.iter().map(|p| p.cpv()).collect();
    assert_eq!(
        clean,
        vec![
            "dev-libs/dcorphan-1.0".to_string(),
            "dev-libs/dcorphandep-1.0".to_string(),
        ]
    );
    // Seven required packages (world closure plus DEPEND/BDEPEND/system).
    assert_eq!(result.required_count, 7);

    // `args` mode narrows to the named package; its private dep stays protected.
    let narrowed = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/dcworld".to_string(), "@selected".to_string())],
        system_atoms: &["dev-libs/systempkg".to_string()],
        profile_atoms: &[],
        args: &["dev-libs/dcorphan".to_string()],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert_eq!(
        narrowed
            .cleanlist
            .iter()
            .map(|p| p.cpv())
            .collect::<Vec<_>>(),
        vec!["dev-libs/dcorphan-1.0".to_string()]
    );
    // Still needed by dcdep: nothing listed.
    let needed = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/dcworld".to_string(), "@selected".to_string())],
        system_atoms: &["dev-libs/systempkg".to_string()],
        profile_atoms: &[],
        args: &["dev-libs/dcsub".to_string()],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert!(needed.cleanlist.is_empty());

    // Protected provider keeps its own RDEPEND too: empty cleanlist, nine required.
    let protected = InstalledPackage {
        category: "dev-libs".to_string(),
        package: "dcorphan".to_string(),
        version: "1.0".to_string(),
        slot: "0".to_string(),
    };
    let lib_kept = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/dcworld".to_string(), "@selected".to_string())],
        system_atoms: &["dev-libs/systempkg".to_string()],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: std::slice::from_ref(&protected),
        package_provided: &[],
    });
    assert!(lib_kept.cleanlist.is_empty(), "{:?}", lib_kept.cleanlist);
    assert_eq!(lib_kept.required_count, 9);

    // No unsatisfiable hard runtime dep here.
    assert!(result.unresolved.is_empty(), "{:?}", result.unresolved);

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_flags_a_kept_packages_unsatisfiable_runtime_dep() {
    let root = masters_test_root("depclean-unresolved");
    let install = |name: &str, rdepend: &str, depend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
        if !depend.is_empty() {
            std::fs::write(d.join("DEPEND"), format!("{depend}\n")).unwrap();
        }
    };
    // uk RDEPENDs a missing package plus a satisfied `||` group; its missing
    // DEPEND is build-time (soft), so ignored.
    install("uw", "dev-libs/uk", "");
    install(
        "uk",
        "dev-libs/umissing || ( dev-libs/uany dev-libs/ualtmissing )",
        "dev-libs/ubuildmissing",
    );
    install("uany", "", "");

    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/uw".to_string(), "@selected".to_string())],
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert_eq!(
        result.unresolved,
        vec![(
            "dev-libs/umissing".to_string(),
            "dev-libs/uk-1.0".to_string()
        )]
    );

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_cleanlist_deselect_false_keeps_a_world_member_named_as_an_arg() {
    // dw (world) has no reverse deps.
    let root = masters_test_root("depclean-deselect");
    let d = root.join("var/db/pkg/dev-libs/dw-1.0");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    std::fs::write(d.join("SLOT"), "0\n").unwrap();
    let world = &[("dev-libs/dw".to_string(), "@selected".to_string())];
    let args = &["dev-libs/dw".to_string()];

    // Deselect drops the world seed in args mode: dw becomes unreachable.
    let removed = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: world,
        system_atoms: &[],
        profile_atoms: &[],
        args,
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert_eq!(
        removed
            .cleanlist
            .iter()
            .map(|p| p.cpv())
            .collect::<Vec<_>>(),
        vec!["dev-libs/dw-1.0".to_string()]
    );

    // `--deselect=n` keeps the seed: @selected still reaches dw.
    let kept = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: world,
        system_atoms: &[],
        profile_atoms: &[],
        args,
        deselect: false,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert!(kept.cleanlist.is_empty(), "{:?}", kept.cleanlist);

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_cleanlist_records_reverse_dep_parents_for_kept_packages() {
    let root = masters_test_root("depclean-revdep");
    let install = |name: &str, rdepend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    install("rw", "dev-libs/rdep dev-libs/rshared");
    install("rdep", "dev-libs/rshared");
    install("rshared", "");
    install("rorphan", "");

    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/rw".to_string(), "@selected".to_string())],
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    // rorphan is the cleanlist; kept parents render in cpv order.
    assert_eq!(
        result.cleanlist.iter().map(|p| p.cpv()).collect::<Vec<_>>(),
        vec!["dev-libs/rorphan-1.0".to_string()]
    );
    let parents: Vec<(String, Vec<String>)> = result
        .kept_parents
        .iter()
        .map(|(p, lines)| (p.cpv(), lines.clone()))
        .collect();
    assert_eq!(
        parents,
        vec![
            (
                "dev-libs/rdep-1.0".to_string(),
                vec!["dev-libs/rw-1.0 requires dev-libs/rdep".to_string()],
            ),
            (
                "dev-libs/rshared-1.0".to_string(),
                vec![
                    "dev-libs/rdep-1.0 requires dev-libs/rshared".to_string(),
                    "dev-libs/rw-1.0 requires dev-libs/rshared".to_string(),
                ],
            ),
            (
                "dev-libs/rw-1.0".to_string(),
                vec!["@selected requires dev-libs/rw".to_string()],
            ),
        ]
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_cleanlist_package_provided_intercepts_both_a_world_root_and_a_dependency_edge() {
    // Portage intercepts `package.provided` before the root forms and on the
    // edge, so world membership does not protect either package.
    let root = masters_test_root("depclean-pprovided");
    let install = |name: &str, rdepend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    install("pw", "dev-libs/pdprov");
    install("pwprov", "");
    install("pdprov", "");

    let world = &[
        ("dev-libs/pw".to_string(), "@selected".to_string()),
        ("dev-libs/pwprov".to_string(), "@selected".to_string()),
    ];
    let package_provided = vec![
        "dev-libs/pwprov-1.0".to_string(),
        "dev-libs/pdprov-1.0".to_string(),
    ];

    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: world,
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &package_provided,
    });
    let clean: Vec<String> = result.cleanlist.iter().map(|p| p.cpv()).collect();
    assert_eq!(
        clean,
        vec![
            "dev-libs/pdprov-1.0".to_string(),
            "dev-libs/pwprov-1.0".to_string(),
        ]
    );

    // Without `package_provided` both stay protected: nothing to clean.
    let baseline = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: world,
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert!(baseline.cleanlist.is_empty(), "{:?}", baseline.cleanlist);

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_unresolved_halt_does_not_fire_for_a_dep_satisfied_only_by_package_provided() {
    // Portage treats a `package.provided`-matched atom as satisfied, so no halt.
    let root = masters_test_root("depclean-unresolved-pprovided");
    let install = |name: &str, rdepend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    install("uw", "dev-libs/uk");
    install("uk", "dev-libs/uprovided");

    let world = &[("dev-libs/uw".to_string(), "@selected".to_string())];
    let package_provided = vec!["dev-libs/uprovided-9.9".to_string()];

    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: world,
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &package_provided,
    });
    assert!(result.unresolved.is_empty(), "{:?}", result.unresolved);

    // Without `package_provided` the same setup halts.
    let baseline = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: world,
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert_eq!(
        baseline.unresolved,
        vec![(
            "dev-libs/uprovided".to_string(),
            "dev-libs/uk-1.0".to_string()
        )]
    );

    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_cleanlist_a_use_conditional_dep_that_is_off_does_not_keep_its_target() {
    let root = masters_test_root("depclean-usecond");
    let install = |name: &str, rdepend: &str, use_str: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
        if !use_str.is_empty() {
            std::fs::write(d.join("USE"), format!("{use_str}\n")).unwrap();
        }
    };
    // Inactive `off?` group: dchidden is orphan.
    install("dcw", "off? ( dev-libs/dchidden )", "");
    install("dchidden", "", "");
    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/dcw".to_string(), "@selected".to_string())],
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    let clean: Vec<String> = result.cleanlist.iter().map(|p| p.cpv()).collect();
    assert_eq!(clean, vec!["dev-libs/dchidden-1.0".to_string()]);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_cleanlist_is_returned_in_topological_removal_order() {
    // Alphabetical order differs from dependency order: Portage removes a package
    // before the ones it depends on (dependents first, cpv-descending per level).
    let root = masters_test_root("depclean-order");
    let install = |name: &str, rdepend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    install("mmid", "dev-libs/zztop");
    install("zztop", "dev-libs/aabase");
    install("aabase", "");
    install("loner", "");

    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[],
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert!(result.ordered);
    let clean: Vec<String> = result.cleanlist.iter().map(|p| p.cpv()).collect();
    // Level 0 ready first (cpv-descending), then dependents' deps.
    assert_eq!(
        clean,
        vec![
            "dev-libs/mmid-1.0".to_string(),
            "dev-libs/loner-1.0".to_string(),
            "dev-libs/zztop-1.0".to_string(),
            "dev-libs/aabase-1.0".to_string(),
        ]
    );
    let deps = result
        .unmerge_deps
        .as_ref()
        .expect("ordered has unmerge_deps");
    let set = |cpv: &str| deps.get(cpv).expect("every node is present");
    assert!(set("dev-libs/mmid-1.0").is_empty());
    assert!(set("dev-libs/loner-1.0").is_empty());
    assert_eq!(
        set("dev-libs/zztop-1.0"),
        &BTreeSet::from(["dev-libs/mmid-1.0".to_string()])
    );
    assert_eq!(
        set("dev-libs/aabase-1.0"),
        &BTreeSet::from(["dev-libs/zztop-1.0".to_string()])
    );

    // No edges: unordered, cat/pn sort kept.
    let root2 = masters_test_root("depclean-order-flat");
    for n in ["ccc", "aaa", "bbb"] {
        let d = root2.join("var/db/pkg/dev-libs").join(format!("{n}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
    }
    let flat = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root2,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[],
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert!(!flat.ordered);
    assert!(flat.unmerge_deps.is_none());
    assert_eq!(
        flat.cleanlist.iter().map(|p| p.cpv()).collect::<Vec<_>>(),
        vec![
            "dev-libs/aaa-1.0".to_string(),
            "dev-libs/bbb-1.0".to_string(),
            "dev-libs/ccc-1.0".to_string(),
        ]
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&root2).ok();
}

#[test]
fn topological_removal_order_breaks_a_cycle_by_priority_and_pops_one() {
    // Two-node cycle with no true root: Portage's priority scan pops `lo` first,
    // then `hi` falls out as a plain root.
    let root = masters_test_root("depclean-cycle");
    let mk = |name: &str, key: &str, dep: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        std::fs::write(d.join(key), format!("{dep}\n")).unwrap();
    };
    mk("hi", "DEPEND", "dev-libs/lo");
    mk("lo", "RDEPEND", "dev-libs/hi");

    let (ordered, out) = topological_removal_order(
        &root,
        &[],
        false,
        false,
        vec![
            InstalledPackage {
                category: "dev-libs".into(),
                package: "hi".into(),
                version: "1.0".into(),
                slot: "0".into(),
            },
            InstalledPackage {
                category: "dev-libs".into(),
                package: "lo".into(),
                version: "1.0".into(),
                slot: "0".into(),
            },
        ],
    );
    assert!(ordered);
    assert_eq!(
        out.iter().map(|p| p.package.clone()).collect::<Vec<_>>(),
        vec!["lo".to_string(), "hi".to_string()]
    );

    // Mutual RDEPEND: the cpv-max node pops first.
    let root2 = masters_test_root("depclean-cycle-rr");
    mk_at(&root2, "zz", "RDEPEND", "dev-libs/yy");
    mk_at(&root2, "yy", "RDEPEND", "dev-libs/zz");
    let (_o, out2) = topological_removal_order(
        &root2,
        &[],
        false,
        false,
        vec![
            InstalledPackage {
                category: "dev-libs".into(),
                package: "zz".into(),
                version: "1.0".into(),
                slot: "0".into(),
            },
            InstalledPackage {
                category: "dev-libs".into(),
                package: "yy".into(),
                version: "1.0".into(),
                slot: "0".into(),
            },
        ],
    );
    assert_eq!(
        out2.iter().map(|p| p.package.clone()).collect::<Vec<_>>(),
        vec!["zz".to_string(), "yy".to_string()]
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&root2).ok();
}

#[test]
fn prune_cleanlist_removes_superseded_versions_only() {
    let root = masters_test_root("prune");
    let install = |name: &str, version: &str, rdepend: &str| {
        let d = root
            .join("var/db/pkg/dev-libs")
            .join(format!("{name}-{version}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    // keeper pins mm-2.0; zz-1.0's pin on aa-1.0 is only an ordering edge.
    install("aa", "1.0", "");
    install("aa", "2.0", "");
    install("zz", "1.0", "=dev-libs/aa-1.0");
    install("zz", "2.0", "");
    install("mm", "1.0", "");
    install("mm", "2.0", "");
    install("mm", "3.0", "");
    install("keeper", "1.0", "=dev-libs/mm-2.0");
    install("single", "1.0", "");

    let result = prune_cleanlist(PruneCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        args: &[],
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert!(result.ordered);
    let clean: Vec<String> = result.cleanlist.iter().map(|p| p.cpv()).collect();
    // mm-2.0 kept, the rest pruned in topological order.
    assert_eq!(
        clean,
        vec![
            "dev-libs/zz-1.0".to_string(),
            "dev-libs/mm-1.0".to_string(),
            "dev-libs/aa-1.0".to_string(),
        ]
    );

    // Reverse-dep display names only the kept non-highest version with a parent.
    assert_eq!(
        result
            .kept_parents
            .iter()
            .map(|(p, lines)| (p.cpv(), lines.clone()))
            .collect::<Vec<_>>(),
        vec![(
            "dev-libs/mm-2.0".to_string(),
            vec!["dev-libs/keeper-1.0 requires =dev-libs/mm-2.0".to_string()],
        )]
    );

    // `--nodeps`: no dependency check, so every non-highest version is selected.
    let nd = prune_nodeps_selection(&root, &[]);
    assert_eq!(
        nd.iter()
            .map(|cp| (
                format!("{}/{}", cp.category, cp.package),
                cp.best_version.clone(),
                cp.other_versions.clone()
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                "dev-libs/aa".to_string(),
                "2.0".to_string(),
                vec!["1.0".to_string()]
            ),
            (
                "dev-libs/mm".to_string(),
                "3.0".to_string(),
                vec!["1.0".to_string(), "2.0".to_string()]
            ),
            (
                "dev-libs/zz".to_string(),
                "2.0".to_string(),
                vec!["1.0".to_string()]
            ),
        ]
    );
    // `--nodeps <atom>`: best/rest split over the atom's own match set.
    let nd_atom = prune_nodeps_selection(&root, &["<dev-libs/mm-3.0".to_string()]);
    assert_eq!(
        nd_atom
            .iter()
            .map(|cp| (cp.best_version.clone(), cp.other_versions.clone()))
            .collect::<Vec<_>>(),
        vec![("2.0".to_string(), vec!["1.0".to_string()])]
    );

    // Named package: only its old versions are candidates.
    let narrowed = prune_cleanlist(PruneCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        args: &["dev-libs/mm".to_string()],
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert_eq!(
        narrowed
            .cleanlist
            .iter()
            .map(|p| p.cpv())
            .collect::<Vec<_>>(),
        vec!["dev-libs/mm-1.0".to_string()]
    );

    // Single-version cps: nothing to prune.
    let root2 = masters_test_root("prune-none");
    for n in ["one", "two"] {
        let d = root2.join("var/db/pkg/dev-libs").join(format!("{n}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
    }
    assert!(
        prune_cleanlist(PruneCleanlistArgs {
            root: &root2,
            repos: &[],
            dynamic_deps: false,
            ignore_built_slot_operator_deps: false,
            args: &[],
            lib_protected_providers: &[],
            package_provided: &[]
        })
        .cleanlist
        .is_empty()
    );

    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&root2).ok();
}

/// Installs `(package, RDEPEND)` pairs under `dev-libs` in a fresh root.
fn install_dev_libs_root(name: &str, installed: &[(&str, &str)]) -> TempDir {
    let root = masters_test_root(name);
    for (package, rdepend) in installed {
        let d = root
            .join("var/db/pkg/dev-libs")
            .join(format!("{package}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    root
}

/// `(pkg, members)` of each cycle notice, cpv strings.
fn cycle_notices(result: &DepcleanResult) -> Vec<(String, Vec<String>)> {
    result
        .cycle_suggestions
        .iter()
        .map(|s| {
            let mut members: Vec<String> = s.members.iter().map(|m| m.cpv()).collect();
            members.sort();
            (s.pkg.cpv(), members)
        })
        .collect()
}

#[test]
fn depclean_cycle_notice_names_the_pair_when_only_the_cycle_keeps_it() {
    // Portage `_calc_depclean`: A and B require each other, B is
    // protected (not named), C is world. `--depclean A` removes nothing
    // and the notice names both members.
    let root = install_dev_libs_root(
        "depclean-cycle-pair-508",
        &[
            ("dccyca", "dev-libs/dccycb"),
            ("dccycb", "dev-libs/dccyca"),
            ("dccycw", ""),
        ],
    );
    let world = [("dev-libs/dccycw".to_string(), "@selected".to_string())];
    let run = |args: &[String]| {
        depclean_cleanlist(DepcleanCleanlistArgs {
            root: &root,
            repos: &[],
            dynamic_deps: false,
            ignore_built_slot_operator_deps: false,
            world_seeds: &world,
            system_atoms: &[],
            profile_atoms: &[],
            args,
            deselect: true,
            lib_protected_providers: &[],
            package_provided: &[],
        })
    };
    let result = run(&["dev-libs/dccyca".to_string()]);
    assert!(result.cleanlist.is_empty());
    assert_eq!(
        cycle_notices(&result),
        vec![(
            "dev-libs/dccyca-1.0".to_string(),
            vec![
                "dev-libs/dccyca-1.0".to_string(),
                "dev-libs/dccycb-1.0".to_string()
            ],
        )]
    );
    // Naming the other member gives its own notice, with the same members.
    let result = run(&["dev-libs/dccycb".to_string()]);
    assert_eq!(
        cycle_notices(&result)
            .iter()
            .map(|(p, _)| p.as_str())
            .collect::<Vec<_>>(),
        vec!["dev-libs/dccycb-1.0"]
    );
    // Without arguments there is no notice (Portage only asks in `args` mode).
    assert!(run(&[]).cycle_suggestions.is_empty());
}

#[test]
fn depclean_cycle_notice_is_silenced_by_a_parent_outside_the_cycle() {
    // dccycp is protected (not named) and requires dccyca: Portage's
    // `_parent_atoms` of dccyca then holds a Package outside the cycle.
    let root = install_dev_libs_root(
        "depclean-cycle-outside-508",
        &[
            ("dccyca", "dev-libs/dccycb"),
            ("dccycb", "dev-libs/dccyca"),
            ("dccycp", "dev-libs/dccyca"),
            ("dccycw", ""),
        ],
    );
    let world = [("dev-libs/dccycw".to_string(), "@selected".to_string())];
    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &world,
        system_atoms: &[],
        profile_atoms: &[],
        args: &["dev-libs/dccyca".to_string()],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert!(result.cycle_suggestions.is_empty());
    assert!(!result.kept_parents.is_empty());
}

#[test]
fn depclean_cycle_notice_lists_every_member_of_a_three_cycle() {
    // dccycx -> dccycy -> dccycz -> dccycx: one notice, three members.
    let root = install_dev_libs_root(
        "depclean-cycle-three-508",
        &[
            ("dccycx", "dev-libs/dccycy"),
            ("dccycy", "dev-libs/dccycz"),
            ("dccycz", "dev-libs/dccycx"),
            ("dccycw", ""),
        ],
    );
    let world = [("dev-libs/dccycw".to_string(), "@selected".to_string())];
    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &world,
        system_atoms: &[],
        profile_atoms: &[],
        args: &["dev-libs/dccycx".to_string()],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert_eq!(
        cycle_notices(&result),
        vec![(
            "dev-libs/dccycx-1.0".to_string(),
            vec![
                "dev-libs/dccycx-1.0".to_string(),
                "dev-libs/dccycy-1.0".to_string(),
                "dev-libs/dccycz-1.0".to_string(),
            ],
        )]
    );
}

#[test]
fn depclean_cycle_notice_ignores_a_package_that_only_requires_itself() {
    // A self-edge is a cycle of one: no notice (Portage `len(members) < 2`).
    let root = install_dev_libs_root("depclean-cycle-self-508", &[("dccyca", "dev-libs/dccyca")]);
    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[],
        system_atoms: &[],
        profile_atoms: &[],
        args: &["dev-libs/dccyca".to_string()],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert!(result.cycle_suggestions.is_empty());
}

#[test]
fn strongly_connected_components_groups_cycles_and_survives_long_chains() {
    // 0 -> 1 -> 2 -> 0 is one component; 3 -> 2 hangs off it; 4 <-> 5 is
    // another; 6 stands alone.
    let adj = vec![vec![1], vec![2], vec![0], vec![2], vec![5], vec![4], vec![]];
    let comp = crate::graph::strongly_connected_components(&adj);
    assert_eq!(comp[0], comp[1]);
    assert_eq!(comp[1], comp[2]);
    assert_eq!(comp[4], comp[5]);
    let distinct = [comp[0], comp[3], comp[4], comp[6]];
    for (i, a) in distinct.iter().enumerate() {
        for b in &distinct[i + 1..] {
            assert_ne!(a, b);
        }
    }
    // A 200 000 node chain has no cycles and must not overflow the stack.
    let n = 200_000;
    let chain: Vec<Vec<usize>> = (0..n)
        .map(|i| if i + 1 < n { vec![i + 1] } else { vec![] })
        .collect();
    let comp = crate::graph::strongly_connected_components(&chain);
    let mut seen: Vec<usize> = comp.clone();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), n);
}

/// A kept package's `:0/8=` dependency keeps the installed `SLOT=0/8`
/// copy, and a kept package's `IDEPEND` keeps its target. Expected behaviour
/// from the PMS (slot operators, EAPI 8 `IDEPEND`), not from Portage's output.
#[test]
fn depclean_cleanlist_keeps_sub_slot_dependencies_and_idepend_targets() {
    let root = masters_test_root("depclean-subslot-idepend");
    let install = |name: &str, slot: &str, rdepend: &str, idepend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        std::fs::write(d.join("IDEPEND"), format!("{idepend}\n")).unwrap();
    };
    install("sworld", "0", "dev-libs/slib:0/8=", "dev-libs/installer");
    install("slib", "0/8", "", "");
    install("installer", "0", "", "");
    install("sorphan", "0/3", "", "");
    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/sworld".to_string(), "@selected".to_string())],
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    let clean: Vec<String> = result.cleanlist.iter().map(|p| p.cpv()).collect();
    assert_eq!(clean, vec!["dev-libs/sorphan-1.0".to_string()]);
}

/// A package that only the profile's `@profile` set (unstarred `packages`
/// lines) reaches, directly or through its dependencies, must stay: Portage's
/// `_calc_depclean` requires `@profile` next to `@selected` and `@system`.
/// Expected text: charter property 1 (a depclean must not remove what the
/// system still names). Seen on 2026-11-22: 286 packages removed (xterm,
/// htop, mdadm, ...) that Portage kept as `@profile requires ...`.
#[test]
fn depclean_cleanlist_keeps_what_only_the_profile_set_reaches() {
    let root = masters_test_root("depclean-profile");
    let install = |name: &str, rdepend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    install("worldpkg", "");
    install("profilepkg", "dev-libs/profiledep");
    install("profiledep", "");
    install("orphan", "");

    let run = |profile_atoms: &[String]| {
        let result = depclean_cleanlist(DepcleanCleanlistArgs {
            root: &root,
            repos: &[],
            dynamic_deps: false,
            ignore_built_slot_operator_deps: false,
            world_seeds: &[("dev-libs/worldpkg".to_string(), "@selected".to_string())],
            system_atoms: &[],
            profile_atoms,
            args: &[],
            deselect: true,
            lib_protected_providers: &[],
            package_provided: &[],
        });
        // The cleanlist is in removal order; compare as a sorted set.
        let mut names: Vec<_> = result.cleanlist.iter().map(|p| p.cpv()).collect();
        names.sort();
        names
    };
    // Without the profile roots the profile packages look orphaned.
    assert_eq!(
        run(&[]),
        vec![
            "dev-libs/orphan-1.0".to_string(),
            "dev-libs/profiledep-1.0".to_string(),
            "dev-libs/profilepkg-1.0".to_string(),
        ]
    );
    // With them only the real orphan is left.
    assert_eq!(
        run(&["dev-libs/profilepkg".to_string()]),
        vec!["dev-libs/orphan-1.0".to_string()]
    );
}

/// A walked package whose stored dependency string does not parse is reported
/// instead of being treated as "no dependencies": silently dropping its edges
/// would list everything only it keeps for removal.
#[test]
fn depclean_cleanlist_reports_a_package_whose_dependencies_cannot_be_read() {
    let root = masters_test_root("depclean-unreadable");
    let install = |name: &str, rdepend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    install("worldpkg", "|| ( dev-libs/kept dev-libs/other");
    install("kept", "");
    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/worldpkg".to_string(), "@selected".to_string())],
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert_eq!(
        result.unreadable,
        vec![("dev-libs/worldpkg-1.0".to_string(), "RDEPEND".to_string())]
    );
}

/// Installs `dev-libs/<name>-1.0` with the given `RDEPEND` into `root`.
fn install_dc_pkg(root: &std::path::Path, name: &str, rdepend: &str) {
    let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    std::fs::write(d.join("SLOT"), "0\n").unwrap();
    if !rdepend.is_empty() {
        std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
    }
}

fn dc_cleanlist(root: &std::path::Path, world: &[&str]) -> Vec<String> {
    let seeds: Vec<(String, String)> = world
        .iter()
        .map(|a| (a.to_string(), "@selected".to_string()))
        .collect();
    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &seeds,
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    result.cleanlist.iter().map(|p| p.cpv()).collect()
}

/// Charter: a clean system (depclean removes what nothing needs) with the
/// requirement itself intact (every `||` group keeps one satisfied arm).
/// Shape of the `virtual/wine` case seen on seed-desk 2026-11-25: Portage keeps
/// the first installed arm (`wine-staging`), the later installed arm is not required.
#[test]
fn depclean_cleanlist_an_any_of_group_keeps_its_first_installed_arm_not_the_later_ones() {
    let root = masters_test_root("depclean-anyof-satisfied");
    install_dc_pkg(&root, "dcvirt", "|| ( dev-libs/dcfirst dev-libs/dcsecond )");
    install_dc_pkg(&root, "dcfirst", "");
    install_dc_pkg(&root, "dcsecond", "dev-libs/dcsecondlib");
    install_dc_pkg(&root, "dcsecondlib", "");
    let clean = dc_cleanlist(&root, &["dev-libs/dcvirt"]);
    assert_eq!(
        clean,
        vec![
            "dev-libs/dcsecond-1.0".to_string(),
            "dev-libs/dcsecondlib-1.0".to_string()
        ]
    );
    std::fs::remove_dir_all(&root).ok();
}

/// seed-desk 2026-11-25: `virtual/man` held `man-db` although another arm
/// (`mandoc`) was required elsewhere; Portage keeps the first arm, so does depclean.
#[test]
fn depclean_cleanlist_an_any_of_arm_is_kept_even_when_a_later_arm_is_required_elsewhere() {
    let root = masters_test_root("depclean-anyof-first-wins");
    install_dc_pkg(&root, "dcvirt", "|| ( dev-libs/dcmandb dev-libs/dcmandoc )");
    install_dc_pkg(&root, "dcmandb", "dev-libs/dcpipeline");
    install_dc_pkg(&root, "dcpipeline", "");
    install_dc_pkg(&root, "dcmandoc", "");
    let clean = dc_cleanlist(&root, &["dev-libs/dcvirt", "dev-libs/dcmandoc"]);
    assert!(clean.is_empty(), "{clean:?}");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_cleanlist_an_any_of_group_nothing_satisfies_keeps_the_first_installed_arm_only() {
    let root = masters_test_root("depclean-anyof-first");
    install_dc_pkg(
        &root,
        "dcvirt",
        "|| ( dev-libs/dcabsent ( dev-libs/dcfirst dev-libs/dcfirstlib ) dev-libs/dcsecond )",
    );
    install_dc_pkg(&root, "dcfirst", "");
    install_dc_pkg(&root, "dcfirstlib", "");
    install_dc_pkg(&root, "dcsecond", "");
    let clean = dc_cleanlist(&root, &["dev-libs/dcvirt"]);
    assert_eq!(clean, vec!["dev-libs/dcsecond-1.0".to_string()]);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_cleanlist_an_any_of_group_chain_keeps_what_the_chosen_arm_needs() {
    let root = masters_test_root("depclean-anyof-chain");
    install_dc_pkg(&root, "dcvirt", "|| ( dev-libs/dcone dev-libs/dctwo )");
    install_dc_pkg(&root, "dcone", "|| ( dev-libs/dcdeep dev-libs/dcother )");
    install_dc_pkg(&root, "dctwo", "");
    install_dc_pkg(&root, "dcdeep", "");
    install_dc_pkg(&root, "dcother", "");
    let clean = dc_cleanlist(&root, &["dev-libs/dcvirt"]);
    assert_eq!(
        clean,
        vec![
            "dev-libs/dcother-1.0".to_string(),
            "dev-libs/dctwo-1.0".to_string()
        ]
    );
    std::fs::remove_dir_all(&root).ok();
}

fn install_dc_slot(root: &std::path::Path, name: &str, version: &str, slot: &str, rdepend: &str) {
    let d = root
        .join("var/db/pkg/dev-libs")
        .join(format!("{name}-{version}"));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    std::fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
    if !rdepend.is_empty() {
        std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
    }
}

/// Owner rule 2026-11-25 (seed-desk `wine-proton`: world atom `wine-proton`,
/// slots 11.0.2e and 11.0.3 installed, Portage removes the older): an atom
/// without a slot is met by one package, the highest version.
#[test]
fn depclean_cleanlist_an_unslotted_atom_keeps_only_the_highest_version() {
    let root = masters_test_root("depclean-unslotted-highest");
    install_dc_slot(&root, "dca", "1", "1", "");
    install_dc_slot(&root, "dca", "2", "2", "");
    install_dc_slot(&root, "dcdep", "1", "0", "dev-libs/dca dev-libs/dcalib");
    install_dc_slot(&root, "dcalib", "1", "0", "");
    let clean = dc_cleanlist(&root, &["dev-libs/dca", "dev-libs/dcdep"]);
    assert_eq!(clean, vec!["dev-libs/dca-1".to_string()]);
    std::fs::remove_dir_all(&root).ok();
}

/// Two slots stay only when something names each slot: b -> a:1, c -> a:2.
#[test]
fn depclean_cleanlist_keeps_two_slots_when_each_is_named_by_a_package() {
    let root = masters_test_root("depclean-two-slots-named");
    install_dc_slot(&root, "dca", "1", "1", "");
    install_dc_slot(&root, "dca", "2", "2", "");
    install_dc_slot(&root, "dcb", "1", "0", "dev-libs/dca:1");
    install_dc_slot(&root, "dcc", "1", "0", "dev-libs/dca:2");
    let clean = dc_cleanlist(&root, &["dev-libs/dcb", "dev-libs/dcc"]);
    assert!(clean.is_empty(), "{clean:?}");
    std::fs::remove_dir_all(&root).ok();
}

/// Only c names a slot: a:1 is not kept by an unslotted atom elsewhere.
#[test]
fn depclean_cleanlist_an_unslotted_atom_does_not_keep_the_older_slot_when_only_the_newer_is_named()
{
    let root = masters_test_root("depclean-slot-one-named");
    install_dc_slot(&root, "dca", "1", "1", "");
    install_dc_slot(&root, "dca", "2", "2", "");
    install_dc_slot(&root, "dcb", "1", "0", "dev-libs/dca");
    install_dc_slot(&root, "dcc", "1", "0", "dev-libs/dca:2");
    let clean = dc_cleanlist(&root, &["dev-libs/dcb", "dev-libs/dcc"]);
    assert_eq!(clean, vec!["dev-libs/dca-1".to_string()]);
    std::fs::remove_dir_all(&root).ok();
}

/// A no-revbump `RDEPEND` addition is visible to depclean: the installed
/// `RDEPEND` snapshot (vdb) lacks `dev-libs/dcdep2`, but the live ebuild from
/// the vdb-recorded repo names it. With `--dynamic-deps` the overlay keeps
/// `dcdep2` and records the parent edge; without it the snapshot stands and
/// `dcdep2` is listed for removal. Portage: `FakeVartree._apply_dynamic_deps`;
/// the `2026-12-01` `fs-test.sh` run showed the real shape as
/// `dev-python/meson-python-0.22.1` gaining `app-alternatives/ninja` without a
/// revbump (`c12386dd3`), which Portage's `--depclean -pv` lists as a parent
/// while a vdb read does not.
#[test]
fn depclean_cleanlist_dynamic_deps_sees_a_no_revbump_rdepend_addition() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let root = masters_test_root("depclean-dynamic-deps");
    let install = |name: &str, rdepend: &str, extra: &[(&str, &[u8])]| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        std::fs::write(d.join("EAPI"), "8\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
        for (file, bytes) in extra {
            std::fs::write(d.join(file), bytes).unwrap();
        }
    };
    install("dcworld", "dev-libs/dccon", &[]);
    // Stale snapshot: the `dcdep2` arm was added to the ebuild later.
    install(
        "dccon",
        "dev-libs/dcdep",
        &[("repository", b"testrepo\n"), ("USE", b"\n")],
    );
    install("dcdep", "", &[]);
    install("dcdep2", "", &[]);
    // Live ebuild from the vdb-recorded repo, with the added arm.
    let live_rdepend = "dev-libs/dcdep dev-libs/dcdep2";
    let repo = root.join("testrepo");
    let ebuild_dir = repo.join("dev-libs").join("dccon");
    std::fs::create_dir_all(&ebuild_dir).unwrap();
    let body = format!(
        "EAPI=8\nDESCRIPTION=\"dynamic-deps fixture\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"{live_rdepend}\"\n"
    );
    std::fs::write(ebuild_dir.join("dccon-1.0.ebuild"), &body).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=dynamic-deps fixture\nEAPI=8\n".to_string();
    writeln!(entry, "RDEPEND={live_rdepend}").unwrap();
    writeln!(entry, "KEYWORDS=amd64\nSLOT=0\n_md5_={md5}").unwrap();
    let cachedir = repo.join("metadata/md5-cache/dev-libs");
    std::fs::create_dir_all(&cachedir).unwrap();
    std::fs::write(cachedir.join("dccon-1.0"), entry).unwrap();
    let repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: repo,
        priority: 0,
        is_main: true,
        masters: vec![],
        profile_formats: vec![],
        cache_formats: vec![],
        aliases: vec![],
        sync_type: None,
        sync_uri: None,
        volatile: false,
        module_specific_options: vec![],
        eclass_overrides: vec![],
    }];
    let run = |dynamic_deps: bool| {
        depclean_cleanlist(DepcleanCleanlistArgs {
            root: &root,
            repos: &repos,
            dynamic_deps,
            ignore_built_slot_operator_deps: false,
            world_seeds: &[("dev-libs/dcworld".to_string(), "@selected".to_string())],
            system_atoms: &[],
            profile_atoms: &[],
            args: &[],
            deselect: true,
            lib_protected_providers: &[],
            package_provided: &[],
        })
    };
    // The snapshot stands: `dcdep2` looks orphaned.
    let stale = run(false);
    assert!(
        stale
            .cleanlist
            .iter()
            .any(|p| p.cpv() == "dev-libs/dcdep2-1.0"),
        "{:?}",
        stale.cleanlist.iter().map(|p| p.cpv()).collect::<Vec<_>>()
    );
    // The overlay keeps it and names the live parent, as Portage does.
    let live = run(true);
    assert!(
        !live
            .cleanlist
            .iter()
            .any(|p| p.cpv() == "dev-libs/dcdep2-1.0"),
        "{:?}",
        live.cleanlist.iter().map(|p| p.cpv()).collect::<Vec<_>>()
    );
    let (_, lines) = live
        .kept_parents
        .iter()
        .find(|(p, _)| p.cpv() == "dev-libs/dcdep2-1.0")
        .expect("dcdep2 is kept, so `show_parents` names who keeps it");
    assert!(
        lines
            .iter()
            .any(|l| l == "dev-libs/dccon-1.0 requires dev-libs/dcdep2"),
        "{lines:?}"
    );
    std::fs::remove_dir_all(&root).ok();
}

/// The resolve-feedback keeps-check answers the same question `--depclean`
/// does: with the live overlay on, the provider a no-revbump `RDEPEND`
/// addition names counts as kept; with the vdb snapshot it does not.
/// Same live shape as
/// `depclean_cleanlist_dynamic_deps_sees_a_no_revbump_rdepend_addition`
/// above (Portage `FakeVartree._apply_dynamic_deps`), judged
/// through `kept_at_end_of` instead of the cleanlist.
#[test]
fn depclean_kept_sees_a_no_revbump_rdepend_addition() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let root = masters_test_root("depclean-kept-dynamic-deps");
    let install = |name: &str, rdepend: &str, extra: &[(&str, &[u8])]| {
        let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        std::fs::write(d.join("EAPI"), "8\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
        for (file, bytes) in extra {
            std::fs::write(d.join(file), bytes).unwrap();
        }
    };
    install("kcworld", "dev-libs/kccon", &[]);
    // Stale snapshot: the `kcdep2` arm was added to the ebuild later.
    install(
        "kccon",
        "dev-libs/kcdep",
        &[("repository", b"testrepo\n"), ("USE", b"\n")],
    );
    install("kcdep", "", &[]);
    install("kcdep2", "", &[]);
    // Live ebuild from the vdb-recorded repo, with the added arm.
    let live_rdepend = "dev-libs/kcdep dev-libs/kcdep2";
    let repo = root.join("testrepo");
    let ebuild_dir = repo.join("dev-libs").join("kccon");
    std::fs::create_dir_all(&ebuild_dir).unwrap();
    let body = format!(
        "EAPI=8\nDESCRIPTION=\"dynamic-deps fixture\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"{live_rdepend}\"\n"
    );
    std::fs::write(ebuild_dir.join("kccon-1.0.ebuild"), &body).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=dynamic-deps fixture\nEAPI=8\n".to_string();
    writeln!(entry, "RDEPEND={live_rdepend}").unwrap();
    writeln!(entry, "KEYWORDS=amd64\nSLOT=0\n_md5_={md5}").unwrap();
    let cachedir = repo.join("metadata/md5-cache/dev-libs");
    std::fs::create_dir_all(&cachedir).unwrap();
    std::fs::write(cachedir.join("kccon-1.0"), entry).unwrap();
    let repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: repo,
        priority: 0,
        is_main: true,
        masters: vec![],
        profile_formats: vec![],
        cache_formats: vec![],
        aliases: vec![],
        sync_type: None,
        sync_uri: None,
        volatile: false,
        module_specific_options: vec![],
        eclass_overrides: Vec::new(),
    }];
    let seeds = vec!["dev-libs/kcworld".to_string()];
    let kept = |dynamic_deps: bool| {
        let none = HashSet::new();
        kept_at_end_of(PlanEndFacts {
            root: &root,
            config: &test_config(),
            repos: &repos,
            dynamic_deps,
            ignore_built_slot_operator_deps: false,
            seeds: &seeds,
            replaced: &none,
            needed: &none,
        })
    };
    // The snapshot stands: `kcdep2` looks removable.
    let stale = kept(false);
    assert!(!stale.contains("dev-libs/kcdep2-1.0"), "{stale:?}");
    // The overlay keeps it, as `--depclean` does.
    let live = kept(true);
    assert!(live.contains("dev-libs/kcdep2-1.0"), "{live:?}");
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_parents_line_applies_the_parents_use_to_conditional_use_deps() {
    let root = install_dev_libs_root("dc-parent-use", &[("child", ""), ("parent", "")]);
    let parent = root.join("var/db/pkg/dev-libs/parent-1.0");
    std::fs::write(parent.join("USE"), "on\n").unwrap();
    // The ebuild's own string, as `--dynamic-deps` reads it.
    std::fs::write(
        parent.join("RDEPEND"),
        "dev-libs/child[on?,off?,same=,dflt(-)?]\n",
    )
    .unwrap();

    let seeds = [("dev-libs/parent".to_string(), "@selected".to_string())];
    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &seeds,
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });

    let lines = &result
        .kept_parents
        .iter()
        .find(|(p, _)| p.package == "child")
        .unwrap()
        .1;
    assert_eq!(
        lines,
        &["dev-libs/parent-1.0 requires dev-libs/child[on,-same]".to_string()]
    );
}

#[test]
fn show_parents_line_does_not_depend_on_the_order_of_the_edges() {
    let edge = |atom: &str| ("dev-libs/app-1".to_string(), atom.to_string());
    let one = [edge("dev-libs/lib:="), edge("dev-libs/lib:0/1=")];
    let other = [edge("dev-libs/lib:0/1="), edge("dev-libs/lib:=")];
    assert_eq!(
        crate::depclean::render_show_parents(&one),
        crate::depclean::render_show_parents(&other)
    );
}

#[test]
fn depclean_cleanlist_takes_the_or_arm_whose_installed_runtime_deps_are_met() {
    let root = masters_test_root("depclean-healthy-arm");
    let install = |category: &str, name: &str, rdepend: &str| {
        let d = root
            .join("var/db/pkg")
            .join(category)
            .join(format!("{name}-1.0"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), format!("{category}\n")).unwrap();
        std::fs::write(d.join("SLOT"), "0\n").unwrap();
        if !rdepend.is_empty() {
            std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    install("dev-libs", "a", "");
    install("dev-libs", "p", "|| ( virtual/v dev-libs/a )");
    install("virtual", "v", "dev-libs/b");

    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/p".to_string(), "@selected".to_string())],
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    assert_eq!(
        result.cleanlist.iter().map(|p| p.cpv()).collect::<Vec<_>>(),
        vec!["virtual/v-1.0".to_string()]
    );
    assert!(result.unresolved.is_empty(), "{:?}", result.unresolved);
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_cleanlist_slot_atom_falls_back_to_the_tree_ebuild_slot() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let setup = |root: &Path, b_rdepend: &str| {
        let install = |name: &str, rdepend: &str| {
            let d = root.join("var/db/pkg/dev-libs").join(format!("{name}-1.0"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
            std::fs::write(d.join("SLOT"), "0\n").unwrap();
            std::fs::write(d.join("EAPI"), "8\n").unwrap();
            std::fs::write(d.join("repository"), "testrepo\n").unwrap();
            if !rdepend.is_empty() {
                std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
            }
        };
        install("a", "");
        install("b", b_rdepend);
        install("c", "");
        let repo = root.join("testrepo");
        let body = "EAPI=8\nDESCRIPTION=\"slot fixture\"\nSLOT=\"1\"\nKEYWORDS=\"amd64\"\n";
        let ebuild_dir = repo.join("dev-libs/a");
        std::fs::create_dir_all(&ebuild_dir).unwrap();
        std::fs::write(ebuild_dir.join("a-1.0.ebuild"), body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=slot fixture\nEAPI=8\n".to_string();
        writeln!(entry, "KEYWORDS=amd64\nSLOT=1\n_md5_={md5}").unwrap();
        let cachedir = repo.join("metadata/md5-cache/dev-libs");
        std::fs::create_dir_all(&cachedir).unwrap();
        std::fs::write(cachedir.join("a-1.0"), entry).unwrap();
        vec![RepoConfig {
            name: "testrepo".to_string(),
            location: repo,
            priority: 0,
            is_main: true,
            masters: vec![],
            profile_formats: vec![],
            cache_formats: vec![],
            aliases: vec![],
            sync_type: None,
            sync_uri: None,
            volatile: false,
            module_specific_options: vec![],
            eclass_overrides: Vec::new(),
        }]
    };
    let run = |root: &Path, repos: &[RepoConfig]| {
        depclean_cleanlist(DepcleanCleanlistArgs {
            root,
            repos,
            dynamic_deps: false,
            ignore_built_slot_operator_deps: false,
            world_seeds: &[("dev-libs/b".to_string(), "@selected".to_string())],
            system_atoms: &[],
            profile_atoms: &[],
            args: &[],
            deselect: true,
            lib_protected_providers: &[],
            package_provided: &[],
        })
    };
    let root = masters_test_root("depclean-ebuild-slot");
    let repos = setup(&root, "dev-libs/a:1");
    let matched = run(&root, &repos);
    assert_eq!(
        matched
            .cleanlist
            .iter()
            .map(|p| p.cpv())
            .collect::<Vec<_>>(),
        vec!["dev-libs/c-1.0".to_string()]
    );
    assert!(matched.unresolved.is_empty(), "{:?}", matched.unresolved);
    std::fs::remove_dir_all(&root).ok();

    let root = masters_test_root("depclean-ebuild-slot-missing");
    let repos = setup(&root, "dev-libs/a:2");
    let missing = run(&root, &repos);
    assert_eq!(
        missing.unresolved,
        vec![("dev-libs/a:2".to_string(), "dev-libs/b-1.0".to_string())]
    );
    std::fs::remove_dir_all(&root).ok();
}

#[test]
fn depclean_judges_an_or_arm_by_the_version_it_would_keep() {
    let root = masters_test_root("depclean-healthy-arm-version");
    let install = |cpv: &str, slot: &str, rdepend: &str| {
        let d = root.join("var/db/pkg").join(cpv);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        std::fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
    };
    // The old slot of `v` works, the new one does not: an atom without a slot
    // keeps the new one, so the `a` arm is the one to keep.
    install("dev-libs/a-1", "0", "");
    install("dev-libs/p-1", "0", "|| ( dev-libs/v dev-libs/a )");
    install("dev-libs/v-1", "1", "");
    install("dev-libs/v-2", "2", "dev-libs/missing");
    let result = depclean_cleanlist(DepcleanCleanlistArgs {
        root: &root,
        repos: &[],
        dynamic_deps: false,
        ignore_built_slot_operator_deps: false,
        world_seeds: &[("dev-libs/p".to_string(), "@selected".to_string())],
        system_atoms: &[],
        profile_atoms: &[],
        args: &[],
        deselect: true,
        lib_protected_providers: &[],
        package_provided: &[],
    });
    let cleaned: Vec<String> = result.cleanlist.iter().map(|p| p.cpv()).collect();
    assert_eq!(cleaned, ["dev-libs/v-1", "dev-libs/v-2"]);
    assert!(result.unresolved.is_empty(), "{:?}", result.unresolved);
    std::fs::remove_dir_all(&root).ok();
}
