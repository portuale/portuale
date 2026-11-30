//! `catalyst` read-only subset after catalyst 4.2.0: spec check, config
//! display, the plan and the explanation of a target. The specs are written
//! by hand in the 4.2.0 format; none of them is copied from catalyst.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

const GOOD: &str = "subarch: amd64\ntarget: stage3\nversion_stamp: 20261130\nrel_type: default\n\
profile: default/linux/amd64/23.0\nsnapshot_treeish: stable\nsource_subpath: default/stage2-amd64-20261130\n\
portage_confdir: /etc/catalyst/portage\n";

/// A root with the arch table, the distdir and the portage config dir the
/// good spec names.
fn root(name: &str) -> PathBuf {
    let r = support::scratch(name);
    for d in [
        "etc/catalyst/portage",
        "usr/share/catalyst/arch",
        "var/cache/distfiles",
    ] {
        fs::create_dir_all(r.join(d)).unwrap();
    }
    for d in [
        "var/tmp/catalyst/builds/default",
        "var/tmp/catalyst/snapshots",
    ] {
        fs::create_dir_all(r.join(d)).unwrap();
    }
    fs::write(
        r.join("var/tmp/catalyst/builds/default/stage2-amd64-20261130.tar.xz"),
        "",
    )
    .unwrap();
    fs::write(r.join("var/tmp/catalyst/snapshots/gentoo-stable.sqfs"), "").unwrap();
    fs::write(
        r.join("etc/catalyst/catalyst.conf"),
        "options = [\"autoresume\"]\n",
    )
    .unwrap();
    fs::write(
        r.join("usr/share/catalyst/arch/amd64.toml"),
        "[amd64.amd64]\nCOMMON_FLAGS = \"-O2 -pipe\"\n\n[amd64.k8]\nCOMMON_FLAGS = \"-O2\"\n",
    )
    .unwrap();
    r
}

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
fn good_spec_is_clean_and_writes_nothing() {
    let r = root("cat-good");
    let f = spec(&r, GOOD);
    let before = snapshot(&r);
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert_eq!((rc, out.as_str()), (0, ""));
    assert_eq!(before, snapshot(&r));
}

#[test]
fn old_catalyst_3_keys_are_rejected_and_missing_ones_named() {
    let r = root("cat-keys");
    // `version` and `snapshot` were catalyst 3; 4.2.0 wants version_stamp and snapshot_treeish.
    let f = spec(
        &r,
        &GOOD
            .replace("version_stamp", "version")
            .replace("snapshot_treeish", "snapshot"),
    );
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("Argument \"version\" not recognized."),
        "{out}"
    );
    assert!(
        out.contains("Argument \"snapshot\" not recognized."),
        "{out}"
    );
    assert!(
        out.contains("Required argument \"version_stamp\" not specified."),
        "{out}"
    );
    assert!(
        out.contains("Required argument \"snapshot_treeish\" not specified."),
        "{out}"
    );
}

