use super::*;
use std::sync::LazyLock;

static NO_CPS: LazyLock<HashSet<(String, String)>> = LazyLock::new(HashSet::new);
static NO_ATOMS: LazyLock<HashSet<String>> = LazyLock::new(HashSet::new);
static NO_SCHEDULED: LazyLock<BTreeSet<(String, String)>> = LazyLock::new(BTreeSet::new);
static TEST_CONFIG: LazyLock<portage_profile::Config> = LazyLock::new(test_config);

/// Scan arguments for the common case: no scope, nothing walked, scheduled or
/// excluded, build-time deps on, no `--update`; a test overrides what it
/// exercises with struct update syntax.
fn scan_args<'a>(
    root: &'a Path,
    entries: &'a [GraphEntry],
    reachable: &'a HashSet<(String, String)>,
    gate: CategoryGate<'a>,
) -> SlotOperatorRebuildScanArgs<'a> {
    SlotOperatorRebuildScanArgs {
        effective: None,
        root,
        entries,
        reachable,
        scope: None,
        walked_installed: &NO_CPS,
        already: &NO_SCHEDULED,
        undone: &NO_SCHEDULED,
        with_bdeps: true,
        usepkg: false,
        update: false,
        top_level_cps: &NO_CPS,
        top_level_atoms: &NO_ATOMS,
        excluded: &[],
        config: &TEST_CONFIG,
        gate,
        empty: false,
        tree_pin_refuses: false,
        dropped: &NO_CPS,
    }
}

/// Under `--update` a provider the pass downgraded is a missed
/// update: the downgrade's `from` slot/sub-slot feeds the scan.
/// Portage: depgraph.py, _slot_operator_update_probe
#[test]
fn slot_operator_rebuild_scan_treats_a_pin_forced_downgrade_as_a_missed_update() {
    let dir = TempDir::new("portage-repo-slotop-303");
    let mk = |name: &str, slot: &str, rdepend: &str| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    // `bar` 2.0 is installed at sub-slot 2; `holder` was built
    // against the older sub-slot 1 and pins it.
    mk("bar-2.0", "0/2", "");
    mk("holder-1.0", "0", "dev-libs/bar:0/1=");
    let bar_downgrade = GraphEntry {
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "bar".into(),
        outcome: PretendOutcome::Downgrade {
            from: "2.0".into(),
            to: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("1".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "bar", "1.0")
    };
    let reach: HashSet<(String, String)> =
        HashSet::from([("dev-libs".to_string(), "holder".to_string())]);
    let scan = |update: bool, top: &HashSet<(String, String)>| {
        slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
            update,
            top_level_cps: top,
            ..scan_args(
                &dir,
                std::slice::from_ref(&bar_downgrade),
                &reach,
                crate::test_gate(&[]),
            )
        })
        .scheduled
    };
    assert_eq!(
        scan(true, &HashSet::new()),
        BTreeSet::from([
            ("dev-libs".to_string(), "bar".to_string()),
            ("dev-libs".to_string(), "holder".to_string())
        ]),
        "the pin-forced downgrade schedules the stale consumer's rebuild"
    );
    assert!(
        scan(false, &HashSet::new()).is_empty(),
        "without --update a downgrade is not a missed update"
    );
    let requested: HashSet<(String, String)> =
        HashSet::from([("dev-libs".to_string(), "bar".to_string())]);
    assert!(
        scan(true, &requested).is_empty(),
        "an explicitly requested downgrade is not a missed update"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A downgrade no installed holder bound to the new sub-slot forced is a real
/// move: the holder bound to the replaced sub-slot is stale against it.
/// Portage: depgraph.py, _slot_operator_trigger_reinstalls
#[test]
fn slot_operator_rebuild_scan_rebuilds_a_holder_of_the_replaced_sub_slot_on_a_downgrade() {
    let dir = TempDir::new("portage-repo-slotop-1088");
    let mk = |name: &str, slot: &str, rdepend: &str| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    // `bar` 2.0 (sub-slot 2) is installed and `holder` is bound to it.
    mk("bar-2.0", "0/2", "");
    mk("holder-1.0", "0", "dev-libs/bar:0/2=");
    let bar_downgrade = GraphEntry {
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "bar".into(),
        outcome: PretendOutcome::Downgrade {
            from: "2.0".into(),
            to: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("1".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "bar", "1.0")
    };
    let reach: HashSet<(String, String)> =
        HashSet::from([("dev-libs".to_string(), "holder".to_string())]);
    let scheduled = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &dir,
            std::slice::from_ref(&bar_downgrade),
            &reach,
            crate::test_gate(&[]),
        )
    })
    .scheduled;
    assert!(
        scheduled.contains(&("dev-libs".to_string(), "holder".to_string())),
        "the holder of the replaced sub-slot is rebuilt: {scheduled:?}"
    );
    let emptytree = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        empty: true,
        ..scan_args(
            &dir,
            std::slice::from_ref(&bar_downgrade),
            &reach,
            crate::test_gate(&[]),
        )
    });
    assert!(
        emptytree.scheduled.is_empty() && emptytree.abi_rebuilds.is_empty(),
        "--emptytree scans no installed consumer"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// One holder bound to the new sub-slot forces the downgrade; a second one
/// bound to the replaced sub-slot is stale against it and is rebuilt too.
/// Portage: depgraph.py, _slot_operator_trigger_reinstalls
#[test]
fn slot_operator_rebuild_scan_rebuilds_the_old_holder_beside_a_pinning_one() {
    let dir = TempDir::new("portage-repo-slotop-1090");
    let mk = |name: &str, slot: &str, rdepend: &str| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    mk("bar-2.0", "0/2", "");
    mk("pin-1.0", "0", "dev-libs/bar:0/1=");
    mk("old-1.0", "0", "dev-libs/bar:0/2=");
    let bar_downgrade = GraphEntry {
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "bar".into(),
        outcome: PretendOutcome::Downgrade {
            from: "2.0".into(),
            to: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("1".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "bar", "1.0")
    };
    let reach: HashSet<(String, String)> = ["pin", "old"]
        .iter()
        .map(|n| ("dev-libs".to_string(), n.to_string()))
        .collect();
    let scheduled = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &dir,
            std::slice::from_ref(&bar_downgrade),
            &reach,
            crate::test_gate(&[]),
        )
    })
    .scheduled;
    assert!(
        scheduled.contains(&("dev-libs".to_string(), "old".to_string())),
        "the holder of the replaced sub-slot is rebuilt: {scheduled:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn slot_operator_rebuild_scan_flags_only_the_stale_bindings() {
    // A throwaway vdb: `foo` (unused here), a `stale` consumer bound
    // `bar:2/2=`, a `fresh` consumer bound `bar:2/9=`, an
    // `otherslot` consumer bound `bar:1/1=`, and a `nonop` consumer
    // with a plain (no `=`) `bar:2` dep.
    let dir = TempDir::new("portage-repo-slotop");
    let mk = |name: &str, slot: &str, rdepend: &str| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    mk("stale-1.0", "0", "dev-libs/bar:2/2=");
    mk("fresh-1.0", "0", "dev-libs/bar:2/9=");
    mk("otherslot-1.0", "0", "dev-libs/bar:1/1=");
    mk("nonop-1.0", "0", "dev-libs/bar:2");

    // `bar` is being upgraded to slot 2 sub-slot 9 this run.
    let bar_upgrade = GraphEntry {
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "bar".into(),
        outcome: PretendOutcome::Upgrade {
            from: "1.0".into(),
            to: "2.0".into(),
        },
        slot: Some("2".into()),
        sub_slot: Some("9".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "bar", "2.0")
    };
    // Every consumer is "reachable" here (the gating is tested
    // separately in `required_set_reachable_cps_*`); empty repos ->
    // the rebuild slot falls back to the vdb `SLOT` (no cascade).
    let reach: HashSet<(String, String)> = ["stale", "fresh", "otherslot", "nonop"]
        .iter()
        .map(|p| ("dev-libs".to_string(), (*p).to_string()))
        .collect();
    let SlotOpRebuildScan {
        scheduled,
        abi_rebuilds: abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        ..scan_args(
            &dir,
            std::slice::from_ref(&bar_upgrade),
            &reach,
            crate::test_gate(&[]),
        )
    });
    assert_eq!(
        scheduled,
        BTreeSet::from([
            ("dev-libs".to_string(), "bar".to_string()),
            ("dev-libs".to_string(), "stale".to_string())
        ]),
        "only the stale :2/2= binding is scheduled for a rebuild"
    );
    assert_eq!(
        abi,
        vec![(
            "dev-libs/bar-2.0".to_string(),
            "dev-libs/stale-1.0".to_string()
        )]
    );

    // Nothing changing `bar` -> no rebuilds.
    let SlotOpRebuildScan {
        scheduled: empty_sched,
        abi_rebuilds: empty_abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        ..scan_args(&dir, &[], &reach, crate::test_gate(&[]))
    });
    assert!(empty_sched.is_empty() && empty_abi.is_empty());

    // Not reachable -> the post-walk vdb scan is suppressed entirely
    // (Portage: no slot-op rebuild for a consumer outside the required
    // sets). The slot-operator-dep probe is not complete-mode gated, but `bar`'s
    // upgrade carries no unbuilt `:=` dep, so nothing fires here.
    let SlotOpRebuildScan {
        scheduled: none_sched,
        abi_rebuilds: none_abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        ..scan_args(
            &dir,
            std::slice::from_ref(&bar_upgrade),
            &HashSet::new(),
            crate::test_gate(&[]),
        )
    });
    assert!(none_sched.is_empty() && none_abi.is_empty());

    // A cp already in `already` stays reported once in the graph as
    // the asked-for rebuild (`abi_rebuilds` survives); a different
    // in-graph cp is still skipped.
    let stale_rebuild = GraphEntry {
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "stale".into(),
        outcome: PretendOutcome::Reinstall {
            version: "1.0".into(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: true,
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "stale", "1.0")
    };
    let already = BTreeSet::from([
        ("dev-libs".to_string(), "bar".to_string()),
        ("dev-libs".to_string(), "stale".to_string()),
    ]);
    let SlotOpRebuildScan {
        scheduled: again,
        abi_rebuilds: again_abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        already: &already,
        ..scan_args(
            &dir,
            &[bar_upgrade.clone(), stale_rebuild],
            &reach,
            crate::test_gate(&[]),
        )
    });
    assert_eq!(again, already, "the set is stable -- no second restart");
    assert_eq!(
        again_abi,
        vec![(
            "dev-libs/bar-2.0".to_string(),
            "dev-libs/stale-1.0".to_string()
        )],
        "the causing-rebuilds pair survives into the settling pass"
    );

    // The `--solver=` bridges must still build the one flagged entry.
    let SlotOperatorRebuilds { entries: out, .. } =
        slot_operator_rebuild_entries(SlotOperatorRebuildEntriesArgs {
            usepkg: false,
            empty: false,
            root: &dir,
            entries: std::slice::from_ref(&bar_upgrade),
            reachable: &reach,
            with_bdeps: true,
            excluded: &[],
            update: false,
            top_level_cps: &HashSet::new(),
            top_level_atoms: &HashSet::new(),
            walked_installed: &HashSet::new(),
            config: &test_config(),
            gate: crate::test_gate(&[]),
        });
    let names: Vec<&str> = out.iter().map(|e| e.package.as_str()).collect();
    assert_eq!(names, vec!["stale"]);
    assert!(matches!(
        out[0].outcome,
        PretendOutcome::Reinstall {
            slot_operator_rebuild: true,
            ..
        }
    ));
    let _ = fs::remove_dir_all(&dir);
}

