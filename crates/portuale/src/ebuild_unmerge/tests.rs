use super::*;
use crate::ebuild_merge::set_file_mtime;
use portage_util::TempDir;

fn tempdir() -> TempDir {
    TempDir::new("portuale-ebuild-unmerge-test")
}

#[test]
fn is_unmerge_command_covers_exactly_unmerge() {
    assert!(is_unmerge_command("unmerge"));
    assert!(!is_unmerge_command("merge"));
    assert!(!is_unmerge_command("qmerge"));
    assert!(!is_unmerge_command("install"));
}

#[test]
fn parse_contents_reads_type_and_path_ignoring_trailing_fields() {
    let text = "dir /usr\nobj /usr/hello.txt abc123 100\nsym /usr/link -> hello.txt 100\n";
    let entries = parse_contents(text);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].node_type, "dir");
    assert_eq!(entries[0].abs_path, "/usr");
    assert_eq!(entries[1].node_type, "obj");
    assert_eq!(entries[1].abs_path, "/usr/hello.txt");
    assert_eq!(entries[2].node_type, "sym");
    assert_eq!(entries[2].abs_path, "/usr/link");
}

#[test]
fn parse_contents_keeps_spaces_in_paths_and_skips_junk() {
    // Portage 3.0.82.2, S0 cell S1 shapes: the shared parser
    // keeps the full path; a non-matching line is skipped.
    let text = "obj /usr/share/t355/a b.txt abc123 100\n\
                    sym /usr/share/t355/c d -> a b.txt 100\n\
                    junk line here\n";
    let entries = parse_contents(text);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].node_type, "obj");
    assert_eq!(entries[0].abs_path, "/usr/share/t355/a b.txt");
    assert_eq!(entries[0].mtime, Some(100));
    assert_eq!(entries[1].node_type, "sym");
    assert_eq!(entries[1].abs_path, "/usr/share/t355/c d");
    assert_eq!(entries[1].mtime, Some(100));
}

#[test]
fn remove_contents_deletes_files_symlinks_and_empties_directories() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/x")).unwrap();
    std::fs::write(root.join("usr/share/x/hello.txt"), b"hello").unwrap();
    std::os::unix::fs::symlink("hello.txt", root.join("usr/share/x/link.txt")).unwrap();

    let file_mtime =
        ebuild_merge::mtime_secs(&std::fs::metadata(root.join("usr/share/x/hello.txt")).unwrap())
            .unwrap();
    let link_mtime = ebuild_merge::mtime_secs(
        &std::fs::symlink_metadata(root.join("usr/share/x/link.txt")).unwrap(),
    )
    .unwrap();
    // Real md5s: the `!md5` arm keeps an entry whose content drifted.
    let hello_md5 = ebuild_merge::md5_hex(&root.join("usr/share/x/hello.txt")).unwrap();
    let contents = format!(
        "dir /usr\n\
             dir /usr/share\n\
             dir /usr/share/x\n\
             obj /usr/share/x/hello.txt {hello_md5} {file_mtime}\n\
             sym /usr/share/x/link.txt -> hello.txt {link_mtime}\n"
    );

    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(!root.join("usr/share/x/hello.txt").exists());
    assert!(
        root.join("usr/share/x/link.txt")
            .symlink_metadata()
            .is_err()
    );
    assert!(!root.join("usr/share/x").exists());
    assert!(!root.join("usr/share").exists());
    assert!(!root.join("usr").exists());
}

#[test]
fn remove_contents_leaves_a_locally_modified_file_in_place() {
    // Changed mtime reads as locally modified and stays (this also
    // protects CONFIG_PROTECT'd files).
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("etc.conf"), b"user's own edits").unwrap();

    // A recorded mtime that can never match the file just written
    // above (created "now").
    let contents = "obj /etc.conf abc123 1\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        root.join("etc.conf").is_file(),
        "a locally-modified file must survive unmerge"
    );
}

#[test]
fn remove_contents_with_unmerge_orphans_deletes_a_locally_modified_file() {
    // Unlike the default (previous test), a locally-modified entry
    // is deleted anyway.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("etc.conf"), b"user's own edits").unwrap();

    let contents = "obj /etc.conf abc123 1\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: true,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        !root.join("etc.conf").exists(),
        "unmerge-orphans deletes a locally-modified file too"
    );
}

#[test]
fn remove_contents_with_unmerge_orphans_still_respects_config_protect() {
    // Excludes a CONFIG_PROTECT'd path: only the `!mtime` check is
    // overridden, not CONFIG_PROTECT itself.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("etc")).unwrap();
    std::fs::write(root.join("etc/foo.conf"), b"user's own edits").unwrap();

    let contents = "obj /etc/foo.conf abc123 1\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: true,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        root.join("etc/foo.conf").is_file(),
        "unmerge-orphans must not delete a CONFIG_PROTECT'd path"
    );
}

#[test]
fn remove_contents_with_unmerge_orphans_leaves_a_symlink_to_a_directory_alone() {
    // R2 skips a live `/lib` symlink before anything else (this also
    // exercises the orphan arm's symlink-to-directory exclusion, which
    // would leave it alone here too).
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("real-lib")).unwrap();
    std::os::unix::fs::symlink(root.join("real-lib"), root.join("lib")).unwrap();

    let contents = "sym /lib -> whatever 1\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: true,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        root.join("lib").symlink_metadata().is_ok(),
        "unmerge-orphans must not delete a symlink-to-directory"
    );
}

#[test]
fn remove_contents_tolerates_a_directory_still_shared_with_another_package() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share")).unwrap();
    // A file this CONTENTS doesn't know about, simulating another
    // still-installed package's own file in the same shared dir.
    std::fs::write(root.join("usr/share/other.txt"), b"other").unwrap();

    let contents = "dir /usr\ndir /usr/share\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    // /usr/share survives (non-empty), and so does its parent.
    assert!(root.join("usr/share/other.txt").is_file());
}

#[test]
fn remove_contents_tolerates_entries_already_gone() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let contents = "obj /usr/share/x/hello.txt abc123 100\ndir /usr/share/x\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("missing entries are not an error");
}

#[test]
fn remove_contents_skips_a_path_another_same_slot_package_still_owns() {
    // A path another same-slot entry's `CONTENTS` claims is left alone
    // before the mtime check.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share")).unwrap();
    std::fs::write(root.join("usr/share/shared.txt"), b"shared").unwrap();
    std::fs::write(root.join("usr/share/only-mine.txt"), b"mine").unwrap();

    // Matching mtimes, so only the ownership check can explain the skip.
    let shared_mtime =
        ebuild_merge::mtime_secs(&std::fs::metadata(root.join("usr/share/shared.txt")).unwrap())
            .unwrap();
    let mine_mtime =
        ebuild_merge::mtime_secs(&std::fs::metadata(root.join("usr/share/only-mine.txt")).unwrap())
            .unwrap();

    let other_vdb = root.join("var/db/pkg/dev-libs/otherpkg-2.0");
    std::fs::create_dir_all(&other_vdb).unwrap();
    std::fs::write(
        other_vdb.join("CONTENTS"),
        format!("obj /usr/share/shared.txt abc123 {shared_mtime}\n"),
    )
    .unwrap();

    // Real md5s: the `!md5` arm keeps an entry whose content drifted.
    let shared_md5 = ebuild_merge::md5_hex(&root.join("usr/share/shared.txt")).unwrap();
    let mine_md5 = ebuild_merge::md5_hex(&root.join("usr/share/only-mine.txt")).unwrap();
    let contents = format!(
        "obj /usr/share/shared.txt {shared_md5} {shared_mtime}\n\
             obj /usr/share/only-mine.txt {mine_md5} {mine_mtime}\n"
    );
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &["otherpkg-2.0".to_string()],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        root.join("usr/share/shared.txt").is_file(),
        "a path another same-slot package still owns must survive unmerge"
    );
    assert!(
        !root.join("usr/share/only-mine.txt").exists(),
        "a path no other same-slot package owns is still deleted normally"
    );
}

#[test]
fn remove_contents_collects_a_removed_cfgfiledict_path_into_stale_confmem() {
    // A removed path the config memory still remembers is collected
    // for the caller to drop.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("etc.conf"), b"content").unwrap();
    let mtime =
        ebuild_merge::mtime_secs(&std::fs::metadata(root.join("etc.conf")).unwrap()).unwrap();

    let mut cfgfiledict = BTreeMap::new();
    cfgfiledict.insert("/etc.conf".to_string(), "deadbeef".to_string());
    cfgfiledict.insert("/untouched.conf".to_string(), "cafebabe".to_string());

    // A real md5: the path is genuinely removed (not `!md5`-kept).
    let md5 = ebuild_merge::md5_hex(&root.join("etc.conf")).unwrap();
    let contents = format!("obj /etc.conf {md5} {mtime}\n");
    let mut stale_confmem = Vec::new();
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &cfgfiledict,
        stale_confmem: &mut stale_confmem,
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert_eq!(stale_confmem, vec!["/etc.conf".to_string()]);
}

