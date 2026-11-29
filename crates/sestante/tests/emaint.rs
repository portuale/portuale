//! `emaint` on hand-built state files, log directories, VDB trees and binary package directories.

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
fn all_runs_the_implemented_commands() {
    // Check mode: finds the stale world line, writes nothing.
    let root = world_root("em-all");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "all"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("world: stale"), "{out}");
    assert_eq!(snapshot(&root), before);
    // Fix mode repairs it and the next check is clean.
    assert_eq!(support::on(&root, &["emaint", "-f", "all"]).0, 0);
    assert_eq!(support::on(&root, &["emaint", "all"]).0, 0);
}

#[test]
fn other_commands_and_bad_usage_exit_2() {
    let root = support::scratch("em-usage");
    for cmd in ["movebin", "moveinst", "sync"] {
        let (rc, _, err) = support::on(&root, &["emaint", cmd]);
        assert_eq!(rc, 2);
        assert!(err.contains("not done by sestante"), "{err}");
    }
    assert_eq!(support::on(&root, &["emaint"]).0, 2);
    assert_eq!(support::on(&root, &["emaint", "nope"]).0, 2);
    assert_eq!(support::on(&root, &["emaint", "-c", "-f", "world"]).0, 2);
}

/// Sets the modification time of `path` to `days` days ago.
fn age(path: &Path, days: u64) {
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400 + 3600);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

fn logs_root(name: &str) -> PathBuf {
    let root = support::scratch(name);
    for (f, days) in [
        ("var/log/portage/old.log", 30),
        ("var/log/portage/new.log", 1),
        ("var/log/portage/elog/old-elog.log", 30),
        ("var/log/portage/summary.log", 30),
    ] {
        w(&root, f, "x");
        age(&root.join(f), days);
    }
    root
}

#[test]
fn logs_check_reports_and_writes_nothing() {
    let root = logs_root("em-logs-check");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "logs"]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("old.log") && out.contains("old-elog.log"),
        "{out}"
    );
    assert!(
        !out.contains("new.log") && !out.contains("summary.log"),
        "{out}"
    );
    assert_eq!(snapshot(&root), before);
    let mtimes = |r: &Path| {
        fs::metadata(r.join("var/log/portage/old.log"))
            .unwrap()
            .modified()
            .unwrap()
    };
    assert!(mtimes(&root) < std::time::SystemTime::now() - std::time::Duration::from_secs(86_400));
}

#[test]
fn logs_fix_removes_old_files_only_and_honours_days() {
    let root = logs_root("em-logs-fix");
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "-t", "0", "logs"]);
    assert_eq!(rc, 0, "{out}");
    assert!(!root.join("var/log/portage/new.log").exists());
    assert!(root.join("var/log/portage/summary.log").exists());
    assert!(root.join("var/log/portage/elog").is_dir());
    let root = logs_root("em-logs-fix7");
    let (rc, _, _) = support::on(&root, &["emaint", "-f", "--time=60", "logs"]);
    assert_eq!(rc, 0);
    assert!(root.join("var/log/portage/old.log").exists());
    let (rc, _, _) = support::on(&root, &["emaint", "-f", "logs"]);
    assert_eq!(rc, 0);
    assert!(!root.join("var/log/portage/old.log").exists());
    assert!(!root.join("var/log/portage/elog/old-elog.log").exists());
    assert!(root.join("var/log/portage/new.log").exists());
    assert!(root.join("var/log/portage/summary.log").exists());
    assert_eq!(support::on(&root, &["emaint", "-t", "x", "logs"]).0, 2);
}

#[test]
fn logs_never_follow_symlinks_out_of_the_log_dir() {
    let root = logs_root("em-logs-escape");
    let outside = support::scratch("em-logs-outside");
    w(&outside, "precious", "keep");
    age(&outside.join("precious"), 99);
    w(&outside, "dir/inner", "keep");
    age(&outside.join("dir/inner"), 99);
    let log = root.join("var/log/portage");
    std::os::unix::fs::symlink(outside.join("precious"), log.join("link-file")).unwrap();
    std::os::unix::fs::symlink(outside.join("dir"), log.join("link-dir")).unwrap();
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "-t", "0", "logs"]);
    assert_eq!(rc, 0, "{out}");
    assert!(!out.contains("link-"), "{out}");
    assert_eq!(
        fs::read_to_string(outside.join("precious")).unwrap(),
        "keep"
    );
    assert_eq!(
        fs::read_to_string(outside.join("dir/inner")).unwrap(),
        "keep"
    );
    assert!(fs::symlink_metadata(log.join("link-file")).is_ok());
    assert!(fs::symlink_metadata(log.join("link-dir")).is_ok());
}

