use super::*;

/// The conflict-fired probe rebuilds the installed `:=` parent instead of
/// reporting, with one guard arm per gate.
#[test]
fn slot_conflict_abi_probe_rebuilds_the_built_parent() {
    let (base, repos) = abi_probe_harness(true);
    let cons_cpv = "app-misc/abicons-1:0/0::testrepo";
    let force_cpv = "app-misc/abiforce-1:0/0::testrepo";
    let record = abi_conflict_record(
        vec![
            (force_cpv, ">=app-misc/abiprov-2"),
            (cons_cpv, "app-misc/abiprov:="),
        ],
        vec![(cons_cpv, "app-misc/abiprov:0/1=")],
    );
    let installed_consumer = PretendOutcome::AlreadyInstalled {
        version: "1".to_string(),
    };
    let probe = |entries: &[GraphEntry],
                 conflicts: &[SlotConflict],
                 already: &BTreeSet<(String, String)>,
                 excluded: &[String]|
     -> BTreeSet<(String, String)> {
        let walked: HashSet<(String, String)> = entries
            .iter()
            .map(|e| (e.category.clone(), e.package.clone()))
            .collect();
        let mut in_graph: HashSet<(String, String)> = HashSet::new();
        for e in entries {
            if !matches!(
                e.outcome,
                PretendOutcome::AlreadyInstalled { .. }
                    | PretendOutcome::NoVisibleCandidate
                    | PretendOutcome::Uninstall { .. }
            ) {
                in_graph.insert((e.category.clone(), e.package.clone()));
            }
        }
        let empty_reach: HashSet<(String, String)> = HashSet::new();
        let parents = collect_probe_parents(CollectProbeParentsArgs {
            effective: None,
            root: &base,
            entries,
            reachable: &empty_reach,
            walked: &walked,
            in_graph: &in_graph,
            already,
            with_bdeps: true,
            excluded,
        });
        slot_conflict_abi_probe(SlotConflictAbiProbeArgs {
            root: &base,
            entries,
            conflicts,
            already,
            undone: &BTreeSet::new(),
            with_bdeps: true,
            walked: &walked,
            excluded,
            probe_parents: &parents,
            config: &test_config(),
            gate: crate::test_gate(&repos),
            update: true,
        })
    };
    let abicons = ("app-misc".to_string(), "abicons".to_string());
    let entries = abi_probe_entries(installed_consumer.clone());
    assert_eq!(
        probe(
            &entries,
            std::slice::from_ref(&record),
            &BTreeSet::new(),
            &[]
        ),
        BTreeSet::from([abicons.clone()])
    );
    let merging = abi_probe_entries(PretendOutcome::New {
        version: "1".to_string(),
    });
    assert!(
        probe(
            &merging,
            std::slice::from_ref(&record),
            &BTreeSet::new(),
            &[]
        )
        .is_empty(),
        "a merging parent needs no reinstall"
    );
    // Already scheduled: no growth.
    assert!(
        probe(
            &entries,
            std::slice::from_ref(&record),
            &BTreeSet::from([abicons.clone()]),
            &[],
        )
        .is_empty(),
        "an in-flight rebuild is not scheduled twice"
    );
    // Excluded parent is never force-rebuilt (Portage's `excluded_pkgs` skip).
    assert!(
        probe(
            &entries,
            std::slice::from_ref(&record),
            &BTreeSet::new(),
            &["app-misc/abicons".to_string()]
        )
        .is_empty(),
        "an excluded parent is never force-rebuilt"
    );
    // Plain version pin is a conflict, not a rebuild (Portage's `slot_operator_built` gate).
    let plain = abi_conflict_record(
        vec![(force_cpv, ">=app-misc/abiprov-2")],
        vec![(cons_cpv, "=app-misc/abiprov-1")],
    );
    assert!(
        probe(&entries, &[plain], &BTreeSet::new(), &[]).is_empty(),
        "a non-slot-operator pin reports instead of rebuilding"
    );
    // `(Argument)` parent is not a package; Portage skips it.
    let arg_only = abi_conflict_record(vec![], vec![("", "app-misc/abiprov:0/1=")]);
    assert!(
        probe(&entries, &[arg_only], &BTreeSet::new(), &[]).is_empty(),
        "a top-level atom schedules no rebuild"
    );
    // Same sub-slot on both instances: no ABI shift.
    let mut same_sub = record.clone();
    same_sub.instances[1].sub_slot = "2".to_string();
    same_sub.instances[1].parents = vec![SlotConflictParent {
        parent_cpv: cons_cpv.to_string(),
        atom: "app-misc/abiprov:0/9=".to_string(),
        use_display: Vec::new(),
        installed: false,
    }];
    assert!(
        probe(&entries, &[same_sub], &BTreeSet::new(), &[]).is_empty(),
        "identical sub-slots are not an ABI update"
    );
    // Downgrade direction: never the update target.
    let mut older_other = record.clone();
    older_other.instances[0].version = "0".to_string();
    assert!(
        probe(&entries, &[older_other], &BTreeSet::new(), &[]).is_empty(),
        "an older other-instance is never the update target"
    );
    // No same-version ebuild: a forced reinstall would dead-end.
    let (bare_base, bare_repos) = abi_probe_harness(false);
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let mut in_graph: HashSet<(String, String)> = HashSet::new();
    for e in &entries {
        if !matches!(e.outcome, PretendOutcome::AlreadyInstalled { .. }) {
            in_graph.insert((e.category.clone(), e.package.clone()));
        }
    }
    let bare_parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &bare_base,
        entries: &entries,
        reachable: &HashSet::new(),
        walked: &walked,
        in_graph: &in_graph,
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    assert!(
        slot_conflict_abi_probe(SlotConflictAbiProbeArgs {
            root: &bare_base,
            entries: &entries,
            conflicts: std::slice::from_ref(&record),
            already: &BTreeSet::new(),
            undone: &BTreeSet::new(),
            with_bdeps: true,
            walked: &walked,
            excluded: &[],
            probe_parents: &bare_parents,
            config: &test_config(),
            gate: crate::test_gate(&bare_repos),
            update: true,
        })
        .is_empty(),
        "without a visible replacement the probe does nothing"
    );
    // Veto: another installed parent rejects the candidate.
    let veto_dir = base.join("var/db/pkg/app-misc").join("abiveto-1");
    fs::create_dir_all(&veto_dir).unwrap();
    fs::write(veto_dir.join("CATEGORY"), "app-misc\n").unwrap();
    fs::write(veto_dir.join("SLOT"), "0\n").unwrap();
    fs::write(veto_dir.join("repository"), "testrepo\n").unwrap();
    fs::write(veto_dir.join("RDEPEND"), "<app-misc/abiprov-2\n").unwrap();
    let mut vetoed = entries.clone();
    vetoed.push(GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1".to_string(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("app-misc", "abiveto", "1")
    });
    assert!(
        probe(
            &vetoed,
            std::slice::from_ref(&record),
            &BTreeSet::new(),
            &[]
        )
        .is_empty(),
        "a vetoed candidate refuses the whole replacement"
    );
    // Portage evaluates the `:=` against the replacement's USE, so an off-flag
    // conditional refuses where a flat token match would accept.
    {
        use md5::Digest as _;
        let (cond_base, cond_repos) = abi_probe_harness(true);
        let body = "EAPI=8\nDESCRIPTION=\"214 abi\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nIUSE=\"cflag\"\nRDEPEND=\"cflag? ( app-misc/abiprov:= )\"\n";
        let dir = cond_base.join("repo/app-misc/abicons");
        fs::write(dir.join("abicons-1.ebuild"), body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        fs::write(
            cond_base.join("repo/metadata/md5-cache/app-misc/abicons-1"),
            format!(
                "DEFINED_PHASES=-\nDESCRIPTION=214 abi\nEAPI=8\nIUSE=cflag\nKEYWORDS=amd64\nRDEPEND=cflag? ( app-misc/abiprov:= )\nSLOT=0\n_md5_={md5}\n"
            ),
        )
        .unwrap();
        let cond_entries = abi_probe_entries(installed_consumer.clone());
        let walked: HashSet<(String, String)> = cond_entries
            .iter()
            .map(|e| (e.category.clone(), e.package.clone()))
            .collect();
        let parents = collect_probe_parents(CollectProbeParentsArgs {
            effective: None,
            root: &cond_base,
            entries: &cond_entries,
            reachable: &HashSet::new(),
            walked: &walked,
            in_graph: &HashSet::new(),
            already: &BTreeSet::new(),
            with_bdeps: true,
            excluded: &[],
        });
        assert!(
            slot_conflict_abi_probe(SlotConflictAbiProbeArgs {
                root: &cond_base,
                entries: &cond_entries,
                conflicts: std::slice::from_ref(&record),
                already: &BTreeSet::new(),
                undone: &BTreeSet::new(),
                with_bdeps: true,
                walked: &walked,
                excluded: &[],
                probe_parents: &parents,
                config: &test_config(),
                gate: crate::test_gate(&cond_repos),
                update: true,
            })
            .is_empty(),
            "a conditional `:=` whose flag is off is not selected"
        );
        let _ = fs::remove_dir_all(&cond_base);
    }
    let _ = fs::remove_dir_all(&base);
    let _ = fs::remove_dir_all(&bare_base);
}

