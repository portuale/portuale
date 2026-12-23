//! `qsearch`, `qkeyword`, `eshowkw`, `equery keywords`, `imlate` and `epkginfo`
//! over a hand-written repository.

mod support;

use std::fs;
use std::path::PathBuf;

use support::{ebuild, entry, on, repo, scratch};

/// A repository with `sys-apps/less` (two versions), `app-text/lesspipe`,
/// `sys-apps/sed` and an arch list of amd64, arm, x86 and x64-macos.
fn tree(name: &str) -> PathBuf {
    let r = scratch(name);
    let loc = repo(&r, "gentoo");
    fs::write(
        loc.join("profiles/arch.list"),
        "amd64\narm\nx86\n# prefix\nx64-macos\n",
    )
    .unwrap();
    fs::write(
        loc.join("profiles/arches.desc"),
        "amd64\tstable\narm\ttesting\nx86\tstable\n",
    )
    .unwrap();
    let m = |k: &'static str, d: &'static str| {
        [
            ("KEYWORDS", k),
            ("DESCRIPTION", d),
            ("SLOT", "0"),
            ("EAPI", "8"),
        ]
    };
    ebuild(
        &loc,
        "sys-apps",
        "less-600",
        &m("amd64 arm x86", "Excellent text file viewer"),
    );
    ebuild(
        &loc,
        "sys-apps",
        "less-610",
        &m("~amd64 arm ~x86", "Excellent text file viewer"),
    );
    ebuild(
        &loc,
        "sys-apps",
        "less-9999",
        &m("", "Excellent text file viewer"),
    );
    ebuild(
        &loc,
        "app-text",
        "lesspipe-2.0",
        &m("amd64", "Preprocessor for less"),
    );
    ebuild(&loc, "sys-apps", "sed-4.9", &m("x86 ~arm", "Stream editor"));
    fs::write(
        loc.join("sys-apps/less/metadata.xml"),
        "<pkgmetadata><maintainer type=\"project\"><email>base@example.org</email></maintainer>\
<upstream><remote-id type=\"github\">gwsw/less</remote-id></upstream>\
<use><flag name=\"pcre\">Use <pkg>dev-libs/libpcre</pkg></flag></use></pkgmetadata>",
    )
    .unwrap();
    r
}

#[test]
fn qsearch_matches_names_and_descriptions_once_per_package() {
    let r = tree("ts-qsearch");
    let (rc, out, _) = on(&r, &["qsearch", "-s", "^less"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "app-text/lesspipe: Preprocessor for less\nsys-apps/less: Excellent text file viewer\n"
        )
    );
    // The description search finds lesspipe by its text, not its name.
    let (_, out, _) = on(&r, &["qsearch", "-S", "preprocessor"]);
    assert_eq!(out, "app-text/lesspipe: Preprocessor for less\n");
    let (_, out, _) = on(&r, &["qsearch", "-sv", "-N", "^less$"]);
    assert_eq!(out, "sys-apps/less-9999\n");
    let (_, out, _) = on(&r, &["qsearch", "-R", "^sed$"]);
    assert_eq!(out, "sys-apps/sed::gentoo: Stream editor\n");
    let (rc, _, _) = on(&r, &["qsearch", "nothing-like-this"]);
    assert_eq!(rc, 1);
    let (_, out, _) = on(&r, &["qsearch", "--json", "^sed$"]);
    assert!(out.starts_with("{\"atom\":\"sys-apps/sed-4.9\""), "{out}");
}

