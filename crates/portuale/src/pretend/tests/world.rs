use super::*;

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
            &[],
            &[],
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
            &[],
            &[],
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
fn custom_set_drops_invalid_lines_with_portage_line_numbers() {
    // Portage `ItemFileLoader` (`portage/env/loaders.py:203-221`): every
    // non-`@` set line is validated with the set-file `ValidAtomValidator`
    // and a bad line drops with `<path>: Validation failed at line: N,
    // data X`. The eight lines are S0's sets/world set (oracle run5);
    // `isvalidatom(line, allow_repo=True)` live on this host (Portage
    // 3.0.82.2, 2026-10-12) keeps only lines 3 and 8.
    let dir = TempDir::new("portuale-s8-sets");
    let sets = dir.join("etc/portage/sets");
    std::fs::create_dir_all(&sets).expect("mkdir");
    std::fs::write(
        sets.join("s341"),
        "*/t341-dep\ndev-libs/t341-*\ndev-libs/t341-dep::t341\n=dev-libs/t341-dep-1-2\n=dev-libs/t341-dep-1-02\ndev-libs/t341-dep-1\n!dev-libs/t341-dep\ndev-libs/t341-dep[x]\n",
    )
    .expect("write");
    let mut seen = std::collections::HashSet::new();
    let out = resolve_custom_set(&dir, "s341", &mut seen).expect("set reads");
    assert_eq!(
        out.atoms,
        vec![
            "dev-libs/t341-dep::t341".to_string(),
            "dev-libs/t341-dep[x]".to_string()
        ]
    );
    let p = sets.join("s341").display().to_string();
    assert_eq!(
        out.errors,
        vec![
            format!("{p}: Validation failed at line: 1, data */t341-dep"),
            format!("{p}: Validation failed at line: 2, data dev-libs/t341-*"),
            format!("{p}: Validation failed at line: 4, data =dev-libs/t341-dep-1-2"),
            format!("{p}: Validation failed at line: 5, data =dev-libs/t341-dep-1-02"),
            format!("{p}: Validation failed at line: 6, data dev-libs/t341-dep-1"),
            format!("{p}: Validation failed at line: 7, data !dev-libs/t341-dep"),
        ]
    );
}

#[test]
fn usersets_world_candidate_honors_only_an_explicit_usersets_override() {
    // Portage: _sets/__init__.py. File sets are candidates unless `sets.conf` says otherwise.
    // Option names are case-insensitive, section names are not; later lines win.
    fn cfg(tag: &str) -> TempDir {
        let dir = TempDir::new(&format!("portuale-usersets-{tag}"));
        std::fs::create_dir_all(dir.join("etc/portage")).expect("mkdir");
        dir
    }
    assert!(usersets_world_candidate(&cfg("absent")));
    let dir = cfg("false");
    std::fs::write(
        dir.join("etc/portage/sets.conf"),
        "[usersets]\nWORLD-CANDIDATE = false\n",
    )
    .expect("write");
    assert!(!usersets_world_candidate(&dir));
    let dir = cfg("wrong-section");
    std::fs::write(
        dir.join("etc/portage/sets.conf"),
        "[UserSets]\nworld-candidate = false\n",
    )
    .expect("write");
    assert!(usersets_world_candidate(&dir));
    let dir = cfg("spellings");
    std::fs::write(
        dir.join("etc/portage/sets.conf"),
        "[usersets]\nworld-candidate = no\nworld-candidate = 0\n",
    )
    .expect("write");
    assert!(!usersets_world_candidate(&dir));
    let dir = cfg("revert");
    std::fs::write(
        dir.join("etc/portage/sets.conf"),
        "[usersets]\nworld-candidate = false\nworld-candidate = True\n",
    )
    .expect("write");
    assert!(usersets_world_candidate(&dir));
    // An unparsable value is ignored, never a suppression.
    let dir = cfg("garbage");
    std::fs::write(
        dir.join("etc/portage/sets.conf"),
        "[usersets]\nworld-candidate = maybe\n",
    )
    .expect("write");
    assert!(usersets_world_candidate(&dir));
    let dir = cfg("dir");
    let dotd = dir.join("etc/portage/sets.conf");
    std::fs::create_dir_all(&dotd).expect("mkdir");
    std::fs::write(
        dotd.join("10-first.conf"),
        "[usersets]\nworld-candidate = false\n",
    )
    .expect("write");
    std::fs::write(
        dotd.join("20-second.conf"),
        "[usersets]\nworld-candidate = on\n",
    )
    .expect("write");
    assert!(usersets_world_candidate(&dir));
    let dir = cfg("other");
    std::fs::write(
        dir.join("etc/portage/sets.conf"),
        "[noworldset]\nworld-candidate = false\n",
    )
    .expect("write");
    assert!(usersets_world_candidate(&dir));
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
fn installed_set_atoms_are_slot_qualified_sorted_and_deduped() {
    // Always slot-qualified, main slot only; sorted and deduplicated.
    let tmp = TempDir::new("portuale-instset");
    let mk = |cat: &str, dir: &str, slot: &str| {
        let d = tmp.join("var/db/pkg").join(cat).join(dir);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("CATEGORY"), format!("{cat}\n")).unwrap();
        std::fs::write(d.join("SLOT"), format!("{slot}\n")).unwrap();
    };
    mk("dev-libs", "zpkg-2.0", "0");
    mk("dev-libs", "apkg-1.0", "3/7");
    mk("app-misc", "mid-1.0", "0");

    assert_eq!(
        installed_set_atoms(&tmp),
        vec![
            "app-misc/mid:0".to_string(),
            "dev-libs/apkg:3".to_string(),
            "dev-libs/zpkg:0".to_string(),
        ]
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
        world_file_additions(&[], &["wanted"], &entries, &[], &[]),
        vec!["dev-libs/wanted".to_string()],
    );
    assert_eq!(
        world_file_additions(&[], &["wanted-1.0"], &entries, &[], &[]),
        vec!["dev-libs/wanted".to_string()],
    );
    // A bare name matching nothing in the merge list is still skipped.
    assert!(world_file_additions(&[], &["ghost"], &entries, &[], &[]).is_empty());
}

#[test]
fn world_file_additions_slot_qualifies_a_version_pinned_arg() {
    // Portage `create_world_atom`: a version-pinned arg that matches one slot
    // of a slotted package records that slot; a single-slot package stays bare.
    let repos = portage_repo::find_repos(&fixtures_root()).expect("repos");
    let dual = vec![world_entry("dev-libs", "dualslotpkg", "1")];
    assert_eq!(
        world_file_additions(&[], &["=dev-libs/dualslotpkg-1.0"], &dual, &[], &repos),
        vec!["dev-libs/dualslotpkg:1".to_string()],
    );
    let other = vec![world_entry("dev-libs", "dualslotpkg", "2")];
    assert!(
        world_file_additions(&[], &["=dev-libs/dualslotpkg-1.0"], &other, &[], &repos).is_empty()
    );
    assert_eq!(
        world_file_additions(&[], &[">=dev-libs/dualslotpkg-1.0"], &dual, &[], &repos,),
        vec!["dev-libs/dualslotpkg".to_string()],
    );
    let single = vec![world_entry("dev-libs", "packagepkg", "0")];
    assert_eq!(
        world_file_additions(&[], &["=dev-libs/packagepkg-1.0"], &single, &[], &repos,),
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
