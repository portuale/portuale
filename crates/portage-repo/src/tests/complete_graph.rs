use super::*;

#[test]
fn complete_graph_never_merges_a_missing_deep_dep_of_an_installed_pkg() {
    // deeppkg (installed) -> deeppkg2 (installed) -> newpkg (not installed).
    // `-D` merges newpkg; `complete=true` never does (graph-or-installed only).
    let root = fixtures_root();
    let resolve_cfg =
        |atom: &str, update: bool, deep: Deep, complete: bool, locked: &[&str]| -> GraphResult {
            let mut cfg = test_config();
            cfg.complete_locked_merges = locked.iter().map(|s| s.to_string()).collect();
            ResolveRequest {
                update,
                deep,
                complete,
                ..ResolveRequest::new(
                    &root,
                    &root,
                    &[atom.to_string()],
                    &cfg,
                    &fixtures_root().join("distfiles"),
                )
            }
            .resolve()
            .unwrap_or_else(|e| panic!("resolving {atom} failed: {e}"))
        };
    let resolve = |atom: &str, update: bool, deep: Deep, complete: bool| -> GraphResult {
        resolve_cfg(atom, update, deep, complete, &[])
    };
    let names = |r: &GraphResult| -> Vec<String> {
        r.entries
            .iter()
            .map(|e| format!("{}/{}", e.category, e.package))
            .collect()
    };
    let has_newpkg = |r: &GraphResult| names(r).iter().any(|n| n == "dev-libs/newpkg");

    // complete=false, no --deep: deps not walked.
    assert!(!has_newpkg(&resolve(
        "dev-libs/deeppkg",
        false,
        Deep::NotRequested,
        false
    )));
    // `-D` merges the missing dep.
    assert!(has_newpkg(&resolve(
        "dev-libs/deeppkg",
        false,
        Deep::Unlimited,
        false
    )));
    // `complete=true` never merges the missing deep dep, and unlike `-D` it
    // doesn't force the deep walk unless `--changed-deps-report` needs it.
    assert!(!has_newpkg(&resolve(
        "dev-libs/deeppkg",
        false,
        Deep::NotRequested,
        true
    )));
    assert!(!has_newpkg(&resolve_cfg(
        "dev-libs/deeppkg",
        false,
        Deep::NotRequested,
        true,
        &["dev-libs/deeppkg"],
    )));

    // Auto-enable: an Upgrade re-walks when `complete_if_new_ver` is on.
    let up = resolve("dev-libs/completegraphpkg", true, Deep::NotRequested, false);
    assert!(matches!(
        up.entries
            .iter()
            .find(|e| e.package == "completegraphpkg")
            .map(|e| &e.outcome),
        Some(PretendOutcome::Upgrade { .. })
    ));
    assert!(!has_newpkg(&up));
    assert!(complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
        entries: &up.entries,
        if_new_use: true,
        if_new_ver: true,
        if_new_slot: true,
        root: std::path::Path::new(""),
        config: &portage_profile::Config::default(),
        gate: crate::test_gate(&[]),
    }));
    assert!(complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
        entries: &up.entries,
        if_new_use: false,
        if_new_ver: true,
        if_new_slot: false,
        root: std::path::Path::new(""),
        config: &portage_profile::Config::default(),
        gate: crate::test_gate(&[]),
    }));
    assert!(!complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
        entries: &up.entries,
        if_new_use: true,
        if_new_ver: false,
        if_new_slot: true,
        root: std::path::Path::new(""),
        config: &portage_profile::Config::default(),
        gate: crate::test_gate(&[]),
    }));
    assert!(!complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
        entries: &up.entries,
        if_new_use: false,
        if_new_ver: false,
        if_new_slot: false,
        root: std::path::Path::new(""),
        config: &portage_profile::Config::default(),
        gate: crate::test_gate(&[]),
    }));
    // The re-walk still merges nothing new (only `completegraphpkg` locked).
    assert!(!has_newpkg(&resolve_cfg(
        "dev-libs/completegraphpkg",
        true,
        Deep::NotRequested,
        true,
        &["dev-libs/completegraphpkg"],
    )));

    // An AlreadyInstalled-only graph never auto-enables.
    let noop = resolve("dev-libs/deeppkg2", false, Deep::NotRequested, false);
    assert!(!complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
        entries: &noop.entries,
        if_new_use: true,
        if_new_ver: true,
        if_new_slot: true,
        root: std::path::Path::new(""),
        config: &portage_profile::Config::default(),
        gate: crate::test_gate(&[]),
    }));
}