/// A provider merged into a fresh slot schedules the installed
/// consumers bound to the old slot, even with an empty `reachable`
/// set, as long as they were walked this pass.
/// Portage: depgraph.py, _slot_operator_update_probe (bug 486580)
#[test]
fn slot_operator_rebuild_scan_schedules_consumers_of_a_slot_moving_provider() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let base = TempDir::new("portage-repo-slotop-newslot");
    // vdb: provider `massb-1` in slot 1, consumer `massc-1` bound
    // `massb:1/1=`.
    for (name, slot, rdepend) in [
        ("massb-1", "1", ""),
        ("massc-1", "0", "dev-libs/massb:1/1="),
    ] {
        let d = base.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    // Tree: `massb-2.0` at slot 2/2, plus a `massc-1.0` ebuild (the
    // replacement parent must exist).
    let repo = base.join("repo");
    let write_pkg = |pkg: &str, pv: &str, slot: &str| {
        let dir = repo.join("dev-libs").join(pkg);
        std::fs::create_dir_all(&dir).unwrap();
        let body =
            format!("EAPI=8\nDESCRIPTION=\"211 probe\"\nSLOT=\"{slot}\"\nKEYWORDS=\"amd64\"\n");
        std::fs::write(dir.join(format!("{pkg}-{pv}.ebuild")), &body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=211 probe\nEAPI=8\n".to_string();
        writeln!(entry, "KEYWORDS=amd64\nSLOT={slot}\n_md5_={md5}").unwrap();
        let cachedir = repo.join("metadata/md5-cache/dev-libs");
        std::fs::create_dir_all(&cachedir).unwrap();
        std::fs::write(cachedir.join(format!("{pkg}-{pv}")), entry).unwrap();
    };
    write_pkg("massb", "2.0", "2/2");
    write_pkg("massc", "1.0", "0");
    let repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: repo.clone(),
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
    // `massb-2.0` merged into the fresh slot 2; the consumer is walked
    // (AlreadyInstalled) but `reachable` is empty -- the empty-world
    // conflict-mass shape.
    let fresh = GraphEntry {
        slot: Some("2".into()),
        sub_slot: Some("2".into()),
        ..graph_entry("dev-libs", "massb", "2.0")
    };
    let consumer = GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "massc", "1.0")
    };
    let entries = vec![fresh.clone(), consumer.clone()];
    let massc = ("dev-libs".to_string(), "massc".to_string());
    let SlotOpRebuildScan {
        scheduled,
        abi_rebuilds: abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(&base, &entries, &HashSet::new(), crate::test_gate(&repos))
    });
    assert_eq!(
        scheduled,
        BTreeSet::from([massc.clone()]),
        "the consumer bound to the abandoned slot rebuilds"
    );
    // The new-slot arm records the consumer alone, so no display pair.
    // Portage: depgraph.py, _slot_operator_update_backtrack
    assert!(
        abi.is_empty(),
        "the new-slot arm records the consumer alone: {abi:?}"
    );
    // No `--update` and provider not directly requested: withheld,
    // mirroring Portage's `want_update` gate.
    let SlotOpRebuildScan {
        scheduled: withheld,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        ..scan_args(&base, &entries, &HashSet::new(), crate::test_gate(&repos))
    });
    assert!(withheld.is_empty(), "without --update the probe withholds");
    // ...unless the provider is directly requested (Portage arg-chain).
    let top = HashSet::from([("dev-libs".to_string(), "massb".to_string())]);
    let top_atoms = HashSet::from(["dev-libs/massb".to_string()]);
    let SlotOpRebuildScan {
        scheduled: via_arg, ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        top_level_cps: &top,
        top_level_atoms: &top_atoms,
        ..scan_args(&base, &entries, &HashSet::new(), crate::test_gate(&repos))
    });
    assert_eq!(via_arg, BTreeSet::from([massc.clone()]));
    // With `--update` and the provider requested, the greedy pin holds
    // the installed slot and the replace set stays empty.
    let top_atoms = HashSet::from(["dev-libs/massb".to_string()]);
    let SlotOpRebuildScan {
        scheduled: greedy_pinned,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        top_level_cps: &top,
        top_level_atoms: &top_atoms,
        ..scan_args(&base, &entries, &HashSet::new(), crate::test_gate(&repos))
    });
    assert!(
        greedy_pinned.is_empty(),
        "a requested provider below the highest slot probes nothing"
    );
    // A lower-version fresh slot is a downgrade never probed -- unless
    // nothing higher is available; a graph downgrade never vetoes that.
    let older = GraphEntry {
        outcome: PretendOutcome::New {
            version: "0.9".into(),
        },
        slot: Some("2".into()),
        sub_slot: Some("2".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "massb", "0.9")
    };
    let SlotOpRebuildScan {
        scheduled: downgraded,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            &[older.clone(), consumer.clone()],
            &HashSet::new(),
            crate::test_gate(&repos),
        )
    });
    assert_eq!(
        downgraded,
        BTreeSet::from([massc.clone()]),
        "a graph downgrade does not veto the available upgrade"
    );
    // Pure downgrade: no higher version anywhere, so nothing probes.
    let old_base = TempDir::new("portage-repo-slotop-downgrade");
    let old_repo = old_base.join("repo");
    let write_old = |pkg: &str, pv: &str, slot: &str| {
        let dir = old_repo.join("dev-libs").join(pkg);
        std::fs::create_dir_all(&dir).unwrap();
        let body =
            format!("EAPI=8\nDESCRIPTION=\"211 probe\"\nSLOT=\"{slot}\"\nKEYWORDS=\"amd64\"\n");
        std::fs::write(dir.join(format!("{pkg}-{pv}.ebuild")), &body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=211 probe\nEAPI=8\n".to_string();
        writeln!(entry, "KEYWORDS=amd64\nSLOT={slot}\n_md5_={md5}").unwrap();
        let cachedir = old_repo.join("metadata/md5-cache/dev-libs");
        std::fs::create_dir_all(&cachedir).unwrap();
        std::fs::write(cachedir.join(format!("{pkg}-{pv}")), entry).unwrap();
    };
    write_old("massb", "0.9", "2/2");
    write_old("massc", "1.0", "0");
    let old_repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: old_repo.clone(),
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
    // The vdb half lives on `base` (installed `massb-1` + `massc-1`);
    // only the tree is downgrade-only here.
    let SlotOpRebuildScan {
        scheduled: pure_downgrade,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            &[older, consumer.clone()],
            &HashSet::new(),
            crate::test_gate(&old_repos),
        )
    });
    assert!(pure_downgrade.is_empty(), "downgrades never probe");
    let _ = fs::remove_dir_all(&old_base);
    // No tree candidate for the consumer: no replacement parent, no
    // schedule (Portage finds nothing and does nothing).
    let SlotOpRebuildScan {
        scheduled: nocand, ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(&base, &entries, &HashSet::new(), crate::test_gate(&[]))
    });
    assert!(nocand.is_empty(), "no candidate means no schedule");
    // Neither walked nor reachable: outside the probe's population.
    let SlotOpRebuildScan {
        scheduled: unwalked,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            std::slice::from_ref(&fresh),
            &HashSet::new(),
            crate::test_gate(&repos),
        )
    });
    assert!(unwalked.is_empty(), "unwalked consumers never schedule");
    let _ = fs::remove_dir_all(&base);
}

/// The two cuts of the pin gate: a blocker-discarded pin refuses
/// nothing, and an explicit single-slot atom pins nothing.
#[test]
fn slot_operator_rebuild_scan_pin_gate_cuts_probe() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let base = TempDir::new("portage-repo-slotop-pingate");
    for (name, slot, rdepend) in [
        ("massb-1", "1", ""),
        ("massc-1", "0", "dev-libs/massb:1/1="),
    ] {
        let d = base.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    let repo = base.join("repo");
    let write_pkg = |pkg: &str, pv: &str, slot: &str, rdepend: &str| {
        let dir = repo.join("dev-libs").join(pkg);
        std::fs::create_dir_all(&dir).unwrap();
        let mut body =
            format!("EAPI=8\nDESCRIPTION=\"268 probe\"\nSLOT=\"{slot}\"\nKEYWORDS=\"amd64\"\n");
        if !rdepend.is_empty() {
            body.push_str(&format!("RDEPEND=\"{rdepend}\"\n"));
        }
        std::fs::write(dir.join(format!("{pkg}-{pv}.ebuild")), &body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=268 probe\nEAPI=8\n".to_string();
        writeln!(entry, "KEYWORDS=amd64").unwrap();
        if !rdepend.is_empty() {
            writeln!(entry, "RDEPEND={rdepend}").unwrap();
        }
        writeln!(entry, "SLOT={slot}\n_md5_={md5}").unwrap();
        let cachedir = repo.join("metadata/md5-cache/dev-libs");
        std::fs::create_dir_all(&cachedir).unwrap();
        std::fs::write(cachedir.join(format!("{pkg}-{pv}")), entry).unwrap();
    };
    write_pkg("massb", "1.0", "1/1", "");
    write_pkg("massb", "2.0", "2/2", "!dev-libs/massb:1");
    write_pkg("massc", "1.0", "0", "");
    let repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: repo.clone(),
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
    let fresh = GraphEntry {
        slot: Some("2".into()),
        sub_slot: Some("2".into()),
        ..graph_entry("dev-libs", "massb", "2.0")
    };
    let consumer = GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "massc", "1.0")
    };
    let entries = vec![fresh, consumer];
    let massb = ("dev-libs".to_string(), "massb".to_string());
    let massc = ("dev-libs".to_string(), "massc".to_string());
    let top = HashSet::from([massb.clone()]);
    let scan = |atoms: &HashSet<String>| {
        slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
            update: true,
            top_level_cps: &top,
            top_level_atoms: atoms,
            ..scan_args(&base, &entries, &HashSet::new(), crate::test_gate(&repos))
        })
    };
    // Cut (b): the bare request's pin is discarded by the blocker
    // lookahead, so the probe fires.
    let bare = HashSet::from(["dev-libs/massb".to_string()]);
    let SlotOpRebuildScan {
        scheduled: discarded,
        abi_rebuilds: abi,
        ..
    } = scan(&bare);
    assert_eq!(
        discarded,
        BTreeSet::from([massc.clone()]),
        "a blocker-discarded pin refuses nothing"
    );
    assert!(abi.is_empty(), "new-slot arm: consumer alone");
    // Cut (a): an explicit slot atom spans one slot and pins nothing.
    let slot_atom = HashSet::from(["dev-libs/massb:2".to_string()]);
    let SlotOpRebuildScan {
        scheduled: slotted, ..
    } = scan(&slot_atom);
    assert_eq!(
        slotted,
        BTreeSet::from([massc.clone()]),
        "an explicit slot atom pins nothing"
    );
    // Cut (a): an exact-version atom spans one slot, but as an argument
    // parent it vetoes the new-slot candidate, so nothing probes.
    let ver_atom = HashSet::from(["=dev-libs/massb-1.0".to_string()]);
    let SlotOpRebuildScan {
        scheduled: versioned,
        ..
    } = scan(&ver_atom);
    assert!(
        versioned.is_empty(),
        "the exact-version argument vetoes the new-slot candidate: {versioned:?}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// A replacement whose fresh candidate violates another parent's atom
/// is refused on both arms; satisfied, self, out-of-scope, replaced
/// or excluded parents never veto.
/// Portage: depgraph.py, _slot_operator_check_reverse_dependencies
#[test]
fn slot_operator_update_probe_refusal_vetoes_both_arms() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let base = TempDir::new("portage-repo-slotop-refusal");
    // vdb: provider `massb-1` in slot 1, consumer `massc-1` bound
    // `massb:1/1=`, veto parent `massv-1` pinning `<massb-2`.
    for (name, slot, rdepend) in [
        ("massb-1", "1", ""),
        ("massc-1", "0", "dev-libs/massb:1/1="),
        ("massv-1", "0", "<dev-libs/massb-2"),
    ] {
        let d = base.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    let repo = base.join("repo");
    let write_pkg = |pkg: &str, pv: &str, slot: &str| {
        let dir = repo.join("dev-libs").join(pkg);
        std::fs::create_dir_all(&dir).unwrap();
        let body = format!("EAPI=8\nDESCRIPTION=\"211 R2\"\nSLOT=\"{slot}\"\nKEYWORDS=\"amd64\"\n");
        std::fs::write(dir.join(format!("{pkg}-{pv}.ebuild")), &body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=211 R2\nEAPI=8\n".to_string();
        writeln!(entry, "KEYWORDS=amd64\nSLOT={slot}\n_md5_={md5}").unwrap();
        let cachedir = repo.join("metadata/md5-cache/dev-libs");
        std::fs::create_dir_all(&cachedir).unwrap();
        std::fs::write(cachedir.join(format!("{pkg}-{pv}")), entry).unwrap();
    };
    write_pkg("massb", "2.0", "2/2");
    write_pkg("massc", "1.0", "0");
    let repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: repo.clone(),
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
    let fresh = GraphEntry {
        slot: Some("2".into()),
        sub_slot: Some("2".into()),
        ..graph_entry("dev-libs", "massb", "2.0")
    };
    let walked_entry = |package: &str| GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", package, "1.0")
    };
    let consumer = walked_entry("massc");
    let veto_parent = walked_entry("massv");
    let massc = ("dev-libs".to_string(), "massc".to_string());
    let scan = |entries: &[GraphEntry], excluded: &[String]| {
        slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
            update: true,
            excluded,
            ..scan_args(&base, entries, &HashSet::new(), crate::test_gate(&repos))
        })
    };
    // The veto parent walked: the fresh candidate violates its pin,
    // so the whole replacement is refused -- nothing schedules.
    let SlotOpRebuildScan {
        scheduled: refused, ..
    } = scan(&[fresh.clone(), consumer.clone(), veto_parent.clone()], &[]);
    assert!(refused.is_empty(), "a vetoed replacement schedules nothing");
    // Out of scope: Portage never walks the parent, so no veto.
    let SlotOpRebuildScan {
        scheduled: unscoped,
        ..
    } = scan(&[fresh.clone(), consumer.clone()], &[]);
    assert_eq!(unscoped, BTreeSet::from([massc.clone()]));
    // Excluded: Portage's `excluded_pkgs` skip.
    let SlotOpRebuildScan {
        scheduled: excluded_out,
        ..
    } = scan(
        &[fresh.clone(), consumer.clone(), veto_parent.clone()],
        &["dev-libs/massv".to_string()],
    );
    assert_eq!(excluded_out, BTreeSet::from([massc.clone()]));
    // Same-slot arm: an in-slot upgrade the veto parent rejects is
    // refused the same way.
    let upgrade = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1.0".into(),
            to: "2.0".into(),
        },
        slot: Some("1".into()),
        sub_slot: Some("2".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "massb", "2.0")
    };
    let reach_massc: HashSet<(String, String)> =
        HashSet::from([massc.clone(), ("dev-libs".to_string(), "massv".to_string())]);
    let SlotOpRebuildScan {
        scheduled: same_refused,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            &[upgrade.clone(), consumer.clone(), veto_parent.clone()],
            &reach_massc,
            crate::test_gate(&repos),
        )
    });
    assert!(same_refused.is_empty(), "the same-slot arm refuses too");
    let SlotOpRebuildScan {
        scheduled: same_kept,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        excluded: &["dev-libs/massv".to_string()],
        ..scan_args(
            &base,
            &[upgrade, consumer, veto_parent],
            &reach_massc,
            crate::test_gate(&repos),
        )
    });
    assert_eq!(
        same_kept,
        BTreeSet::from([massc, ("dev-libs".to_string(), "massb".to_string())])
    );
    let _ = fs::remove_dir_all(&base);
}