#[test]
fn remove_contents_does_not_mark_an_owned_path_stale_even_if_cfgfiledict_remembers_it() {
    // An owned path is never stale: the memory still serves the survivor.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share")).unwrap();
    std::fs::write(root.join("usr/share/shared.txt"), b"shared").unwrap();
    let mtime =
        ebuild_merge::mtime_secs(&std::fs::metadata(root.join("usr/share/shared.txt")).unwrap())
            .unwrap();

    let other_vdb = root.join("var/db/pkg/dev-libs/otherpkg-2.0");
    std::fs::create_dir_all(&other_vdb).unwrap();
    std::fs::write(
        other_vdb.join("CONTENTS"),
        format!("obj /usr/share/shared.txt abc123 {mtime}\n"),
    )
    .unwrap();

    let mut cfgfiledict = BTreeMap::new();
    cfgfiledict.insert("/usr/share/shared.txt".to_string(), "deadbeef".to_string());

    let contents = format!("obj /usr/share/shared.txt abc123 {mtime}\n");
    let mut stale_confmem = Vec::new();
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &["otherpkg-2.0".to_string()],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &cfgfiledict,
        stale_confmem: &mut stale_confmem,
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(stale_confmem.is_empty());
}

#[test]
fn remove_contents_leaves_an_orphaned_symlink_alone_while_its_target_is_still_needed() {
    // The orphaned symlink's target is not this package's `dir` entry,
    // so both survive untouched.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("keep/target")).unwrap();
    std::fs::write(root.join("keep/target/other.txt"), b"other").unwrap();
    std::os::unix::fs::symlink(root.join("keep/target"), root.join("keep/link")).unwrap();

    let other_vdb = root.join("var/db/pkg/dev-libs/orphanpkg-2.0");
    std::fs::create_dir_all(&other_vdb).unwrap();
    std::fs::write(other_vdb.join("CONTENTS"), "dir /keep/link\n").unwrap();

    let contents = "dir /keep\nsym /keep/link -> whatever 100\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &["orphanpkg-2.0".to_string()],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        root.join("keep/link").symlink_metadata().is_ok(),
        "the orphaned symlink itself must survive -- its target is never resolved"
    );
    assert!(
        root.join("keep/target/other.txt").is_file(),
        "the symlink's own target directory, owned by nobody in this removal, is untouched"
    );
}

#[test]
fn remove_contents_deletes_an_orphaned_symlink_once_its_target_directory_empties_and_revisits_the_freed_parent()
 {
    // This time the target is this package's `dir` entry: both go,
    // and the parent gets a revisit.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("zzz-parent")).unwrap();
    std::fs::create_dir_all(root.join("aaa-target")).unwrap();
    std::os::unix::fs::symlink(root.join("aaa-target"), root.join("zzz-parent/compat-link"))
        .unwrap();

    let other_vdb = root.join("var/db/pkg/dev-libs/orphanpkg-2.0");
    std::fs::create_dir_all(&other_vdb).unwrap();
    std::fs::write(other_vdb.join("CONTENTS"), "dir /zzz-parent/compat-link\n").unwrap();

    let contents =
        "dir /zzz-parent\nsym /zzz-parent/compat-link -> whatever 100\ndir /aaa-target\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &["orphanpkg-2.0".to_string()],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        !root
            .join("zzz-parent/compat-link")
            .symlink_metadata()
            .is_ok(),
        "the symlink is deleted once its own target directory actually empties"
    );
    assert!(
        !root.join("aaa-target").exists(),
        "the symlink's own target directory is removed normally"
    );
    assert!(
        !root.join("zzz-parent").exists(),
        "the parent, blocked only by the now-deleted symlink, is revisited and removed too (bug #640058)"
    );
}

#[test]
fn cleanup_info_dir_removes_a_lone_leftover_index_file() {
    let tmp = tempdir();
    let info = tmp.join("info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("dir"), b"").unwrap();

    cleanup_info_dir(
        &info,
        (0, 0),
        &BTreeSet::new(),
        &mut ebuild_merge::MergeListing::new(false),
    );

    assert!(!info.join("dir").exists());
}

#[test]
fn cleanup_info_dir_removes_both_dir_and_dir_old() {
    let tmp = tempdir();
    let info = tmp.join("info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("dir"), b"").unwrap();
    std::fs::write(info.join("dir.old"), b"").unwrap();

    cleanup_info_dir(
        &info,
        (0, 0),
        &BTreeSet::new(),
        &mut ebuild_merge::MergeListing::new(false),
    );

    assert!(!info.join("dir").exists());
    assert!(!info.join("dir.old").exists());
}

#[test]
fn cleanup_info_dir_leaves_a_real_remaining_file_alone() {
    // Cleanup fires only when everything remaining is the index subset;
    // any other file keeps it all.
    let tmp = tempdir();
    let info = tmp.join("info");
    std::fs::create_dir_all(&info).unwrap();
    std::fs::write(info.join("dir"), b"").unwrap();
    std::fs::write(info.join("automake.info"), b"real content").unwrap();

    cleanup_info_dir(
        &info,
        (0, 0),
        &BTreeSet::new(),
        &mut ebuild_merge::MergeListing::new(false),
    );

    assert!(info.join("dir").exists());
    assert!(info.join("automake.info").exists());
}

#[test]
fn cleanup_info_dir_ignores_a_directory_not_named_info() {
    let tmp = tempdir();
    let other = tmp.join("not-info");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("dir"), b"").unwrap();

    cleanup_info_dir(
        &other,
        (0, 0),
        &BTreeSet::new(),
        &mut ebuild_merge::MergeListing::new(false),
    );

    assert!(other.join("dir").exists());
}

#[test]
fn cleanup_info_dir_fires_on_an_infodirs_inodes_match_even_when_not_named_info() {
    // The inode match fires independently of the `info` name: an
    // `INFOPATH` entry can name any directory.
    let tmp = tempdir();
    let other = tmp.join("not-info-at-all");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("dir"), b"").unwrap();

    let meta = std::fs::metadata(&other).unwrap();
    let inode_key = (meta.dev(), meta.ino());
    let infodirs_inodes = BTreeSet::from([inode_key]);

    cleanup_info_dir(
        &other,
        inode_key,
        &infodirs_inodes,
        &mut ebuild_merge::MergeListing::new(false),
    );

    assert!(!other.join("dir").exists());
}

#[test]
fn remove_contents_removes_an_info_directory_blocked_only_by_a_leftover_index_file() {
    // Without the cleanup the info dir would never empty out (`dir`
    // is untracked).
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/info")).unwrap();
    std::fs::write(root.join("usr/share/info/dir"), b"").unwrap();

    let contents = "dir /usr/share\ndir /usr/share/info\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        !root.join("usr/share/info").exists(),
        "the info directory is fully removed once its own leftover index is cleaned up"
    );
    assert!(!root.join("usr/share").exists());
}

#[test]
fn remove_contents_removes_a_real_env_d_sourced_infopath_directory_not_named_info() {
    // End to end: the env.d collation and the `infodirs_inodes`
    // threading connect.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("etc/env.d")).unwrap();
    std::fs::create_dir_all(root.join("opt/pkg/docs")).unwrap();
    std::fs::write(root.join("opt/pkg/docs/dir"), b"").unwrap();
    std::fs::write(
        root.join("etc/env.d/50-pkg"),
        "INFOPATH=\"/opt/pkg/docs\"\n",
    )
    .unwrap();

    let infodirs_inodes = crate::env_update::info_dirs_inodes(&root);
    assert!(
        !infodirs_inodes.is_empty(),
        "the real env.d entry must resolve"
    );

    let contents = "dir /opt/pkg\ndir /opt/pkg/docs\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &infodirs_inodes,
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        !root.join("opt/pkg/docs").exists(),
        "a real env.d-sourced INFOPATH directory is cleaned up even though it isn't named info"
    );
}

