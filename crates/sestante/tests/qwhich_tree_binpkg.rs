//! `qwhich -t` and `-b` over a hand-written repository and `$PKGDIR`.
//!
//! Expected behaviour comes from portage-utils 0.97.1 `qwhich.c`
//! (`qwhich_main`: the trees are opened VDB, then binpkgs, then the tree; a
//! match prints the package's own path) and `libq/tree.c` (`tree_new`,
//! `tree_match_atom`, `tree_pkg_get_path`), and was read off the host's
//! `qwhich` on 2026-12-01: `qwhich -t at-spi2-core` prints the three
//! versions oldest first, `qwhich -td at-spi2-core` one directory,
//! `qwhich -tp at-spi2-core` one pretty atom per version.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use support::{ebuild, on, repo, scratch};

/// `var/db/repos/gentoo` with `sys-apps/sed-4.9`, `sys-apps/sed-4.10-r1`,
/// `app-text/flpsed-0.7.3` (a name that only ends in `sed`) and
/// `sys-apps/less-600`.
fn tree(name: &str) -> (PathBuf, PathBuf) {
    let root = scratch(name);
    let loc = repo(&root, "gentoo");
    let meta = [("SLOT", "0"), ("EAPI", "8")];
    for pf in ["sed-4.9", "sed-4.10-r1"] {
        ebuild(&loc, "sys-apps", pf, &meta);
    }
    ebuild(&loc, "app-text", "flpsed-0.7.3", &meta);
    ebuild(&loc, "sys-apps", "less-600", &meta);
    (root, loc)
}

/// The default `$PKGDIR` (`var/cache/binpkgs`) with one gpkg file and one
/// `Packages` stanza per `(category, package, pf, build id)`.
fn pkgdir(root: &Path, pkgs: &[(&str, &str, &str, u64)]) -> PathBuf {
    let dir = root.join("var/cache/binpkgs");
    let mut index = String::from("ARCH: amd64\nPACKAGES: 0\n\n");
    for (cat, pn, pf, build) in pkgs {
        let rel = format!("{cat}/{pn}/{pf}-{build}.gpkg.tar");
        let path = dir.join(&rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "x").unwrap();
        index.push_str(&format!("CPV: {cat}/{pf}\nSLOT: 0\nPATH: {rel}\n\n"));
    }
    fs::write(dir.join("Packages"), index).unwrap();
    dir
}

/// Every ebuild the atom names, one line each, oldest first: portage-utils
/// 0.97.1 `qwhich.c`, `qwhich_main` prints `<repo>/<CATEGORY>/<PN>/<PF>.ebuild`
/// for each match; the host's `qwhich -t at-spi2-core` lists the versions
/// ascending.
#[test]
fn tree_prints_every_ebuild_path_oldest_first() {
    let (root, loc) = tree("qwhich-t");
    let (rc, out, err) = on(&root, &["qwhich", "-t", "sed"]);
    assert_eq!(rc, 0, "{err}");
    let want = format!(
        "{loc}/sys-apps/sed/sed-4.9.ebuild\n{loc}/sys-apps/sed/sed-4.10-r1.ebuild\n",
        loc = loc.display()
    );
    assert_eq!(out, want);
}

