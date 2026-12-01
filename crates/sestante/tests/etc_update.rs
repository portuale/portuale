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
    // $CONFIG_PROTECT_MASK is merged with --protect-mask: the settings dump
    // shows the mask the scan actually uses, and the scan honours it.
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_sestante"))
        .arg("etc-update")
        .arg("--root")
        .arg(&root)
        .arg("-v")
        .arg("/etc")
        .env("CONFIG_PROTECT_MASK", "/etc/conf.d")
        .env_remove("CONFIG_PROTECT")
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    let (eout, eerr) = (
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr),
    );
    assert!(eerr.contains("protect-mask=/etc/conf.d"), "{eerr}");
    assert!(eout.contains("masked: /etc/conf.d/net"), "{eout}");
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
        "archive-dir=/var/arch\nreplace-unmodified=yes\nauto-merge=no\nuse-rcs=no\n",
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
fn dispatch_use_rcs_is_refused() {
    // Behaviour source: dispatch-conf.conf use-rcs (the original shells
    // out to rcs/ci/co; this port keeps a plain archive, so use-rcs=yes is
    // a hard error).
    let root = dtree("dc-rcs");
    w(&root, "etc/dispatch-conf.conf", "use-rcs=yes\n");
    let before = snapshot(&root);
    let (rc, _, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("rcs is not supported"), "{err}");
    assert_eq!(snapshot(&root), before);
}

/// A CVS keyword change with comment merging off, so only the
/// `replace-cvs` rule can apply (the comment lines would also match the
/// whitespace rule).
fn ctree(name: &str, conf: &str) -> PathBuf {
    let root = support::scratch(name);
    w(&root, "etc/pkg", "a=1\n# $Header: foo $\n# $Id: foo $\n");
    w(
        &root,
        "etc/._cfg0000_pkg",
        "a=1\n# $Header: bar $\n# $Id: bar $\n",
    );
    w(&root, "etc/dispatch-conf.conf", conf);
    root
}

#[test]
fn dispatch_auto_merges_cvs_keyword_changes() {
    // Behaviour source: dispatch-conf.conf "replace-cvs ... yes" (the
    // default); auto-merge=no isolates the CVS rule from the whitespace one.
    let root = ctree("dc-cvs", "auto-merge=no\n");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/pkg"), "a=1\n# $Header: bar $\n# $Id: bar $\n");
    assert!(!root.join("etc/._cfg0000_pkg").exists());
    assert!(out.contains("merged: /etc/pkg"), "{out}");
}

#[test]
fn dispatch_auto_keeps_cvs_changes_when_refused() {
    // Behaviour source: dispatch-conf.conf, replace-cvs=no.
    let root = ctree("dc-nocvs", "auto-merge=no\nreplace-cvs=no\n");
    let before = snapshot(&root);
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(snapshot(&root), before);
    assert!(out.contains("pending: /etc/pkg"), "{out}");
}

/// An update identical to the archived .dist with a modified current file.
fn ptree(name: &str, conf: &str) -> PathBuf {
    let root = support::scratch(name);
    w(&root, "etc/real", "old\n");
    w(&root, "etc/._cfg0000_real", "new\n");
    w(&root, "etc/config-archive/etc/real.dist", "new\n");
    w(&root, "etc/dispatch-conf.conf", conf);
    root
}

#[test]
fn dispatch_auto_ignores_previously_merged() {
    // Behaviour source: dispatch-conf.conf "ignore-previously-merged": the
    // update matches the archived .dist, so it is dropped even though the
    // current file differs.
    let root = ptree("dc-prev", "ignore-previously-merged=yes\n");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/real"), "old\n");
    assert!(!root.join("etc/._cfg0000_real").exists());
    assert!(out.contains("removed: /etc/real"), "{out}");
}

#[test]
fn dispatch_auto_keeps_previously_merged_by_default() {
    // Behaviour source: dispatch-conf.conf, ignore-previously-merged=no.
    let root = ptree("dc-prev-off", "");
    let before = snapshot(&root);
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(snapshot(&root), before);
    assert!(out.contains("pending: /etc/real"), "{out}");
}