/// With defaults a locally-modified file is deleted anyway
/// (`unmerge-orphans` is default-on).
#[test]
fn real_unmerge_deletes_a_locally_modified_file_by_portage_default() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/mergepkg/mergepkg-1.0.ebuild");

    let merge_status = crate::ebuild_merge::run_merge(
        &ebuild,
        &root,
        &portage_tmpdir,
        &crate::ebuild_merge::MergeOptions::default(),
        None,
    )
    .expect("run_merge succeeds");
    assert_eq!(merge_status, 0);

    std::fs::write(
        root.join("usr/share/mergepkg/hello.txt"),
        b"hand-modified content",
    )
    .unwrap();

    let unmerge_status = run_unmerge(&ebuild, &root, &portage_tmpdir, &UnmergeOptions::default())
        .expect("run_unmerge succeeds");
    assert_eq!(unmerge_status, 0);

    assert!(
        !root.join("usr/share/mergepkg/hello.txt").exists(),
        "unmerge-orphans is on by real default, so the modified file is deleted anyway"
    );
}

#[test]
fn real_unmerge_removes_a_previously_real_merged_package() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/mergepkg/mergepkg-1.0.ebuild");

    let merge_status = crate::ebuild_merge::run_merge(
        &ebuild,
        &root,
        &portage_tmpdir,
        &crate::ebuild_merge::MergeOptions::default(),
        None,
    )
    .expect("run_merge succeeds");
    assert_eq!(merge_status, 0);
    assert!(root.join("usr/share/mergepkg/hello.txt").is_file());
    let vdb_dir = root.join("var/db/pkg/dev-libs/mergepkg-1.0");
    assert!(vdb_dir.is_dir());

    let unmerge_status = run_unmerge(&ebuild, &root, &portage_tmpdir, &UnmergeOptions::default())
        .expect("run_unmerge succeeds");
    assert_eq!(unmerge_status, 0);

    assert!(!root.join("usr/share/mergepkg/hello.txt").exists());
    assert!(!root.join("usr/share/mergepkg/hello-link.txt").exists());
    assert!(!root.join("usr/share/mergepkg").exists());
    assert!(!vdb_dir.exists());
    assert!(!root.join("var/db/pkg/dev-libs").exists());
}

#[test]
fn real_unmerge_drops_a_stale_conf_mem_entry_but_keeps_an_unrelated_one() {
    // End to end: the config-memory read, stale collection, and
    // rewrite connect through `run_unmerge`.
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/mergepkg/mergepkg-1.0.ebuild");

    let merge_status = crate::ebuild_merge::run_merge(
        &ebuild,
        &root,
        &portage_tmpdir,
        &crate::ebuild_merge::MergeOptions::default(),
        None,
    )
    .expect("run_merge succeeds");
    assert_eq!(merge_status, 0);

    // One entry for a path about to be removed, one for an untouched path.
    let mut cfgfiledict = BTreeMap::new();
    cfgfiledict.insert(
        "/usr/share/mergepkg/hello.txt".to_string(),
        "deadbeef".to_string(),
    );
    cfgfiledict.insert("/etc/unrelated.conf".to_string(), "cafebabe".to_string());
    crate::ebuild_merge::write_cfgfiledict(&root, &cfgfiledict).unwrap();

    let unmerge_status = run_unmerge(&ebuild, &root, &portage_tmpdir, &UnmergeOptions::default())
        .expect("run_unmerge succeeds");
    assert_eq!(unmerge_status, 0);

    let after = crate::ebuild_merge::read_cfgfiledict(&root);
    assert_eq!(
        after.get("/etc/unrelated.conf"),
        Some(&"cafebabe".to_string()),
        "an unrelated entry must survive untouched"
    );
    assert!(
        !after.contains_key("/usr/share/mergepkg/hello.txt"),
        "the removed package's own now-stale entry must be dropped"
    );
}

#[test]
fn real_in_place_upgrade_via_ebuild_merge_replaces_the_old_slot_mate() {
    // End-to-end in-place upgrade: merging 2.0 removes 1.0 but keeps
    // the shared file; unmerging 2.0 removes it.
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild_v1 = repo_root.join("dev-libs/othersinslotpkg/othersinslotpkg-1.0.ebuild");
    let ebuild_v2 = repo_root.join("dev-libs/othersinslotpkg/othersinslotpkg-2.0.ebuild");

    for ebuild in [&ebuild_v1, &ebuild_v2] {
        let merge_status = crate::ebuild_merge::run_merge(
            ebuild,
            &root,
            &portage_tmpdir,
            &crate::ebuild_merge::MergeOptions::default(),
            None,
        )
        .expect("run_merge succeeds");
        assert_eq!(merge_status, 0);
    }
    let vdb_v1 = root.join("var/db/pkg/dev-libs/othersinslotpkg-1.0");
    let vdb_v2 = root.join("var/db/pkg/dev-libs/othersinslotpkg-2.0");

    assert!(
        root.join("usr/share/othersinslotpkg/shared.txt").is_file(),
        "2.0 owns shared.txt -- replacing 1.0 must not delete it"
    );
    assert!(
        !root
            .join("usr/share/othersinslotpkg/only-in-v1.txt")
            .exists(),
        "only-in-v1.txt has no other owner -- the replace unmerges it"
    );
    assert!(
        root.join("usr/share/othersinslotpkg/only-in-v2.txt")
            .is_file()
    );
    assert!(
        !vdb_v1.exists(),
        "1.0's vdb entry is dropped by the replace"
    );
    assert!(vdb_v2.is_dir());

    let unmerge_v2_status = run_unmerge(
        &ebuild_v2,
        &root,
        &portage_tmpdir,
        &UnmergeOptions::default(),
    )
    .expect("run_unmerge succeeds");
    assert_eq!(unmerge_v2_status, 0);
    assert!(!root.join("usr/share/othersinslotpkg/shared.txt").exists());
    assert!(!vdb_v2.exists());
}

#[test]
fn an_obj_whose_md5_changed_but_mtime_restored_survives_without_unmerge_orphans() {
    // Portage 3.0.82.2, S0 cells M1/M2 (not from portuale output): the
    // content edited with its mtime put back differs only in md5, so
    // Portage keeps it (`--- !md5`).
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("etc/t355")).unwrap();
    let live = root.join("etc/t355/mod.conf");
    std::fs::write(&live, b"v1").unwrap();
    let mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&live).unwrap()).unwrap();
    let md5_v1 = ebuild_merge::md5_hex(&live).unwrap();
    std::fs::write(&live, b"admin edit").unwrap();
    set_file_mtime(&live, mtime).unwrap();

    let contents = format!("obj /etc/t355/mod.conf {md5_v1} {mtime}\n");
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        live.is_file(),
        "an md5-only drift must survive without unmerge-orphans"
    );
}

#[test]
fn an_obj_replaced_by_a_directory_is_skipped_not_fatal() {
    // Portage 3.0.82.2, S0 cell T1b (`--- !obj`, rc 0): the recorded
    // mtime matches, so the `!obj` guard skips instead of aborting the
    // whole unmerge with EISDIR.
    let tmp = tempdir();
    let root = tmp.join("root");
    let dir = root.join("usr/share/t355/o");
    std::fs::create_dir_all(&dir).unwrap();
    let mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&dir).unwrap()).unwrap();
    std::fs::write(dir.join("f"), b"admin file").unwrap();
    set_file_mtime(&dir, mtime).unwrap();

    let contents = format!("obj /usr/share/t355/o abc123 {mtime}\n");
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("a type-changed obj must skip, not fail");

    assert!(
        dir.join("f").is_file(),
        "the replacement directory must survive"
    );
}

#[test]
fn a_sym_replaced_by_a_regular_file_is_kept_without_unmerge_orphans() {
    // Portage 3.0.82.2, S0 cell T2 (`--- !sym`, kept): the recorded
    // mtime restored, unmerged with `-unmerge-orphans`.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/t355")).unwrap();
    std::fs::write(root.join("usr/share/t355/keep"), b"keep").unwrap();
    std::os::unix::fs::symlink("keep", root.join("usr/share/t355/s")).unwrap();
    let link = root.join("usr/share/t355/s");
    let mtime = ebuild_merge::mtime_secs(&std::fs::symlink_metadata(&link).unwrap()).unwrap();
    std::fs::remove_file(&link).unwrap();
    std::fs::write(&link, b"admin file").unwrap();
    set_file_mtime(&link, mtime).unwrap();
    let keep_mtime =
        ebuild_merge::mtime_secs(&std::fs::metadata(root.join("usr/share/t355/keep")).unwrap())
            .unwrap();
    let keep_md5 = ebuild_merge::md5_hex(&root.join("usr/share/t355/keep")).unwrap();

    let contents = format!(
        "obj /usr/share/t355/keep {keep_md5} {keep_mtime}\n\
             sym /usr/share/t355/s -> keep {mtime}\n"
    );
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        link.is_file() && !link.symlink_metadata().unwrap().file_type().is_symlink(),
        "a sym replaced by a file must survive without unmerge-orphans"
    );
    assert!(
        !root.join("usr/share/t355/keep").exists(),
        "the untouched entry still unmerges normally"
    );
}

