use super::*;

/// No system set and an installed database that holds nothing.
fn facts(repos: &[portage_repo::RepoConfig]) -> WorldFacts<'_> {
    WorldFacts {
        root: Path::new("/nonexistent"),
        system_atoms: &[],
        repos,
    }
}

#[test]
fn world_file_additions_reports_only_new_plain_targets() {
    // New atoms in argument order; already-present, `@set`, and unresolved targets add nothing.
    let entries = vec![
        world_entry("dev-libs", "wanted", "0"),
        world_entry("dev-libs", "existing", "0"),
    ];
    assert_eq!(
        world_file_additions(
            &["dev-libs/existing".to_string()],
            &[
                "dev-libs/wanted",
                "dev-libs/existing",
                "@someset",
                "dev-libs/ghost"
            ],
            &entries,
            facts(&[]),
        ),
        vec!["dev-libs/wanted".to_string()],
    );
    assert!(
        world_file_additions(
            &[
                "dev-libs/existing".to_string(),
                "dev-libs/wanted".to_string()
            ],
            &["dev-libs/wanted"],
            &entries,
            facts(&[]),
        )
        .is_empty()
    );
}

#[test]
fn world_sets_additions_reports_only_new_sets() {
    // New `@`-prefixed lines in argument order.
    assert_eq!(
        world_sets_additions(
            &["@kept".to_string()],
            &["kept".to_string(), "fresh".to_string()],
        ),
        vec!["@fresh".to_string()],
    );
    assert!(world_sets_additions(&["@kept".to_string()], &["kept".to_string()]).is_empty());
}

