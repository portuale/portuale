use super::*;
use std::collections::BTreeMap;

#[test]
fn slot_conflict_mask_choices_groups_missed_update_siblings() {
    // `mgfc` conflict as the `mgfa` walk records it; unpulled `mgfc-3.0` groups
    // with each choice. Longest-conflict first, so 2.0 sorts last and runs first.
    let repos = find_repos(&fixtures_root()).expect("fixture repos resolve");
    let config = test_config();
    let puller = |pkg: &str, ver: &str, atom: &str| {
        (
            "dev-libs".to_string(),
            pkg.to_string(),
            ver.to_string(),
            atom.to_string(),
        )
    };
    let mut pullers: SlotPullers = HashMap::new();
    pullers.insert(
        ("dev-libs".to_string(), "mgfc".to_string()),
        vec![
            puller("mgfb", "2", "=dev-libs/mgfc-2"),
            puller("mgfa", "1", "=dev-libs/mgfc-1"),
            puller("mgfb", "1", "=dev-libs/mgfc-1"),
        ],
    );
    let instance = |ver: &str| SlotConflictInstance {
        version: ver.to_string(),
        sub_slot: "0".to_string(),
        repo_name: "testrepo".to_string(),
        use_display: Vec::new(),
        parents: Vec::new(),
        installed: false,
    };
    let sc = SlotConflict {
        category: "dev-libs".to_string(),
        package: "mgfc".to_string(),
        slot: "0".to_string(),
        resolved_version: "2".to_string(),
        conflicting_atom: "=dev-libs/mgfc-1".to_string(),
        instances: vec![instance("2"), instance("1")],
    };
    let choices = slot_conflict_mask_choices(SlotConflictMaskChoicesArgs {
        root: Path::new("/"),
        local_binpkg: None,
        usepkg: false,
        getbinpkg: false,
        excluded: &[],
        params: &BacktrackParams::default(),
        slot_pullers: &pullers,
        sc: &sc,
        config: &config,
        gate: crate::test_gate(&repos),
    });
    assert_eq!(choices.len(), 2);
    assert_eq!(
        choices[0].target,
        ("dev-libs".to_string(), "mgfc".to_string(), "1".to_string())
    );
    assert_eq!(choices[0].parents.len(), 1);
    assert_eq!(choices[0].similar.len(), 1);
    assert_eq!(
        choices[0].similar[0].target,
        (
            "dev-libs".to_string(),
            "mgfc".to_string(),
            "3.0".to_string()
        )
    );
    assert_eq!(choices[0].similar[0].parents.len(), 1);
    assert_eq!(
        choices[1].target,
        ("dev-libs".to_string(), "mgfc".to_string(), "2".to_string())
    );
    assert_eq!(choices[1].parents.len(), 2);
    assert_eq!(choices[1].similar.len(), 1);
    assert_eq!(
        choices[1].similar[0].target,
        (
            "dev-libs".to_string(),
            "mgfc".to_string(),
            "3.0".to_string()
        )
    );
    assert_eq!(choices[1].similar[0].parents.len(), 2);
    fn atoms(ps: &[((String, String, String), String)]) -> Vec<String> {
        let mut v: Vec<String> = ps.iter().map(|(_, a)| a.clone()).collect();
        v.sort();
        v
    }
    assert_eq!(
        atoms(&choices[1].parents),
        ["=dev-libs/mgfc-1", "=dev-libs/mgfc-1"]
    );
    assert_eq!(
        atoms(&choices[1].similar[0].parents),
        ["=dev-libs/mgfc-1", "=dev-libs/mgfc-1"]
    );
    assert_eq!(atoms(&choices[0].parents), ["=dev-libs/mgfc-2"]);
    assert_eq!(atoms(&choices[0].similar[0].parents), ["=dev-libs/mgfc-2"]);
}

