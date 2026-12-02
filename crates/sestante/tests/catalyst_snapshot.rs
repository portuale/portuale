//! `catalyst -s TREEISH`: the snapshot target. Real `git` and `tar2sqfs`
//! run on a local repository; nothing touches the network.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(dir: &Path, prog: &str, args: &[&str], gnupg: Option<&Path>) -> String {
    let mut c = Command::new(prog);
    c.current_dir(dir).args(args);
    if let Some(h) = gnupg {
        c.env("GNUPGHOME", h);
    }
    let o = c
        .output()
        .unwrap_or_else(|e| panic!("{prog} is needed by this test: {e}"));
    assert!(
        o.status.success(),
        "{prog} {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap().trim().to_string()
}

/// A repository on branch `stable` with one commit; returns it and the commit.
fn source(root: &Path, signed: Option<&Path>) -> (PathBuf, String) {
    let src = root.join("src-repo");
    fs::create_dir_all(src.join("app-misc/hello")).unwrap();
    run(&src, "git", &["init", "-q", "-b", "stable"], None);
    fs::write(src.join("app-misc/hello/hello-1.ebuild"), "EAPI=8\n").unwrap();
    run(&src, "git", &["add", "."], None);
    let mut args = vec![
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.org",
        "commit",
        "-q",
        "-m",
        "one",
    ];
    if signed.is_some() {
        args.push("-S");
    }
    run(&src, "git", &args, signed);
    let head = run(&src, "git", &["rev-parse", "HEAD"], None);
    (src, head)
}

fn conf(root: &Path, key_path: &str) {
    fs::create_dir_all(root.join("etc/catalyst")).unwrap();
    fs::write(
        root.join("etc/catalyst/catalyst.conf"),
        format!("options = []\nrepo_openpgp_key_path = \"{key_path}\"\n"),
    )
    .unwrap();
}

/// The names in a SquashFS file, through `sqfs2tar | tar -t`.
fn listing(file: &Path) -> String {
    let tar = Command::new("sqfs2tar")
        .arg(file)
        .output()
        .expect("sqfs2tar is needed");
    assert!(tar.status.success());
    let mut t = Command::new("tar")
        .arg("-t")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    t.stdin.take().unwrap().write_all(&tar.stdout).unwrap();
    String::from_utf8(t.wait_with_output().unwrap().stdout).unwrap()
}

#[test]
fn a_commit_becomes_a_squashfs_snapshot_below_storedir_only() {
    let root = support::scratch("snap-commit");
    conf(&root, "");
    let (src, head) = source(&root, None);
    let gitdir = root.join("var/tmp/catalyst/repos/gentoo.git");
    fs::create_dir_all(gitdir.parent().unwrap()).unwrap();
    run(
        &root,
        "git",
        &[
            "clone",
            "-q",
            "--bare",
            src.to_str().unwrap(),
            gitdir.to_str().unwrap(),
        ],
        None,
    );
    let (rc, out, err) = support::on(&root, &["catalyst", "-s", &head]);
    assert_eq!(rc, 0, "{out}{err}");
    let file = root.join(format!("var/tmp/catalyst/snapshots/gentoo-{head}.sqfs"));
    assert!(
        out.contains(&format!("wrote: step: {}", file.display())),
        "{out}"
    );
    assert!(listing(&file).contains("app-misc/hello/hello-1.ebuild"));
    let left: Vec<String> = fs::read_dir(file.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(left.iter().all(|n| !n.ends_with(".partial")), "{left:?}");
    // The same call again replaces the file and still works.
    assert_eq!(support::on(&root, &["catalyst", "-s", &head]).0, 0);
    let (rc, out, _) = support::on(&root, &["catalyst", "-s", &head, "--json"]);
    assert_eq!(rc, 0);
    assert!(out.contains("\"key\":\"wrote\""), "{out}");
}

#[test]
fn a_bad_treeish_or_name_fails_and_leaves_no_file() {
    let root = support::scratch("snap-bad");
    conf(&root, "");
    let (src, _) = source(&root, None);
    let gitdir = root.join("var/tmp/catalyst/repos/gentoo.git");
    fs::create_dir_all(gitdir.parent().unwrap()).unwrap();
    run(
        &root,
        "git",
        &[
            "clone",
            "-q",
            "--bare",
            src.to_str().unwrap(),
            gitdir.to_str().unwrap(),
        ],
        None,
    );
    let (rc, _, err) = support::on(&root, &["catalyst", "-s", "nosuchbranch"]);
    assert_eq!(rc, 1);
    assert!(err.contains("failed to create the snapshot"), "{err}");
    let snaps = root.join("var/tmp/catalyst/snapshots");
    let files: Vec<String> = fs::read_dir(&snaps)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with(".lock"))
        .collect();
    assert!(files.is_empty(), "{files:?}");
    for bad in ["../x", "-x", "a/b"] {
        let (rc, _, err) = support::on(&root, &["catalyst", &format!("--snapshot={bad}")]);
        assert_eq!(rc, 1, "{bad}");
        assert!(err.contains("cannot be used in a file name"), "{err}");
    }
}

