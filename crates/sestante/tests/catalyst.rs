//! `catalyst` read-only subset: spec check, config display and the build plan.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

const GOOD: &str = "subarch: amd64\ntarget: stage3\nversion: 20261130\nrel_type: default\n\
profile: default/linux/amd64/23.0\nsnapshot: 20261129\nsource_subpath: default/stage2-amd64-20261130\n\
portage_confdir: /etc/catalyst/portage\n";

fn spec(root: &Path, text: &str) -> String {
    let p = root.join("t.spec");
    fs::write(&p, text).unwrap();
    p.to_str().unwrap().to_string()
}

/// Every file under `root` with its size, to compare before and after.
fn snapshot(root: &Path) -> Vec<(PathBuf, u64)> {
    let mut v = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap().flatten() {
            let m = e.metadata().unwrap();
            if m.is_dir() {
                stack.push(e.path());
            }
            v.push((e.path(), m.len()));
        }
    }
    v.sort();
    v
}

#[test]
fn good_spec_is_clean_and_bad_ones_name_lines_and_keys() {
    let root = support::scratch("cat-check");
    fs::create_dir_all(root.join("etc/catalyst/portage")).unwrap();
    let f = spec(&root, GOOD);
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["catalyst", "-f", &f]);
    assert_eq!((rc, out.as_str()), (0, ""));
    assert_eq!(before, snapshot(&root));

    let f = spec(
        &root,
        "target: stage3\nversion 1\nsubarch: amd64\n  more\nversion: 1\n",
    );
    let (rc, out, _) = support::on(&root, &["catalyst", "-f", &f, "--check"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains(":2: error: expected `key: value`"), "{out}");
    assert!(
        out.contains("the key rel_type is missing for stage3"),
        "{out}"
    );
    assert!(out.contains("the key profile is missing"), "{out}");

    let f = spec(&root, "target: stage9\n");
    let (rc, out, _) = support::on(&root, &["catalyst", "-f", &f, "--json"]);
    assert_eq!(rc, 1);
    assert!(
        out.contains("\"kind\":\"error\"") && out.contains("unknown target"),
        "{out}"
    );

    let f = spec(&root, "target: snapshot\nversion: 2026\n");
    assert_eq!(support::on(&root, &["catalyst", "-f", &f]).0, 0);

    let f = spec(
        &root,
        &format!("{GOOD}portage_overlay: /nowhere\nfiles: rel/x\n"),
    );
    let (rc, out, _) = support::on(&root, &["catalyst", "-f", &f]);
    assert_eq!(rc, 1);
    assert!(out.contains("/nowhere does not exist"), "{out}");
    assert!(out.contains("warning: rel/x is a relative path"), "{out}");
}

#[test]
fn cli_override_fills_a_missing_key() {
    let root = support::scratch("cat-cli");
    fs::create_dir_all(root.join("etc/catalyst/portage")).unwrap();
    let f = spec(&root, &GOOD.replace("version: 20261130\n", ""));
    assert_eq!(support::on(&root, &["catalyst", "-f", &f]).0, 1);
    let rc = support::on(&root, &["catalyst", "-f", &f, "-C", "version=1"]).0;
    assert_eq!(rc, 0);
}

#[test]
fn show_config_flags_missing_keys() {
    let root = support::scratch("cat-conf");
    let c = root.join("etc/catalyst");
    fs::create_dir_all(&c).unwrap();
    fs::write(
        c.join("catalyst.conf"),
        "# c\nstoredir=\"/srv/cat\"\nsharedir = \"/usr/share/catalyst\"\njobs=4\n",
    )
    .unwrap();
    let (rc, out, _) = support::on(&root, &["catalyst", "--show-config"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("storedir = /srv/cat"), "{out}");
    assert!(out.contains("jobs = 4"), "{out}");
    assert!(out.contains("error: distdir is not set"), "{out}");
    assert!(out.contains("envscript is not set"), "{out}");
    assert_eq!(
        support::on(&root, &["catalyst", "--show-config", "-c", "/nonexistent"]).0,
        2
    );
}

#[test]
fn plan_lists_paths_and_writes_nothing() {
    let root = support::scratch("cat-plan");
    let c = root.join("etc/catalyst");
    fs::create_dir_all(root.join("etc/catalyst/portage")).unwrap();
    fs::write(c.join("catalyst.conf"), "storedir=\"/srv/cat\"\n").unwrap();
    let f = spec(&root, GOOD);
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["catalyst", "-f", &f, "--plan"]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains("/srv/cat/builds/default/stage3-amd64-20261130.tar.xz"),
        "{out}"
    );
    assert!(
        out.contains("/srv/cat/tmp/default/stage3-amd64-20261130"),
        "{out}"
    );
    assert!(!out.contains("error"), "{out}");
    assert_eq!(before, snapshot(&root));
    assert!(!Path::new("/srv/cat").exists());
    let (rc, out, _) = support::on(&root, &["catalyst", "-f", &f, "--plan", "--json"]);
    assert_eq!(rc, 0);
    assert!(out.contains("\"kind\":\"step\""), "{out}");
}

#[test]
fn build_actions_and_usage_errors_exit_2() {
    let root = support::scratch("cat-usage");
    let f = spec(&root, GOOD);
    for a in [&["-s", "now"][..], &["-p"], &["-P"], &["-a"]] {
        let mut v = vec!["catalyst", "-f", &f];
        v.extend(a);
        let (rc, _, err) = support::on(&root, &v);
        assert_eq!(rc, 2);
        assert!(err.contains("is not done"), "{err}");
    }
    assert_eq!(support::on(&root, &["catalyst"]).0, 2);
    assert_eq!(support::on(&root, &["catalyst", "--bogus"]).0, 2);
    assert_eq!(support::on(&root, &["catalyst", "-f", "/nonexistent"]).0, 2);
    assert_eq!(support::on(&root, &["catalyst", "-V"]).0, 0);
}