#[test]
fn target_rules_and_unknown_targets() {
    let r = root("cat-target");
    let f = spec(&r, "target: netboot2\n");
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f, "--json"]);
    assert_eq!(rc, 1);
    assert!(
        out.contains("\"kind\":\"error\"") && out.contains("not available"),
        "{out}"
    );
    // stage4 needs its package list, livecd-stage2 and netboot a kernel.
    let f = spec(&r, GOOD.replace("stage3", "stage4").as_str());
    let (_, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert!(
        out.contains("Required argument \"stage4/packages\""),
        "{out}"
    );
    let f = spec(&r, GOOD.replace("stage3", "livecd-stage2").as_str());
    let (_, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert!(out.contains("Required argument \"boot/kernel\""), "{out}");
    // A per-kernel key is valid only for a kernel the spec names.
    let ok = format!("{GOOD}boot/kernel: gentoo\nboot/kernel/gentoo/sources: gentoo-sources\n")
        .replace("stage3", "stage4")
        + "stage4/packages: app-editors/vim\n";
    let f = spec(&r, &ok);
    assert_eq!(support::on(&r, &["catalyst", "-f", &f]).0, 0);
    let f = spec(&r, &format!("{ok}boot/kernel/other/sources: x\n"));
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert_eq!(rc, 1);
    assert!(
        out.contains("\"boot/kernel/other/sources\" not recognized"),
        "{out}"
    );
}

#[test]
fn snapshot_target_needs_only_target() {
    let r = root("cat-snap");
    let f = spec(&r, "target: snapshot\nsnapshot_treeish: stable\n");
    assert_eq!(support::on(&r, &["catalyst", "-f", &f]).0, 0);
    let f = spec(&r, "target: snapshot\nversion_stamp: 1\n");
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert_eq!(rc, 1);
    assert!(out.contains("\"version_stamp\" not recognized"), "{out}");
}

#[test]
fn spec_syntax_has_lines_continuation_and_substitution() {
    let r = root("cat-syntax");
    let text = format!(
        "{GOOD}stage4/packages: app-editors/vim\n  app-editors/nano # more\nrel_type: default\nprofile:\n"
    )
    .replace("stage3", "stage4");
    let f = spec(&r, &text);
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert_eq!(rc, 1, "{out}");
    // `profile:` is empty, so it is dropped and the key is missing.
    assert!(out.contains("no value set for key profile"), "{out}");
    assert!(out.contains("Required argument \"profile\""), "{out}");
    assert!(out.contains("warning: key rel_type is set again"), "{out}");
    // A line without a colon continues the key before it, so this one gives profile a value.
    let f = spec(&r, &format!("{text}oops\n"));
    assert_eq!(support::on(&r, &["catalyst", "-f", &f]).0, 0);
    let f = spec(&r, &format!("{GOOD}x: %(nokey)s\n"));
    let (_, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert!(out.contains("names a key not set before"), "{out}");
}

#[test]
fn subarch_and_start_up_paths_are_checked() {
    let r = root("cat-paths");
    let f = spec(&r, &GOOD.replace("subarch: amd64", "subarch: nosuch"));
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert_eq!(rc, 1);
    assert!(out.contains("Unknown host machine type nosuch"), "{out}");
    let f = spec(&r, &GOOD.replace("subarch: amd64", "subarch: k8"));
    assert_eq!(support::on(&r, &["catalyst", "-f", &f]).0, 0);
    let f = spec(&r, &GOOD.replace("/etc/catalyst/portage", "/nowhere"));
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert_eq!(rc, 1);
    assert!(
        out.contains("portage_confdir /nowhere does not exist"),
        "{out}"
    );
    let f = spec(&r, &GOOD.replace("/etc/catalyst/portage", "rel/dir"));
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f]);
    assert_eq!(rc, 0);
    assert!(
        out.contains("warning: portage_confdir rel/dir is a relative path"),
        "{out}"
    );
    // No arch tables at all: a warning, not a verdict.
    fs::remove_dir_all(r.join("usr/share/catalyst/arch")).unwrap();
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &spec(&r, GOOD)]);
    assert_eq!(rc, 0);
    assert!(out.contains("subarch amd64 is not checked"), "{out}");
    // A missing distdir is an error, as at catalyst start-up.
    fs::remove_dir_all(r.join("var/cache/distfiles")).unwrap();
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &spec(&r, GOOD)]);
    assert_eq!(rc, 1);
    assert!(
        out.contains("distdir /var/cache/distfiles does not exist"),
        "{out}"
    );
}

#[test]
fn show_config_reads_toml_with_defaults_and_rejects_unknown_keys() {
    let r = root("cat-conf");
    let c = r.join("etc/catalyst/catalyst.conf");
    fs::write(
        &c,
        "# c\nstoredir = \"/srv/cat\"\njobs = 4\noptions = [\"autoresume\", \"pkgcache\"]\n",
    )
    .unwrap();
    let (rc, out, _) = support::on(&r, &["catalyst", "--show-config"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("storedir = /srv/cat\n"), "{out}");
    assert!(out.contains("jobs = 4"), "{out}");
    assert!(out.contains("options = autoresume pkgcache"), "{out}");
    assert!(
        out.contains("sharedir = /usr/share/catalyst (default)"),
        "{out}"
    );
    assert!(
        out.contains("repos_storedir = /srv/cat/repos (default)"),
        "{out}"
    );
    assert!(out.contains("envscript is not set"), "{out}");
    fs::write(&c, "storedir = \"/a\"\nbogus = 1\nx = [\n").unwrap();
    let (rc, out, _) = support::on(&r, &["catalyst", "--show-config"]);
    assert_eq!(rc, 1, "{out}");
    fs::write(&c, "storedir = \"/a\"\nbogus = 1\n").unwrap();
    let (rc, out, _) = support::on(&r, &["catalyst", "--show-config"]);
    assert_eq!(rc, 1);
    assert!(out.contains(":2: error: unknown option 'bogus'"), "{out}");
    assert_eq!(
        support::on(&r, &["catalyst", "--show-config", "-c", "/nonexistent"]).0,
        2
    );
}

#[test]
fn plan_uses_the_4_2_0_paths_and_writes_nothing() {
    let r = root("cat-plan");
    fs::write(
        r.join("etc/catalyst/catalyst.conf"),
        "storedir = \"/srv/cat\"\ndigests = [\"blake2b\"]\ncompression_mode = \"xz\"\n",
    )
    .unwrap();
    let f = spec(&r, GOOD);
    let before = snapshot(&r);
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f, "--plan"]);
    assert_eq!(rc, 0, "{out}");
    for want in [
        "snapshot: step: /srv/cat/snapshots/gentoo-stable.sqfs",
        "chroot: step: /srv/cat/tmp/default/stage3-amd64-20261130\n",
        "lock: step: /srv/cat/tmp/default/stage3-amd64-20261130.lock",
        "autoresume: step: /srv/cat/tmp/default/.autoresume-stage3-amd64-20261130",
        "packages: step: /srv/cat/packages/default/stage3-amd64\n",
        "kerncache: step: /srv/cat/kerncache/default/stage3-amd64\n",
        "artefact: step: /srv/cat/builds/default/stage3-amd64-20261130.tar.xz\n",
        "stage3-amd64-20261130.tar.xz.CONTENTS.gz",
        "stage3-amd64-20261130.tar.xz.DIGESTS",
        "stage3-amd64-20261130.tar.xz.sha256",
    ] {
        assert!(out.contains(want), "missing {want:?} in\n{out}");
    }
    assert_eq!(before, snapshot(&r));
    assert!(!Path::new("/srv/cat").exists());
    let (_, out, _) = support::on(
        &r,
        &["catalyst", "-f", &f, "--plan", "--versioned-cachedir"],
    );
    assert!(
        out.contains("/srv/cat/packages/default/stage3-amd64-20261130\n"),
        "{out}"
    );
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &f, "--plan", "--json"]);
    assert_eq!(rc, 0);
    assert!(out.contains("\"kind\":\"step\""), "{out}");
    let f = spec(&r, "target: snapshot\nsnapshot_treeish: 9a8b7c\n");
    let (_, out, _) = support::on(&r, &["catalyst", "-f", &f, "--plan"]);
    assert!(
        out.contains("snapshot: step: /srv/cat/snapshots/gentoo-9a8b7c.sqfs"),
        "{out}"
    );
    assert!(
        out.contains("repository: step: /srv/cat/repos/gentoo.git"),
        "{out}"
    );
}

