//! `eclean-dist` and `eclean-pkg` on hand-built distfile and binary package directories.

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

/// Pretend lists the stray files and deletes nothing: behaviour from gentoolkit's
/// `eclean`, where `-p` only reports (read for behaviour only).
#[test]
fn pretend_reports_and_writes_nothing() {
    let root = dist_root("ec-pretend");
    let before = snapshot(&root);
    let (rc, out, err) = support::on(&root, &["eclean-dist", "-p"]);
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

/// The default run deletes only what nothing keeps: behaviour from gentoolkit's
/// `eclean`, where the kept set is the installed packages' files plus the tree's.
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

/// `-d` also drops the tree's files unless `-n`/`-f` protect them: behaviour from
/// gentoolkit's `eclean --deep` (read for behaviour only).
#[test]
fn deep_keeps_only_installed_unless_protected() {
    let root = dist_root("ec-deep");
    let (rc, _, _) = support::on(&root, &["eclean-dist", "-d", "-p"]);
    assert_eq!(rc, 0);
    let (_, out, _) = support::on(&root, &["eclean-dist", "-d", "-p"]);
    assert!(out.contains("renamed.tar.gz"), "{out}");
    let (_, out, _) = support::on(&root, &["eclean-dist", "-d", "-f", "-p"]);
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

/// `-t`/`-s`/`-e` keep young, big or excluded files: behaviour from gentoolkit's
/// `eclean` options (read for behaviour only).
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

/// Links and directories are never followed or removed: from the charter's
/// installation-health rule that cleaning must not escape its directory.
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

/// Refused forms exit 2 and write nothing: `-i` because sestante never prompts,
/// unknown options and stray arguments from the applet's own usage contract.
#[test]
fn interactive_and_unknown_forms_are_refused() {
    let root = dist_root("ec-refuse");
    let before = snapshot(&root);
    for args in [
        &["eclean-dist", "-i"][..],
        &["eclean-dist", "--interactive"][..],
        &["eclean-pkg", "--changed-deps"],
        &["eclean-dist", "extra"],
    ] {
        assert_eq!(support::on(&root, args).0, 2, "{args:?}");
    }
    assert_eq!(snapshot(&root), before);
}

/// `eclean` is no longer an applet: the multicall front-end answers
/// "unknown applet" with exit 2. Behaviour from the front-end contract in
/// `crates/sestante/src/lib.rs`, which exits 2 for a name the table lacks.
#[test]
fn eclean_is_no_longer_an_applet() {
    let root = support::scratch("ec-unknown");
    let (rc, _, err) = support::on(&root, &["eclean"]);
    assert_eq!(rc, 2);
    assert!(
        err.starts_with("sestante: unknown applet \"eclean\""),
        "{err}"
    );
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

/// Binary packages list the same way: kept are the installed cpvs (and, unless
/// `-d`, the tree's), from gentoolkit's `eclean-pkg` (read for behaviour only).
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
    let (_, out, _) = support::on(&root, &["eclean-pkg", "-p", "-d"]);
    assert!(out.contains("intree-2"), "{out}");
    assert_eq!(snapshot(&root), before);
}

/// Deleting binary packages rewrites the `Packages` index through a temporary
/// file plus rename: from the binpkg index format and `emaint binhost`'s
/// index handling, which leaves `Packages.gz` alone.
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
    let (rc, _, err) = support::on(&root, &["eclean-pkg", "-d"]);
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

/// A symlinked category directory cannot lead deletion outside: from the
/// charter's installation-health rule that cleaning stays inside its directory.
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

/// A missing directory is exit 2 (`-i` on `eclean-pkg` tolerates it, as the
/// original's `--ignore-failure` does): behaviour from gentoolkit's `eclean`.
#[test]
fn missing_directories() {
    let root = support::scratch("ec-missing");
    support::repo(&root, "gentoo");
    assert_eq!(support::on(&root, &["eclean-dist"]).0, 2);
    assert_eq!(support::on(&root, &["eclean-pkg"]).0, 2);
    assert_eq!(support::on(&root, &["eclean-pkg", "-i"]).0, 0);
}

/// Writes `/etc/eclean/<name>.exclude` below `root`.
fn exclude_file(root: &Path, name: &str, text: &str) {
    let dir = root.join("etc/eclean");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{name}.exclude")), text).unwrap();
}

/// Declares the categories of the scratch repository.
fn categories(root: &Path) {
    let dir = root.join("var/db/repos/gentoo/profiles");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("categories"), "app-misc\nvirtual\n").unwrap();
}

/// `/etc/eclean/distfiles.exclude` is read by default, and `-e` replaces it:
/// format and default path from `man eclean`, "EXCLUSION FILES".
#[test]
fn default_distfiles_exclude_file_is_honoured() {
    let root = dist_root("ec-ex-dist");
    put(&root, &format!("{DIST}/layout.conf"), 3);
    put(&root, &format!("{DIST}/gone-1.0.tar.gz"), 3);
    let repo = root.join("var/db/repos/gentoo");
    support::ebuild(&repo, "app-misc", "gone-2", &[("EAPI", "8")]);
    exclude_file(
        &root,
        "distfiles",
        "# comment\n\nlayout.conf\nportage-\\d\\d\\d\\d\\d\\d\\d\\d\\.tar\\.bz2\napp-misc/gone\nother\n",
    );
    let (rc, out, err) = support::on(&root, &["eclean-dist"]);
    assert_eq!(rc, 0, "{out}{err}");
    let d = root.join(DIST);
    for kept in ["layout.conf", "gone-1.0.tar.gz", "other.zip"] {
        assert!(d.join(kept).exists(), "{kept}: {out}");
    }
    assert!(!d.join("stray-1.tar.gz").exists(), "{out}");

    let (_, out, _) = support::on(&root, &["eclean-dist", "-p", "-e", "/dev/null"]);
    assert!(out.contains("layout.conf"), "{out}");
}

/// Categories, `cat/*`, packages and `!cat/pkg` protect binary packages, from
/// `man eclean`, "EXCLUSION FILES".
#[test]
fn packages_exclude_file_is_honoured() {
    for (line, gone, kept) in [
        ("app-misc/gone\n", "inst-0.9", "gone-3"),
        ("app-misc\n!app-misc/inst\n", "inst-0.9", "gone-3"),
        ("app-misc/*\n!app-misc/inst\n", "inst-0.9", "gone-3"),
    ] {
        let root = pkg_root("ec-ex-pkg");
        categories(&root);
        exclude_file(&root, "packages", line);
        let (rc, out, err) = support::on(&root, &["eclean-pkg", "-p"]);
        assert_eq!(rc, 0, "{line}: {err}");
        assert!(out.contains(gone) && !out.contains(kept), "{line}: {out}");
    }
}

/// A line that protects nothing sestante understands stops the run before
/// anything is deleted: cleaning must not remove what the user meant to keep
/// (the charter's installation-health rule).
#[test]
fn uninterpretable_exclude_lines_delete_nothing() {
    for line in [
        ">=app-misc/gone-3",
        "=app-misc/gone-3",
        "app-misc/gone-3",
        "app-misc/gone:0",
        "app-misc/g*",
        "*.tar.gz",
        "no-such",
        "gone # why",
        "(?=x)",
        "!layout.conf",
    ] {
        for (applet, name) in [("eclean-dist", "distfiles"), ("eclean-pkg", "packages")] {
            let root = if name == "distfiles" {
                dist_root("ec-ex-bad-dist")
            } else {
                pkg_root("ec-ex-bad-pkg")
            };
            categories(&root);
            exclude_file(&root, name, &format!("{line}\n"));
            let before = snapshot(&root);
            let (rc, out, err) = support::on(&root, &[applet]);
            assert_eq!(rc, 2, "{applet} {line}: {out}{err}");
            assert!(err.contains(line), "{err}");
            assert_eq!(snapshot(&root), before, "{applet} {line}");
        }
    }
    // A file name is meaningless for binary packages.
    let root = pkg_root("ec-ex-bad-name");
    exclude_file(&root, "packages", "layout.conf\n");
    assert_eq!(support::on(&root, &["eclean-pkg"]).0, 2);
}

/// An exclude file that exists but cannot be read stops the run, from the same
/// installation-health rule.
#[test]
fn unreadable_exclude_file_deletes_nothing() {
    let root = dist_root("ec-ex-unreadable");
    fs::create_dir_all(root.join("etc/eclean/distfiles.exclude")).unwrap();
    let before = snapshot(&root);
    assert_eq!(support::on(&root, &["eclean-dist"]).0, 2);
    assert_eq!(snapshot(&root), before);
}

/// An installed package's distfiles survive `-d` when its database entry records
/// no `SRC_URI`: gentoolkit's `eclean` reads it from the ebuild (read for
/// behaviour only).
#[test]
fn deep_keeps_installed_distfiles_named_by_the_tree() {
    let root = support::scratch("ec-deep-tree-uri");
    support::entry(&root, "app-misc", "inst-1", "0", "", &[]);
    let repo = support::repo(&root, "gentoo");
    support::ebuild(
        &repo,
        "app-misc",
        "inst-1",
        &[("SRC_URI", "https://h/inst-1.tar.gz")],
    );
    put(&root, &format!("{DIST}/inst-1.tar.gz"), 10);
    put(&root, &format!("{DIST}/stray-1.tar.gz"), 10);
    let (rc, out, err) = support::on(&root, &["eclean-dist", "-d"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(root.join(DIST).join("inst-1.tar.gz").exists(), "{out}");
    assert!(!root.join(DIST).join("stray-1.tar.gz").exists(), "{out}");
}

/// A `Manifest` with one `DIST` line per name in `package`.
fn manifest(root: &Path, package: &str, names: &[&str]) {
    let d = root.join("var/db/repos/gentoo").join(package);
    fs::create_dir_all(&d).unwrap();
    let text: String = names
        .iter()
        .map(|n| format!("DIST {n} 10 BLAKE2B aa SHA512 bb\n"))
        .collect();
    fs::write(d.join("Manifest"), text).unwrap();
}

/// An ebuild with no md5-cache entry.
fn uncached_ebuild(root: &Path, package: &str, pf: &str) {
    let d = root.join("var/db/repos/gentoo").join(package);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join(format!("{pf}.ebuild")), "EAPI=8\n").unwrap();
}

/// An ebuild whose distfiles are unknown keeps everything its package
/// `Manifest` lists: from the charter's installation-health rule that a file
/// goes only when it is known not to be wanted.
#[test]
fn uncached_ebuild_keeps_its_manifest_distfiles() {
    let root = dist_root("ec-uncached");
    uncached_ebuild(&root, "app-misc/local", "local-1");
    manifest(&root, "app-misc/local", &["local-1.tar.gz"]);
    put(&root, &format!("{DIST}/local-1.tar.gz"), 10);
    let (rc, out, err) = support::on(&root, &["eclean-dist", "-p"]);
    assert_eq!(rc, 0, "{err}");
    assert!(!out.contains("local-1") && out.contains("stray-1"), "{out}");
    // With `-d` the version is not wanted unless installed.
    let (_, out, _) = support::on(&root, &["eclean-dist", "-p", "-d"]);
    assert!(out.contains("local-1"), "{out}");
    support::entry(&root, "app-misc", "local-1", "0", "", &[("SRC_URI", "")]);
    let (_, out, _) = support::on(&root, &["eclean-dist", "-p", "-d"]);
    assert!(!out.contains("local-1"), "{out}");
}

/// An ebuild with neither metadata nor a `Manifest` uses no distfiles: none
/// could be checked or fetched for it.
#[test]
fn uncached_ebuild_without_manifest_uses_no_distfiles() {
    let root = dist_root("ec-unknown-uri");
    uncached_ebuild(&root, "app-misc/local", "local-1");
    put(&root, &format!("{DIST}/local-1.tar.gz"), 10);
    for args in [
        &["eclean-dist", "-p"][..],
        &["eclean-dist", "-p", "-d", "-f"],
    ] {
        let (rc, out, err) = support::on(&root, args);
        assert_eq!(rc, 0, "{args:?}: {err}");
        assert!(out.contains("local-1") && out.contains("stray-1"), "{out}");
    }
}

/// An installed version whose ebuild now tells nothing keeps the files its
/// saved environment names in `A`, and stops the run when that tells nothing
/// either.
#[test]
fn installed_version_with_a_silent_ebuild_keeps_its_saved_distfiles() {
    let root = dist_root("ec-silent");
    uncached_ebuild(&root, "app-misc/local", "local-1");
    support::entry(&root, "app-misc", "local-1", "0", "", &[]);
    put(&root, &format!("{DIST}/local-1.tar.gz"), 10);
    let before = snapshot(&root);
    let (rc, out, err) = support::on(&root, &["eclean-dist"]);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(err.contains("app-misc/local-1"), "{err}");
    assert_eq!(snapshot(&root), before);

    environment(
        &root,
        "app-misc/local-1",
        "declare -- A=\"local-1.tar.gz\"\n",
    );
    for args in [&["eclean-dist", "-p"][..], &["eclean-dist", "-p", "-d"]] {
        let (rc, out, err) = support::on(&root, args);
        assert_eq!(rc, 0, "{args:?}: {err}");
        assert!(!out.contains("local-1") && out.contains("stray-1"), "{out}");
    }
}

/// A `Manifest` or cache entry that is there but tells nothing still stops
/// the run: a file goes only when it is known not to be wanted.
#[test]
fn unreadable_distfile_lists_delete_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let refuses = |root: &Path| {
        let before = snapshot(&root.join(DIST));
        let (rc, out, err) = support::on(root, &["eclean-dist"]);
        assert_eq!(rc, 2, "{out}{err}");
        assert!(err.contains("nothing was deleted"), "{err}");
        assert_eq!(snapshot(&root.join(DIST)), before);
    };
    let package = "var/db/repos/gentoo/app-misc/local";

    let root = dist_root("ec-manifest-empty");
    uncached_ebuild(&root, "app-misc/local", "local-1");
    manifest(&root, "app-misc/local", &[]);
    refuses(&root);

    let root = dist_root("ec-manifest-dangling");
    uncached_ebuild(&root, "app-misc/local", "local-1");
    std::os::unix::fs::symlink("/nonexistent/x", root.join(package).join("Manifest")).unwrap();
    refuses(&root);

    let root = dist_root("ec-manifest-closed");
    uncached_ebuild(&root, "app-misc/local", "local-1");
    manifest(&root, "app-misc/local", &["local-1.tar.gz"]);
    let file = root.join(package).join("Manifest");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
    // Root reads it anyway.
    if fs::read(&file).is_err() {
        refuses(&root);
    }

    // A cache entry is there but cannot be read as one.
    let root = dist_root("ec-cache-broken");
    uncached_ebuild(&root, "app-misc/local", "local-1");
    let cache = root.join("var/db/repos/gentoo/metadata/md5-cache/app-misc/local-1");
    fs::create_dir_all(&cache).unwrap();
    refuses(&root);
}

/// A cache entry made for another content of the ebuild is not believed: the
/// `_md5_` rule of PMS's md5-dict cache.
#[test]
fn stale_cache_entry_falls_back_to_the_manifest() {
    let root = dist_root("ec-stale");
    let repo = root.join("var/db/repos/gentoo");
    support::ebuild(
        &repo,
        "app-misc",
        "local-1",
        &[
            ("SRC_URI", "https://h/old.tar.gz"),
            ("_md5_", "00000000000000000000000000000000"),
        ],
    );
    manifest(&root, "app-misc/local", &["new.tar.gz"]);
    put(&root, &format!("{DIST}/new.tar.gz"), 10);
    let (rc, out, err) = support::on(&root, &["eclean-dist", "-p"]);
    assert_eq!(rc, 0, "{err}");
    assert!(!out.contains("new.tar.gz"), "{out}");
}

/// A fresh depcachedir entry answers for an ebuild with no md5-cache entry:
/// Portage's `/var/cache/edb/dep` layout.
#[test]
fn depcache_entry_answers_for_an_uncached_ebuild() {
    let root = dist_root("ec-depcache");
    uncached_ebuild(&root, "app-misc/local", "local-1");
    put(&root, &format!("{DIST}/local-1.tar.gz"), 10);
    let cache = root.join("depcache");
    let repo = root.join("var/db/repos/gentoo");
    let entry = cache
        .join(repo.strip_prefix("/").unwrap())
        .join("app-misc/local-1");
    fs::create_dir_all(entry.parent().unwrap()).unwrap();
    // The md5 of "EAPI=8\n".
    let sum = std::process::Command::new("md5sum")
        .arg(repo.join("app-misc/local/local-1.ebuild"))
        .output()
        .unwrap();
    let sum = String::from_utf8(sum.stdout).unwrap();
    fs::write(
        &entry,
        format!(
            "EAPI=8\nSLOT=0\nSRC_URI=https://h/local-1.tar.gz\n_md5_={}\n",
            &sum[..32]
        ),
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_sestante"))
        .args(["eclean-dist", "--root", root.to_str().unwrap(), "-p"])
        .env("PORTAGE_DEPCACHEDIR", &cache)
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(out.status.success(), "{text}");
    assert!(
        !text.contains("local-1") && text.contains("stray-1"),
        "{text}"
    );
}

/// Writes `environment.bz2` of an installed package.
fn environment(root: &Path, cpv: &str, text: &str) {
    let d = root.join("var/db/pkg").join(cpv);
    fs::write(d.join("environment"), text).unwrap();
    support::sh(&d, "bzip2", &["environment"]);
}

/// An installed version that left the tree keeps the files its saved
/// environment names in `A` (PMS, "A"), with and without `-d`.
#[test]
fn installed_version_gone_from_the_tree_keeps_its_distfiles() {
    let root = dist_root("ec-gone");
    support::entry(&root, "app-misc", "gone-1", "0", "", &[]);
    environment(
        &root,
        "app-misc/gone-1",
        "declare -- A=\"gone-1.tar.gz gone-patch\"\n",
    );
    put(&root, &format!("{DIST}/gone-1.tar.gz"), 10);
    put(&root, &format!("{DIST}/gone-patch"), 10);
    for args in [&["eclean-dist", "-p"][..], &["eclean-dist", "-p", "-d"]] {
        let (rc, out, err) = support::on(&root, args);
        assert_eq!(rc, 0, "{err}");
        assert!(!out.contains("gone-") && out.contains("stray-1"), "{out}");
    }
}

/// An installed version with no ebuild, no `SRC_URI` and no readable
/// environment stops the run: the installation-health rule.
#[test]
fn installed_version_with_unknown_distfiles_deletes_nothing() {
    let root = dist_root("ec-gone-unknown");
    support::entry(&root, "app-misc", "gone-1", "0", "", &[]);
    let before = snapshot(&root);
    let (rc, out, err) = support::on(&root, &["eclean-dist"]);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(err.contains("app-misc/gone-1"), "{err}");
    assert_eq!(snapshot(&root), before);
}

/// `-s` keeps files of the limit size or larger, as `man eclean` and
/// gentoolkit do.
#[test]
fn size_limit_keeps_a_file_of_exactly_that_size() {
    let root = dist_root("ec-size-exact");
    let (_, out, _) = support::on(&root, &["eclean-dist", "-p", "-s", "3000"]);
    assert!(
        !out.contains("stray-1") && out.contains("other.zip"),
        "{out}"
    );
}

/// Runs both modes and expects a refusal naming `what`, with nothing deleted.
fn assert_refused(root: &Path, what: &str) {
    let files = || [snapshot(&root.join(DIST)), snapshot(&root.join(PKG))];
    let before = files();
    for args in [
        &["eclean-dist"][..],
        &["eclean-dist", "-d"],
        &["eclean-dist", "-p"],
        &["eclean-pkg"],
    ] {
        let (rc, out, err) = support::on(root, args);
        assert_eq!(rc, 2, "{args:?}: {out}{err}");
        assert!(err.contains(what), "{args:?}: {err}");
    }
    assert_eq!(files(), before);
}

fn overlay_root(name: &str) -> (PathBuf, PathBuf) {
    let root = dist_root(name);
    put(&root, &format!("{PKG}/keep-me"), 1);
    let overlay = support::repo(&root, "over");
    support::ebuild(&overlay, "app-misc", "over-1", &[("SRC_URI", "o.tar.gz")]);
    (root, overlay)
}

/// An overlay that is not mounted must not make its files look unwanted.
#[test]
fn a_repository_that_is_not_there_stops_the_run() {
    let (root, overlay) = overlay_root("ec-repo-gone");
    fs::remove_dir_all(&overlay).unwrap();
    assert_refused(&root, "var/db/repos/over");
    // An empty mount point is the same.
    fs::create_dir(&overlay).unwrap();
    assert_refused(&root, "var/db/repos/over");
}

/// A package directory that cannot be looked at is not an empty one.
#[test]
fn a_package_directory_that_cannot_be_read_stops_the_run() {
    use std::os::unix::fs::PermissionsExt;
    let (root, overlay) = overlay_root("ec-dir-dangling");
    std::os::unix::fs::symlink("/nonexistent/x", overlay.join("app-misc/away")).unwrap();
    assert_refused(&root, "app-misc/away");

    let (root, overlay) = overlay_root("ec-dir-closed");
    let dir = overlay.join("app-misc/over");
    let mode = |m| fs::set_permissions(&dir, fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    // Root reads it anyway.
    if fs::read_dir(&dir).is_err() {
        assert_refused(&root, "app-misc/over");
    }
    mode(0o755);
}