#[test]
fn dispatch_auto_writes_log_file() {
    // Behaviour source: dispatch-conf.conf "log-file" (the original logs
    // the diff of each replacement; here it is the shown diff, not diff -Nu).
    let root = support::scratch("dc-log");
    w(&root, "etc/real", "old\n");
    w(&root, "etc/._cfg0000_real", "new\n");
    w(&root, "etc/config-archive/etc/real.dist", "old\n");
    w(
        &root,
        "etc/dispatch-conf.conf",
        "replace-unmodified=yes\nlog-file=/var/log/dc.log\n",
    );
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/real"), "new\n");
    let log = r(&root, "var/log/dc.log");
    assert!(log.contains("--- /etc/real"), "{log}");
    assert!(log.contains("-old") && log.contains("+new"), "{log}");
}

#[test]
fn dispatch_auto_refuses_log_symlink_escape() {
    // Behaviour source: dispatch-conf.conf "log-file" (the log must stay
    // below --root; an append-open would follow a symlinked final component
    // outside it, so the path is refused before the target moves).
    let root = support::scratch("dc-loglink");
    let outside = support::scratch("dc-loglink-outside");
    w(&root, "etc/real", "a=1\n");
    w(&root, "etc/._cfg0000_real", "a=1\n# note\n");
    w(&outside, "marker", "untouched\n");
    fs::create_dir_all(root.join("var/log")).unwrap();
    symlink(outside.join("marker"), root.join("var/log/dc.log")).unwrap();
    w(
        &root,
        "etc/dispatch-conf.conf",
        "log-file=/var/log/dc.log\n",
    );
    let (rc, _, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("log file leaves the root"), "{err}");
    assert_eq!(r(&root, "etc/real"), "a=1\n");
    assert!(root.join("etc/._cfg0000_real").exists());
    assert_eq!(r(&outside, "marker"), "untouched\n");
}

