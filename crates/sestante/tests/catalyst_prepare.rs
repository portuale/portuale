//! `catalyst --prepare` (S6a): unpack the seed, profile link, portage
//! config, repos.conf. A seed and a snapshot are made by hand with the real
//! `tar` and `tar2sqfs`. The tests run unprivileged (`--no-root-check`).

mod support;

use support::{SPEC, STORE, root, seed, snapshot, spec};

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn prep(r: &Path, f: &str) -> (u8, String, String) {
    support::on(r, &["catalyst", "-f", f, "--prepare", "--no-root-check"])
}

fn chroot(r: &Path) -> PathBuf {
    r.join(format!("{STORE}/tmp/default/stage1-amd64-1"))
}

#[test]
fn the_four_steps_build_the_chroot() {
    let r = root("prep-steps", "");
    let f = spec(
        &r,
        &format!("{SPEC}portage_confdir: /etc/catalyst/portage\n"),
    );
    let (rc, out, err) = prep(&r, &f);
    assert_eq!(rc, 0, "{out}{err}");
    let c = chroot(&r);
    assert_eq!(fs::read_to_string(c.join("usr/bin/marker")).unwrap(), "one");
    assert_eq!(
        fs::metadata(c.join("tmp")).unwrap().permissions().mode() & 0o7777,
        0o1777
    );
    // unpack, then the profile link, relative to the chroot's /etc/portage
    assert_eq!(
        fs::read_link(c.join("etc/portage/make.profile")).unwrap(),
        Path::new("../../var/db/repos/gentoo/profiles/default/linux/amd64/23.0")
    );
    // portage_confdir is rsynced over the seed's /etc/portage
    assert_eq!(
        fs::read_to_string(c.join("etc/portage/make.conf")).unwrap(),
        "CFLAGS=\"-O2\"\n"
    );
    assert_eq!(
        fs::read_to_string(c.join("etc/portage/package.use/x")).unwrap(),
        "a/b foo\n"
    );
    // the main repository sits at its default location: no repos.conf entry
    assert!(!c.join("etc/portage/repos.conf").exists());
    for s in [
        "unpack: step:",
        "config_profile_link: step:",
        "setup_confdir: step:",
    ] {
        assert!(out.contains(s), "{out}");
    }
}

#[test]
fn it_needs_root_unless_told_otherwise_and_writes_only_below_storedir() {
    let r = root("prep-root", "");
    let f = spec(&r, SPEC);
    if fs::metadata("/proc/self")
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .unwrap()
        != 0
    {
        let (rc, _, err) = support::on(&r, &["catalyst", "-f", &f, "--prepare"]);
        assert_eq!(rc, 1);
        assert!(err.contains("needs root"), "{err}");
        assert!(!chroot(&r).exists());
    }
    let outside = |r: &Path| -> Vec<String> {
        let mut v = Vec::new();
        let mut stack = vec![r.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.starts_with(r.join(STORE).join("tmp")) {
                    continue;
                }
                if e.file_type().unwrap().is_dir() {
                    stack.push(p.clone());
                    v.push(p.display().to_string());
                } else {
                    v.push(format!("{}:{}", p.display(), e.metadata().unwrap().len()));
                }
            }
        }
        v.sort();
        v
    };
    let before = outside(&r);
    assert_eq!(prep(&r, &f).0, 0);
    let after = outside(&r);
    // only the lock file next to the chroot and the autoresume parent are new, and both are under tmp
    assert_eq!(before, after);
}

#[test]
fn autoresume_skips_a_matching_seed_and_redoes_a_changed_one() {
    let r = root("prep-resume", "\"autoresume\"");
    let f = spec(&r, SPEC);
    assert_eq!(prep(&r, &f).0, 0);
    let resume = r.join(format!(
        "{STORE}/tmp/default/.autoresume-stage1-amd64-1/unpack"
    ));
    assert!(
        fs::read_to_string(&resume)
            .unwrap()
            .starts_with("# SHA1 HASH\n")
    );
    fs::write(chroot(&r).join("kept"), "x").unwrap();
    let (rc, out, _) = prep(&r, &f);
    assert_eq!(rc, 0);
    assert!(
        out.contains("resume point matches the seed, skipped"),
        "{out}"
    );
    assert!(chroot(&r).join("kept").exists());
    seed(&r, "two");
    let (rc, out, _) = prep(&r, &f);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("clearing"), "{out}");
    assert!(!chroot(&r).join("kept").exists());
    assert_eq!(
        fs::read_to_string(chroot(&r).join("usr/bin/marker")).unwrap(),
        "two"
    );
}

#[test]
fn repos_conf_follows_the_repository_names() {
    let r = root("prep-repos", "");
    // another repository: a directory named by its profiles/repo_name
    fs::create_dir_all(r.join("ovl/profiles")).unwrap();
    fs::write(r.join("ovl/profiles/repo_name"), "myovl\n").unwrap();
    let f = spec(&r, &format!("{SPEC}repos: /ovl\n"));
    assert_eq!(prep(&r, &f).0, 0);
    assert_eq!(
        fs::read_to_string(chroot(&r).join("etc/portage/repos.conf/myovl.conf")).unwrap(),
        "[myovl]\nlocation = /var/db/repos/myovl\n\n"
    );
    // a snapshot of a repository that is not `gentoo` becomes the main one
    snapshot(&r, "other");
    let (rc, out, err) = prep(&r, &f);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(
        fs::read_to_string(chroot(&r).join("etc/portage/repos.conf/other.conf")).unwrap(),
        "[DEFAULT]\nmain-repo = other\n\n[other]\nlocation = /var/db/repos/other\n\n"
    );
}

#[test]
fn a_repository_prefix_in_profile_and_failures() {
    let r = root("prep-fail", "");
    let f = spec(
        &r,
        &SPEC.replace("profile: default", "profile: myovl:default"),
    );
    assert_eq!(prep(&r, &f).0, 0);
    assert_eq!(
        fs::read_link(chroot(&r).join("etc/portage/make.profile")).unwrap(),
        Path::new("../../var/db/repos/myovl/profiles/default/linux/amd64/23.0")
    );
    // two candidate seeds are ambiguous; the check says so and nothing is touched
    fs::write(
        r.join(format!("{STORE}/builds/default/stage3-amd64-1.tar.gz")),
        "",
    )
    .unwrap();
    let f = spec(&r, SPEC);
    let (rc, out, _) = prep(&r, &f);
    assert_eq!(rc, 1);
    assert!(out.contains("Ambiguous Filename"), "{out}");
    // a snapshot target has nothing to prepare, and a missing snapshot stops before any change
    let f = spec(&r, "target: snapshot\nsnapshot_treeish: abc123\n");
    assert_eq!(prep(&r, &f).0, 1);
    fs::remove_file(r.join(format!("{STORE}/builds/default/stage3-amd64-1.tar.gz"))).unwrap();
    fs::remove_file(r.join(format!("{STORE}/snapshots/gentoo-abc123.sqfs"))).unwrap();
    let (rc, _, err) = prep(&r, &spec(&r, SPEC));
    assert_eq!(rc, 1);
    assert!(
        err.contains("snapshot") && err.contains("not found"),
        "{err}"
    );
}