/// The new-child-slot arm also probes entries in a slot the consumer
/// is not bound to; bound-slot entries stay with the same-slot arm.
/// Portage: depgraph.py, _iter_similar_available
#[test]
fn slot_operator_new_slot_arm_probes_bound_slot_mismatched_entries() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let base = TempDir::new("portage-repo-slotop-mismatch");
    // vdb: provider `massm` installed in slots 0 (`1`) and 1 (`2`),
    // consumer `massn-1` bound `massm:0/1=`, consumer `masso-1`
    // bound `massm:1/1=`.
    for (name, slot, rdepend) in [
        ("massm-1", "0", ""),
        ("massm-2", "1", ""),
        ("massn-1", "0", "dev-libs/massm:0/1="),
        ("masso-1", "0", "dev-libs/massm:1/1="),
    ] {
        let d = base.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    let repo = base.join("repo");
    for pkg in ["massn", "masso"] {
        let dir = repo.join("dev-libs").join(pkg);
        std::fs::create_dir_all(&dir).unwrap();
        let body = "EAPI=8\nDESCRIPTION=\"211 mismatch\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\n";
        std::fs::write(dir.join(format!("{pkg}-1.0.ebuild")), body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=211 mismatch\nEAPI=8\n".to_string();
        writeln!(entry, "KEYWORDS=amd64\nSLOT=0\n_md5_={md5}").unwrap();
        let cachedir = repo.join("metadata/md5-cache/dev-libs");
        std::fs::create_dir_all(&cachedir).unwrap();
        std::fs::write(cachedir.join(format!("{pkg}-1.0")), entry).unwrap();
    }
    let repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: repo.clone(),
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
    // `massm-3.0` upgrades the slot-1 instance; the consumer is bound
    // to slot 0 -- a bound-slot mismatch on an `Upgrade` entry, with
    // no `New` entry anywhere.
    let upgrade = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "2".into(),
            to: "3.0".into(),
        },
        slot: Some("1".into()),
        sub_slot: Some("2".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "massm", "3.0")
    };
    let walked_consumer = |package: &str| GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", package, "1.0")
    };
    let massn = ("dev-libs".to_string(), "massn".to_string());
    // Both consumers walked, neither reachable: the same-slot arm is
    // out of scope. `massn` (bound to slot 0) probes the slot-1
    // upgrade; `masso` (bound to the entry's own slot 1) must not
    // leak that entry into the new arm.
    let SlotOpRebuildScan {
        scheduled,
        abi_rebuilds: abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            &[upgrade, walked_consumer("massn"), walked_consumer("masso")],
            &HashSet::new(),
            crate::test_gate(&repos),
        )
    });
    assert_eq!(scheduled, BTreeSet::from([massn]));
    // The new-slot arm records the consumer alone: no display pair.
    // Portage: depgraph.py, _slot_operator_update_backtrack
    assert!(
        abi.is_empty(),
        "the new-slot arm records the consumer alone: {abi:?}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// The new-slot arm needs a replacement parent whose own atom accepts
/// the new slot: `pinned` (`:0=`) never rebuilds, `open` (`:=`) does.
/// Portage: depgraph.py, _slot_operator_update_probe
#[test]
fn slot_operator_new_slot_arm_needs_a_replacement_atom_that_accepts_the_new_slot() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let base = TempDir::new("portage-repo-slotop-304");
    for (name, slot, rdepend) in [
        ("massm-1", "0", ""),
        ("massm-2", "1", ""),
        ("pinned-1", "0", "dev-libs/massm:0/1="),
        ("open-1", "0", "dev-libs/massm:0/1="),
    ] {
        let d = base.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    let repo = base.join("repo");
    for (pkg, rdepend) in [
        ("pinned", "dev-libs/massm:0="),
        ("open", "dev-libs/massm:="),
    ] {
        let dir = repo.join("dev-libs").join(pkg);
        std::fs::create_dir_all(&dir).unwrap();
        let body = format!(
            "EAPI=8\nDESCRIPTION=\"304\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"{rdepend}\"\n"
        );
        std::fs::write(dir.join(format!("{pkg}-1.0.ebuild")), &body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=304\nEAPI=8\n".to_string();
        writeln!(
            entry,
            "KEYWORDS=amd64\nRDEPEND={rdepend}\nSLOT=0\n_md5_={md5}"
        )
        .unwrap();
        let cachedir = repo.join("metadata/md5-cache/dev-libs");
        std::fs::create_dir_all(&cachedir).unwrap();
        std::fs::write(cachedir.join(format!("{pkg}-1.0")), entry).unwrap();
    }
    let repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: repo.clone(),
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
    let upgrade = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "2".into(),
            to: "3.0".into(),
        },
        slot: Some("1".into()),
        sub_slot: Some("2".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "massm", "3.0")
    };
    let walked_consumer = |package: &str| GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", package, "1.0")
    };
    let SlotOpRebuildScan { scheduled, .. } =
        slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
            update: true,
            ..scan_args(
                &base,
                &[upgrade, walked_consumer("pinned"), walked_consumer("open")],
                &HashSet::new(),
                crate::test_gate(&repos),
            )
        });
    assert_eq!(
        scheduled,
        BTreeSet::from([("dev-libs".to_string(), "open".to_string())]),
        "only the consumer whose replacement atom accepts slot 1 rebuilds"
    );
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn slot_operator_rebuild_scan_honours_with_bdeps() {
    // DEPEND/BDEPEND read only with `with_bdeps` (Portage empties them
    // otherwise); RDEPEND/PDEPEND/IDEPEND stay unconditional.
    // Portage: lib/_emerge/depgraph.py
    let dir = TempDir::new("portage-repo-slotop-bdeps");
    let mk = |name: &str, key: &str| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), "0\n").unwrap();
        fs::write(d.join(key), "dev-libs/bar:2/2=\n").unwrap();
    };
    mk("rdep-1.0", "RDEPEND");
    mk("dep-1.0", "DEPEND");
    mk("bdep-1.0", "BDEPEND");
    mk("pdep-1.0", "PDEPEND");
    mk("idep-1.0", "IDEPEND");

    // `bar` moves to slot 2 sub-slot 9 this run.
    let bar_upgrade = GraphEntry {
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "bar".into(),
        outcome: PretendOutcome::Upgrade {
            from: "1.0".into(),
            to: "2.0".into(),
        },
        slot: Some("2".into()),
        sub_slot: Some("9".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "bar", "2.0")
    };
    let reach: HashSet<(String, String)> = ["rdep", "dep", "bdep", "pdep", "idep"]
        .iter()
        .map(|p| ("dev-libs".to_string(), (*p).to_string()))
        .collect();
    let cp = |name: &str| ("dev-libs".to_string(), name.to_string());

    // The upgraded provider joins its consumers in the replace set.
    let runtime_only = BTreeSet::from([cp("bar"), cp("rdep"), cp("pdep"), cp("idep")]);
    let all_five = BTreeSet::from([
        cp("bar"),
        cp("rdep"),
        cp("dep"),
        cp("bdep"),
        cp("pdep"),
        cp("idep"),
    ]);
    // `walked` entries: what the pass actually visited (an
    // `AlreadyInstalled` node per consumer, the @world shape).
    let walked_entry = |name: &str| GraphEntry {
        discovery: 0,
        dep_input: None,
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".into(),
        },
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", name, "1.0")
    };

    // bdeps off, consumers only reachable: runtime/install-time keys.
    let SlotOpRebuildScan {
        scheduled,
        abi_rebuilds: abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        with_bdeps: false,
        ..scan_args(
            &dir,
            std::slice::from_ref(&bar_upgrade),
            &reach,
            crate::test_gate(&[]),
        )
    });
    assert_eq!(
        scheduled, runtime_only,
        "DEPEND/BDEPEND are skipped without with_bdeps"
    );
    assert!(
        !abi.iter()
            .any(|(_, c)| c == "dev-libs/dep-1.0" || c == "dev-libs/bdep-1.0")
    );

    // Reachable-but-unwalked consumers keep build-time keys off.
    // Portage: _emerge/depgraph.py
    let SlotOpRebuildScan { scheduled, .. } =
        slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
            ..scan_args(
                &dir,
                std::slice::from_ref(&bar_upgrade),
                &reach,
                crate::test_gate(&[]),
            )
        });
    assert_eq!(
        scheduled, runtime_only,
        "build-time keys need a walked consumer even with bdeps on"
    );

    // bdeps on and every consumer walked (@world complete-mode
    // seeds): every key is scanned, as before this slice.
    let mut walked: Vec<GraphEntry> = vec![bar_upgrade.clone()];
    for name in ["rdep", "dep", "bdep", "pdep", "idep"] {
        walked.push(walked_entry(name));
    }
    let SlotOpRebuildScan {
        scheduled,
        abi_rebuilds: abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        ..scan_args(&dir, &walked, &reach, crate::test_gate(&[]))
    });
    assert_eq!(scheduled, all_five);
    assert_eq!(
        abi,
        vec![
            (
                "dev-libs/bar-2.0".to_string(),
                "dev-libs/bdep-1.0".to_string()
            ),
            (
                "dev-libs/bar-2.0".to_string(),
                "dev-libs/dep-1.0".to_string()
            ),
            (
                "dev-libs/bar-2.0".to_string(),
                "dev-libs/idep-1.0".to_string()
            ),
            (
                "dev-libs/bar-2.0".to_string(),
                "dev-libs/pdep-1.0".to_string()
            ),
            (
                "dev-libs/bar-2.0".to_string(),
                "dev-libs/rdep-1.0".to_string()
            ),
        ]
    );

    // The reachability gate beats the walk test: even a walked consumer's
    // build-time keys stay out when bdeps is off.
    let SlotOpRebuildScan { scheduled, .. } =
        slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
            with_bdeps: false,
            ..scan_args(&dir, &walked, &reach, crate::test_gate(&[]))
        });
    assert_eq!(scheduled, runtime_only);

    // The slot-change probe (`slot_operator_slot_change_probe`) reads
    // merge-bound parents' tree metadata, not the vdb, and must not
    // gain a with_bdeps gate -- covered by its own test above.
    let _ = fs::remove_dir_all(&dir);
}

