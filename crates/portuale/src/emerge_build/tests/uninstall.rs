use super::*;

fn uninstall_row(package: &str, version: &str, anchor: &str) -> GraphEntry {
    let mut e = source_entry(
        package,
        PretendOutcome::Uninstall {
            version: version.into(),
        },
    );
    e.required_by = vec![("dev-libs".into(), anchor.into())];
    e
}

fn new_row(package: &str) -> GraphEntry {
    source_entry(
        package,
        PretendOutcome::New {
            version: "2".into(),
        },
    )
}

fn no_report<'a>(
    root: &'a Path,
    no_paths: &'a dyn Fn(&GraphEntry) -> Option<SourcePaths>,
) -> FailReport<'a> {
    FailReport {
        root,
        source_paths: no_paths,
        features: String::new(),
        quiet: false,
        background: false,
        quiet_fail: false,
        implicit_iuse: Default::default(),
    }
}

/// An `[uninstall]` row reaches the per-entry step in plan order, right
/// after the blocker owner it follows.
#[test]
fn run_merge_loop_hands_an_uninstall_row_over_in_plan_order() {
    let root = tempdir();
    let no_paths = |_: &GraphEntry| None;
    let report = no_report(&root, &no_paths);
    let entries = [
        new_row("qt"),
        uninstall_row("sens", "1", "qt"),
        new_row("meta"),
    ];
    let mut seen: Vec<String> = Vec::new();
    run_merge_loop(&entries, false, &report, |_, e, _| {
        seen.push(e.package.clone());
        Ok(())
    })
    .unwrap();
    assert_eq!(seen, ["qt", "sens", "meta"]);
}

/// With `--keep-going`, a failed blocker owner keeps its old version, so
/// the package it blocks stays installed; a failed unmerge drops nothing.
#[test]
fn run_merge_loop_keep_going_skips_an_uninstall_whose_owner_failed() {
    let root = tempdir();
    let no_paths = |_: &GraphEntry| None;
    let report = no_report(&root, &no_paths);
    let mut meta = new_row("meta");
    meta.required_by = vec![];
    let entries = [
        new_row("qt"),
        uninstall_row("sens", "1", "qt"),
        uninstall_row("old", "1", "meta"),
        meta,
    ];
    let mut seen: Vec<String> = Vec::new();
    let err = run_merge_loop(&entries, true, &report, |_, e, _| {
        seen.push(e.package.clone());
        match e.package.as_str() {
            "qt" => Err("qt boom".into()),
            "old" => Err("old boom".into()),
            _ => Ok(()),
        }
    })
    .unwrap_err();
    assert_eq!(seen, ["qt", "old", "meta"]);
    assert!(err.message.contains("qt boom"), "{}", err.message);
}

/// The step itself removes the VDB entry and the files of the named
/// version, and does nothing once the package is already gone.
#[test]
fn run_uninstall_entry_unmerges_the_named_version() {
    let root = tempdir();
    let tmp = tempdir();
    let vdb = root.join("var/db/pkg/dev-libs/sens-1");
    fs::create_dir_all(&vdb).unwrap();
    fs::create_dir_all(root.join("usr/share/sens")).unwrap();
    fs::write(root.join("usr/share/sens/v"), "1\n").unwrap();
    let md5 = ebuild_merge::md5_hex_bytes(b"1\n");
    fs::write(
        vdb.join("CONTENTS"),
        format!("dir /usr/share/sens\nobj /usr/share/sens/v {md5} 0\n"),
    )
    .unwrap();
    for (k, v) in [
        ("CATEGORY", "dev-libs"),
        ("PF", "sens-1"),
        ("SLOT", "0"),
        ("EAPI", "8"),
    ] {
        fs::write(vdb.join(k), format!("{v}\n")).unwrap();
    }
    let options = ebuild_merge::MergeOptions::default();
    let entry = uninstall_row("sens", "1", "qt");
    let args = || RunUninstallEntryArgs {
        entry: &entry,
        root: &root,
        portage_tmpdir: &tmp,
        options: &options,
    };
    run_uninstall_entry(args()).unwrap();
    assert!(!vdb.exists());
    assert!(!root.join("usr/share/sens/v").exists());
    run_uninstall_entry(args()).unwrap();
}
