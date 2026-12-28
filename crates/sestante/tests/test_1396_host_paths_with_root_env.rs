//! `PKGDIR` and `DISTDIR` with `ROOT` from the environment (decision D2).
//!
//! Grounding: `emerge` takes both settings as host paths (Portage 327efffc9
//! `lib/portage/package/ebuild/config.py`, the `env`/`make.conf` settings),
//! while an explicit `--root` keeps sestante's rule of joining them below the
//! root. The tests spawn the binary so `ROOT`, `PORTAGE_CONFIGROOT` and the
//! other settings come from the test's own environment.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A minimal repository under `root`, so the configuration is resolved.
fn repo(root: &Path) -> PathBuf {
    let loc = root.join("var/db/repos/gentoo");
    fs::create_dir_all(loc.join("profiles")).unwrap();
    fs::create_dir_all(loc.join("metadata/md5-cache")).unwrap();
    fs::write(loc.join("profiles/repo_name"), "gentoo\n").unwrap();
    write(
        &root.join("etc/portage/repos.conf/gentoo.conf"),
        &format!("[gentoo]\nlocation = {}\n", loc.display()),
    );
    fs::create_dir_all(root.join("var/db/pkg")).unwrap();
    loc
}

/// Where the old rule looked: an absolute path joined below `root`.
fn joined_under(root: &Path, configured: &Path) -> PathBuf {
    root.join(configured.strip_prefix("/").unwrap_or(configured))
}

