//! `qpkg`: listing and pretend-cleaning a hand-built `$PKGDIR`.

mod support;

use std::fs;
use std::path::Path;

use support::{ebuild, entry, on, repo, scratch};

/// A `$PKGDIR` with an index and a file of `size` bytes for each `cat/pf`.
fn pkgdir(dir: &Path, pkgs: &[(&str, &str, usize)]) {
    let mut index = String::from("ARCH: amd64\nPACKAGES: 0\n\n");
    for (cat, pf, size) in pkgs {
        let rel = format!("{cat}/{pf}.gpkg.tar");
        fs::create_dir_all(dir.join(cat)).unwrap();
        fs::write(dir.join(&rel), vec![b'x'; *size]).unwrap();
        index.push_str(&format!(
            "CPV: {cat}/{pf}\nSLOT: 0\nSIZE: {size}\nPATH: {rel}\n\n"
        ));
    }
    fs::write(dir.join("Packages"), index).unwrap();
}

#[test]
fn pretend_clean_lists_what_is_not_installed() {
    let root = scratch("qpkg-clean");
    let dir = root.join("pk");
    pkgdir(
        &dir,
        &[("app-misc", "kept-1", 2048), ("app-misc", "gone-1", 4096)],
    );
    entry(&root, "app-misc", "kept-1", "0", "", &[]);
    let d = dir.to_str().unwrap();
    let (rc, out, _) = on(&root, &["qpkg", "-c", "-p", "-P", d]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        " [   4 KiB ] app-misc/gone-1\n * Total space that would be freed in packages directory: 4 KiB\n"
    );
    assert!(dir.join("app-misc/gone-1.gpkg.tar").exists());
}

#[test]
fn eclean_lists_what_the_tree_lacks() {
    let root = scratch("qpkg-eclean");
    let dir = root.join("pk");
    pkgdir(
        &dir,
        &[("app-misc", "in-1", 1024), ("app-misc", "out-1", 1024)],
    );
    let loc = repo(&root, "gentoo");
    ebuild(&loc, "app-misc", "in-1", &[("SLOT", "0")]);
    let (rc, out, _) = on(&root, &["qpkg", "-E", "-p", "-P", dir.to_str().unwrap()]);
    assert_eq!(rc, 0);
    assert!(out.contains("app-misc/out-1") && !out.contains("app-misc/in-1"));
}

#[test]
fn listing_by_name_and_json() {
    let root = scratch("qpkg-list");
    let dir = root.join("pk");
    pkgdir(&dir, &[("app-misc", "a-1", 10), ("sys-apps", "b-2", 20)]);
    let d = dir.to_str().unwrap();
    let (rc, out, _) = on(&root, &["qpkg", "-l", "-P", d, "b"]);
    assert_eq!((rc, out.as_str()), (0, "sys-apps/b-2\n"));
    let (rc, out, _) = on(&root, &["qpkg", "-l", "-P", d, "--json", "app-misc/a"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with(r#"{"cpv":"app-misc/a-1","slot":"0","path":""#));
    assert!(out.trim_end().ends_with(r#""bytes":10}"#), "{out}");
    let (rc, _, _) = on(&root, &["qpkg", "-l", "-P", d, "nothing"]);
    assert_eq!(rc, 1);
}

#[test]
fn building_is_refused() {
    let root = scratch("qpkg-refuse");
    let dir = root.join("pk");
    pkgdir(&dir, &[("app-misc", "a-1", 10)]);
    let (rc, _, err) = on(&root, &["qpkg", "-P", dir.to_str().unwrap(), "app-misc/a"]);
    assert_eq!(rc, 2);
    assert!(err.contains("files: not implemented yet"), "{err}");
    assert!(dir.join("app-misc/a-1.gpkg.tar").exists());
}

#[test]
fn clean_deletes_only_uninstalled_packages() {
    let root = scratch("qpkg-del");
    let dir = root.join("pk");
    pkgdir(
        &dir,
        &[
            ("app-misc", "kept-1", 2048),
            ("app-misc", "gone-1", 4096),
            ("app-misc", "gone-2", 1024),
        ],
    );
    entry(&root, "app-misc", "kept-1", "0", "", &[]);
    fs::write(dir.join("unrelated.txt"), "mine").unwrap();
    let d = dir.to_str().unwrap();
    // Pretend changes nothing.
    let (rc, out, _) = on(&root, &["qpkg", "-c", "-p", "-P", d]);
    assert_eq!(rc, 0);
    assert!(out.contains("Total space that would be freed"), "{out}");
    assert!(dir.join("app-misc/gone-1.gpkg.tar").exists());
    // A named atom limits the deletion to it.
    let (rc, out, _) = on(&root, &["qpkg", "-c", "-P", d, "gone-2"]);
    assert_eq!(rc, 0);
    assert!(
        out.contains("app-misc/gone-2") && !out.contains("gone-1"),
        "{out}"
    );
    assert!(
        out.contains("Total space freed in packages directory"),
        "{out}"
    );
    assert!(!dir.join("app-misc/gone-2.gpkg.tar").exists());
    assert!(dir.join("app-misc/gone-1.gpkg.tar").exists());
    // Then the rest; the installed package and unrelated files stay.
    let (rc, _, _) = on(&root, &["qpkg", "-c", "-P", d]);
    assert_eq!(rc, 0);
    assert!(!dir.join("app-misc/gone-1.gpkg.tar").exists());
    assert!(dir.join("app-misc/kept-1.gpkg.tar").exists());
    assert_eq!(fs::read(dir.join("unrelated.txt")).unwrap(), b"mine");
    assert!(dir.join("Packages").exists());
}

#[test]
fn eclean_deletes_what_the_tree_lacks() {
    let root = scratch("qpkg-edel");
    let dir = root.join("pk");
    pkgdir(
        &dir,
        &[("app-misc", "in-1", 1024), ("app-misc", "out-1", 1024)],
    );
    let loc = repo(&root, "gentoo");
    ebuild(&loc, "app-misc", "in-1", &[("SLOT", "0")]);
    let (rc, _, _) = on(&root, &["qpkg", "-E", "-P", dir.to_str().unwrap()]);
    assert_eq!(rc, 0);
    assert!(dir.join("app-misc/in-1.gpkg.tar").exists());
    assert!(!dir.join("app-misc/out-1.gpkg.tar").exists());
}

#[test]
fn pretend_make_names_the_installed_matches() {
    let root = scratch("qpkg-make");
    entry(&root, "app-misc", "a-1", "0", "", &[]);
    let (rc, out, _) = on(&root, &["qpkg", "-p", "a"]);
    assert_eq!(rc, 0);
    assert!(
        out.starts_with(" - app-misc/a-1:\n * Packages can be found in "),
        "{out}"
    );
}