#[test]
fn a_sym_replaced_by_a_regular_file_is_unlinked_by_the_orphan_arm() {
    // Default FEATURES: the live regular file is a non-directory that
    // is not protected, so the orphan arm takes it whatever the
    // recorded kind (S0 cell T2's default-FEATURES shape).
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/t355")).unwrap();
    std::fs::write(root.join("usr/share/t355/keep"), b"keep").unwrap();
    std::os::unix::fs::symlink("keep", root.join("usr/share/t355/s")).unwrap();
    let link = root.join("usr/share/t355/s");
    let mtime = ebuild_merge::mtime_secs(&std::fs::symlink_metadata(&link).unwrap()).unwrap();
    std::fs::remove_file(&link).unwrap();
    std::fs::write(&link, b"admin file").unwrap();
    set_file_mtime(&link, mtime).unwrap();

    let contents = format!("sym /usr/share/t355/s -> keep {mtime}\n");
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: true,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        link.symlink_metadata().is_err(),
        "the orphan arm unlinks any non-directory under default FEATURES"
    );
}

#[test]
fn a_dir_replaced_by_a_regular_file_follows_the_orphan_arm() {
    // Portage 3.0.82.2, S0 cells T3a/T3b: default FEATURES unlinks the
    // file through the orphan arm; `-unmerge-orphans` keeps it (`--- !dir`).
    for unmerge_orphans in [true, false] {
        let tmp = tempdir();
        let root = tmp.join("root");
        let dir = root.join("usr/share/t355/dd");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::remove_dir(&dir).unwrap();
        std::fs::write(&dir, b"admin file").unwrap();

        let contents = "dir /usr/share/t355/dd\n";
        remove_contents(RemoveContentsArgs {
            root: &root,
            category: "app-misc",
            others_in_slot: &[],
            claimed: &HashMap::new(),
            replacing: &[],
            pf: "",
            uninstall_ignore: "",
            config_protect: "/etc",
            config_protect_mask: "",
            unmerge_orphans,
            infodirs_inodes: &BTreeSet::new(),
            cfgfiledict: &BTreeMap::new(),
            stale_confmem: &mut Vec::new(),
            preserved_paths: &BTreeSet::new(),
            contents_text: contents,
            listing: &mut ebuild_merge::MergeListing::new(false),
        })
        .expect("a type-changed dir must never abort the unmerge");

        assert_eq!(
            dir.symlink_metadata().is_err(),
            unmerge_orphans,
            "unmerge_orphans={unmerge_orphans}: the file goes exactly then"
        );
    }
}

#[test]
fn a_fifo_is_unlinked_under_unmerge_orphans_and_kept_without_them() {
    // Portage 3.0.82.2, S0 cells F1a/F1b: default FEATURES unlinks the
    // fifo (`<<< fif`); `-unmerge-orphans` keeps it (`--- fif`).
    for unmerge_orphans in [true, false] {
        let tmp = tempdir();
        let root = tmp.join("root");
        std::fs::create_dir_all(root.join("usr/share/t355")).unwrap();
        let fifo = root.join("usr/share/t355/p");
        let status = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs unprivileged");
        assert!(status.success());

        let contents = "fif /usr/share/t355/p\n";
        remove_contents(RemoveContentsArgs {
            root: &root,
            category: "app-misc",
            others_in_slot: &[],
            claimed: &HashMap::new(),
            replacing: &[],
            pf: "",
            uninstall_ignore: "",
            config_protect: "/etc",
            config_protect_mask: "",
            unmerge_orphans,
            infodirs_inodes: &BTreeSet::new(),
            cfgfiledict: &BTreeMap::new(),
            stale_confmem: &mut Vec::new(),
            preserved_paths: &BTreeSet::new(),
            contents_text: contents,
            listing: &mut ebuild_merge::MergeListing::new(false),
        })
        .expect("remove_contents succeeds");

        assert_eq!(
            fifo.symlink_metadata().is_err(),
            unmerge_orphans,
            "unmerge_orphans={unmerge_orphans}: the fifo goes exactly then"
        );
    }
}

#[test]
fn a_dev_entry_is_always_kept() {
    // Portage keeps `dev` nodes under both FEATURES modes (`---`); a
    // live node would go through the orphan arm under default
    // FEATURES (the F2 source verdict), so a live directory proves
    // the `dev` arm itself keeps in both modes (creating a real node
    // needs privileges).
    for unmerge_orphans in [true, false] {
        let tmp = tempdir();
        let root = tmp.join("root");
        let live = root.join("dev/node");
        std::fs::create_dir_all(&live).unwrap();

        let contents = "dev /dev/node\n";
        remove_contents(RemoveContentsArgs {
            root: &root,
            category: "app-misc",
            others_in_slot: &[],
            claimed: &HashMap::new(),
            replacing: &[],
            pf: "",
            uninstall_ignore: "",
            config_protect: "/etc",
            config_protect_mask: "",
            unmerge_orphans,
            infodirs_inodes: &BTreeSet::new(),
            cfgfiledict: &BTreeMap::new(),
            stale_confmem: &mut Vec::new(),
            preserved_paths: &BTreeSet::new(),
            contents_text: contents,
            listing: &mut ebuild_merge::MergeListing::new(false),
        })
        .expect("remove_contents succeeds");

        assert!(
            live.is_dir(),
            "unmerge_orphans={unmerge_orphans}: a dev entry is always kept"
        );
    }
}

#[test]
fn merged_usr_dir_entries_survive_a_standalone_unmerge() {
    // Portage 3.0.82.2, S0 cell C1a (not from portuale output): on a
    // merged-usr ROOT, `emerge -C` of a package recording `dir /bin`
    // must leave `/bin` and `/lib64` in place. Failing-first from S4:
    // green at every commit.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::create_dir_all(root.join("usr/lib64")).unwrap();
    std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
    std::os::unix::fs::symlink("usr/lib64", root.join("lib64")).unwrap();
    std::fs::write(root.join("usr/bin/u1"), b"untracked").unwrap();
    std::fs::write(root.join("usr/lib64/u2"), b"untracked").unwrap();
    let live = root.join("bin/t355");
    std::fs::write(&live, b"a").unwrap();
    let mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&live).unwrap()).unwrap();
    let md5 = ebuild_merge::md5_hex(&live).unwrap();

    let vdb = root.join("var/db/pkg/app-misc/t355-c1a-1");
    std::fs::create_dir_all(&vdb).unwrap();
    std::fs::write(
        vdb.join("CONTENTS"),
        format!("dir /bin\nobj /bin/t355 {md5} {mtime}\n"),
    )
    .unwrap();
    // A second package records `dir /bin` too, so the R4b owners
    // search keeps the symlink (the C1a shape: Portage 3.0.82.2 keeps
    // `/bin` with `--- !empty`, then the preserved notice).
    let vdb_b = root.join("var/db/pkg/app-misc/t355-c1b-1");
    std::fs::create_dir_all(&vdb_b).unwrap();
    std::fs::write(vdb_b.join("CONTENTS"), "dir /bin\nobj /bin/oth abc 1\n").unwrap();
    std::fs::write(root.join("usr/bin/oth"), b"other package").unwrap();

    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    crate::ebuild_merge::unmerge_one_installed(crate::ebuild_merge::UnmergeOneInstalledArgs {
        root: &root,
        category: "app-misc",
        package: "t355-c1a",
        pf: "t355-c1a-1",
        also_keep: &[],
        scratch_dir: &tmp.join("scratch"),
        portage_tmpdir: &portage_tmpdir,
        options: &crate::ebuild_merge::MergeOptions::default(),
        backup: None,
        is_replacement: false,
        replaced_by_version: None,
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
        deferred_delete: None,
    })
    .expect("unmerge_one_installed succeeds");

    assert!(
        !root.join("bin/t355").exists(),
        "the package's own file is removed"
    );
    assert!(
        root.join("bin/oth").is_file(),
        "the other package's file survives"
    );
    assert!(
        root.join("bin")
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink()),
        "/bin must survive"
    );
    assert!(
        root.join("lib64")
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink()),
        "/lib64 must survive"
    );
    assert!(root.join("usr/bin/u1").is_file());
    assert!(root.join("usr/lib64/u2").is_file());
}