/// A minimal xpak binary package in `dir`.
fn binpkg(dir: &Path, cat: &str, pf: &str) -> PathBuf {
    let seg = portage_binpkg::xpak_segment(&[
        ("CATEGORY", cat.as_bytes()),
        ("PF", pf.as_bytes()),
        ("SLOT", b"0"),
        ("EAPI", b"8"),
    ]);
    let path = dir.join(cat).join(format!("{pf}.tbz2"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, portage_binpkg::join_tbz2(b"BZh-pretend", &seg)).unwrap();
    path
}

/// Runs `sestante` with the given environment; unset settings are removed so
/// the caller's environment cannot leak in.
fn run(
    env_root: Option<&Path>,
    config_root: Option<&Path>,
    args: &[&str],
) -> (i32, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_sestante"));
    c.args(args)
        .env_remove("ROOT")
        .env_remove("PORTAGE_CONFIGROOT")
        .env_remove("PORTAGE_REPOSITORIES")
        .env_remove("PKGDIR")
        .env_remove("DISTDIR")
        .env_remove("CONFIG_PROTECT")
        .env_remove("CONFIG_PROTECT_MASK");
    if let Some(r) = env_root {
        c.env("ROOT", r);
    }
    if let Some(r) = config_root {
        c.env("PORTAGE_CONFIGROOT", r);
    }
    let o = c.output().unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

/// `eclean-pkg` deletes from the host `PKGDIR`, not from the path formed by
/// joining it below `ROOT` (D2; gentoolkit's `eclean` reads `$PKGDIR`).
#[test]
fn eclean_pkg_with_root_env_deletes_from_the_host_pkgdir() {
    let image = support::scratch("t1396-ecp-image");
    let host = support::scratch("t1396-ecp-host");
    let host_pkgdir = host.join("pkgdir");
    binpkg(&host_pkgdir, "app-misc", "host-1");
    repo(&image);
    write(
        &image.join("etc/portage/make.conf"),
        &format!("PKGDIR=\"{}\"\n", host_pkgdir.display()),
    );
    let joined = joined_under(&image, &host_pkgdir);
    binpkg(&joined, "app-misc", "decoy-1");

    let (rc, out, err) = run(Some(&image), Some(&image), &["eclean-pkg"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        !host_pkgdir.join("app-misc/host-1.tbz2").exists(),
        "host PKGDIR was not cleaned: {out}{err}"
    );
    assert!(
        joined.join("app-misc/decoy-1.tbz2").exists(),
        "the joined path was used: {out}{err}"
    );
}

/// `eclean-dist` deletes from the host `DISTDIR`, not from the path formed by
/// joining it below `ROOT` (D2; gentoolkit's `eclean` reads `$DISTDIR`).
#[test]
fn eclean_dist_with_root_env_deletes_from_the_host_distdir() {
    let image = support::scratch("t1396-ecd-image");
    let host = support::scratch("t1396-ecd-host");
    let host_dist = host.join("distdir");
    fs::create_dir_all(&host_dist).unwrap();
    fs::write(host_dist.join("stray-1.tar.gz"), "x").unwrap();
    repo(&image);
    write(
        &image.join("etc/portage/make.conf"),
        &format!("DISTDIR=\"{}\"\n", host_dist.display()),
    );
    let joined = joined_under(&image, &host_dist);
    fs::create_dir_all(&joined).unwrap();
    fs::write(joined.join("decoy-1.tar.gz"), "x").unwrap();

    let (rc, out, err) = run(Some(&image), Some(&image), &["eclean-dist"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        !host_dist.join("stray-1.tar.gz").exists(),
        "host DISTDIR was not cleaned: {out}{err}"
    );
    assert!(
        joined.join("decoy-1.tar.gz").exists(),
        "the joined path was used: {out}{err}"
    );
}

/// `emaint binhost` checks and fixes the host `PKGDIR` when `ROOT` comes from
/// the environment (the run recorded in the backlog entry).
#[test]
fn emaint_binhost_with_root_env_reports_and_fixes_the_host_pkgdir() {
    let image = support::scratch("t1396-binhost-image");
    let host = support::scratch("t1396-binhost-host");
    let host_pkgdir = host.join("pkgdir");
    binpkg(&host_pkgdir, "app-misc", "present-1");
    write(
        &host_pkgdir.join("Packages"),
        "TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 1\n\n\
         CPV: app-misc/gone-1\nSLOT: 0\nPATH: app-misc/gone-1.tbz2\nSIZE: 1\n",
    );
    repo(&image);
    write(
        &image.join("etc/portage/make.conf"),
        &format!("PKGDIR=\"{}\"\n", host_pkgdir.display()),
    );

    let (rc, out, err) = run(
        Some(&image),
        Some(&image),
        &["emaint", "binhost", "--check"],
    );
    assert_eq!(rc, 1, "{out}{err}");
    assert!(
        out.contains("stale") && out.contains("Packages"),
        "{out}{err}"
    );
    let (rc, out, err) = run(Some(&image), Some(&image), &["emaint", "--fix", "binhost"]);
    assert_eq!(rc, 0, "{out}{err}");
    let idx = fs::read_to_string(host_pkgdir.join("Packages")).unwrap();
    assert!(idx.contains("app-misc/present-1"), "{idx}");
    assert!(!idx.contains("gone-1"), "{idx}");
}

/// With `ROOT` from the environment the settings come from the config root
/// (`PORTAGE_CONFIGROOT` here), not from `ROOT/etc/portage` (D2; `emerge`
/// reads the config root, default `/`).
#[test]
fn root_env_reads_pkgdir_from_the_config_root() {
    let image = support::scratch("t1396-cfg-image");
    let conf = support::scratch("t1396-cfg-conf");
    let host = support::scratch("t1396-cfg-host");
    let host_pkgdir = host.join("pkgdir");
    binpkg(&host_pkgdir, "app-misc", "one-1");
    write(
        &host_pkgdir.join("Packages"),
        "TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 0\n",
    );
    write(
        &conf.join("etc/portage/make.conf"),
        &format!("PKGDIR=\"{}\"\n", host_pkgdir.display()),
    );

    let (rc, out, err) = run(Some(&image), Some(&conf), &["emaint", "binhost", "--check"]);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(
        out.contains(&host_pkgdir.join("Packages").display().to_string()),
        "{out}{err}"
    );
}

/// The package-directory applets share the resolved path: `qlist -k`,
/// `qwhich -b` and `equery list -b` all see the host `PKGDIR` with `ROOT`
/// from the environment.
#[test]
fn pkgdir_applets_with_root_env_use_the_host_pkgdir() {
    let image = support::scratch("t1396-applets-image");
    let host = support::scratch("t1396-applets-host");
    let host_pkgdir = host.join("pkgdir");
    fs::create_dir_all(&host_pkgdir).unwrap();
    let rel = "sys-apps/sed-4.10-r1.gpkg.tar";
    write(&host_pkgdir.join(rel), "x");
    write(
        &host_pkgdir.join("Packages"),
        &format!(
            "TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 1\n\n\
             CPV: sys-apps/sed-4.10-r1\nSLOT: 0\nPATH: {rel}\nSIZE: 1\n"
        ),
    );
    repo(&image);
    support::entry(&image, "sys-apps", "sed-4.10-r1", "0", "", &[]);
    write(
        &image.join("etc/portage/make.conf"),
        &format!("PKGDIR=\"{}\"\n", host_pkgdir.display()),
    );

    let (rc, out, err) = run(Some(&image), Some(&image), &["qlist", "-k", "-I"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(out, "sys-apps/sed\n", "{out}{err}");
    let (rc, out, err) = run(Some(&image), Some(&image), &["qwhich", "-b", "sed"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(
        out,
        format!("{}/sys-apps/sed-4.10-r1.gpkg.tar\n", host_pkgdir.display()),
        "{out}{err}"
    );
    // The installed sed has a binary package in the host PKGDIR, so `-b`
    // (missing binpkgs) prints nothing.
    let (rc, out, err) = run(
        Some(&image),
        Some(&image),
        &["equery", "-q", "list", "-b", "sys-apps/sed"],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(out, "", "{out}{err}");
}

/// Opposite control: an explicit `--root` keeps joining `PKGDIR` and `DISTDIR`
/// below the root and reads that root's settings, even when `ROOT` names the
/// same path.
#[test]
fn explicit_root_keeps_joining_pkgdir_and_distdir() {
    let image = support::scratch("t1396-exp-image");
    let host = support::scratch("t1396-exp-host");
    let host_pkgdir = host.join("pkgdir");
    binpkg(&host_pkgdir, "app-misc", "host-1");
    let host_dist = host.join("distdir");
    fs::create_dir_all(&host_dist).unwrap();
    fs::write(host_dist.join("host-1.tar.gz"), "x").unwrap();
    repo(&image);
    write(
        &image.join("etc/portage/make.conf"),
        &format!(
            "PKGDIR=\"{}\"\nDISTDIR=\"{}\"\n",
            host_pkgdir.display(),
            host_dist.display()
        ),
    );
    let joined_pkg = joined_under(&image, &host_pkgdir);
    binpkg(&joined_pkg, "app-misc", "joined-1");
    let joined_dist = joined_under(&image, &host_dist);
    fs::create_dir_all(&joined_dist).unwrap();
    fs::write(joined_dist.join("joined-1.tar.gz"), "x").unwrap();

    let image_s = image.display().to_string();
    let (rc, out, err) = run(Some(&image), None, &["eclean-pkg", "--root", &image_s]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        !joined_pkg.join("app-misc/joined-1.tbz2").exists(),
        "{out}{err}"
    );
    assert!(
        host_pkgdir.join("app-misc/host-1.tbz2").exists(),
        "host path was touched: {out}{err}"
    );
    let (rc, out, err) = run(Some(&image), None, &["eclean-dist", "--root", &image_s]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!joined_dist.join("joined-1.tar.gz").exists(), "{out}{err}");
    assert!(
        host_dist.join("host-1.tar.gz").exists(),
        "host path was touched: {out}{err}"
    );
}

/// `ROOT` in the environment names only the target. The `PKGDIR` that the
/// target's own `make.conf` names is not one this host cleans.
#[test]
fn root_env_does_not_read_the_settings_of_the_target() {
    let image = support::scratch("t1396-target-image");
    let host = support::scratch("t1396-target-host");
    let pkgdir = host.join("pkgdir");
    let kept = binpkg(&pkgdir, "app-misc", "kept-1");
    repo(&image);
    write(
        &image.join("etc/portage/make.conf"),
        &format!("PKGDIR=\"{}\"\n", pkgdir.display()),
    );
    let (_, out, err) = run(Some(&image), None, &["eclean-pkg", "--pretend"]);
    assert!(!format!("{out}{err}").contains("kept-1"), "{out}{err}");
    assert!(kept.exists());
}

/// A `make.conf` that cannot be parsed stops the tools that delete or write:
/// the default directory is not the one the user configured.
#[test]
fn a_broken_make_conf_stops_instead_of_using_the_default_directories() {
    let root = support::scratch("t1396-broken");
    repo(&root);
    let stray = binpkg(&root.join("var/cache/binpkgs"), "app-misc", "stray-1");
    write(&root.join("var/cache/distfiles/stray-1.tar.gz"), "x");
    write(&root.join("etc/a"), "old\n");
    write(&root.join("etc/._cfg0000_a"), "old\n");
    write(
        &root.join("etc/portage/make.conf"),
        "PKGDIR=\"/mypkgs\"\nFOO=\"unterminated\n",
    );
    let at = format!("--root={}", root.display());
    for args in [
        &["eclean-pkg", &at] as &[&str],
        &["eclean-dist", &at],
        &["emaint", "--fix", "binhost", &at],
        &["dispatch-conf", "--auto", &at],
    ] {
        let (rc, out, err) = run(None, None, args);
        assert_ne!(rc, 0, "{args:?}: {out}{err}");
        assert!(err.contains("make.conf"), "{args:?}: {out}{err}");
    }
    assert!(stray.exists());
    assert!(root.join("var/cache/distfiles/stray-1.tar.gz").exists());
    assert!(!root.join("var/cache/binpkgs/Packages").exists());
    assert!(root.join("etc/._cfg0000_a").exists());
}
