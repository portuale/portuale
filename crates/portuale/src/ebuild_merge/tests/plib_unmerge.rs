use super::*;

/// In replacement mode a consumer owned by the old instance still keeps a
/// preserved lib alive through the replacing package.
/// Portage: `dblink.py`, `_prune_plib_registry`.
#[test]
fn prune_keeps_a_preserved_lib_whose_only_consumer_is_old_owned_in_replacement_mode() {
    let tmp = tempdir();
    let (root, being) = seed_old_owned_consumer_root(&tmp);

    let unneeded = find_unused_preserved_libs(FindUnusedPreservedLibsArgs {
        root: &root,
        unmerge_no_replacement: true,
        being_unmerged: &|p| being.contains(p),
        exclude_cpvs: &[],
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
    })
    .expect("a readable database");
    assert_eq!(
        unneeded,
        BTreeMap::from([(
            "dev-libs/provider-1.0".to_string(),
            BTreeSet::from(["/usr/lib/keepA.so".to_string()]),
        )]),
        "standalone mode eliminates the about-to-be-unmerged consumer"
    );

    let unneeded = find_unused_preserved_libs(FindUnusedPreservedLibsArgs {
        root: &root,
        unmerge_no_replacement: false,
        being_unmerged: &|p| being.contains(p),
        exclude_cpvs: &[],
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
    })
    .expect("a readable database");
    assert!(
        unneeded.is_empty(),
        "replacement mode keeps the old-owned consumer, so the lib is needed: {unneeded:?}"
    );
}

/// The replaced instance's `NEEDED.ELF.2` lines are excluded from the prune,
/// so a consumer only it knows cannot keep a preserved lib alive.
/// Portage: `dblink.py`, `_prune_plib_registry`.
#[test]
fn prune_excludes_the_replaced_instance_linkage_data() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/lib")).unwrap();
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::write(root.join("usr/lib/staleD.so"), b"fake elf").unwrap();
    std::fs::write(root.join("usr/bin/oldtool"), b"fake elf").unwrap();
    // The library is indexed; its only consumer is known solely to the
    // instance being replaced.
    let vdb_prov = root.join("var/db/pkg/dev-libs/provider-1.0");
    std::fs::create_dir_all(&vdb_prov).unwrap();
    std::fs::write(vdb_prov.join("CONTENTS"), "obj /usr/lib/staleD.so def 1\n").unwrap();
    std::fs::write(
        vdb_prov.join("NEEDED.ELF.2"),
        "X86_64;/usr/lib/staleD.so;libstale.so.1;;\n",
    )
    .unwrap();
    let vdb_old = root.join("var/db/pkg/dev-libs/oldapp-1.0");
    std::fs::create_dir_all(&vdb_old).unwrap();
    std::fs::write(vdb_old.join("CONTENTS"), "obj /usr/bin/oldtool abc 1\n").unwrap();
    std::fs::write(
        vdb_old.join("NEEDED.ELF.2"),
        "X86_64;/usr/bin/oldtool;;;libstale.so.1\n",
    )
    .unwrap();
    let mut entries = BTreeMap::new();
    entries.insert(
        "dev-libs/provider:0".to_string(),
        (
            "dev-libs/provider-1.0".to_string(),
            "4".to_string(),
            vec!["/usr/lib/staleD.so".to_string()],
        ),
    );
    write_plib_registry(
        &root,
        &PlibRegistry {
            entries,
            orig_entries: BTreeMap::new(),
        },
    )
    .expect("seeding the registry succeeds");

    let unneeded = find_unused_preserved_libs(FindUnusedPreservedLibsArgs {
        root: &root,
        unmerge_no_replacement: false,
        being_unmerged: &|_| false,
        exclude_cpvs: &["dev-libs/oldapp-1.0".to_string()],
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
    })
    .expect("a readable database");
    assert_eq!(
        unneeded,
        BTreeMap::from([(
            "dev-libs/provider-1.0".to_string(),
            BTreeSet::from(["/usr/lib/staleD.so".to_string()]),
        )]),
        "with the replaced instance excluded nothing consumes the lib"
    );

    let unneeded = find_unused_preserved_libs(FindUnusedPreservedLibsArgs {
        root: &root,
        unmerge_no_replacement: false,
        being_unmerged: &|_| false,
        exclude_cpvs: &[],
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
    })
    .expect("a readable database");
    assert!(
        unneeded.is_empty(),
        "without the exclusion the stale consumer keeps it (the corruption real excludes): {unneeded:?}"
    );
}