/// An already-masked sibling never joins the mask group.
#[test]
fn slot_conflict_mask_choices_skips_an_already_masked_sibling() {
    let root = fixtures_root();
    let repos = find_repos(&root).expect("fixture repos.conf must resolve");
    let config = test_config();
    let sc = SlotConflict {
        category: "dev-libs".to_string(),
        package: "mgfc".to_string(),
        slot: "0".to_string(),
        resolved_version: "3.0".to_string(),
        conflicting_atom: "<dev-libs/mgfc-3.0".to_string(),
        instances: vec![
            SlotConflictInstance {
                version: "3.0".to_string(),
                sub_slot: "0".to_string(),
                repo_name: "testrepo".to_string(),
                use_display: Vec::new(),
                parents: Vec::new(),
                installed: false,
            },
            SlotConflictInstance {
                version: "2.0".to_string(),
                sub_slot: "0".to_string(),
                repo_name: "testrepo".to_string(),
                use_display: Vec::new(),
                parents: Vec::new(),
                installed: false,
            },
        ],
    };
    let pullers: SlotPullers = HashMap::from([(
        ("dev-libs".to_string(), "mgfc".to_string()),
        vec![
            (
                "dev-libs".to_string(),
                "sounneed".to_string(),
                "1.0".to_string(),
                "<dev-libs/mgfc-3.0".to_string(),
            ),
            // Matches 2 only: the mask check, not the subset gate, excludes it.
            (
                "dev-libs".to_string(),
                "sounneed".to_string(),
                "1.0".to_string(),
                "=dev-libs/mgfc-2".to_string(),
            ),
        ],
    )]);
    let mut params = BacktrackParams::default();
    params.runtime_pkg_mask.insert(
        ("dev-libs".to_string(), "mgfc".to_string()),
        vec![MaskEntry {
            neg: "!=dev-libs/mgfc-1".to_string(),
            reason: MaskReason::MissingDependency {
                parent: ("dev-libs".to_string(), "sounneed".to_string()),
                atom: "<dev-libs/mgfc-3.0".to_string(),
            },
        }],
    );
    let choices = slot_conflict_mask_choices(SlotConflictMaskChoicesArgs {
        root: Path::new("/"),
        local_binpkg: None,
        usepkg: false,
        getbinpkg: false,
        excluded: &[],
        params: &params,
        slot_pullers: &pullers,
        sc: &sc,
        config: &config,
        gate: crate::test_gate(&repos),
    });
    assert!(!choices.is_empty());
    assert!(
        choices
            .iter()
            .all(|c| c.similar.iter().all(|s| s.target.2 != "1")),
        "the masked 1 sibling never joins a mask group"
    );
    let _ = root;
}

/// The probe seeds the child at one exact version (`=cat/pkg-ver`). Once the
/// backtracker masks that version the seed can only fail, and the dead end it
/// caused used to end the whole search while a plan existed (a world update
/// that pulled `ffmpeg-9` against an installed `<ffmpeg-9` consumer).
#[test]
fn live_forced_upgrades_skip_a_version_the_backtracker_masked() {
    let mut params = BacktrackParams::default();
    for ver in ["9.0.2", "8.1.3"] {
        params.slot_operator_forced_upgrade.insert((
            "media-video".to_string(),
            "ffmpeg".to_string(),
            ver.to_string(),
        ));
    }
    let live = |p: &BacktrackParams| -> Vec<String> {
        p.live_forced_upgrades()
            .map(|(_, _, v)| v.clone())
            .collect()
    };
    assert_eq!(live(&params), ["8.1.3", "9.0.2"], "nothing masked yet");
    params.runtime_pkg_mask.insert(
        ("media-video".to_string(), "ffmpeg".to_string()),
        vec![MaskEntry {
            neg: "!=media-video/ffmpeg-9.0.2".to_string(),
            reason: MaskReason::SlotConflict { parents: vec![] },
        }],
    );
    assert_eq!(live(&params), ["8.1.3"], "the masked version is not seeded");
}