/// `-d` prints the ebuild's directory and, since the original makes `-d`
/// imply `-l` (`qwhich.c`, `qwhich_main`), once per package; `-p` prints one
/// pretty atom per version. Host probes: `qwhich -td at-spi2-core` is one
/// line, `qwhich -tp at-spi2-core` is three.
#[test]
fn tree_dir_is_one_line_and_pretty_is_one_per_version() {
    let (root, loc) = tree("qwhich-tdp");
    let (rc, out, _) = on(&root, &["qwhich", "-td", "sys-apps/sed"]);
    assert_eq!(rc, 0);
    assert_eq!(out, format!("{}/sys-apps/sed\n", loc.display()));
    // `-d` implies `-l` in the original, which reports duplicates only once;
    // `-p` without `-v` prints the same pretty atom for each version.
    let (rc, out, _) = on(&root, &["qwhich", "-tp", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(out, "sys-apps/sed\nsys-apps/sed\n");
}

/// The atom is exploded and compared with the ebuild's own atom
/// (portage-utils 0.97.1 `libq/atom.c`, `atom_compare`): the category has to
/// agree and a version names one ebuild, while a bare name is the whole `PN`.
#[test]
fn tree_atoms_pick_the_category_and_the_version() {
    let (root, _) = tree("qwhich-tatom");
    let (rc, out, _) = on(&root, &["qwhich", "-t", "=sys-apps/sed-4.9"]);
    assert_eq!(rc, 0);
    assert!(out.ends_with("/sys-apps/sed/sed-4.9.ebuild\n"), "{out}");
    let (rc, out, _) = on(&root, &["qwhich", "-t", "sed-4.9"]);
    assert_eq!(rc, 0);
    assert!(out.ends_with("/sys-apps/sed/sed-4.9.ebuild\n"), "{out}");
    // `app-text/sed` names no package: the bare name is a package name, not
    // a substring of one, so `flpsed` does not match.
    let (rc, out, _) = on(&root, &["qwhich", "-t", "app-text/sed"]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

/// PMS 7.2: `cat/pn:slot` picks the ebuild whose `SLOT` matches; the tree
/// carries it only in `metadata/md5-cache`, which the search reads when the
/// atom asks for a slot (portage-utils 0.97.1 `libq/tree.c`, `tree_pkg_atom`).
#[test]
fn a_slot_in_the_atom_is_read_from_the_cache() {
    let (root, loc) = tree("qwhich-tslot");
    ebuild(
        &loc,
        "dev-lang",
        "python-3.12.1",
        &[("SLOT", "3.12/3.12"), ("EAPI", "8")],
    );
    let (rc, out, _) = on(&root, &["qwhich", "-t", "python:3.12"]);
    assert_eq!(rc, 0);
    assert!(
        out.ends_with("/dev-lang/python/python-3.12.1.ebuild\n"),
        "{out}"
    );
    let (rc, out, _) = on(&root, &["qwhich", "-t", "python:3.11"]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

/// `-b` reads `$PKGDIR` and prints the file each package is, oldest first:
/// portage-utils 0.97.1 `libq/tree.c` builds `<pkgdir>/<PATH>` from the
/// `Packages` stanza (or `<cat>/<pf>.tbz2` when it has none). 0.97.1's
/// `qwhich.c` rebuilds the name from the atom with a hardcoded `.tbz2`, which
/// names no file here, so the real file is printed instead.
#[test]
fn binpkg_prints_the_package_file() {
    let root = scratch("qwhich-b");
    let dir = pkgdir(
        &root,
        &[
            ("sys-apps", "sed", "sed-4.10-r1", 1),
            ("sys-apps", "sed", "sed-4.9", 1),
            ("app-text", "flpsed", "flpsed-0.7.3", 1),
        ],
    );
    let (rc, out, err) = on(&root, &["qwhich", "-b", "sed"]);
    assert_eq!(rc, 0, "{err}");
    let want = format!(
        "{dir}/sys-apps/sed/sed-4.9-1.gpkg.tar\n{dir}/sys-apps/sed/sed-4.10-r1-1.gpkg.tar\n",
        dir = dir.display()
    );
    assert_eq!(out, want);
    let (rc, out, _) = on(&root, &["qwhich", "-bd", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(out, format!("{}/sys-apps/sed\n", dir.display()));
    let (rc, out, _) = on(&root, &["qwhich", "-bp", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(out, "sys-apps/sed\nsys-apps/sed\n");
    let (rc, _, _) = on(&root, &["qwhich", "-b", "nosuch"]);
    assert_eq!(rc, 1);
}

/// A `$PKGDIR` that does not exist opens no tree and is no match
/// (portage-utils 0.97.1 `qwhich.c`, `qwhich_main`: `tree_open_binpkg` returns
/// NULL and the tree list stays empty).
#[test]
fn binpkg_dir_missing_is_no_match() {
    let root = scratch("qwhich-bnone");
    let (rc, out, err) = on(&root, &["qwhich", "-b", "sed"]);
    // The original opens no tree when `$PKGDIR` is absent and prints
    // nothing; there is no error either.
    assert_eq!((rc, out.as_str(), err.as_str()), (1, "", ""));
}

/// With both selectors the binpkg tree is read before the ebuild tree
/// (portage-utils 0.97.1 `qwhich.c`, `qwhich_main` fills the trees VDB, then
/// binpkg, then the overlays).
#[test]
fn tree_and_binpkg_together_show_both_kinds() {
    let (root, loc) = tree("qwhich-tb");
    let dir = pkgdir(&root, &[("sys-apps", "sed", "sed-4.10-r1", 7)]);
    let (rc, out, err) = on(&root, &["qwhich", "-tb", "sed"]);
    assert_eq!(rc, 0, "{err}");
    let want = format!(
        "{dir}/sys-apps/sed/sed-4.10-r1-7.gpkg.tar\n\
         {loc}/sys-apps/sed/sed-4.9.ebuild\n{loc}/sys-apps/sed/sed-4.10-r1.ebuild\n",
        dir = dir.display(),
        loc = loc.display()
    );
    assert_eq!(out, want);
}

/// `--json` is sestante's own shape and `-t` keeps it: the matched CPV and the
/// path text mode would have printed.
#[test]
fn json_carries_the_cpv_and_the_path() {
    let (root, loc) = tree("qwhich-json");
    let (rc, out, _) = on(&root, &["qwhich", "-t", "--json", "sed"]);
    assert_eq!(rc, 0);
    let want = format!(
        "{{\"cpv\":\"sys-apps/sed-4.9\",\"path\":\"{loc}/sys-apps/sed/sed-4.9.ebuild\"}}\n\
         {{\"cpv\":\"sys-apps/sed-4.10-r1\",\"path\":\"{loc}/sys-apps/sed/sed-4.10-r1.ebuild\"}}\n",
        loc = loc.display()
    );
    assert_eq!(out, want);
}

/// The original reads the tree when no selector is given (portage-utils 0.97.1
/// `qwhich.c`, `qwhich_main`); sestante has no such default yet, so it names
/// the selectors instead. `-R`, `-f`, `-l`, `-T`, `-A` and `-F` stay refused.
#[test]
fn a_missing_search_location_is_refused() {
    let (root, _) = tree("qwhich-nosel");
    // The original looks in the tree when no selector is given; that default
    // is not here yet, so the run says which selector to use.
    let (rc, _, err) = on(&root, &["qwhich", "sed"]);
    assert_eq!(rc, 2);
    assert!(err.contains("use -I, -t or -b"), "{err}");
    // `-R`, `-l`, `-f`, `-T`, `-A` and `-F` are still unimplemented.
    let (rc, _, err) = on(&root, &["qwhich", "-t", "-R", "sed"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not implemented"), "{err}");
}