#[test]
fn qkeyword_actions_follow_the_keywords() {
    let r = tree("ts-qkeyword");
    let (_, out, _) = on(&r, &["qkeyword", "-a", "amd64", "-p", "less"]);
    assert_eq!(out, "sys-apps/less-610 ~amd64 +arm ~x86 \n");
    let (_, out, _) = on(&r, &["qkeyword", "-S", "amd64", "-p", "less"]);
    assert_eq!(out, "sys-apps/less-600\n");
    let (_, out, _) = on(&r, &["qkeyword", "-T", "amd64", "-p", "less"]);
    assert_eq!(out, "sys-apps/less-610\n");
    // The newest keyworded version is only ~amd64.
    let (_, out, _) = on(&r, &["qkeyword", "-t", "amd64", "-p", "less"]);
    assert_eq!(out, "sys-apps/less-610 ~amd64 +arm ~x86 \n");
    let (_, out, _) = on(&r, &["qkeyword", "-n", "amd64", "-c", "sys-apps"]);
    assert_eq!(out, "sys-apps/sed-4.9 ~arm +x86 \n");
    let (rc, _, _) = on(&r, &["qkeyword", "-S", "amd64", "-p", "nothing"]);
    assert_eq!(rc, 1);
    let (rc, _, err) = on(&r, &["qkeyword", "-a", "sparc"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not an architecture"), "{err}");
    let (_, out, _) = on(&r, &["qkeyword", "-A", "x86"]);
    assert_eq!(out, "x86\n");
}

#[test]
fn qkeyword_stats_counts_packages_and_architectures() {
    let r = tree("ts-qkeyword-stats");
    let (rc, out, _) = on(&r, &["qkeyword", "-s"]);
    assert_eq!(rc, 0);
    assert!(out.contains("|    categories |       2 |"), "{out}");
    assert!(out.contains("|      packages |       3 |"), "{out}");
    assert!(out.contains("|       ebuilds |       5 |"), "{out}");
    assert!(
        out.contains("|        amd64 |       2 |       0 |       2 |      66.67% |"),
        "{out}"
    );
}

#[test]
fn eshowkw_draws_the_version_table() {
    let r = tree("ts-eshowkw");
    entry(&r, "sys-apps", "less-610", "0", "", &[]);
    let (rc, out, _) = on(&r, &["eshowkw", "sys-apps/less"]);
    let want = "\
Keywords for sys-apps/less:
       |       |   u   |  
       | a     |   n   |  
       | m     | e u s | r
       | d x a | a s l | e
       | 6 8 r | p e o | p
       | 4 6 m | i d t | o
-------+-------+-------+-------
   600 | + + + | 8 o 0 | gentoo
[I]610 | ~ ~ + | 8 o   | gentoo
  9999 | o o o | 8 o   | gentoo
";
    assert_eq!((rc, out.as_str()), (0, want));
    let (_, out, _) = on(&r, &["equery", "-N", "keywords", "-a", "amd64", "less"]);
    assert!(out.contains("   600 | + | 8 o 0 | gentoo"), "{out}");
    let (rc, _, err) = on(&r, &["eshowkw", "nothere"]);
    assert_eq!((rc, err.as_str()), (1, "No such package \"nothere\"\n"));
}

/// `-A top` reads the header from the first row and left aligns the versions.
///
/// Capture: `LLM/evidence/02.959/t10-capture.txt`, `-A top` run (rule 1):
/// the same fixture prints `600  ` where the default prints ` 600`.
#[test]
fn eshowkw_aligns_the_header_and_versions_to_the_top() {
    let r = tree("ts-eshowkw-top");
    entry(&r, "sys-apps", "less-610", "0", "", &[]);
    let (rc, out, _) = on(&r, &["eshowkw", "-A", "top", "sys-apps/less"]);
    let want = "\
Keywords for sys-apps/less:
       | a x a | e u s | r
       | m 8 r | a n l | e
       | d 6 m | p u o | p
       | 6     | i s t | o
       | 4     |   e   |  
       |       |   d   |  
-------+-------+-------+-------
600    | + + + | 8 o 0 | gentoo
[I]610 | ~ ~ + | 8 o   | gentoo
9999   | o o o | 8 o   | gentoo
";
    assert_eq!((rc, out.as_str()), (0, want));
    // The long form is the same flag; a bad value is a usage error like the host's exit 2.
    let (rc, out, _) = on(&r, &["eshowkw", "--align", "top", "sys-apps/less"]);
    assert_eq!((rc, out.as_str()), (0, want));
    // `equery keywords` shares the table through `run_as`.
    let (rc, out, _) = on(&r, &["equery", "keywords", "-A", "top", "sys-apps/less"]);
    assert_eq!((rc, out.as_str()), (0, want));
    let (rc, _, err) = on(&r, &["eshowkw", "-A", "sideways", "sys-apps/less"]);
    assert_eq!(rc, 2);
    assert!(err.contains("usage:"), "{err}");
}

/// `-T versionlist` transposes the table: versions across the top, arches down the side.
///
/// Capture: `LLM/evidence/02.959/t10-capture.txt`, `-T versionlist` run
/// (rule 2): the same fixture has ` amd64 | + ~ o` rows and a `  slot | 0    ` row.
#[test]
fn eshowkw_transposes_the_table_for_versionlist() {
    let r = tree("ts-eshowkw-transpose");
    entry(&r, "sys-apps", "less-610", "0", "", &[]);
    let (rc, out, _) = on(&r, &["eshowkw", "-T", "versionlist", "sys-apps/less"]);
    let want = "\
Keywords for sys-apps/less:
       |   [  
       |   I  
       |   ] 9
       | 6 6 9
       | 0 1 9
       | 0 0 9
-------+------
 amd64 | + ~ o
   x86 | + ~ o
   arm | + + o
-------+------
  eapi | 8 8 8
unused | o o o
  slot | 0    
-------+------
  repo | g g g
       | e e e
       | n n n
       | t t t
       | o o o
       | o o o
";
    assert_eq!((rc, out.as_str()), (0, want));
    let (rc, _, err) = on(&r, &["eshowkw", "-T", "sideways", "sys-apps/less"]);
    assert_eq!(rc, 2);
    assert!(err.contains("usage:"), "{err}");
}

/// `-B` bolds every other arch column, but only with colour (`-C`): piped and
/// without a terminal the output is otherwise byte identical to the default.
///
/// Capture: `LLM/evidence/02.959/t10-capture.txt`, `-B -C` run (rule 4) and
/// the scope cuts: sestante wraps the captured bold positions in its own
/// `eixview::paint` escapes instead of the host palette, so `-C` alone and
/// `-B` alone print the plain table.
#[test]
fn eshowkw_bolds_every_other_column() {
    let r = tree("ts-eshowkw-bold");
    entry(&r, "sys-apps", "less-610", "0", "", &[]);
    let (rc, plain, _) = on(&r, &["eshowkw", "sys-apps/less"]);
    assert_eq!(rc, 0);
    // Without colour the bold flag is invisible, like the host piped run.
    let (rc, out, _) = on(&r, &["eshowkw", "-B", "sys-apps/less"]);
    assert_eq!((rc, out.as_str()), (0, plain.as_str()));
    let (rc, out, _) = on(&r, &["eshowkw", "-C", "sys-apps/less"]);
    assert_eq!((rc, out.as_str()), (0, plain.as_str()));
    let (rc, out, _) = on(&r, &["eshowkw", "-B", "-C", "sys-apps/less"]);
    // `B` wraps one char the way `eixview::paint` does.
    const B: &str = "\x1b[1m";
    const Z: &str = "\x1b[0m";
    let want = format!(
        "Keywords for sys-apps/less:
       | {B} {Z}   {B} {Z} |   {B}u{Z}   | {B} {Z}
       | {B}a{Z}   {B} {Z} |   {B}n{Z}   | {B} {Z}
       | {B}m{Z}   {B} {Z} | e {B}u{Z} s | {B}r{Z}
       | {B}d{Z} x {B}a{Z} | a {B}s{Z} l | {B}e{Z}
       | {B}6{Z} 8 {B}r{Z} | p {B}e{Z} o | {B}p{Z}
       | {B}4{Z} 6 {B}m{Z} | i {B}d{Z} t | {B}o{Z}
-------+-------+-------+-------
   600 | {B}+{Z} + {B}+{Z} | 8 o 0 | gentoo
[I]610 | {B}~{Z} ~ {B}+{Z} | 8 o   | gentoo
  9999 | {B}o{Z} o {B}o{Z} | 8 o   | gentoo
"
    );
    assert_eq!((rc, out.as_str()), (0, want.as_str()));
}

/// `-v` prints the sestante version, not gentoolkit's number.
///
/// Capture: `LLM/evidence/02.959/t10-capture.txt`, `-v` run (rule 5):
/// the host prints `0.8.2`; sestante follows its `eix` convention instead.
#[test]
fn eshowkw_reports_its_version() {
    let r = tree("ts-eshowkw-version");
    let (rc, out, _) = on(&r, &["eshowkw", "-v"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            format!("eshowkw (sestante) {}\n", env!("CARGO_PKG_VERSION")).as_str()
        )
    );
    let (rc, out, _) = on(&r, &["eshowkw", "--version"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            format!("eshowkw (sestante) {}\n", env!("CARGO_PKG_VERSION")).as_str()
        )
    );
}

#[test]
fn imlate_lists_versions_the_main_arch_is_late_for() {
    let r = tree("ts-imlate");
    // arm has less-610 stable; amd64 only ~amd64 there, and no stable newer than 600.
    let (rc, out, _) = on(
        &r,
        &[
            "imlate",
            "-m",
            "amd64",
            "-t",
            "arm",
            "--mtime",
            "0",
            "sys-apps/less",
        ],
    );
    assert_eq!(rc, 0);
    let body: Vec<&str> = out.lines().skip(5).collect();
    assert_eq!(
        body,
        [
            "category/package[:SLOT]) our version best version",
            "-------------------------------------------------",
            "sys-apps/less            600         610"
        ]
    );
    assert!(out.contains("1 Stable and 0 Keyword(~) candidates for 'gentoo' on 'amd64'"));
    // A fresh ebuild is not old enough for the default 30 days.
    let (_, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "arm", "sys-apps/less"]);
    assert!(out.contains("0 Stable and 0 Keyword(~)"), "{out}");
    let (rc, _, err) = on(&r, &["imlate", "-m", "sparc"]);
    assert_eq!(rc, 2);
    assert!(err.contains("invalid MAIN ARCH"), "{err}");
}

#[test]
fn imlate_reads_the_architecture_from_the_profile() {
    let r = tree("ts-imlate-profile");
    let prof = r.join("var/db/repos/gentoo/profiles/arch/amd64");
    fs::create_dir_all(&prof).unwrap();
    fs::write(prof.join("make.defaults"), "ARCH=\"amd64\"\n").unwrap();
    let child = r.join("var/db/repos/gentoo/profiles/default");
    fs::create_dir_all(&child).unwrap();
    fs::write(child.join("parent"), "../arch/amd64\n").unwrap();
    std::os::unix::fs::symlink(&child, r.join("etc/portage/make.profile")).unwrap();
    let (rc, out, _) = on(&r, &["qkeyword", "-A"]);
    assert_eq!((rc, out.as_str()), (0, "amd64\n"));
}

#[test]
fn epkginfo_shows_metadata_and_keywords() {
    let r = tree("ts-epkginfo");
    let (rc, out, _) = on(&r, &["epkginfo", "sys-apps/less"]);
    let dir = r.join("var/db/repos/gentoo/sys-apps/less");
    let want = format!(
        "Maintainer:  base@example.org\nUpstream:    Remote-ID:   gwsw/less (github)\nLocation:    {}\n\
Keywords:    600:0: amd64 x86\nKeywords:    610:0: arm ~amd64 ~x86\nKeywords:    9999:0: \nLicense:     \n",
        dir.display()
    );
    assert_eq!((rc, out.as_str()), (0, want.as_str()));
    let (_, out, _) = on(&r, &["epkginfo", "-m", "less"]);
    assert_eq!(out, "base@example.org\n");
    let (_, out, _) = on(&r, &["epkginfo", "-u", "less"]);
    assert_eq!(out, "pcre\nUse dev-libs/libpcre\n\n");
    let (_, out, _) = on(&r, &["epkginfo", "-d", "sed"]);
    assert_eq!(out, "Stream editor\n");
    let (rc, _, err) = on(&r, &["epkginfo", "nothere"]);
    assert_eq!(rc, 1);
    assert!(err.contains("no packages matching"), "{err}");
    let (rc, _, err) = on(&r, &["epkginfo", "-S", "less"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not implemented"), "{err}");
}

#[test]
fn qkeyword_dropped_finds_a_keyword_the_newest_version_lost() {
    let r = tree("ts-qkeyword-dropped");
    let loc = r.join("var/db/repos/gentoo");
    ebuild(
        &loc,
        "app-misc",
        "tool-1",
        &[("KEYWORDS", "amd64 arm"), ("SLOT", "0")],
    );
    ebuild(
        &loc,
        "app-misc",
        "tool-2",
        &[("KEYWORDS", "amd64"), ("SLOT", "0")],
    );
    let (rc, out, _) = on(&r, &["qkeyword", "-d", "arm"]);
    assert_eq!((rc, out.as_str()), (0, "app-misc/tool-2 +amd64 \n"));
    let (_, out, _) = on(&r, &["qkeyword", "-i", "arm", "-p", "tool"]);
    assert_eq!(out, "");
}

/// A category that cannot be read: the answer is given, and says it may be
/// incomplete.
#[test]
fn a_query_says_what_it_could_not_read() {
    let r = tree("tree-unreadable");
    let broken = r.join("var/db/repos/gentoo/dev-libs");
    std::os::unix::fs::symlink("nowhere", &broken).unwrap();
    for args in [
        &["qsearch", "less"][..],
        &["eshowkw", "sys-apps/sed"],
        &["equery", "meta", "sys-apps/sed"],
    ] {
        let (rc, out, err) = on(&r, args);
        assert_eq!(rc, 0, "{args:?}: {out}{err}");
        assert!(
            err.contains(&format!("warning: cannot read {}", broken.display())),
            "{args:?}: {err}"
        );
        assert_eq!(err.matches("cannot read").count(), 1, "{args:?}: {err}");
    }
    fs::remove_file(&broken).unwrap();
    let (_, _, err) = on(&r, &["qsearch", "less"]);
    assert_eq!(err, "");
}
