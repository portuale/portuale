//! Backlog #1162: `eclean-dist` checks an md5-cache entry's eclass checksums
//! and keeps the distfiles an in-tree installed version was built from.
//!
//! Grounding: PMS md5-dict cache, `_eclasses_` (the eclass names and their
//! checksums), and Portage 327efffc9 `lib/portage/cache/template.py`
//! (`validate_entry` rejects an entry whose eclass checksum no longer
//! matches); gentoolkit's `eclean` regenerates the metadata instead of
//! trusting the stale entry. The installed version's distfiles are `A` in
//! its saved environment (PMS "A"; Portage's `vartree` writes
//! `environment.bz2`), and a file is deleted only when it is known not to be
//! wanted (the charter's installation-health rule).

mod support;

use std::fs;
use std::path::Path;

use md5::{Digest, Md5};

const DIST: &str = "var/cache/distfiles";

fn put(root: &Path, rel: &str, bytes: usize) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, vec![b'x'; bytes]).unwrap();
}

fn md5_hex(bytes: &[u8]) -> String {
    let mut s = String::new();
    for b in Md5::digest(bytes) {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Writes `environment.bz2` of an installed package.
fn environment(root: &Path, cpv: &str, text: &str) {
    let d = root.join("var/db/pkg").join(cpv);
    fs::write(d.join("environment"), text).unwrap();
    support::sh(&d, "bzip2", &["environment"]);
}

/// A cache entry whose eclass checksum no longer matches the eclass file is
/// not believed: the current metadata comes from the `Manifest`.
#[test]
fn stale_eclass_checksum_invalidates_the_cache_entry() {
    let root = support::scratch("t1162-eclass");
    let repo = support::repo(&root, "gentoo");
    fs::create_dir_all(repo.join("eclass")).unwrap();
    fs::write(repo.join("eclass/myclass.eclass"), "# changed\n").unwrap();
    let ebuild = "EAPI=8\n";
    let old_eclass = md5_hex(b"# old\n");
    let eclasses = format!("myclass\t{old_eclass}");
    let engine = md5_hex(ebuild.as_bytes());
    support::ebuild(
        &repo,
        "app-misc",
        "eclasspkg-1",
        &[
            ("EAPI", "8"),
            ("SRC_URI", "https://h/old.tar.gz"),
            ("_eclasses_", &eclasses),
            ("_md5_", &engine),
        ],
    );
    fs::write(
        repo.join("app-misc/eclasspkg/Manifest"),
        "DIST new-1.tar.gz 10 BLAKE2B aa SHA512 bb\n",
    )
    .unwrap();
    put(&root, &format!("{DIST}/old.tar.gz"), 10);
    put(&root, &format!("{DIST}/new-1.tar.gz"), 10);
    put(&root, &format!("{DIST}/stray-1.tar.gz"), 10);
    let (rc, out, err) = support::on(&root, &["eclean-dist"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(root.join(DIST).join("new-1.tar.gz").exists(), "{out}");
    assert!(!root.join(DIST).join("stray-1.tar.gz").exists(), "{out}");
}

/// Opposite: a cache entry whose ebuild and eclass checksums match is
/// trusted, and its `SRC_URI` keeps the distfiles.
#[test]
fn fresh_eclass_checksum_keeps_the_cache_entry() {
    let root = support::scratch("t1162-eclass-fresh");
    let repo = support::repo(&root, "gentoo");
    let eclass = "# current\n";
    fs::create_dir_all(repo.join("eclass")).unwrap();
    fs::write(repo.join("eclass/myclass.eclass"), eclass).unwrap();
    let ebuild = "EAPI=8\n";
    let eclasses = format!("myclass\t{}", md5_hex(eclass.as_bytes()));
    let engine = md5_hex(ebuild.as_bytes());
    support::ebuild(
        &repo,
        "app-misc",
        "fresh-1",
        &[
            ("EAPI", "8"),
            ("SRC_URI", "https://h/keep-1.tar.gz"),
            ("_eclasses_", &eclasses),
            ("_md5_", &engine),
        ],
    );
    put(&root, &format!("{DIST}/keep-1.tar.gz"), 10);
    put(&root, &format!("{DIST}/stray-1.tar.gz"), 10);
    let (rc, out, err) = support::on(&root, &["eclean-dist"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(root.join(DIST).join("keep-1.tar.gz").exists(), "{out}");
    assert!(!root.join(DIST).join("stray-1.tar.gz").exists(), "{out}");
}

/// An installed version whose tree ebuild now names another distfile keeps
/// both: the ebuild's files and `A` from its saved environment.
#[test]
fn installed_version_keeps_the_distfiles_it_was_built_from() {
    let root = support::scratch("t1162-installed");
    support::entry(&root, "app-misc", "inst-1", "0", "", &[]);
    environment(&root, "app-misc/inst-1", "declare -- A=\"old-1.tar.gz\"\n");
    let repo = support::repo(&root, "gentoo");
    support::ebuild(
        &repo,
        "app-misc",
        "inst-1",
        &[("SRC_URI", "https://h/new-1.tar.gz")],
    );
    put(&root, &format!("{DIST}/old-1.tar.gz"), 10);
    put(&root, &format!("{DIST}/new-1.tar.gz"), 10);
    put(&root, &format!("{DIST}/stray-1.tar.gz"), 10);
    for args in [&["eclean-dist"][..], &["eclean-dist", "-d"][..]] {
        let (rc, out, err) = support::on(&root, args);
        assert_eq!(rc, 0, "{args:?}: {out}{err}");
        assert!(!out.contains("old-1.tar.gz"), "{args:?}: {out}");
        assert!(!out.contains("new-1.tar.gz"), "{args:?}: {out}");
        assert!(root.join(DIST).join("old-1.tar.gz").exists(), "{out}");
        assert!(root.join(DIST).join("new-1.tar.gz").exists(), "{out}");
    }
    assert!(!root.join(DIST).join("stray-1.tar.gz").exists());
}
