//! Backlog #1415: `dispatch-conf` exits 0 when nothing is pending.

mod support;

use std::fs;
use std::path::Path;

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

/// Portage 327efffc9 `bin/dispatch-conf` returns 0 after `grind` when no
/// update is pending; Gentoo's `etc-update` also exits 0 there (`die
/// "Nothing left to do; exiting. :)" 0`). Observed in `../portage-atlas`
/// `g28_dispatch` (no pending updates case, 2026-12-25).
#[test]
fn dispatch_conf_exits_zero_when_nothing_is_pending() {
    let root = support::scratch("dc-none");
    w(&root, "etc/a", "plain\n");

    let (rc, out, err) = support::on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!((rc, out.as_str()), (0, ""), "{err}");
    let (rc, out, err) = support::on(&root, &["dispatch-conf", "--list"]);
    assert_eq!((rc, out.as_str()), (0, ""), "{err}");
}

/// Opposite: a pending update still exits 0, and a usage error still exits 2.
#[test]
fn pending_update_exits_zero_and_usage_error_exits_two() {
    let root = support::scratch("dc-none-control");
    w(&root, "etc/a", "old\n");
    w(&root, "etc/._cfg0000_a", "new\n");

    let (rc, out, err) = support::on(&root, &["dispatch-conf", "--list"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("pending: /etc/a"), "{out}");
    let (rc, _, _) = support::on(&root, &["dispatch-conf", "--bogus"]);
    assert_eq!(rc, 2);
}
