//! `eclean`, `eclean-dist` and `eclean-pkg` on hand-built distfile and binary package directories.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const DIST: &str = "var/cache/distfiles";
const PKG: &str = "var/cache/binpkgs";

fn put(root: &Path, rel: &str, bytes: usize) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, vec![b'x'; bytes]).unwrap();
}

/// Makes the file `days` days old.
fn age(root: &Path, rel: &str, days: u64) {
    let f = fs::File::options()
        .write(true)
        .open(root.join(rel))
        .unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(days * 86400))
        .unwrap();
}

/// Every file under `root`, symlinks as links, with its bytes.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                walk(&p, out);
            } else if m.is_symlink() {
                out.insert(
                    p.clone(),
                    fs::read_link(&p)
                        .unwrap()
                        .into_os_string()
                        .into_encoded_bytes(),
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

/// An installed package `app-misc/inst-1` using `inst-1.tar.gz`, a tree
/// package `app-misc/intree-2` using `intree-2.tar.gz` (fetch restricted)
/// and loose distfiles.
fn dist_root(name: &str) -> PathBuf {
    let root = support::scratch(name);
    support::entry(
        &root,
        "app-misc",
        "inst-1",
        "0",
        "",
        &[("SRC_URI", "https://h/p/inst-1.tar.gz")],
    );
    let repo = support::repo(&root, "gentoo");
    support::ebuild(
        &repo,
        "app-misc",
        "intree-2",
        &[
            ("SRC_URI", "https://h/intree-2.tar.gz -> renamed.tar.gz"),
            ("RESTRICT", "fetch"),
        ],
    );
    put(&root, &format!("{DIST}/inst-1.tar.gz"), 10);
    put(&root, &format!("{DIST}/renamed.tar.gz"), 10);
    put(&root, &format!("{DIST}/stray-1.tar.gz"), 3000);
    put(&root, &format!("{DIST}/other.zip"), 10);
    root
}

#[test]
fn pretend_reports_and_writes_nothing() {
    let root = dist_root("ec-pretend");
    let before = snapshot(&root);
    let (rc, out, err) = support::on(&root, &["eclean", "distfiles", "-p"]);
    assert_eq!(rc, 0, "{err}");
    assert!(
        out.contains("stray-1.tar.gz") && out.contains("other.zip"),
        "{out}"
    );
    assert!(!out.contains("inst-1") && !out.contains("renamed"), "{out}");
    assert!(out.contains("that would be freed"), "{out}");
    assert_eq!(snapshot(&root), before);
    let (rc, out, _) = support::on(&root, &["eclean-dist", "-p", "-q"]);
    assert_eq!((rc, out.as_str()), (0, ""));
    assert_eq!(snapshot(&root), before);
}

#[test]
fn default_deletes_only_what_nothing_keeps() {
    let root = dist_root("ec-delete");
    let (rc, out, err) = support::on(&root, &["eclean-dist"]);
    assert_eq!(rc, 0, "{out}{err}");
    let left: Vec<_> = fs::read_dir(root.join(DIST))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(root.join(DIST).join("inst-1.tar.gz").exists());
    assert!(root.join(DIST).join("renamed.tar.gz").exists());
    // Nothing left to clean is still success.
    assert_eq!(support::on(&root, &["eclean-dist"]).0, 0);
}

#[test]
fn deep_keeps_only_installed_unless_protected() {
    let root = dist_root("ec-deep");
    let (rc, _, _) = support::on(&root, &["eclean", "distfiles", "-d", "-p"]);
    assert_eq!(rc, 0);
    let (_, out, _) = support::on(&root, &["eclean", "distfiles", "-d", "-p"]);
    assert!(out.contains("renamed.tar.gz"), "{out}");
    let (_, out, _) = support::on(&root, &["eclean", "distfiles", "-d", "-f", "-p"]);
    assert!(
        !out.contains("renamed.tar.gz") && out.contains("stray"),
        "{out}"
    );
    let (_, out, _) = support::on(&root, &["eclean-dist", "--deep", "-p", "--json"]);
    assert!(
        out.contains(r#""removed":false"#) && out.contains("renamed.tar.gz"),
        "{out}"
    );
}

#[test]
fn time_size_and_exclude_limits() {
    let root = dist_root("ec-limits");
    age(&root, &format!("{DIST}/stray-1.tar.gz"), 20);
    let (_, out, _) = support::on(&root, &["eclean-dist", "-p", "-t", "2w"]);
    assert!(
        out.contains("stray-1") && !out.contains("other.zip"),
        "{out}"
    );
    let (_, out, _) = support::on(&root, &["eclean-dist", "-p", "-t", "30d"]);
    assert!(!out.contains("stray-1"), "{out}");
    let (_, out, _) = support::on(&root, &["eclean-dist", "-p", "-s", "1K"]);
    assert!(
        !out.contains("stray-1") && out.contains("other.zip"),
        "{out}"
    );
    let ex = root.join("exclude");
    fs::write(&ex, "# keep\n^stray\n").unwrap();
    let (_, out, _) = support::on(&root, &["eclean-dist", "-p", "-e", ex.to_str().unwrap()]);
    assert!(
        !out.contains("stray-1") && out.contains("other.zip"),
        "{out}"
    );
    let (rc, _, err) = support::on(&root, &["eclean-dist", "-t", "soon"]);
    assert_eq!(rc, 2, "{err}");
}

#[test]
fn symlinks_and_directories_are_never_followed_or_removed() {
    let root = dist_root("ec-escape");
    let outside = root.join("outside.txt");
    fs::write(&outside, "precious").unwrap();
    let outdir = root.join("outdir");
    put(&root, "outdir/victim", 5);
    let d = root.join(DIST);
    std::os::unix::fs::symlink(&outside, d.join("link.txt")).unwrap();
    std::os::unix::fs::symlink(&outdir, d.join("linkdir")).unwrap();
    fs::create_dir_all(d.join("git3-src")).unwrap();
    put(&root, &format!("{DIST}/git3-src/obj"), 5);
    let (rc, out, err) = support::on(&root, &["eclean-dist"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!out.contains("link"), "{out}");
    assert_eq!(fs::read_to_string(&outside).unwrap(), "precious");
    assert!(outdir.join("victim").exists());
    assert!(d.join("git3-src/obj").exists());
    assert!(
        fs::symlink_metadata(d.join("link.txt"))
            .unwrap()
            .is_symlink()
    );
    assert!(!d.join("stray-1.tar.gz").exists());
}

#[test]
fn interactive_and_unknown_forms_are_refused() {
    let root = dist_root("ec-refuse");
    let before = snapshot(&root);
    for args in [
        &["eclean-dist", "-i"][..],
        &["eclean", "distfiles", "--interactive"],
        &["eclean", "bogus"],
        &["eclean"],
        &["eclean-pkg", "--changed-deps"],
        &["eclean-dist", "extra"],
    ] {
        assert_eq!(support::on(&root, args).0, 2, "{args:?}");
    }
    assert_eq!(snapshot(&root), before);
}

fn binpkg(root: &Path, cpv: &str) {
    let (cat, pf) = cpv.split_once('/').unwrap();
    let seg = portage_binpkg::xpak_segment(&[
        ("CATEGORY", cat.as_bytes()),
        ("PF", pf.as_bytes()),
        ("SLOT", b"0"),
        ("EAPI", b"8"),
    ]);
    let path = root.join(PKG).join(cat).join(format!("{pf}.tbz2"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, portage_binpkg::join_tbz2(b"BZh-pretend", &seg)).unwrap();
}

fn pkg_root(name: &str) -> PathBuf {
    let root = support::scratch(name);
    support::entry(&root, "app-misc", "inst-1", "0", "", &[]);
    let repo = support::repo(&root, "gentoo");
    support::ebuild(&repo, "app-misc", "intree-2", &[]);
    for c in [
        "app-misc/inst-1",
        "app-misc/inst-0.9",
        "app-misc/intree-2",
        "app-misc/gone-3",
    ] {
        binpkg(&root, c);
    }
    root
}

#[test]
fn packages_pretend_writes_nothing() {
    let root = pkg_root("ec-pkg-pretend");
    assert_eq!(support::on(&root, &["emaint", "--fix", "binhost"]).0, 0);
    let before = snapshot(&root);
    let (rc, out, err) = support::on(&root, &["eclean-pkg", "-p"]);
    assert_eq!(rc, 0, "{err}");
    assert!(out.contains("inst-0.9") && out.contains("gone-3"), "{out}");
    assert!(
        !out.contains("app-misc/inst-1") && !out.contains("intree-2"),
        "{out}"
    );
    assert_eq!(snapshot(&root), before);
    let (_, out, _) = support::on(&root, &["eclean", "packages", "-p", "-d"]);
    assert!(out.contains("intree-2"), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn packages_delete_and_rewrite_the_index() {
    let root = pkg_root("ec-pkg-delete");
    assert_eq!(support::on(&root, &["emaint", "--fix", "binhost"]).0, 0);
    age(&root, &format!("{PKG}/app-misc/gone-3.tbz2"), 40);
    let (rc, out, err) = support::on(&root, &["eclean-pkg", "-t", "1m"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!root.join(PKG).join("app-misc/gone-3.tbz2").exists());
    assert!(
        root.join(PKG).join("app-misc/inst-0.9.tbz2").exists(),
        "too new for -t"
    );
    let (rc, _, err) = support::on(&root, &["eclean", "packages", "-d"]);
    assert_eq!(rc, 0, "{err}");
    assert!(root.join(PKG).join("app-misc/inst-1.tbz2").exists());
    assert!(!root.join(PKG).join("app-misc/intree-2.tbz2").exists());
    let idx = fs::read_to_string(root.join(PKG).join("Packages")).unwrap();
    assert!(
        idx.contains("PACKAGES: 1\n") && idx.contains("CPV: app-misc/inst-1\n"),
        "{idx}"
    );
    assert!(!idx.contains("gone-3"), "{idx}");
    assert!(!root.join(PKG).join("Packages.eclean-tmp").exists());
    assert_eq!(support::on(&root, &["emaint", "binhost"]).0, 0);
}

#[test]
fn package_directory_symlinks_do_not_escape() {
    let root = pkg_root("ec-pkg-escape");
    let outside = root.join("elsewhere");
    put(&root, "elsewhere/gone-9.tbz2", 4);
    let target = fs::read(root.join(PKG).join("app-misc/gone-3.tbz2")).unwrap();
    fs::write(outside.join("gone-9.tbz2"), &target).unwrap();
    std::os::unix::fs::symlink(&outside, root.join(PKG).join("sys-evil")).unwrap();
    std::os::unix::fs::symlink(
        root.join(PKG).join("app-misc/gone-3.tbz2"),
        root.join(PKG).join("app-misc/link-1.tbz2"),
    )
    .unwrap();
    let (rc, out, err) = support::on(&root, &["eclean-pkg"]);
    let _ = (rc, out, err);
    assert!(outside.join("gone-9.tbz2").exists());
    assert!(fs::symlink_metadata(root.join(PKG).join("app-misc/link-1.tbz2")).is_ok());
}

#[test]
fn missing_directories() {
    let root = support::scratch("ec-missing");
    support::repo(&root, "gentoo");
    assert_eq!(support::on(&root, &["eclean-dist"]).0, 2);
    assert_eq!(support::on(&root, &["eclean-pkg"]).0, 2);
    assert_eq!(support::on(&root, &["eclean-pkg", "-i"]).0, 0);
}