#[test]
fn unmerge_one_installed_honours_a_disabled_orphan_arm() {
    // Portage 3.0.82.2, S0 cell B1b: with `FEATURES=-unmerge-orphans`
    // an md5-only drift and an mtime drift both survive `emerge -C`,
    // while an untouched file still goes.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/t355")).unwrap();
    let keep = root.join("usr/share/t355/keep");
    let dropmod = root.join("usr/share/t355/dropmod");
    let droptouch = root.join("usr/share/t355/droptouch");
    std::fs::write(&keep, b"keep").unwrap();
    std::fs::write(&dropmod, b"v1").unwrap();
    std::fs::write(&droptouch, b"touch").unwrap();
    let keep_stat = || {
        let mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&keep).unwrap()).unwrap();
        (mtime, ebuild_merge::md5_hex(&keep).unwrap())
    };
    let (keep_mtime, keep_md5) = keep_stat();
    let dropmod_mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&dropmod).unwrap()).unwrap();
    let dropmod_md5 = ebuild_merge::md5_hex(&dropmod).unwrap();
    let droptouch_mtime =
        ebuild_merge::mtime_secs(&std::fs::metadata(&droptouch).unwrap()).unwrap();
    let droptouch_md5 = ebuild_merge::md5_hex(&droptouch).unwrap();
    // dropmod: content edited, mtime restored (md5-only drift).
    std::fs::write(&dropmod, b"admin edit").unwrap();
    set_file_mtime(&dropmod, dropmod_mtime).unwrap();
    // droptouch: mtime moved.
    set_file_mtime(&droptouch, droptouch_mtime + 100).unwrap();

    let vdb = root.join("var/db/pkg/app-misc/t355-drop-1");
    std::fs::create_dir_all(&vdb).unwrap();
    std::fs::write(
        vdb.join("CONTENTS"),
        format!(
            "dir /usr/share\n\
                 dir /usr/share/t355\n\
                 obj /usr/share/t355/keep {keep_md5} {keep_mtime}\n\
                 obj /usr/share/t355/dropmod {dropmod_md5} {dropmod_mtime}\n\
                 obj /usr/share/t355/droptouch {droptouch_md5} {droptouch_mtime}\n"
        ),
    )
    .unwrap();

    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    let options = crate::ebuild_merge::MergeOptions {
        unmerge_orphans: false,
        ..crate::ebuild_merge::MergeOptions::default()
    };
    crate::ebuild_merge::unmerge_one_installed(crate::ebuild_merge::UnmergeOneInstalledArgs {
        root: &root,
        category: "app-misc",
        package: "t355-drop",
        pf: "t355-drop-1",
        also_keep: &[],
        scratch_dir: &tmp.join("scratch"),
        portage_tmpdir: &portage_tmpdir,
        options: &options,
        backup: None,
        is_replacement: false,
        replaced_by_version: None,
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
        deferred_delete: None,
    })
    .expect("unmerge_one_installed succeeds");

    assert!(
        !keep.exists(),
        "an untouched file still unmerges without the orphan arm"
    );
    assert!(
        dropmod.is_file(),
        "an md5-only drift survives without the orphan arm"
    );
    assert!(
        droptouch.is_file(),
        "an mtime drift survives without the orphan arm"
    );
}

#[test]
fn unmerge_of_a_never_installed_package_fails_clearly() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&portage_tmpdir).unwrap();

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/repo");
    let ebuild = repo_root.join("dev-libs/mergepkg/mergepkg-1.0.ebuild");

    let result = run_unmerge(&ebuild, &root, &portage_tmpdir, &UnmergeOptions::default());
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("not installed"));
}

#[test]
fn unmerge_pkgfiles_tolerates_missing_contents_on_any_unmerge() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/seed")).unwrap();
    std::fs::write(root.join("usr/share/seed/orphan.txt"), b"orphan").unwrap();
    // A resolve-fixture seed: an entry directory with no `CONTENTS`.
    let vdb = root.join("var/db/pkg/dev-libs/seedpkg-1.0");
    std::fs::create_dir_all(&vdb).unwrap();
    std::fs::write(vdb.join("SLOT"), "0\n").unwrap();
    let options = UnmergeOptions::default();
    let preserved = BTreeMap::new();
    let needed = [];
    let args = |is_replacement| UnmergePkgfilesArgs {
        root: &root,
        category: "dev-libs",
        pn: "seedpkg",
        pf: "seedpkg-1.0",
        also_keep: &[],
        options: &options,
        is_replacement,
        replacement_preserved: &preserved,
        replacement_needed: &needed,
    };
    unmerge_pkgfiles(args(true)).expect("a replacement unmerge without CONTENTS succeeds");
    assert!(
        root.join("usr/share/seed/orphan.txt").is_file(),
        "with no file list nothing is deleted"
    );
    // Standalone `emerge -C` walks an empty list too, like Portage's
    // `getcontents()` returning `{}` on `ENOENT`.
    unmerge_pkgfiles(args(false)).expect("a standalone unmerge without CONTENTS succeeds");
    assert!(root.join("usr/share/seed/orphan.txt").is_file());
}

#[test]
fn unmerge_pkgfiles_carries_on_past_a_non_utf8_contents_byte() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/cafe")).unwrap();
    std::fs::write(root.join("usr/share/cafe/f"), b"kept").unwrap();
    let vdb = root.join("var/db/pkg/dev-libs/cafepkg-1.0");
    std::fs::create_dir_all(&vdb).unwrap();
    std::fs::write(vdb.join("SLOT"), "0\n").unwrap();
    std::fs::write(
        vdb.join("CONTENTS"),
        b"dir /usr\ndir /usr/share\ndir /usr/share/cafe\nobj /usr/share/cafe/f d41d8cd98f00b204e9800998ecf8427e 0\ndir /usr/share/caf\xe9\n",
    )
    .unwrap();
    let options = UnmergeOptions::default();
    unmerge_pkgfiles(UnmergePkgfilesArgs {
        root: &root,
        category: "dev-libs",
        pn: "cafepkg",
        pf: "cafepkg-1.0",
        also_keep: &[],
        options: &options,
        is_replacement: false,
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
    })
    .expect("a non-UTF-8 CONTENTS byte does not block the unmerge");
    assert!(!root.join("usr/share/cafe/f").exists());
}

#[test]
fn shlex_split_follows_shell_quoting() {
    assert_eq!(shlex_split(""), Vec::<String>::new());
    assert_eq!(
        shlex_split("/lib/modules/* /a/b"),
        vec!["/lib/modules/*", "/a/b"]
    );
    assert_eq!(shlex_split("\"/x/*\" '/y/*'"), vec!["/x/*", "/y/*"]);
    assert_eq!(shlex_split("a\"b c\"d"), vec!["ab cd"]);
    assert_eq!(shlex_split("/x/\\ foo"), vec!["/x/ foo"]);
}

#[test]
fn uninstall_ignore_with_packdebug_appends_exactly_under_packdebug() {
    // Portage 3.0.82.2, vartree.py:2926-2931 (S0 cell U2 is source-only:
    // portuale never writes the tarball, so only the fold is pinned).
    assert_eq!(
        uninstall_ignore_with_packdebug("/lib/modules/*", "packdebug"),
        "/lib/modules/* /usr/lib/debug/.tarball/*"
    );
    assert_eq!(
        uninstall_ignore_with_packdebug("/lib/modules/*", "buildpkg"),
        "/lib/modules/*"
    );
    // Re-resolving is idempotent, never stacking the pattern.
    assert_eq!(
        uninstall_ignore_with_packdebug("/lib/modules/* /usr/lib/debug/.tarball/*", "packdebug"),
        "/lib/modules/* /usr/lib/debug/.tarball/*"
    );
    // Leaving `packdebug` drops a stale copy again.
    assert_eq!(
        uninstall_ignore_with_packdebug("/lib/modules/* /usr/lib/debug/.tarball/*", "buildpkg"),
        "/lib/modules/*"
    );
}

#[test]
fn the_preserved_notice_wraps_like_portage_textwrap_at_72() {
    // Portage 3.0.82.2, S0 cell C1a-pg (`textwrap.wrap(msg, 72)`): the
    // trailing preserved-symlink notice wraps to exactly these lines.
    assert_eq!(
        crate::emerge_build::wrap_words(
            "One or more symlinks to directories have been preserved in order to \
                 ensure that files installed via these symlinks remain accessible. \
                 This indicates that the mentioned symlink(s) may be obsolete remnants \
                 of an old install, and it may be appropriate to replace a given symlink \
                 with the directory that it points to.",
            72
        ),
        vec![
            "One or more symlinks to directories have been preserved in order to",
            "ensure that files installed via these symlinks remain accessible. This",
            "indicates that the mentioned symlink(s) may be obsolete remnants of an",
            "old install, and it may be appropriate to replace a given symlink with",
            "the directory that it points to.",
        ]
    );
}

