//! `emirrordist` on a hand-built repository and distfiles directory. Nothing is fetched.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use portage_binpkg::bytes_hex_digest;

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                out.insert(p.clone(), Vec::new());
                walk(&p, out);
            } else if m.is_symlink() {
                out.insert(
                    p.clone(),
                    fs::read_link(&p)
                        .unwrap()
                        .to_string_lossy()
                        .as_bytes()
                        .to_vec(),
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

/// A root with one package whose Manifest names `good.tar` (ok), `bad.tar`
/// and `gone.tar`; returns the root and the distfiles directory.
fn setup(name: &str) -> (PathBuf, PathBuf) {
    let root = support::scratch(name);
    let repo = support::repo(&root, "gentoo");
    support::ebuild(&repo, "app-misc", "pkg-1.0", &[("SLOT", "0")]);
    let sum = |b: &[u8]| bytes_hex_digest(b, "SHA256").unwrap();
    let manifest = format!(
        "DIST good.tar 4 SHA256 {}\nDIST bad.tar 3 SHA256 {}\nDIST gone.tar 2 SHA256 {}\n",
        sum(b"good"),
        sum(b"bad"),
        sum(b"zz"),
    );
    fs::write(repo.join("app-misc/pkg/Manifest"), manifest).unwrap();
    let dist = root.join("mirror");
    fs::create_dir_all(&dist).unwrap();
    fs::write(dist.join("good.tar"), "good").unwrap();
    fs::write(dist.join("bad.tar"), "BAD").unwrap();
    fs::write(dist.join("stray.tar"), "stray").unwrap();
    (root, dist)
}

fn d(dist: &Path) -> String {
    dist.to_str().unwrap().to_string()
}

#[test]
fn dry_run_reports_and_writes_nothing() {
    let (root, dist) = setup("emd-dry");
    let before = snapshot(&root);
    let log = root.join("del.log");
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--delete",
            "--deletion-log",
            log.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("missing gone.tar"), "{out}");
    assert!(out.contains("bad bad.tar: SHA256 differs"), "{out}");
    assert!(out.contains("unused stray.tar"), "{out}");
    assert!(out.contains("1 ok, 1 missing, 1 bad, 1 unused"), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn real_run_with_a_fetch_needed_stops_and_removes_nothing() {
    let (root, dist) = setup("emd-fetch");
    let before = snapshot(&root);
    let (rc, _, err) = support::on(
        &root,
        &["emirrordist", "--delete", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 2);
    assert!(err.contains("fetching is not done"), "{err}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn delete_removes_only_unused_plain_files_and_keeps_the_whitelist() {
    let (root, dist) = setup("emd-delete");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    fs::write(dist.join("keep.tar"), "k").unwrap();
    let wl = root.join("wl");
    fs::write(&wl, "# kept\nkeep.tar\n").unwrap();
    let (log, ok_log) = (root.join("del.log"), root.join("ok.log"));
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--delete",
            "--distfiles",
            &d(&dist),
            "--whitelist-from",
            wl.to_str().unwrap(),
            "--deletion-log",
            log.to_str().unwrap(),
            "--success-log",
            ok_log.to_str().unwrap(),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("deleted stray.tar"), "{out}");
    assert!(!dist.join("stray.tar").exists());
    assert!(dist.join("keep.tar").exists() && dist.join("good.tar").exists());
    assert_eq!(fs::read_to_string(&log).unwrap(), "stray.tar\n");
    assert_eq!(
        fs::read_to_string(&ok_log).unwrap(),
        "bad.tar
gone.tar
good.tar
"
    );
    assert!(!root.join("del.log.emirrordist-tmp").exists());
}

#[test]
fn without_delete_nothing_is_removed() {
    let (root, dist) = setup("emd-nodelete");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emirrordist", "--distfiles", &d(&dist)]);
    assert_eq!(rc, 0);
    assert!(out.contains("unused stray.tar"), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn recycle_dir_receives_the_file_instead_of_deletion() {
    let (root, dist) = setup("emd-recycle");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    let rec = root.join("recycle");
    fs::create_dir_all(&rec).unwrap();
    let (rc, out, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--delete",
            "--recycle-dir",
            rec.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("recycled stray.tar"), "{out}");
    assert_eq!(fs::read_to_string(rec.join("stray.tar")).unwrap(), "stray");
    assert!(!dist.join("stray.tar").exists());
}

#[test]
fn links_never_leave_the_directory() {
    let (root, dist) = setup("emd-escape");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    let outside = root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("precious"), "x").unwrap();
    std::os::unix::fs::symlink(outside.join("precious"), dist.join("link.tar")).unwrap();
    std::os::unix::fs::symlink(&outside, dist.join("ab")).unwrap();
    let (rc, out, _) = support::on(
        &root,
        &["emirrordist", "--delete", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 0, "{out}");
    assert!(
        !out.contains("link.tar") && !out.contains("precious"),
        "{out}"
    );
    assert!(outside.join("precious").exists());
    assert!(dist.join("link.tar").symlink_metadata().is_ok());
}

#[test]
fn hashed_layout_is_read_and_cleaned() {
    let (root, dist) = setup("emd-hash");
    fs::remove_file(dist.join("good.tar")).unwrap();
    fs::remove_file(dist.join("bad.tar")).unwrap();
    fs::remove_file(dist.join("stray.tar")).unwrap();
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = filename-hash BLAKE2B 4\n",
    )
    .unwrap();
    let sub = |name: &str| -> PathBuf {
        let h = bytes_hex_digest(name.as_bytes(), "BLAKE2B").unwrap();
        let p = dist.join(&h[..1]);
        fs::create_dir_all(&p).unwrap();
        p.join(name)
    };
    fs::write(sub("good.tar"), "good").unwrap();
    fs::write(sub("bad.tar"), "bad").unwrap();
    fs::write(sub("gone.tar"), "zz").unwrap();
    let stray = sub("stray.tar");
    fs::write(&stray, "stray").unwrap();
    // A file straight in the directory is not part of a hashed layout.
    fs::write(dist.join("top.tar"), "t").unwrap();
    let (rc, out, err) = support::on(
        &root,
        &["emirrordist", "--delete", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("3 ok, 0 missing, 0 bad, 1 unused"), "{out}");
    assert!(out.contains("deleted "), "{out}");
    assert!(!stray.exists());
    assert!(dist.join("top.tar").exists());
}

#[test]
fn unsupported_layout_is_refused() {
    let (root, dist) = setup("emd-layout");
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = content-hash SHA512 8:8:8\n",
    )
    .unwrap();
    let before = snapshot(&root);
    let (rc, _, err) = support::on(
        &root,
        &["emirrordist", "--dry-run", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 2);
    assert!(err.contains("not supported"), "{err}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn json_rows_and_usage_errors() {
    let (root, dist) = setup("emd-json");
    let (rc, out, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--json",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 1);
    assert!(
        out.contains(r#""status":"missing","name":"gone.tar""#),
        "{out}"
    );
    assert!(
        out.lines()
            .last()
            .unwrap()
            .contains(r#""status":"summary""#),
        "{out}"
    );
    let (rc, _, err) = support::on(&root, &["emirrordist", "--dry-run"]);
    assert_eq!(rc, 2);
    assert!(err.contains("--distfiles is needed"), "{err}");
    let (rc, _, _) = support::on(&root, &["emirrordist", "--bogus", "--distfiles", &d(&dist)]);
    assert_eq!(rc, 2);
}
