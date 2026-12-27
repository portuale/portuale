use super::*;

/// A stale `-MERGING-<pf>` entry is invisible to every vdb reader, and the
/// next merge of the same package wipes it and publishes the live entry.
/// Portage: `dblink.py`, `treewalk`.
#[test]
fn stale_merging_entry_is_invisible_and_replaced_by_the_next_merge() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let stale = root.join("var/db/pkg/dev-libs/-MERGING-mergepkg-1.0");
    std::fs::create_dir_all(&stale).unwrap();
    std::fs::write(stale.join("SLOT"), "0\n").unwrap();
    std::fs::write(stale.join("COUNTER"), "41\n").unwrap();
    std::fs::write(
        stale.join("CONTENTS"),
        "obj /usr/share/mergepkg/hello.txt deadbeef 123\n",
    )
    .unwrap();
    std::fs::write(stale.join("NEEDED.ELF.2"), "junk\n").unwrap();
    assert!(!root.join("var/db/pkg/dev-libs/mergepkg-1.0").exists());

    assert!(portage_repo::all_installed_packages(&root).is_empty());
    assert!(portage_repo::installed_versions(&root, "dev-libs", "mergepkg").is_empty());
    assert!(
        find_owners(&root, &["/usr/share/mergepkg/hello.txt".to_string()]).is_empty(),
        "a stale half-written CONTENTS claims nothing"
    );
    assert!(
        crate::needed_elf::read_all_needed_entries(&root)
            .unwrap()
            .is_empty(),
        "a stale NEEDED.ELF.2 indexes nothing"
    );

    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/mergepkg/mergepkg-1.0.ebuild");
    assert_eq!(
        run_merge(
            &ebuild,
            &root,
            &portage_tmpdir,
            &MergeOptions::default(),
            None
        )
        .unwrap(),
        0
    );
    let vdb_dir = root.join("var/db/pkg/dev-libs/mergepkg-1.0");
    let contents = std::fs::read_to_string(vdb_dir.join("CONTENTS")).unwrap();
    assert!(
        contents
            .lines()
            .any(|l| l.starts_with("obj /usr/share/mergepkg/hello.txt "))
    );
    assert!(
        !contents.contains("deadbeef"),
        "the stale CONTENTS is fully replaced, not merged"
    );
    assert!(!stale.exists(), "the stale temporary is wiped");
    assert_eq!(portage_repo::all_installed_packages(&root).len(), 1);
}