#[test]
fn contents_owns_or_under_counts_a_record_under_the_symlink() {
    // Portage's `getcontents` materialises implicit parent dirs, so a
    // file installed through a directory symlink owns the symlink.
    let text = "obj /usr/share/t355/link/b.txt abc 1\nsym /other -> x 1\n";
    assert!(contents_owns_or_under(text, "/usr/share/t355/link"));
    assert!(contents_owns_or_under(text, "/usr/share/t355/link/b.txt"));
    assert!(!contents_owns_or_under(text, "/usr/share/t355/link2"));
    // The prefix form owns every ancestor of a recorded path too
    // (Portage's implicit parent dirs).
    assert!(contents_owns_or_under(text, "/usr/share/t355"));
    assert!(!contents_owns_or_under(text, "/other/sibling"));
}

#[test]
fn remove_contents_skips_uninstall_ignore_paths() {
    // Portage 3.0.82.2, S0 cell U1a (not from portuale output): the
    // literal `UNINSTALL_IGNORE="/usr/share/t355/ign/*"` drops the
    // make.globals default, so `ign/x` is kept (`--- cfgpro`) while
    // `m.ko` goes.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/t355/ign")).unwrap();
    std::fs::create_dir_all(root.join("lib/modules/t355")).unwrap();
    std::fs::write(root.join("usr/share/t355/ign/x"), b"x").unwrap();
    std::fs::write(root.join("lib/modules/t355/m.ko"), b"mod").unwrap();
    let x_stat = || {
        let live = root.join("usr/share/t355/ign/x");
        (
            ebuild_merge::mtime_secs(&std::fs::metadata(&live).unwrap()).unwrap(),
            ebuild_merge::md5_hex(&live).unwrap(),
        )
    };
    let m_stat = || {
        let live = root.join("lib/modules/t355/m.ko");
        (
            ebuild_merge::mtime_secs(&std::fs::metadata(&live).unwrap()).unwrap(),
            ebuild_merge::md5_hex(&live).unwrap(),
        )
    };
    let (x_mtime, x_md5) = x_stat();
    let (m_mtime, m_md5) = m_stat();
    let contents = format!(
        "obj /usr/share/t355/ign/x {x_md5} {x_mtime}\n\
             obj /lib/modules/t355/m.ko {m_md5} {m_mtime}\n"
    );
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        pf: "",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        uninstall_ignore: "/usr/share/t355/ign/*",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        root.join("usr/share/t355/ign/x").is_file(),
        "an ignored path must survive unmerge"
    );
    assert!(
        !root.join("lib/modules/t355/m.ko").exists(),
        "the dropped default no longer protects m.ko"
    );
}

#[test]
fn remove_contents_never_removes_live_libdir_symlinks() {
    // Portage 3.0.82.2, S0 cell L1 (not from portuale output): live
    // symlinks `/lib` and `/usr/lib` are kept (`--- cfgpro`), exactly
    // these two (plus `/usr/local/lib`); a recorded `/lib64` symlink
    // is not on the list and still goes.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr")).unwrap();
    std::os::unix::fs::symlink("lib64", root.join("lib")).unwrap();
    std::os::unix::fs::symlink("lib64", root.join("usr/lib")).unwrap();
    std::os::unix::fs::symlink("lib64", root.join("lib64")).unwrap();
    let contents = "sym /lib -> lib64 1\nsym /usr/lib -> lib64 1\nsym /lib64 -> lib64 1\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        pf: "",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: true,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    for guarded in ["lib", "usr/lib"] {
        assert!(
            root.join(guarded)
                .symlink_metadata()
                .is_ok_and(|m| m.file_type().is_symlink()),
            "{guarded} must survive"
        );
    }
    assert!(
        root.join("lib64").symlink_metadata().is_err(),
        "a recorded symlink outside the R2 list still goes"
    );
}

#[test]
fn remove_contents_unlinks_a_dir_entry_that_is_a_live_symlink_to_an_empty_dir() {
    // Portage 3.0.82.2, S0 cell D1 (not from portuale output): a `dir`
    // entry that is a live symlink takes the sym branch (`<<< dir`).
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("opt/t355/other")).unwrap();
    std::os::unix::fs::symlink("other", root.join("opt/t355/d")).unwrap();
    let contents = "dir /opt/t355/d\n";
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        pf: "",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        root.join("opt/t355/d").symlink_metadata().is_err(),
        "the symlink a dir entry points at must go (S0 D1)"
    );
    assert!(root.join("opt/t355/other").is_dir());
}

#[test]
fn remove_contents_unlinks_a_symlink_whose_children_are_all_owned() {
    // Portage 3.0.82.2, S0 cell E3 (not from portuale output): every
    // child is an owned regular file, so the link goes with no elog.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/t355/a-real")).unwrap();
    std::fs::write(root.join("usr/share/t355/a-real/f"), b"f").unwrap();
    std::os::unix::fs::symlink("a-real", root.join("usr/share/t355/z-link")).unwrap();
    let live_f = root.join("usr/share/t355/a-real/f");
    let f_mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&live_f).unwrap()).unwrap();
    let f_md5 = ebuild_merge::md5_hex(&live_f).unwrap();
    let link = root.join("usr/share/t355/z-link");
    let link_mtime = ebuild_merge::mtime_secs(&std::fs::symlink_metadata(&link).unwrap()).unwrap();
    let contents = format!(
        "dir /usr/share/t355/a-real\n\
             obj /usr/share/t355/a-real/f {f_md5} {f_mtime}\n\
             sym /usr/share/t355/z-link -> a-real {link_mtime}\n"
    );
    let elog = remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        pf: "",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(link.symlink_metadata().is_err());
    assert!(!live_f.exists());
    assert!(
        elog.is_empty(),
        "all-owned links go silently (S0 E3): {elog:?}"
    );
}

#[test]
fn remove_contents_protects_a_symlink_with_an_unowned_child_and_unlinks_it_when_nobody_owns_it() {
    // Portage 3.0.82.2, S0 cell E2 (not from portuale output): `--- !empty`
    // plus the search elog, then `<<< sym` when the owners search finds
    // nobody.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/t355/real")).unwrap();
    std::fs::write(root.join("usr/share/t355/real/u.txt"), b"admin").unwrap();
    std::os::unix::fs::symlink("real", root.join("usr/share/t355/link")).unwrap();
    let link = root.join("usr/share/t355/link");
    let link_mtime = ebuild_merge::mtime_secs(&std::fs::symlink_metadata(&link).unwrap()).unwrap();
    let contents =
        format!("dir /usr/share/t355/real\nsym /usr/share/t355/link -> real {link_mtime}\n");
    let elog = remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        pf: "t355-ea-1",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(link.symlink_metadata().is_err());
    assert!(root.join("usr/share/t355/real/u.txt").is_file());
    let text = elog.join("\n");
    assert!(text.contains("Directory symlink(s) may need protection:"));
    assert!(text.contains("Searching all installed packages"));
    assert!(text.contains("safe to remove. Removing them now"));
    assert!(!text.contains("One or more symlinks"));
}

#[test]
fn remove_contents_keeps_a_protected_symlink_another_package_owns() {
    // Portage 3.0.82.2, S0 cells C1a (keep half) and E2 (search
    // wording), not from portuale output: E1-as-designed never reaches
    // R4 (the merge backs the symlink aside), so this pins the
    // redesigned probe — a second package recording the same symlink
    // path. The link stays with the trailing preserved notice and no
    // "safe to remove".
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/t355/real")).unwrap();
    std::fs::write(root.join("usr/share/t355/real/u.txt"), b"admin").unwrap();
    std::os::unix::fs::symlink("real", root.join("usr/share/t355/link")).unwrap();
    let link = root.join("usr/share/t355/link");
    let link_mtime = ebuild_merge::mtime_secs(&std::fs::symlink_metadata(&link).unwrap()).unwrap();
    let contents =
        format!("dir /usr/share/t355/real\nsym /usr/share/t355/link -> real {link_mtime}\n");
    let other_vdb = root.join("var/db/pkg/app-misc/t355-eb2-1");
    std::fs::create_dir_all(&other_vdb).unwrap();
    std::fs::write(other_vdb.join("CONTENTS"), &contents).unwrap();
    let claimed = HashMap::from([("/usr/share/t355/link".to_string(), false)]);
    let elog = remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        pf: "t355-ea-1",
        others_in_slot: &[],
        claimed: &claimed,
        replacing: &[],
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(
        link.symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink()),
        "another owner keeps the link"
    );
    let text = elog.join("\n");
    assert!(text.contains("Directory symlink(s) may need protection:"));
    assert!(!text.contains("safe to remove"));
    assert!(text.contains("One or more symlinks to directories have been preserved"));
}

