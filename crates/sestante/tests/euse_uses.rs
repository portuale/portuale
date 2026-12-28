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
fn euse_enable_disable_make_conf_file() {
    let root = world("euse-ed-file");
    let (rc, _, err) = on(&root, &["euse", "-E", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert!(conf.contains("nls") && !conf.contains("-nls"), "{conf}");
    let (_, out, _) = on(&root, &["euse", "-a"]);
    assert!(
        out.lines().any(|l| l.starts_with("nls ")),
        "nls must be active: {out}"
    );
    let (rc, _, err) = on(&root, &["euse", "-D", "ssl"]);
    assert_eq!(rc, 0, "{err}");
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert!(conf.contains("-ssl"), "{conf}");
    let (_, out, _) = on(&root, &["euse", "-a"]);
    assert!(
        !out.lines().any(|l| l.starts_with("ssl ")),
        "ssl must be off: {out}"
    );
}

#[test]
fn euse_prune_removes_both_signs_from_make_conf() {
    let root = world("euse-prune");
    let (rc, _, err) = on(&root, &["euse", "-R", "ssl", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert!(!conf.contains("ssl") && !conf.contains("nls"), "{conf}");
    // `-P` is the same form under its alias.
    let (rc, _, err) = on(&root, &["euse", "-E", "ssl"]);
    assert_eq!(rc, 0, "{err}");
    let (rc, _, err) = on(&root, &["euse", "-P", "ssl"]);
    assert_eq!(rc, 0, "{err}");
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert!(!conf.contains("ssl"), "{conf}");
}

#[test]
fn euse_prune_scrubs_every_file_of_a_make_conf_directory() {
    let root = world("euse-prune-dir");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00default"), "USE=\"ssl -nls\"\n").unwrap();
    fs::write(mc.join("10local"), "USE=\"ssl\"\nCFLAGS=\"-O2\"\n").unwrap();
    let (rc, _, err) = on(&root, &["euse", "-R", "ssl"]);
    assert_eq!(rc, 0, "{err}");
    for e in fs::read_dir(&mc).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() {
            let t = fs::read_to_string(&p).unwrap();
            assert!(!t.contains("ssl"), "{p:?}: {t}");
        }
    }
}

#[test]
fn euse_enable_writes_into_a_make_conf_directory() {
    let root = world("euse-ed-dir");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00default"), "USE=\"ssl\"\n").unwrap();
    let (rc, _, err) = on(&root, &["euse", "-E", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let mut seen = false;
    for e in fs::read_dir(&mc).unwrap() {
        let p = e.unwrap().path();
        if p.is_file() && fs::read_to_string(&p).unwrap().contains("nls") {
            seen = true;
        }
    }
    assert!(seen, "no file under make.conf/ enables nls");
}

#[test]
fn euse_package_flag_in_a_package_use_file() {
    let root = world("euse-pu-file");
    let (rc, _, err) = on(&root, &["euse", "-E", "-p", "app-misc/foo", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let pu = fs::read_to_string(root.join("etc/portage/package.use")).unwrap();
    assert!(
        pu.lines()
            .any(|l| l.starts_with("app-misc/foo") && l.contains("nls")),
        "{pu}"
    );
    let (rc, _, err) = on(&root, &["euse", "-D", "-p", "app-misc/foo", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let pu = fs::read_to_string(root.join("etc/portage/package.use")).unwrap();
    // Disabling records the negative; only pruning removes the line.
    assert!(pu.lines().any(|l| l == "app-misc/foo -nls"), "{pu}");
    let (rc, _, err) = on(&root, &["euse", "-R", "-p", "app-misc/foo", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let pu = fs::read_to_string(root.join("etc/portage/package.use")).unwrap();
    assert!(!pu.contains("nls"), "{pu}");
}

#[test]
fn euse_package_flag_in_a_package_use_directory() {
    let root = world("euse-pu-dir");
    let dir = root.join("etc/portage/package.use");
    fs::create_dir_all(&dir).unwrap();
    let (rc, _, err) = on(&root, &["euse", "-E", "-p", "app-misc/foo", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let f = dir.join("foo");
    let text = fs::read_to_string(&f).unwrap();
    assert!(
        text.contains("app-misc/foo") && text.contains("nls"),
        "{text}"
    );
    let (rc, _, err) = on(&root, &["euse", "-R", "-p", "app-misc/foo", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let gone = !f.exists() || !fs::read_to_string(&f).unwrap().contains("nls");
    assert!(gone, "nls must be pruned from package.use/foo");
}

#[test]
fn euse_rejects_unknown_flags_packages_and_bare_edits() {
    let root = world("euse-bad");
    // Unknown global flag: nothing is written.
    let (rc, _, _) = on(&root, &["euse", "-E", "nosuchflag"]);
    assert_eq!(rc, 2);
    let (rc, _, _) = on(&root, &["euse", "-E", "-p", "app-misc/nope", "nls"]);
    assert_eq!(rc, 2);
    // Enabling with no flags never prompts; it fails instead.
    let (rc, _, err) = on(&root, &["euse", "-E"]);
    assert_eq!(rc, 2, "{err}");
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert_eq!(conf, "USE=\"ssl -nls\"\n");
}

#[test]
fn euse_pretend_shows_the_plan_and_writes_nothing() {
    let root = world("euse-pretend");
    let (rc, out, _) = on(&root, &["euse", "-E", "nls", "--pretend"]);
    assert_eq!(rc, 0);
    assert!(out.contains("nls"), "{out}");
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert_eq!(conf, "USE=\"ssl -nls\"\n");
    let (rc, out, _) = on(
        &root,
        &["euse", "-E", "-p", "app-misc/foo", "nls", "--pretend"],
    );
    assert_eq!(rc, 0);
    assert!(out.contains("app-misc/foo"), "{out}");
    assert!(!root.join("etc/portage/package.use").exists());
}

/// After `--` a `-flag` word turns the flag off, in `package.use` and in
/// `make.conf`; pruning drops it.
#[test]
fn euse_takes_a_negative_flag_after_the_end_of_options() {
    let root = world("euse-negative");
    let (rc, _, err) = on(
        &root,
        &["euse", "-E", "-p", "app-misc/foo", "--", "-nls", "ssl"],
    );
    assert_eq!(rc, 0, "{err}");
    let pu = fs::read_to_string(root.join("etc/portage/package.use")).unwrap();
    assert!(pu.contains("-nls") && pu.contains("ssl"), "{pu}");
    assert!(!pu.contains("--nls") && !pu.contains("-ssl"), "{pu}");
    let (rc, _, err) = on(&root, &["euse", "-R", "-p", "app-misc/foo", "--", "-nls"]);
    assert_eq!(rc, 0, "{err}");
    let pu = fs::read_to_string(root.join("etc/portage/package.use")).unwrap();
    assert!(!pu.contains("nls"), "{pu}");

    let (rc, out, err) = on(&root, &["euse", "--json", "-E", "--", "-ssl"]);
    assert_eq!(rc, 0, "{err}");
    assert!(out.contains("\"disable\""), "{out}");
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert!(conf.contains("-ssl") && !conf.contains("--ssl"), "{conf}");
}

#[test]
fn euse_edits_report_json() {
    let root = world("euse-json");
    let (rc, out, _) = on(&root, &["euse", "--json", "-E", "nls"]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.lines().all(|l| l.trim_start().starts_with('{')),
        "{out}"
    );
    assert!(out.contains("\"flag\"") && out.contains("nls"), "{out}");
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

/// `euse -R -p` must not scrub a longer package name: gentoolkit's
/// `scrub_use_flag` greps `pkg(-ver)?` as a substring, so `app-misc/foo-bar`
/// also matches `app-misc/foo`; the port requires the `-` suffix to start
/// with a digit instead (deliberate difference, review #874 I3).
#[test]
fn euse_prune_does_not_touch_longer_package_names() {
    let root = world("euse-foo-bar");
    fs::write(
        root.join("etc/portage/package.use"),
        "app-misc/foo nls\napp-misc/foo-bar nls\n",
    )
    .unwrap();
    let (rc, _, err) = on(&root, &["euse", "-R", "-p", "app-misc/foo", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let pu = fs::read_to_string(root.join("etc/portage/package.use")).unwrap();
    assert_eq!(pu, "app-misc/foo-bar nls\n", "{pu}");
}

/// An in-root `make.conf` link stays a link: the write goes to the real file
/// (review #874 I2; the old code renamed over the link and destroyed it).
#[test]
fn euse_enable_through_in_root_symlink_keeps_the_link() {
    let root = world("euse-link");
    let mc = root.join("etc/portage/make.conf");
    let real = root.join("etc/portage/make.conf.real");
    fs::rename(&mc, &real).unwrap();
    std::os::unix::fs::symlink(&real, &mc).unwrap();
    let (rc, _, err) = on(&root, &["euse", "-E", "nls"]);
    assert_eq!(rc, 0, "{err}");
    assert!(
        fs::symlink_metadata(&mc).unwrap().is_symlink(),
        "make.conf must stay a symlink"
    );
    let text = fs::read_to_string(&real).unwrap();
    assert!(text.contains("nls") && !text.contains("-nls"), "{text}");
}

fn assert_no_tmp(dir: &Path) {
    fn walk(d: &Path, bad: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if fs::symlink_metadata(&p)
                .map(|m| m.is_dir())
                .unwrap_or(false)
            {
                walk(&p, bad);
            } else if p.to_string_lossy().ends_with(".euse-tmp") {
                bad.push(p);
            }
        }
    }
    let mut bad = Vec::new();
    walk(dir, &mut bad);
    assert!(bad.is_empty(), "tmp residue: {bad:?}");
}

/// `etc/portage` linking outside the root is refused: exit 2, the outside
/// file is untouched, and no `*.euse-tmp` is left behind (review #874 I1).
#[test]
fn euse_escape_through_a_root_link_is_refused() {
    let root = world("euse-escape");
    let outside = scratch("euse-escape-out");
    let moved = outside.join("portage");
    fs::rename(root.join("etc/portage"), &moved).unwrap();
    std::os::unix::fs::symlink(&moved, root.join("etc/portage")).unwrap();
    let (rc, _, _) = on(&root, &["euse", "-E", "nls"]);
    assert_eq!(rc, 2);
    let text = fs::read_to_string(moved.join("make.conf")).unwrap();
    assert_eq!(text, "USE=\"ssl -nls\"\n", "{text}");
    assert_no_tmp(&root);
    assert_no_tmp(&outside);
}

/// The same escape through the `package.use` leaf: the parent link leaves the
/// root, so the write is refused before anything is created (review #874 I1).
#[test]
fn euse_parent_escape_is_refused_before_any_write() {
    let root = world("euse-parent-escape");
    let outside = scratch("euse-parent-escape-out");
    let moved = outside.join("portage");
    fs::rename(root.join("etc/portage"), &moved).unwrap();
    std::os::unix::fs::symlink(&moved, root.join("etc/portage")).unwrap();
    fs::remove_file(moved.join("make.conf")).unwrap();
    let (rc, _, _) = on(&root, &["euse", "-E", "-p", "app-misc/foo", "nls"]);
    assert_eq!(rc, 2);
    assert!(!moved.join("package.use").exists());
    assert_no_tmp(&root);
    assert_no_tmp(&outside);
}

/// A directory-shaped `make.conf` is read by the profile reader: `-a` shows
/// the flags of every file, and `${USE}` expands across them (Portage
/// `config.py:404-417` `getconfig(..., recursive=True)` over
/// `_recursive_file_list`).
#[test]
fn make_conf_directory_is_read_by_euse_a() {
    let root = world("euse-dir-read");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00-base"), "USE=\"nls\"\n").unwrap();
    fs::write(mc.join("10-more"), "USE=\"${USE} ssl\"\n").unwrap();
    let (rc, out, err) = on(&root, &["euse", "-a"]);
    assert_eq!(rc, 0, "{err}");
    assert!(err.is_empty(), "{err}");
    assert!(out.lines().any(|l| l.starts_with("nls ")), "{out}");
    assert!(out.lines().any(|l| l.starts_with("ssl ")), "{out}");
}

/// Hidden files and editor backups under `make.conf/` are never config
/// (Portage `_recursive_basename_filter`).
#[test]
fn make_conf_directory_skips_backups_and_hidden() {
    let root = world("euse-dir-filter");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00-base"), "USE=\"nls\"\n").unwrap();
    fs::write(mc.join("00-base~"), "USE=\"evil\"\n").unwrap();
    fs::write(mc.join(".hidden"), "USE=\"evil\"\n").unwrap();
    let (rc, out, err) = on(&root, &["euse", "-a"]);
    assert_eq!(rc, 0, "{err}");
    assert!(out.lines().any(|l| l.starts_with("nls ")), "{out}");
    assert!(!out.contains("evil"), "{out}");
}

/// An edit written into `make.conf/` is visible to the next read; the
/// old "not read by the profile reader" warning is gone.
#[test]
fn euse_edit_then_read() {
    let root = world("euse-dir-edit-read");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00-base"), "USE=\"ssl\"\n").unwrap();
    let (rc, _, err) = on(&root, &["euse", "-E", "nls"]);
    assert_eq!(rc, 0, "{err}");
    assert!(!err.contains("not read by the profile reader"), "{err}");
    let (_, out, _) = on(&root, &["euse", "-a"]);
    assert!(out.lines().any(|l| l.starts_with("nls ")), "{out}");
}

/// Pruning a directory reports only the flags each file really sets: a file
/// holding `ssl` alone must not print a `nls` removal (review #874 M3).
#[test]
fn euse_prune_dir_reports_only_present_flags() {
    let root = world("euse-prune-flags");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00default"), "USE=\"ssl\"\n").unwrap();
    fs::write(mc.join("10local"), "USE=\"nls\"\n").unwrap();
    let (rc, _, err) = on(&root, &["euse", "-R", "ssl", "nls"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(err.matches("Removing flag \"ssl\"").count(), 1, "{err}");
    assert_eq!(err.matches("Removing flag \"nls\"").count(), 1, "{err}");
}

/// `--pretend` on a directory prune shows the plan and writes nothing.
#[test]
fn euse_pretend_prune_dir_writes_nothing() {
    let root = world("euse-pretend-dir");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00default"), "USE=\"ssl -nls\"\n").unwrap();
    let (rc, out, _) = on(&root, &["euse", "-R", "ssl", "--pretend"]);
    assert_eq!(rc, 0);
    assert!(out.contains("would write"), "{out}");
    let text = fs::read_to_string(mc.join("00default")).unwrap();
    assert_eq!(text, "USE=\"ssl -nls\"\n", "{text}");
}

/// `--json` covers the package, prune and directory edit forms.
#[test]
fn euse_json_covers_package_prune_and_dir() {
    let root = world("euse-json-forms");
    let (rc, out, _) = on(&root, &["euse", "--json", "-R", "ssl"]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains("\"action\":\"prune\"") && out.contains("\"package\":null"),
        "{out}"
    );
    let (rc, out, _) = on(
        &root,
        &["euse", "--json", "-R", "-p", "app-misc/foo", "ssl"],
    );
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("\"package\":\"app-misc/foo\""), "{out}");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00default"), "USE=\"ssl\"\n").unwrap();
    let (rc, out, _) = on(&root, &["euse", "--json", "-E", "nls"]);
    assert_eq!(rc, 0, "{out}");
    assert!(
        out.contains("\"action\":\"enable\"") && out.contains("make.conf"),
        "{out}"
    );
}

/// A directory without any `USE` gains a new `make.conf/euse` file.
#[test]
fn euse_enable_creates_make_conf_euse_in_a_dir_without_use() {
    let root = world("euse-euse-file");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00default"), "CFLAGS=\"-O2\"\n").unwrap();
    let (rc, _, err) = on(&root, &["euse", "-E", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let text = fs::read_to_string(mc.join("euse")).unwrap();
    assert!(text.contains("nls"), "{text}");
}

/// A bare `-D` never prompts; it fails instead.
#[test]
fn euse_bare_disable_is_an_error() {
    let root = world("euse-bare-d");
    let (rc, _, _) = on(&root, &["euse", "-D"]);
    assert_eq!(rc, 2);
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert_eq!(conf, "USE=\"ssl -nls\"\n", "{conf}");
}

/// Enabling twice warns the second time and never duplicates the flag.
#[test]
fn euse_enable_twice_warns_and_writes_once() {
    let root = world("euse-twice");
    let (rc, _, err) = on(&root, &["euse", "-E", "nls"]);
    assert_eq!(rc, 0, "{err}");
    let (rc, _, err) = on(&root, &["euse", "-E", "nls"]);
    assert_eq!(rc, 0, "{err}");
    assert!(err.contains("already enabled"), "{err}");
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert_eq!(conf.matches("nls").count(), 1, "{conf}");
}

/// `-E` sees a `+flag` token as already enabled instead of duplicating it
/// (review #874 M5).
#[test]
fn euse_enable_sees_plus_flag_as_enabled() {
    let root = world("euse-plus");
    fs::write(root.join("etc/portage/make.conf"), "USE=\"ssl +nls\"\n").unwrap();
    let (rc, _, err) = on(&root, &["euse", "-E", "nls"]);
    assert_eq!(rc, 0, "{err}");
    assert!(err.contains("already enabled"), "{err}");
    let conf = fs::read_to_string(root.join("etc/portage/make.conf")).unwrap();
    assert_eq!(conf, "USE=\"ssl +nls\"\n", "{conf}");
}

/// Pruning a package whose flag file emptied removes the file but leaves an
/// escaping link alone (review #874 M1).
#[test]
fn euse_clean_package_use_leaves_an_escaping_link() {
    let root = world("euse-clean-link");
    let outside = scratch("euse-clean-link-out");
    let dir = root.join("etc/portage/package.use");
    fs::create_dir_all(&dir).unwrap();
    let target = outside.join("real");
    fs::write(&target, "").unwrap();
    std::os::unix::fs::symlink(&target, dir.join("evil")).unwrap();
    let (rc, _, err) = on(&root, &["euse", "-E", "-p", "app-misc/foo", "nls"]);
    assert_eq!(rc, 0, "{err}");
    assert!(dir.join("foo").is_file());
    let (rc, _, err) = on(&root, &["euse", "-R", "-p", "app-misc/foo", "nls"]);
    assert_eq!(rc, 0, "{err}");
    assert!(!dir.join("foo").exists(), "the emptied file goes");
    assert!(
        fs::symlink_metadata(dir.join("evil")).unwrap().is_symlink(),
        "the escaping link stays"
    );
}

/// The applets that write system state ignore a strict caller umask, as
/// Portage's tools do (`os.umask(0o22)`), so a new `package.use` stays readable.
#[test]
fn a_new_package_use_is_readable_under_umask_077() {
    use std::os::unix::fs::PermissionsExt;
    let root = world("euse-umask");
    let out = std::process::Command::new("sh")
        .args(["-c", "umask 077; exec \"$@\"", "sh"])
        .arg(env!("CARGO_BIN_EXE_sestante"))
        .args(["euse", "--root"])
        .arg(&root)
        .args(["-E", "-p", "app-misc/foo", "nls"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mode = fs::metadata(root.join("etc/portage/package.use"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o644);
}