#[test]
fn explain_lists_the_steps_of_a_target() {
    let r = root("cat-explain");
    let (rc, out, _) = support::on(&r, &["catalyst", "--explain", "stage4"]);
    assert_eq!(rc, 0, "{out}");
    let pos = |s: &str| out.find(s).unwrap_or_else(|| panic!("no {s} in\n{out}"));
    assert!(pos("prepare: step: unpack") < pos("build: step: bind"));
    assert!(pos("build: step: build_packages") < pos("build: step: rcupdate"));
    assert!(pos("finish: step: ssh_public_keys") < pos("finish: step: capture"));
    let (_, out, _) = support::on(&r, &["catalyst", "--explain=snapshot"]);
    assert!(out.contains("tar2sqfs"), "{out}");
    let (rc, _, err) = support::on(&r, &["catalyst", "--explain", "tinderbox"]);
    assert_eq!(rc, 2);
    assert!(err.contains("unknown target"), "{err}");
}

#[test]
fn build_actions_and_usage_errors_exit_2() {
    let r = root("cat-usage");
    let f = spec(&r, GOOD);
    for a in [
        &["-s", "now"][..],
        &["-p"],
        &["-P"],
        &["-a"],
        &["-T"],
        &["-F"],
        &["--enter-chroot"],
    ] {
        let mut v = vec!["catalyst", "-f", &f];
        v.extend(a);
        let (rc, _, err) = support::on(&r, &v);
        assert_eq!(rc, 2, "{a:?}");
        assert!(err.contains("is not done"), "{err}");
    }
    assert_eq!(support::on(&r, &["catalyst"]).0, 2);
    assert_eq!(support::on(&r, &["catalyst", "--bogus"]).0, 2);
    assert_eq!(support::on(&r, &["catalyst", "-C", "a=b", "-f", &f]).0, 2);
    assert_eq!(support::on(&r, &["catalyst", "-f", "/nonexistent"]).0, 2);
    assert_eq!(support::on(&r, &["catalyst", "-V"]).0, 0);
}

#[test]
fn missing_seed_snapshot_and_options_are_warnings() {
    let r = root("cat-warn");
    fs::remove_file(r.join("var/tmp/catalyst/snapshots/gentoo-stable.sqfs")).unwrap();
    fs::remove_file(r.join("var/tmp/catalyst/builds/default/stage2-amd64-20261130.tar.xz"))
        .unwrap();
    fs::write(r.join("etc/catalyst/catalyst.conf"), "jobs = 2\n").unwrap();
    let (rc, out, _) = support::on(&r, &["catalyst", "-f", &spec(&r, GOOD)]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains(
            "warning: seed /var/tmp/catalyst/builds/default/stage2-amd64-20261130.* not found"
        ),
        "{out}"
    );
    assert!(
        out.contains("warning: snapshot /var/tmp/catalyst/snapshots/gentoo-stable.sqfs not found"),
        "{out}"
    );
    assert!(out.contains("no `options` list"), "{out}");
}