#[test]
fn update_world_file_records_a_new_target_and_skips_deps_and_oneshot() {
    let tmp = TempDir::new("portuale-world");
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("var/lib/portage")).unwrap();
    std::fs::write(root.join("var/lib/portage/world"), "dev-libs/existing\n").unwrap();

    let entries = vec![
        world_entry("dev-libs", "wanted", "0"),
        world_entry("dev-libs", "adep", "0"),
    ];
    update_world_file(UpdateWorldFileArgs {
        root: &root,
        target_atoms: &["dev-libs/wanted"],
        entries: &entries,
        system_atoms: &[],
        repos: &[],
        oneshot: false,
        onlydeps: false,
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world")).unwrap(),
        "dev-libs/existing\ndev-libs/wanted\n"
    );

    update_world_file(UpdateWorldFileArgs {
        root: &root,
        target_atoms: &["dev-libs/wanted"],
        entries: &entries,
        system_atoms: &[],
        repos: &[],
        oneshot: false,
        onlydeps: false,
    })
    .unwrap();
    update_world_file(UpdateWorldFileArgs {
        root: &root,
        target_atoms: &["dev-libs/wanted2"],
        entries: &entries,
        system_atoms: &[],
        repos: &[],
        oneshot: true,
        onlydeps: false,
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world")).unwrap(),
        "dev-libs/existing\ndev-libs/wanted\n"
    );

    // Unslotted `@system` members are never recorded.
    std::fs::write(root.join("var/lib/portage/world"), "").unwrap();
    update_world_file(UpdateWorldFileArgs {
        root: &root,
        target_atoms: &["dev-libs/wanted"],
        entries: &entries,
        system_atoms: &["dev-libs/wanted".to_string()],
        repos: &[],
        oneshot: false,
        onlydeps: false,
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world")).unwrap(),
        ""
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn update_world_file_slot_qualifies_a_slotted_target() {
    // A cp is "slotted" with several SLOTs, or one non-`"0"` SLOT.
    let repos = portage_repo::find_repos(&fixtures_root()).expect("repos");
    let tmp = TempDir::new("portuale-worldslot");
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("var/lib/portage")).unwrap();

    let entries = vec![world_entry("dev-libs", "dualslotpkg", "1")];
    update_world_file(UpdateWorldFileArgs {
        root: &root,
        target_atoms: &["dev-libs/dualslotpkg:1"],
        entries: &entries,
        system_atoms: &[],
        repos: &repos,
        oneshot: false,
        onlydeps: false,
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world")).unwrap(),
        "dev-libs/dualslotpkg:1\n"
    );

    std::fs::write(root.join("var/lib/portage/world"), "").unwrap();
    update_world_file(UpdateWorldFileArgs {
        root: &root,
        target_atoms: &["dev-libs/dualslotpkg"],
        entries: &entries,
        system_atoms: &[],
        repos: &repos,
        oneshot: false,
        onlydeps: false,
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world")).unwrap(),
        "dev-libs/dualslotpkg\n"
    );

    std::fs::write(root.join("var/lib/portage/world"), "").unwrap();
    let pkg_entries = vec![world_entry("dev-libs", "packagepkg", "0")];
    update_world_file(UpdateWorldFileArgs {
        root: &root,
        target_atoms: &["dev-libs/packagepkg:0"],
        entries: &pkg_entries,
        system_atoms: &[],
        repos: &repos,
        oneshot: false,
        onlydeps: false,
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world")).unwrap(),
        "dev-libs/packagepkg\n"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn update_world_sets_file_records_a_new_set_and_skips_oneshot() {
    let tmp = TempDir::new("portuale-worldsets");
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("var/lib/portage")).unwrap();
    std::fs::write(
        root.join("var/lib/portage/world_sets"),
        "# a comment\n@existing\n",
    )
    .unwrap();

    // Rewritten sorted; comments and non-`@` lines are dropped.
    update_world_sets_file(&root, &["fresh".to_string()], false, false).unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world_sets")).unwrap(),
        "@existing\n@fresh\n"
    );

    update_world_sets_file(&root, &["fresh".to_string()], false, false).unwrap();
    update_world_sets_file(&root, &["another".to_string()], true, false).unwrap();
    update_world_sets_file(&root, &["another".to_string()], false, true).unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world_sets")).unwrap(),
        "@existing\n@fresh\n"
    );

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn record_world_atoms_returns_the_recording_lines_one_entry_at_a_time() {
    // Portage `Scheduler._world_atom` records each package right after its
    // install, so the scheduler prints one `Recording` line per merged entry.
    let tmp = TempDir::new("portuale-world-one");
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("var/lib/portage")).unwrap();
    let entries = [
        world_entry("dev-libs", "first", "0"),
        world_entry("dev-libs", "second", "0"),
    ];
    let args = |entry: &GraphEntry| {
        record_world_atoms(UpdateWorldFileArgs {
            root: &root,
            target_atoms: &["dev-libs/first", "dev-libs/second"],
            entries: std::slice::from_ref(entry),
            system_atoms: &[],
            repos: &[],
            oneshot: false,
            onlydeps: false,
        })
        .unwrap()
    };
    let added = args(&entries[1]);
    assert_eq!(added, vec!["dev-libs/second".to_string()]);
    assert_eq!(
        recording_line(&added[0]),
        ">>> Recording dev-libs/second in \"world\" favorites file..."
    );
    assert_eq!(args(&entries[0]), vec!["dev-libs/first".to_string()]);
    assert!(args(&entries[0]).is_empty(), "already recorded");
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world")).unwrap(),
        "dev-libs/first\ndev-libs/second\n"
    );
}

#[test]
fn world_file_additions_qualifies_a_bare_name_target() {
    // `emerge wanted` (no category): the resolver expands it to `dev-libs/wanted`,
    // so the world record must see the same package, with or without a version.
    let entries = vec![
        world_entry("dev-libs", "wanted", "0"),
        world_entry("dev-libs", "dep", "0"),
    ];
    assert_eq!(
        world_file_additions(&[], &["wanted"], &entries, facts(&[])),
        vec!["dev-libs/wanted".to_string()],
    );
    assert_eq!(
        world_file_additions(&[], &["wanted-1.0"], &entries, facts(&[])),
        vec!["dev-libs/wanted".to_string()],
    );
    // A bare name matching nothing in the merge list is still skipped.
    assert!(world_file_additions(&[], &["ghost"], &entries, facts(&[])).is_empty());
}

#[test]
fn world_file_additions_slot_qualifies_a_version_pinned_arg() {
    // Portage `create_world_atom`: a version-pinned arg that matches one slot
    // of a slotted package records that slot; a single-slot package stays bare.
    let repos = portage_repo::find_repos(&fixtures_root()).expect("repos");
    let dual = vec![world_entry("dev-libs", "dualslotpkg", "1")];
    assert_eq!(
        world_file_additions(&[], &["=dev-libs/dualslotpkg-1.0"], &dual, facts(&repos)),
        vec!["dev-libs/dualslotpkg:1".to_string()],
    );
    let other = vec![world_entry("dev-libs", "dualslotpkg", "2")];
    assert!(
        world_file_additions(&[], &["=dev-libs/dualslotpkg-1.0"], &other, facts(&repos)).is_empty()
    );
    assert_eq!(
        world_file_additions(&[], &[">=dev-libs/dualslotpkg-1.0"], &dual, facts(&repos)),
        vec!["dev-libs/dualslotpkg".to_string()],
    );
    let single = vec![world_entry("dev-libs", "packagepkg", "0")];
    assert_eq!(
        world_file_additions(&[], &["=dev-libs/packagepkg-1.0"], &single, facts(&repos)),
        vec!["dev-libs/packagepkg".to_string()],
    );
}

#[test]
fn record_world_for_merged_skips_deps_and_oneshot() {
    // Portage `Scheduler._world_atom` (`lib/_emerge/Scheduler.py:2770`):
    // only a directly-requested target records, never a dependency, and
    // `--oneshot`/`--onlydeps` suppress the record entirely.
    let tmp = TempDir::new("portuale-world-merged");
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("var/lib/portage")).unwrap();
    let record = |category: &str, package: &str, oneshot: bool, onlydeps: bool| {
        record_world_for_merged(RecordWorldForMergedArgs {
            root: &root,
            target_atoms: &["dev-libs/wanted"],
            system_atoms: &[],
            repos: &[],
            oneshot,
            onlydeps,
            category,
            package,
            slot: Some("0"),
        })
        .unwrap()
    };
    assert!(record("dev-libs", "dep", false, false).is_empty());
    assert!(record("dev-libs", "wanted", true, false).is_empty());
    assert!(record("dev-libs", "wanted", false, true).is_empty());
    assert_eq!(
        record("dev-libs", "wanted", false, false),
        vec!["dev-libs/wanted".to_string()]
    );
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/portage/world")).unwrap(),
        "dev-libs/wanted\n"
    );
    assert!(
        record("dev-libs", "wanted", false, false).is_empty(),
        "already recorded"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn record_world_atoms_qualifies_a_bare_name_per_entry() {
    // The per-entry recorder sees one entry at a time: the target's own entry
    // records it, a dependency's entry records nothing.
    let tmp = TempDir::new("portuale-world-bare");
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("var/lib/portage")).unwrap();
    let wanted = world_entry("dev-libs", "wanted", "0");
    let dep = world_entry("dev-libs", "dep", "0");
    let record = |entry: &GraphEntry| {
        record_world_atoms(UpdateWorldFileArgs {
            root: &root,
            target_atoms: &["wanted"],
            entries: std::slice::from_ref(entry),
            system_atoms: &[],
            repos: &[],
            oneshot: false,
            onlydeps: false,
        })
        .unwrap()
    };
    assert!(record(&dep).is_empty());
    assert_eq!(record(&wanted), vec!["dev-libs/wanted".to_string()]);
}