#[test]
fn slot_conflict_mask_choices_groups_built_packages_with_no_visible_ebuild() {
    // Built packages with no visible ebuild are skipped by the default
    // similar-available iteration, but a slot conflict includes them in the
    // same mask group.
    // Portage: depgraph.py, _iter_similar_available (selectable_built)
    let repos = find_repos(&fixtures_root()).expect("fixture repos resolve");
    let config = test_config();
    let puller = |pkg: &str, ver: &str, atom: &str| {
        (
            "dev-libs".to_string(),
            pkg.to_string(),
            ver.to_string(),
            atom.to_string(),
        )
    };
    let mut pullers: SlotPullers = HashMap::new();
    pullers.insert(
        ("dev-libs".to_string(), "p1011bin".to_string()),
        vec![
            puller("p1011a", "1", "=dev-libs/p1011bin-2"),
            puller("p1011b", "1", "=dev-libs/p1011bin-3"),
        ],
    );
    let instance = |ver: &str| SlotConflictInstance {
        version: ver.to_string(),
        sub_slot: "0".to_string(),
        repo_name: "testrepo".to_string(),
        use_display: Vec::new(),
        parents: Vec::new(),
        installed: false,
    };
    let sc = SlotConflict {
        category: "dev-libs".to_string(),
        package: "p1011bin".to_string(),
        slot: "0".to_string(),
        resolved_version: "2".to_string(),
        conflicting_atom: "=dev-libs/p1011bin-3".to_string(),
        instances: vec![instance("2"), instance("3")],
    };
    let bin = |ver: &str| {
        HashMap::from([
            ("CPV".to_string(), format!("dev-libs/p1011bin-{ver}")),
            ("SLOT".to_string(), "0".to_string()),
            ("KEYWORDS".to_string(), "amd64".to_string()),
            ("REPO".to_string(), "testrepo".to_string()),
            ("EAPI".to_string(), "8".to_string()),
            ("BUILD_ID".to_string(), ver.to_string()),
        ])
    };
    let local = BinaryIndex::from_entries(vec![bin("1"), bin("4")]);
    let choices = slot_conflict_mask_choices(SlotConflictMaskChoicesArgs {
        root: Path::new("/"),
        local_binpkg: Some(&local),
        usepkg: true,
        getbinpkg: false,
        excluded: &[],
        params: &BacktrackParams::default(),
        slot_pullers: &pullers,
        sc: &sc,
        config: &config,
        gate: crate::test_gate(&repos),
    });
    let target_two = choices
        .iter()
        .find(|c| c.target.2 == "2")
        .expect("choice for version 2");
    let similar: Vec<&str> = target_two
        .similar
        .iter()
        .map(|s| s.target.2.as_str())
        .collect();
    assert!(similar.contains(&"1"), "{similar:?}");
    assert!(similar.contains(&"4"), "{similar:?}");
}

/// A consumer filed for one installed slot is seeded as that slot atom and
/// rebuilds only that slot; a filing with no slot limit keeps the bare seed.
#[test]
fn replace_set_keeps_the_slot_a_stale_binding_was_found_in() {
    let dir = slotundo_temp_dir("1078-replace-slots");
    for (version, slot) in [("17.1", "17"), ("18.1", "18")] {
        let d = dir.join(format!("var/db/pkg/dev-db/pg-{version}"));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
    }
    let pg = ("dev-db".to_string(), "pg".to_string());
    let other = ("dev-libs".to_string(), "other".to_string());
    let mut params = BacktrackParams::default();
    params.file_replace_set(
        BTreeSet::from([pg.clone(), other.clone()]),
        &BTreeMap::from([(pg.clone(), BTreeSet::from(["17".to_string()]))]),
        &BTreeSet::new(),
    );
    assert_eq!(
        params.replace_seed_atoms(),
        vec!["dev-db/pg:17".to_string(), "dev-libs/other".to_string()]
    );
    assert!(params.replaces_installed(&dir, &pg, "17.1"));
    assert!(!params.replaces_installed(&dir, &pg, "18.1"));
    // A later filing without a slot limit lifts it.
    params.file_replace_set(
        BTreeSet::from([pg.clone()]),
        &BTreeMap::from([(pg.clone(), BTreeSet::new())]),
        &BTreeSet::new(),
    );
    assert_eq!(params.replace_seed_atoms(), vec!["dev-db/pg".to_string()]);
    assert!(params.replaces_installed(&dir, &pg, "18.1"));
    let _ = fs::remove_dir_all(&dir);
}
