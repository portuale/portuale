//! `etc-update` and `dispatch-conf` on hand-built config trees.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::ops::Deref;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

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

/// A root whose `/etc/portage` is an absolute link into `/.gentoo`.
fn linked_tree(name: &str) -> PathBuf {
    let root = support::scratch(name);
    w(&root, ".gentoo/etc/portage/make.conf", "old\n");
    w(&root, ".gentoo/etc/portage/._cfg0000_make.conf", "new\n");
    fs::create_dir_all(root.join("etc")).unwrap();
    symlink("/.gentoo/etc/portage", root.join("etc/portage")).unwrap();
    root
}

#[test]
fn a_linked_directory_is_scanned_inside_the_root() {
    let root = linked_tree("eu-linked");
    let (rc, out, err) = on(&root, &["etc-update"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        out.contains("pending: /etc/portage/make.conf: ._cfg0000_make.conf"),
        "{out}"
    );
    let (rc, out, _) = on(&root, &["etc-update", "--automode", "-3"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, ".gentoo/etc/portage/make.conf"), "new\n");
    assert_eq!(
        fs::read_link(root.join("etc/portage")).unwrap(),
        Path::new("/.gentoo/etc/portage")
    );
}

#[test]
fn a_file_reached_twice_is_listed_once_and_loops_end() {
    let root = linked_tree("eu-loops");
    w(&root, "etc/sub/x", "x\n");
    w(&root, "etc/sub/._cfg0000_x", "y\n");
    w(&root, "usr/._cfg0000_far", "far\n");
    for (text, link) in [
        ("sub", "etc/alias"),
        ("/etc/portage", "etc/again"),
        (".", "etc/self"),
        ("..", "etc/sub/up"),
        ("/", "etc/slash"),
        ("../..", "etc/climb"),
        ("loop", "etc/loop"),
    ] {
        symlink(text, root.join(link)).unwrap();
    }
    fs::create_dir_all(root.join("opt/a")).unwrap();
    fs::create_dir_all(root.join("opt/b")).unwrap();
    symlink("/opt/a", root.join("etc/a")).unwrap();
    symlink("../b", root.join("opt/a/b")).unwrap();
    symlink("../a", root.join("opt/b/a")).unwrap();
    let (rc, out, err) = on(&root, &["etc-update", "/etc", "/etc/portage"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(out.lines().count(), 2, "{out}");
    assert!(out.contains("/etc/sub/x:"), "{out}");
    assert!(out.contains("/etc/portage/make.conf:"), "{out}");
}

#[test]
fn a_linked_directory_cannot_leave_the_root() {
    let root = support::scratch("eu-climb");
    let outside = support::scratch("eu-climb-outside");
    w(&outside, "._cfg0000_x", "pwn\n");
    fs::create_dir_all(root.join("etc")).unwrap();
    let climb = Path::new("../..").join(outside.file_name().unwrap());
    symlink(climb, root.join("etc/climb")).unwrap();
    symlink(&outside, root.join("etc/abs")).unwrap();
    let before = snapshot(&outside);
    let (rc, out, _) = on(&root, &["etc-update", "--automode", "-3"]);
    assert_eq!(rc, 1, "{out}");
    assert_eq!(snapshot(&outside), before);
}

#[test]
fn a_hidden_linked_directory_is_not_entered() {
    let root = support::scratch("eu-hidden-link");
    w(&root, "store/._cfg0000_x", "y\n");
    fs::create_dir_all(root.join("etc")).unwrap();
    symlink("/store", root.join("etc/.hidden")).unwrap();
    let (rc, out, _) = on(&root, &["etc-update"]);
    assert_eq!(rc, 1, "{out}");
}

#[test]
fn a_mask_applies_below_a_linked_directory() {
    let root = linked_tree("eu-linkmask");
    let (rc, out, _) = on(
        &root,
        &["etc-update", "-p", "--protect-mask=/etc/portage", "/etc"],
    );
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, ".gentoo/etc/portage/make.conf"), "new\n");
}

#[test]
fn links_never_leave_the_root() {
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
    assert_eq!(rc, 0, "{out}");
    assert!(!err.contains("symbolic link"), "{err}");
    // the link itself is replaced; the file it pointed at is never written
    assert_eq!(snapshot(&outside), before);
    assert!(
        !fs::symlink_metadata(root.join("etc/viasym"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(r(&root, "etc/viasym"), "pwn\n");
    assert_eq!(r(&outside, "evil/x"), "mine\n");
    assert!(!root.join("etc/._cfg0000_viasym").exists());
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
    w(&root, "etc/dispatch-conf.conf", "replace-wscomments=yes\n");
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
        "archive-dir=/var/arch\nreplace-unmodified=yes\nreplace-wscomments=no\nuse-rcs=no\n",
    );
    // first a run that records the old file as .dist
    w(&root, "var/arch/etc/real.dist", "old\n");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    // unmodified: replaced although it is a real change
    assert_eq!(r(&root, "etc/real"), "new\n");
    assert_eq!(r(&root, "var/arch/etc/real"), "old\n");
    // replace-wscomments is off: the comment-only change is not applied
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

/// One target with three pending updates: the oldest equals the target, the
/// middle has a merged file, the newest differs.
fn three_updates(name: &str) -> PathBuf {
    let root = support::scratch(name);
    w(&root, "etc/three", "old\n");
    w(&root, "etc/._cfg0000_three", "old\n");
    w(&root, "etc/._cfg0001_three", "middle\n");
    w(&root, "etc/._mrg0001_three", "merged-middle\n");
    w(&root, "etc/._cfg0002_three", "newest\n");
    root
}

/// Serialises the tests that change `EDITOR`: the variable is process-wide
/// while these integration tests run on parallel threads.
static EDITOR_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Points `EDITOR` at a script for as long as the guard lives and restores the
/// previous value on drop, so a failed assertion cannot leak it into another
/// test.
struct EditorVar {
    previous: Option<std::ffi::OsString>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl EditorVar {
    fn set(path: &Path) -> EditorVar {
        let lock = EDITOR_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let previous = std::env::var_os("EDITOR");
        unsafe { std::env::set_var("EDITOR", path) };
        EditorVar {
            previous,
            _lock: lock,
        }
    }
}

impl Drop for EditorVar {
    fn drop(&mut self) {
        unsafe {
            match &self.previous {
                Some(v) => std::env::set_var("EDITOR", v),
                None => std::env::remove_var("EDITOR"),
            }
        }
    }
}

/// Portage `dispatch-conf` pre-applies every automatic rule before it
/// prompts (`f()`, lines 229-330, keeps only what needs a human; `grind`
/// prompts at line 343). Interactive mode therefore drops an update
/// identical to the target without reaching the prompt: `q` would quit if it
/// were asked.
// Portage: dispatch-conf, f
#[test]
fn dispatch_ask_identical_update_needs_no_answer() {
    let root = support::scratch("dc-ask-identical");
    w(&root, "etc/ident", "same\n");
    w(&root, "etc/._cfg0000_ident", "same\n");
    let (rc, out, _) = answers(&root, "q");
    assert_eq!(rc, 0, "{out}");
    assert!(!out.contains("+++ /etc/"), "{out}");
    assert!(out.contains("removed: /etc/ident"), "{out}");
    assert!(!root.join("etc/._cfg0000_ident").exists());
}

/// A CVS-keyword-only update is replaced before the prompt (`f()`'s
/// `same_cvs`, lines 277-290).
// Portage: dispatch-conf, f
#[test]
fn dispatch_ask_cvs_only_update_needs_no_answer() {
    let root = support::scratch("dc-ask-cvs");
    w(&root, "etc/cvs", "a\n# $Header: old\n");
    w(&root, "etc/._cfg0000_cvs", "a\n# $Header: new\n");
    let (rc, out, _) = answers(&root, "q");
    assert_eq!(rc, 0, "{out}");
    assert!(!out.contains("+++ /etc/"), "{out}");
    assert_eq!(r(&root, "etc/cvs"), "a\n# $Header: new\n");
    assert!(out.contains("merged: /etc/cvs"), "{out}");
}

/// A trivial (comment/whitespace-only) update is replaced before the prompt
/// (`f()`'s `replace-wscomments`, lines 291-311).
// Portage: dispatch-conf, f
#[test]
fn dispatch_ask_trivial_update_needs_no_answer() {
    let root = support::scratch("dc-ask-trivial");
    w(&root, "etc/triv", "a=1\n");
    w(&root, "etc/._cfg0000_triv", "a=1\n# note\n");
    w(&root, "etc/dispatch-conf.conf", "replace-wscomments=yes\n");
    let (rc, out, _) = answers(&root, "q");
    assert_eq!(rc, 0, "{out}");
    assert!(!out.contains("+++ /etc/"), "{out}");
    assert_eq!(r(&root, "etc/triv"), "a=1\n# note\n");
    assert!(out.contains("merged: /etc/triv"), "{out}");
}

/// Three updates of one target: only the newest `._cfgNNNN_` counts, and the
/// older ones (with their `._mrg`) are deleted before any rule runs
/// (`massage()`, lines 504-536). Interactive mode asks once; `u` installs
/// the newest.
// Portage: dispatch-conf, massage
#[test]
fn only_the_newest_update_counts() {
    let root = three_updates("dc-newest-ask");
    let (rc, out, _) = answers(&root, "u");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/three"), "newest\n");
    for old in [
        "etc/._cfg0000_three",
        "etc/._cfg0001_three",
        "etc/._mrg0001_three",
        "etc/._cfg0002_three",
    ] {
        assert!(!root.join(old).exists(), "{old} must be gone");
    }
    assert_eq!(out.matches("merged: /etc/three").count(), 1, "{out}");
    assert!(out.contains("merged: /etc/three"), "{out}");
}

/// `--auto` on the same tree leaves only the newest update pending; the older
/// two are gone.
// Portage: dispatch-conf, massage
#[test]
fn only_the_newest_update_is_pending_under_auto() {
    let root = three_updates("dc-newest-auto");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/three"), "old\n");
    assert!(!root.join("etc/._cfg0000_three").exists());
    assert!(!root.join("etc/._cfg0001_three").exists());
    assert!(!root.join("etc/._mrg0001_three").exists());
    assert!(root.join("etc/._cfg0002_three").exists());
    assert!(
        out.contains("pending: /etc/three: ._cfg0002_three"),
        "{out}"
    );
}

/// `--list` reports only the newest update and deletes nothing.
// Portage: dispatch-conf, massage
#[test]
fn list_names_only_the_newest_and_deletes_nothing() {
    let root = three_updates("dc-newest-list");
    let before = snapshot(&root);
    let (rc, out, _) = on(&root, &["dispatch-conf", "--list"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(snapshot(&root), before);
    assert!(
        out.contains("pending: /etc/three: ._cfg0002_three"),
        "{out}"
    );
    assert!(!out.contains("_cfg0000_"), "{out}");
}

/// A newest update identical to the target is dropped without a prompt, and
/// the older updates are gone with it (`massage()` then `f()`'s identical
/// branch).
// Portage: dispatch-conf, massage / f
#[test]
fn newest_identical_drops_all() {
    let root = support::scratch("dc-newest-same");
    w(&root, "etc/three", "old\n");
    w(&root, "etc/._cfg0000_three", "different\n");
    w(&root, "etc/._cfg0001_three", "old\n");
    let (rc, out, _) = answers(&root, "q");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/three"), "old\n");
    assert!(!root.join("etc/._cfg0000_three").exists());
    assert!(!root.join("etc/._cfg0001_three").exists());
    assert!(!out.contains("+++ /etc/"), "{out}");
    assert!(out.contains("removed: /etc/three"), "{out}");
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
    // default); replace-wscomments=no isolates the CVS rule from the whitespace one.
    let root = ctree("dc-cvs", "replace-wscomments=no\n");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/pkg"), "a=1\n# $Header: bar $\n# $Id: bar $\n");
    assert!(!root.join("etc/._cfg0000_pkg").exists());
    assert!(out.contains("merged: /etc/pkg"), "{out}");
}

#[test]
fn dispatch_auto_keeps_cvs_changes_when_refused() {
    // Behaviour source: dispatch-conf.conf, replace-cvs=no.
    let root = ctree("dc-nocvs", "replace-wscomments=no\nreplace-cvs=no\n");
    let before = snapshot(&root);
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(snapshot(&root), before);
    assert!(out.contains("pending: /etc/pkg"), "{out}");
}

#[test]
fn dispatch_auto_requires_the_cvs_comment_prefix() {
    // Behaviour source: Portage 3.0.83 dispatch-conf, `f` line 278
    // (`cvs_header = re.compile("# [$]Header:")`): only the comment form
    // counts, not a config value that happens to contain the keyword.
    let root = support::scratch("dc-cvs-prefix");
    w(
        &root,
        "etc/pkg",
        "key=$Header: foo $\nother=1 # $Header: foo $\n",
    );
    w(
        &root,
        "etc/._cfg0000_pkg",
        "key=$Header: bar $\nother=1 # $Header: bar $\n",
    );
    w(&root, "etc/dispatch-conf.conf", "replace-wscomments=no\n");
    let before = snapshot(&root);
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(snapshot(&root), before);
    assert!(out.contains("pending: /etc/pkg"), "{out}");
}

#[test]
fn dispatch_auto_merges_a_header_comment() {
    // Behaviour source: Portage 3.0.83 dispatch-conf, `f` lines 275-280:
    // the `# $Header:` comment form is the CVS rule. replace-wscomments=no isolates
    // it from the whitespace one.
    let root = support::scratch("dc-cvs-header");
    w(&root, "etc/pkg", "a=1\n# $Header: foo $\n");
    w(&root, "etc/._cfg0000_pkg", "a=1\n# $Header: bar $\n");
    w(&root, "etc/dispatch-conf.conf", "replace-wscomments=no\n");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/pkg"), "a=1\n# $Header: bar $\n");
    assert!(!root.join("etc/._cfg0000_pkg").exists());
    assert!(out.contains("merged: /etc/pkg"), "{out}");
}

#[test]
fn dispatch_auto_merges_an_id_comment() {
    // Behaviour source: dispatch-conf.conf line 45 ("Header or Id"). Portage
    // 3.0.83 `f` only matches `# $Header:`, so accepting `# $Id:` is a
    // deliberate, documented difference.
    let root = support::scratch("dc-cvs-id");
    w(&root, "etc/pkg", "a=1\n# $Id: foo $\n");
    w(&root, "etc/._cfg0000_pkg", "a=1\n# $Id: bar $\n");
    w(&root, "etc/dispatch-conf.conf", "replace-wscomments=no\n");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/pkg"), "a=1\n# $Id: bar $\n");
    assert!(!root.join("etc/._cfg0000_pkg").exists());
    assert!(out.contains("merged: /etc/pkg"), "{out}");
}

#[test]
fn dispatch_auto_does_not_read_header_like_lines_as_cvs() {
    // Behaviour source: Portage 3.0.83 dispatch-conf, `f` line 275
    // (`^[+-][^\n+-].*$`) drops unified-diff `+++`/`---` headers. This diff
    // has no headers, so a changed line whose text begins with `++`/`--` is
    // a real change; skipping it like a header would install the update.
    let root = support::scratch("dc-cvs-headerlike");
    w(&root, "etc/pkg", "# $Header: foo $\n-- keep\n");
    w(&root, "etc/._cfg0000_pkg", "# $Header: bar $\n++ keep\n");
    w(&root, "etc/dispatch-conf.conf", "replace-wscomments=no\n");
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
        "log-file=/var/log/dc.log\nreplace-wscomments=yes\n",
    );
    let (rc, _, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("log file leaves the root"), "{err}");
    assert_eq!(r(&root, "etc/real"), "a=1\n");
    assert!(root.join("etc/._cfg0000_real").exists());
    assert_eq!(r(&outside, "marker"), "untouched\n");
}

/// A refused log leaves nothing behind: the log is validated before the
/// current file is archived, not only before the target moves.
///
/// Portage: `dispatch-conf` (3.0.83), `dispatch.grind` lines 128-136 — the log
/// is opened (and truncated) at session start, before the scan and before `f`
/// archives anything (lines 229-241). Here a log whose parent directory is a
/// symlink out of the root is refused with the target, the update, the archive
/// and the outside tree untouched.
#[test]
fn dispatch_log_refusal_precedes_the_archive() {
    let root = support::scratch("dc-log-order");
    let outside = support::scratch("dc-log-order-outside");
    w(&root, "etc/real", "a=1\n");
    w(&root, "etc/._cfg0000_real", "a=1\n# note\n");
    w(&outside, "marker", "untouched\n");
    fs::create_dir_all(root.join("var")).unwrap();
    symlink(&outside, root.join("var/log")).unwrap();
    w(
        &root,
        "etc/dispatch-conf.conf",
        "log-file=/var/log/dc.log\nreplace-wscomments=yes\n",
    );
    let (rc, _, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("log file leaves the root"), "{err}");
    assert_eq!(r(&root, "etc/real"), "a=1\n");
    assert!(root.join("etc/._cfg0000_real").exists());
    assert!(!root.join("etc/config-archive").exists());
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
        "log-file=/var/log/dc.log\nreplace-wscomments=yes\n",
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

/// Keeps one log file across sessions: a later run appends instead of
/// truncating, no `.old` copy is made, and a run with nothing pending leaves
/// the file untouched.
///
/// Portage: dispatch-conf (3.0.83), `dispatch.grind`: a regular `log-file` is
/// copied to `log-file.old` and then truncated at session start. This port
/// appends by decision, so a session never destroys earlier entries.
#[test]
fn dispatch_auto_appends_to_the_log_across_sessions() {
    let root = support::scratch("dc-log-append");
    w(&root, "etc/real", "old\n");
    w(&root, "etc/._cfg0000_real", "one\n");
    w(&root, "etc/config-archive/etc/real.dist", "old\n");
    w(
        &root,
        "etc/dispatch-conf.conf",
        "replace-unmodified=yes\nlog-file=/var/log/dc.log\n",
    );
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/real"), "one\n");

    w(&root, "etc/._cfg0000_real", "two\n");
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/real"), "two\n");

    let log = r(&root, "var/log/dc.log");
    assert_eq!(log.matches("--- /etc/real").count(), 2, "{log}");
    assert!(log.contains("+one"), "{log}");
    assert!(log.contains("+two"), "{log}");
    assert!(!root.join("var/log/dc.log.old").exists());

    // Nothing pending: exits 0 and the log is not opened, so it is not
    // truncated either.
    let (rc, _, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0);
    assert_eq!(r(&root, "var/log/dc.log"), log);
    assert!(!root.join("var/log/dc.log.old").exists());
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
fn a_frozen_name_holds_through_a_linked_directory() {
    let root = linked_tree("dc-frozen-link");
    w(
        &root,
        "etc/dispatch-conf.conf",
        "frozen-files=/etc/portage/make.conf\n",
    );
    let (rc, out, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("removed: /etc/portage/make.conf"), "{out}");
    assert_eq!(r(&root, ".gentoo/etc/portage/make.conf"), "old\n");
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

/// Plain `--list` never zaps, frozen or not: the frozen target is listed as
/// pending, no report appears, and nothing on disk changes.
///
/// Behaviour source: sestante's `--list` contract (lists and writes nothing;
/// the frozen branch in `run` needs `--auto` or a keyboard). Portage has no
/// `--list`; its frozen zap lives in the pre-pass `f`, `dispatch.grind`
/// lines 300-311, which has no listing counterpart.
#[test]
fn dispatch_list_leaves_frozen_targets_alone() {
    let root = ftree("dc-frozen-list");
    let before = snapshot(&root);
    let (rc, out, _) = on(&root, &["dispatch-conf", "--list"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("pending: /etc/pinned"), "{out}");
    assert!(out.contains("pending: /etc/normal"), "{out}");
    assert!(!out.contains("automatically zapped"), "{out}");
    assert_eq!(snapshot(&root), before);
}

/// A frozen path that had no update is not reported, and a run with nothing
/// pending prints no report at all.
///
/// Portage: `dispatch-conf` (3.0.83), `dispatch.grind` lines 442-448 — the
/// block prints only when `auto_zapped` is non-empty. Decision: keep the
/// silence; the report lists zaps, not configured frozen paths.
#[test]
fn dispatch_frozen_report_is_silent_when_nothing_was_zapped() {
    let root = support::scratch("dc-frozen-silent");
    w(&root, "etc/pinned", "old\n");
    w(&root, "etc/normal", "old\n");
    w(&root, "etc/._cfg0000_normal", "new\n");
    w(
        &root,
        "etc/dispatch-conf.conf",
        "frozen-files=/etc/pinned\n",
    );
    let (rc, out, _) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("pending: /etc/normal"), "{out}");
    assert!(!out.contains("automatically zapped"), "{out}");
    assert!(!out.contains("'/etc/pinned'"), "{out}");

    // The frozen path alone, with no update anywhere: nothing is zapped and
    // stdout stays empty (exit 0 with nothing pending).
    let empty = support::scratch("dc-frozen-silent-empty");
    w(&empty, "etc/pinned", "old\n");
    w(
        &empty,
        "etc/dispatch-conf.conf",
        "frozen-files=/etc/pinned\n",
    );
    let (rc, out, _) = on(&empty, &["dispatch-conf", "--auto"]);
    assert_eq!((rc, out.as_str()), (0, ""));
}

/// `--json` keeps the frozen report out of stdout: the zaps still appear as
/// JSON lines, but the human "automatically zapped" block is suppressed so
/// stdout stays one JSON object per line.
///
/// Behaviour source: sestante's `--json` contract (stdout is JSON lines only;
/// `common.rs`), applied to the frozen report in `run` (the block is gated on
/// `!as_json`). Portage has no `--json`.
#[test]
fn dispatch_json_omits_the_frozen_report() {
    let root = ftree("dc-frozen-json");
    let (rc, out, err) = on(&root, &["dispatch-conf", "--auto", "--json"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(r(&root, "etc/pinned"), "old\n");
    assert!(!root.join("etc/._cfg0000_pinned").exists());
    assert!(out.contains("\"status\":\"removed\""), "{out}");
    assert!(out.contains("\"status\":\"pending\""), "{out}");
    assert!(!out.contains("automatically zapped"), "{out}");
    assert!(!out.contains("'/etc/pinned'"), "{out}");
    for line in out.lines() {
        assert!(line.starts_with('{') && line.ends_with('}'), "{line}");
    }
}

/// A merge stub writing fixed content (its first argument is the output):
/// the merged file differs from both inputs, so each step is visible.
fn mtree(name: &str, extra_conf: &str) -> PathBuf {
    let root = support::scratch(name);
    mtree_at(&root, extra_conf);
    root
}

/// The `mtree` files under an explicit directory.
fn mtree_at(root: &Path, extra_conf: &str) {
    w(root, "etc/f", "old\n");
    w(root, "etc/._cfg0000_f", "new\n");
    let stub = root.join("bin/merge.sh");
    fs::create_dir_all(stub.parent().unwrap()).unwrap();
    support::write_exec(&stub, "#!/bin/sh\nprintf 'merged\\n' > \"$1\"\n");
    w(
        root,
        "etc/dispatch-conf.conf",
        &format!(
            "merge=\"'{}' '%s' '%s' '%s'\"\n{extra_conf}",
            stub.display()
        ),
    );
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

/// A `._mrgNNNN_` file left by an earlier session is resumed: the walk starts
/// from it and `u` installs the merged bytes, while the archived `.dist` keeps
/// the distributed update.
///
/// Portage: `dispatch-conf` (3.0.83), `dispatch.grind` lines 346-349 — the
/// interactive loop starts a target from `mrgconf` when it exists. Decision:
/// resume the file as-is. Its regeneration is the archive pre-pass's `diff3`
/// (`dispatch_conf.file_archive`), which this port does not run interactively
/// and which would discard hand edits made through `m`/`e`.
#[test]
fn dispatch_ask_resumes_an_existing_merged_file() {
    let root = support::scratch("dc-ask-resume");
    w(&root, "etc/f", "old\n");
    w(&root, "etc/._cfg0000_f", "new\n");
    w(&root, "etc/._mrg0000_f", "kept-merge\n");
    let (rc, out, _) = answers(&root, "u");
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("+++ /etc/._mrg0000_f"), "{out}");
    assert_eq!(r(&root, "etc/f"), "kept-merge\n");
    assert!(!root.join("etc/._cfg0000_f").exists());
    assert!(!root.join("etc/._mrg0000_f").exists());
    assert_eq!(r(&root, "etc/config-archive/etc/f.dist"), "new\n");
}

/// A merged file that only repeats the update carries no merge: it is dropped
/// and the walk starts from the update instead.
///
/// Portage: `dispatch-conf` (3.0.83), `dispatch.grind` lines 246-253 — an
/// existing `mrgconf` identical to the new file is unlinked.
#[test]
fn dispatch_ask_drops_a_merged_file_that_repeats_the_update() {
    let root = support::scratch("dc-ask-dup-mrg");
    w(&root, "etc/f", "old\n");
    w(&root, "etc/._cfg0000_f", "new\n");
    w(&root, "etc/._mrg0000_f", "new\n");
    // Quitting right away still drops the redundant merge: the check happens
    // before the prompt, as in the original's pre-pass.
    let (rc, out, _) = answers(&root, "q");
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("+++ /etc/._cfg0000_f"), "{out}");
    assert!(!out.contains("._mrg0000_f"), "{out}");
    assert!(!root.join("etc/._mrg0000_f").exists());
    assert!(root.join("etc/._cfg0000_f").exists());
    assert_eq!(r(&root, "etc/f"), "old\n");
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

/// The original creates its merge scratch under a private 0700 directory
/// (`os.umask(0o077)` before `os.mkdir`); here the scratch is the file the
/// merge command writes, so it must be 0600 while it is being written.
///
/// Behaviour source: `dispatch-conf` (Portage 3.0.83), lines 66-85.
#[test]
fn dispatch_ask_merge_scratch_is_private() {
    let root = support::scratch("dc-ask-scratch");
    w(&root, "etc/f", "old\n");
    w(&root, "etc/._cfg0000_f", "new\n");
    let mode = root.join("scratch-mode");
    let stub = root.join("bin/merge.sh");
    fs::create_dir_all(stub.parent().unwrap()).unwrap();
    support::write_exec(
        &stub,
        format!(
            "#!/bin/sh\nprintf 'merged\\n' > \"$1\"\nstat -c '%a' \"$1\" > '{}'\n",
            mode.display()
        ),
    );
    w(
        &root,
        "etc/dispatch-conf.conf",
        &format!("merge=\"'{}' '%s' '%s' '%s'\"\n", stub.display()),
    );
    let (rc, out, _) = answers(&root, "mq");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "scratch-mode"), "600\n");
}

/// A session killed while the merge command ran leaves the scratch sibling
/// behind. The next zap of that update drops it with the merged file; the
/// original's `atexit` cleanup cannot run after a hard kill either, so this
/// is the equivalent moment.
///
/// Behaviour source: `dispatch-conf` (Portage 3.0.83), lines 89-93.
#[test]
fn dispatch_ask_zap_removes_a_stale_merge_scratch() {
    let root = mtree("dc-ask-stale", "");
    w(&root, "etc/._mrg0000_f.sestante-tmp", "half\n");
    let (rc, out, _) = answers(&root, "z");
    assert_eq!(rc, 0, "{out}");
    assert!(!root.join("etc/._mrg0000_f.sestante-tmp").exists());
    assert!(!root.join("etc/._cfg0000_f").exists());
}

/// A scratch root removed as root when the guard drops, so files the
/// `sudo` child leaves behind do not survive a failed test.
struct SudoScratch(portage_util::TempDir);

impl SudoScratch {
    fn new(name: &str) -> Self {
        let root = portage_util::TempDir::new(name);
        fs::create_dir_all(&root).unwrap();
        mtree_at(&root, "");
        Self(root)
    }
}

impl Deref for SudoScratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.0.path()
    }
}

impl Drop for SudoScratch {
    fn drop(&mut self) {
        let _ = Command::new("sudo")
            .args(["-n", "rm", "-rf"])
            .arg(self.0.path())
            .status();
    }
}

/// The original copies the current file's `security.selinux` label onto the
/// merged file when `selinux` is in `FEATURES`, and the later rename carries
/// it to the installed file. This port copies it whenever the current file
/// carries one. Setting a label needs CAP_SYS_ADMIN, so the built binary runs
/// through `sudo -n` and the test is skipped when that is unavailable.
///
/// Behaviour source: `dispatch-conf` (Portage 3.0.83), `copy_selinux_label`
/// at lines 452-475, called at lines 414-415.
#[test]
fn dispatch_ask_merge_copies_the_security_label() {
    fn can_sudo() -> bool {
        Command::new("sudo")
            .args(["-n", "true"])
            .status()
            .is_ok_and(|s| s.success())
    }
    fn label_of(path: &Path) -> String {
        let o = Command::new("getfattr")
            .args(["--only-values", "-n", "security.selinux"])
            .arg(path)
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }
    fn set_label(path: &Path, label: &str) -> bool {
        Command::new("sudo")
            .args(["-n", "setfattr", "-n", "security.selinux", "-v", label])
            .arg(path)
            .status()
            .is_ok_and(|s| s.success())
    }
    fn run(root: &Path, answers: &str) -> std::process::Output {
        Command::new("sudo")
            .arg("-n")
            .arg(env!("CARGO_BIN_EXE_sestante"))
            .args(["dispatch-conf", "--root"])
            .arg(root)
            .arg(format!("--answers={answers}"))
            .output()
            .unwrap()
    }

    if !can_sudo() {
        eprintln!("skipped: needs sudo -n");
        return;
    }
    let label = "system_u:object_r:etc_t:s0";
    // The target directory's filesystem (ZFS here) may refuse a
    // `security.selinux` label; the system temporary directory can hold it.
    let merge_root = SudoScratch::new("sestante-dispatch-label-m");
    if !set_label(&merge_root.join("etc/f"), label) {
        eprintln!("skipped: this filesystem cannot set security.selinux");
        return;
    }
    let merged = run(&merge_root, "mq");
    let merged_label = label_of(&merge_root.join("etc/._mrg0000_f"));

    let install_root = SudoScratch::new("sestante-dispatch-label-u");
    if set_label(&install_root.join("etc/f"), label) {
        let _ = run(&install_root, "mu");
    }
    let installed_label = label_of(&install_root.join("etc/f"));

    assert!(
        merged.status.success(),
        "{}{}",
        String::from_utf8_lossy(&merged.stdout),
        String::from_utf8_lossy(&merged.stderr)
    );
    assert_eq!(merged_label, label, "the merged file lost the label");
    assert_eq!(installed_label, label, "the installed file lost the label");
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

/// A merge template with the wrong number of `%s` is reported and the prompt
/// asks again; nothing is written.
///
/// Portage: `dispatch-conf` (3.0.83), `dispatch.grind` line 401 — the template
/// is formatted with exactly three values (output, current, new), so a wrong
/// count never reaches a merge. Here it is reported and the walk re-prompts
/// instead of aborting.
#[test]
fn dispatch_ask_bad_merge_template_asks_again() {
    let root = support::scratch("dc-ask-badtpl");
    w(&root, "etc/f", "old\n");
    w(&root, "etc/._cfg0000_f", "new\n");
    w(&root, "etc/dispatch-conf.conf", "merge=\"'%s' '%s'\"\n");
    let (rc, out, _) = answers(&root, "mz");
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains("bad merge command (want three %s: output, old, new)"),
        "{out}"
    );
    assert_eq!(out.matches("[u]se new").count(), 2, "{out}");
    assert_eq!(r(&root, "etc/f"), "old\n");
    assert!(!root.join("etc/._cfg0000_f").exists());
    assert!(!root.join("etc/._mrg0000_f").exists());
}

/// `t` with no merged file does nothing: the walk re-shows the update and the
/// next `u` installs it. No merged file appears.
///
/// Portage: `dispatch-conf` (3.0.83), `dispatch.grind` lines 389-394 — `t`
/// only switches when the merged file exists, else it continues the loop.
#[test]
fn dispatch_ask_toggle_without_merge_is_a_no_op() {
    let root = support::scratch("dc-ask-t");
    w(&root, "etc/f", "old\n");
    w(&root, "etc/._cfg0000_f", "new\n");
    let (rc, out, _) = answers(&root, "tu");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(out.matches("[u]se new").count(), 2, "{out}");
    assert!(!root.join("etc/._mrg0000_f").exists());
    assert_eq!(r(&root, "etc/f"), "new\n");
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
    support::write_exec(&editor, "#!/bin/sh\nprintf 'edited\\n' >> \"$1\"\n");
    let _editor = EditorVar::set(&editor);
    let (rc, out, _) = answers(&root, "eu");
    assert_eq!(rc, 0, "{out}");
    assert_eq!(r(&root, "etc/f"), "new\nedited\n");
    assert_eq!(r(&root, "etc/config-archive/etc/f.dist"), "new\nedited\n");
    assert!(out.contains("[e]dit"), "{out}");
}

/// An update deleted by the editor is zapped: the walk drops it and moves to
/// the next target instead of re-showing a file that no longer exists.
///
/// Portage: `dispatch-conf` (3.0.83), `dispatch.grind` lines 421-425 — `e`
/// runs the editor and continues the loop, so a deleted file makes the next
/// diff fail. Treating it as zapped is the deliberate difference recorded in
/// the code note.
#[test]
fn dispatch_ask_editor_deleted_update_is_zapped() {
    let root = itree("dc-ask-edel");
    let editor = root.join("bin/rm.sh");
    fs::create_dir_all(editor.parent().unwrap()).unwrap();
    support::write_exec(&editor, "#!/bin/sh\nrm -f \"$1\"\n");
    let _editor = EditorVar::set(&editor);
    let (rc, out, err) = answers(&root, "eu");
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(r(&root, "etc/a"), "old\n");
    assert!(!root.join("etc/._cfg0000_a").exists());
    assert_eq!(r(&root, "etc/b"), "new\n");
    assert!(root.join("etc/._cfg0000_c").exists());
    assert!(out.contains("removed: /etc/a"), "{out}");
    assert!(err.is_empty(), "{err}");
}

/// The `EDITOR` guard restores the previous value even when an assertion
/// panics while it is held, so a failing test cannot leak the variable into a
/// parallel one.
#[test]
fn dispatch_editor_guard_restores_after_a_panic() {
    let script = Path::new("/nonexistent/sestante-editor-guard");
    let result = std::panic::catch_unwind(|| {
        let _guard = EditorVar::set(script);
        assert_eq!(
            std::env::var_os("EDITOR").as_deref(),
            Some(script.as_os_str())
        );
        panic!("simulated test failure");
    });
    assert!(result.is_err());
    assert_ne!(
        std::env::var_os("EDITOR").as_deref(),
        Some(script.as_os_str())
    );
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
    assert_eq!((rc, out.as_str()), (0, ""));
    // An explicitly named hidden directory is scanned.
    let (rc, out, _) = on(&root, &["etc-update", "/etc/.git"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("pending: /etc/.git/config"), "{out}");
    let (rc, _, _) = on(&root, &["etc-update", "--automode", "-3"]);
    assert_eq!(rc, 1);
    assert_eq!(snapshot(&root), before);
}

/// A comment-only update stays pending unless `replace-wscomments=yes`, both
/// without a config file and with one that does not name the option.
// Portage: cnf/dispatch-conf.conf, replace-wscomments=no
#[test]
fn dispatch_auto_keeps_a_comment_change_pending_by_default() {
    for (name, conf) in [
        ("dc-wsc-none", None),
        ("dc-wsc-other", Some("replace-cvs=yes\n")),
    ] {
        let root = support::scratch(name);
        w(&root, "etc/conf", "a=1\n");
        w(&root, "etc/._cfg0000_conf", "a=1\n# note\n");
        if let Some(conf) = conf {
            w(&root, "etc/dispatch-conf.conf", conf);
        }
        let (rc, out, err) = on(&root, &["dispatch-conf", "--auto"]);
        assert_eq!(rc, 0, "{out}{err}");
        assert_eq!(r(&root, "etc/conf"), "a=1\n");
        assert!(root.join("etc/._cfg0000_conf").exists());
        assert!(out.contains("pending: /etc/conf"), "{out}");
    }
}

/// An indentation-only change of a file is a real change: `replace-wscomments`
/// ignores blank and comment lines only. Portage 327efffc9 `bin/dispatch-conf`
/// `f()` (`wsc_lines` matches `^[-+]\s*#` and `^[-+]\s*$` only), observed in
/// `../portage-atlas` `g28_dispatch` (indentation-only case, 2026-12-25).
#[test]
fn dispatch_auto_keeps_an_indentation_change_pending() {
    let root = support::scratch("dc-indent");
    w(&root, "etc/y.yaml", "a:\n  b: 1\n  c: 2\n");
    w(&root, "etc/._cfg0000_y.yaml", "a:\n  b: 1\nc: 2\n");
    let (rc, out, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(r(&root, "etc/y.yaml"), "a:\n  b: 1\n  c: 2\n");
    assert!(root.join("etc/._cfg0000_y.yaml").exists());
    assert!(out.contains("pending: /etc/y.yaml"), "{out}");
}

/// Opposite control: a comment and a blank line are still trivial, so
/// `--auto` merges them when `replace-wscomments=yes`.
#[test]
fn dispatch_auto_still_merges_a_comment_and_blank_change() {
    let root = support::scratch("dc-indent-control");
    w(&root, "etc/y.yaml", "# a\nb: 1\n");
    w(&root, "etc/._cfg0000_y.yaml", "# z\n\nb: 1\n");
    w(&root, "etc/dispatch-conf.conf", "replace-wscomments=yes\n");
    let (rc, out, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(r(&root, "etc/y.yaml"), "# z\n\nb: 1\n");
    assert!(!root.join("etc/._cfg0000_y.yaml").exists());
    assert!(out.contains("merged: /etc/y.yaml"), "{out}");
}

/// The archive directories are created mode 0700, like Portage's archive-dir
/// (`lib/portage/dispatch_conf.py` `read_config` chmod 0700). Observed in
/// `../portage-atlas` `g28_dispatch` (0700 config directory case, 2026-12-25).
#[test]
fn dispatch_archive_directories_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = support::scratch("dc-arch-mode");
    w(&root, "etc/private/key", "# a\nsecret=1\n");
    w(&root, "etc/private/._cfg0000_key", "# z\nsecret=1\n");
    w(&root, "etc/dispatch-conf.conf", "replace-wscomments=yes\n");
    let (rc, out, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    let base = root.join("etc/config-archive");
    let private = base.join("etc/private");
    assert_eq!(
        fs::metadata(&base).unwrap().permissions().mode() & 0o777,
        0o700,
        "archive base"
    );
    assert_eq!(
        fs::metadata(&private).unwrap().permissions().mode() & 0o777,
        0o700,
        "archive subdirectory"
    );
    assert_eq!(
        r(&root, "etc/config-archive/etc/private/key"),
        "# a\nsecret=1\n"
    );
}

/// `CONFIG_PROTECT` and `CONFIG_PROTECT_MASK` from `make.conf` drive the scan
/// (`dispatch-conf` reads Portage's settings stack: `make.globals`, profile,
/// `make.conf` and the environment). Portage 327efffc9 `bin/dispatch-conf`
/// `grind`/`f`, observed in `../portage-atlas` `g28_dispatch` (2026-12-25).
#[test]
fn dispatch_auto_reads_config_protect_from_make_conf() {
    let root = support::scratch("dc-make-conf-protect");
    w(
        &root,
        "etc/portage/make.conf",
        "CONFIG_PROTECT=\"/usr/share/conf\"\n",
    );
    w(&root, "usr/share/conf/a", "same\n");
    w(&root, "usr/share/conf/._cfg0000_a", "same\n");
    let (rc, out, err) = support::on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!root.join("usr/share/conf/._cfg0000_a").exists());
    assert_eq!(r(&root, "etc/config-archive/usr/share/conf/a"), "same\n");
}

#[test]
fn dispatch_auto_reads_config_protect_mask_from_make_conf() {
    let root = support::scratch("dc-make-conf-mask");
    w(
        &root,
        "etc/portage/make.conf",
        "CONFIG_PROTECT_MASK=\"/etc/masked\"\n",
    );
    w(&root, "etc/masked/m", "one=1\n");
    w(&root, "etc/masked/._cfg0000_m", "one=2\n");
    let (rc, out, err) = on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(r(&root, "etc/masked/m"), "one=2\n");
    assert!(!root.join("etc/masked/._cfg0000_m").exists());
}

/// Opposite control: a directory `make.conf` does not protect is not scanned,
/// so its update stays pending.
#[test]
fn dispatch_auto_leaves_dirs_outside_make_conf_protect_alone() {
    let root = support::scratch("dc-make-conf-outside");
    w(
        &root,
        "etc/portage/make.conf",
        "CONFIG_PROTECT=\"/opt/other\"\n",
    );
    w(&root, "usr/share/conf/a", "same\n");
    w(&root, "usr/share/conf/._cfg0000_a", "same\n");
    let (rc, out, err) = support::on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!((rc, out.as_str()), (0, ""), "{out}{err}");
    assert!(root.join("usr/share/conf/._cfg0000_a").exists());
}

/// `etc-update` shares the settings reader: `make.conf`'s `CONFIG_PROTECT`
/// names the scan directory and its mask shows in `-v`.
#[test]
fn etc_update_reads_config_protect_from_make_conf() {
    let root = support::scratch("eu-make-conf-protect");
    w(
        &root,
        "etc/portage/make.conf",
        "CONFIG_PROTECT=\"/usr/share/conf\"\nCONFIG_PROTECT_MASK=\"/etc/masked\"\n",
    );
    w(&root, "usr/share/conf/a", "one=1\n");
    w(&root, "usr/share/conf/._cfg0000_a", "one=2\n");
    w(&root, "etc/masked/m", "one=1\n");
    w(&root, "etc/masked/._cfg0000_m", "one=2\n");
    let (rc, out, err) = support::on(&root, &["etc-update"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("pending: /usr/share/conf/a"), "{out}");
    assert!(out.contains("masked: /etc/masked/m"), "{out}");
    let (rc, _, err) = support::on(&root, &["etc-update", "-v"]);
    assert_eq!(rc, 0, "{err}");
    assert!(err.contains("/etc/masked"), "{err}");
}