#[test]
fn dispatch_auto_log_file_is_private() {
    // Behaviour source: dispatch-conf.conf "log-file" (created mode 0600,
    // like the original's umask 077 session log).
    let root = support::scratch("dc-logmode");
    w(&root, "etc/real", "a=1\n");
    w(&root, "etc/._cfg0000_real", "a=1\n# note\n");
    w(
        &root,
        "etc/dispatch-conf.conf",
        "log-file=/var/log/dc.log\n",
    );
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(
        fs::metadata(root.join("var/log/dc.log"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

/// A frozen target beside a normal one.
fn ftree(name: &str) -> PathBuf {
    let root = support::scratch(name);
    w(&root, "etc/pinned", "old\n");
    w(&root, "etc/._cfg0000_pinned", "new\n");
    w(&root, "etc/normal", "old\n");
    w(&root, "etc/._cfg0000_normal", "new\n");
    w(
        &root,
        "etc/dispatch-conf.conf",
        "frozen-files=/etc/pinned\n",
    );
    root
}

#[test]
fn dispatch_auto_zaps_frozen() {
    // Behaviour source: dispatch-conf.conf "frozen-files" (automatically
    // zapped and reported, never asked).
    let root = ftree("dc-frozen");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/pinned"), "old\n");
    assert!(!root.join("etc/._cfg0000_pinned").exists());
    assert!(out.contains("removed: /etc/pinned"), "{out}");
    assert!(out.contains("pending: /etc/normal"), "{out}");
    assert!(out.contains("automatically zapped"), "{out}");
    assert!(out.contains("'/etc/pinned'"), "{out}");
    assert!(!root.join("etc/config-archive").exists());
}

#[test]
fn dispatch_ask_frozen_needs_no_answer() {
    // Behaviour source: dispatch-conf.conf "frozen-files" (the frozen target
    // is zapped without a prompt, so the one answer goes to the other file).
    let root = ftree("dc-frozen-ask");
    let (rc, out, _) = answers(&root, "u");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/pinned"), "old\n");
    assert!(!root.join("etc/._cfg0000_pinned").exists());
    assert_eq!(r(&root, "etc/normal"), "new\n");
    assert!(out.contains("automatically zapped"), "{out}");
}

/// A merge stub writing fixed content (its first argument is the output):
/// the merged file differs from both inputs, so each step is visible.
fn mtree(name: &str, extra_conf: &str) -> PathBuf {
    let root = support::scratch(name);
    w(&root, "etc/f", "old\n");
    w(&root, "etc/._cfg0000_f", "new\n");
    let stub = root.join("bin/merge.sh");
    fs::create_dir_all(stub.parent().unwrap()).unwrap();
    fs::write(&stub, "#!/bin/sh\nprintf 'merged\\n' > \"$1\"\n").unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    w(
        &root,
        "etc/dispatch-conf.conf",
        &format!(
            "merge=\"'{}' '%s' '%s' '%s'\"\n{extra_conf}",
            stub.display()
        ),
    );
    root
}

#[test]
fn dispatch_ask_merge_then_use_merged() {
    // Behaviour source: dispatch-conf "m merge" + "u use-new" (u installs
    // the merged file and drops the update; .dist keeps the distributed
    // update, like the original's file_archive of newconf).
    let root = mtree("dc-ask-mu", "");
    let (rc, out, _) = answers(&root, "mu");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/f"), "merged\n");
    assert!(!root.join("etc/._cfg0000_f").exists());
    assert!(!root.join("etc/._mrg0000_f").exists());
    assert_eq!(r(&root, "etc/config-archive/etc/f"), "old\n");
    assert_eq!(r(&root, "etc/config-archive/etc/f.dist"), "new\n");
    assert!(out.contains("merged: /etc/f"), "{out}");
}

#[test]
fn dispatch_auto_keeps_user_merge() {
    // Behaviour source: dispatch-conf.conf "replace-unmodified" with .dist
    // holding what the package shipped. After m-then-u the target is the
    // user merge; when the same version is re-emerged, --auto must leave it
    // pending instead of silently overwriting the merge.
    let root = mtree("dc-merge-keep", "replace-unmodified=yes\n");
    let (rc, _, _) = answers(&root, "mu");
    assert_eq!(rc, 0);
    assert_eq!(r(&root, "etc/f"), "merged\n");
    w(&root, "etc/._cfg0001_f", "new\n");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/f"), "merged\n");
    assert!(root.join("etc/._cfg0001_f").exists());
    assert!(out.contains("pending: /etc/f"), "{out}");
}

#[test]
fn dispatch_ask_merge_toggle_look_use() {
    // Behaviour source: dispatch-conf "l look-merge" (the update against
    // the merged one, once) and "t toggle-merge" (the u then installs the
    // update, and the unused merged file is dropped).
    let root = mtree("dc-ask-mltu", "");
    let (rc, out, _) = answers(&root, "mltu");
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("-new"), "{out}");
    assert!(out.contains("+merged"), "{out}");
    assert_eq!(r(&root, "etc/f"), "new\n");
    assert!(!root.join("etc/._cfg0000_f").exists());
    assert!(!root.join("etc/._mrg0000_f").exists());
    assert_eq!(r(&root, "etc/config-archive/etc/f.dist"), "new\n");
}

#[test]
fn dispatch_ask_merge_keeps_update_mode() {
    // Behaviour source: dispatch-conf "m merge" (the merged file takes the
    // update's mode and owner, like the original's chmod/chown).
    let root = mtree("dc-ask-mmode", "");
    fs::set_permissions(
        root.join("etc/._cfg0000_f"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    let (rc, _, _) = answers(&root, "mq");
    assert_eq!(rc, 0);
    assert_eq!(r(&root, "etc/._mrg0000_f"), "merged\n");
    assert_eq!(
        fs::metadata(root.join("etc/._mrg0000_f"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
}

#[test]
fn dispatch_ask_merge_failure_asks_again() {
    // Behaviour source: dispatch-conf "Failure running 'merge' command".
    let root = support::scratch("dc-ask-mfail");
    w(&root, "etc/f", "old\n");
    w(&root, "etc/._cfg0000_f", "new\n");
    w(
        &root,
        "etc/dispatch-conf.conf",
        "merge=\"exit 2 '%s' '%s' '%s'\"\n",
    );
    let (rc, out, _) = answers(&root, "mz");
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("Failure running 'merge' command"), "{out}");
    assert_eq!(r(&root, "etc/f"), "old\n");
    assert!(!root.join("etc/._cfg0000_f").exists());
}

#[test]
fn dispatch_ask_look_without_merge() {
    // Behaviour source: dispatch-conf "l look-merge" with no merged file.
    let root = support::scratch("dc-ask-l");
    w(&root, "etc/f", "old\n");
    w(&root, "etc/._cfg0000_f", "new\n");
    let (rc, out, _) = answers(&root, "lu");
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("there is no merged file yet"), "{out}");
    assert_eq!(r(&root, "etc/f"), "new\n");
}

#[test]
fn dispatch_ask_edit_then_use() {
    // Behaviour source: dispatch-conf "e edit-new" ($EDITOR runs on the
    // update, then the prompt asks again over the edited content).
    let root = support::scratch("dc-ask-e");
    w(&root, "etc/f", "old\n");
    w(&root, "etc/._cfg0000_f", "new\n");
    let editor = root.join("bin/edit.sh");
    fs::create_dir_all(editor.parent().unwrap()).unwrap();
    fs::write(&editor, "#!/bin/sh\nprintf 'edited\\n' >> \"$1\"\n").unwrap();
    fs::set_permissions(&editor, fs::Permissions::from_mode(0o755)).unwrap();
    unsafe { std::env::set_var("EDITOR", &editor) };
    let (rc, out, _) = answers(&root, "eu");
    unsafe { std::env::remove_var("EDITOR") };
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/f"), "new\nedited\n");
    assert_eq!(r(&root, "etc/config-archive/etc/f.dist"), "new\nedited\n");
    assert!(out.contains("[e]dit"), "{out}");
}

#[test]
fn dispatch_ask_help_names_merge_toggle_look_edit() {
    // Behaviour source: dispatch-conf "h help" (the answered prompt).
    let root = itree("dc-ask-h");
    let (_, out, _) = answers(&root, "huz");
    assert!(out.contains("[m]erge"), "{out}");
    assert!(out.contains("[t]oggle"), "{out}");
    assert!(out.contains("[l]ook-merge"), "{out}");
    assert!(out.contains("[e]dit"), "{out}");
    assert!(out.contains("merge the current and new files"), "{out}");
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

/// --verbose prints the effective settings without changing anything.
/// Behaviour source: host /usr/sbin/etc-update (sys-apps/portage-3.0.83-r1),
/// `-v|--verbose: Show settings and such along the way` (the `if ${VERBOSE}`
/// loop over the portage/cfg vars, stdout there; here stderr so stdout and
/// --json stay parseable). PMS: not relevant (no ebuild behaviour).
#[test]
fn verbose_reports_settings_and_changes_nothing() {
    let root = tree("eu-verbose");
    let before = snapshot(&root);
    let (rc_plain, out_plain, _) = on(&root, &["etc-update"]);
    assert_eq!(rc_plain, 0, "{out_plain}");
    assert!(out_plain.contains("pending:"), "{out_plain}");
    let (rc, out, err) = on(&root, &["etc-update", "-v"]);
    assert_eq!(rc, rc_plain);
    assert_eq!(out, out_plain);
    assert!(err.contains("root="), "{err}");
    assert!(err.contains("scan="), "{err}");
    assert!(err.contains("protect-mask="), "{err}");
    assert!(err.contains("mode=list"), "{err}");
    assert!(err.contains("pending=3"), "{err}");
    // --json keeps stdout pure JSON lines: the settings dump goes to stderr.
    let (rc, out, err) = on(&root, &["etc-update", "--json", "-v"]);
    assert_eq!(rc, 0, "{err}");
    assert!(err.contains("mode=list"), "{err}");
    assert!(err.contains("pending=3"), "{err}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), 3, "{out}");
    assert!(
        lines
            .iter()
            .all(|l| l.starts_with("{\"status\":\"pending\"") && l.ends_with('}')),
        "{out}"
    );
    assert_eq!(snapshot(&root), before);
    let (rc, _, err) = on(&root, &["etc-update", "--verbose", "--automode", "-7"]);
    assert_eq!(rc, 0, "{err}");
    assert!(err.contains("mode=discard"), "{err}");
    assert!(!root.join("etc/._cfg0000_fstab").exists());
}

/// Hidden directories are not entered during the recursion, like the
/// original's `find ... -name '.*' -type d -prune`; a hidden directory named
/// as a scan path is still scanned (the prune is not applied to the start).
/// Behaviour source: host /usr/sbin/etc-update (sys-apps/portage-3.0.83-r1),
/// `scan()` find_opts. PMS: not relevant (no ebuild behaviour).
#[test]
fn hidden_dirs_are_not_entered() {
    let root = support::scratch("eu-hidden");
    w(&root, "etc/.git/._cfg0000_config", "new\n");
    w(&root, "etc/.git/config", "old\n");
    let before = snapshot(&root);
    let (rc, out, _) = on(&root, &["etc-update"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    // dispatch-conf shares cfgprotect::scan, so it prunes the same way.
    let (rc, out, _) = on(&root, &["dispatch-conf", "--list"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    // An explicitly named hidden directory is scanned.
    let (rc, out, _) = on(&root, &["etc-update", "/etc/.git"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("pending: /etc/.git/config"), "{out}");
    let (rc, _, _) = on(&root, &["etc-update", "--automode", "-3"]);
    assert_eq!(rc, 1);
    assert_eq!(snapshot(&root), before);
}