/// A `Reinstall` parent counts toward the `new_slot` map; the skip
/// clauses (`undone`, unreachable-while-gated) suppress independently.
#[test]
fn slot_operator_rebuild_scan_reinstall_parent_and_skip_clauses() {
    let dir = slotundo_temp_dir("161-scan");
    let d = dir.join("var/db/pkg/dev-libs/stale-1.0");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(d.join("SLOT"), "0\n").unwrap();
    fs::write(d.join("RDEPEND"), "dev-libs/bar:2/2=\n").unwrap();
    let bar_reinstall = GraphEntry {
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "bar".into(),
        outcome: PretendOutcome::Reinstall {
            version: "2.0".into(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        },
        slot: Some("2".into()),
        sub_slot: Some("9".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "bar", "2.0")
    };
    let stale = ("dev-libs".to_string(), "stale".to_string());
    let reach: HashSet<(String, String)> = HashSet::from([stale.clone()]);
    // The Reinstall parent feeds `new_slot`, so the stale `:2/2=`
    // binding schedules a rebuild.
    let SlotOpRebuildScan {
        scheduled,
        abi_rebuilds: abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        ..scan_args(
            &dir,
            std::slice::from_ref(&bar_reinstall),
            &reach,
            crate::test_gate(&[]),
        )
    });
    assert_eq!(
        scheduled,
        BTreeSet::from([stale.clone(), ("dev-libs".to_string(), "bar".to_string())])
    );
    assert_eq!(
        abi,
        vec![(
            "dev-libs/bar-2.0".to_string(),
            "dev-libs/stale-1.0".to_string()
        )]
    );
    // An `undone` consumer is skipped even though it is reachable.
    let undone = BTreeSet::from([stale.clone()]);
    let SlotOpRebuildScan {
        scheduled: done_sched,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        undone: &undone,
        ..scan_args(
            &dir,
            std::slice::from_ref(&bar_reinstall),
            &reach,
            crate::test_gate(&[]),
        )
    });
    assert!(done_sched.is_empty(), "`undone` suppresses the rebuild");
    // A reachable set that omits the consumer suppresses the scan --
    // the gate itself is non-empty, so the loop runs and skips.
    let elsewhere: HashSet<(String, String)> =
        HashSet::from([("dev-libs".to_string(), "other".to_string())]);
    let SlotOpRebuildScan {
        scheduled: far_sched,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        ..scan_args(
            &dir,
            std::slice::from_ref(&bar_reinstall),
            &elsewhere,
            crate::test_gate(&[]),
        )
    });
    assert!(far_sched.is_empty(), "unreachable consumers never schedule");
    let _ = fs::remove_dir_all(&dir);
}

/// The new-slot arm ranges over every available package, not just the
/// scheduled entries: with no provider entry it still finds the move.
/// Portage: depgraph.py, _slot_operator_update_probe/_backtrack
#[test]
fn slot_operator_rebuild_scan_newslot_arm_fires_without_a_scheduled_provider() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let base = TempDir::new("portage-repo-slotop-269");
    // vdb: provider instances in both slots, consumer bound to slot 0.
    for (name, slot, rdepend) in [
        ("mmprov-1", "0/1", ""),
        ("mmprov-2", "1/1", ""),
        ("mmcons-1", "0", "app-misc/mmprov:0/1="),
    ] {
        let d = base.join("var/db/pkg/app-misc").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "app-misc\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    // Tree: `mmprov-3` at slot 1/2, plus the consumer's own ebuild
    // (the replacement parent must exist).
    let repo = base.join("repo");
    let write_pkg = |pkg: &str, pv: &str, slot: &str| {
        let dir = repo.join("app-misc").join(pkg);
        std::fs::create_dir_all(&dir).unwrap();
        let body =
            format!("EAPI=8\nDESCRIPTION=\"269 probe\"\nSLOT=\"{slot}\"\nKEYWORDS=\"amd64\"\n");
        std::fs::write(dir.join(format!("{pkg}-{pv}.ebuild")), &body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=269 probe\nEAPI=8\n".to_string();
        writeln!(entry, "KEYWORDS=amd64\nSLOT={slot}\n_md5_={md5}").unwrap();
        let cachedir = repo.join("metadata/md5-cache/app-misc");
        std::fs::create_dir_all(&cachedir).unwrap();
        std::fs::write(cachedir.join(format!("{pkg}-{pv}")), entry).unwrap();
    };
    write_pkg("mmprov", "3", "1/2");
    write_pkg("mmcons", "1", "0");
    let repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: repo.clone(),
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
    // No provider entry at all (Portage's pass 0 schedules none either):
    // the consumer sits in the graph as walked/AlreadyInstalled.
    let consumer = GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("app-misc", "mmcons", "1")
    };
    let entries = vec![consumer.clone()];
    let mmcons = ("app-misc".to_string(), "mmcons".to_string());
    let mmprov = ("app-misc".to_string(), "mmprov".to_string());
    // Only `mmcons` requested: the greedy pin stays out.
    let top = HashSet::from([mmcons.clone()]);
    let top_atoms = HashSet::from(["app-misc/mmcons".to_string()]);
    let SlotOpRebuildScan {
        scheduled,
        abi_rebuilds: abi,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        top_level_cps: &top,
        top_level_atoms: &top_atoms,
        ..scan_args(&base, &entries, &HashSet::new(), crate::test_gate(&repos))
    });
    assert_eq!(
        scheduled,
        BTreeSet::from([mmcons.clone()]),
        "the available slot move rebuilds the consumer"
    );
    assert!(
        abi.is_empty(),
        "the new-slot arm records the consumer alone: {abi:?}"
    );
    // Provider requested too: still probes nothing.
    let mut both = top.clone();
    both.insert(mmprov.clone());
    let both_atoms = HashSet::from(["app-misc/mmcons".to_string(), "app-misc/mmprov".to_string()]);
    let SlotOpRebuildScan {
        scheduled: greedy_pinned,
        ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        top_level_cps: &both,
        top_level_atoms: &both_atoms,
        ..scan_args(&base, &entries, &HashSet::new(), crate::test_gate(&repos))
    });
    assert!(
        greedy_pinned.is_empty(),
        "a requested provider below the highest slot probes nothing"
    );
    let _ = fs::remove_dir_all(&base);
}

// ---- `--rebuild-if-*` restart scan: over the reached set
// (merges and kept-installed nodes) name the installed parents whose
// walked buildtime edge lands on a dep this run merges. Portage records
// those edges in `_rebuild_config.add` and restarts the walk with the
// parents force-reinstalled (`depgraph.py:424-442`, `:531-576`,
// `:5692-5698`, outer loop `:12235`); the re-walk prints the `rR` row
// (oracle `LLM/evidence/2026-10-19-394/out/portage-a-unbuilt-deep.txt`:
// `U rebuildtrigger-2.0 [1.0]` + `rR rebuildconsumer-1.0` + `N r394top-1`,
// backtrack 1/20). ----

/// vdb with installed `rebuildtrigger-1.0` + `rebuildconsumer-1.0` (the
/// oracle shape; the consumer's walked edge lives on its entry's
/// `deps`, like the walk records it).
fn rebuild_if_394_vdb(tag: &str) -> TempDir {
    let dir = TempDir::new(&format!("portage-repo-rebuild-if-{tag}"));
    for name in ["rebuildtrigger-1.0", "rebuildconsumer-1.0"] {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), "0\n").unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
    }
    dir
}

/// One walked edge from the consumer to the trigger; `buildtime` picks the
/// `DEPEND`/`BDEPEND` key (Portage `DepPriority.buildtime`).
fn rebuild_if_394_edge(buildtime: bool) -> DepEdge {
    DepEdge {
        atom: "dev-libs/rebuildtrigger".to_string(),
        evaluated: "dev-libs/rebuildtrigger".to_string(),
        category: "dev-libs".to_string(),
        package: "rebuildtrigger".to_string(),
        priority: DepPriority {
            buildtime,
            runtime: !buildtime,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: if buildtime { 3 } else { 0 },
        walk_chosen: false,
    }
}

/// The kept-installed consumer node, carrying `edge` as its walked dep.
fn rebuild_if_394_consumer(edge: DepEdge) -> GraphEntry {
    GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".to_string(),
        },
        deps: vec![edge],
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "rebuildconsumer", "1.0")
    }
}

/// The trigger merged this run (2.0 over installed 1.0), from `source`.
fn rebuild_if_394_trigger(source: CandidateSource) -> GraphEntry {
    GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1.0".to_string(),
            to: "2.0".to_string(),
        },
        source,
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "rebuildtrigger", "2.0")
    }
}

/// Which `--rebuild-if-*` flag the scan runs under.
#[derive(Clone, Copy)]
enum RebuildIf394Flag {
    Unbuilt,
    NewRev,
    NewVer,
    None,
}

fn rebuild_if_394_scan(
    root: &Path,
    entries: &[GraphEntry],
    flag: RebuildIf394Flag,
    exclude: &[String],
    ignore: &[String],
) -> BTreeSet<(String, String)> {
    let empty: BTreeSet<(String, String)> = BTreeSet::new();
    rebuild_if_restart_parents(RebuildIfRestartParentsArgs {
        root,
        running_root: root,
        entries,
        already: &empty,
        unbuilt: matches!(flag, RebuildIf394Flag::Unbuilt),
        new_rev: matches!(flag, RebuildIf394Flag::NewRev),
        new_ver: matches!(flag, RebuildIf394Flag::NewVer),
        rebuild_exclude: exclude,
        rebuild_ignore: ignore,
    })
}

