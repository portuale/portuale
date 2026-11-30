//! `etc-update` and `dispatch-conf` on hand-built config trees.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn r(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

/// Every file under `root` with its bytes (symlinks by their target text).
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                walk(&p, out);
            } else if m.file_type().is_symlink() {
                out.insert(
                    p.clone(),
                    fs::read_link(&p).unwrap().to_str().unwrap().into(),
                );
            } else {
                out.insert(p.clone(), fs::read(&p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(root, &mut m);
    m
}

/// Runs the applet; `/etc` is scanned unless a path is given, so the
/// caller's `CONFIG_PROTECT` does not matter.
fn on(root: &Path, args: &[&str]) -> (u8, String, String) {
    let mut v: Vec<&str> = args.to_vec();
    if !v.iter().any(|a| a.starts_with('/')) {
        v.push("/etc");
    }
    support::on(root, &v)
}

fn tree(name: &str) -> PathBuf {
    let root = support::scratch(name);
    w(&root, "etc/fstab", "old\n");
    w(&root, "etc/._cfg0000_fstab", "new\n");
    w(&root, "etc/conf.d/net", "a=1\n# c\n");
    w(
        &root,
        "etc/conf.d/._cfg0000_net",
        "a=1\n\n# other comment\n",
    );
    w(&root, "etc/brandnew/._cfg0000_file", "x\n");
    w(&root, "etc/plain", "untouched\n");
    root
}

#[test]
fn list_shows_updates_and_writes_nothing() {
    let root = tree("eu-list");
    let before = snapshot(&root);
    let (rc, out, _) = on(&root, &["etc-update"]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains("pending: /etc/fstab: ._cfg0000_fstab"),
        "{out}"
    );
    assert!(
        out.contains("pending: /etc/conf.d/net: ._cfg0000_net"),
        "{out}"
    );
    assert!(out.contains("/etc/brandnew/file"), "{out}");
    assert_eq!(snapshot(&root), before);
    let (rc, out, _) = on(&root, &["etc-update", "--json"]);
    assert_eq!(rc, 0);
    assert!(out.contains("\"status\":\"pending\""), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn nothing_pending_is_exit_one() {
    let root = support::scratch("eu-none");
    w(&root, "etc/fstab", "x\n");
    let (rc, out, _) = on(&root, &["etc-update"]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

#[test]
fn preen_merges_only_trivial_changes() {
    let root = tree("eu-preen");
    let (rc, out, _) = on(&root, &["etc-update", "-p"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/conf.d/net"), "a=1\n\n# other comment\n");
    assert!(!root.join("etc/conf.d/._cfg0000_net").exists());
    assert_eq!(r(&root, "etc/fstab"), "old\n");
    assert!(root.join("etc/._cfg0000_fstab").exists());
    assert!(root.join("etc/brandnew/._cfg0000_file").exists());
    assert!(out.contains("merged: /etc/conf.d/net"), "{out}");
    assert!(out.contains("pending: /etc/fstab"), "{out}");
}

#[test]
fn automode_3_merges_all_and_keeps_mode() {
    let root = tree("eu-3");
    fs::set_permissions(root.join("etc/fstab"), fs::Permissions::from_mode(0o600)).unwrap();
    w(&root, "etc/._cfg0001_fstab", "newer\n");
    let (rc, out, _) = on(&root, &["etc-update", "--automode", "-3"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/fstab"), "newer\n");
    assert_eq!(
        fs::metadata(root.join("etc/fstab"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(r(&root, "etc/brandnew/file"), "x\n");
    let left: Vec<_> = snapshot(&root)
        .into_keys()
        .filter(|p| p.to_str().unwrap().contains("._cfg"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(r(&root, "etc/plain"), "untouched\n");
    let (rc, _, _) = on(&root, &["etc-update", "--automode=-5"]);
    assert_eq!(rc, 1);
}

#[test]
fn automode_7_discards() {
    let root = tree("eu-7");
    let (rc, out, _) = on(&root, &["etc-update", "--automode", "-7"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/fstab"), "old\n");
    assert!(!root.join("etc/._cfg0000_fstab").exists());
    assert!(!root.join("etc/brandnew/file").exists());
}

#[test]
fn prompting_and_unknown_modes_are_refused() {
    let root = tree("eu-refuse");
    let before = snapshot(&root);
    for a in ["-9", "-1", "nope"] {
        let (rc, _, err) = on(&root, &["etc-update", "--automode", a]);
        assert_eq!(rc, 2, "{a}");
        assert!(err.contains("etc-update:"), "{err}");
    }
    let (rc, _, _) = on(&root, &["etc-update", "-p", "--automode", "-3"]);
    assert_eq!(rc, 2);
    let (rc, _, _) = on(&root, &["etc-update", "--bogus"]);
    assert_eq!(rc, 2);
    assert_eq!(snapshot(&root), before);
}

#[test]
fn help_and_version() {
    let root = support::scratch("eu-help");
    let (rc, out, _) = on(&root, &["etc-update", "--help"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("usage: etc-update"));
    let (rc, out, _) = on(&root, &["etc-update", "-V"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("etc-update (sestante)"));
}

#[test]
fn mask_is_merged_and_scan_paths_limit_the_scan() {
    let root = tree("eu-mask");
    let (rc, out, _) = on(&root, &["etc-update"]);
    assert_eq!(rc, 0);
    assert!(!out.contains("masked"));
    let (_, out, _) = on(&root, &["etc-update", "--protect-mask=/etc/conf.d"]);
    assert!(out.contains("masked: /etc/conf.d/net"), "{out}");
    let (rc, out, _) = on(&root, &["etc-update", "/etc/conf.d"]);
    assert_eq!(rc, 0);
    assert!(!out.contains("fstab"), "{out}");
    let (rc, _, _) = on(&root, &["etc-update", "-p", "--protect-mask=/etc", "/etc"]);
    assert_eq!(rc, 0);
    assert_eq!(r(&root, "etc/fstab"), "new\n");
}

#[test]
fn symlinks_are_not_followed() {
    let root = support::scratch("eu-links");
    let outside = support::scratch("eu-links-outside");
    w(&outside, "evil/._cfg0000_x", "pwn\n");
    w(&outside, "evil/x", "mine\n");
    fs::create_dir_all(root.join("etc")).unwrap();
    symlink(outside.join("evil"), root.join("etc/linkdir")).unwrap();
    w(&root, "etc/real", "r\n");
    symlink(outside.join("evil/x"), root.join("etc/viasym")).unwrap();
    w(&root, "etc/._cfg0000_viasym", "pwn\n");
    let before = snapshot(&outside);
    let (rc, out, err) = on(&root, &["etc-update", "--automode", "-3"]);
    assert_eq!(rc, 1, "{out}");
    assert!(err.contains("target is a symbolic link"), "{err}");
    assert_eq!(snapshot(&outside), before);
    assert!(root.join("etc/._cfg0000_viasym").exists());
    // a scan directory that is a link out of the root is ignored
    symlink(outside.join("evil"), root.join("link")).unwrap();
    let (rc, _, _) = on(&root, &["etc-update", "/link", "--automode", "-7"]);
    assert_eq!(rc, 1);
    assert_eq!(snapshot(&outside), before);
}

#[test]
fn only_cfg_names_are_touched() {
    let root = support::scratch("eu-names");
    w(&root, "etc/a", "a\n");
    w(&root, "etc/._cfg12_a", "no\n");
    w(&root, "etc/._cfgabcd_a", "no\n");
    w(&root, "etc/.cfg0000_a", "no\n");
    let before = snapshot(&root);
    let (rc, _, _) = on(&root, &["etc-update", "--automode", "-3"]);
    assert_eq!(rc, 1);
    assert_eq!(snapshot(&root), before);
}

fn dtree(name: &str) -> PathBuf {
    let root = support::scratch(name);
    w(&root, "etc/hosts", "h\n");
    w(&root, "etc/._cfg0000_hosts", "h\n");
    w(&root, "etc/conf", "a=1\n");
    w(&root, "etc/._cfg0000_conf", "a=1\n# note\n");
    w(&root, "etc/real", "old\n");
    w(&root, "etc/._cfg0000_real", "new\n");
    root
}

#[test]
fn dispatch_list_writes_nothing() {
    let root = dtree("dc-list");
    let before = snapshot(&root);
    let (rc, out, _) = on(&root, &["dispatch-conf"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("pending: /etc/real"), "{out}");
    assert_eq!(snapshot(&root), before);
    let (rc, _, _) = on(&root, &["dispatch-conf", "--list"]);
    assert_eq!(rc, 0);
    assert_eq!(snapshot(&root), before);
}

#[test]
fn dispatch_auto_merges_trivial_and_archives() {
    let root = dtree("dc-auto");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert!(!root.join("etc/._cfg0000_hosts").exists());
    assert_eq!(r(&root, "etc/conf"), "a=1\n# note\n");
    assert_eq!(r(&root, "etc/config-archive/etc/conf"), "a=1\n");
    assert_eq!(
        r(&root, "etc/config-archive/etc/conf.dist"),
        "a=1\n# note\n"
    );
    // the real change stays
    assert_eq!(r(&root, "etc/real"), "old\n");
    assert!(root.join("etc/._cfg0000_real").exists());
    assert!(out.contains("pending: /etc/real"), "{out}");
    assert!(out.contains("merged: /etc/conf"), "{out}");
}

#[test]
fn dispatch_config_file_is_read() {
    let root = dtree("dc-conf");
    w(
        &root,
        "etc/dispatch-conf.conf",
        "archive-dir=/var/arch\nreplace-unmodified=yes\nauto-merge=no\nuse-rcs=yes\n",
    );
    // first a run that records the old file as .dist
    w(&root, "var/arch/etc/real.dist", "old\n");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    // unmodified: replaced although it is a real change
    assert_eq!(r(&root, "etc/real"), "new\n");
    assert_eq!(r(&root, "var/arch/etc/real"), "old\n");
    // auto-merge is off: the comment-only change is not applied
    assert_eq!(r(&root, "etc/conf"), "a=1\n");
    assert!(root.join("etc/._cfg0000_conf").exists());
    assert!(!root.join("etc/config-archive").exists());
}

#[test]
fn dispatch_archive_cannot_leave_the_root() {
    let root = dtree("dc-escape");
    let outside = support::scratch("dc-escape-outside");
    fs::create_dir_all(root.join("var")).unwrap();
    symlink(&outside, root.join("var/arch")).unwrap();
    w(&root, "etc/dispatch-conf.conf", "archive-dir=/var/arch\n");
    let (rc, _, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("archive leaves the root"), "{err}");
    assert!(fs::read_dir(&outside).unwrap().next().is_none());
}

#[test]
fn dispatch_refuses_bad_use() {
    let root = dtree("dc-bad");
    let before = snapshot(&root);
    let (rc, _, _) = on(&root, &["dispatch-conf", "--list", "--auto"]);
    assert_eq!(rc, 2);
    let (rc, _, _) = on(&root, &["dispatch-conf", "--bogus"]);
    assert_eq!(rc, 2);
    assert_eq!(snapshot(&root), before);
    let (rc, out, _) = on(&root, &["dispatch-conf", "--version"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("dispatch-conf (sestante)"));
}

/// Three real changes, handled in the order a, b, c.
fn itree(name: &str) -> PathBuf {
    let root = support::scratch(name);
    for f in ["a", "b", "c"] {
        w(&root, &format!("etc/{f}"), "old\n");
        w(&root, &format!("etc/._cfg0000_{f}"), "new\n");
    }
    root
}

fn answers(root: &Path, letters: &str) -> (u8, String, String) {
    on(root, &["dispatch-conf", &format!("--answers={letters}")])
}

#[test]
fn dispatch_ask_use_new_replaces_and_archives() {
    let root = itree("dc-ask-u");
    let (rc, out, _) = answers(&root, "uuu");
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("-old") && out.contains("+new"), "{out}");
    for f in ["a", "b", "c"] {
        assert_eq!(r(&root, &format!("etc/{f}")), "new\n");
        assert_eq!(r(&root, &format!("etc/config-archive/etc/{f}")), "old\n");
        assert_eq!(
            r(&root, &format!("etc/config-archive/etc/{f}.dist")),
            "new\n"
        );
        assert!(!root.join(format!("etc/._cfg0000_{f}")).exists());
    }
}

#[test]
fn dispatch_ask_zap_removes_update_and_keeps_target() {
    let root = itree("dc-ask-z");
    let (rc, out, _) = answers(&root, "zzz");
    assert_eq!(rc, 0, "{out}");
    for f in ["a", "b", "c"] {
        assert_eq!(r(&root, &format!("etc/{f}")), "old\n");
        assert!(!root.join(format!("etc/._cfg0000_{f}")).exists());
    }
    assert!(!root.join("etc/config-archive").exists());
}

#[test]
fn dispatch_ask_skip_leaves_everything() {
    let root = itree("dc-ask-s");
    let before = snapshot(&root);
    let (rc, out, _) = answers(&root, "sns");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(snapshot(&root), before);
    assert!(out.contains("pending: /etc/a"), "{out}");
}

#[test]
fn dispatch_ask_quit_stops_before_later_files() {
    let root = itree("dc-ask-q");
    let (rc, out, _) = answers(&root, "uqu");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/a"), "new\n");
    assert_eq!(r(&root, "etc/b"), "old\n");
    assert_eq!(r(&root, "etc/c"), "old\n");
    assert!(root.join("etc/._cfg0000_b").exists());
    assert!(root.join("etc/._cfg0000_c").exists());
    assert!(out.contains("pending: /etc/c"), "{out}");
}

#[test]
fn dispatch_ask_eof_leaves_all_pending() {
    let root = itree("dc-ask-eof");
    let before = snapshot(&root);
    let (rc, _, _) = answers(&root, "");
    assert_eq!(rc, 0);
    assert_eq!(snapshot(&root), before);
}

#[test]
fn dispatch_ask_merge_and_edit_are_not_implemented() {
    let root = itree("dc-ask-me");
    let (_, out, _) = answers(&root, "mez");
    assert!(out.contains("merge is not implemented"), "{out}");
    assert!(out.contains("edit is not implemented"), "{out}");
    assert_eq!(r(&root, "etc/a"), "old\n");
    assert!(!root.join("etc/._cfg0000_a").exists());
}

#[test]
fn dispatch_without_terminal_writes_nothing_and_hints() {
    let root = itree("dc-noterm");
    let before = snapshot(&root);
    let (rc, out, err) = on(&root, &["dispatch-conf"]);
    assert_eq!(rc, 0, "{out}");
    assert!(err.contains("--auto"), "{err}");
    assert_eq!(snapshot(&root), before);
}
