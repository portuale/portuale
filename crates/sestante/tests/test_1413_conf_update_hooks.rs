//! Backlog #1413: `dispatch-conf` runs the hooks in `conf-update.d`.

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

fn hook(root: &Path) {
    let dir = root.join("etc/portage/conf-update.d");
    fs::create_dir_all(&dir).unwrap();
    let log = root.join("hooklog");
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in *-session) echo \"hook $1\";; esac\nprintf '%s\\n' \"$*\" >> '{}'\n",
        log.display()
    );
    support::write_exec(&dir.join("log"), script);
}

/// Portage 327efffc9 `bin/dispatch-conf` (`perform_conf_update_session_hooks`
/// and `replace`) runs the hooks in `etc/portage/conf-update.d` with
/// `pre-session`/`post-session` around the session and
/// `pre-update`/`post-update` with the target's path around a replacement.
/// Observed in `../portage-atlas` `g28_dispatch` (2026-12-25).
#[test]
fn conf_update_hooks_run_around_a_replacement() {
    let root = support::scratch("dc-hooks");
    w(&root, "etc/a", "# a\nb\n");
    w(&root, "etc/._cfg0000_a", "# z\nb\n");
    w(&root, "etc/dispatch-conf.conf", "replace-wscomments=yes\n");
    hook(&root);

    let (rc, out, err) = support::on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(r(&root, "etc/a"), "# z\nb\n");
    assert!(!root.join("etc/._cfg0000_a").exists());

    let target = fs::canonicalize(&root).unwrap().join("etc/a");
    let expected = format!(
        "pre-session\npre-update {}\npost-update {}\npost-session\n",
        target.display(),
        target.display()
    );
    assert_eq!(r(&root, "hooklog"), expected);
    assert!(out.contains("hook pre-session"), "{out}");
    assert!(out.contains("hook post-session"), "{out}");
}

/// Opposite: a target left pending is not updated, so only the session hooks
/// run; the update hooks belong to an actual replacement.
#[test]
fn hooks_do_not_fire_update_events_for_a_pending_target() {
    let root = support::scratch("dc-hooks-pending");
    w(&root, "etc/a", "old\n");
    w(&root, "etc/._cfg0000_a", "new\n");
    hook(&root);

    let (rc, out, err) = support::on(&root, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(r(&root, "etc/a"), "old\n");
    assert!(root.join("etc/._cfg0000_a").exists());
    assert_eq!(r(&root, "hooklog"), "pre-session\npost-session\n");
}
