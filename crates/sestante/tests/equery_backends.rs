#![cfg(all(feature = "vdb-sqlite", feature = "vdb-redb"))]
//! The installed-package `equery` modules answer the same on every backend.
//!
//! The backend is not observable: the VDB files are the answer (the invariant
//! the q* applets already assert in `tests/applets.rs`). The modules that read
//! only the installed database are `list`, `has`, `hasuse`, `belongs`, `files`,
//! `size`, `depends` and `check`; `meta`/`depgraph`/`which`/`uses` also read the
//! repository tree and are out of scope here.

mod support;

use std::ffi::OsString;
use std::path::PathBuf;

use support::{entry, scratch};

/// Runs the multicall binary in-process.
fn run(args: &[&str]) -> (u8, String, String) {
    let argv: Vec<OsString> = std::iter::once("sestante")
        .chain(args.iter().copied())
        .map(Into::into)
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let rc = sestante::run_with(&argv, &mut out, &mut err);
    (
        rc,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// A root with the files `sed` installed, so `size` and `check` read both the
/// database and the disk.
fn vdb(name: &str) -> PathBuf {
    let r = scratch(name);
    std::fs::create_dir_all(r.join("bin")).unwrap();
    std::fs::write(r.join("bin/sed"), "0123456789").unwrap();
    std::os::unix::fs::symlink("sed", r.join("bin/gsed")).unwrap();
    entry(
        &r,
        "sys-apps",
        "sed-4.10-r1",
        "0",
        "dir /bin\nobj /bin/sed d41d8cd98f00b204e9800998ecf8427e 1700000000\n\
         sym /bin/gsed -> sed 1700000001\n",
        &[
            ("IUSE", "+nls acl -static"),
            ("USE", "nls"),
            ("LICENSE", "GPL-3+"),
            ("RDEPEND", "app-text/flpsed"),
        ],
    );
    entry(&r, "app-text", "flpsed-0.7.3", "0", "", &[("IUSE", "nls")]);
    r
}

#[test]
fn every_equery_backend_gives_the_same_answers() {
    let root = vdb("equery-backends");
    let root_s = root.to_str().unwrap();
    let files = portage_vdb::FilesDb::new(&root);
    let sqlite = root.join("vdb.sqlite");
    let redb = root.join("vdb.redb");
    portage_vdb::copy_all(
        &files,
        &portage_vdb::SqliteDb::open(&sqlite).unwrap(),
        false,
    )
    .unwrap();
    portage_vdb::copy_all(&files, &portage_vdb::RedbDb::open(&redb).unwrap(), false).unwrap();
    let (s, r) = (
        format!("sqlite:{}", sqlite.display()),
        format!("redb:{}", redb.display()),
    );
    let cases: &[&[&str]] = &[
        &["list", "sed"],
        &["has", "USE", "nls"],
        &["hasuse", "nls"],
        &["belongs", "/bin/sed"],
        &["files", "sed"],
        &["size", "sed"],
        &["depends", "flpsed"],
        &["check", "sed"],
        // The JSON shapes must not depend on the backend either.
        &["--json", "list", "sed"],
        &["--json", "has", "--package", "sed", "LICENSE"],
        &["--json", "hasuse", "nls"],
    ];
    for args in cases {
        let mut want_args = vec!["equery", "--root", root_s];
        want_args.extend_from_slice(args);
        let want = run(&want_args);
        assert!(want.0 <= 1, "{args:?}: {want:?}");
        for spec in [&s, &r] {
            let mut full = vec!["equery", "--root", root_s, "--vdb", spec.as_str()];
            full.extend_from_slice(args);
            assert_eq!(run(&full), want, "{spec} {args:?}");
        }
    }
}
