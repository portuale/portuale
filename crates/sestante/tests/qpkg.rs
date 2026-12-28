//! `qpkg`: listing, cleaning and building binary packages from a scratch root.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use md5::{Digest, Md5};
use support::{ebuild, entry, on, repo, scratch, scratch_process};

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

// ---- building (`qpkg ATOM`, `world`, and the `quickpkg` front end) ----

/// The `portuale` binary beside the test executable; `cargo build --release`
/// is the same prerequisite the portuale tests have.
fn built_portuale_bin() -> PathBuf {
    let mut bin = std::env::current_exe().expect("current test exe");
    bin.pop();
    if bin.ends_with("deps") {
        bin.pop();
    }
    bin.push("portuale");
    assert!(
        bin.is_file(),
        "run `cargo build --release` first: {} is missing",
        bin.display()
    );
    bin
}

/// The portuale library is a dependency here, so it is not compiled with
/// `cfg(test)` and sets `PORTUALE_BIN` to this test binary instead of the
/// built multicall binary the native python helpers live in. Point
/// `PORTUALE_BIN_DIR` at the repository's `bin/` with a `portuale-python`
/// shim that execs the built binary, once per test process, before any build
/// reads the runtime path.
fn prepare_runtime() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin");
        let dir = scratch_process("qpkg-runtime-bin");
        for entry in fs::read_dir(&source).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name() == "portuale-python" {
                continue;
            }
            symlink(entry.path(), dir.join(entry.file_name())).unwrap();
        }
        let shim = dir.join("portuale-python");
        support::write_exec(
            &shim,
            format!(
                "#!/bin/sh\nexec '{}' __helper python \"$@\"\n",
                built_portuale_bin().display()
            ),
        );
        // SAFETY: set once, before any thread in this test file triggers the
        // phase runtime; no other test file shares this process.
        unsafe { std::env::set_var("PORTUALE_BIN_DIR", &dir) };
    });
}

/// The fixture ebuild the portuale `quickpkg_from_vdb` tests copy into the
/// vdb entry: a build needs the installed ebuild, not only `CONTENTS`.
fn fixture_ebuild() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/repo/dev-libs/packagepkg/packagepkg-1.0.ebuild")
}

fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The `make.conf` every build test uses: xpak + bzip2 (so no `zstd` is
/// needed and the archive name is the classic `.tbz2`), a root-relative
/// `PKGDIR` (`binpkgs::pkgdir` joins it under `--root`), and an explicit
/// `CONFIG_PROTECT`/`CONFIG_PROTECT_MASK`.
fn write_make_conf(root: &Path, pkgdir: &str) {
    fs::create_dir_all(root.join("etc/portage")).unwrap();
    fs::write(
        root.join("etc/portage/make.conf"),
        format!(
            "BINPKG_FORMAT=\"xpak\"\nBINPKG_COMPRESS=\"bzip2\"\nPKGDIR=\"{pkgdir}\"\n\
             FEATURES=\"-binpkg-multi-instance\"\n\
             CONFIG_PROTECT=\"/etc\"\nCONFIG_PROTECT_MASK=\"/etc/env.d\"\n"
        ),
    )
    .unwrap();
}

/// A scratch root with a repository (so the profile/config cascade loads,
/// including `make.conf`) and the pinned build settings.
fn build_root(name: &str, pkgdir: &str) -> PathBuf {
    prepare_runtime();
    let root = scratch(name);
    repo(&root, "gentoo");
    write_make_conf(&root, pkgdir);
    root
}

/// Writes `content` under `root` and returns its `CONTENTS` line. `recorded`
/// overrides the md5 the line claims, which is how a "modified since
/// installation" config file is made.
fn obj_recorded(root: &Path, path: &str, content: &[u8], recorded: Option<&str>) -> String {
    let full = root.join(path.trim_start_matches('/'));
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(&full, content).unwrap();
    let md5 = recorded
        .map(str::to_string)
        .unwrap_or_else(|| md5_hex(content));
    format!("obj {path} {md5} 1700000000\n")
}

fn obj(root: &Path, path: &str, content: &[u8]) -> String {
    obj_recorded(root, path, content, None)
}

/// One installed package: the vdb entry (SLOT 0, EAPI 8) plus the fixture
/// ebuild `quickpkg_from_vdb` copies into its scratch build.
fn installed(root: &Path, cat: &str, pf: &str, contents: &str) {
    entry(root, cat, pf, "0", contents, &[]);
    let dir = root.join("var/db/pkg").join(cat).join(pf);
    fs::copy(fixture_ebuild(), dir.join(format!("{pf}.ebuild"))).unwrap();
}

/// The member names of an xpak archive, without `./` and without the empty
/// entry `.`; `tar` auto-detects the bzip2 image and ignores the xpak tail.
fn archive_members(path: &Path) -> Vec<String> {
    let out = Command::new("tar").arg("-tf").arg(path).output().unwrap();
    assert!(
        out.status.success(),
        "tar -tf {}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| l.trim_start_matches("./").to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// One member's bytes from an xpak archive. `tar` writes the members as
/// `./name`, so the prefix is added back to the listed name.
fn archive_file(path: &Path, name: &str) -> Vec<u8> {
    let out = Command::new("tar")
        .arg("-xOf")
        .arg(path)
        .arg(format!("./{name}"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "tar -xOf {} {name}: {}",
        path.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// Every path under `dir`, relative to it.
fn tree(dir: &Path) -> BTreeSet<String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeSet<String>) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let p = e.path();
            out.insert(p.strip_prefix(base).unwrap().to_string_lossy().into_owned());
            if e.file_type().unwrap().is_dir() {
                walk(base, &p, out);
            }
        }
    }
    let mut out = BTreeSet::new();
    walk(dir, dir, &mut out);
    out
}

/// `qpkg ATOM` builds a real binpkg from the installed files and writes the
/// `Packages` entry (the index write is the deliberate Portage-`quickpkg`
/// difference, D7). Behaviour source: portage-utils 0.97.1
/// `qpkg.c:172-308,413-438`; host probe 2026-12-03 printed
/// ` - app-misc/a-1: 0 KiB` / ` * Packages can be found in <dir>`, rc 0.
#[test]
fn build_writes_the_archive_and_the_index() {
    let root = build_root("qpkg-build", "/pk");
    let contents = obj(&root, "/usr/bin/hello", b"hello from qpkg\n");
    installed(&root, "app-misc", "a-1", &contents);
    let dir = root.join("pk");
    let d = dir.to_str().unwrap();
    let (rc, out, err) = on(&root, &["qpkg", "-P", d, "app-misc/a"]);
    assert_eq!(rc, 0, "{err}");
    let archive = dir.join("app-misc/a-1.tbz2");
    assert!(archive.is_file(), "{} should exist", archive.display());
    assert_eq!(
        archive_file(&archive, "usr/bin/hello"),
        b"hello from qpkg\n"
    );
    let packages = fs::read_to_string(dir.join("Packages")).unwrap();
    assert!(packages.contains("CPV: app-misc/a-1"), "{packages}");
    assert!(packages.contains("PATH: app-misc/a-1.tbz2"), "{packages}");
    assert!(out.contains(" - app-misc/a-1: "), "{out}");
    assert!(
        out.contains(" * Packages can be found in "),
        "the shared build ends with the qpkg line: {out}"
    );
}

/// A `CONFIG_PROTECT` file is left out of the archive by default, but the
/// package is still indexed. Source: Portage `bin/quickpkg` (D7) drives
/// `dblink.quickpkg`'s `include_config=False` default
/// (`dbapi/vartree.py:2274-2350`); `cnf/make.globals:134` protects `/etc`.
#[test]
fn config_protect_file_is_excluded() {
    let root = build_root("qpkg-protect", "/pk");
    let contents =
        obj(&root, "/usr/bin/hello", b"hello\n") + &obj(&root, "/etc/portable.conf", b"config\n");
    installed(&root, "app-misc", "a-1", &contents);
    let dir = root.join("pk");
    let d = dir.to_str().unwrap();
    let (rc, _, err) = on(&root, &["qpkg", "-P", d, "app-misc/a"]);
    assert_eq!(rc, 0, "{err}");
    let members = archive_members(&dir.join("app-misc/a-1.tbz2"));
    assert!(
        members.contains(&"usr/bin/hello".to_string()),
        "{members:?}"
    );
    assert!(
        !members.contains(&"etc/portable.conf".to_string()),
        "{members:?}"
    );
    let packages = fs::read_to_string(dir.join("Packages")).unwrap();
    assert!(packages.contains("CPV: app-misc/a-1"), "{packages}");
}

/// A `CONTENTS` entry whose file is gone is reported and skipped, the rest
/// of the package is written, and the other requested package still builds,
/// like Portage's quickpkg (backlog #1345, #1347). The missing-file notice
/// goes straight to process stderr, so this in-process check reads the
/// archives.
#[test]
fn missing_file_is_reported_and_skipped() {
    let root = build_root("qpkg-missing", "/pk");
    let a = format!(
        "obj /usr/bin/gone 0000 1700000000\n{}",
        obj(&root, "/usr/bin/hello", b"hello\n")
    );
    installed(&root, "app-misc", "a-1", &a);
    installed(
        &root,
        "app-misc",
        "b-1",
        &obj(&root, "/usr/bin/bye", b"bye\n"),
    );
    let dir = root.join("pk");
    let d = dir.to_str().unwrap();
    let (rc, out, err) = on(&root, &["qpkg", "-P", d, "app-misc/a", "app-misc/b"]);
    assert_eq!(rc, 0, "{out}{err}");
    let a_members = archive_members(&dir.join("app-misc/a-1.tbz2"));
    assert!(
        a_members.contains(&"usr/bin/hello".to_string()),
        "{a_members:?}"
    );
    assert!(
        !a_members.contains(&"usr/bin/gone".to_string()),
        "{a_members:?}"
    );
    assert!(dir.join("app-misc/b-1.tbz2").is_file());
    let packages = fs::read_to_string(dir.join("Packages")).unwrap();
    assert!(packages.contains("CPV: app-misc/a-1"), "{packages}");
    assert!(packages.contains("CPV: app-misc/b-1"), "{packages}");
}

/// `world` builds every installed package. Source: portage-utils 0.97.1
/// `qpkg.c:416-421` (the literal `world`, every vdb entry).
#[test]
fn world_builds_every_installed_package() {
    let root = build_root("qpkg-world", "/pk");
    installed(&root, "app-misc", "a-1", &obj(&root, "/usr/bin/a", b"a\n"));
    installed(&root, "sys-apps", "b-2", &obj(&root, "/usr/bin/b", b"b\n"));
    let dir = root.join("pk");
    let d = dir.to_str().unwrap();
    let (rc, _, err) = on(&root, &["qpkg", "-P", d, "world"]);
    assert_eq!(rc, 0, "{err}");
    assert!(dir.join("app-misc/a-1.tbz2").is_file());
    assert!(dir.join("sys-apps/b-2.tbz2").is_file());
    let packages = fs::read_to_string(dir.join("Packages")).unwrap();
    assert!(packages.contains("CPV: app-misc/a-1"), "{packages}");
    assert!(packages.contains("CPV: sys-apps/b-2"), "{packages}");
}

/// `-p` still prints the plan rows and writes nothing. Source: the host
/// `qpkg -p` probe (2026-12-03), unchanged from the old form.
#[test]
fn pretend_rows_are_unchanged() {
    let root = build_root("qpkg-pretend", "/pk");
    installed(
        &root,
        "app-misc",
        "a-1",
        &obj(&root, "/usr/bin/hello", b"hello\n"),
    );
    let dir = root.join("pk");
    let d = dir.to_str().unwrap();
    let (rc, out, err) = on(&root, &["qpkg", "-p", "-P", d, "a"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out,
        format!(
            " - app-misc/a-1:\n * Packages can be found in {}\n",
            dir.display()
        )
    );
    assert!(err.is_empty(), "{err}");
    assert!(!dir.exists(), "-p must write nothing");
}

/// The build writes only under the scratch root: `$PKGDIR`, the scratch
/// ebuild tree and `PORTAGE_TMPDIR` all live below `--root` (here `/` is a
/// private parent, so anything outside it is visible).
#[test]
fn no_write_outside_the_scratch_root() {
    prepare_runtime();
    let parent = scratch("qpkg-nowrite");
    let root = parent.join("root");
    fs::create_dir_all(&root).unwrap();
    repo(&root, "gentoo");
    write_make_conf(&root, "/pk");
    installed(
        &root,
        "app-misc",
        "a-1",
        &obj(&root, "/usr/bin/hello", b"hello\n"),
    );
    let before = tree(&parent);
    let dir = root.join("pk");
    let d = dir.to_str().unwrap();
    let (rc, _, err) = on(&root, &["qpkg", "-P", d, "a"]);
    assert_eq!(rc, 0, "{err}");
    let after = tree(&parent);
    let outside: Vec<&String> = after
        .difference(&before)
        .filter(|p| !p.starts_with("root/") && *p != "root")
        .collect();
    assert!(outside.is_empty(), "wrote outside the root: {outside:?}");
}

/// `quickpkg` and `qpkg ATOM` push the same installed files through one
/// build. Source: Portage `bin/quickpkg` (D7); the two archives are compared
/// by members and payload because tar directory mtimes are build-time.
#[test]
fn quickpkg_builds_the_same_archive_as_qpkg() {
    let root = build_root("qpkg-same", "/q");
    let contents =
        obj(&root, "/usr/bin/hello", b"hello\n") + &obj(&root, "/usr/share/a/data", b"data\n");
    installed(&root, "app-misc", "a-1", &contents);
    let q = root.join("q");
    let (rc, _, err) = on(&root, &["qpkg", "-P", q.to_str().unwrap(), "app-misc/a"]);
    assert_eq!(rc, 0, "{err}");
    write_make_conf(&root, "/w");
    let w = root.join("w");
    let (rc, _, err) = on(&root, &["quickpkg", "app-misc/a"]);
    assert_eq!(rc, 0, "{err}");
    let from_qpkg = q.join("app-misc/a-1.tbz2");
    let from_quickpkg = w.join("app-misc/a-1.tbz2");
    assert!(from_quickpkg.is_file());
    let mut members_q = archive_members(&from_qpkg);
    let mut members_w = archive_members(&from_quickpkg);
    members_q.sort();
    members_w.sort();
    assert_eq!(members_q, members_w);
    let files: Vec<&String> = members_q.iter().filter(|m| !m.ends_with('/')).collect();
    assert_eq!(files.len(), 2, "{members_q:?}");
    for name in files {
        assert_eq!(
            archive_file(&from_qpkg, name),
            archive_file(&from_quickpkg, name),
            "{name}"
        );
    }
    assert_eq!(
        portage_binpkg::read_xpak_metadata(&from_qpkg).unwrap(),
        portage_binpkg::read_xpak_metadata(&from_quickpkg).unwrap()
    );
}

/// The three `CONFIG_PROTECT` modes of Portage's `bin/quickpkg`:
/// default `n` excludes every protected file; `--include-config=y` keeps
/// them all; `--include-unmodified-config=y` keeps only the ones whose
/// recorded md5 still matches (`dbapi/vartree.py:2296-2312`).
#[test]
fn quickpkg_include_config_keeps_protected_files() {
    let root = build_root("qpkg-include", "/one");
    let contents = obj(&root, "/usr/bin/hello", b"hello\n")
        + &obj_recorded(
            &root,
            "/etc/modified.conf",
            b"changed\n",
            Some("00000000000000000000000000000000"),
        )
        + &obj(&root, "/etc/same.conf", b"same\n");
    installed(&root, "app-misc", "a-1", &contents);

    let (rc, _, err) = on(&root, &["quickpkg", "app-misc/a"]);
    assert_eq!(rc, 0, "{err}");
    let plain = archive_members(&root.join("one/app-misc/a-1.tbz2"));
    assert!(
        !plain.contains(&"etc/modified.conf".to_string()),
        "{plain:?}"
    );
    assert!(!plain.contains(&"etc/same.conf".to_string()), "{plain:?}");

    write_make_conf(&root, "/two");
    let (rc, _, err) = on(&root, &["quickpkg", "--include-config=y", "app-misc/a"]);
    assert_eq!(rc, 0, "{err}");
    let all = archive_members(&root.join("two/app-misc/a-1.tbz2"));
    assert!(all.contains(&"etc/modified.conf".to_string()), "{all:?}");
    assert!(all.contains(&"etc/same.conf".to_string()), "{all:?}");

    write_make_conf(&root, "/three");
    let (rc, _, err) = on(
        &root,
        &["quickpkg", "--include-unmodified-config=y", "app-misc/a"],
    );
    assert_eq!(rc, 0, "{err}");
    let unmodified = archive_members(&root.join("three/app-misc/a-1.tbz2"));
    assert!(
        !unmodified.contains(&"etc/modified.conf".to_string()),
        "{unmodified:?}"
    );
    assert!(
        unmodified.contains(&"etc/same.conf".to_string()),
        "{unmodified:?}"
    );
}

/// `quickpkg` does not take qpkg's `-P`: Portage's `bin/quickpkg` has no such
/// option and takes `PKGDIR` from the config chain (D7).
#[test]
fn quickpkg_rejects_dash_p() {
    let root = build_root("qpkg-reject-P", "/pk");
    installed(
        &root,
        "app-misc",
        "a-1",
        &obj(&root, "/usr/bin/hello", b"hello\n"),
    );
    let dir = root.join("pk");
    let (rc, _, err) = on(&root, &["quickpkg", "-P", dir.to_str().unwrap(), "a"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("-P") && err.contains("not an option"), "{err}");
    assert!(!dir.exists(), "a rejected command line writes nothing");
}

/// An atom that matches nothing is rc 1 and writes no `$PKGDIR`; both front
/// ends report it (portage-utils 0.97.1 `qpkg.c:422-430`, against a scratch
/// root probe 2026-12-03: `qpkg: no match for 'zzz'`, rc 1).
#[test]
fn nothing_matched_is_rc_1_and_writes_nothing() {
    let root = build_root("qpkg-nomatch", "/pk");
    installed(
        &root,
        "app-misc",
        "a-1",
        &obj(&root, "/usr/bin/hello", b"hello\n"),
    );
    let dir = root.join("pk");
    let (rc, out, err) = on(&root, &["qpkg", "-P", dir.to_str().unwrap(), "zzz"]);
    assert_eq!(rc, 1, "{err}");
    assert!(err.contains("no match for 'zzz'"), "{err}");
    assert!(out.is_empty(), "{out}");
    assert!(!dir.exists(), "nothing matched must not create PKGDIR");

    let (rc, _, err) = on(&root, &["quickpkg", "zzz"]);
    assert_eq!(rc, 1, "{err}");
    assert!(err.contains("no match for 'zzz'"), "{err}");
}

/// Runs the binary under `umask 077`, as a user with a strict umask would.
fn under_umask_077(root: &Path, args: &[&str]) {
    let out = Command::new("sh")
        .args(["-c", "umask 077; exec \"$@\"", "sh"])
        .arg(env!("CARGO_BIN_EXE_sestante"))
        .arg(args[0])
        .arg("--root")
        .arg(root)
        .args(&args[1..])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn mode(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// `qpkg` keeps the caller's umask, as portage-utils' does: a package holds
/// the installed files, so a strict caller keeps what it makes private.
#[test]
fn qpkg_keeps_the_callers_umask() {
    let root = build_root("umask-qpkg", "/pk");
    let contents = obj(&root, "/usr/bin/hello", b"hello\n");
    installed(&root, "app-misc", "a-1", &contents);
    let dir = root.join("pk");
    under_umask_077(&root, &["qpkg", "-P", dir.to_str().unwrap(), "app-misc/a"]);
    assert_eq!(mode(&dir), 0o700);
    assert_eq!(mode(&dir.join("Packages")), 0o600);
}
