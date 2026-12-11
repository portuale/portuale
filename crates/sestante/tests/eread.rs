//! `eread` and `elogv` on hand-built elog files.

mod support;

use std::fs;
use std::path::Path;

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn setup(name: &str) -> std::path::PathBuf {
    let root = support::scratch(name);
    w(
        &root,
        "var/log/portuale/elog/app-misc:foo-1:20240102-030405.log",
        "INFO: prepare\nfirst\nWARN: install\nbeware\nLOG: postinst\nhello\nQA: install\nx\n",
    );
    w(
        &root,
        "var/log/portuale/elog/dev-lang:bar-2:20250101-000000.log",
        "ERROR: compile\nboom\n",
    );
    w(&root, "var/log/portuale/elog/summary.log", "summary text\n");
    root
}

#[test]
fn eread_lists_newest_first_and_prints_by_number() {
    let root = setup("eread-list");
    let (rc, out, _) = support::on(&root, &["eread"]);
    assert_eq!(rc, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "  1  dev-lang/bar-2  2025-01-01 00:00:00");
    assert_eq!(lines[1], "  2  app-misc/foo-1  2024-01-02 03:04:05");
    assert_eq!(lines[2], "  3  summary.log  ");
    let (rc, out, _) = support::on(&root, &["eread", "1"]);
    assert_eq!((rc, out.as_str()), (0, "ERROR: compile\nboom\n"));
    assert!(
        root.join("var/log/portuale/elog/dev-lang:bar-2:20250101-000000.log")
            .exists()
    );
    let (rc, _, err) = support::on(&root, &["eread", "9"]);
    assert_eq!(rc, 2);
    assert!(err.contains("no such number"));
}

#[test]
fn eread_prints_a_path_and_json() {
    let root = setup("eread-json");
    let f = root.join("var/log/portuale/elog/summary.log");
    let (rc, out, _) = support::on(&root, &["eread", "--json", f.to_str().unwrap()]);
    assert_eq!(rc, 0);
    assert!(out.contains("\"content\":\"summary text\\n\""), "{out}");
    let (_, out, _) = support::on(&root, &["eread", "--json"]);
    assert!(out.lines().next().unwrap().contains("\"number\":1"));
}

#[test]
fn eread_without_logs_exits_1_and_rejects_options() {
    let root = support::scratch("eread-none");
    assert_eq!(support::on(&root, &["eread"]).0, 1);
    assert_eq!(support::on(&root, &["eread", "-d"]).0, 2);
}

#[test]
fn elogv_counts_classes_and_filters() {
    let root = setup("elogv");
    let (rc, out, _) = support::on(&root, &["elogv"]);
    assert_eq!(rc, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0],
        "dev-lang/bar-2  2025-01-01 00:00:00  INFO=0 WARN=0 ERROR=1 LOG=0 QA=0"
    );
    assert_eq!(
        lines[1],
        "app-misc/foo-1  2024-01-02 03:04:05  INFO=1 WARN=1 ERROR=0 LOG=1 QA=1"
    );
    let (rc, out, _) = support::on(&root, &["elogv", "-f", "foo"]);
    assert_eq!(rc, 0);
    assert_eq!(out.lines().count(), 1);
    assert_eq!(support::on(&root, &["elogv", "-f", "zzz"]).0, 1);
    let (rc, _, err) = support::on(&root, &["elogv", "-s"]);
    assert_eq!(rc, 2);
    assert!(err.contains("interactive"));
    let (_, out, _) = support::on(&root, &["elogv", "--json"]);
    assert!(
        out.contains("\"counts\":{\"INFO\":1,\"WARN\":1,\"ERROR\":0,\"LOG\":1,\"QA\":1}"),
        "{out}"
    );
}