#[test]
fn remove_contents_skips_the_owners_search_when_a_same_slot_instance_owns_the_link() {
    // The R4b early return, in the bug-#326685 shape: another same-slot
    // instance records the path as a literal `dir`, so the symlink is
    // orphaned into `protected_symlinks` before the `is_owned` skip;
    // R4b then skips the search elog, while the trailing preserved
    // notice still fires.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("keep/target")).unwrap();
    std::fs::write(root.join("keep/target/other.txt"), b"other").unwrap();
    std::os::unix::fs::symlink(root.join("keep/target"), root.join("keep/link")).unwrap();
    let link = root.join("keep/link");
    let link_mtime = ebuild_merge::mtime_secs(&std::fs::symlink_metadata(&link).unwrap()).unwrap();
    let other_vdb = root.join("var/db/pkg/dev-libs/orphanpkg-2.0");
    std::fs::create_dir_all(&other_vdb).unwrap();
    std::fs::write(other_vdb.join("CONTENTS"), "dir /keep/link\n").unwrap();
    let contents = format!("sym /keep/link -> whatever {link_mtime}\n");
    let elog = remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        pf: "seedpkg-1.0",
        others_in_slot: &["orphanpkg-2.0".to_string()],
        claimed: &HashMap::new(),
        replacing: &[],
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(link.symlink_metadata().is_ok());
    let text = elog.join("\n");
    assert!(
        !text.contains("may need protection"),
        "the early return skips the search: {text:?}"
    );
    assert!(text.contains("One or more symlinks to directories have been preserved"));
}

#[test]
fn replace_keeps_a_file_recorded_under_a_second_symlinked_path() {
    // (Portage 3.0.82.2, S0 cell V1): the replacer
    // records the file under `/alias/f`, the replaced instance
    // under `/usr/share/t381/f`, both spellings live-resolving to
    // one directory. Portage prints `--- replaced obj` and keeps
    // the file; the exact-only check lets the orphan arm delete it.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/t381")).unwrap();
    std::fs::write(root.join("usr/share/t381/f"), b"alias 2").unwrap();
    std::os::unix::fs::symlink("usr/share/t381", root.join("alias")).unwrap();
    let live = root.join("usr/share/t381/f");
    let mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&live).unwrap()).unwrap();
    let md5 = ebuild_merge::md5_hex(&live).unwrap();
    let old = format!("dir /usr/share/t381\nobj /usr/share/t381/f {md5} {mtime}\n");
    let new_vdb = root.join("var/db/pkg/app-misc/t381-rep-2");
    std::fs::create_dir_all(&new_vdb).unwrap();
    std::fs::write(
        new_vdb.join("CONTENTS"),
        format!("dir /alias\nobj /alias/f {md5} {mtime}\n"),
    )
    .unwrap();
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        pf: "t381-rep-1",
        others_in_slot: &["t381-rep-2".to_string()],
        claimed: &HashMap::new(),
        replacing: &["t381-rep-2".to_string()],
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: true,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &old,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");
    assert!(
        live.is_file(),
        "the replacer's file must survive under either spelling"
    );
}

#[test]
fn replace_keeps_a_file_when_the_old_record_uses_the_alias_spelling() {
    // (Portage 3.0.82.2, S0 cell V2): the mirror of the
    // previous test — the replaced instance records `/alias/f`, the
    // replacer `/usr/share/t381/f`. Same `--- replaced obj` on Portage.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/share/t381")).unwrap();
    std::fs::write(root.join("usr/share/t381/f"), b"normal 2").unwrap();
    std::os::unix::fs::symlink("usr/share/t381", root.join("alias")).unwrap();
    let live = root.join("usr/share/t381/f");
    let mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&live).unwrap()).unwrap();
    let md5 = ebuild_merge::md5_hex(&live).unwrap();
    let old = format!("dir /alias\nobj /alias/f {md5} {mtime}\n");
    let new_vdb = root.join("var/db/pkg/app-misc/t381-rep-2");
    std::fs::create_dir_all(&new_vdb).unwrap();
    std::fs::write(
        new_vdb.join("CONTENTS"),
        format!("dir /usr/share/t381\nobj /usr/share/t381/f {md5} {mtime}\n"),
    )
    .unwrap();
    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        pf: "t381-rep-1",
        others_in_slot: &["t381-rep-2".to_string()],
        claimed: &HashMap::new(),
        replacing: &["t381-rep-2".to_string()],
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: true,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &old,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");
    assert!(
        live.is_file(),
        "the replacer's file must survive under either spelling"
    );
}

#[test]
fn contents_index_matches_a_child_through_a_live_symlink_by_inode() {
    // Portage's narrow `_match_contents` form: the child is addressed
    // through the live symlink, but the rebuilt path under the
    // same-inode recorded parent is recorded too.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("t/a-real")).unwrap();
    std::os::unix::fs::symlink("a-real", root.join("t/z-link")).unwrap();
    let text = "dir /t/a-real\nobj /t/a-real/f abc 1\nsym /t/z-link -> a-real 1\n";
    let index = ContentsIndex::new(&root, text);
    assert!(index.owns(&root, "/t/a-real/f"));
    assert!(index.owns(&root, "/t/z-link/f"));
    assert!(!index.owns(&root, "/t/z-link/u.txt"));
    assert!(!index.owns(&root, "/t/a-real/u.txt"));
}

#[test]
fn merged_usr_bin_is_removed_when_no_other_package_records_it() {
    // Portage 3.0.82.2, S0 cell C1b (not from portuale output): with no
    // other recorder Portage removes `/bin` (`<<< sym` after the search
    // elog). The S4 C1 test covers the keep half; this covers R4b's
    // remove half at merged-usr scale.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
    std::fs::write(root.join("usr/bin/u1"), b"untracked").unwrap();
    let live = root.join("bin/t355");
    std::fs::write(&live, b"a").unwrap();
    let mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&live).unwrap()).unwrap();
    let md5 = ebuild_merge::md5_hex(&live).unwrap();
    let contents = format!("dir /bin\nobj /bin/t355 {md5} {mtime}\n");
    let elog = remove_contents(RemoveContentsArgs {
        root: &root,
        category: "app-misc",
        pf: "t355-c1a-1",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(!root.join("bin").symlink_metadata().is_ok());
    assert!(root.join("usr/bin/u1").is_file());
    let text = elog.join("\n");
    assert!(text.contains("safe to remove. Removing them now"));
}

/// Hand-built merged-usr pair: A owns `sym link`, B records the same
/// symlink path; an untracked file makes R4 protect it and R4b keep it.
fn seed_dir_symlink_pair(root: &Path, with_owner_b: bool) {
    std::fs::create_dir_all(root.join("usr/share/t355/real")).unwrap();
    std::fs::write(root.join("usr/share/t355/real/u.txt"), b"admin").unwrap();
    std::os::unix::fs::symlink("real", root.join("usr/share/t355/link")).unwrap();
    let link_mtime = ebuild_merge::mtime_secs(
        &std::fs::symlink_metadata(root.join("usr/share/t355/link")).unwrap(),
    )
    .unwrap();
    let contents = format!(
        "dir /usr/share\n\
             dir /usr/share/t355\n\
             dir /usr/share/t355/real\n\
             sym /usr/share/t355/link -> real {link_mtime}\n"
    );
    let vdb_a = root.join("var/db/pkg/app-misc/t355-ea-1");
    std::fs::create_dir_all(&vdb_a).unwrap();
    std::fs::write(vdb_a.join("CONTENTS"), &contents).unwrap();
    if with_owner_b {
        let vdb_b = root.join("var/db/pkg/app-misc/t355-eb2-1");
        std::fs::create_dir_all(&vdb_b).unwrap();
        std::fs::write(vdb_b.join("CONTENTS"), &contents).unwrap();
    }
}

#[test]
fn unmerge_one_installed_keeps_a_dir_symlink_another_package_records() {
    // Portage 3.0.82.2, S0 cells C1a (keep half) and E2 (search
    // wording), not from portuale output: the E1 e2e through
    // `unmerge_one_installed`, with two installed packages.
    let tmp = tempdir();
    let root = tmp.join("root");
    seed_dir_symlink_pair(&root, true);
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    crate::ebuild_merge::unmerge_one_installed(crate::ebuild_merge::UnmergeOneInstalledArgs {
        root: &root,
        category: "app-misc",
        package: "t355-ea",
        pf: "t355-ea-1",
        also_keep: &[],
        scratch_dir: &tmp.join("scratch"),
        portage_tmpdir: &portage_tmpdir,
        options: &crate::ebuild_merge::MergeOptions::default(),
        backup: None,
        is_replacement: false,
        replaced_by_version: None,
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
        deferred_delete: None,
    })
    .expect("unmerge_one_installed succeeds");

    assert!(
        root.join("usr/share/t355/link")
            .symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink()),
        "another owner keeps the link (S0 C1a shape)"
    );
    assert!(root.join("usr/share/t355/real/u.txt").is_file());
    assert!(!root.join("var/db/pkg/app-misc/t355-ea-1").exists());
    assert!(root.join("var/db/pkg/app-misc/t355-eb2-1").is_dir());
}

