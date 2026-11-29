//! `euse` and `equery uses` on a small hand-made repository.

mod support;

use std::fs;
use std::path::Path;

use support::{ebuild, entry, on, repo, scratch};

/// A repository with global and local descriptions, and two versions of `app-misc/foo`.
fn world(name: &str) -> std::path::PathBuf {
    let root = scratch(name);
    let loc = repo(&root, "gentoo");
    fs::write(
        loc.join("profiles/use.desc"),
        "# comment\nnls - Native language support\nssl - Secure sockets\n",
    )
    .unwrap();
    fs::create_dir_all(loc.join("profiles/desc")).unwrap();
    fs::write(
        loc.join("profiles/desc/video_cards.desc"),
        "intel - Intel video\n",
    )
    .unwrap();
    fs::create_dir_all(loc.join("app-misc/foo")).unwrap();
    fs::write(
        loc.join("app-misc/foo/metadata.xml"),
        "<pkgmetadata><use><flag name=\"fast\">Go <pkg>a/b</pkg> fast</flag></use></pkgmetadata>",
    )
    .unwrap();
    let meta = |iuse: &'static str| [("KEYWORDS", "amd64"), ("SLOT", "0"), ("IUSE", iuse)];
    ebuild(&loc, "app-misc", "foo-1", &meta("+fast nls ssl"));
    ebuild(
        &loc,
        "app-misc",
        "foo-2",
        &meta("fast -nls ssl video_cards_intel"),
    );
    fs::create_dir_all(root.join("etc/portage")).unwrap();
    fs::write(root.join("etc/portage/make.conf"), "USE=\"ssl -nls\"\n").unwrap();
    root
}

fn has(s: &str, line: &str) -> bool {
    s.lines().any(|l| l == line)
}

#[test]
fn euse_i_describes_global_and_local() {
    let root = world("euse-i");
    let (rc, out, _) = on(&root, &["euse", "-i", "ssl", "fast"]);
    assert_eq!(rc, 0, "{out}");
    assert!(has(&out, "[+ C    ] ssl - Secure sockets"), "{out}");
    assert!(has(&out, "[-      ] fast"), "{out}");
    assert!(has(&out, "    app-misc/foo: Go a/b fast"), "{out}");
    assert!(has(&out, "        [+ B] 1 [gentoo]"), "{out}");
    assert!(has(&out, "        [-  ] 2 [gentoo]"), "{out}");
}

#[test]
fn euse_i_nothing_found_is_exit_1() {
    let root = world("euse-none");
    let (rc, out, _) = on(&root, &["euse", "-i", "nosuchflag"]);
    assert_eq!(rc, 1);
    assert_eq!(out.matches("no matching entries found").count(), 2);
}

#[test]
fn euse_g_and_l_pick_one_block() {
    let root = world("euse-gl");
    let (_, g, _) = on(&root, &["euse", "-g", "-i", "nls"]);
    assert!(g.contains("global use flags") && !g.contains("local use flags"));
    assert!(has(&g, "[- c    ] nls - Native language support"), "{g}");
    let (_, l, _) = on(&root, &["euse", "-l", "-i", "fast"]);
    assert!(l.contains("local use flags") && !l.contains("global use flags"));
}

#[test]
fn euse_a_lists_active_flags() {
    let root = world("euse-a");
    let (rc, out, _) = on(&root, &["euse", "-a"]);
    assert_eq!(rc, 0);
    assert!(out.contains("ssl"), "{out}");
    assert!(!out.contains("nls"), "{out}");
}

#[test]
fn euse_installed_lists_packages_and_local_entries() {
    let root = world("euse-I");
    entry(
        &root,
        "app-misc",
        "foo-1",
        "0",
        "",
        &[("IUSE", "+fast nls ssl"), ("USE", "fast ssl")],
    );
    let (_, out, _) = on(&root, &["euse", "-I", "ssl"]);
    assert!(
        out.contains("Installed packages matching this USE flag:"),
        "{out}"
    );
    assert!(has(&out, "app-misc/foo-1"), "{out}");
    let (_, out, _) = on(&root, &["euse", "-I", "-l", "fast"]);
    assert!(out.contains("fast (app-misc/foo):\nGo a/b fast"), "{out}");
}

#[test]
fn euse_refuses_to_edit() {
    let root = world("euse-write");
    for flag in ["-E", "-D", "-R", "-P"] {
        let (rc, _, err) = on(&root, &["euse", flag, "ssl"]);
        assert_eq!(rc, 2, "{flag}");
        assert!(err.contains("does not edit"), "{err}");
    }
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert_eq!(conf, "USE=\"ssl -nls\"\n");
}

#[test]
fn uses_shows_final_and_installed_columns() {
    let root = world("uses");
    entry(
        &root,
        "app-misc",
        "foo-2",
        "0",
        "",
        &[("IUSE", "fast ssl"), ("USE", "ssl")],
    );
    let (rc, out, _) = on(&root, &["equery", "-N", "uses", "app-misc/foo"]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.starts_with("[ Legend : U - final flag setting"),
        "{out}"
    );
    assert!(
        out.contains(" * Found these USE flags for app-misc/foo-2:"),
        "{out}"
    );
    assert!(has(&out, " - - fast              : Go a/b fast"), "{out}");
    assert!(
        has(&out, " - - nls               : Native language support"),
        "{out}"
    );
    assert!(
        has(&out, " + + ssl               : Secure sockets"),
        "{out}"
    );
    assert!(has(&out, " - - video_cards_intel : Intel video"), "{out}");
}

#[test]
fn uses_quiet_and_all_versions() {
    let root = world("uses-a");
    let (rc, out, _) = on(&root, &["equery", "-q", "uses", "-a", "app-misc/foo"]);
    assert_eq!(rc, 0);
    // version 1 has fast on by default, version 2 has it off
    assert_eq!(out.lines().filter(|l| *l == "+fast").count(), 1, "{out}");
    assert_eq!(out.lines().filter(|l| *l == "-fast").count(), 1, "{out}");
}

#[test]
fn uses_package_use_wins_and_mask_hides() {
    let root = world("uses-pu");
    fs::write(
        root.join("etc/portage/package.use"),
        "app-misc/foo fast nls\n",
    )
    .unwrap();
    let loc = root.join("var/db/repos/gentoo");
    let prof = loc.join("profiles/p");
    fs::create_dir_all(&prof).unwrap();
    fs::write(prof.join("package.use.mask"), "app-misc/foo ssl\n").unwrap();
    std::os::unix::fs::symlink(&prof, root.join("etc/portage/make.profile")).unwrap();
    let (_, out, _) = on(&root, &["equery", "-q", "uses", "app-misc/foo"]);
    assert!(has(&out, "+fast") && has(&out, "+nls"), "{out}");
    assert!(!out.contains("ssl"), "masked flags are hidden: {out}");
    let (_, out, _) = on(&root, &["equery", "-q", "uses", "-f", "app-misc/foo"]);
    assert!(has(&out, "(-ssl)"), "{out}");
}

#[test]
fn uses_unknown_package_is_exit_1() {
    let root = world("uses-none");
    let (rc, out, err) = on(&root, &["equery", "uses", "app-misc/zzz"]);
    assert_eq!(rc, 1);
    assert!(out.is_empty());
    assert!(err.contains("No packages matching"), "{err}");
    let _ = Path::new("");
}