/// Just-preserved files indexed in no `NEEDED.ELF.2` still keep a preserved
/// lib alive through the merge-side feed.
/// Portage: `dblink.py`, `_prune_plib_registry`.
#[test]
fn prune_sees_just_preserved_files_missing_from_every_needed_elf2() {
    let tmp = tempdir();
    let root = tmp.join("root");
    compile_linked_pair(&tmp, &root);
    // `libB` is in no `NEEDED.ELF.2`; only the `preserve_paths` feed can
    // show it to the prune.
    let vdb_prov = root.join("var/db/pkg/dev-libs/provider-1.0");
    std::fs::create_dir_all(&vdb_prov).unwrap();
    std::fs::write(
        vdb_prov.join("CONTENTS"),
        "obj /usr/lib/libA.so.1.0.0 def 1\n",
    )
    .unwrap();
    std::fs::write(
        vdb_prov.join("NEEDED.ELF.2"),
        "X86_64;/usr/lib/libA.so.1.0.0;libA.so.1;;\n",
    )
    .unwrap();
    let mut entries = BTreeMap::new();
    entries.insert(
        "dev-libs/provider:0".to_string(),
        (
            "dev-libs/provider-1.0".to_string(),
            "4".to_string(),
            vec!["/usr/lib/libA.so.1.0.0".to_string()],
        ),
    );
    write_plib_registry(
        &root,
        &PlibRegistry {
            entries,
            orig_entries: BTreeMap::new(),
        },
    )
    .expect("seeding the registry succeeds");

    let unneeded = find_unused_preserved_libs(FindUnusedPreservedLibsArgs {
        root: &root,
        unmerge_no_replacement: false,
        being_unmerged: &|_| false,
        exclude_cpvs: &[],
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
    })
    .expect("a readable database");
    assert_eq!(
        unneeded,
        BTreeMap::from([(
            "dev-libs/provider-1.0".to_string(),
            BTreeSet::from(["/usr/lib/libA.so.1.0.0".to_string()]),
        )]),
        "without the just-preserved feed the consumer is invisible"
    );

    let feed: BTreeMap<String, Vec<String>> = BTreeMap::from([(
        "dev-libs/newapp-2.0".to_string(),
        vec!["/usr/lib/libB.so.1.0.0".to_string()],
    )]);
    let unneeded = find_unused_preserved_libs(FindUnusedPreservedLibsArgs {
        root: &root,
        unmerge_no_replacement: false,
        being_unmerged: &|_| false,
        exclude_cpvs: &[],
        replacement_preserved: &feed,
        replacement_needed: &[],
    })
    .expect("a readable database");
    assert!(
        unneeded.is_empty(),
        "the just-preserved consumer keeps the lib alive: {unneeded:?}"
    );
    assert!(
        root.join("usr/lib/libA.so.1.0.0").is_file(),
        "nothing was deleted by the read-only probe above"
    );
}

