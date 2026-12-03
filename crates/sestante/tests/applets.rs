//! End-to-end: the applets over a hand-written VDB, read through each backend.
//!
//! Expected behaviour comes from portage-utils 0.97.1 for the q* applets and
//! from the VDB format (the `CONTENTS`, `SLOT`, `IUSE` and `*DEPEND` files)
//! for what they read; each test names the file and function. `--json`,
//! `--vdb`/`--root`, the multicall dispatch and the read-only proof are
//! sestante's own, from `LLM/09.857-sestante-multicall.opus.md` §1-§3.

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

/// Writes one more file into an installed entry.
fn extra(root: &Path, cat: &str, pf: &str, name: &str, text: &str) {
    fs::write(root.join("var/db/pkg").join(cat).join(pf).join(name), text).unwrap();
}

/// The `vdb()` packages plus the files `sed` installed, really on disk:
/// `/bin/sed` (10 bytes), a hard link `/bin/sed2` to it and the symlink
/// `/bin/gsed` -> `sed`.
fn with_files(name: &str) -> PathBuf {
    let root = vdb(name);
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::write(root.join("bin/sed"), "0123456789").unwrap();
    fs::hard_link(root.join("bin/sed"), root.join("bin/sed2")).unwrap();
    std::os::unix::fs::symlink("sed", root.join("bin/gsed")).unwrap();
    extra(
        &root,
        "sys-apps",
        "sed-4.10-r1",
        "CONTENTS",
        "dir /bin\nobj /bin/sed d41d8cd98f00b204e9800998ecf8427e 1\nobj /bin/sed2 d41d8cd98f00b204e9800998ecf8427e 1\n\
         sym /bin/gsed -> sed 1\ndir /usr/share/man\n",
    );
    extra(
        &root,
        "sys-apps",
        "sed-4.10-r1",
        "IUSE",
        "+nls acl -static\n",
    );
    extra(&root, "app-text", "flpsed-0.7.3", "IUSE", "nls\n");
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

/// `qlist -I` lists installed packages, `-S`/`-R` add the slot and repo,
/// `-d` prints directories and `-o`/`-s` narrow the entry type
/// (portage-utils 0.97.1 `qlist.c:426-476` reads the flags, `qlist_cb` at
/// `:348-424` prints the `CONTENTS` lines, and the default format is built at
/// `:484-512`).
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

/// `/usr/lib/debug` and `/usr/src/debug` are hidden unless `--showdebug`
/// (portage-utils 0.97.1 `qlist.c:394-399`, long option at `:35`).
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

/// Exit 0 when something matched and 1 when nothing did, the original's rule
/// (portage-utils 0.97.1 `qlist.c:547-548`); usage errors are 2 by the
/// sestante decision in plan §2. `-k`/`-t` switch the source; their files
/// mode is still refused with its own message.
#[test]
fn exit_codes_follow_the_originals_and_usage_errors_are_two() {
    let root = vdb("qlist-rc");
    assert_eq!(on(&root, &["qlist", "-I", "nosuch"]).0, 1);
    assert_eq!(on(&root, &["qlist"]).0, 1);
    assert_eq!(on(&root, &["qlist", "-Z", "sed"]).0, 2);
    assert_eq!(
        on(&root, &["qlist", "-k", "sed"]).2,
        "qlist: listing the files of binary packages or the tree is not implemented yet; add -I for package names\n"
    );
    assert_eq!(sestante(&["nosuchapplet"]).0, 2);
}

/// `--json` is sestante's own output mode, not an original option: one JSON
/// object per line with the field names plan §2 fixes (`cpv`/`slot`/`repo`
/// and the entry `type`/`path`).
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

/// `qatom` splits atoms without opening a database and `-p` prints one as
/// typed (portage-utils 0.97.1 `qatom.c:37-122`); `--json` is sestante's own
/// (plan §2), and a malformed atom is exit 2 by sestante's decision where the
/// host's lenient parser exits 0 (`LLM/code-notes/sestante/applets/qatom.md`).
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

/// Multicall dispatch: `argv[0]` names the applet (plan §1.1, owner decision
/// 2026-11-29); no original is involved.
#[test]
fn a_symlink_name_selects_the_applet() {
    let argv: Vec<OsString> = vec!["/usr/bin/qatom".into(), "a/b-1".into()];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(sestante::run_with(&argv, &mut out, &mut err), 0);
    assert_eq!(String::from_utf8(out).unwrap(), "a b 1    \n");
}

/// The same `qlist` query over the `files`, SQLite and redb backends gives
/// identical output (plan §3 S0 and §4; the VDB format is the answer, the
/// backend is not observable).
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

/// A read never creates its database: `--vdb sqlite:PATH` on a missing path is
/// exit 2 (plan §2, the read-only proof; `ReadDb` exposes no write).
#[test]
fn a_missing_database_is_an_error_and_is_not_created() {
    let root = scratch("missing");
    let p = root.join("none.sqlite");
    let (rc, _, err) = sestante(&["qlist", "--vdb", &format!("sqlite:{}", p.display()), "-I"]);
    assert_eq!(rc, 2, "{err}");
    assert!(!p.exists(), "a read must never create the database");
}

/// A read never changes the database generation (plan §2, the second
/// read-only proof; the original q* tools only read the VDB too).
#[test]
fn the_database_is_not_changed_by_a_read() {
    let root = vdb("readonly");
    let db = FilesDb::new(&root);
    let before = db.generation().unwrap();
    on(&root, &["qlist", "sed"]);
    assert_eq!(db.generation().unwrap(), before);
}

/// `qfile` finds owners by path, bare name and directory, and honours `-v`,
/// `-S`, `-q`, `-F`, `-d` and `-o` (portage-utils 0.97.1 `qfile.c:481-619`
/// reads the flags, `qfile_cb` at `:159-326` matches `CONTENTS`, and `-o` is
/// the `non_orphans` inversion at `:590-605`).
#[test]
fn qfile_finds_owners_by_path_and_by_name() {
    let root = with_files("qfile");
    assert_eq!(
        on(&root, &["qfile", "/bin/sed"]).1,
        "sys-apps/sed: /bin/sed\n"
    );
    assert_eq!(
        on(&root, &["qfile", "-v", "/bin/gsed"]).1,
        "sys-apps/sed-4.10-r1: /bin/gsed -> sed\n"
    );
    assert_eq!(
        on(&root, &["qfile", "-S", "/bin/sed"]).1,
        "sys-apps/sed:0: /bin/sed\n"
    );
    assert_eq!(on(&root, &["qfile", "-q", "/bin/sed"]).1, "sys-apps/sed\n");
    assert_eq!(
        on(
            &root,
            &["qfile", "-F", "%{CATEGORY}|%{PN}|%{SLOT}", "/bin/sed"]
        )
        .1,
        "sys-apps|sed|0: /bin/sed\n"
    );
    // A bare name matches that file name anywhere; directories only with -d.
    assert_eq!(on(&root, &["qfile", "sed"]).1, "sys-apps/sed: /bin/sed\n");
    assert_eq!(on(&root, &["qfile", "man"]).0, 1);
    assert_eq!(
        on(&root, &["qfile", "-d", "man"]).1,
        "sys-apps/sed: /usr/share/man\n"
    );
    // A directory is owned too, by path.
    assert_eq!(
        on(&root, &["qfile", "/usr/share/man"]).1,
        "sys-apps/sed: /usr/share/man\n"
    );
    assert_eq!(on(&root, &["qfile", "/nonexistent"]).0, 1);
    // -o: nothing to report for a file that has an owner.
    assert_eq!(
        on(&root, &["qfile", "-o", "/bin/sed"]),
        (0, String::new(), String::new())
    );
    assert_eq!(
        on(&root, &["qfile", "--json", "/bin/gsed"]).1,
        "{\"cpv\":\"sys-apps/sed-4.10-r1\",\"slot\":\"0\",\"type\":\"sym\",\"path\":\"/bin/gsed\",\"target\":\"sed\"}\n"
    );
}

/// A directory argument reached through a symlink is tried under its real
/// path too (portage-utils 0.97.1 `qfile.c:416-438` records the real
/// dirname, and `qfile_cb` compares it at `:242-248`).
#[test]
fn qfile_follows_a_symlinked_directory_in_the_argument() {
    let root = with_files("qfile-link");
    std::os::unix::fs::symlink("bin", root.join("sbin")).unwrap();
    assert_eq!(
        on(&root, &["qfile", "/sbin/sed"]).1,
        "sys-apps/sed: /bin/sed\n"
    );
}

/// One `(dev, ino)` set for the whole run, so a hard link counts once, with
/// `-b`/`-S`/`-i` changing the units, the totals line and the ignored names
/// (portage-utils 0.97.1 `qsize.c:103-185`, units at `:219-224`, totals at
/// `:265-282`).
#[test]
fn qsize_counts_hard_links_once_and_reports_units() {
    let root = with_files("qsize");
    let (rc, out, _) = on(&root, &["qsize", "sys-apps/sed"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "sys-apps/sed: 3 files (2 unique), 2 non-files, 13\n")
    );
    assert_eq!(
        on(&root, &["qsize", "-b", "sed"]).1,
        "sys-apps/sed: 3 files (2 unique), 2 non-files, 13 bytes\n"
    );
    assert_eq!(
        on(&root, &["qsize", "-Sb", "sed"]).1,
        "Totals: 3 files (2 unique), 2 non-files, 13 bytes\n"
    );
    assert_eq!(
        on(&root, &["qsize", "-e", "sed"]).0,
        2,
        "-e is not a qsize option"
    );
    // -i leaves the matching names out and counts them.
    let (_, out, _) = on(&root, &["qsize", "-i", "sed2", "sed"]);
    assert_eq!(
        out,
        "sys-apps/sed: 2 files, 2 non-files, 1 names-ignored, 13
"
    );
    assert_eq!(on(&root, &["qsize", "nosuch"]).0, 1);
}

/// `quse -I` prints the whole `IUSE` of the installed packages that have the
/// flag (portage-utils 0.97.1 `quse.c:739-748` walks the VDB, with
/// `quse_results_cb` at `:424-655`); `-e`/`-p`/`-R`/`-v` are the flags at
/// `:676-688`, and non-exact matching is the owner's substring decision
/// (plan §4).
#[test]
fn quse_lists_installed_packages_that_have_a_flag() {
    let root = with_files("quse");
    assert_eq!(
        on(&root, &["quse", "-I", "-e", "nls"]).1,
        "app-text/flpsed: nls\nsys-apps/sed: +nls acl -static\n"
    );
    assert_eq!(
        on(&root, &["quse", "-I", "-e", "-p", "sys-apps/sed", "nls"]).1,
        "sys-apps/sed: +nls acl -static\n"
    );
    assert_eq!(
        on(&root, &["quse", "-I", "-evR", "static"]).1,
        "sys-apps/sed-4.10-r1::gentoo: +nls acl -static\n"
    );
    assert_eq!(
        on(&root, &["quse", "-I", "stat"]).1,
        "sys-apps/sed: +nls acl -static\n"
    );
    assert_eq!(on(&root, &["quse", "-I", "-e", "stat"]).0, 1);
    assert_eq!(
        on(&root, &["quse", "nls"]).0,
        2,
        "tree search is not implemented yet"
    );
}

/// `qwhich -I` prints the VDB entry's `.ebuild` path, its directory with `-d`
/// and `cat/pn` with `-p` (portage-utils 0.97.1 `qwhich.c:221-227` for the VDB
/// path, `:197-198` for `-p`); the tree default at `:109-113` and the
/// no-selector refusal are in `LLM/code-notes/sestante/applets/qwhich.md`.
#[test]
fn qwhich_prints_where_the_installed_entry_is() {
    let root = with_files("qwhich");
    let dir = root.join("var/db/pkg/sys-apps/sed-4.10-r1");
    assert_eq!(
        on(&root, &["qwhich", "-I", "sed"]).1,
        format!("{}/sed-4.10-r1.ebuild\n", dir.display())
    );
    assert_eq!(
        on(&root, &["qwhich", "-Id", "sys-apps/sed"]).1,
        format!("{}\n", dir.display())
    );
    assert_eq!(on(&root, &["qwhich", "-Ip", "sed"]).1, "sys-apps/sed\n");
    assert_eq!(on(&root, &["qwhich", "-I", "nosuch"]).0, 1);
    assert_eq!(
        on(&root, &["qwhich", "sed"]).0,
        2,
        "tree lookup is not implemented yet"
    );
}

/// The same `qfile`/`qsize`/`quse` query gives the same answer on every
/// backend, and a database has no directory for `qwhich -d` (plan §3 S1 and
/// the read-only shape in §2).
#[cfg(all(feature = "vdb-sqlite", feature = "vdb-redb"))]
#[test]
fn the_new_applets_agree_on_every_backend() {
    let root = with_files("backends-s1");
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
        vec!["qfile", "/bin/sed"],
        vec!["qfile", "sed"],
        vec!["qsize", "-s"],
        vec!["quse", "-I", "nls"],
    ] {
        let want = on(&root, &args);
        assert_eq!(want.0, 0, "{args:?}: {}", want.2);
        for spec in [&s, &r] {
            let mut a = vec![args[0], "--vdb", spec.as_str()];
            a.extend(&args[1..]);
            let mut full = vec![a[0], "--root", root.to_str().unwrap()];
            full.extend(&a[1..]);
            assert_eq!(sestante(&full), want, "{spec} {args:?}");
        }
    }
    // A database has no directories to point at.
    let (rc, _, err) = sestante(&["qwhich", "--vdb", &s, "-I", "sed"]);
    assert_eq!(rc, 2, "{err}");
}