/// A symlink pointing at a directory is never collision-checked, and
/// `merge_tree` lands it at the first `dest.backup.NNNN`, keeping the dir.
/// Portage: `vartree.py`, `mergeme`.
#[test]
fn directory_target_symlink_over_a_real_directory_is_ignored_and_backed_up() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let image = tmp.join("image");
    std::fs::create_dir_all(root.join("lib/firmware/nvidia/ad103")).unwrap();
    std::fs::write(
        root.join("lib/firmware/nvidia/ad103/some.bin"),
        b"installed",
    )
    .unwrap();
    // An unclaimed ordinary collision alongside: must not abort under
    // `protect_owned` alone either.
    std::fs::create_dir_all(root.join("lib/firmware/brcm")).unwrap();
    std::fs::write(root.join("lib/firmware/brcm/stray.txt"), b"stray on disk").unwrap();

    std::fs::create_dir_all(image.join("lib/firmware/nvidia/real")).unwrap();
    std::fs::write(image.join("lib/firmware/nvidia/real/some.bin"), b"new").unwrap();
    std::os::unix::fs::symlink("real", image.join("lib/firmware/nvidia/ad103")).unwrap();
    std::fs::create_dir_all(image.join("lib/firmware/brcm")).unwrap();
    std::fs::write(image.join("lib/firmware/brcm/stray.txt"), b"new stray").unwrap();

    let empty_plib = HashMap::new();
    let empty_blocked = HashSet::new();
    let (collisions, symlink_collisions, _, image_files, image_symlinks, _) =
        find_collisions(FindCollisionsArgs {
            d: &image,
            root: &root,
            category: "sys-kernel",
            package: "linux-firmware",
            new_pf: "linux-firmware-1",
            slot: "0",
            config_protect: "/etc",
            config_protect_mask: "/etc/env.d",
            plib_inodes: &empty_plib,
            blocked: &empty_blocked,
            collision_ignore: "",
        })
        .expect("find_collisions succeeds");
    assert!(
        symlink_collisions.is_empty(),
        "a directory-target symlink is not a PMS 13.4 collision: {symlink_collisions:?}"
    );
    // The ordinary stray-file collision is reported...
    assert_eq!(collisions, vec!["/lib/firmware/brcm/stray.txt".to_string()]);
    // The collision line counts regular files plus non-directory
    // symlinks (the directory-target `ad103` link counts as neither).
    assert_eq!((image_files, image_symlinks), (2, 0));
    assert!(
        find_owners(&root, &collisions).is_empty(),
        "the stray file is unclaimed"
    );

    let mut cfgfiledict = BTreeMap::new();
    merge_tree(MergeTreeArgs {
        d: &image,
        root: &root,
        category: "sys-kernel",
        installed_instance_pf: None,
        protect_if_modified: true,
        config_protect: "/etc",
        config_protect_mask: "/etc/env.d",
        noconfmem: false,
        cfgfiledict: &mut cfgfiledict,
        xattrs: &XattrPolicy::default(),
        listing: &mut MergeListing::new(false),
    })
    .expect("merge_tree succeeds");

    assert!(root.join("lib/firmware/nvidia/ad103").is_dir());
    assert_eq!(
        std::fs::read_link(root.join("lib/firmware/nvidia/ad103.backup.0000")).unwrap(),
        PathBuf::from("real")
    );
    assert_eq!(
        std::fs::read_to_string(root.join("lib/firmware/brcm/stray.txt")).unwrap(),
        "new stray"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Every `!atom`/`!!atom` in an already-flat dep list is matched against
/// the installed vdb; non-blocker atoms are ignored.
/// Portage: `vartree.py`, `blocked_installed_packages`.
#[test]
fn blockers_from_flat_deps_matches_only_blocker_atoms_against_the_vdb() {
    let tmp = tempdir();
    let root = tmp.join("root");
    // `normalpkg` carries a sub-slot, so the re-point through the vdb seam
    // must preserve the `split_once('/')` post-processing.
    for (pf, slot) in [("blockedpkg-1.0", "0"), ("normalpkg-2.0", "3/3.1")] {
        let vdb = root.join("var/db/pkg/dev-libs").join(pf);
        std::fs::create_dir_all(&vdb).unwrap();
        std::fs::write(vdb.join("SLOT"), format!("{slot}\n")).unwrap();
    }

    let deps = [
        "!dev-libs/blockedpkg".to_string(),
        "dev-libs/normalpkg".to_string(),
        "!!dev-libs/notinstalled".to_string(),
    ];
    let blocked = blockers_from_flat_deps(&root, &deps);
    assert_eq!(
        blocked,
        HashSet::from([("dev-libs".to_string(), "blockedpkg-1.0".to_string())])
    );

    // A slot-restricted blocker only matches the matching slot.
    assert!(blockers_from_flat_deps(&root, &["!dev-libs/normalpkg:0".to_string()]).is_empty());
    assert_eq!(
        blockers_from_flat_deps(&root, &["!dev-libs/normalpkg:3".to_string()]),
        HashSet::from([("dev-libs".to_string(), "normalpkg-2.0".to_string())])
    );
}

/// `find_owners` and `ContentsIndex` read each installed entry's `CONTENTS`
/// through the installed-db seam.
#[test]
fn find_owners_reads_contents_through_the_packages_db_seam() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkg_dir = root.join("var/db/pkg/dev-libs/findownerspkg-1.0");
    std::fs::create_dir_all(&pkg_dir).unwrap();
    std::fs::write(
        pkg_dir.join("CONTENTS"),
        "dir /usr/share/findownerspkg\nobj /usr/share/findownerspkg/owned.txt abc 0\n",
    )
    .unwrap();

    assert!(
        ContentsIndex::installed(&root, "dev-libs", "findownerspkg-1.0")
            .owns(&root, "/usr/share/findownerspkg/owned.txt")
    );
    assert!(
        !ContentsIndex::installed(&root, "dev-libs", "findownerspkg-1.0")
            .owns(&root, "/usr/share/findownerspkg/other.txt")
    );

    let collisions = vec!["/usr/share/findownerspkg/owned.txt".to_string()];
    assert_eq!(
        find_owners(&root, &collisions),
        BTreeMap::from([(
            "dev-libs/findownerspkg-1.0".to_string(),
            vec!["/usr/share/findownerspkg/owned.txt".to_string()],
        )])
    );
    assert!(
        find_owners(&root, &["/usr/share/findownerspkg/stray.txt".to_string()]).is_empty(),
        "a path no installed entry recorded stays unclaimed"
    );
}