#[test]
fn logs_use_portage_logdir_from_make_conf() {
    let root = support::scratch("em-logs-conf");
    support::repo(&root, "gentoo");
    w(
        &root,
        "etc/portage/make.conf",
        "PORTAGE_LOGDIR=\"/srv/logs\"\n",
    );
    w(&root, "srv/logs/a.log", "x");
    age(&root.join("srv/logs/a.log"), 30);
    w(&root, "var/log/portage/b.log", "x");
    age(&root.join("var/log/portage/b.log"), 30);
    let (rc, out, _) = support::on(&root, &["emaint", "logs"]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("srv/logs/a.log") && !out.contains("b.log"),
        "{out}"
    );
    let (rc, out, _) = support::on(&support::scratch("em-logs-none"), &["emaint", "logs"]);
    assert_eq!((rc, out.as_str()), (0, ""));
}

fn merges_root(name: &str) -> PathBuf {
    let root = support::scratch(name);
    support::entry(&root, "app-misc", "inst-1.0", "0", "", &[]);
    support::entry(&root, "app-misc", "-MERGING-half-2.0", "0", "", &[]);
    w(&root, "var/db/pkg/sys-apps/-MERGING-lone-1/CONTENTS", "");
    root
}

#[test]
fn merges_check_reports_and_writes_nothing() {
    let root = merges_root("em-merges-check");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "merges"]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("app-misc/half-2.0") && out.contains("sys-apps/lone-1"),
        "{out}"
    );
    assert!(!out.contains("inst-1.0"), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn merges_fix_removes_only_pending_entries() {
    let root = merges_root("em-merges-fix");
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "--json", "merges"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("\"status\":\"removed\""), "{out}");
    let vdb = root.join("var/db/pkg");
    assert!(vdb.join("app-misc/inst-1.0/SLOT").is_file());
    assert!(!vdb.join("app-misc/-MERGING-half-2.0").exists());
    assert!(!vdb.join("sys-apps/-MERGING-lone-1").exists());
    assert_eq!(support::on(&root, &["emaint", "merges"]).0, 0);
}

fn binpkg(root: &Path, cpv: &str) {
    let (cat, pf) = cpv.split_once('/').unwrap();
    let seg = portage_binpkg::xpak_segment(&[
        ("CATEGORY", cat.as_bytes()),
        ("PF", pf.as_bytes()),
        ("SLOT", b"0"),
        ("EAPI", b"8"),
    ]);
    let path = root
        .join("var/cache/binpkgs")
        .join(cat)
        .join(format!("{pf}.tbz2"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, portage_binpkg::join_tbz2(b"BZh-pretend", &seg)).unwrap();
}

#[test]
fn binhost_check_reports_and_writes_nothing() {
    let root = support::scratch("em-binhost-check");
    binpkg(&root, "app-misc/one-1");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "binhost"]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("Packages: ") || out.contains("the index is missing"),
        "{out}"
    );
    assert_eq!(snapshot(&root), before);
    assert!(!root.join("var/cache/binpkgs/Packages").exists());
}

#[test]
fn binhost_fix_writes_the_index_and_then_is_clean() {
    let root = support::scratch("em-binhost-fix");
    binpkg(&root, "app-misc/one-1");
    binpkg(&root, "app-misc/two-2");
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "binhost"]);
    assert_eq!(rc, 0, "{out}");
    let idx = r(&root, "var/cache/binpkgs/Packages");
    assert!(
        idx.contains("PACKAGES: 2\n") && idx.contains("VERSION: 0\n"),
        "{idx}"
    );
    assert!(
        idx.contains("CPV: app-misc/one-1\n") && idx.contains("CPV: app-misc/two-2\n"),
        "{idx}"
    );
    assert!(!root.join("var/cache/binpkgs/Packages.emaint-tmp").exists());
    assert_eq!(
        support::on(&root, &["emaint", "binhost"]),
        (0, String::new(), String::new())
    );
    // A new package makes the index stale; removing one does too.
    binpkg(&root, "app-misc/three-3");
    assert_eq!(support::on(&root, &["emaint", "binhost"]).0, 1);
    assert_eq!(support::on(&root, &["emaint", "-f", "binhost"]).0, 0);
    assert!(r(&root, "var/cache/binpkgs/Packages").contains("PACKAGES: 3\n"));
    fs::remove_file(root.join("var/cache/binpkgs/app-misc/one-1.tbz2")).unwrap();
    assert_eq!(support::on(&root, &["emaint", "binhost"]).0, 1);
    assert_eq!(support::on(&root, &["emaint", "-f", "binhost"]).0, 0);
    assert!(!r(&root, "var/cache/binpkgs/Packages").contains("one-1"));
    // No packages and no index is nothing to do.
    assert_eq!(
        support::on(&support::scratch("em-binhost-none"), &["emaint", "binhost"]).0,
        0
    );
}
