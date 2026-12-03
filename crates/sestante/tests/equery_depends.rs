//! `equery depends`, `equery size` and `equery check` over a hand-written VDB
//! with real files under the scratch root.

mod support;

use std::fs;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use support::{ebuild, entry, on, repo, scratch};

const MD5_ABC: &str = "900150983cd24fb0d6963f7d28e17f72";

fn run(r: &Path, args: &[&str]) -> (u8, String, String) {
    let mut v = vec!["equery", "-N"];
    v.extend(args);
    on(r, &v)
}

/// A file of `body` under `root` whose mtime is the epoch second `t`.
fn put(root: &Path, path: &str, body: &str, t: u64) {
    let p = root.join(path.trim_start_matches('/'));
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(&p, body).unwrap();
    let f = fs::File::options().write(true).open(&p).unwrap();
    f.set_modified(UNIX_EPOCH + Duration::from_secs(t)).unwrap();
}

fn deps_root(name: &str) -> std::path::PathBuf {
    let r = scratch(name);
    entry(&r, "sys-apps", "sed-4.10-r1", "0", "", &[]);
    entry(
        &r,
        "app-admin",
        "eselect-1.4.32",
        "0",
        "",
        &[("DEPEND", "sys-apps/sed"), ("RDEPEND", "sys-apps/sed")],
    );
    entry(
        &r,
        "app-eselect",
        "eselect-ctags-1.20",
        "0",
        "",
        &[("RDEPEND", ">=app-admin/eselect-1.2.3 !sys-apps/sed")],
    );
    entry(
        &r,
        "sys-apps",
        "portage-3.0-r1",
        "0",
        "",
        &[
            (
                "RDEPEND",
                "|| ( foo/bar >=sys-apps/sed-4.0.5 ) x? ( sys-apps/sed )",
            ),
            ("BDEPEND", "sys-apps/sed"),
        ],
    );
    r
}

#[test]
fn direct_dependents_with_aligned_continuation_rows() {
    let r = deps_root("eqd-direct");
    let (rc, out, _) = run(&r, &["depends", "sed"]);
    assert_eq!(rc, 0);
    let want = [
        "app-admin/eselect-1.4.32 (sys-apps/sed)",
        "                         (sys-apps/sed)",
        "sys-apps/portage-3.0-r1 (>=sys-apps/sed-4.0.5)",
        "                        (x ? sys-apps/sed)",
        "                        (sys-apps/sed)",
        "",
    ]
    .join("\n");
    assert_eq!(out, want);
}

#[test]
fn indirect_search_indents_by_depth_and_depth_limits_it() {
    let r = deps_root("eqd-indirect");
    let (_, out, _) = run(&r, &["depends", "-D", "sed"]);
    assert!(
        out.contains(
            "app-admin/eselect-1.4.32 (sys-apps/sed)\n                         (sys-apps/sed)\n app-eselect/eselect-ctags-1.20 (>=app-admin/eselect-1.2.3)\n"
        ),
        "{out}"
    );
    let (_, one, _) = run(&r, &["depends", "-D", "--depth=1", "sed"]);
    assert_eq!(one, out);
    let (_, none, _) = run(&r, &["depends", "-D", "--depth=1", "eselect"]);
    assert_eq!(
        none,
        " app-eselect/eselect-ctags-1.20 (>=app-admin/eselect-1.2.3)\n".trim_start()
    );
}

#[test]
fn quiet_template_and_exit_codes() {
    let r = deps_root("eqd-misc");
    let (_, out, _) = on(&r, &["equery", "-q", "depends", "sed"]);
    assert_eq!(out, "app-admin/eselect-1.4.32\nsys-apps/portage-3.0-r1\n");
    let (_, out, _) = run(&r, &["depends", "-F", "$cpv|$slot|$$|$nope", "eselect"]);
    assert_eq!(out, "app-eselect/eselect-ctags-1.20|0|$|$nope\n");
    assert_eq!(run(&r, &["depends", "nothing"]).0, 1);
    assert_eq!(run(&r, &["depends", "-a", "sed"]).0, 2);
    assert_eq!(run(&r, &["depends", "--depth=x", "sed"]).0, 2);
    assert_eq!(run(&r, &["depends"]).0, 2);
}

