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
    let (rc, _, err) = on(&r, &["eshowkw", "-A", "top", "less"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not implemented"), "{err}");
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
