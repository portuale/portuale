//! Backlog #1414: `dispatch-conf FILE` scans updates for that file.

mod support;

use std::fs;
use std::path::Path;

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn r(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

/// Portage 327efffc9 `bin/dispatch-conf` `grind` passes its arguments as
/// scan paths; a path that is not a directory is split into its parent and
/// basename and `find -maxdepth 1 -name ._cfg????_<basename>` scans only
/// updates for that file. Observed in `../portage-atlas` `g28_dispatch`
/// (file argument case, 2026-12-25).
#[test]
fn file_argument_processes_only_that_target() {
    let root = support::scratch("dc-file-arg");
    w(&root, "etc/a", "same\n");
    w(&root, "etc/._cfg0000_a", "same\n");
    w(&root, "etc/b", "old\n");
    w(&root, "etc/._cfg0000_b", "new\n");

    let (rc, out, err) = support::on(&root, &["dispatch-conf", "--auto", "/etc/a"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!root.join("etc/._cfg0000_a").exists());
    assert_eq!(r(&root, "etc/config-archive/etc/a"), "same\n");
    assert_eq!(r(&root, "etc/config-archive/etc/a.dist"), "same\n");
    assert!(out.contains("removed: /etc/a"), "{out}");
    // The other target is outside the argument and stays untouched.
    assert_eq!(r(&root, "etc/b"), "old\n");
    assert!(root.join("etc/._cfg0000_b").exists());
    assert!(!out.contains("/etc/b"), "{out}");
}

/// Opposite: a directory argument still scans its whole subtree.
#[test]
fn directory_argument_still_scans_the_directory() {
    let root = support::scratch("dc-dir-arg");
    w(&root, "etc/a", "same\n");
    w(&root, "etc/._cfg0000_a", "same\n");
    w(&root, "etc/sub/b", "same\n");
    w(&root, "etc/sub/._cfg0000_b", "same\n");

    let (rc, out, err) = support::on(&root, &["dispatch-conf", "--auto", "/etc"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!root.join("etc/._cfg0000_a").exists());
    assert!(!root.join("etc/sub/._cfg0000_b").exists());
    assert!(out.contains("removed: /etc/a"), "{out}");
    assert!(out.contains("removed: /etc/sub/b"), "{out}");
}