#[test]
fn rebuild_if_restart_names_a_reached_parent_behind_a_merged_build_dep() {
    // The oracle shape: the trigger upgrades, the consumer is kept but
    // walked with a buildtime edge to it. Portage restarts and prints the
    // consumer `rR`.
    let dir = rebuild_if_394_vdb("reached");
    let entries = vec![
        rebuild_if_394_trigger(CandidateSource::Ebuild),
        rebuild_if_394_consumer(rebuild_if_394_edge(true)),
    ];
    for flag in [
        RebuildIf394Flag::Unbuilt,
        RebuildIf394Flag::NewRev,
        RebuildIf394Flag::NewVer,
    ] {
        assert_eq!(
            rebuild_if_394_scan(&dir, &entries, flag, &[], &[]),
            BTreeSet::from([("dev-libs".to_string(), "rebuildconsumer".to_string())]),
            "all three flags name the reached consumer"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rebuild_if_restart_ignores_an_unreached_parent() {
    // S2 shape: the consumer is installed but nothing reached it, so it has
    // no entry. Portage records no edge and prints no row.
    let dir = rebuild_if_394_vdb("unreached");
    let entries = vec![rebuild_if_394_trigger(CandidateSource::Ebuild)];
    assert!(rebuild_if_394_scan(&dir, &entries, RebuildIf394Flag::Unbuilt, &[], &[]).is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rebuild_if_restart_ignores_a_runtime_only_edge() {
    // `RDEPEND`/`PDEPEND` never qualify (Portage `add`'s
    // `priority.buildtime` gate).
    let dir = rebuild_if_394_vdb("runtime");
    let entries = vec![
        rebuild_if_394_trigger(CandidateSource::Ebuild),
        rebuild_if_394_consumer(rebuild_if_394_edge(false)),
    ];
    assert!(
        rebuild_if_394_scan(&dir, &entries, RebuildIf394Flag::Unbuilt, &[], &[]).is_empty(),
        "a runtime-only edge never rebuilds"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rebuild_if_restart_splits_new_rev_from_new_ver() {
    // Merged `2.0-r1` over installed `2.0`: new-rev fires (cpv not
    // installed), new-ver does not (norev equal). Merged `2.0` over
    // installed `1.0`: both fire.
    let dir = TempDir::new("portage-repo-rebuild-if-rev");
    for name in ["rebuildtrigger-2.0", "rebuildconsumer-1.0"] {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), "0\n").unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
    }
    let rev_bump = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "2.0".to_string(),
            to: "2.0-r1".to_string(),
        },
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "rebuildtrigger", "2.0-r1")
    };
    let entries = vec![rev_bump, rebuild_if_394_consumer(rebuild_if_394_edge(true))];
    let consumer = BTreeSet::from([("dev-libs".to_string(), "rebuildconsumer".to_string())]);
    assert_eq!(
        rebuild_if_394_scan(&dir, &entries, RebuildIf394Flag::NewRev, &[], &[]),
        consumer,
        "new-rev fires for a revision bump"
    );
    assert!(
        rebuild_if_394_scan(&dir, &entries, RebuildIf394Flag::NewVer, &[], &[]).is_empty(),
        "new-ver ignores a revision-only bump"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rebuild_if_restart_honours_rebuild_exclude_and_ignore() {
    // `--rebuild-exclude` matches the parent, `--rebuild-ignore` the dep.
    let dir = rebuild_if_394_vdb("gates");
    let entries = vec![
        rebuild_if_394_trigger(CandidateSource::Ebuild),
        rebuild_if_394_consumer(rebuild_if_394_edge(true)),
    ];
    assert!(
        rebuild_if_394_scan(
            &dir,
            &entries,
            RebuildIf394Flag::Unbuilt,
            &["dev-libs/rebuildconsumer".to_string()],
            &[]
        )
        .is_empty(),
        "excluded parents never restart"
    );
    assert!(
        rebuild_if_394_scan(
            &dir,
            &entries,
            RebuildIf394Flag::Unbuilt,
            &[],
            &["dev-libs/rebuildtrigger".to_string()]
        )
        .is_empty(),
        "ignored deps never trigger"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Portage keys `_rebuild_config`'s build-dep map by `(root, slot_atom)`: the
/// same dependency in both roots must not collide, and `_needs_rebuild` reads
/// the dep's own root's vdb.
/// Portage: depgraph.py, _rebuild_config.trigger_rebuilds
#[test]
fn rebuild_if_restart_keys_a_build_dep_by_its_root() {
    let target = TempDir::new("portage-repo-rebuild-if-root-target");
    let running = TempDir::new("portage-repo-rebuild-if-root-running");
    let install = |root: &Path, name: &str, version: &str| {
        let d = root
            .join("var/db/pkg/dev-libs")
            .join(format!("{name}-{version}"));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), "0\n").unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
    };
    install(&target, "rebuildparent", "1.0");
    // Target root already has the merged version; the running root does not.
    install(&target, "rebuilddep", "2.0");
    install(&running, "rebuilddep", "1.0");
    let parent = GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".to_string(),
        },
        deps: vec![DepEdge {
            atom: "dev-libs/rebuilddep".to_string(),
            evaluated: "dev-libs/rebuilddep".to_string(),
            category: "dev-libs".to_string(),
            package: "rebuilddep".to_string(),
            priority: DepPriority {
                buildtime: true,
                ..DepPriority::default()
            },
            disjunctive: false,
            alt: None,
            key: 3,
            walk_chosen: false,
        }],
        ..graph_entry("dev-libs", "rebuildparent", "1.0")
    };
    // A target-root merge listed last: a cp-keyed map would keep only this one.
    let target_merge = graph_entry("dev-libs", "rebuilddep", "2.0");
    let running_merge = GraphEntry {
        targets_running_root: true,
        ..graph_entry("dev-libs", "rebuilddep", "2.0")
    };
    let entries = vec![parent, running_merge, target_merge];
    let empty = BTreeSet::new();
    let got = rebuild_if_restart_parents(RebuildIfRestartParentsArgs {
        root: &target,
        running_root: &running,
        entries: &entries,
        already: &empty,
        unbuilt: false,
        new_rev: true,
        new_ver: false,
        rebuild_exclude: &[],
        rebuild_ignore: &[],
    });
    assert_eq!(
        got,
        BTreeSet::from([("dev-libs".to_string(), "rebuildparent".to_string())]),
        "the running-root merge triggers against the running root's vdb"
    );
    let _ = fs::remove_dir_all(&target);
    let _ = fs::remove_dir_all(&running);
}

#[test]
fn rebuild_if_restart_ignores_a_binary_merge_and_a_merging_parent() {
    // A dep merged from a binary is `built` (Portage `built=(type !=
    // "ebuild")`), so it never triggers. A parent that already merges needs
    // no rebuild either (Portage only records edges for built parents).
    let dir = rebuild_if_394_vdb("source");
    let binary_entries = vec![
        rebuild_if_394_trigger(CandidateSource::Binary),
        rebuild_if_394_consumer(rebuild_if_394_edge(true)),
    ];
    assert!(
        rebuild_if_394_scan(&dir, &binary_entries, RebuildIf394Flag::Unbuilt, &[], &[]).is_empty(),
        "a binary dep never triggers"
    );
    let merging_consumer = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1.0".to_string(),
            to: "1.1".to_string(),
        },
        deps: vec![rebuild_if_394_edge(true)],
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "rebuildconsumer", "1.1")
    };
    let merging_entries = vec![
        rebuild_if_394_trigger(CandidateSource::Ebuild),
        merging_consumer,
    ];
    assert!(
        rebuild_if_394_scan(&dir, &merging_entries, RebuildIf394Flag::Unbuilt, &[], &[]).is_empty(),
        "an already-merging parent is never named"
    );
    // No flag at all: the scan stays off.
    let plain_entries = vec![
        rebuild_if_394_trigger(CandidateSource::Ebuild),
        rebuild_if_394_consumer(rebuild_if_394_edge(true)),
    ];
    assert!(rebuild_if_394_scan(&dir, &plain_entries, RebuildIf394Flag::None, &[], &[]).is_empty());
    // An already-seeded parent is stable: no second restart.
    let seeded: BTreeSet<(String, String)> =
        BTreeSet::from([("dev-libs".to_string(), "rebuildconsumer".to_string())]);
    assert!(
        rebuild_if_restart_parents(RebuildIfRestartParentsArgs {
            root: &dir,
            running_root: &dir,
            entries: &plain_entries,
            already: &seeded,
            unbuilt: true,
            new_rev: false,
            new_ver: false,
            rebuild_exclude: &[],
            rebuild_ignore: &[],
        })
        .is_empty(),
        "a seeded parent never re-fires"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rebuild_if_restart_names_a_binary_merging_parent() {
    // A binary parent is built (`parent.built` in Portage): when its
    // build-time dep is merged from source, the rebuild list names the
    // parent so it is rebuilt from its ebuild. The dep may be recorded only
    // in the metadata when `--with-bdeps=n` kept it out of the walk.
    let dir = rebuild_if_394_vdb("binaryparent");
    let binary_parent = GraphEntry {
        outcome: PretendOutcome::New {
            version: "1.0".to_string(),
        },
        source: CandidateSource::Binary,
        dep_input: Some(std::sync::Arc::new(DepInput {
            metadata: std::sync::Arc::new(std::collections::HashMap::from([(
                "DEPEND".to_string(),
                "dev-libs/rebuildtrigger".to_string(),
            )])),
            use_flags: HashSet::new(),
        })),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "rebuildconsumer", "1.0")
    };
    let entries = vec![
        rebuild_if_394_trigger(CandidateSource::Ebuild),
        binary_parent,
    ];
    assert_eq!(
        rebuild_if_394_scan(&dir, &entries, RebuildIf394Flag::Unbuilt, &[], &[]),
        BTreeSet::from([("dev-libs".to_string(), "rebuildconsumer".to_string())]),
        "a binary merging parent is named from its metadata build-time dep"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Same-slot matching: a parent's build-time edge lands on the merged entry
/// only when the edge atom accepts its slot, not merely its category/package.
/// Portage `_rebuild_config.add` takes the dep node the graph edge points at
/// (`depgraph.py:428-442`), so a fresh `c:2` never triggers a `c:1` edge.
#[test]
fn rebuild_if_restart_matches_the_merged_slot() {
    let dir = TempDir::new("portage-repo-rebuild-if-slot");
    let empty = BTreeSet::new();
    let merge = |slot: &str| GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1.0".to_string(),
            to: "2.0".to_string(),
        },
        slot: Some(slot.to_string()),
        sub_slot: Some(slot.to_string()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "c", "2.0")
    };
    let edge = |atom: &str| DepEdge {
        atom: atom.to_string(),
        evaluated: atom.to_string(),
        category: "dev-libs".to_string(),
        package: "c".to_string(),
        priority: DepPriority {
            buildtime: true,
            ..DepPriority::default()
        },
        disjunctive: false,
        alt: None,
        key: 3,
        walk_chosen: false,
    };
    let parent = |atom: &str| GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".to_string(),
        },
        deps: vec![edge(atom)],
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "b", "1.0")
    };
    let scan = |entries: &[GraphEntry]| {
        rebuild_if_restart_parents(RebuildIfRestartParentsArgs {
            root: &dir,
            running_root: &dir,
            entries,
            already: &empty,
            unbuilt: true,
            new_rev: false,
            new_ver: false,
            rebuild_exclude: &[],
            rebuild_ignore: &[],
        })
    };
    let b = BTreeSet::from([("dev-libs".to_string(), "b".to_string())]);
    assert!(
        scan(&[merge("2"), parent("dev-libs/c:1")]).is_empty(),
        "the merged c:2 does not satisfy the parent's c:1 edge"
    );
    assert_eq!(scan(&[merge("2"), parent("dev-libs/c:2")]), b);
    assert_eq!(scan(&[merge("1"), parent("dev-libs/c:1")]), b);
}

