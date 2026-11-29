//! `emaint` world, cleanresume and cleanconfmem on hand-built state files.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn r(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

/// Every file under `root` with its bytes.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.insert(p.clone(), fs::read(&p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(root, &mut m);
    m
}

const WORLD: &str = "var/lib/portage/world";

fn world_root(name: &str) -> PathBuf {
    let root = support::scratch(name);
    support::entry(&root, "app-misc", "inst-1.0", "0", "", &[]);
    let repo = support::repo(&root, "gentoo");
    support::ebuild(&repo, "app-misc", "intree-2.0", &[("SLOT", "0")]);
    w(
        &root,
        WORLD,
        "# my world\napp-misc/inst\napp-misc/gone\n\n=app-misc/intree-2.0\n>=app-misc/inst-9\n\
         app-misc/inst:0\n@system\n@mystery\nnot an atom\n",
    );
    root
}

#[test]
fn world_check_reports_and_writes_nothing() {
    let root = world_root("em-world-check");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "world"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("app-misc/gone"), "{out}");
    assert!(out.contains(">=app-misc/inst-9"), "{out}");
    assert!(out.contains("note: @mystery"), "{out}");
    assert!(!out.contains("world: stale: app-misc/inst:"), "{out}");
    assert!(!out.contains("intree"), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn world_fix_removes_only_stale_lines() {
    let root = world_root("em-world-fix");
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "world"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("removed: app-misc/gone"), "{out}");
    assert_eq!(
        r(&root, WORLD),
        "# my world\napp-misc/inst\n\n=app-misc/intree-2.0\napp-misc/inst:0\n@system\n@mystery\nnot an atom\n"
    );
    assert!(!root.join("var/lib/portage/world.emaint-tmp").exists());
    let (rc, _, _) = support::on(&root, &["emaint", "-c", "world"]);
    assert_eq!(rc, 0);
}

#[test]
fn world_without_a_tree_uses_the_installed_packages_only() {
    let root = support::scratch("em-world-notree");
    support::entry(&root, "app-misc", "inst-1.0", "0", "", &[]);
    w(&root, WORLD, "app-misc/inst\napp-misc/intree\n");
    let (rc, out, _) = support::on(&root, &["emaint", "world", "--json"]);
    assert_eq!(rc, 1);
    assert_eq!(
        out.trim(),
        r#"{"command":"world","status":"stale","item":"app-misc/intree","why":"matches no installed package or ebuild"}"#
    );
}

#[test]
fn set_file_makes_a_set_known() {
    let root = world_root("em-world-set");
    w(&root, "etc/portage/sets/mystery", "app-misc/inst\n");
    let (_, out, _) = support::on(&root, &["emaint", "world"]);
    assert!(!out.contains("@mystery"), "{out}");
}

#[cfg(all(feature = "vdb-sqlite", feature = "vdb-redb"))]
#[test]
fn world_gives_the_same_answer_on_every_backend() {
    let root = support::scratch("em-world-backends");
    support::entry(&root, "app-misc", "inst-1.0", "0", "", &[]);
    w(&root, WORLD, "app-misc/inst\napp-misc/gone\n");
    let files = portage_vdb::FilesDb::new(&root);
    let sqlite = root.join("vdb.sqlite");
    let redb = root.join("vdb.redb");
    portage_vdb::copy_all(
        &files,
        &portage_vdb::SqliteDb::open(&sqlite).unwrap(),
        false,
    )
    .unwrap();
    portage_vdb::copy_all(&files, &portage_vdb::RedbDb::open(&redb).unwrap(), false).unwrap();
    let want = support::on(&root, &["emaint", "world"]);
    assert_eq!(want.0, 1);
    assert!(want.1.contains("app-misc/gone") && !want.1.contains("app-misc/inst"));
    for spec in [
        format!("--vdb=sqlite:{}", sqlite.display()),
        format!("--vdb=redb:{}", redb.display()),
    ] {
        assert_eq!(
            support::on(&root, &["emaint", &spec, "world"]),
            want,
            "{spec}"
        );
    }
}

#[test]
fn cleanresume_drops_empty_lists_keeps_the_rest() {
    let root = support::scratch("em-resume");
    let full = r#"{"mergelist":[["ebuild","/","a/b-1","merge"]],"favorites":["a/b"]}"#;
    w(
        &root,
        "var/cache/edb/mtimedb",
        &format!(
            r#"{{"resume":{{"mergelist":[]}},"resume_backup":{full},"starttime":0,"ldpath":{{"/lib":123}}}}"#
        ),
    );
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "cleanresume"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("cleanresume: stale: resume:"), "{out}");
    assert!(!out.contains("resume_backup"), "{out}");
    assert_eq!(snapshot(&root), before);
    let (rc, _, _) = support::on(&root, &["emaint", "-f", "cleanresume"]);
    assert_eq!(rc, 0);
    assert_eq!(
        r(&root, "var/cache/edb/mtimedb"),
        format!(r#"{{"resume_backup":{full},"starttime":0,"ldpath":{{"/lib":123}}}}"#)
    );
}

#[test]
fn bad_json_is_an_error_and_untouched() {
    let root = support::scratch("em-badjson");
    w(&root, "var/cache/edb/mtimedb", "{oops");
    let (rc, _, err) = support::on(&root, &["emaint", "--fix", "cleanresume"]);
    assert_eq!(rc, 2);
    assert!(err.contains("invalid JSON"), "{err}");
    assert_eq!(r(&root, "var/cache/edb/mtimedb"), "{oops");
}

#[test]
fn cleanconfmem_drops_entries_for_missing_files() {
    let root = support::scratch("em-confmem");
    w(&root, "etc/here.conf", "x");
    w(
        &root,
        "var/lib/portage/config",
        r#"{"/etc/here.conf":"aa","/etc/gone.conf":"bb"}"#,
    );
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "cleanconfmem"]);
    assert_eq!(rc, 1);
    assert!(out.contains("/etc/gone.conf"), "{out}");
    assert_eq!(snapshot(&root), before);
    let (rc, _, _) = support::on(&root, &["emaint", "--fix", "cleanconfmem"]);
    assert_eq!(rc, 0);
    assert_eq!(
        r(&root, "var/lib/portage/config"),
        r#"{"/etc/here.conf":"aa"}"#
    );
}

#[test]
fn missing_state_files_are_nothing_to_do() {
    let root = support::scratch("em-none");
    let (rc, out, _) = support::on(&root, &["emaint", "world", "cleanresume", "cleanconfmem"]);
    assert_eq!((rc, out.as_str()), (0, ""));
}

#[test]
fn other_commands_and_bad_usage_exit_2() {
    let root = support::scratch("em-usage");
    for cmd in [
        "logs", "merges", "binhost", "movebin", "moveinst", "sync", "all",
    ] {
        let (rc, _, err) = support::on(&root, &["emaint", cmd]);
        assert_eq!(rc, 2);
        assert!(err.contains("not implemented yet"), "{err}");
    }
    assert_eq!(support::on(&root, &["emaint"]).0, 2);
    assert_eq!(support::on(&root, &["emaint", "nope"]).0, 2);
    assert_eq!(support::on(&root, &["emaint", "-c", "-f", "world"]).0, 2);
}