/// Portage `dblink._match_contents` and `_owners_db` `_dir_aliases`: two
/// spellings of one directory behind a symlink are the same target path.
#[test]
fn collision_and_owner_match_across_symlinked_parent_directory() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let image = tmp.join("image");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
    std::fs::write(root.join("usr/bin/x"), b"from a\n").unwrap();
    let vdb = root.join("var/db/pkg/dev-libs/coll-a-1");
    std::fs::create_dir_all(&vdb).unwrap();
    std::fs::write(vdb.join("SLOT"), "0\n").unwrap();
    std::fs::write(vdb.join("CONTENTS"), "dir /bin\nobj /bin/x abc 123\n").unwrap();

    std::fs::create_dir_all(image.join("usr/bin")).unwrap();
    std::fs::write(image.join("usr/bin/x"), b"from b\n").unwrap();

    let empty_plib = HashMap::new();
    let empty_blocked = HashSet::new();
    let (collisions, symlink_collisions, _, _, _, internal) = find_collisions(FindCollisionsArgs {
        d: &image,
        root: &root,
        category: "dev-libs",
        package: "coll-b",
        new_pf: "coll-b-1",
        slot: "0",
        config_protect: "/etc",
        config_protect_mask: "/etc/env.d",
        plib_inodes: &empty_plib,
        blocked: &empty_blocked,
        collision_ignore: "",
    })
    .unwrap();
    assert_eq!(collisions, vec!["/usr/bin/x".to_string()]);
    assert!(symlink_collisions.is_empty());
    assert!(internal.is_empty());
    assert_eq!(
        find_owners(&root, &collisions),
        BTreeMap::from([(
            "dev-libs/coll-a-1".to_string(),
            vec!["/usr/bin/x".to_string()]
        )])
    );
    assert!(ContentsIndex::installed(&root, "dev-libs", "coll-a-1").owns(&root, "/usr/bin/x"));

    // Same package in the same slot (`own_versions`) and a blocker both
    // exclude the path through `isowner`, so an upgrade is not a collision.
    let (own_collisions, _, _, _, _, _) = find_collisions(FindCollisionsArgs {
        d: &image,
        root: &root,
        category: "dev-libs",
        package: "coll-a",
        new_pf: "coll-a-2",
        slot: "0",
        config_protect: "/etc",
        config_protect_mask: "/etc/env.d",
        plib_inodes: &empty_plib,
        blocked: &empty_blocked,
        collision_ignore: "",
    })
    .unwrap();
    assert!(
        own_collisions.is_empty(),
        "own upgrade excluded: {own_collisions:?}"
    );

    // The same installed pf is replaced even when its recorded slot is
    // invalid and reads as another slot (Portage's treewalk appends the
    // installed same-cpv entry to `others_in_slot`).
    std::fs::write(root.join("var/db/pkg/dev-libs/coll-a-1/SLOT"), "!!\n").unwrap();
    let (same_pf_collisions, _, _, _, _, _) = find_collisions(FindCollisionsArgs {
        d: &image,
        root: &root,
        category: "dev-libs",
        package: "coll-a",
        new_pf: "coll-a-1",
        slot: "2",
        config_protect: "/etc",
        config_protect_mask: "/etc/env.d",
        plib_inodes: &empty_plib,
        blocked: &empty_blocked,
        collision_ignore: "",
    })
    .unwrap();
    assert!(
        same_pf_collisions.is_empty(),
        "same-pf invalid slot excluded: {same_pf_collisions:?}"
    );

    let blocked = HashSet::from([("dev-libs".to_string(), "coll-a-1".to_string())]);
    let (blocker_collisions, _, _, _, _, _) = find_collisions(FindCollisionsArgs {
        d: &image,
        root: &root,
        category: "dev-libs",
        package: "coll-b",
        new_pf: "coll-b-2",
        slot: "0",
        config_protect: "/etc",
        config_protect_mask: "/etc/env.d",
        plib_inodes: &empty_plib,
        blocked: &blocked,
        collision_ignore: "",
    })
    .unwrap();
    assert!(
        blocker_collisions.is_empty(),
        "blocker excluded: {blocker_collisions:?}"
    );
}

