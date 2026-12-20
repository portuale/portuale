use super::*;

/// An installed `dev-libs/mbabilib-1.0` whose vdb `SLOT` is `slot`
/// (`main/sub`); the fixture tree has `mbabilib-2.0` in `0/2`.
fn mbabilib_vdb(slot: &str) -> TempDir {
    let dir = slotundo_temp_dir("built-parent");
    let d = dir.join("var/db/pkg/dev-libs/mbabilib-1.0");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
    fs::write(d.join("repository"), "testrepo\n").unwrap();
    dir
}

/// The fixture `dev-libs/mbabicons-1.0` binary, built against `mbabilib:0/1`.
fn mbabicons_binary() -> GraphEntry {
    GraphEntry {
        discovery: 0,
        dep_input: None,
        outcome: PretendOutcome::New {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        source: CandidateSource::Binary,
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "mbabicons", "1.0")
    }
}

#[test]
fn built_parent_update_probe_masks_a_binary_whose_installed_child_has_a_tree_update() {
    // Portage: _slot_operator_update_probe finds the tree mbabilib-2.0:0/2 that the
    // ebuild replacement mbabicons-1.0 accepts (`dev-libs/mbabilib:=`), so
    // _slot_operator_update_backtrack masks the binary and seeds the installed child.
    let root = mbabilib_vdb("0/1");
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let local = BinaryIndex::from_pkgdir(&fixtures_root().join("pkgdir"));
    let entries = [mbabicons_binary()];
    let (replace, masks) = built_parent_update_probe(BuiltParentUpdateProbeArgs {
        root: &root,
        config: &test_config(),
        local_binpkg: &local,
        getbinpkg: false,
        entries: &entries,
        with_bdeps: false,
        excluded: &[],
        masked: &HashMap::new(),
        installed: &InstalledReachability::new(&root),
        live: &HashSet::new(),
        walked: &HashSet::new(),
        gate: crate::test_gate(&repos),
    });
    assert_eq!(
        replace,
        BTreeSet::from([("dev-libs".to_string(), "mbabilib".to_string())]),
        "the installed child joins the replace set"
    );
    assert_eq!(
        masks,
        BTreeSet::from([(
            "dev-libs".to_string(),
            "mbabicons".to_string(),
            "1.0".to_string(),
            None
        )]),
        "the stale binary parent is masked, not the tree ebuild"
    );

    // Control: the installed sub-slot already matches the tree, so no update.
    let root_same = mbabilib_vdb("0/2");
    let (replace, masks) = built_parent_update_probe(BuiltParentUpdateProbeArgs {
        root: &root_same,
        config: &test_config(),
        local_binpkg: &local,
        getbinpkg: false,
        entries: &entries,
        with_bdeps: false,
        excluded: &[],
        masked: &HashMap::new(),
        installed: &InstalledReachability::new(&root_same),
        live: &HashSet::new(),
        walked: &HashSet::new(),
        gate: crate::test_gate(&repos),
    });
    assert!(
        replace.is_empty() && masks.is_empty(),
        "no sub-slot change, no mask"
    );

    // A child the graph merges itself is not the installed instance the binary bound.
    let mut merged = entries.to_vec();
    merged.push(GraphEntry {
        outcome: PretendOutcome::New {
            version: "2.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("2".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "mbabilib", "2.0")
    });
    let (replace, masks) = built_parent_update_probe(BuiltParentUpdateProbeArgs {
        root: &root,
        config: &test_config(),
        local_binpkg: &local,
        getbinpkg: false,
        entries: &merged,
        with_bdeps: false,
        excluded: &[],
        masked: &HashMap::new(),
        installed: &InstalledReachability::new(&root),
        live: &HashSet::new(),
        walked: &HashSet::new(),
        gate: crate::test_gate(&repos),
    });
    assert!(
        replace.is_empty() && masks.is_empty(),
        "a merged child is left alone"
    );

    // An excluded installed child refuses the probe.
    let excluded = ["dev-libs/mbabilib".to_string()];
    let (replace, masks) = built_parent_update_probe(BuiltParentUpdateProbeArgs {
        root: &root,
        config: &test_config(),
        local_binpkg: &local,
        getbinpkg: false,
        entries: &entries,
        with_bdeps: false,
        excluded: &excluded,
        masked: &HashMap::new(),
        installed: &InstalledReachability::new(&root),
        live: &HashSet::new(),
        walked: &HashSet::new(),
        gate: crate::test_gate(&repos),
    });
    assert!(
        replace.is_empty() && masks.is_empty(),
        "an excluded child refuses the probe"
    );
}

#[test]
fn built_parent_update_probe_ignores_a_tree_update_the_search_has_masked() {
    // Portage: `_select_package` honours `runtime_pkg_mask`, so a masked
    // mbabilib-2.0 is no update and the binary stays.
    let root = mbabilib_vdb("0/1");
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let local = BinaryIndex::from_pkgdir(&fixtures_root().join("pkgdir"));
    let entries = [mbabicons_binary()];
    let masked = HashMap::from([(
        ("dev-libs".to_string(), "mbabilib".to_string()),
        vec![MaskEntry {
            neg: "!=dev-libs/mbabilib-2.0".to_string(),
            reason: MaskReason::SlotConflict { parents: vec![] },
        }],
    )]);
    let (replace, masks) = built_parent_update_probe(BuiltParentUpdateProbeArgs {
        root: &root,
        config: &test_config(),
        local_binpkg: &local,
        getbinpkg: false,
        entries: &entries,
        with_bdeps: false,
        excluded: &[],
        masked: &masked,
        installed: &InstalledReachability::new(&root),
        live: &HashSet::new(),
        walked: &HashSet::new(),
        gate: crate::test_gate(&repos),
    });
    assert!(
        replace.is_empty() && masks.is_empty(),
        "a masked tree update does not mask the binary"
    );
}

#[test]
fn built_parent_update_probe_leaves_a_child_another_installed_consumer_restricts() {
    // Portage: `_slot_operator_update_probe` asks `_slot_operator_check_reverse_dependencies`
    // whether the new child still satisfies the child's other graph parents; an
    // installed `<dev-libs/mbabilib-2.0:=` refuses mbabilib-2.0, so nothing is masked.
    let root = mbabilib_vdb("0/1");
    let d = root.join("var/db/pkg/dev-libs/mbabirestrict-1.0");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(d.join("SLOT"), "0\n").unwrap();
    fs::write(d.join("RDEPEND"), "<dev-libs/mbabilib-2.0:0/1=\n").unwrap();
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let local = BinaryIndex::from_pkgdir(&fixtures_root().join("pkgdir"));
    let entries = [mbabicons_binary()];
    let installed = InstalledReachability::new(&root);
    let run = |live: HashSet<(String, String)>, walked: HashSet<(String, String)>| {
        built_parent_update_probe(BuiltParentUpdateProbeArgs {
            root: &root,
            config: &test_config(),
            local_binpkg: &local,
            getbinpkg: false,
            entries: &entries,
            with_bdeps: false,
            excluded: &[],
            masked: &HashMap::new(),
            installed: &installed,
            live: &live,
            walked: &walked,
            gate: crate::test_gate(&repos),
        })
    };
    let restrictor = ("dev-libs".to_string(), "mbabirestrict".to_string());
    let (replace, masks) = run(HashSet::from([restrictor.clone()]), HashSet::new());
    assert!(
        replace.is_empty() && masks.is_empty(),
        "a live consumer restricting the child refuses the update"
    );
    let (replace, masks) = run(HashSet::new(), HashSet::new());
    assert!(
        !replace.is_empty() && !masks.is_empty(),
        "control: outside the graph the consumer does not count"
    );
    let (replace, masks) = run(
        HashSet::from([restrictor.clone()]),
        HashSet::from([restrictor]),
    );
    assert!(
        !replace.is_empty() && !masks.is_empty(),
        "a consumer the request's walk reaches has an edge to the child and is exempt"
    );
}

/// A restricting consumer whose atom sits in some but not all arms of a `||`
/// group can choose another arm, so it does not refuse the update.
/// Portage: depgraph.py, _atom_has_any_of_alternative
#[test]
fn built_parent_update_probe_keeps_a_consumer_with_an_or_alternative() {
    let root = mbabilib_vdb("0/1");
    let d = root.join("var/db/pkg/dev-libs/mbabior-1.0");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(d.join("SLOT"), "0\n").unwrap();
    fs::write(
        d.join("RDEPEND"),
        "|| ( dev-libs/mbabilicompat:3 <dev-libs/mbabilib-2.0 )\n",
    )
    .unwrap();
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let local = BinaryIndex::from_pkgdir(&fixtures_root().join("pkgdir"));
    let entries = [mbabicons_binary()];
    let installed = InstalledReachability::new(&root);
    let consumer = ("dev-libs".to_string(), "mbabior".to_string());
    let (replace, masks) = built_parent_update_probe(BuiltParentUpdateProbeArgs {
        root: &root,
        config: &test_config(),
        local_binpkg: &local,
        getbinpkg: false,
        entries: &entries,
        with_bdeps: false,
        excluded: &[],
        masked: &HashMap::new(),
        installed: &installed,
        live: &HashSet::from([consumer.clone()]),
        walked: &HashSet::new(),
        gate: crate::test_gate(&repos),
    });
    assert!(
        !replace.is_empty() && !masks.is_empty(),
        "the alternative arm does not veto the update"
    );
    // Control: the atom in every arm has no alternative, so the veto stays.
    let root2 = mbabilib_vdb("0/1");
    let d2 = root2.join("var/db/pkg/dev-libs/mbabior-1.0");
    fs::create_dir_all(&d2).unwrap();
    fs::write(d2.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(d2.join("SLOT"), "0\n").unwrap();
    fs::write(
        d2.join("RDEPEND"),
        "|| ( <dev-libs/mbabilib-2.0 <dev-libs/mbabilib-2.0 )\n",
    )
    .unwrap();
    let installed = InstalledReachability::new(&root2);
    let (replace, masks) = built_parent_update_probe(BuiltParentUpdateProbeArgs {
        root: &root2,
        config: &test_config(),
        local_binpkg: &local,
        getbinpkg: false,
        entries: &entries,
        with_bdeps: false,
        excluded: &[],
        masked: &HashMap::new(),
        installed: &installed,
        live: &HashSet::from([consumer]),
        walked: &HashSet::new(),
        gate: crate::test_gate(&repos),
    });
    assert!(
        replace.is_empty() && masks.is_empty(),
        "an atom in every arm still refuses the update"
    );
    // Portage compares the relaxed `:=` atom with the group text exactly, so
    // a recorded built `:0/1=` arm is no alternative and the veto stays.
    let root3 = mbabilib_vdb("0/1");
    let d3 = root3.join("var/db/pkg/dev-libs/mbabior-1.0");
    fs::create_dir_all(&d3).unwrap();
    fs::write(d3.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(d3.join("SLOT"), "0\n").unwrap();
    fs::write(
        d3.join("RDEPEND"),
        "|| ( dev-libs/mbabilicompat:3 <dev-libs/mbabilib-2.0:0/1= )\n",
    )
    .unwrap();
    let installed = InstalledReachability::new(&root3);
    let (replace, masks) = built_parent_update_probe(BuiltParentUpdateProbeArgs {
        root: &root3,
        config: &test_config(),
        local_binpkg: &local,
        getbinpkg: false,
        entries: &entries,
        with_bdeps: false,
        excluded: &[],
        masked: &HashMap::new(),
        installed: &installed,
        live: &HashSet::from([("dev-libs".to_string(), "mbabior".to_string())]),
        walked: &HashSet::new(),
        gate: crate::test_gate(&repos),
    });
    assert!(
        replace.is_empty() && masks.is_empty(),
        "a built arm is spelled differently from the relaxed atom, so it vetoes"
    );
}

#[test]
fn built_parent_update_probe_counts_a_restricting_consumer_the_walk_never_reaches_despite_its_upgrade()
 {
    // Portage: `_slot_operator_check_reverse_dependencies` excuses a parent that
    // has an upgrade available only when `_too_deep(parent.depth)` is false; a
    // `@world` member the request does not reach has an unreachable depth, so
    // its `<dev-libs/mbabilib-2.0` atom still refuses mbabilib-2.0.
    let root = mbabilib_vdb("0/1");
    // `dev-libs/abk0a` has a tree ebuild above the installed 0.1.
    let d = root.join("var/db/pkg/dev-libs/abk0a-0.1");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(d.join("SLOT"), "0\n").unwrap();
    fs::write(d.join("RDEPEND"), "<dev-libs/mbabilib-2.0:0/1=\n").unwrap();
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let local = BinaryIndex::from_pkgdir(&fixtures_root().join("pkgdir"));
    let entries = [mbabicons_binary()];
    let installed = InstalledReachability::new(&root);
    let consumer = ("dev-libs".to_string(), "abk0a".to_string());
    let (replace, masks) = built_parent_update_probe(BuiltParentUpdateProbeArgs {
        root: &root,
        config: &test_config(),
        local_binpkg: &local,
        getbinpkg: false,
        entries: &entries,
        with_bdeps: false,
        excluded: &[],
        masked: &HashMap::new(),
        installed: &installed,
        live: &HashSet::from([consumer]),
        walked: &HashSet::new(),
        gate: crate::test_gate(&repos),
    });
    assert!(
        replace.is_empty() && masks.is_empty(),
        "an unreached consumer's pending upgrade does not excuse its restriction"
    );
}

/// A merge-bound `dev-libs/mbabilib` entry at `version` in `0/sub`.
fn mbabilib_entry(version: &str, sub: &str, outcome: PretendOutcome) -> GraphEntry {
    GraphEntry {
        outcome,
        slot: Some("0".into()),
        sub_slot: Some(sub.into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "mbabilib", version)
    }
}

#[test]
fn built_parent_update_probe_masks_a_stale_binary_in_a_conflicted_slot() {
    // The binary replaces an installed mbabicons and pulled the old
    // mbabilib-1.0 back, while another parent pulled mbabilib-2.0 into the
    // same slot. The instance the stale binary pulled matches its own atom;
    // the slot is still in conflict, so the binary is masked.
    // Portage: depgraph.py, _slot_conflict_backtrack_abi (any built parent)
    let root = mbabilib_vdb("0/1");
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let local = BinaryIndex::from_pkgdir(&fixtures_root().join("pkgdir"));
    let parent = GraphEntry {
        outcome: PretendOutcome::Reinstall {
            version: "1.0".into(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        },
        ..mbabicons_binary()
    };
    let old = mbabilib_entry(
        "1.0",
        "1",
        PretendOutcome::Reinstall {
            version: "1.0".into(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        },
    );
    let new = mbabilib_entry(
        "2.0",
        "2",
        PretendOutcome::New {
            version: "2.0".into(),
        },
    );
    let installed = InstalledReachability::new(&root);
    let run = |entries: &[GraphEntry]| {
        built_parent_update_probe(BuiltParentUpdateProbeArgs {
            root: &root,
            config: &test_config(),
            local_binpkg: &local,
            getbinpkg: false,
            entries,
            with_bdeps: false,
            excluded: &[],
            masked: &HashMap::new(),
            installed: &installed,
            live: &HashSet::new(),
            walked: &HashSet::new(),
            gate: crate::test_gate(&repos),
        })
    };
    for entries in [
        vec![parent.clone(), old.clone(), new.clone()],
        vec![parent.clone(), new.clone(), old.clone()],
    ] {
        let (_, masks) = run(&entries);
        assert_eq!(
            masks,
            BTreeSet::from([(
                "dev-libs".to_string(),
                "mbabicons".to_string(),
                "1.0".to_string(),
                None
            )]),
            "the stale binary is masked whatever the entry order"
        );
    }
    // Control: only the instance the binary bound is in the plan.
    let (replace, masks) = run(&[parent, old]);
    assert!(
        replace.is_empty() && masks.is_empty(),
        "a slot with only the bound instance leaves the binary alone"
    );
}