/// On a same-version reinstall the replaced and replacing cpvs are the same
/// string, so the just-preserved feed is keyed by an excluded cpv: the
/// exclusion must not drop it, or a registry-preserved lib whose only
/// consumer is the just-preserved lib is wrongly judged unneeded.
/// Expected from Portage 3.0.82.2, S0 cell P1: `libt355base.so.1` kept.
/// Portage: `LinkageMapELF.rebuild` (`LinkageMapELF.py:180`, `preserve_paths`
/// unconditional, `exclude_pkgs` registry-only).
#[test]
fn prune_keeps_a_lib_whose_only_consumer_was_just_preserved_on_a_same_version_reinstall() {
    let tmp = tempdir();
    let root = tmp.join("root");
    compile_linked_pair(&tmp, &root);
    // `libB` is in no `NEEDED.ELF.2`; only the `preserve_paths` feed can
    // show it to the prune.
    let vdb_prov = root.join("var/db/pkg/dev-libs/provider-1.0");
    std::fs::create_dir_all(&vdb_prov).unwrap();
    std::fs::write(
        vdb_prov.join("CONTENTS"),
        "obj /usr/lib/libA.so.1.0.0 def 1\n",
    )
    .unwrap();
    std::fs::write(
        vdb_prov.join("NEEDED.ELF.2"),
        "X86_64;/usr/lib/libA.so.1.0.0;libA.so.1;;\n",
    )
    .unwrap();
    let mut entries = BTreeMap::new();
    entries.insert(
        "dev-libs/provider:0".to_string(),
        (
            "dev-libs/provider-1.0".to_string(),
            "4".to_string(),
            vec!["/usr/lib/libA.so.1.0.0".to_string()],
        ),
    );
    write_plib_registry(
        &root,
        &PlibRegistry {
            entries,
            orig_entries: BTreeMap::new(),
        },
    )
    .expect("seeding the registry succeeds");

    // Same-version reinstall: the feed owner and the excluded cpv are the
    // same string.
    let feed: BTreeMap<String, Vec<String>> = BTreeMap::from([(
        "dev-libs/newapp-2.0".to_string(),
        vec!["/usr/lib/libB.so.1.0.0".to_string()],
    )]);
    let unneeded = find_unused_preserved_libs(FindUnusedPreservedLibsArgs {
        root: &root,
        unmerge_no_replacement: false,
        being_unmerged: &|_| false,
        exclude_cpvs: &["dev-libs/newapp-2.0".to_string()],
        replacement_preserved: &feed,
        replacement_needed: &[],
    })
    .expect("a readable database");
    assert!(
        unneeded.is_empty(),
        "the just-preserved consumer keeps the lib alive even when its cpv is excluded: {unneeded:?}"
    );
    assert!(
        root.join("usr/lib/libA.so.1.0.0").is_file(),
        "nothing was deleted by the read-only probe above"
    );
}

/// Two preserved libs that only consume each other are both unneeded; one
/// outside consumer keeps the pair.
#[test]
fn find_unneeded_preserved_drops_a_self_contained_cycle() {
    let tmp = tempdir();
    let root = tmp.join("root");
    for p in ["usr/lib/liba.so.1", "usr/lib/libb.so.1"] {
        std::fs::create_dir_all(root.join("usr/lib")).unwrap();
        std::fs::write(root.join(p), b"x").unwrap();
    }
    let preserved: BTreeSet<String> = ["/usr/lib/liba.so.1", "/usr/lib/libb.so.1"]
        .into_iter()
        .map(String::from)
        .collect();
    let mut edges: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    edges.insert(
        "/usr/lib/liba.so.1".into(),
        BTreeSet::from(["/usr/lib/libb.so.1".to_string()]),
    );
    edges.insert(
        "/usr/lib/libb.so.1".into(),
        BTreeSet::from(["/usr/lib/liba.so.1".to_string()]),
    );
    let unneeded = crate::needed_elf::find_unneeded_preserved(&root, &edges, &preserved);
    assert_eq!(unneeded, preserved);

    // An outside consumer of one keeps that one and, transitively, the other.
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::write(root.join("usr/bin/app"), b"x").unwrap();
    edges
        .get_mut("/usr/lib/liba.so.1")
        .unwrap()
        .insert("/usr/bin/app".to_string());
    let unneeded = crate::needed_elf::find_unneeded_preserved(&root, &edges, &preserved);
    assert!(unneeded.is_empty(), "{unneeded:?}");
}