#[test]
fn unmerge_one_installed_removes_a_dir_symlink_nobody_else_records() {
    // Portage 3.0.82.2, S0 cell E2 (not from portuale output): the E2
    // e2e through `unmerge_one_installed` — one package, untracked
    // child, nobody owns the link, so it goes.
    let tmp = tempdir();
    let root = tmp.join("root");
    seed_dir_symlink_pair(&root, false);
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    crate::ebuild_merge::unmerge_one_installed(crate::ebuild_merge::UnmergeOneInstalledArgs {
        root: &root,
        category: "app-misc",
        package: "t355-ea",
        pf: "t355-ea-1",
        also_keep: &[],
        scratch_dir: &tmp.join("scratch"),
        portage_tmpdir: &portage_tmpdir,
        options: &crate::ebuild_merge::MergeOptions::default(),
        backup: None,
        is_replacement: false,
        replaced_by_version: None,
        replacement_needed: &[],
        replacement_preserved: &BTreeMap::new(),
        deferred_delete: None,
    })
    .expect("unmerge_one_installed succeeds");

    assert!(root.join("usr/share/t355/link").symlink_metadata().is_err());
    assert!(root.join("usr/share/t355/real/u.txt").is_file());
}

#[test]
fn unmerge_one_installed_unlinks_a_dir_entry_replaced_by_a_symlink() {
    // Portage 3.0.82.2, S0 cell D1 (not from portuale output): the D1
    // e2e through `unmerge_one_installed` — the recorded dir is live a
    // symlink to an empty dir, so R3 unlinks it.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("opt/t355/other")).unwrap();
    std::os::unix::fs::symlink("other", root.join("opt/t355/d")).unwrap();
    let vdb = root.join("var/db/pkg/app-misc/t355-d1-1");
    std::fs::create_dir_all(&vdb).unwrap();
    std::fs::write(
        vdb.join("CONTENTS"),
        "dir /opt\ndir /opt/t355\ndir /opt/t355/d\n",
    )
    .unwrap();
    let portage_tmpdir = tmp.join("tmp");
    std::fs::create_dir_all(&portage_tmpdir).unwrap();
    crate::ebuild_merge::unmerge_one_installed(crate::ebuild_merge::UnmergeOneInstalledArgs {
        root: &root,
        category: "app-misc",
        package: "t355-d1",
        pf: "t355-d1-1",
        also_keep: &[],
        scratch_dir: &tmp.join("scratch"),
        portage_tmpdir: &portage_tmpdir,
        options: &crate::ebuild_merge::MergeOptions::default(),
        backup: None,
        is_replacement: false,
        replaced_by_version: None,
        replacement_preserved: &BTreeMap::new(),
        replacement_needed: &[],
        deferred_delete: None,
    })
    .expect("unmerge_one_installed succeeds");

    assert!(root.join("opt/t355/d").symlink_metadata().is_err());
    assert!(root.join("opt/t355/other").is_dir());
}

#[test]
fn remove_contents_drops_setid_bits_from_an_unlinked_files_other_hardlink() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    let live = root.join("usr/bin/s");
    std::fs::write(&live, b"x\n").unwrap();
    std::fs::set_permissions(&live, std::fs::Permissions::from_mode(0o4755)).unwrap();
    let outside = root.join("keep-hardlink");
    std::fs::hard_link(&live, &outside).unwrap();
    let mtime = ebuild_merge::mtime_secs(&std::fs::metadata(&live).unwrap()).unwrap();
    let md5 = ebuild_merge::md5_hex(&live).unwrap();
    let contents = format!("dir /usr\ndir /usr/bin\nobj /usr/bin/s {md5} {mtime}\n");

    remove_contents(RemoveContentsArgs {
        root: &root,
        category: "dev-libs",
        others_in_slot: &[],
        claimed: &HashMap::new(),
        replacing: &[],
        pf: "",
        uninstall_ignore: "",
        config_protect: "/etc",
        config_protect_mask: "",
        unmerge_orphans: false,
        infodirs_inodes: &BTreeSet::new(),
        cfgfiledict: &BTreeMap::new(),
        stale_confmem: &mut Vec::new(),
        preserved_paths: &BTreeSet::new(),
        contents_text: &contents,
        listing: &mut ebuild_merge::MergeListing::new(false),
    })
    .expect("remove_contents succeeds");

    assert!(!live.exists());
    assert_eq!(std::fs::read(&outside).unwrap(), b"x\n");
    assert_eq!(
        std::fs::metadata(&outside).unwrap().permissions().mode() & 0o7777,
        0o755
    );
}

/// Installs an entry owning `contents` and returns what [`claimed_by_others`]
/// says about `ours`.
fn claims_against(contents: &[u8], ours: &str) -> HashMap<String, bool> {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::os::unix::fs::symlink("usr/bin", root.join("bin")).unwrap();
    let entry = root.join("var/db/pkg/app-misc/other-1");
    std::fs::create_dir_all(&entry).unwrap();
    std::fs::write(entry.join("CONTENTS"), contents).unwrap();
    claimed_by_others(ClaimedByOthersArgs {
        root: &root,
        category: "app-misc",
        pf: "mine-1",
        others_in_slot: &[],
        already_unmerged: &[],
        contents_text: ours,
    })
    .expect("a readable database")
}

#[test]
fn claimed_by_others_matches_names_with_spaces_and_directory_aliases() {
    let ours = "dir /usr\ndir /usr/bin\nobj /usr/bin/a b abc 1\nobj /usr/bin/x abc 1\n";
    let claimed = claims_against(b"dir /usr\ndir /bin\nobj /bin/a b abc 1\n", ours);
    assert_eq!(
        claimed,
        HashMap::from([
            ("/usr".to_string(), true),
            ("/usr/bin/a b".to_string(), false),
        ]),
    );
}

#[test]
fn claimed_by_others_reads_a_list_that_is_not_utf8() {
    let claimed = claims_against(
        b"obj /usr/bin/caf\xe9 abc 1\nobj /usr/bin/x abc 1\n",
        "obj /usr/bin/x abc 1\n",
    );
    assert!(claimed.contains_key("/usr/bin/x"), "{claimed:?}");
}

#[test]
fn claimed_by_others_refuses_to_guess_when_a_list_cannot_be_read() {
    let tmp = tempdir();
    let root = tmp.join("root");
    // A directory in place of the file fails to read for root too.
    std::fs::create_dir_all(root.join("var/db/pkg/app-misc/other-1/CONTENTS")).unwrap();
    let result = claimed_by_others(ClaimedByOthersArgs {
        root: &root,
        category: "app-misc",
        pf: "mine-1",
        others_in_slot: &[],
        already_unmerged: &[],
        contents_text: "obj /usr/bin/x abc 1\n",
    });
    assert!(result.is_err(), "{result:?}");
}

#[test]
fn claimed_by_others_refuses_to_guess_when_a_category_cannot_be_listed() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempdir();
    let root = tmp.join("root");
    let category = root.join("var/db/pkg/app-misc");
    std::fs::create_dir_all(category.join("other-1")).unwrap();
    std::fs::write(category.join("other-1/CONTENTS"), "obj /usr/bin/x abc 1\n").unwrap();
    let set_mode = |mode| {
        std::fs::set_permissions(&category, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    set_mode(0o000);
    // Permissions do not stop root.
    if std::fs::read_dir(&category).is_ok() {
        set_mode(0o755);
        return;
    }
    let result = claimed_by_others(ClaimedByOthersArgs {
        root: &root,
        category: "dev-libs",
        pf: "mine-1",
        others_in_slot: &[],
        already_unmerged: &[],
        contents_text: "obj /usr/bin/x abc 1\n",
    });
    let linkage = crate::needed_elf::read_all_needed_entries(&root);
    set_mode(0o755);
    assert!(result.is_err(), "{result:?}");
    assert!(linkage.is_err(), "{linkage:?}");
}