/// Settle-time display continuity: a `slot_operator_rebuild` reinstall re-derives
/// its pair from the built atom and the merged provider, so the block renders
/// even though the firing pass restarted.
#[test]
fn slot_conflict_abi_display_pairs_follow_the_rebuild() {
    let (base, _repos) = abi_probe_harness(true);
    let reinstall = |slot_operator_rebuild: bool| GraphEntry {
        outcome: PretendOutcome::Reinstall {
            version: "1".to_string(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild,
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("app-misc", "abicons", "1")
    };
    let provider = GraphEntry {
        outcome: PretendOutcome::New {
            version: "2".to_string(),
        },
        slot: Some("0".into()),
        sub_slot: Some("2".into()),
        // Only a child of the replacement pairs (Portage).
        required_by: vec![("app-misc".to_string(), "abicons".to_string())],
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("app-misc", "abiprov", "2")
    };
    let set: BTreeSet<(String, String)> =
        BTreeSet::from([("app-misc".to_string(), "abicons".to_string())]);
    // Rebuilt consumer re-derives its pair.
    assert_eq!(
        slot_conflict_abi_display_pairs(&base, &[reinstall(true), provider.clone()], &set, true),
        vec![(
            "app-misc/abiprov-2".to_string(),
            "app-misc/abicons-1".to_string()
        )]
    );
    // Provider no longer pulled (USE conditional now off): no pair.
    let unpulled = GraphEntry {
        required_by: Vec::new(),
        ..provider.clone()
    };
    assert!(
        slot_conflict_abi_display_pairs(&base, &[reinstall(true), unpulled], &set, true).is_empty(),
        "a provider the rebuilt consumer no longer pulls is not paired"
    );
    // Not a slot-operator rebuild: no pair.
    assert!(
        slot_conflict_abi_display_pairs(&base, &[reinstall(false), provider.clone()], &set, true)
            .is_empty(),
        "an ordinary reinstall renders no ABI pair"
    );
    // Consumer not in the replace set: no pair.
    assert!(
        slot_conflict_abi_display_pairs(
            &base,
            &[reinstall(true), provider.clone()],
            &BTreeSet::new(),
            true
        )
        .is_empty(),
        "only replace-set rebuilds explain themselves"
    );
    // Provider at the bound sub-slot: no shift, no pair.
    let same_sub = GraphEntry {
        sub_slot: Some("1".into()),
        ..provider.clone()
    };
    assert!(
        slot_conflict_abi_display_pairs(&base, &[reinstall(true), same_sub], &set, true).is_empty(),
        "an unshifted provider is not an ABI cause"
    );
    let _ = fs::remove_dir_all(&base);
}

/// A live `|| (=prov-2 =prov-1) prov:=` consumer accepts the 5.44
/// child through the `:=` arm. Portage's `_slot_operator_update_probe` needs
/// only one `||` arm to match; `replacement_accepts` reads the selected arm, but
/// `slot_conflict_abi_probe` flattens every
/// member and requires all of them, so the parent is never filed and the
/// provider misses the replace set (the cell's exit-1 residual conflict).
/// Portage: depgraph.py, _slot_operator_update_probe
#[test]
fn slot_conflict_abi_probe_accepts_an_or_group_arm_for_the_new_child() {
    use md5::Digest as _;
    let (base, repos) = abi_probe_harness(true);
    // The installed consumer's live ebuild: the `||` arm excluding 5.44 must
    // not veto the `:=` arm.
    let body = "EAPI=8\nDESCRIPTION=\"601 or arm\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"|| ( =app-misc/abiprov-2 =app-misc/abiprov-1 ) app-misc/abiprov:=\"\n";
    let dir = base.join("repo/app-misc/abicons");
    fs::write(dir.join("abicons-1.ebuild"), body).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    fs::write(
        base.join("repo/metadata/md5-cache/app-misc/abicons-1"),
        format!(
            "DEFINED_PHASES=-\nDESCRIPTION=601 or arm\nEAPI=8\nKEYWORDS=amd64\nRDEPEND=|| ( =app-misc/abiprov-2 =app-misc/abiprov-1 ) app-misc/abiprov:=\nSLOT=0\n_md5_={md5}\n"
        ),
    )
    .unwrap();
    let cons_cpv = "app-misc/abicons-1:0/0::testrepo";
    let record = abi_conflict_record(
        vec![("app-misc/abiforce-1:0/0::testrepo", ">=app-misc/abiprov-2")],
        vec![(cons_cpv, "app-misc/abiprov:0/1=")],
    );
    let entries = abi_probe_entries(PretendOutcome::AlreadyInstalled {
        version: "1".to_string(),
    });
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &base,
        entries: &entries,
        reachable: &HashSet::new(),
        walked: &walked,
        in_graph: &HashSet::new(),
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    assert_eq!(
        slot_conflict_abi_probe(SlotConflictAbiProbeArgs {
            root: &base,
            entries: &entries,
            conflicts: std::slice::from_ref(&record),
            already: &BTreeSet::new(),
            undone: &BTreeSet::new(),
            with_bdeps: true,
            walked: &walked,
            excluded: &[],
            probe_parents: &parents,
            config: &test_config(),
            gate: crate::test_gate(&repos),
            update: true,
        }),
        BTreeSet::from([("app-misc".to_string(), "abicons".to_string())]),
        "the `:=` arm of the live `||` group accepts the new child"
    );
    let _ = fs::remove_dir_all(&base);
}

/// A recorded `|| (…)` group contributes the arm `dep_zapdeps`
/// selects -- the in-graph member first, then an installed match -- and only
/// that arm's atom. The walk records the atom it resolved
/// (`_add_parent_atom`, `depgraph.py:3787`, from `selected_atoms`,
/// `dep_check.py:928-937`), so the unselected arms are not parent atoms and
/// cannot veto a candidate.
// Portage: dep_check.py, dep_zapdeps; depgraph.py, _add_parent_atom
#[test]
fn collect_probe_parents_chooses_the_selected_or_arm() {
    let (base, _repos) = abi_probe_harness(true);
    let dir = base.join("var/db/pkg/app-misc/abior-1");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("CATEGORY"), "app-misc\n").unwrap();
    fs::write(dir.join("SLOT"), "0\n").unwrap();
    fs::write(dir.join("repository"), "testrepo\n").unwrap();
    fs::write(
        dir.join("RDEPEND"),
        "|| ( =app-misc/abiprov-2 =app-misc/abiprov-1 )\n",
    )
    .unwrap();
    let walked: HashSet<(String, String)> =
        HashSet::from([("app-misc".to_string(), "abior".to_string())]);
    let atoms = |entries: &[GraphEntry]| -> Vec<String> {
        collect_probe_parents(CollectProbeParentsArgs {
            effective: None,
            root: &base,
            entries,
            reachable: &HashSet::new(),
            walked: &walked,
            in_graph: &HashSet::new(),
            already: &BTreeSet::new(),
            with_bdeps: true,
            excluded: &[],
        })
        .get(&("app-misc".to_string(), "abiprov".to_string()))
        .map(|ps| {
            ps.iter()
                .filter(|p| p.parent == ("app-misc".to_string(), "abior".to_string()))
                .map(|p| p.atom.clone())
                .collect()
        })
        .unwrap_or_default()
    };
    // A merge-bound `abiprov-2` in this pass's graph: the in-graph arm wins.
    let merging = vec![GraphEntry {
        outcome: PretendOutcome::New {
            version: "2".to_string(),
        },
        slot: Some("0".into()),
        sub_slot: Some("2".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("app-misc", "abiprov", "2")
    }];
    assert_eq!(
        atoms(&merging),
        vec!["=app-misc/abiprov-2".to_string()],
        "the arm this pass merges is the recorded parent atom"
    );
    // No in-graph arm: the installed instance's arm is chosen.
    assert_eq!(
        atoms(&[]),
        vec!["=app-misc/abiprov-1".to_string()],
        "with no in-graph arm the installed match decides"
    );
    let _ = fs::remove_dir_all(&base);
}

/// An argument atom is a probe parent of its own cp and vetoes candidates its
/// atom does not match.
#[test]
fn argument_probe_parents_veto_a_candidate_the_argument_does_not_match() {
    let mut parents: HashMap<(String, String), Vec<ProbeParent>> = HashMap::new();
    let atoms: HashSet<String> = ["=app-misc/mmprov-1", "!app-misc/blk", "app-misc/mmcons"]
        .iter()
        .map(|a| (*a).to_string())
        .collect();
    add_argument_probe_parents(&mut parents, &atoms);
    let provider = ("app-misc".to_string(), "mmprov".to_string());
    let consumer = ("app-misc".to_string(), "mmcons".to_string());
    assert!(
        !parents.contains_key(&("app-misc".to_string(), "blk".to_string())),
        "a blocker argument is not a parent"
    );
    let scheduled = BTreeSet::new();
    assert!(probe_refused(
        &parents,
        &scheduled,
        &provider,
        "app-misc/mmprov-3:1/2",
        &consumer
    ));
    assert!(!probe_refused(
        &parents,
        &scheduled,
        &provider,
        "app-misc/mmprov-1:0/1",
        &consumer
    ));
}

/// A `||` menu arm the merge does not take
/// stays bound to its kept installed instance instead of vetoing the probe.
/// The installed consumer's live ebuild keeps `|| ( =abiprov-1 ... )` arms
/// that exclude the new child 2 alongside the `:=` that pulls it; the old
/// veto dropped the whole parent because no arm matched 2, so the provider
/// missed the replace set (plain `U`). Portage records only `:=`/soname
/// atoms in `_slot_operator_deps`, so menu pins never join the probe loop;
/// an arm matching the kept installed instance keeps the group satisfied.
#[test]
fn slot_conflict_abi_probe_keeps_an_or_arm_bound_to_the_installed_instance() {
    use md5::Digest as _;
    let (base, repos) = abi_probe_harness(true);
    // The installed consumer's live ebuild: every `||` arm excludes the new
    // child 2, but `=abiprov-1` still matches the kept installed instance.
    let body = "EAPI=8\nDESCRIPTION=\"641 or arm\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"|| ( =app-misc/abiprov-1 =app-misc/abiprov-0 ) app-misc/abiprov:=\"\n";
    let dir = base.join("repo/app-misc/abicons");
    fs::write(dir.join("abicons-1.ebuild"), body).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    fs::write(
        base.join("repo/metadata/md5-cache/app-misc/abicons-1"),
        format!(
            "DEFINED_PHASES=-\nDESCRIPTION=641 or arm\nEAPI=8\nKEYWORDS=amd64\nRDEPEND=|| ( =app-misc/abiprov-1 =app-misc/abiprov-0 ) app-misc/abiprov:=\nSLOT=0\n_md5_={md5}\n"
        ),
    )
    .unwrap();
    let cons_cpv = "app-misc/abicons-1:0/0::testrepo";
    let record = abi_conflict_record(
        vec![("app-misc/abiforce-1:0/0::testrepo", ">=app-misc/abiprov-2")],
        vec![(cons_cpv, "app-misc/abiprov:0/1=")],
    );
    let entries = abi_probe_entries(PretendOutcome::AlreadyInstalled {
        version: "1".to_string(),
    });
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &base,
        entries: &entries,
        reachable: &HashSet::new(),
        walked: &walked,
        in_graph: &HashSet::new(),
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    assert_eq!(
        slot_conflict_abi_probe(SlotConflictAbiProbeArgs {
            root: &base,
            entries: &entries,
            conflicts: std::slice::from_ref(&record),
            already: &BTreeSet::new(),
            undone: &BTreeSet::new(),
            with_bdeps: true,
            walked: &walked,
            excluded: &[],
            probe_parents: &parents,
            config: &test_config(),
            gate: crate::test_gate(&repos),
            update: true,
        }),
        BTreeSet::from([("app-misc".to_string(), "abicons".to_string())]),
        "the installed arm keeps its `||` group satisfied, so `:=` still files the parent"
    );
    let _ = fs::remove_dir_all(&base);
}

/// A filed child a merging upgrade subsumes is display-only.
/// The probe files the installed child alongside the parent (Portage
/// `_slot_operator_update_backtrack`), but when this pass merges a strictly
/// newer version of the same `(cp, slot)` the fresh merge already carries
/// the new ABI: seeding the child would ghost a same-version reinstall node
/// beside the upgrade that Portage never builds (its restart re-walks with
/// one provider node), costing a spurious mask restart. The child still
/// lands in the display mirror, so the upgrade row keeps its `r` tag.
#[test]
fn slot_conflict_abi_probe_subsumed_child_is_display_only() {
    let (base, repos) = abi_probe_harness(true);
    let cons_cpv = "app-misc/abicons-1:0/0::testrepo";
    let mut record = abi_conflict_record(
        vec![("app-misc/abiforce-1:0/0::testrepo", ">=app-misc/abiprov-2")],
        vec![(cons_cpv, "app-misc/abiprov:0/1=")],
    );
    // The matched instance is installed: the probe files the child too.
    record.instances[1].installed = true;
    let entries = abi_probe_entries(PretendOutcome::AlreadyInstalled {
        version: "1".to_string(),
    });
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &base,
        entries: &entries,
        reachable: &HashSet::new(),
        walked: &walked,
        in_graph: &HashSet::new(),
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    // abiprov-2 merges new beside installed abiprov-1: the child is subsumed.
    let fresh = slot_conflict_abi_probe_full(SlotConflictAbiProbeArgs {
        root: &base,
        entries: &entries,
        conflicts: std::slice::from_ref(&record),
        already: &BTreeSet::new(),
        undone: &BTreeSet::new(),
        with_bdeps: true,
        walked: &walked,
        excluded: &[],
        probe_parents: &parents,
        config: &test_config(),
        gate: crate::test_gate(&repos),
        update: true,
    });
    assert_eq!(
        fresh.parents,
        BTreeSet::from([("app-misc".to_string(), "abicons".to_string())]),
        "the parent still files the seed set: {:?}",
        fresh.parents
    );
    assert!(
        fresh.children.is_empty(),
        "the subsumed child files no seed: {:?}",
        fresh.children
    );
    assert_eq!(
        fresh.display_only,
        BTreeSet::from([("app-misc".to_string(), "abiprov".to_string())]),
        "the subsumed child still tags the upgrade row: {:?}",
        fresh.display_only
    );
    let _ = fs::remove_dir_all(&base);
}

/// Control: without a merging upgrade the filed child stays in
/// the seed set (the keep-both outcome).
#[test]
fn slot_conflict_abi_probe_kept_child_files_the_seed_set() {
    let (base, repos) = abi_probe_harness(true);
    let cons_cpv = "app-misc/abicons-1:0/0::testrepo";
    let mut record = abi_conflict_record(
        vec![("app-misc/abiforce-1:0/0::testrepo", ">=app-misc/abiprov-2")],
        vec![(cons_cpv, "app-misc/abiprov:0/1=")],
    );
    record.instances[1].installed = true;
    let mut entries = abi_probe_entries(PretendOutcome::AlreadyInstalled {
        version: "1".to_string(),
    });
    // No merge-bound newer version: abiprov-2 stays installed-bound.
    entries[0].outcome = PretendOutcome::AlreadyInstalled {
        version: "2".to_string(),
    };
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &base,
        entries: &entries,
        reachable: &HashSet::new(),
        walked: &walked,
        in_graph: &HashSet::new(),
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    let fresh = slot_conflict_abi_probe_full(SlotConflictAbiProbeArgs {
        root: &base,
        entries: &entries,
        conflicts: std::slice::from_ref(&record),
        already: &BTreeSet::new(),
        undone: &BTreeSet::new(),
        with_bdeps: true,
        walked: &walked,
        excluded: &[],
        probe_parents: &parents,
        config: &test_config(),
        gate: crate::test_gate(&repos),
        update: true,
    });
    assert_eq!(
        fresh.parents,
        BTreeSet::from([("app-misc".to_string(), "abicons".to_string())]),
        "the parent files the seed set: {:?}",
        fresh.parents
    );
    assert_eq!(
        fresh.children,
        BTreeSet::from([("app-misc".to_string(), "abiprov".to_string())]),
        "the kept child files the seed set: {:?}",
        fresh.children
    );
    assert!(
        fresh.display_only.is_empty(),
        "nothing is display-only without an upgrade: {:?}",
        fresh.display_only
    );
    let _ = fs::remove_dir_all(&base);
}

/// Only a *selected* `||` arm can accept the candidate child
/// through the replacement's live atoms. Portage intersects the candidate
/// sets of the replacement parent's selected atoms (`atom_not_selected`,
/// `all_candidate_pkgs`, `depgraph.py:2747-2790`); an unselected arm that
/// tree-matches the candidate does not make the probe accept it. The live
/// `|| ( =abiprov-1 =abiprov-2 )` group (no plain `:=` leg) is bound by the
/// first graph-matching arm `=abiprov-1`, which rejects 2 while the
/// unselected `=abiprov-2` accepts it -- so without `--update` (no
/// installed-arm fallback) the probe files nothing. With `--update` the
/// installed arm still keeps the group satisfied and the parent is filed.
#[test]
fn slot_conflict_abi_probe_ignores_an_unselected_or_arm_for_the_new_child() {
    use md5::Digest as _;
    let (base, repos) = abi_probe_harness(true);
    let body = "EAPI=8\nDESCRIPTION=\"642 or arm\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"|| ( =app-misc/abiprov-1 =app-misc/abiprov-2 )\"\n";
    let dir = base.join("repo/app-misc/abicons");
    fs::write(dir.join("abicons-1.ebuild"), body).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    fs::write(
        base.join("repo/metadata/md5-cache/app-misc/abicons-1"),
        format!(
            "DEFINED_PHASES=-\nDESCRIPTION=642 or arm\nEAPI=8\nKEYWORDS=amd64\nRDEPEND=|| ( =app-misc/abiprov-1 =app-misc/abiprov-2 )\nSLOT=0\n_md5_={md5}\n"
        ),
    )
    .unwrap();
    let cons_cpv = "app-misc/abicons-1:0/0::testrepo";
    let record = abi_conflict_record(
        vec![("app-misc/abiforce-1:0/0::testrepo", ">=app-misc/abiprov-2")],
        vec![(cons_cpv, "app-misc/abiprov:0/1=")],
    );
    let entries = abi_probe_entries(PretendOutcome::AlreadyInstalled {
        version: "1".to_string(),
    });
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &base,
        entries: &entries,
        reachable: &HashSet::new(),
        walked: &walked,
        in_graph: &HashSet::new(),
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    let probe = |update: bool| {
        slot_conflict_abi_probe(SlotConflictAbiProbeArgs {
            root: &base,
            entries: &entries,
            conflicts: std::slice::from_ref(&record),
            already: &BTreeSet::new(),
            undone: &BTreeSet::new(),
            with_bdeps: true,
            walked: &walked,
            excluded: &[],
            probe_parents: &parents,
            config: &test_config(),
            gate: crate::test_gate(&repos),
            update,
        })
    };
    assert!(
        probe(false).is_empty(),
        "an unselected arm accepting the new child files nothing without --update"
    );
    assert_eq!(
        probe(true),
        BTreeSet::from([("app-misc".to_string(), "abicons".to_string())]),
        "with --update the installed arm keeps the group satisfied (#641)"
    );
    let _ = fs::remove_dir_all(&base);
}

/// Whether an atom sits in some but not all arms of a `||` group: only then
/// can the parent choose another arm.
/// Portage: depgraph.py, _atom_has_any_of_alternative
#[test]
fn atom_has_any_of_alternative_requires_some_but_not_all_arms() {
    let use_flags = HashSet::new();
    let group = vec!["|| ( dev-libs/openssl-compat:3 dev-libs/openssl:0/3 )".to_string()];
    assert!(atom_has_any_of_alternative(
        &group,
        &use_flags,
        "dev-libs/openssl:0/3"
    ));
    assert!(!atom_has_any_of_alternative(
        &group,
        &use_flags,
        "dev-libs/other"
    ));
    let every_arm =
        vec!["|| ( dev-libs/openssl:0/3 ( dev-libs/openssl:0/3 dev-libs/other ) )".to_string()];
    assert!(!atom_has_any_of_alternative(
        &every_arm,
        &use_flags,
        "dev-libs/openssl:0/3"
    ));
    let plain = vec!["dev-libs/openssl:0/3".to_string()];
    assert!(!atom_has_any_of_alternative(
        &plain,
        &use_flags,
        "dev-libs/openssl:0/3"
    ));
    let nested = vec![
        "|| ( ( dev-libs/other dev-libs/openssl:0/3 ) dev-libs/openssl-compat:3 )".to_string(),
    ];
    assert!(atom_has_any_of_alternative(
        &nested,
        &use_flags,
        "dev-libs/openssl:0/3"
    ));
    // The atom must be spelled exactly as in the group: a relaxed `:=` does
    // not match a recorded built `:0/3=` arm, so that veto stays.
    let built = vec!["|| ( dev-libs/openssl-compat:3 dev-libs/openssl:0/3= )".to_string()];
    assert!(!atom_has_any_of_alternative(
        &built,
        &use_flags,
        "dev-libs/openssl:="
    ));
    assert!(atom_has_any_of_alternative(
        &built,
        &use_flags,
        "dev-libs/openssl:0/3="
    ));
}

/// A parent atom with a `||` alternative does not veto the fresh candidate.
/// Portage: depgraph.py, _slot_operator_check_reverse_dependencies
#[test]
fn probe_refused_skips_an_atom_with_an_or_alternative() {
    let (base, _repos) = abi_probe_harness(true);
    let parent = base.join("var/db/pkg/app-misc/abior-1");
    fs::create_dir_all(&parent).unwrap();
    fs::write(parent.join("CATEGORY"), "app-misc\n").unwrap();
    fs::write(parent.join("SLOT"), "0\n").unwrap();
    fs::write(parent.join("repository"), "testrepo\n").unwrap();
    fs::write(
        parent.join("RDEPEND"),
        "|| ( app-misc/abicompat:3 app-misc/abiprov:0/1 )\n",
    )
    .unwrap();
    let walked: HashSet<(String, String)> =
        HashSet::from([("app-misc".to_string(), "abior".to_string())]);
    let provider = ("app-misc".to_string(), "abiprov".to_string());
    let consumer = ("app-misc".to_string(), "abicons".to_string());
    let parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &base,
        entries: &[],
        reachable: &HashSet::new(),
        walked: &walked,
        in_graph: &HashSet::new(),
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    assert!(
        !probe_refused(
            &parents,
            &BTreeSet::new(),
            &provider,
            "app-misc/abiprov-2:0/2",
            &consumer
        ),
        "the parent can choose app-misc/abicompat:3 instead"
    );
    // Control: atom in every arm leaves no alternative, so the veto stays.
    let (base2, _repos2) = abi_probe_harness(true);
    let every = base2.join("var/db/pkg/app-misc/abior-1");
    fs::create_dir_all(&every).unwrap();
    fs::write(every.join("CATEGORY"), "app-misc\n").unwrap();
    fs::write(every.join("SLOT"), "0\n").unwrap();
    fs::write(every.join("repository"), "testrepo\n").unwrap();
    fs::write(
        every.join("RDEPEND"),
        "|| ( app-misc/abiprov:0/1 app-misc/abiprov:0/1 )\n",
    )
    .unwrap();
    let parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &base2,
        entries: &[],
        reachable: &HashSet::new(),
        walked: &walked,
        in_graph: &HashSet::new(),
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    assert!(probe_refused(
        &parents,
        &BTreeSet::new(),
        &provider,
        "app-misc/abiprov-2:0/2",
        &consumer
    ));
    let _ = fs::remove_dir_all(&base);
    let _ = fs::remove_dir_all(&base2);
}

/// Control: when the *selected* `||` arm accepts the candidate
/// child, the probe files the parent with or without `--update`. The live
/// `|| ( =abiprov-2 =abiprov-1 )` group selects its first graph-matching arm
/// `=abiprov-2`, which tree-matches 2.
#[test]
fn slot_conflict_abi_probe_files_when_the_selected_or_arm_accepts() {
    use md5::Digest as _;
    let (base, repos) = abi_probe_harness(true);
    let body = "EAPI=8\nDESCRIPTION=\"642 selected arm\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"|| ( =app-misc/abiprov-2 =app-misc/abiprov-1 )\"\n";
    let dir = base.join("repo/app-misc/abicons");
    fs::write(dir.join("abicons-1.ebuild"), body).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    fs::write(
        base.join("repo/metadata/md5-cache/app-misc/abicons-1"),
        format!(
            "DEFINED_PHASES=-\nDESCRIPTION=642 selected arm\nEAPI=8\nKEYWORDS=amd64\nRDEPEND=|| ( =app-misc/abiprov-2 =app-misc/abiprov-1 )\nSLOT=0\n_md5_={md5}\n"
        ),
    )
    .unwrap();
    let cons_cpv = "app-misc/abicons-1:0/0::testrepo";
    let record = abi_conflict_record(
        vec![("app-misc/abiforce-1:0/0::testrepo", ">=app-misc/abiprov-2")],
        vec![(cons_cpv, "app-misc/abiprov:0/1=")],
    );
    let entries = abi_probe_entries(PretendOutcome::AlreadyInstalled {
        version: "1".to_string(),
    });
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &base,
        entries: &entries,
        reachable: &HashSet::new(),
        walked: &walked,
        in_graph: &HashSet::new(),
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    let wanted = BTreeSet::from([("app-misc".to_string(), "abicons".to_string())]);
    for update in [false, true] {
        assert_eq!(
            slot_conflict_abi_probe(SlotConflictAbiProbeArgs {
                root: &base,
                entries: &entries,
                conflicts: std::slice::from_ref(&record),
                already: &BTreeSet::new(),
                undone: &BTreeSet::new(),
                with_bdeps: true,
                walked: &walked,
                excluded: &[],
                probe_parents: &parents,
                config: &test_config(),
                gate: crate::test_gate(&repos),
                update,
            }),
            wanted,
            "the selected arm accepting the new child files the parent (update={update})"
        );
    }
    let _ = fs::remove_dir_all(&base);
}

/// A merge-bound binary parent whose recorded `:=` dep rejects the
/// provider instance is masked (no reinstall seed) when its ebuild accepts it.
#[test]
fn slot_conflict_abi_probe_masks_a_stale_binary_parent() {
    let (base, repos) = abi_probe_harness(true);
    let record = abi_conflict_record(
        vec![],
        vec![("app-misc/abiforce-1:0/0::testrepo", "app-misc/abiprov:0/1=")],
    );
    let mut entries = abi_probe_entries(PretendOutcome::New {
        version: "1".to_string(),
    });
    let consumer = entries
        .iter_mut()
        .find(|e| e.category == "app-misc" && e.package == "abiforce")
        .expect("consumer row");
    consumer.source = CandidateSource::Binary;
    let walked: HashSet<(String, String)> = entries
        .iter()
        .map(|e| (e.category.clone(), e.package.clone()))
        .collect();
    let mut in_graph: HashSet<(String, String)> = HashSet::new();
    for e in &entries {
        if !matches!(
            e.outcome,
            PretendOutcome::AlreadyInstalled { .. }
                | PretendOutcome::NoVisibleCandidate
                | PretendOutcome::Uninstall { .. }
        ) {
            in_graph.insert((e.category.clone(), e.package.clone()));
        }
    }
    let empty_reach: HashSet<(String, String)> = HashSet::new();
    let parents = collect_probe_parents(CollectProbeParentsArgs {
        effective: None,
        root: &base,
        entries: &entries,
        reachable: &empty_reach,
        walked: &walked,
        in_graph: &in_graph,
        already: &BTreeSet::new(),
        with_bdeps: true,
        excluded: &[],
    });
    let fresh = slot_conflict_abi_probe_full(SlotConflictAbiProbeArgs {
        root: &base,
        entries: &entries,
        conflicts: std::slice::from_ref(&record),
        already: &BTreeSet::new(),
        undone: &BTreeSet::new(),
        with_bdeps: true,
        walked: &walked,
        excluded: &[],
        probe_parents: &parents,
        config: &test_config(),
        gate: crate::test_gate(&repos),
        update: true,
    });
    assert!(
        fresh.parents.is_empty(),
        "a binary parent is not a reinstall seed"
    );
    assert!(fresh.children.is_empty());
    assert_eq!(
        fresh.binary_masks,
        BTreeSet::from([(
            "app-misc".to_string(),
            "abiforce".to_string(),
            "1".to_string(),
            None
        )]),
        "the stale binary parent is masked"
    );
    // Without a visible rejection-free ebuild the binary is left alone.
    let (bare_base, bare_repos) = abi_probe_harness(false);
    let _ = fs::remove_dir_all(bare_base.join("repo/app-misc/abiforce"));
    let bare = slot_conflict_abi_probe_full(SlotConflictAbiProbeArgs {
        root: &bare_base,
        entries: &entries,
        conflicts: std::slice::from_ref(&record),
        already: &BTreeSet::new(),
        undone: &BTreeSet::new(),
        with_bdeps: true,
        walked: &walked,
        excluded: &[],
        probe_parents: &parents,
        config: &test_config(),
        gate: crate::test_gate(&bare_repos),
        update: true,
    });
    assert!(
        bare.binary_masks.is_empty(),
        "no ebuild replacement leaves the binary alone"
    );
    let _ = fs::remove_dir_all(&base);
    let _ = fs::remove_dir_all(&bare_base);
}