#[test]
fn the_default_keyring_must_exist_unless_set_empty() {
    let root = support::scratch("snap-key");
    fs::create_dir_all(root.join("etc/catalyst")).unwrap();
    fs::write(root.join("etc/catalyst/catalyst.conf"), "options = []\n").unwrap();
    let (rc, _, err) = support::on(&root, &["catalyst", "-s", "abc"]);
    assert_eq!(rc, 1);
    assert!(err.contains("gentoo-release.asc does not exist"), "{err}");
}

#[test]
fn stable_clones_then_fetches_and_checks_the_signature() {
    let root = support::scratch("snap-stable");
    // A throwaway key; its public part is the keyring the snapshot checks with.
    let home = root.join("gnupg");
    fs::create_dir_all(&home).unwrap();
    let _agent = support::GpgAgent::of(&home);
    fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    run(
        &root,
        "gpg",
        &[
            "--batch",
            "--passphrase",
            "",
            "--quick-gen-key",
            "t <t@example.org>",
            "ed25519",
            "sign",
            "never",
        ],
        Some(&home),
    );
    let ring = root.join("usr/share/openpgp-keys");
    fs::create_dir_all(&ring).unwrap();
    let armored = run(
        &root,
        "gpg",
        &["--batch", "--armor", "--export"],
        Some(&home),
    );
    fs::write(ring.join("gentoo-release.asc"), armored).unwrap();
    conf(&root, "/usr/share/openpgp-keys/gentoo-release.asc");
    // `git commit -S` signs with the only key of that home.
    fs::write(home.join("gpg.conf"), "").unwrap();
    let (src, head) = {
        let src = root.join("src-repo");
        fs::create_dir_all(&src).unwrap();
        run(&src, "git", &["init", "-q", "-b", "stable"], None);
        fs::write(src.join("a"), "1\n").unwrap();
        run(&src, "git", &["add", "."], None);
        let key = run(
            &root,
            "gpg",
            &["--batch", "--with-colons", "--list-secret-keys"],
            Some(&home),
        )
        .lines()
        .find(|l| l.starts_with("fpr"))
        .and_then(|l| l.split(':').nth(9))
        .unwrap()
        .to_string();
        run(
            &src,
            "git",
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.org",
                "-c",
                &format!("user.signingkey={key}"),
                "commit",
                "-q",
                "-S",
                "-m",
                "one",
            ],
            Some(&home),
        );
        let head = run(&src, "git", &["rev-parse", "HEAD"], None);
        (src, head)
    };
    let uri = format!("file://{}", src.display());
    let (rc, out, err) = support::on(&root, &["catalyst", "-s", "stable", "--repo-uri", &uri]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("cloning"), "{out}");
    assert!(out.contains("signature of the new head verified"), "{out}");
    assert!(
        root.join(format!("var/tmp/catalyst/snapshots/gentoo-{head}.sqfs"))
            .is_file()
    );
    // A second run fetches into the clone instead of cloning again.
    let (rc, out, err) = support::on(&root, &["catalyst", "-s", "stable", "--repo-uri", &uri]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("fetching into the existing clone"), "{out}");

    // An unsigned head does not verify and no snapshot is made.
    let root2 = support::scratch("snap-unsigned");
    fs::create_dir_all(root2.join("usr/share/openpgp-keys")).unwrap();
    fs::copy(
        ring.join("gentoo-release.asc"),
        root2.join("usr/share/openpgp-keys/gentoo-release.asc"),
    )
    .unwrap();
    conf(&root2, "/usr/share/openpgp-keys/gentoo-release.asc");
    let (src2, head2) = source(&root2, None);
    let uri2 = format!("file://{}", src2.display());
    let (rc, _, err) = support::on(&root2, &["catalyst", "-s", "stable", "--repo-uri", &uri2]);
    assert_eq!(rc, 1);
    assert!(err.contains("did not verify"), "{err}");
    assert!(
        !root2
            .join(format!("var/tmp/catalyst/snapshots/gentoo-{head2}.sqfs"))
            .exists()
    );
}
