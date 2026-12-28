//! Backlog #1410: an empty config memory file is clean for `emaint`.
//!
//! Grounding: Portage 327efffc9 `lib/portage/emaint/modules/config/config.py`
//! (`load_configlist` reads `var/lib/portage/config` with `grabdict`;
//! `lib/portage/util/__init__.py`, `grabdict`) and the `g28_emaint` scenario
//! ("emaint cleanconfmem after an install", "empty config file left by
//! Portage"): after an install both programs write an empty file, and Portage
//! exits 0 with no output. The file's format is one `<path> <md5>` line per
//! remembered config file, as Portage's `writedict` and Portuale's
//! `portage_vdb::files_write` write it.

mod support;

use std::fs;
use std::path::Path;

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// An empty `var/lib/portage/config` has no entries: check is clean and `all`
/// does not stop on it.
#[test]
fn empty_config_memory_checks_clean() {
    let root = support::scratch("t1410-empty");
    support::repo(&root, "gentoo");
    w(&root, "var/lib/portage/config", "");
    let (rc, out, err) = support::on(&root, &["emaint", "--check", "cleanconfmem"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!((out.as_str(), err.as_str()), ("", ""));
    let (rc, out, err) = support::on(&root, &["emaint", "--check", "all"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!err.contains("cleanconfmem"), "{err}");
}

/// The nearest case that must not change: an entry whose file is gone is
/// still reported and removed by `--fix`, while live entries stay in order.
#[test]
fn config_memory_entries_are_lines_and_stale_ones_are_fixed() {
    let root = support::scratch("t1410-lines");
    support::repo(&root, "gentoo");
    w(&root, "etc/here.conf", "x");
    w(
        &root,
        "var/lib/portage/config",
        "/etc/here.conf aa\n/etc/gone.conf bb\n",
    );
    let (rc, out, err) = support::on(&root, &["emaint", "cleanconfmem"]);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("/etc/gone.conf"), "{out}");
    assert!(!out.contains("/etc/here.conf"), "{out}");
    let (rc, out, err) = support::on(&root, &["emaint", "--fix", "cleanconfmem"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(
        fs::read_to_string(root.join("var/lib/portage/config")).unwrap(),
        "/etc/here.conf aa\n"
    );
    let (rc, out, err) = support::on(&root, &["emaint", "--check", "cleanconfmem"]);
    assert_eq!(rc, 0, "{out}{err}");
}
