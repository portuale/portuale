use super::*;

/// The prune trigger also fires on the conflict half alone: direct-solve removal
/// rows with a non-empty replace set restart like a mask-half pass.
#[test]
fn slot_operator_prune_rebuilds_fires_on_conflict_source_only() {
    let dir = slotundo_temp_dir("253-prune-conflict");
    let config = test_config();
    let opts = CtxOpts161 {
        backtrack_max: 20,
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, Vec::new(), &opts);
    let mut grown = BacktrackParams::default();
    grown
        .slot_operator_replace_installed
        .insert(("app-misc".to_string(), "pcons".to_string()));
    let mut pass = pass_161();
    pass.skipped_updates.push(SkippedUpdate {
        category: "dev-libs".to_string(),
        package: "slotconflicttarget".to_string(),
        slot: "0".to_string(),
        skipped_version: "2.0".to_string(),
        skipped_sub_slot: "0".to_string(),
        skipped_repo: "testrepo".to_string(),
        skipped_use: Vec::new(),
        skipped_build_id: None,
        atom: "<dev-libs/slotconflicttarget-2.0".to_string(),
        consumer_cpv: "dev-libs/slotconflictoldconsumer-1.0".to_string(),
        consumer_build_id: None,
        consumer_installed: false,
        consumer_use: Vec::new(),
        missed_targets_running_root: false,
        consumer_targets_running_root: false,
    });
    let decision = collect_feedback(&ctx, &grown, &mut pass, &config);
    let PassDecision::Feedback(BacktrackFeedback::Config { params: out }) = decision else {
        panic!("a conflict-source-only pass restarts with prune_rebuilds");
    };
    assert!(out.prune_rebuilds, "the prune latch is set");
    assert!(
        out.slot_operator_replace_installed.is_empty(),
        "the prune clears the replace set"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// With neither half present the trigger stays quiet.
#[test]
fn slot_operator_prune_rebuilds_stays_quiet_without_missed_updates() {
    let dir = slotundo_temp_dir("253-prune-quiet");
    let config = test_config();
    let opts = CtxOpts161 {
        backtrack_max: 20,
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, Vec::new(), &opts);
    let mut grown = BacktrackParams::default();
    grown
        .slot_operator_replace_installed
        .insert(("app-misc".to_string(), "pcons".to_string()));
    let mut pass = pass_161();
    let decision = collect_feedback(&ctx, &grown, &mut pass, &config);
    assert!(
        matches!(decision, PassDecision::Settle { .. }),
        "no missed updates, no prune restart"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The use-overlay fold appends new flips without duplicating pairs.
#[test]
fn collect_feedback_folds_the_use_overlay_without_duplicating() {
    let dir = slotundo_temp_dir("161-cf-over");
    let config = test_config();
    let opts = CtxOpts161::default();
    let ctx = ctx_161(&dir, &config, Vec::new(), &opts);
    let cp = ("dev-libs".to_string(), "overpkg".to_string());
    let mut pass = pass_161();
    pass.use_overlay
        .insert(cp.clone(), HashMap::from([("flag".to_string(), true)]));
    pass.use_change_overlay = vec![
        AutounmaskChange {
            atom: "=dev-libs/overpkg-1.0".to_string(),
            token: "+flag".to_string(),
            dep_chain: Vec::new(),
            trigger: None,
            mask_entry: None,
        },
        AutounmaskChange {
            atom: "=dev-libs/overpkg-1.0".to_string(),
            token: "-other".to_string(),
            dep_chain: Vec::new(),
            trigger: None,
            mask_entry: None,
        },
    ];
    let params = BacktrackParams::default();
    let mut grown = params.clone();
    grown.autounmask_use_change_records.push(AutounmaskChange {
        atom: "=dev-libs/overpkg-1.0".to_string(),
        token: "-other".to_string(),
        dep_chain: Vec::new(),
        trigger: None,
        mask_entry: None,
    });
    let decision = collect_feedback(&ctx, &grown, &mut pass, &config);
    let PassDecision::Settle { params: out } = decision else {
        panic!("a quiet pass settles");
    };
    assert_eq!(
        out.autounmask_use_config.get(&cp),
        Some(&HashMap::from([("flag".to_string(), true)]))
    );
    let records: Vec<(&str, &str)> = out
        .autounmask_use_change_records
        .iter()
        .map(|r| (r.atom.as_str(), r.token.as_str()))
        .collect();
    assert_eq!(
        records,
        vec![
            ("=dev-libs/overpkg-1.0", "-other"),
            ("=dev-libs/overpkg-1.0", "+flag")
        ]
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Two want-atoms one version satisfies become retry constraints.
#[test]
fn collect_feedback_solves_a_two_want_conflict_into_constraints() {
    let dir = slotundo_temp_dir("161-cf-solv");
    let config = test_config();
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let opts = CtxOpts161 {
        backtrack_max: 1,
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, repos, &opts);
    let mut pass = pass_161();
    pass.slot_conflicts = vec![souprov_conflict_161()];
    let key = ("dev-libs".to_string(), "souprov".to_string());
    pass.slot_want.insert(
        key.clone(),
        vec![
            "dev-libs/souprov".to_string(),
            ">=dev-libs/souprov-2.0".to_string(),
        ],
    );
    let decision = collect_feedback(&ctx, &BacktrackParams::default(), &mut pass, &config);
    let PassDecision::Feedback(BacktrackFeedback::Config { params: out }) = decision else {
        panic!("a solvable conflict retries with constraints");
    };
    assert_eq!(
        out.slot_constraints.get(&key),
        Some(&vec![
            "dev-libs/souprov".to_string(),
            ">=dev-libs/souprov-2.0".to_string()
        ])
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A lone want-atom falls through to the mask trial.
#[test]
fn collect_feedback_keeps_a_single_want_out_of_constraints() {
    let dir = slotundo_temp_dir("161-cf-single");
    let config = test_config();
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let opts = CtxOpts161 {
        backtrack_max: 1,
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, repos, &opts);
    let key = ("dev-libs".to_string(), "souprov".to_string());
    let mut pass = pass_161();
    pass.slot_conflicts = vec![souprov_conflict_161()];
    pass.slot_want
        .insert(key.clone(), vec!["dev-libs/souprov".to_string()]);
    let decision = collect_feedback(&ctx, &BacktrackParams::default(), &mut pass, &config);
    assert!(
        matches!(
            decision,
            PassDecision::Feedback(BacktrackFeedback::SlotConflict { .. })
        ),
        "a single want falls through to the mask trial"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Retry constraints append only missing wants.
#[test]
fn collect_feedback_does_not_duplicate_logged_constraints() {
    let dir = slotundo_temp_dir("161-cf-dup");
    let config = test_config();
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let opts = CtxOpts161 {
        backtrack_max: 1,
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, repos, &opts);
    let mut pass = pass_161();
    pass.slot_conflicts = vec![souprov_conflict_161()];
    let key = ("dev-libs".to_string(), "souprov".to_string());
    let wants = vec![
        "dev-libs/souprov".to_string(),
        ">=dev-libs/souprov-2.0".to_string(),
    ];
    pass.slot_want.insert(key.clone(), wants.clone());
    let mut grown = BacktrackParams::default();
    grown
        .slot_constraints
        .insert(key.clone(), vec![wants[0].clone()]);
    let decision = collect_feedback(&ctx, &grown, &mut pass, &config);
    let PassDecision::Feedback(BacktrackFeedback::Config { params: out }) = decision else {
        panic!("a solvable conflict retries with constraints");
    };
    assert_eq!(out.slot_constraints.get(&key), Some(&wants));
    let _ = fs::remove_dir_all(&dir);
}

/// A stuck pass records an empty rebuild list instead of scanning.
#[test]
fn collect_feedback_reports_no_rebuilds_when_the_pass_is_stuck() {
    let dir = slotundo_temp_dir("161-cf-nvc");
    let d = dir.join("var/db/pkg/dev-libs/stale-1.0");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
    fs::write(d.join("SLOT"), "0\n").unwrap();
    fs::write(d.join("RDEPEND"), "dev-libs/bar:2/2=\n").unwrap();
    let config = test_config();
    // Excluded so the scan stays quiet; isolates the gate below.
    let reachable: HashSet<(String, String)> =
        HashSet::from([("dev-libs".to_string(), "stale".to_string())]);
    let excluded = vec!["dev-libs/stale".to_string()];
    let opts = CtxOpts161 {
        reachable: reachable.clone(),
        backtrack_max: 1,
        excluded: excluded.clone(),
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, Vec::new(), &opts);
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
    let mut pass = pass_161();
    pass.entries = vec![bar_upgrade];
    pass.suppressed_nvc = true;
    let decision = collect_feedback(&ctx, &BacktrackParams::default(), &mut pass, &config);
    assert!(
        matches!(decision, PassDecision::DeadEnd { .. }),
        "an unsatisfiable pass is a dead end"
    );
    assert_eq!(pass.abi_rebuilds, Some(Vec::new()));
    let _ = fs::remove_dir_all(&dir);
}

/// An enforced reverse pin is retained once (append then dedup legs).
#[test]
fn collect_feedback_keeps_an_enforced_pin_single() {
    let dir = slotundo_temp_dir("161-cf-enf");
    let mk = |name: &str, rdepend: &str| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), "0\n").unwrap();
        fs::write(d.join("USE"), "\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    mk("pinner-1.0", "=dev-libs/souprov-1.0");
    // The upgraded instance: an unwalked consumer atom matching nothing installed never pins.
    mk("souprov-1.0", "");
    let config = test_config();
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let reachable: HashSet<(String, String)> =
        HashSet::from([("dev-libs".to_string(), "pinner".to_string())]);
    let opts = CtxOpts161 {
        reachable: reachable.clone(),
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, repos, &opts);
    let souprov_upgrade = GraphEntry {
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "souprov".into(),
        outcome: PretendOutcome::Upgrade {
            from: "1.0".into(),
            to: "2.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("2".into()),
        repo_name: Some("testrepo".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "souprov", "2.0")
    };
    // The scan finds exactly this pin.
    let pin = RevDepPin {
        cp: ("dev-libs".to_string(), "souprov".to_string()),
        atom: "=dev-libs/souprov-1.0".to_string(),
        raw_atom: "=dev-libs/souprov-1.0".to_string(),
        built_render: Vec::new(),
        holder_open: false,
        consumer: (
            "dev-libs".to_string(),
            "pinner".to_string(),
            "1.0".to_string(),
        ),
    };
    let mut pass = pass_161();
    pass.entries = vec![souprov_upgrade.clone()];
    let decision = collect_feedback(&ctx, &BacktrackParams::default(), &mut pass, &config);
    let PassDecision::Feedback(BacktrackFeedback::RevDep { params: out }) = decision else {
        panic!("a newly enforced pin retries with config");
    };
    assert_eq!(out.reverse_dep_pins, vec![pin.clone()]);
    let mut pass2 = pass_161();
    pass2.entries = vec![souprov_upgrade];
    let mut grown = BacktrackParams::default();
    grown.reverse_dep_pins.push(pin.clone());
    grown.reverse_dep_masked.insert((
        ("dev-libs".to_string(), "souprov".to_string()),
        "=dev-libs/souprov-1.0".to_string(),
    ));
    let decision2 = collect_feedback(&ctx, &grown, &mut pass2, &config);
    let PassDecision::Settle { params: out2 } = decision2 else {
        panic!("a quiet pass settles");
    };
    assert_eq!(out2.reverse_dep_pins, vec![pin]);
    let _ = fs::remove_dir_all(&dir);
}

/// A dropped reverse pin is collected once across the three scan sites.
#[test]
fn collect_feedback_collects_a_dropped_pin_once() {
    let dir = slotundo_temp_dir("161-cf-drop");
    let mk = |name: &str, rdepend: &str| {
        let d = dir.join("var/db/pkg/dev-libs").join(name);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("CATEGORY"), "dev-libs\n").unwrap();
        fs::write(d.join("SLOT"), "0\n").unwrap();
        fs::write(d.join("USE"), "\n").unwrap();
        if !rdepend.is_empty() {
            fs::write(d.join("RDEPEND"), format!("{rdepend}\n")).unwrap();
        }
    };
    mk("pinner-1.0", "=dev-libs/souprov-1.0");
    // The upgraded instance: an unwalked consumer atom matching nothing installed never pins.
    mk("souprov-1.0", "");
    let config = test_config();
    let repos = find_repos(&fixtures_root()).expect("fixture repos");
    let reachable: HashSet<(String, String)> =
        HashSet::from([("dev-libs".to_string(), "pinner".to_string())]);
    let opts = CtxOpts161 {
        reachable: reachable.clone(),
        backtrack_max: 1,
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, repos, &opts);
    let souprov_upgrade = GraphEntry {
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "souprov".into(),
        outcome: PretendOutcome::Upgrade {
            from: "1.0".into(),
            to: "2.0".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("2".into()),
        repo_name: Some("testrepo".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "souprov", "2.0")
    };
    let pin = RevDepPin {
        cp: ("dev-libs".to_string(), "souprov".to_string()),
        atom: "=dev-libs/souprov-1.0".to_string(),
        raw_atom: "=dev-libs/souprov-1.0".to_string(),
        built_render: Vec::new(),
        holder_open: false,
        consumer: (
            "dev-libs".to_string(),
            "pinner".to_string(),
            "1.0".to_string(),
        ),
    };
    let hard_double = vec![
        ">=dev-libs/souprov-2.0".to_string(),
        "dev-libs/souprov".to_string(),
    ];
    let hard_single = vec![">=dev-libs/souprov-2.0".to_string()];
    let pass_for = |wants: Vec<String>| {
        let mut pass = pass_161();
        pass.entries = vec![souprov_upgrade.clone()];
        pass.slot_conflicts = vec![souprov_conflict_161()];
        pass.slot_want
            .insert(("dev-libs".to_string(), "souprov".to_string()), wants);
        pass
    };
    let mut pass_a = pass_for(hard_double);
    let decision_a = collect_feedback(&ctx, &BacktrackParams::default(), &mut pass_a, &config);
    let PassDecision::Feedback(BacktrackFeedback::Config { params: base_a }) = decision_a else {
        panic!("a solvable conflict retries with constraints");
    };
    assert_eq!(base_a.dropped_pins, vec![pin.clone()]);
    let mut pass_b = pass_for(hard_single.clone());
    let mut grown_b = BacktrackParams::default();
    grown_b.dropped_pins.push(pin.clone());
    let decision_b = collect_feedback(&ctx, &grown_b, &mut pass_b, &config);
    let PassDecision::Feedback(BacktrackFeedback::SlotConflict { base: base_b, .. }) = decision_b
    else {
        panic!("an unsolvable conflict masks");
    };
    assert_eq!(base_b.dropped_pins, vec![pin.clone()]);
    let sc = souprov_conflict_161();
    let probe = slot_conflict_mask_choices(SlotConflictMaskChoicesArgs {
        root: Path::new("/"),
        local_binpkg: None,
        usepkg: false,
        getbinpkg: false,
        excluded: &[],
        params: &BacktrackParams::default(),
        slot_pullers: &HashMap::new(),
        sc: &sc,
        config: &config,
        gate: crate::test_gate(&ctx.repos),
    });
    let mut grown_c = BacktrackParams::default();
    for c in &probe {
        for ((cat, pkg, ver), parents) in c
            .similar
            .iter()
            .map(|s| (&s.target, &s.parents))
            .chain(std::iter::once((&c.target, &c.parents)))
        {
            grown_c
                .runtime_pkg_mask
                .entry((cat.clone(), pkg.clone()))
                .or_default()
                .push(MaskEntry {
                    neg: format!("!={cat}/{pkg}-{ver}"),
                    reason: MaskReason::SlotConflict {
                        parents: parents.clone(),
                    },
                });
        }
    }
    grown_c.dropped_pins.push(pin);
    let mut pass_c = pass_for(hard_single);
    let decision_c = collect_feedback(&ctx, &grown_c, &mut pass_c, &config);
    let PassDecision::Settle { params: base_c } = decision_c else {
        panic!("a quiet pass settles");
    };
    assert_eq!(base_c.dropped_pins.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

/// A stale recorded trigger falls back to the first-requirer start.
#[test]
fn stale_trigger_falls_back_to_the_first_requirer() {
    let mut abk0c = graph_entry("dev-libs", "abk0c", "1");
    abk0c.required_by = vec![("dev-libs".to_string(), "abk0a".to_string())];
    let mut abk0a = graph_entry("dev-libs", "abk0a", "2");
    abk0a.required_by = vec![("dev-libs".to_string(), "abk0d".to_string())];
    let abk0d = graph_entry("dev-libs", "abk0d", "1");
    let entries = vec![abk0c, abk0a, abk0d];
    let top_level: TopLevel<'_> = ["dev-libs/abk0d"].into_iter().collect();
    let mut changes = vec![AutounmaskChange {
        atom: ">=dev-libs/abk0c-1".to_string(),
        token: "x y".to_string(),
        dep_chain: Vec::new(),
        trigger: Some(("dev-libs".to_string(), "abk0d".to_string())),
        mask_entry: None,
    }];
    fill_use_change_chains(
        &entries,
        &mut changes,
        &top_level,
        Path::new("/nonexistent-root-for-this-test"),
    );
    assert_eq!(
        changes[0].dep_chain,
        vec![
            "required by dev-libs/abk0a-2::testrepo".to_string(),
            "required by dev-libs/abk0d-1::testrepo".to_string(),
            "required by dev-libs/abk0d (argument)".to_string(),
        ]
    );
}

/// A USE change on an argument package yields exactly the `(argument)` row:
/// Portage's `_get_dep_chain` never prints the start node.
#[test]
fn use_change_on_an_argument_package_yields_only_the_argument_row() {
    let own = graph_entry("dev-libs", "useflagpkg", "1.0");
    assert!(own.required_by.is_empty());
    let entries = vec![own];
    let top_level: TopLevel<'_> = ["dev-libs/useflagpkg[-foo]"].into_iter().collect();
    let mut changes = vec![AutounmaskChange {
        atom: ">=dev-libs/useflagpkg-1.0".to_string(),
        token: "-foo".to_string(),
        dep_chain: Vec::new(),
        trigger: None,
        mask_entry: None,
    }];
    fill_use_change_chains(
        &entries,
        &mut changes,
        &top_level,
        Path::new("/nonexistent-root-for-this-test"),
    );
    assert_eq!(
        changes[0].dep_chain,
        vec!["required by dev-libs/useflagpkg[-foo] (argument)".to_string()]
    );
}

/// Keyword twin of the above: exactly the `(argument)` row.
#[test]
fn keyword_change_on_an_argument_package_yields_only_the_argument_row() {
    let own = graph_entry("dev-libs", "autounmaskkeywordpkg", "1.0");
    assert!(own.required_by.is_empty());
    let entries = vec![own];
    let top_level: TopLevel<'_> = ["dev-libs/autounmaskkeywordpkg"].into_iter().collect();
    let mut changes = vec![AutounmaskChange {
        atom: "=dev-libs/autounmaskkeywordpkg-1.0".to_string(),
        token: "~amd64".to_string(),
        dep_chain: Vec::new(),
        trigger: None,
        mask_entry: None,
    }];
    fill_non_use_change_chains(
        &entries,
        &mut changes,
        &top_level,
        Path::new("/nonexistent-root-for-this-test"),
    );
    assert_eq!(
        changes[0].dep_chain,
        vec!["required by dev-libs/autounmaskkeywordpkg (argument)".to_string()]
    );
}

/// A dependency that fails on an installed parent's walk is filed against that
/// parent's installed instance. `owner` is only `cat/pkg`, so the first entry of
/// that name (here the merge-bound upgrade to 6.8.0) used to be blamed, masking
/// `!=libplasma-6.8.0` instead of `!=libplasma-6.7.5[installed]`.
/// Portage: depgraph.py _slot_operator_unsatisfied_backtrack / _feedback_missing_dep
/// masks `dep.parent`, the installed package object (backtracking.py:197).
#[test]
fn missing_dep_trigger_names_the_installed_parent_instance() {
    let dir = slotundo_temp_dir("477-missing-dep-owner");
    let config = test_config();
    let opts = CtxOpts161 {
        backtrack_max: 20,
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, Vec::new(), &opts);
    let mut upgrade = graph_entry("kde-plasma", "libplasma", "6.8.0");
    upgrade.outcome = PretendOutcome::Upgrade {
        from: "6.7.5".to_string(),
        to: "6.8.0".to_string(),
    };
    let mut installed = graph_entry("kde-plasma", "libplasma", "6.7.5");
    installed.outcome = PretendOutcome::AlreadyInstalled {
        version: "6.7.5".to_string(),
    };
    let mut state = PassState {
        entries: vec![upgrade, installed],
        expanding_owner_version: Some("6.7.5".to_string()),
        ..Default::default()
    };
    let bp = BacktrackParams::default();
    let key = ("kde-plasma".to_string(), "plasma-activities".to_string());
    let owner = Some(("kde-plasma".to_string(), "libplasma".to_string()));
    let atom = "=kde-plasma/plasma-activities-6.7.5*:6/7=";
    maybe_missing_dep_backtrack(MaybeMissingDepBacktrackArgs {
        current_atom: atom,
        outcome: &PretendOutcome::NoVisibleCandidate,
        ctx: &ctx,
        bp: &bp,
        key: &key,
        state: &mut state,
        config: &config,
        owner: &owner,
    });
    assert_eq!(
        state.missing_dep_trigger,
        Some((
            ("kde-plasma".to_string(), "libplasma".to_string()),
            "!=kde-plasma/libplasma-6.7.5[installed]".to_string(),
            atom.to_string(),
        ))
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A merge-bound binary parent whose dependency cannot be met is masked
/// as that build only. The plain `!=cat/pkg-ver` form is ignored by the binary
/// pool and would hide the ebuild instead, so the binary came back every pass.
/// Portage: depgraph.py `_add_dep` masks the binary package object.
#[test]
fn missing_dep_trigger_masks_a_binary_parent_by_build() {
    let dir = slotundo_temp_dir("697-missing-dep-binary-parent");
    let config = test_config();
    let opts = CtxOpts161 {
        backtrack_max: 20,
        ..Default::default()
    };
    let ctx = ctx_161(&dir, &config, Vec::new(), &opts);
    let mut parent = graph_entry("app-misc", "u257par", "1");
    parent.outcome = PretendOutcome::New {
        version: "1".to_string(),
    };
    parent.source = CandidateSource::Binary;
    parent.build_id = Some("4".to_string());
    let mut state = PassState {
        entries: vec![parent],
        expanding_owner_version: Some("1".to_string()),
        ..Default::default()
    };
    let bp = BacktrackParams::default();
    let key = ("app-misc".to_string(), "u701gone".to_string());
    let owner = Some(("app-misc".to_string(), "u257par".to_string()));
    maybe_missing_dep_backtrack(MaybeMissingDepBacktrackArgs {
        current_atom: "app-misc/u701gone",
        outcome: &PretendOutcome::NoVisibleCandidate,
        ctx: &ctx,
        bp: &bp,
        key: &key,
        state: &mut state,
        config: &config,
        owner: &owner,
    });
    assert_eq!(
        state.missing_dep_trigger,
        Some((
            ("app-misc".to_string(), "u257par".to_string()),
            "!=app-misc/u257par-1[binary:4]".to_string(),
            "app-misc/u701gone".to_string(),
        ))
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A positive constraint that names a slot admits every candidate of the
/// other slots, so a pin on slot 23 cannot empty a request for slot 22.
#[test]
fn slot_scoped_positive_constraint_spares_other_slots() {
    let pin = "~dev-libs/souprov-1.0:3".to_string();
    let admits = |candidate: &str| extra_constraint_admits(&pin, candidate);
    assert!(admits("dev-libs/souprov-1.0:3/3::testrepo"));
    assert!(!admits("dev-libs/souprov-2.0:3/3::testrepo"));
    assert!(admits("dev-libs/souprov-2.0:4/4::testrepo"));
    // An unscoped positive and a negative keep their meaning.
    assert!(!extra_constraint_admits(
        "~dev-libs/souprov-1.0",
        "dev-libs/souprov-2.0:4/4::r"
    ));
    assert!(!extra_constraint_admits(
        "!=dev-libs/souprov-2.0",
        "dev-libs/souprov-2.0:4/4::r"
    ));
}

/// An enforced pin whose atom has no slot is filed under the one slot
/// whose update it breaks; two broken slots leave it unscoped.
#[test]
fn enforced_pin_is_filed_under_the_broken_slot() {
    let upgrade = |slot: &str, to: &str| GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1.0".into(),
            to: to.into(),
        },
        slot: Some(slot.into()),
        sub_slot: Some(slot.into()),
        repo_name: Some("testrepo".into()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "souprov", to)
    };
    let cp = ("dev-libs".to_string(), "souprov".to_string());
    let pin = RevDepPin {
        cp: cp.clone(),
        atom: "~dev-libs/souprov-1.0".to_string(),
        raw_atom: "~dev-libs/souprov-1.0".to_string(),
        built_render: Vec::new(),
        holder_open: false,
        consumer: ("dev-libs".into(), "pinner".into(), "1.0".into()),
    };
    let mut pass = pass_161();
    pass.entries = vec![upgrade("3", "2.0")];
    let mut grown = BacktrackParams::default();
    assert!(apply_enforced_pin(
        Path::new("/"),
        &mut grown,
        &pass,
        &pin,
        20
    ));
    assert_eq!(
        grown.slot_constraints.get(&cp),
        Some(&vec!["~dev-libs/souprov-1.0:3".to_string()])
    );
    pass.entries = vec![upgrade("3", "2.0"), upgrade("4", "5.0")];
    let mut grown = BacktrackParams::default();
    assert!(apply_enforced_pin(
        Path::new("/"),
        &mut grown,
        &pass,
        &pin,
        20
    ));
    assert_eq!(
        grown.slot_constraints.get(&cp),
        Some(&vec!["~dev-libs/souprov-1.0".to_string()])
    );
}
