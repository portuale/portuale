use super::*;

#[test]
fn reverse_pin_withhold_reports_a_skip_notice() {
    // Walk-level #92 shape on the committed wh fixtures: the
    // installed `whtarget-1.0` runtime pin is enforced (S1), the
    // upgrade settles installed, and the withheld 2.0 is reported
    // -- no conflict ever forms. Grounded on the staged real
    // capture (merge `whpuller-2.0` + `WARNING`, rc 0).
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let config = test_config();
    let mut puller = graph_entry("dev-libs", "whpuller", "2.0");
    puller.outcome = PretendOutcome::Upgrade {
        from: "1.0".into(),
        to: "2.0".into(),
    };
    let mut blocker = graph_entry("dev-libs", "whblocker", "1.0");
    blocker.outcome = PretendOutcome::AlreadyInstalled {
        version: "1.0".into(),
    };
    let entries = vec![puller, blocker];
    let enforced = vec![RevDepPin {
        cp: ("dev-libs".to_string(), "whblocker".to_string()),
        atom: "~dev-libs/whblocker-1.0".to_string(),
        raw_atom: "~dev-libs/whblocker-1.0".to_string(),
        built_render: Vec::new(),
        holder_open: false,
        consumer: (
            "dev-libs".to_string(),
            "whtarget".to_string(),
            "1.0".to_string(),
        ),
    }];
    let skipped = constraint_withheld_updates(
        crate::test_gate(&repos),
        &root,
        &config,
        &entries,
        &enforced,
        &HashMap::new(),
    );
    assert_eq!(skipped.len(), 1);
    let s = &skipped[0];
    assert_eq!(
        (s.category.as_str(), s.package.as_str()),
        ("dev-libs", "whblocker")
    );
    assert_eq!(s.skipped_version, "2.0");
    assert_eq!(s.atom, "~dev-libs/whblocker-1.0");
    assert!(s.consumer_cpv.contains("whtarget-1.0"));
    assert!(s.consumer_installed);
}

/// Two installed consumers recording the same pin atom are two parents:
/// Portage keeps one `(parent, atom)` pair per parent
/// (`depgraph.py:2107-2121`), so the skip block names both.
#[test]
fn two_consumers_of_the_same_pin_atom_each_get_a_row() {
    let root = super::tests_consumer_pin_conflict::hermetic_root(&[]);
    // The fixture vdb ships `whtarget-1.0` recording `~whblocker-1.0`; add a
    // second installed consumer with the same recorded atom.
    let second = root.join("var/db/pkg/dev-libs/whconsumer-b-1.0");
    fs::create_dir_all(&second).unwrap();
    fs::write(second.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(second.join("SLOT"), "0\n").unwrap();
    fs::write(second.join("USE"), "\n").unwrap();
    fs::write(second.join("RDEPEND"), "~dev-libs/whblocker-1.0\n").unwrap();
    fs::write(second.join("repository"), "testrepo\n").unwrap();

    let repos = find_repos(&fixtures_root()).expect("fixture repos.conf must resolve");
    let mut puller = graph_entry("dev-libs", "whpuller", "2.0");
    puller.outcome = PretendOutcome::Upgrade {
        from: "1.0".into(),
        to: "2.0".into(),
    };
    let mut blocker = graph_entry("dev-libs", "whblocker", "1.0");
    blocker.outcome = PretendOutcome::AlreadyInstalled {
        version: "1.0".into(),
    };
    let pin = |consumer: &str| RevDepPin {
        cp: ("dev-libs".to_string(), "whblocker".to_string()),
        atom: "~dev-libs/whblocker-1.0".to_string(),
        raw_atom: "~dev-libs/whblocker-1.0".to_string(),
        built_render: Vec::new(),
        holder_open: false,
        consumer: (
            "dev-libs".to_string(),
            consumer.to_string(),
            "1.0".to_string(),
        ),
    };
    let enforced = vec![pin("whtarget"), pin("whconsumer-b")];
    let skipped = constraint_withheld_updates(
        crate::test_gate(&repos),
        &root,
        &test_config(),
        &[puller, blocker],
        &enforced,
        &HashMap::new(),
    );
    let mut consumers: Vec<&str> = skipped
        .iter()
        .map(|s| s.consumer_cpv.split(':').next().unwrap())
        .collect();
    consumers.sort();
    assert_eq!(
        consumers,
        vec!["dev-libs/whconsumer-b-1.0", "dev-libs/whtarget-1.0"],
        "both installed consumers of the withheld version are named: {skipped:?}"
    );
    assert_eq!(skipped.len(), 2);
    assert!(skipped.iter().all(|s| s.skipped_version == "2.0"));
}

/// A dropped rebuild of the installed version is a missed update unless it is a
/// binary built before the installed instance; the row names what was planned.
#[test]
fn a_dropped_rebuild_is_reported_unless_an_older_binary() {
    let root = tmp_vdb("dev-libs", "samepkg-1.0", &[("BUILD_TIME", b"2000\n")]);
    let mut entry = graph_entry("dev-libs", "samepkg", "1.0");
    entry.outcome = PretendOutcome::Reinstall {
        version: "1.0".into(),
        changed_flags: Vec::new(),
        deps_changed: false,
        slot_changed: false,
        rebuilt_binary: false,
        new_repo: false,
        slot_operator_rebuild: false,
    };
    assert_eq!(masked_rebuild(&root, &entry).unwrap().build_id, None);
    entry.source = CandidateSource::Binary;
    entry.build_time = Some(1000);
    assert_eq!(masked_rebuild(&root, &entry), None);
    entry.build_time = Some(3000);
    let rebuild = masked_rebuild(&root, &entry).unwrap();
    assert_eq!(rebuild.build_id.as_deref(), Some(""));

    // The pin's row carries the planned binary, not the tree ebuild.
    let mut settled = graph_entry("dev-libs", "samepkg", "1.0");
    settled.outcome = PretendOutcome::AlreadyInstalled {
        version: "1.0".into(),
    };
    let pin = RevDepPin {
        cp: ("dev-libs".to_string(), "samepkg".to_string()),
        atom: "dev-libs/samepkg[nginx]".to_string(),
        raw_atom: "dev-libs/samepkg[nginx]".to_string(),
        built_render: Vec::new(),
        holder_open: false,
        consumer: (
            "dev-libs".to_string(),
            "whtarget".to_string(),
            "1.0".to_string(),
        ),
    };
    let rebuilds = HashMap::from([(
        (pin.cp.clone(), pin.atom.clone(), pin.consumer.clone()),
        rebuild,
    )]);
    let repos = find_repos(&fixtures_root()).expect("fixture repos.conf must resolve");
    let rows = |rebuilds| {
        constraint_withheld_updates(
            crate::test_gate(&repos),
            &root,
            &test_config(),
            std::slice::from_ref(&settled),
            std::slice::from_ref(&pin),
            rebuilds,
        )
    };
    let skipped = rows(&rebuilds);
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(skipped[0].skipped_version, "1.0");
    assert_eq!(skipped[0].skipped_build_id.as_deref(), Some(""));
    assert!(rows(&HashMap::new()).is_empty(), "nothing was planned");
}