/// A parent the restart already seeded (`already`) never makes its own
/// dependents rebuild again: Portage keeps it in `orig_rebuild_list` and
/// `_needs_rebuild` returns false (`depgraph.py:463`).
#[test]
fn rebuild_if_restart_does_not_cascade_through_a_seeded_parent() {
    let dir = TempDir::new("portage-repo-rebuild-if-cascade");
    let b_rebuild = GraphEntry {
        outcome: PretendOutcome::Reinstall {
            version: "1.0".to_string(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        },
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "b", "1.0")
    };
    let a_parent = GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".to_string(),
        },
        deps: vec![DepEdge {
            atom: "dev-libs/b".to_string(),
            evaluated: "dev-libs/b".to_string(),
            category: "dev-libs".to_string(),
            package: "b".to_string(),
            priority: DepPriority {
                buildtime: true,
                ..DepPriority::default()
            },
            disjunctive: false,
            alt: None,
            key: 3,
            walk_chosen: false,
        }],
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "a", "1.0")
    };
    let entries = vec![b_rebuild, a_parent];
    let run = |already: &BTreeSet<(String, String)>| {
        rebuild_if_restart_parents(RebuildIfRestartParentsArgs {
            root: &dir,
            running_root: &dir,
            entries: &entries,
            already,
            unbuilt: true,
            new_rev: false,
            new_ver: false,
            rebuild_exclude: &[],
            rebuild_ignore: &[],
        })
    };
    let seeded = BTreeSet::from([("dev-libs".to_string(), "b".to_string())]);
    assert!(
        run(&seeded).is_empty(),
        "the seeded b does not trigger its dependent a"
    );
    assert_eq!(
        run(&BTreeSet::new()),
        BTreeSet::from([("dev-libs".to_string(), "a".to_string())])
    );
}

/// The complete graph's required-set closure supplies installed parents the
/// walk did not record as entries: their vdb build-time deps trigger the same
/// restart, while walked parents and reachable-empty runs stay out.
#[test]
fn rebuild_if_closure_parents_scans_only_unwalked_reachable_parents() {
    let dir = TempDir::new("portage-repo-rebuild-if-closure");
    let d = dir.join("var/db/pkg/dev-libs/b-1.0");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(d.join("SLOT"), "0\n").unwrap();
    fs::write(d.join("DEPEND"), "dev-libs/c:1\n").unwrap();
    fs::write(d.join("repository"), "testrepo\n").unwrap();
    let merge = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1.0".to_string(),
            to: "2.0".to_string(),
        },
        slot: Some("2".to_string()),
        sub_slot: Some("2".to_string()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "c", "2.0")
    };
    let already = BTreeSet::new();
    let reachable = HashSet::from([("dev-libs".to_string(), "b".to_string())]);
    let scan = |entries: &[GraphEntry], reachable: &HashSet<(String, String)>| {
        rebuild_if_closure_parents(RebuildIfClosureParentsArgs {
            root: &dir,
            running_root: &dir,
            entries,
            reachable,
            already: &already,
            unbuilt: true,
            new_rev: false,
            new_ver: false,
            rebuild_exclude: &[],
            rebuild_ignore: &[],
        })
    };
    let b = BTreeSet::from([("dev-libs".to_string(), "b".to_string())]);
    assert!(
        scan(std::slice::from_ref(&merge), &reachable).is_empty(),
        "the unwalked b needs c:1, not the merged c:2"
    );
    assert!(
        scan(std::slice::from_ref(&merge), &HashSet::new()).is_empty(),
        "no closure means no complete-graph parent outside the walk"
    );
    let merge_slot1 = GraphEntry {
        slot: Some("1".to_string()),
        sub_slot: Some("1".to_string()),
        ..merge
    };
    assert_eq!(scan(std::slice::from_ref(&merge_slot1), &reachable), b);
    let b_entry = GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".to_string(),
        },
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "b", "1.0")
    };
    assert!(
        scan(&[merge_slot1, b_entry], &reachable).is_empty(),
        "a walked parent is the entry scan's job"
    );
}

/// `--deep` scans only what the pass walked; Portage probes its graph, never
/// an installed closure the new versions no longer pull in.
#[test]
fn deep_scan_scope_is_the_walked_set_narrowed_by_the_closure() {
    let cp = |n: &str| ("dev-libs".to_string(), n.to_string());
    let entries = vec![graph_entry("dev-libs", "walked", "1.0")];
    let closure = HashSet::from([cp("walked"), cp("orphan")]);
    assert_eq!(
        crate::resolve::scan_scope(Deep::Unlimited, &closure, &entries),
        HashSet::from([cp("walked")])
    );
    assert_eq!(
        crate::resolve::scan_scope(Deep::Unlimited, &HashSet::new(), &entries),
        HashSet::from([cp("walked")])
    );
    assert_eq!(
        crate::resolve::scan_scope(Deep::NotRequested, &closure, &entries),
        closure
    );
}

/// An installed consumer the `--deep` walk recursed into is scheduled by the
/// same-slot arm even when it is outside the reachable scope; the same
/// consumer unwalked is not.
/// Portage: depgraph.py, _add_pkg (recurse under --deep)
#[test]
fn slot_operator_rebuild_scan_schedules_a_walked_installed_consumer_outside_reachable() {
    let dir = TempDir::new("portage-repo-slotop-598");
    for (name, slot, rdepend) in [
        ("bar-1.0", "0/1", ""),
        ("holder-1.0", "0", "dev-libs/bar:0/1="),
    ] {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    let bar_upgrade = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1.0".into(),
            to: "2.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("2".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "bar", "2.0")
    };
    let holder = ("dev-libs".to_string(), "holder".to_string());
    let scan = |walked: &HashSet<(String, String)>| {
        slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
            walked_installed: walked,
            update: true,
            ..scan_args(
                &dir,
                std::slice::from_ref(&bar_upgrade),
                &HashSet::new(),
                crate::test_gate(&[]),
            )
        })
    };
    let SlotOpRebuildScan {
        scheduled,
        abi_rebuilds: abi,
        ..
    } = scan(&HashSet::from([holder.clone()]));
    assert_eq!(
        scheduled,
        BTreeSet::from([("dev-libs".to_string(), "bar".to_string()), holder])
    );
    assert_eq!(
        abi,
        vec![(
            "dev-libs/bar-2.0".to_string(),
            "dev-libs/holder-1.0".to_string()
        )],
        "provider and consumer display pair"
    );
    let SlotOpRebuildScan {
        scheduled: unwalked,
        abi_rebuilds: abi,
        ..
    } = scan(&HashSet::new());
    assert!(
        unwalked.is_empty() && abi.is_empty(),
        "not walked, not reachable: skipped"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// An installed consumer that is **upgrading in the same run** still
/// contributes the `(provider, consumer)` display pair Portage lists under
/// "causing rebuilds". Portage's `_compute_abi_rebuild_info` walks
/// `_slot_operator_deps` and accepts a merge-bound replacement of the installed
/// parent, upgrade or rebuild (`depgraph.py:1076-1090`); the cell has 48 rows
/// where portuale has 34 because the scan's `in_graph && !already` skip
/// (`rebuild_scan.rs:158`) drops every merge-bound consumer.
/// Portage: depgraph.py, _compute_abi_rebuild_info
#[test]
fn slot_operator_rebuild_scan_pairs_a_consumer_upgrading_in_the_same_run() {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let base = TempDir::new("portage-repo-slotop-601-upgrading-consumer");
    // vdb: provider 5.42 at 0/5.42 and its built-atom consumer at 0.
    for (name, slot, rdepend) in [
        ("p589dprov-5.42", "0/5.42", ""),
        ("p589dvirt-1", "0", "dev-libs/p589dprov:0/5.42="),
    ] {
        let d = base.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    // Tree: the 5.44 provider, plus the consumer's installed version (the
    // replacement parent whose live `:=` accepts the new sub-slot).
    let repo = base.join("repo");
    let write_pkg = |pkg: &str, pv: &str, slot: &str, rdepend: &str| {
        let dir = repo.join("dev-libs").join(pkg);
        std::fs::create_dir_all(&dir).unwrap();
        let mut body = format!(
            "EAPI=8\nDESCRIPTION=\"601 upgrading consumer\"\nSLOT=\"{slot}\"\nKEYWORDS=\"amd64\"\n"
        );
        if !rdepend.is_empty() {
            writeln!(body, "RDEPEND=\"{rdepend}\"").unwrap();
        }
        std::fs::write(dir.join(format!("{pkg}-{pv}.ebuild")), &body).unwrap();
        let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
        let mut entry =
            "DEFINED_PHASES=-\nDESCRIPTION=601 upgrading consumer\nEAPI=8\n".to_string();
        if !rdepend.is_empty() {
            writeln!(entry, "RDEPEND={rdepend}").unwrap();
        }
        writeln!(entry, "KEYWORDS=amd64\nSLOT={slot}\n_md5_={md5}").unwrap();
        let cachedir = repo.join("metadata/md5-cache/dev-libs");
        std::fs::create_dir_all(&cachedir).unwrap();
        std::fs::write(cachedir.join(format!("{pkg}-{pv}")), entry).unwrap();
    };
    write_pkg("p589dprov", "5.44", "0/5.44", "");
    write_pkg("p589dvirt", "1", "0", "dev-libs/p589dprov:=");
    let repos = vec![RepoConfig {
        name: "testrepo".to_string(),
        location: repo.clone(),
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
    let provider = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "5.42".into(),
            to: "5.44".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("5.44".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "p589dprov", "5.44")
    };
    // The consumer is merge-bound for an upgrade in this same run: Portage
    // still lists it in the block.
    let consumer = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1".into(),
            to: "2".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "p589dvirt", "2")
    };
    // Mirror the real call site (`assemble.rs:41-43`): the consumer is in the
    // narrowed scan scope, so the same-slot arm is reachable and only the
    // `in_graph && !already` skip stands between the scan and the pair.
    let reach: HashSet<(String, String)> =
        HashSet::from([("dev-libs".to_string(), "p589dvirt".to_string())]);
    let scope_set: HashSet<(String, String)> = HashSet::from([
        ("dev-libs".to_string(), "p589dprov".to_string()),
        ("dev-libs".to_string(), "p589dvirt".to_string()),
    ]);
    let SlotOpRebuildScan {
        abi_rebuilds: abi, ..
    } = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        scope: Some(&scope_set),
        update: true,
        ..scan_args(
            &base,
            &[provider, consumer],
            &reach,
            crate::test_gate(&repos),
        )
    });
    // Portage's block names the merge-bound replacement (`depgraph.py:1076-1090`),
    // not the installed version the scan reads from the vdb
    // (`rebuild_scan.rs:172`).
    assert_eq!(
        abi,
        vec![(
            "dev-libs/p589dprov-5.44".to_string(),
            "dev-libs/p589dvirt-2".to_string()
        )],
        "an upgrading consumer appears under its merge-bound replacement"
    );
    let _ = fs::remove_dir_all(&base);
}