/// `with_files` plus dependency strings, ebuilds and true digests.
fn with_deps(name: &str) -> PathBuf {
    let root = with_files(name);
    let (cat, pf) = ("sys-apps", "sed-4.10-r1");
    extra(
        &root,
        cat,
        pf,
        "RDEPEND",
        "virtual/libintl nls? ( sys-apps/attr ) || ( sys-libs/glibc sys-libs/musl )\n",
    );
    extra(
        &root,
        cat,
        pf,
        "DEPEND",
        "sys-apps/attr >=sys-libs/glibc-2.43\n",
    );
    extra(
        &root,
        cat,
        pf,
        "sed-4.10-r1.ebuild",
        "# header\nEAPI=8\ninherit flag-o-matic\n  # indented comment inherit\nDESCRIPTION=\"inherit\"\n",
    );
    extra(
        &root,
        "app-text",
        "flpsed-0.7.3",
        "RDEPEND",
        "sys-apps/sed\n",
    );
    extra(
        &root,
        cat,
        pf,
        "CONTENTS",
        "dir /bin\nobj /bin/sed 781e5e245d69b566979b86e28d23f2c7 1\nsym /bin/gsed -> sed 1\n",
    );
    root
}

/// `qdepends` prints `-d`/`-r` extractions of the installed `*DEPEND` files,
/// `-Q` reverse hits, `-S` a parsed dependency string and `-v` the raw value
/// (portage-utils 0.97.1 `qdepends.c:318-464`, flags at `:340-357`); the five
/// types are PMS `DEPEND`/`RDEPEND`/`PDEPEND`/`BDEPEND`/`IDEPEND`, and
/// `--json` is sestante's own (plan §2).
#[test]
fn qdepends_shows_forward_and_reverse_dependencies() {
    let root = with_deps("qdepends");
    let (rc, out, _) = on(&root, &["qdepends", "sys-apps/sed"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "sys-apps/sed-4.10-r1: sys-apps/attr >=sys-libs/glibc-2.43 virtual/libintl sys-libs/glibc sys-libs/musl\n"
    );
    assert_eq!(
        on(&root, &["qdepends", "-d", "-F", "%[CATEGORY]%[PN]", "sed"]).1,
        "sys-apps/sed: sys-apps/attr >=sys-libs/glibc-2.43\n"
    );
    assert_eq!(
        on(&root, &["qdepends", "-Qrqq", "sed"]).1,
        "app-text/flpsed-0.7.3\n"
    );
    assert_eq!(
        on(&root, &["qdepends", "-Qrq", "sed"]).1,
        "app-text/flpsed-0.7.3: sys-apps/sed\n"
    );
    assert_eq!(on(&root, &["qdepends", "-Q", "attr"]).1.lines().count(), 1);
    let (rc, out, err) = on(&root, &["qdepends", "nosuch/pkg"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    assert!(err.contains("no matches"), "{err}");
    let (_, v, _) = on(&root, &["qdepends", "-r", "-v", "sed"]);
    assert_eq!(
        v,
        "sys-apps/sed-4.10-r1:\nRDEPEND=\"\n    virtual/libintl\n    nls? (\n        sys-apps/attr\n    )\n    || (\n        sys-libs/glibc\n        sys-libs/musl\n    )\n\"\n"
    );
    assert_eq!(
        on(&root, &["qdepends", "-S", "a/b || ( c/d )"]).1,
        "DEPEND=\"\n    a/b\n    || (\n        c/d\n    )\n\"\n"
    );
    assert_eq!(on(&root, &["qdepends", "-S", "a/b )"]).0, 1);
    assert_eq!(on(&root, &["qdepends", "-t", "sed"]).0, 2);
    let (_, j, _) = on(&root, &["qdepends", "--json", "-r", "flpsed"]);
    assert_eq!(
        j,
        "{\"cpv\":\"app-text/flpsed-0.7.3\",\"deps\":{\"RDEPEND\":[\"sys-apps/sed\"]}}\n"
    );
}

/// `qgrep -J` searches the installed ebuilds; `-s`, `-S`, `-c`, `-l`, `-N`,
/// `-i`, `-q`, `-v`, `-A` and `-x` are the shared line filters
/// (portage-utils 0.97.1 `qgrep.c:435-658`, with `qgrep_cache_cb` at
/// `:378-433`).
#[test]
fn qgrep_searches_the_installed_ebuilds() {
    let root = with_deps("qgrep");
    let p = "sys-apps/sed/sed-4.10-r1.ebuild";
    assert_eq!(
        on(&root, &["qgrep", "-J", "inherit"]).1,
        format!(
            "{p}:inherit flag-o-matic\n{p}:  # indented comment inherit\n{p}:DESCRIPTION=\"inherit\"\n"
        )
    );
    assert_eq!(
        on(&root, &["qgrep", "-J", "-s", "-vv", "inherit", "sed"]).1,
        format!("{p}:3:inherit flag-o-matic\n{p}:5:DESCRIPTION=\"inherit\"\n")
    );
    assert_eq!(
        on(&root, &["qgrep", "-J", "-S", "DESC", "-c", "inherit"]).1,
        format!("{p}:2\n")
    );
    assert_eq!(
        on(&root, &["qgrep", "-J", "-N", "-l", "-x", "^EAPI=[0-9]$"]).1,
        "sys-apps/sed-4.10-r1\n"
    );
    assert_eq!(on(&root, &["qgrep", "-J", "-L", "EAPI"]).1, "");
    assert_eq!(
        on(&root, &["qgrep", "-J", "-i", "-q", "EAPI=8"]).1,
        "EAPI=8\n"
    );
    assert_eq!(
        on(&root, &["qgrep", "-J", "-A1", "-q", "-x", "^EAPI"]).1,
        "EAPI=8\ninherit flag-o-matic\n"
    );
    assert_eq!(on(&root, &["qgrep", "-J", "zzz"]).0, 1);
    assert_eq!(on(&root, &["qgrep", "-J", "-A", "300", "x"]).0, 2);
    assert_eq!(on(&root, &["qgrep", "x"]).0, 2);
    assert_eq!(on(&root, &["qgrep", "-J", "-E", "x"]).0, 2);
}

/// `qcheck` compares every `CONTENTS` line with the filesystem; `-T` drops the
/// mtime check, `-H` the digest, `-A` silences `AFK`, `-B` prints only bad
/// packages, `-s` skips paths and `-u` is refused (portage-utils 0.97.1
/// `qcheck.c:427-504`, with `qcheck_cb` at `:74-425`).
#[test]
fn qcheck_reports_missing_changed_and_good_files() {
    let root = with_deps("qcheck");
    let sed = root.join("bin/sed");
    let (rc, out, _) = on(&root, &["qcheck", "-T", "sys-apps/sed"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "Checking sys-apps/sed ...\n  * 3 out of 3 files are good\n"
        )
    );
    // Mtime 1 is not what the file has.
    let (rc, out, _) = on(&root, &["qcheck", "sys-apps/sed"]);
    assert_eq!(rc, 1);
    assert!(
        out.contains(" MTIME: /bin/sed\n") && out.contains("1 out of 3"),
        "{out}"
    );
    fs::write(&sed, "changed").unwrap();
    let (rc, out, _) = on(&root, &["qcheck", "-T", "-v", "sys-apps/sed"]);
    assert_eq!(rc, 1);
    assert!(
        out.contains("MD5-DIGEST: /bin/sed (recorded '781e5e245d69b566979b86e28d23f2c7' != actual"),
        "{out}"
    );
    assert_eq!(on(&root, &["qcheck", "-T", "-H", "sys-apps/sed"]).0, 0);
    fs::remove_file(root.join("bin/gsed")).unwrap();
    let (_, out, _) = on(&root, &["qcheck", "-T", "-H", "sys-apps/sed"]);
    assert!(out.contains(" AFK: /bin/gsed\n"), "{out}");
    assert_eq!(
        on(&root, &["qcheck", "-T", "-H", "-A", "sys-apps/sed"]).0,
        0
    );
    assert_eq!(
        on(&root, &["qcheck", "-T", "-B", "sys-apps/sed"]).1,
        "sys-apps/sed\n"
    );
    let (_, out, _) = on(
        &root,
        &["qcheck", "-T", "-H", "-s", "^/bin/g", "-vv", "sys-apps/sed"],
    );
    assert!(
        out.contains(" SKIP /bin/gsed: matches regex\n") && out.contains("(1 file was ignored)"),
        "{out}"
    );
    assert_eq!(on(&root, &["qcheck", "nosuch"]).0, 0);
    assert_eq!(on(&root, &["qcheck", "-u", "sed"]).0, 2);
    let (_, j, _) = on(&root, &["qcheck", "--json", "-T", "-H", "-A", "sed"]);
    assert_eq!(
        j,
        "{\"cpv\":\"sys-apps/sed-4.10-r1\",\"good\":3,\"total\":3,\"problems\":[]}\n"
    );
}

/// The same `qdepends`/`qgrep`/`qcheck` query gives the same answer on every
/// backend (plan §3 S2 and the read-only shape in §2).
#[test]
fn the_s2_applets_agree_on_every_backend() {
    let root = with_deps("backends-s2");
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
        vec!["qdepends", "-r", "sed"],
        vec!["qdepends", "-Qr", "sed"],
        vec!["qgrep", "-J", "inherit"],
        vec!["qcheck", "-T", "-H"],
    ] {
        let want = on(&root, &args);
        assert!(want.0 <= 1 && !want.1.is_empty(), "{args:?}: {want:?}");
        for spec in [&s, &r] {
            let mut full = vec![
                args[0],
                "--root",
                root.to_str().unwrap(),
                "--vdb",
                spec.as_str(),
            ];
            full.extend(&args[1..]);
            assert_eq!(sestante(&full), want, "{spec} {args:?}");
        }
    }
}