/// Portage 3.0.84 1051: an unmerge of a package that owns no files skips the
/// linkage-map prune entirely, so an already-orphaned preserved library stays
/// until a package that owns files is unmerged or the merge-side prune runs.
/// Portage: vartree.py, dblink._prune_plib_registry (`instance_owns_files`).
#[test]
fn unmerge_of_an_empty_package_skips_the_preserved_lib_prune() {
    let tmp = tempdir();
    let root = tmp.join("root");
    seed_orphaned_preserved_lib(&root);
    let vdb_empty = root.join("var/db/pkg/dev-libs/empty-1.0");
    std::fs::create_dir_all(&vdb_empty).unwrap();
    std::fs::write(vdb_empty.join("CONTENTS"), "").unwrap();

    run_pkgfiles_unmerge(&root, "empty", "empty-1.0");
    assert!(
        root.join("usr/lib/libkeep.so.1").is_file(),
        "an instance owning no files cannot orphan a consumer; the prune must be skipped"
    );
    assert!(
        read_plib_registry(&root)
            .entries
            .contains_key("dev-libs/provider:0"),
        "the preserved-libs registry entry survives untouched"
    );
}

/// The same orphaned library is pruned when the unmerged package owns files
/// (and the preserved-libs registry has entries, so the prune still runs for
/// a package with no soname).
/// Portage: vartree.py, dblink._prune_plib_registry (registry entries branch).
#[test]
fn unmerge_of_a_package_with_files_still_prunes_an_orphaned_preserved_lib() {
    let tmp = tempdir();
    let root = tmp.join("root");
    seed_orphaned_preserved_lib(&root);
    let vdb_user = root.join("var/db/pkg/dev-libs/user-1.0");
    std::fs::create_dir_all(&vdb_user).unwrap();
    std::fs::write(vdb_user.join("CONTENTS"), "obj /usr/bin/userprog abc 1\n").unwrap();

    run_pkgfiles_unmerge(&root, "user", "user-1.0");
    assert!(
        !root.join("usr/lib/libkeep.so.1").exists(),
        "a package owning files runs the registry prune"
    );
    assert!(
        read_plib_registry(&root).entries.is_empty(),
        "the pruned registry entry is dropped"
    );
}

/// A package whose `NEEDED.ELF.2` lists no soname still unregisters its own
/// registry record, even when the unmerge-side preserve computation is
/// skipped.
/// Portage: vartree.py, dblink._prune_plib_registry (unregister on unmerge).
#[test]
fn unmerge_of_a_soname_less_package_still_unregisters_its_registry_entry() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::write(root.join("usr/bin/tool"), b"x").unwrap();
    let vdb = root.join("var/db/pkg/dev-libs/plain-1.0");
    std::fs::create_dir_all(&vdb).unwrap();
    std::fs::write(vdb.join("CONTENTS"), "obj /usr/bin/tool abc 1\n").unwrap();
    std::fs::write(vdb.join("COUNTER"), "5\n").unwrap();
    let mut entries = BTreeMap::new();
    entries.insert(
        "dev-libs/plain:0".to_string(),
        (
            "dev-libs/plain-1.0".to_string(),
            "5".to_string(),
            vec!["/usr/lib/libplain.so.1".to_string()],
        ),
    );
    std::fs::create_dir_all(root.join("usr/lib")).unwrap();
    std::fs::write(root.join("usr/lib/libplain.so.1"), b"x").unwrap();
    write_plib_registry(
        &root,
        &PlibRegistry {
            entries,
            orig_entries: BTreeMap::new(),
        },
    )
    .expect("seeding the registry succeeds");

    let preserved = preserve_libs_on_unmerge(PreserveLibsOnUnmergeArgs {
        root: &root,
        category: "dev-libs",
        pn: "plain",
        pf: "plain-1.0",
        slot: "0",
        contents_text: "obj /usr/bin/tool abc 1\n",
        is_replacement: false,
    })
    .expect("unmerge preserve computation succeeds");
    assert!(preserved.is_empty());
    assert!(
        !read_plib_registry(&root)
            .entries
            .contains_key("dev-libs/plain:0"),
        "the package's own registry entry is unregistered"
    );
}