/// VDB + repo for the stale-pin arm: installed `prov` at `prov_slot`, and an
/// installed `user-1.0` consumer recording `recorded`, with a tree ebuild for
/// the consumer carrying the live `dev-libs/prov:=` atom (it accepts any
/// sub-slot, so only the recorded pins can refuse the rebuild).
pub(super) fn stale_pin_base(
    prov_version: &str,
    prov_slot: &str,
    recorded: &str,
) -> (TempDir, Vec<RepoConfig>) {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let base = TempDir::new("portage-repo-slotop-stale");
    for (name, slot, rdepend) in [
        (
            format!("prov-{prov_version}"),
            prov_slot.to_string(),
            String::new(),
        ),
        (
            "user-1.0".to_string(),
            "0".to_string(),
            recorded.to_string(),
        ),
    ] {
        let d = base.join("var/db/pkg/dev-libs").join(&name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    let repo = base.join("repo");
    let dir = repo.join("dev-libs/user");
    std::fs::create_dir_all(&dir).unwrap();
    let body = "EAPI=8\nDESCRIPTION=\"stale pin\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"dev-libs/prov:=\"\n";
    std::fs::write(dir.join("user-1.0.ebuild"), body).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=stale pin\nEAPI=8\n".to_string();
    writeln!(
        entry,
        "KEYWORDS=amd64\nRDEPEND=dev-libs/prov:=\nSLOT=0\n_md5_={md5}"
    )
    .unwrap();
    let cachedir = repo.join("metadata/md5-cache/dev-libs");
    std::fs::create_dir_all(&cachedir).unwrap();
    std::fs::write(cachedir.join("user-1.0"), entry).unwrap();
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
    (base, repos)
}

/// Charter property 1: under `--update --deep` a kept consumer whose recorded
/// `:=` names a sub-slot the installed provider no longer has is rebuilt,
/// even with no provider entry in the pass.
#[test]
fn slot_operator_rebuild_scan_rebuilds_a_stale_binding_in_a_deep_request() {
    let (base, repos) = stale_pin_base("5.44", "0/5.44", "dev-libs/prov:0/5.42=");
    let req = GraphEntry {
        outcome: PretendOutcome::New {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "req", "1.0")
    };
    let user = ("dev-libs".to_string(), "user".to_string());
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            std::slice::from_ref(&req),
            &HashSet::from([("dev-libs".to_string(), "req".to_string())]),
            crate::test_gate(&repos),
        )
    });
    assert_eq!(scan.scheduled, BTreeSet::from([user]));
    // No provider entry moves, so no display pair: the rebuild still
    // schedules, but Portage prints no block for an already-stale binding.
    assert!(scan.abi_rebuilds.is_empty(), "{:?}", scan.abi_rebuilds);
    assert!(scan.refused.is_empty(), "{:?}", scan.refused);
    let _ = fs::remove_dir_all(&base);
}

/// A kept consumer whose recorded `:=` is stale and that has no ebuild left
/// cannot be rebuilt: it is refused by name, not dropped silently.
#[test]
fn a_stale_consumer_with_no_ebuild_is_refused_by_name() {
    let (base, _repos) = stale_pin_base("5.44", "0/5.44", "dev-libs/prov:0/5.42=");
    let req = GraphEntry {
        outcome: PretendOutcome::New {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "req", "1.0")
    };
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            std::slice::from_ref(&req),
            &HashSet::from([("dev-libs".to_string(), "req".to_string())]),
            crate::test_gate(&[]),
        )
    });
    assert!(scan.scheduled.is_empty(), "{:?}", scan.scheduled);
    assert_eq!(scan.refused.len(), 1, "{:?}", scan.refused);
    let r = &scan.refused[0];
    assert!(r.no_ebuild, "{r:?}");
    assert!(r.consumer.contains("user"), "{r:?}");
    assert!(
        r.atom.ends_with('='),
        "the recorded := atom is named: {r:?}"
    );
    let _ = fs::remove_dir_all(&base);
}

/// Charter property 5: a consumer whose only ebuild is masked cannot be
/// rebuilt either, so its stale binding is named like a missing ebuild.
#[test]
fn a_stale_consumer_with_only_a_masked_ebuild_is_refused_by_name() {
    let (base, repos) = stale_pin_base("5.44", "0/5.44", "dev-libs/prov:0/5.42=");
    let cache = base.join("repo/metadata/md5-cache/dev-libs/user-1.0");
    let text = fs::read_to_string(&cache).unwrap();
    fs::write(&cache, text.replace("KEYWORDS=amd64", "KEYWORDS=~riscv")).unwrap();
    let req = GraphEntry {
        outcome: PretendOutcome::New {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "req", "1.0")
    };
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            std::slice::from_ref(&req),
            &HashSet::from([("dev-libs".to_string(), "req".to_string())]),
            crate::test_gate(&repos),
        )
    });
    assert!(scan.scheduled.is_empty(), "{:?}", scan.scheduled);
    assert_eq!(scan.refused.len(), 1, "{:?}", scan.refused);
    assert!(scan.refused[0].no_ebuild, "{:?}", scan.refused[0]);
    let _ = fs::remove_dir_all(&base);
}

/// The p573virt shape (§2.3): the plan moves the provider past a recorded
/// versioned pin, so the stale consumer is refused, not scheduled.
#[test]
fn slot_operator_rebuild_scan_does_not_schedule_a_consumer_whose_dependency_forbids_the_new_version()
 {
    let (base, repos) = stale_pin_base(
        "5.42",
        "0/5.42",
        "=dev-libs/prov-5.42* dev-libs/prov:0/5.42=",
    );
    let upgrade = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "5.42".into(),
            to: "5.44".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("5.44".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "prov", "5.44")
    };
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            std::slice::from_ref(&upgrade),
            &HashSet::from([("dev-libs".to_string(), "prov".to_string())]),
            crate::test_gate(&repos),
        )
    });
    assert!(scan.scheduled.is_empty(), "{:?}", scan.scheduled);
    assert_eq!(scan.refused.len(), 1, "{:?}", scan.refused);
    assert_eq!(
        scan.refused,
        vec![StalePinRefusal {
            consumer: "dev-libs/user-1.0".to_string(),
            atom: "=dev-libs/prov-5.42*".to_string(),
            provider: "dev-libs/prov-5.44".to_string(),
            no_ebuild: false,
            tree_pin: false,
        }]
    );
    let _ = fs::remove_dir_all(&base);
}

/// The scan of an upgrade `prov` 5.42 -> 5.44 against an installed `user`
/// that recorded `recorded`.
fn recorded_scan(recorded: &str) -> (TempDir, SlotOpRebuildScan) {
    let (base, repos) = stale_pin_base("5.42", "0/5.42", recorded);
    let upgrade = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "5.42".into(),
            to: "5.44".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("5.44".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "prov", "5.44")
    };
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            std::slice::from_ref(&upgrade),
            &HashSet::from([("dev-libs".to_string(), "prov".to_string())]),
            crate::test_gate(&repos),
        )
    });
    (base, scan)
}

/// PMS `sec:slot-dep`, charter property 1: a recorded `||` with an arm on
/// another package can be met without the provider, so it holds nothing back.
#[test]
fn stale_pin_recorded_or_with_an_arm_off_the_provider_holds_nothing_back() {
    let (base, scan) = recorded_scan(
        "|| ( =dev-libs/prov-5.42* =dev-libs/prov-5.40* =dev-libs/prov-5.38* ~dev-libs/core-1.0 ) dev-libs/prov:0/5.42=",
    );
    assert!(scan.refused.is_empty(), "{:?}", scan.refused);
    assert_eq!(
        scan.scheduled,
        BTreeSet::from([("dev-libs".to_string(), "user".to_string())])
    );
    let _ = fs::remove_dir_all(&base);
}

/// Scan with `tree_pin_refuses` (the pubgrub bridge's setting) for the shape of
/// `tree_pin_through_an_installed_or_arm_the_plan_replaces`: installed `prov-5.42`
/// upgraded to 5.44 by the plan, and an installed `user` recording `recorded`
/// whose tree ebuild reads `tree_rdepend`; `extra` are more graph entries.
fn tree_or_scan(
    recorded: &str,
    tree_rdepend: &str,
    extra: &[GraphEntry],
) -> (TempDir, SlotOpRebuildScan) {
    use md5::Digest as _;
    let (base, repos) = stale_pin_base("5.42", "0/5.42", recorded);
    let repo = &repos[0].location;
    let body = format!(
        "EAPI=8\nDESCRIPTION=\"stale pin\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"{tree_rdepend}\"\n"
    );
    fs::write(repo.join("dev-libs/user/user-1.0.ebuild"), &body).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    fs::write(
        repo.join("metadata/md5-cache/dev-libs/user-1.0"),
        format!(
            "DEFINED_PHASES=-\nDESCRIPTION=stale pin\nEAPI=8\nKEYWORDS=amd64\nRDEPEND={tree_rdepend}\nSLOT=0\n_md5_={md5}\n"
        ),
    )
    .unwrap();
    let mut entries = vec![GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "5.42".into(),
            to: "5.44".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("5.44".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "prov", "5.44")
    }];
    entries.extend_from_slice(extra);
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        tree_pin_refuses: true,
        dropped: &HashSet::new(),
        ..scan_args(
            &base,
            &entries,
            &HashSet::from([("dev-libs".to_string(), "prov".to_string())]),
            crate::test_gate(&repos),
        )
    });
    (base, scan)
}

/// Charter property 3 (the provider ends at its newest), PMS `sec:slot-dep`; S0
/// of the `selected_parent_atoms` question: the consumer's tree and record read
/// `|| ( =prov-5.42* core ) prov:0/5.42=`, `core` is not installed and not in the
/// plan, and the plan upgrades `prov`. `selected_parent_atoms` still counts the
/// arm `=prov-5.42*` (only the instance the plan replaces matches it), so the
/// scan files a tree-pin refusal. This is harmless: a refusal that has an arm
/// off the provider is turned by `tree_refusal_fix` into a request for the arm's
/// package, so the plan upgrades `prov`, merges `core` and rebuilds the consumer
/// (pmtest `test_793_both_solvers_rebuild_the_recorded_or_consumer[pubgrub]`);
/// the default solver and the fast plan never run with `tree_pin_refuses`. With
/// the arm's package in the plan, the in-graph arm is chosen and no refusal
/// remains.
#[test]
fn tree_pin_through_an_installed_or_arm_the_plan_replaces() {
    let recorded = "|| ( =dev-libs/prov-5.42* dev-libs/core ) dev-libs/prov:0/5.42=";
    let tree = "|| ( =dev-libs/prov-5.42* dev-libs/core ) dev-libs/prov:=";
    let (base, scan) = tree_or_scan(recorded, tree, &[]);
    assert!(scan.scheduled.is_empty(), "{:?}", scan.scheduled);
    assert_eq!(
        scan.refused,
        vec![StalePinRefusal {
            consumer: "dev-libs/user-1.0".to_string(),
            atom: "=dev-libs/prov-5.42*".to_string(),
            provider: "dev-libs/prov-5.44".to_string(),
            no_ebuild: false,
            tree_pin: true,
        }]
    );
    let _ = fs::remove_dir_all(&base);
    let core = GraphEntry {
        outcome: PretendOutcome::New {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "core", "1.0")
    };
    let (base, scan) = tree_or_scan(recorded, tree, &[core]);
    assert!(scan.refused.is_empty(), "{:?}", scan.refused);
    let _ = fs::remove_dir_all(&base);
}

/// A recorded `||` naming only the provider is a version menu: it still
/// holds the provider back.
#[test]
fn stale_pin_recorded_version_menu_still_holds_back() {
    let (base, scan) =
        recorded_scan("|| ( =dev-libs/prov-5.42* =dev-libs/prov-5.40* ) dev-libs/prov:0/5.42=");
    assert!(scan.scheduled.is_empty(), "{:?}", scan.scheduled);
    assert_eq!(
        scan.refused,
        vec![StalePinRefusal {
            consumer: "dev-libs/user-1.0".to_string(),
            atom: "=dev-libs/prov-5.42*".to_string(),
            provider: "dev-libs/prov-5.44".to_string(),
            no_ebuild: false,
            tree_pin: false,
        }]
    );
    let _ = fs::remove_dir_all(&base);
}

/// The p727 shape: without `--deep`/`--update`, a walked consumer whose
/// provider the plan leaves alone stays out of the plan.
#[test]
fn slot_operator_rebuild_scan_non_deep_keeps_a_walked_consumer_out() {
    let (base, repos) = stale_pin_base("5.42", "0/5.42", "dev-libs/prov:0/5.41=");
    let user_entry = GraphEntry {
        outcome: PretendOutcome::AlreadyInstalled {
            version: "1.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "user", "1.0")
    };
    let user = ("dev-libs".to_string(), "user".to_string());
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        walked_installed: &HashSet::from([user.clone()]),
        top_level_cps: &HashSet::from([("dev-libs".to_string(), "req".to_string())]),
        ..scan_args(
            &base,
            std::slice::from_ref(&user_entry),
            &HashSet::from([user.clone()]),
            crate::test_gate(&repos),
        )
    });
    assert!(scan.scheduled.is_empty(), "{:?}", scan.scheduled);
    assert!(scan.refused.is_empty(), "{:?}", scan.refused);
    let _ = fs::remove_dir_all(&base);
}