/// Portage `_collision_protect` `internal_collisions` and `_compare_files`
/// skipped types (`vartree.py`, `dblink._collision_protect`).
#[test]
fn internal_collision_via_lib64_symlink_ignores_identical_files() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let image = tmp.join("image");
    std::fs::create_dir_all(root.join("usr/lib")).unwrap();
    std::os::unix::fs::symlink("lib", root.join("usr/lib64")).unwrap();
    std::fs::create_dir_all(image.join("usr/lib")).unwrap();
    std::fs::create_dir_all(image.join("usr/lib64")).unwrap();
    std::fs::write(image.join("usr/lib/f"), b"one\n").unwrap();
    std::fs::write(image.join("usr/lib64/f"), b"two\n").unwrap();

    let run = |d: &Path| {
        find_collisions(FindCollisionsArgs {
            d,
            root: &root,
            category: "dev-libs",
            package: "icol",
            new_pf: "icol-1",
            slot: "0",
            config_protect: "/etc",
            config_protect_mask: "/etc/env.d",
            plib_inodes: &HashMap::new(),
            blocked: &HashSet::new(),
            collision_ignore: "",
        })
        .unwrap()
    };
    let (collisions, _, _, files, _, internal) = run(&image);
    assert!(collisions.is_empty(), "nothing pre-exists on ROOT");
    assert_eq!(files, 2);
    assert_eq!(
        internal,
        vec![(
            "/usr/lib/f".to_string(),
            vec!["/usr/lib/f".to_string(), "/usr/lib64/f".to_string()]
        )]
    );
    let msg = internal_collision_message(InternalCollisionMessageArgs {
        cpv: "dev-libs/icol-1",
        root: &root,
        internal: &internal,
    });
    assert!(
        msg.contains("internal collisions between non-identical files"),
        "{msg}"
    );
    assert!(
        msg.contains("NOT merged due to internal collisions"),
        "{msg}"
    );

    // Identical content with different mtimes: no internal collision.
    std::fs::write(image.join("usr/lib64/f"), b"one\n").unwrap();
    filetime::set_file_mtime(
        image.join("usr/lib/f"),
        filetime::FileTime::from_unix_time(1000000, 0),
    )
    .unwrap();
    filetime::set_file_mtime(
        image.join("usr/lib64/f"),
        filetime::FileTime::from_unix_time(2000000, 0),
    )
    .unwrap();
    assert!(run(&image).5.is_empty(), "identical content ignores mtime");

    // One hardlinked inode in ${D}: also identical.
    std::fs::remove_file(image.join("usr/lib64/f")).unwrap();
    std::fs::hard_link(image.join("usr/lib/f"), image.join("usr/lib64/f")).unwrap();
    assert!(
        run(&image).5.is_empty(),
        "same inode is never an internal collision"
    );
}

/// Removal never deletes a file another installed package still claims,
/// even with `unmerge-orphans` on; once the other package is removed too,
/// the file goes.
#[test]
fn unmerge_keeps_a_file_still_claimed_by_another_package() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
    std::fs::write(root.join("usr/bin/x"), b"shared\n").unwrap();
    let meta = std::fs::symlink_metadata(root.join("usr/bin/x")).unwrap();
    let mtime = mtime_secs(&meta).unwrap();
    let md5 = md5_hex(&root.join("usr/bin/x")).unwrap();

    for (pf, dir, path) in [
        ("unm-a-1", "/bin", "/bin/x"),
        ("unm-b-1", "/usr/bin", "/usr/bin/x"),
    ] {
        let dir_path = root.join("var/db/pkg/app-misc").join(pf);
        std::fs::create_dir_all(&dir_path).unwrap();
        std::fs::write(dir_path.join("SLOT"), "0\n").unwrap();
        std::fs::write(
            dir_path.join("CONTENTS"),
            format!("dir /usr\ndir {dir}\nobj {path} {md5} {mtime}\n"),
        )
        .unwrap();
    }

    let unmerge = |pf: &str, pn: &str| {
        crate::ebuild_unmerge::unmerge_pkgfiles_into(
            crate::ebuild_unmerge::UnmergePkgfilesIntoArgs {
                root: &root,
                category: "app-misc",
                pn,
                pf,
                also_keep: &[],
                options: &crate::ebuild_unmerge::UnmergeOptions::default(),
                is_replacement: false,
                replacement_preserved: &BTreeMap::new(),
                replacement_needed: &[],
                retire: None,
                listing: &mut MergeListing::new(false),
            },
        )
        .unwrap();
    };

    unmerge("unm-a-1", "unm-a");
    assert!(
        root.join("usr/bin/x").is_file(),
        "b still owns the live file"
    );
    assert!(root.join("var/db/pkg/app-misc/unm-b-1").is_dir());

    unmerge("unm-b-1", "unm-b");
    assert!(
        !root.join("usr/bin/x").exists(),
        "last owner removes the file"
    );
}