#[test]
fn all_packages_adds_tree_versions_including_masked() {
    // Behaviour source: gentoolkit 0.8.2, equery/depends.py:221-224 (with
    // -a, help line 151, the candidate set is get_cpvs: every tree version
    // first, then the installed-only ones, finally string-sorted) — see
    // LLM/evidence/02.959/t8-capture.txt. The masked row passes straight
    // through: -a does no visibility filtering.
    let r = scratch("eqd-all");
    entry(
        &r,
        "app-misc",
        "old-1",
        "0",
        "",
        &[("RDEPEND", "app-misc/lib")],
    );
    entry(&r, "app-misc", "lib-1", "0", "", &[]);
    let g = repo(&r, "gentoo");
    let tree_dep =
        |kw: &'static str| vec![("KEYWORDS", kw), ("SLOT", "0"), ("RDEPEND", "app-misc/lib")];
    ebuild(&g, "app-misc", "new-1", &tree_dep("amd64"));
    ebuild(&g, "app-misc", "masked-1", &tree_dep(""));
    fs::create_dir_all(g.join("profiles")).unwrap();
    fs::write(g.join("profiles/package.mask"), "app-misc/masked\n").unwrap();
    // Without -a only the installed dependant shows, exactly as before.
    let (rc, out, _) = run(&r, &["depends", "app-misc/lib"]);
    assert_eq!((rc, out.as_str()), (0, "app-misc/old-1 (app-misc/lib)\n"));
    // With -a the tree versions join in, masked one included, string-sorted.
    let (rc, out, err) = run(&r, &["depends", "-a", "app-misc/lib"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "app-misc/masked-1 (app-misc/lib)\napp-misc/new-1 (app-misc/lib)\n\
             app-misc/old-1 (app-misc/lib)\n"
        ),
        "{err}"
    );
}

/// With `-a`, `$location` names where each row is: `I` installed, `P` in
/// the main repository, `O` in an overlay, absent as `-` (gentoolkit 0.8.2
/// `package.py` location letters; the same column `list`, `has` and `hasuse`
/// print). Rows here are an installed-only package, a main-tree ebuild and an
/// overlay ebuild, sorted by category and name.
#[test]
fn all_packages_location_names_installed_tree_and_overlay() {
    let r = scratch("eqd-location");
    entry(
        &r,
        "app-misc",
        "inst-1",
        "0",
        "",
        &[("RDEPEND", "app-misc/target")],
    );
    let g = repo(&r, "gentoo");
    let o = repo(&r, "overlay");
    fs::create_dir_all(r.join("etc/portage/repos.conf")).unwrap();
    fs::write(
        r.join("etc/portage/repos.conf/00-default.conf"),
        "[DEFAULT]\nmain-repo = gentoo\n",
    )
    .unwrap();
    let dep = [
        ("KEYWORDS", "amd64"),
        ("SLOT", "0"),
        ("RDEPEND", "app-misc/target"),
    ];
    ebuild(&g, "app-misc", "tree-1", &dep);
    ebuild(&o, "app-misc", "over-1", &dep);
    let (rc, out, err) = run(
        &r,
        &["depends", "-a", "-F", "$location $cpv", "app-misc/target"],
    );
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out,
        "I-- app-misc/inst-1\n--O app-misc/over-1\n-P- app-misc/tree-1\n"
    );
    // The default rows are unchanged.
    let (_, out, _) = run(&r, &["depends", "-a", "app-misc/target"]);
    assert!(
        out.starts_with("app-misc/inst-1 (app-misc/target)\n"),
        "{out}"
    );
}