#[test]
fn complete_graph_auto_enable_reasonless_reinstall_with_use_drift() {
    // A reasonless `[ebuild R]` with USE drift still enables on `if_new_use`.
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let reasonless = GraphEntry {
        category: "dev-libs".to_string(),
        package: "cgp0x".to_string(),
        outcome: PretendOutcome::Reinstall {
            version: "2.8.0".to_string(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        },
        slot: Some("2".to_string()),
        sub_slot: Some("0".to_string()),
        repo_name: Some("testrepo".to_string()),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
        ..graph_entry("dev-libs", "cgp0x", "2.8.0")
    };
    assert!(complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
        entries: std::slice::from_ref(&reasonless),
        if_new_use: true,
        if_new_ver: false,
        if_new_slot: false,
        root: &root,
        config: &portage_profile::Config::default(),
        gate: crate::test_gate(&repos),
    }));
    assert!(!complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
        entries: std::slice::from_ref(&reasonless),
        if_new_use: false,
        if_new_ver: false,
        if_new_slot: false,
        root: &root,
        config: &portage_profile::Config::default(),
        gate: crate::test_gate(&repos),
    }));
}

#[test]
fn complete_graph_auto_enable_upgrade_slot_move_still_triggers() {
    let dir = slotundo_temp_dir("cgup");
    let vdb = dir.join("var/db/pkg/dev-libs/cgup-1");
    fs::create_dir_all(&vdb).unwrap();
    fs::write(vdb.join("SLOT"), "0/1\n").unwrap();
    let entry = GraphEntry {
        outcome: PretendOutcome::Upgrade {
            from: "1".into(),
            to: "2".into(),
        },
        slot: Some("0".into()),
        sub_slot: Some("2".into()),
        ..graph_entry("dev-libs", "cgup", "2")
    };
    let call = |if_use, if_new_ver, if_new_slot| {
        complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
            entries: std::slice::from_ref(&entry),
            if_new_use: if_use,
            if_new_ver,
            if_new_slot,
            root: &dir,
            config: &test_config(),
            gate: crate::test_gate(&[]),
        })
    };
    assert!(
        call(false, true, false),
        "version upgrade enables on if_new_ver"
    );
    assert!(
        call(false, false, true),
        "sub-slot move enables on if_new_slot"
    );
    assert!(!call(false, false, false));
    assert!(
        !call(true, false, false),
        "no readable repo candidate means no USE trigger"
    );

    let same_slot = GraphEntry {
        sub_slot: Some("1".into()),
        ..entry
    };
    assert!(!complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
        entries: std::slice::from_ref(&same_slot),
        if_new_use: false,
        if_new_ver: false,
        if_new_slot: true,
        root: &dir,
        config: &test_config(),
        gate: crate::test_gate(&[]),
    }));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn complete_graph_auto_enable_reinstall_slot_move() {
    let dir = slotundo_temp_dir("cgslotmove");
    let vdb = dir.join("var/db/pkg/dev-libs/cgslot-1");
    fs::create_dir_all(&vdb).unwrap();
    fs::write(vdb.join("SLOT"), "0/1\n").unwrap();
    let entry = GraphEntry {
        outcome: PretendOutcome::Reinstall {
            version: "1".into(),
            changed_flags: Vec::new(),
            deps_changed: false,
            slot_changed: false,
            rebuilt_binary: false,
            new_repo: false,
            slot_operator_rebuild: false,
        },
        slot: Some("0".into()),
        sub_slot: Some("2".into()),
        ..graph_entry("dev-libs", "cgslot", "1")
    };
    let call = |if_new_ver, if_new_slot| {
        complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
            entries: std::slice::from_ref(&entry),
            if_new_use: false,
            if_new_ver,
            if_new_slot,
            root: &dir,
            config: &test_config(),
            gate: crate::test_gate(&[]),
        })
    };
    assert!(call(true, false), "sub-slot move enables on if_new_ver");
    assert!(call(false, true), "sub-slot move enables on if_new_slot");
    assert!(!call(false, false));

    let same_slot = GraphEntry {
        slot: Some("0".into()),
        sub_slot: Some("1".into()),
        ..entry
    };
    assert!(!complete_graph_auto_enable(CompleteGraphAutoEnableArgs {
        entries: std::slice::from_ref(&same_slot),
        if_new_use: false,
        if_new_ver: true,
        if_new_slot: true,
        root: &dir,
        config: &test_config(),
        gate: crate::test_gate(&[]),
    }));
    let _ = fs::remove_dir_all(&dir);
}
