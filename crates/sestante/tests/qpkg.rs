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
fn forms_that_write_are_refused() {
    let root = scratch("qpkg-refuse");
    let dir = root.join("pk");
    pkgdir(&dir, &[("app-misc", "a-1", 10)]);
    let d = dir.to_str().unwrap();
    for args in [vec!["-c", "-P", d], vec!["-E", "-P", d], vec!["app-misc/a"]] {
        let mut v = vec!["qpkg"];
        v.extend(args);
        let (rc, _, err) = on(&root, &v);
        assert_eq!(rc, 2);
        assert!(err.contains("files: not implemented yet"), "{err}");
    }
    assert!(dir.join("app-misc/a-1.gpkg.tar").exists());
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
