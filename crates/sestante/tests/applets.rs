//! End-to-end: the applets over a hand-written VDB, read through each backend.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use portage_vdb::{FilesDb, InstalledDb};

/// A scratch root under the target directory, removed first.
fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sestante-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

fn entry(root: &Path, cat: &str, pf: &str, slot: &str, contents: &str) {
    let d = root.join("var/db/pkg").join(cat).join(pf);
    fs::create_dir_all(&d).unwrap();
    for (f, v) in [
        ("SLOT", slot),
        ("repository", "gentoo"),
        ("EAPI", "8"),
        ("CONTENTS", contents),
    ] {
        fs::write(d.join(f), format!("{v}\n")).unwrap();
    }
}

fn vdb(name: &str) -> PathBuf {
    let root = scratch(name);
    entry(
        &root,
        "sys-apps",
        "sed-4.10-r1",
        "0",
        "dir /bin\nobj /bin/sed d41d8cd98f00b204e9800998ecf8427e 1700000000\n\
         sym /bin/gsed -> sed 1700000000\ndir /usr/share/man",
    );
    entry(
        &root,
        "app-text",
        "flpsed-0.7.3",
        "0",
        "obj /usr/bin/flpsed d41d8cd98f00b204e9800998ecf8427e 1700000000",
    );
    entry(&root, "dev-lang", "python-3.12.1", "3.12/3.12", "");
    entry(&root, "dev-lang", "python-3.11.9", "3.11/3.11", "");
    root
}

fn sestante(args: &[&str]) -> (u8, String, String) {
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

fn on(root: &Path, args: &[&str]) -> (u8, String, String) {
    let r = root.to_str().unwrap();
    let mut v = vec![args[0], "--root", r];
    v.extend(&args[1..]);
    sestante(&v)
}

#[test]
fn qlist_lists_installed_packages_and_their_files() {
    let root = vdb("qlist-basic");
    assert_eq!(
        on(&root, &["qlist", "-I"]).1,
        "app-text/flpsed\ndev-lang/python\ndev-lang/python\nsys-apps/sed\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-ISv", "python"]).1,
        "dev-lang/python-3.11.9:3.11\ndev-lang/python-3.12.1:3.12\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-ISSR", "-e", "python"]).1,
        "dev-lang/python:3.11/3.11::gentoo\ndev-lang/python:3.12/3.12::gentoo\n"
    );
    assert_eq!(
        on(&root, &["qlist", "sed"]).1,
        "/usr/bin/flpsed\n/bin/sed\n/bin/gsed\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-e", "sys-apps/sed"]).1,
        "/bin/sed\n/bin/gsed\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-d", "-e", "sed"]).1,
        "/bin/\n/usr/share/man/\n"
    );
    assert_eq!(
        on(&root, &["qlist", "-os", "-e", "sed"]).1,
        "/bin/sed\n/bin/gsed\n"
    );
}

#[test]
fn debug_trees_are_hidden_unless_asked_for() {
    let root = scratch("qlist-debug");
    entry(
        &root,
        "app-misc",
        "dbg-1",
        "0",
        "obj /usr/bin/dbg d41d8cd98f00b204e9800998ecf8427e 1\n\
         obj /usr/lib/debug/bin/dbg.debug d41d8cd98f00b204e9800998ecf8427e 1\n\
         obj /usr/lib/debugger/x d41d8cd98f00b204e9800998ecf8427e 1",
    );
    assert_eq!(
        on(&root, &["qlist", "-e", "dbg"]).1,
        "/usr/bin/dbg\n/usr/lib/debugger/x\n"
    );
    assert_eq!(
        on(&root, &["qlist", "--showdebug", "-e", "dbg"]).1,
        "/usr/bin/dbg\n/usr/lib/debug/bin/dbg.debug\n/usr/lib/debugger/x\n"
    );
}

#[test]
fn exit_codes_follow_the_originals_and_usage_errors_are_two() {
    let root = vdb("qlist-rc");
    assert_eq!(on(&root, &["qlist", "-I", "nosuch"]).0, 1);
    assert_eq!(on(&root, &["qlist"]).0, 1);
    assert_eq!(on(&root, &["qlist", "-Z", "sed"]).0, 2);
    assert_eq!(
        on(&root, &["qlist", "-k", "sed"]).2,
        "qlist: -k is not implemented yet\n"
    );
    assert_eq!(sestante(&["nosuchapplet"]).0, 2);
}

#[test]
fn json_has_one_object_per_line() {
    let root = vdb("qlist-json");
    let (rc, out, _) = on(&root, &["qlist", "--json", "-I", "-e", "sed"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "{\"cpv\":\"sys-apps/sed-4.10-r1\",\"slot\":\"0\",\"repo\":\"gentoo\"}\n"
        )
    );
    let (_, out, _) = on(&root, &["qlist", "--json", "-s", "-e", "sed"]);
    assert_eq!(
        out,
        "{\"cpv\":\"sys-apps/sed-4.10-r1\",\"type\":\"sym\",\"path\":\"/bin/gsed\"}\n"
    );
}

#[test]
fn qatom_needs_no_database() {
    let (rc, out, _) = sestante(&["qatom", "sys-apps/portage-3.0.83-r1", "app-shells/bash"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "sys-apps portage 3.0.83 r1   \napp-shells bash <unset>    \n"
    );
    assert_eq!(sestante(&["qatom", "-p", "=a/b-1.0*"]).1, "=a/b-1.0*\n");
    assert_eq!(
        sestante(&["qatom", "--json", ">=a/b-1:2"]).1,
        "{\"category\":\"a\",\"pn\":\"b\",\"pv\":\"1\",\"pr\":null,\"slot\":\"2\",\"subslot\":null,\"repo\":null,\"pfx\":\">=\",\"sfx\":null}\n"
    );
    assert_eq!(sestante(&["qatom", "cat/@@bad"]).0, 2);
}

#[test]
fn a_symlink_name_selects_the_applet() {
    let argv: Vec<OsString> = vec!["/usr/bin/qatom".into(), "a/b-1".into()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(sestante::run_with(&argv, &mut out, &mut err), 0);
    assert_eq!(String::from_utf8(out).unwrap(), "a b 1    \n");
}

#[cfg(all(feature = "vdb-sqlite", feature = "vdb-redb"))]
#[test]
fn every_backend_gives_the_same_answers() {
    let root = vdb("backends");
    let files = FilesDb::new(&root);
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
    for args in [
        vec!["qlist", "-I"],
        vec!["qlist", "-ISvR", "python"],
        vec!["qlist", "sed"],
        vec!["qlist", "--json", "-o", "-e", "sed"],
    ] {
        let want = on(&root, &args);
        assert_eq!(want.0, 0, "{args:?}");
        for spec in [&s, &r] {
            let mut a = vec![args[0], "--vdb", spec.as_str()];
            a.extend(&args[1..]);
            assert_eq!(sestante(&a), want, "{spec} {args:?}");
        }
    }
}

#[test]
fn a_missing_database_is_an_error_and_is_not_created() {
    let root = scratch("missing");
    let p = root.join("none.sqlite");
    let (rc, _, err) = sestante(&["qlist", "--vdb", &format!("sqlite:{}", p.display()), "-I"]);
    assert_eq!(rc, 2, "{err}");
    assert!(!p.exists(), "a read must never create the database");
}

#[test]
fn the_database_is_not_changed_by_a_read() {
    let root = vdb("readonly");
    let db = FilesDb::new(&root);
    let before = db.generation().unwrap();
    on(&root, &["qlist", "sed"]);
    assert_eq!(db.generation().unwrap(), before);
}