/// `COLLISION_IGNORE` patterns, including a directory token turned into
/// `/*`, exclude paths from the collision list.
/// Portage: `vartree.py`, `dblink._collision_protect`.
#[test]
fn collision_ignore_matches_patterns_and_directory_tokens() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let image = tmp.join("image");
    for dir in ["usr/share/x", "usr/share/ign", "usr/share/py"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
        std::fs::create_dir_all(image.join(dir)).unwrap();
    }
    for rel in ["usr/share/x/f", "usr/share/ign/f", "usr/share/py/m.pyc"] {
        std::fs::write(root.join(rel), b"stray\n").unwrap();
        std::fs::write(image.join(rel), b"new\n").unwrap();
    }
    let (mut collisions, _, _, _, _, _) = find_collisions(FindCollisionsArgs {
        d: &image,
        root: &root,
        category: "dev-libs",
        package: "cign",
        new_pf: "cign-1",
        slot: "0",
        config_protect: "/etc",
        config_protect_mask: "/etc/env.d",
        plib_inodes: &HashMap::new(),
        blocked: &HashSet::new(),
        collision_ignore: "*.py[co] /usr/share/ign",
    })
    .unwrap();
    collisions.sort();
    assert_eq!(collisions, vec!["/usr/share/x/f".to_string()]);
}

/// A collision that does not abort still names every path it overwrites and
/// ends with Portage's "merged despite file collisions" line.
/// Portage: `vartree.py`, `dblink.treewalk`.
#[test]
fn collision_message_without_abort_names_overwritten_files() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let collisions = vec!["/usr/share/x/f".to_string()];
    let warning = collision_message(&root, "dev-libs/a-1", &collisions, &[], false);
    assert!(warning.contains("overwrite"), "{warning}");
    assert!(warning.contains("/usr/share/x/f"), "{warning}");
    assert!(warning.contains("(unclaimed):"), "{warning}");
    assert!(
        warning.contains("Package 'dev-libs/a-1' merged despite file collisions."),
        "{warning}"
    );
    assert!(!warning.contains("NOT merged"), "{warning}");
    let abort = collision_message(&root, "dev-libs/a-1", &collisions, &[], true);
    assert!(
        abort.contains("Package 'dev-libs/a-1' NOT merged due to file collisions."),
        "{abort}"
    );
}

/// `PORTAGE_PACKAGE_EMPTY_ABORT="1"` refuses an empty package over an
/// installed same-slot package with files, naming the files; off by default
/// and bypassed when the image has a file.
/// Portage: `vartree.py`, `dblink.treewalk`.
#[test]
fn package_empty_abort_names_installed_files_and_can_be_disabled() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let image = tmp.join("image");
    std::fs::create_dir_all(image.join("usr/share/empty")).unwrap();
    let vdb = root.join("var/db/pkg/dev-libs/empty-1");
    std::fs::create_dir_all(&vdb).unwrap();
    std::fs::write(vdb.join("SLOT"), "0\n").unwrap();
    std::fs::write(
        vdb.join("CONTENTS"),
        "dir /usr\ndir /usr/share\ndir /usr/share/empty\nobj /usr/share/empty/f abc 1\n",
    )
    .unwrap();
    let default_options = MergeOptions::default();
    let disabled = PackageEmptyAbortArgs {
        root: &root,
        category: "dev-libs",
        package: "empty",
        new_pf: "empty-2",
        main_slot: "0",
        image: &image,
        options: &default_options,
    };
    assert!(
        package_empty_abort_message(disabled).unwrap().is_none(),
        "off by default"
    );
    let enabled_options = MergeOptions {
        package_empty_abort: true,
        ..MergeOptions::default()
    };
    let enabled = || PackageEmptyAbortArgs {
        root: &root,
        category: "dev-libs",
        package: "empty",
        new_pf: "empty-2",
        main_slot: "0",
        image: &image,
        options: &enabled_options,
    };
    let message = package_empty_abort_message(enabled())
        .unwrap()
        .expect("empty package over installed files aborts");
    assert!(
        message.contains("The 'dev-libs/empty-2' package will not install any files"),
        "{message}"
    );
    assert!(
        message.contains("currently installed 'dev-libs/empty-1' package has the following files"),
        "{message}"
    );
    assert!(
        message.contains(&root.join("usr/share/empty/f").display().to_string()),
        "{message}"
    );
    assert!(
        message.contains("package dev-libs/empty-2 NOT merged"),
        "{message}"
    );
    assert!(
        message.contains("PORTAGE_PACKAGE_EMPTY_ABORT=\"0\""),
        "{message}"
    );
    std::fs::write(image.join("usr/share/empty/new"), b"new\n").unwrap();
    assert!(
        package_empty_abort_message(enabled()).unwrap().is_none(),
        "an image with a file is not empty"
    );
}