/// Seeds a root with an orphaned preserved library and a provider registry
/// entry (no installed consumer).
fn seed_orphaned_preserved_lib(root: &Path) {
    std::fs::create_dir_all(root.join("usr/lib")).unwrap();
    std::fs::write(root.join("usr/lib/libkeep.so.1"), b"fake elf").unwrap();
    let mut entries = BTreeMap::new();
    entries.insert(
        "dev-libs/provider:0".to_string(),
        (
            "dev-libs/provider-1.0".to_string(),
            "4".to_string(),
            vec!["/usr/lib/libkeep.so.1".to_string()],
        ),
    );
    write_plib_registry(
        root,
        &PlibRegistry {
            entries,
            orig_entries: BTreeMap::new(),
        },
    )
    .expect("seeding the registry succeeds");
}

/// Runs the unmerge file-removal core for one installed package.
fn run_pkgfiles_unmerge(root: &Path, package: &str, pf: &str) {
    let mut listing = MergeListing::new(false);
    crate::ebuild_unmerge::unmerge_pkgfiles_into(crate::ebuild_unmerge::UnmergePkgfilesIntoArgs {
        root,
        category: "dev-libs",
        pn: package,
        pf,
        also_keep: &[],
        options: &crate::ebuild_unmerge::UnmergeOptions::default(),
        is_replacement: false,
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
        retire: None,
        listing: &mut listing,
    })
    .expect("unmerge_pkgfiles_into succeeds");
}

/// `libs_still_linked`: a library stays needed while a file outside the
/// removed set links against it, and only then (charter property 4).
#[test]
fn libs_still_linked_counts_only_consumers_that_stay() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/lib")).unwrap();
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    for (pf, path, needed) in [
        (
            "libk-1",
            "/usr/lib/libk.so.1",
            "X86_64;/usr/lib/libk.so.1;libk.so.1;;\n",
        ),
        ("app-1", "/usr/bin/app", "X86_64;/usr/bin/app;;;libk.so.1\n"),
        (
            "tool-1",
            "/usr/bin/tool",
            "X86_64;/usr/bin/tool;;;libk.so.1\n",
        ),
    ] {
        std::fs::write(root.join(&path[1..]), b"fake elf").unwrap();
        let vdb = root.join("var/db/pkg/dev-libs").join(pf);
        std::fs::create_dir_all(&vdb).unwrap();
        std::fs::write(vdb.join("CONTENTS"), format!("obj {path} abc 1\n")).unwrap();
        std::fs::write(vdb.join("NEEDED.ELF.2"), needed).unwrap();
    }
    let key = |pf: &str| ("dev-libs".to_string(), pf.to_string());
    let lib = BTreeSet::from(["/usr/lib/libk.so.1".to_string()]);
    let none = BTreeSet::new();
    assert_eq!(
        libs_still_linked(&root, &[key("libk-1")]).unwrap(),
        std::slice::from_ref(&lib)
    );
    assert_eq!(
        libs_still_linked(&root, &[key("app-1"), key("libk-1")]).unwrap(),
        [none.clone(), lib],
        "tool still links against it"
    );
    assert_eq!(
        libs_still_linked(&root, &[key("libk-1"), key("app-1"), key("tool-1")]).unwrap(),
        [none.clone(), none.clone(), none],
        "every consumer leaves with it"
    );
}