/// Without `--deep`: a consumer outside the walk whose provider the plan moves
/// is rebuilt.
#[test]
fn slot_operator_rebuild_scan_schedules_an_outside_consumer_whose_provider_moves_without_deep() {
    let (base, repos) = stale_pin_base("5.42", "0/5.42", "dev-libs/prov:0/5.42=");
    let upgrade = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "5.42".into(),
            to: "5.44".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("5.44".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "prov", "5.44")
    };
    let user = ("dev-libs".to_string(), "user".to_string());
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        top_level_cps: &HashSet::from([("dev-libs".to_string(), "prov".to_string())]),
        ..scan_args(
            &base,
            std::slice::from_ref(&upgrade),
            &HashSet::from([("dev-libs".to_string(), "prov".to_string())]),
            crate::test_gate(&repos),
        )
    });
    assert_eq!(scan.scheduled, BTreeSet::from([user]));
    assert_eq!(
        scan.abi_rebuilds,
        vec![(
            "dev-libs/prov-5.44".to_string(),
            "dev-libs/user-1.0".to_string()
        )]
    );
    assert!(scan.refused.is_empty(), "{:?}", scan.refused);
    let _ = fs::remove_dir_all(&base);
}

/// The unsatisfied-oneshot oracle shape: a same-version reinstall of the
/// provider moves nothing, so without `--deep` a stale consumer stays out
/// (Portage re-merges the provider and rebuilds nothing).
#[test]
fn slot_operator_rebuild_scan_ignores_a_same_version_reinstall_without_deep() {
    let (base, repos) = stale_pin_base("5.42", "0/5.42", "dev-libs/prov:0/5.41=");
    let reinstall = GraphEntry {
        outcome: PretendOutcome::Reinstall {
            version: "5.42".into(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        },
        slot: Some("0".into()),
        sub_slot: Some("5.42".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "prov", "5.42")
    };
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        top_level_cps: &HashSet::from([("dev-libs".to_string(), "prov".to_string())]),
        ..scan_args(
            &base,
            std::slice::from_ref(&reinstall),
            &HashSet::from([("dev-libs".to_string(), "prov".to_string())]),
            crate::test_gate(&repos),
        )
    });
    assert!(scan.scheduled.is_empty(), "{:?}", scan.scheduled);
    assert!(scan.refused.is_empty(), "{:?}", scan.refused);
    let _ = fs::remove_dir_all(&base);
}

/// VDB + repo for a two-provider stale pin: installed `prov` and `prov2`,
/// and an installed `user-1.0` consumer recording a stale `:=` on each,
/// with a tree ebuild for the consumer naming only `prov2`.
fn stale_pin_two_base() -> (TempDir, Vec<RepoConfig>) {
    use md5::Digest as _;
    use std::fmt::Write as _;
    let base = TempDir::new("portage-repo-slotop-stale-two");
    for (name, slot, rdepend) in [
        ("prov-5.42", "0/5.42", ""),
        ("prov2-1.0", "0/1", ""),
        ("user-1.0", "0", "dev-libs/prov:0/5.41= dev-libs/prov2:0/0="),
    ] {
        let d = base.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    }
    let repo = base.join("repo");
    let dir = repo.join("dev-libs/user");
    std::fs::create_dir_all(&dir).unwrap();
    let body = "EAPI=8\nDESCRIPTION=\"stale pin two\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\nRDEPEND=\"dev-libs/prov2:=\"\n";
    std::fs::write(dir.join("user-1.0.ebuild"), body).unwrap();
    let md5 = portage_util::hex_lower(&md5::Md5::digest(body.as_bytes()));
    let mut entry = "DEFINED_PHASES=-\nDESCRIPTION=stale pin two\nEAPI=8\n".to_string();
    writeln!(
        entry,
        "KEYWORDS=amd64\nRDEPEND=dev-libs/prov2:=\nSLOT=0\n_md5_={md5}"
    )
    .unwrap();
    let cachedir = repo.join("metadata/md5-cache/dev-libs");
    std::fs::create_dir_all(&cachedir).unwrap();
    std::fs::write(cachedir.join("user-1.0"), entry).unwrap();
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
    (base, repos)
}

/// A two-provider consumer is scheduled when any stale pin survives: the
/// first pin names a provider the tree dropped (nothing to repair), the
/// second names one the tree keeps and the run moves.
#[test]
fn slot_operator_rebuild_scan_considers_every_stale_provider() {
    let (base, repos) = stale_pin_two_base();
    let upgrade = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1.0".into(),
            to: "2.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("2".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "prov2", "2.0")
    };
    let user = ("dev-libs".to_string(), "user".to_string());
    let scan = slot_operator_rebuild_scan(SlotOperatorRebuildScanArgs {
        update: true,
        ..scan_args(
            &base,
            std::slice::from_ref(&upgrade),
            &HashSet::from([("dev-libs".to_string(), "prov2".to_string())]),
            crate::test_gate(&repos),
        )
    });
    assert_eq!(scan.scheduled, BTreeSet::from([user]));
    assert_eq!(
        scan.abi_rebuilds,
        vec![(
            "dev-libs/prov2-2.0".to_string(),
            "dev-libs/user-1.0".to_string()
        )]
    );
    assert!(scan.refused.is_empty(), "{:?}", scan.refused);
    let _ = fs::remove_dir_all(&base);
}

/// Plan-level pin of the host `pvuDN @world` shape: a consumer outside the walk
/// bound to `w738prov:0/3=` while the provider upgrades 3 -> 4 settles with no
/// slot conflict, one merge-bound entry per slot, and the consumer rebuilt
/// (charter property 1: a stale binding repairs instead of conflicting). The
/// stale pool binary bakes `w738prov:0/3=`, so the update probe masks it in the
/// same step and the source ebuild, which binds `:=`, supplies the rebuild.
#[test]
fn stale_pin_stale_bound_consumer_rebuilds_with_one_entry_per_slot() {
    use super::tests_consumer_pin_conflict::{hermetic_root, request_in};
    use std::collections::HashMap;
    let root = hermetic_root(&["dev-libs/w738prov"]);
    let install = |name: &str, slot: &str, rdepend: &str| {
        let d = root.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("EAPI"), "8\n").unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
        fs::write(d.join("repository"), "testrepo\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    install("w738prov-3", "0/3", "");
    install("w738cons-1", "0", "dev-libs/w738prov:0/3=");
    let mut req = request_in(&root, &["dev-libs/w738prov"]);
    req.update = true;
    req.deep = Deep::Unlimited;
    req.usepkg = true;
    let mut seeds: Vec<String> = fs::read_to_string(root.join("var/lib/portage/world"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('@'))
        .map(String::from)
        .collect();
    seeds.extend(req.config.profile_packages.iter().cloned());
    seeds.extend(req.config.system_packages.iter().cloned());
    seeds.sort();
    seeds.dedup();
    req.config.blocker_retry_seed_atoms = seeds.clone();
    req.config.complete_seed_atoms = seeds;
    req.config.scanned_binpkgs = Some(vec![HashMap::from([
        ("CPV".to_string(), "dev-libs/w738cons-1".to_string()),
        ("EAPI".to_string(), "8".to_string()),
        ("KEYWORDS".to_string(), "amd64".to_string()),
        ("SLOT".to_string(), "0".to_string()),
        ("REPO".to_string(), "testrepo".to_string()),
        ("RDEPEND".to_string(), "dev-libs/w738prov:0/3=".to_string()),
        ("BUILD_ID".to_string(), "1".to_string()),
        ("BUILD_TIME".to_string(), "1000".to_string()),
    ])]);
    let result = req
        .resolve()
        .unwrap_or_else(|e| panic!("resolving the #738 shape failed: {e}"));
    assert!(
        matches!(result.outcome, ResolveOutcome::Complete),
        "no abort: {:?}",
        result.outcome
    );
    assert!(
        result.slot_conflicts.is_empty(),
        "{:?}",
        result.slot_conflicts
    );
    assert_eq!(
        result.abi_rebuilds,
        vec![(
            "dev-libs/w738prov-4".to_string(),
            "dev-libs/w738cons-1".to_string()
        )],
        "the stale-pin arm files the rebuild pair"
    );
    let merge_bound: Vec<&GraphEntry> = result
        .entries
        .iter()
        .filter(|e| {
            matches!(
                e.outcome,
                PretendOutcome::New { .. }
                    | PretendOutcome::Upgrade { .. }
                    | PretendOutcome::Downgrade { .. }
                    | PretendOutcome::Reinstall { .. }
            )
        })
        .collect();
    let mut slots = std::collections::HashSet::new();
    for e in &merge_bound {
        assert!(
            slots.insert((e.category.clone(), e.package.clone(), e.slot.clone())),
            "one merge-bound entry per slot: {} {} {:?} {:?}",
            e.category,
            e.package,
            e.slot,
            e.outcome
        );
    }
    let prov: Vec<&&GraphEntry> = merge_bound
        .iter()
        .filter(|e| e.package == "w738prov")
        .collect();
    assert_eq!(
        prov.iter().map(|e| &e.outcome).collect::<Vec<_>>(),
        vec![&PretendOutcome::Upgrade {
            from: "3".to_string(),
            to: "4".to_string(),
        }],
        "{:?}",
        result.entries
    );
    let cons: Vec<&&GraphEntry> = merge_bound
        .iter()
        .filter(|e| e.package == "w738cons")
        .collect();
    assert_eq!(cons.len(), 1, "{:?}", result.entries);
    match &cons[0].outcome {
        PretendOutcome::Reinstall {
            version,
            slot_operator_rebuild,
            ..
        } => {
            assert_eq!(version, "1");
            assert!(
                *slot_operator_rebuild,
                "the consumer row is the stale-pin rebuild: {:?}",
                cons[0]
            );
        }
        other => panic!("consumer is rebuilt, not kept: {other:?}"),
    }
    assert_eq!(
        cons[0].source,
        CandidateSource::Ebuild,
        "the stale binary is masked and the ebuild rebuild binds the new provider"
    );
    assert!(
        result.skipped_updates.is_empty(),
        "{:?}",
        result.skipped_updates
    );
    let _ = fs::remove_dir_all(&root);
}

/// Charter property 5: the refusal the scan files reaches the resolver's
/// result, so the renderer can tell the user. `p698reinst-1` is installed
/// recording the plain pin `=dev-libs/p569prov-5.42*`; upgrading the provider
/// leaves it stale. (The shared fixtures' `p569virt-1` records a `||` with an
/// arm off the provider, so it is rebuilt instead: PMS `sec:slot-dep`.)
#[test]
fn resolve_reports_a_stale_binding_the_plan_cannot_repair() {
    use crate::tests::tests_consumer_pin_conflict::{hermetic_root, request_in};
    let root = hermetic_root(&[]);
    let entry = root.join("var/db/pkg/dev-libs/p698reinst-1");
    fs::create_dir_all(&entry).unwrap();
    for (key, text) in [
        ("CATEGORY", "dev-libs"),
        ("EAPI", "8"),
        ("SLOT", "0"),
        ("repository", "testrepo"),
        (
            "RDEPEND",
            "=dev-libs/p569prov-5.42* dev-libs/p569prov:0/5.42=",
        ),
    ] {
        fs::write(entry.join(key), format!("{text}\n")).unwrap();
    }
    let mut req = request_in(&root, &["dev-libs/p569prov"]);
    req.update = true;
    let result = req.resolve().expect("the plan resolves");
    assert_eq!(
        result.stale_pin_refusals,
        vec![StalePinRefusal {
            consumer: "dev-libs/p698reinst-1".to_string(),
            atom: "=dev-libs/p569prov-5.42*".to_string(),
            provider: "dev-libs/p569prov-5.44".to_string(),
            no_ebuild: false,
            tree_pin: false,
        }]
    );
}