#[test]
fn depends_direct_flag_is_accepted() {
    // Behaviour source: gentoolkit 0.8.2, equery/depends.py:191-195 versus
    // :168-187: -d/--direct stay in the opts but change nothing (direct is
    // already the default).
    let r = deps_root("eqd-direct-flag");
    let (rc, out, _) = run(&r, &["depends", "-d", "sed"]);
    let (_, want, _) = run(&r, &["depends", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(out, want);
    let (rc, out, _) = run(&r, &["depends", "--direct", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(out, want);
}

fn files_root(name: &str) -> std::path::PathBuf {
    let r = scratch(name);
    put(&r, "/usr/bin/tool", "abc", 1_700_000_000);
    fs::hard_link(r.join("usr/bin/tool"), r.join("usr/bin/tool2")).unwrap();
    std::os::unix::fs::symlink("tool", r.join("usr/bin/link")).unwrap();
    let c = format!(
        "dir /usr\ndir /usr/bin\nobj /usr/bin/tool {MD5_ABC} 1700000000\n\
         obj /usr/bin/tool2 {MD5_ABC} 1700000000\nsym /usr/bin/link -> tool 1700000000\n\
         obj /usr/bin/gone {MD5_ABC} 1700000000\n"
    );
    entry(&r, "app-misc", "tool-1", "0", &c, &[]);
    entry(&r, "app-misc", "other-2", "0", "dir /usr\n", &[]);
    r
}

#[test]
fn size_counts_existing_entries_once_per_inode() {
    let r = files_root("eqs-count");
    let (rc, out, _) = run(&r, &["size", "app-misc/tool"]);
    assert_eq!(rc, 0);
    // The directories, one of the two hard links, the symlink; `gone` is skipped.
    assert!(out.contains("Total files : 4\n"), "{out}");
    // Directories count by their own size too, so add up what the disk says.
    let on_disk: u64 = ["usr", "usr/bin", "usr/bin/tool", "usr/bin/link"]
        .iter()
        .map(|p| fs::symlink_metadata(r.join(p)).unwrap().len())
        .sum();
    let (_, out, _) = run(&r, &["size", "-b", "tool"]);
    assert!(out.contains(&format!("Total size  : {on_disk}\n")), "{out}");
    let (_, out, _) = on(&r, &["equery", "-q", "size", "tool"]);
    assert_eq!(
        out,
        format!("app-misc/tool-1: total(4), inaccessible(1), size({on_disk})\n")
    );
}

#[test]
fn size_regex_and_no_match() {
    let r = files_root("eqs-regex");
    let (rc, out, _) = run(&r, &["size", "-f", "^app-misc/(tool|other)$"]);
    assert_eq!(rc, 0);
    assert!(out.contains(" * app-misc/other-2\n") && out.contains(" * app-misc/tool-1\n"));
    let (rc, _, err) = run(&r, &["size", "none"]);
    assert_eq!(rc, 1);
    assert!(
        err.contains("No installed packages matching 'none'"),
        "{err}"
    );
}

#[test]
fn check_reports_each_failure_kind_once() {
    let r = files_root("eqk-kinds");
    let (rc, out, err) = run(&r, &["check", "tool"]);
    assert_eq!(rc, 0);
    assert!(
        out.contains("* Checking app-misc/tool-1 ...\n   5 out of 6 files passed\n"),
        "{out}"
    );
    assert_eq!(err, "!!! /usr/bin/gone does not exist\n");
    fs::write(r.join("usr/bin/tool"), "xyz").unwrap();
    fs::remove_file(r.join("usr/bin/link")).unwrap();
    std::os::unix::fs::symlink("elsewhere", r.join("usr/bin/link")).unwrap();
    let (_, _, err) = run(&r, &["check", "tool"]);
    assert!(
        err.contains("!!! /usr/bin/tool has incorrect MD5sum\n"),
        "{err}"
    );
    assert!(
        err.contains("!!! /usr/bin/link does not point to tool\n"),
        "{err}"
    );
    // tool2 is the same inode as tool, so it fails the same way.
    assert!(
        err.contains("!!! /usr/bin/tool2 has incorrect MD5sum\n"),
        "{err}"
    );
}

#[test]
fn check_mtime_quiet_and_only_failures() {
    let r = files_root("eqk-mtime");
    put(&r, "/usr/bin/tool", "abc", 1_600_000_000);
    let (_, _, err) = run(&r, &["check", "tool"]);
    assert!(
        err.contains("!!! /usr/bin/tool has wrong mtime (is 1600000000, should be 1700000000)\n"),
        "{err}"
    );
    let (_, out, _) = on(&r, &["equery", "-q", "check", "tool"]);
    assert_eq!(out, "app-misc/tool-1: failed(3)\n");
    let (_, out, _) = run(&r, &["check", "-o", "-f", "^app-misc/"]);
    assert!(out.contains("tool-1") && !out.contains("other-2"), "{out}");
    let (rc, _, err) = run(&r, &["check", "none"]);
    assert_eq!(rc, 1);
    assert!(err.contains("No installed packages matching"), "{err}");
}
