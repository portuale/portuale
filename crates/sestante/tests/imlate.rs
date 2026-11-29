//! `imlate` over a hand-written repository, one test per option of the manpage.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use support::{ebuild, on, repo, scratch};

fn age(loc: &Path, cat: &str, pn: &str, pf: &str, days: u64) {
    let f = fs::File::options()
        .write(true)
        .open(loc.join(cat).join(pn).join(format!("{pf}.ebuild")))
        .unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(days * 86400 + 3600))
        .unwrap();
}

/// A tree with arches amd64, arm and x86; every ebuild is 60 days old except `fresh`.
fn tree(name: &str) -> PathBuf {
    let r = scratch(name);
    let loc = repo(&r, "gentoo");
    fs::write(loc.join("profiles/arch.list"), "amd64\narm\nx86\n").unwrap();
    let add = |cat: &str, pn: &str, pf: &str, kw: &str, slot: &str, days: u64| {
        ebuild(
            &loc,
            cat,
            pf,
            &[("KEYWORDS", kw), ("SLOT", slot), ("EAPI", "8")],
        );
        age(&loc, cat, pn, pf, days);
    };
    add("cat-a", "old", "old-1", "amd64 x86", "0", 60);
    add("cat-a", "old", "old-2", "~amd64 x86", "0", 60);
    add("cat-a", "nokw", "nokw-1", "x86", "0", 60);
    add("cat-a", "slotted", "slotted-3", "~amd64 x86", "3", 60);
    add("cat-b", "fresh", "fresh-1", "~amd64 x86", "0", 1);
    add("cat-b", "done", "done-1", "amd64 x86", "0", 60);
    add("cat-b", "minus", "minus-1", "-amd64 x86", "0", 60);
    add("cat-b", "star", "star-1", "-* x86", "0", 60);
    add("cat-b", "armonly", "armonly-1", "arm", "0", 60);
    for (cat, pn, who) in [
        ("cat-a", "old", "dev@example.org"),
        ("cat-b", "fresh", "other@example.com"),
    ] {
        fs::write(
            loc.join(cat).join(pn).join("metadata.xml"),
            format!("<pkgmetadata><maintainer type=\"person\"><email>{who}</email></maintainer></pkgmetadata>"),
        )
        .unwrap();
    }
    r
}

/// The package rows of a report.
fn rows(out: &str) -> Vec<String> {
    out.lines()
        .skip(7)
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

#[test]
fn defaults_are_main_amd64_target_x86_and_30_days() {
    let r = tree("imlate-defaults");
    let (rc, out, _) = on(&r, &["imlate"]);
    assert_eq!(rc, 0);
    assert!(
        out.contains("2 Stable and 1 Keyword(~) candidates for 'gentoo' on 'amd64'"),
        "{out}"
    );
    assert_eq!(
        rows(&out),
        ["cat-a/old 1 2", "cat-a/slotted:3 3", "cat-a/~nokw 1",].map(String::from)
    );
}

#[test]
fn main_and_target_choose_the_architectures() {
    let r = tree("imlate-main");
    // main arm, target x86: arm is stable on armonly only, so everything else is late there.
    let (rc, out, _) = on(&r, &["imlate", "-m", "arm", "-t", "x86"]);
    assert_eq!(rc, 0);
    assert!(out.contains("on 'arm'"), "{out}");
    assert!(out.contains("0 Stable and 6 Keyword(~)"), "{out}");
    let (_, out, _) = on(&r, &["imlate", "--main=arm", "--target=amd64", "-s"]);
    assert!(
        out.contains("0 Stable and 0 Keyword") || out.contains("0 Stable candidates"),
        "{out}"
    );
    // A target with ~ also sees testing versions.
    let (_, out, _) = on(&r, &["imlate", "-m", "x86", "-t", "~amd64", "-k"]);
    assert!(
        out.contains("Keyword(~) candidates for 'gentoo' on 'x86'"),
        "{out}"
    );
    let (rc, _, err) = on(&r, &["imlate", "-m", "sparc"]);
    assert_eq!((rc, err.contains("invalid MAIN ARCH")), (2, true));
    let (rc, _, err) = on(&r, &["imlate", "--target", "sparc"]);
    assert_eq!((rc, err.contains("invalid TARGET ARCH")), (2, true));
}

#[test]
fn mtime_sets_the_minimum_age() {
    let r = tree("imlate-mtime");
    let (_, out, _) = on(&r, &["imlate", "--mtime", "0", "-s"]);
    assert!(out.contains("3 Stable candidates"), "{out}");
    assert!(rows(&out).contains(&"cat-b/fresh 1".to_string()), "{out}");
    let (_, out, _) = on(&r, &["imlate", "--mtime=100", "-s"]);
    assert!(out.contains("0 Stable candidates"), "{out}");
    let (rc, _, err) = on(&r, &["imlate", "--mtime", "soon"]);
    assert_eq!((rc, err.contains("--mtime")), (2, true));
}

#[test]
fn stable_and_keyword_select_the_kind() {
    let r = tree("imlate-sk");
    let (_, out, _) = on(&r, &["imlate", "-s"]);
    assert!(out.contains("2 Stable candidates"), "{out}");
    assert!(!rows(&out).iter().any(|l| l.contains('~')), "{out}");
    let (_, out, _) = on(&r, &["imlate", "--stable"]);
    assert!(out.contains("2 Stable candidates"), "{out}");
    let (_, out, _) = on(&r, &["imlate", "-k"]);
    assert!(out.contains("1 Keyword(~) candidates"), "{out}");
    assert_eq!(rows(&out), ["cat-a/~nokw 1".to_string()]);
    let (_, out, _) = on(&r, &["imlate", "--keyword"]);
    assert!(out.contains("1 Keyword(~) candidates"), "{out}");
    let (_, out, _) = on(&r, &["imlate", "-s", "-k"]);
    assert!(out.contains("2 Stable and 1 Keyword(~)"), "{out}");
}

#[test]
fn maintainer_matches_by_prefix_of_the_email() {
    let r = tree("imlate-maint");
    let (_, out, _) = on(&r, &["imlate", "-M", "dev@example.org", "--mtime", "0"]);
    assert_eq!(rows(&out), ["cat-a/old 1 2".to_string()]);
    let (_, out, _) = on(&r, &["imlate", "--maintainer=other", "--mtime", "0"]);
    assert_eq!(rows(&out), ["cat-b/fresh 1".to_string()]);
    let (_, out, _) = on(&r, &["imlate", "-M", "nobody"]);
    assert!(rows(&out).is_empty(), "{out}");
    let (_, out, _) = on(&r, &["imlate", "-M", "nobody,dev"]);
    assert_eq!(rows(&out), ["cat-a/old 1 2".to_string()]);
}

#[test]
fn categories_are_comma_separated() {
    let r = tree("imlate-cats");
    let (_, out, _) = on(&r, &["imlate", "-C", "cat-b", "--mtime", "0"]);
    assert_eq!(rows(&out), ["cat-b/fresh 1".to_string()]);
    let (_, out, _) = on(
        &r,
        &["imlate", "--category", "cat-b, cat-a", "--mtime", "0"],
    );
    assert_eq!(rows(&out).len(), 4, "{out}");
    let (_, out, _) = on(&r, &["imlate", "--categories=cat-a"]);
    assert_eq!(rows(&out).len(), 3, "{out}");
    let (rc, _, err) = on(&r, &["imlate", "-C", "cat-a,nope"]);
    assert_eq!((rc, err.contains("invalid category")), (2, true));
}

#[test]
fn file_writes_the_report_and_version_help_work() {
    let r = tree("imlate-file");
    let f = r.join("report.txt");
    let (rc, out, _) = on(&r, &["imlate", "-f", f.to_str().unwrap()]);
    assert_eq!((rc, out.as_str()), (0, ""));
    let text = fs::read_to_string(&f).unwrap();
    assert!(text.contains("cat-a/old"), "{text}");
    let g = r.join("long.txt");
    on(&r, &["imlate", &format!("--file={}", g.display())]);
    assert_eq!(rows(&fs::read_to_string(&g).unwrap()), rows(&text));
    let (_, out, err) = on(&r, &["imlate", "-f", "stderr", "-k"]);
    assert!(out.is_empty() && err.contains("cat-a/~nokw"), "{out}{err}");
    let (rc, out, _) = on(&r, &["imlate", "--version"]);
    assert_eq!((rc, out.starts_with("imlate")), (0, true));
    let (rc, out, _) = on(&r, &["imlate", "--help"]);
    assert!(rc == 0 && out.contains("--mtime"), "{out}");
    let (rc, _, err) = on(&r, &["imlate", "--bogus"]);
    assert_eq!((rc, err.contains("--bogus")), (2, true));
}

#[test]
fn packages_on_the_command_line_narrow_the_search() {
    let r = tree("imlate-pkgs");
    let (_, out, _) = on(&r, &["imlate", "old", "cat-a/nokw"]);
    assert_eq!(
        rows(&out),
        ["cat-a/old 1 2", "cat-a/~nokw 1"].map(String::from)
    );
}

#[test]
fn masked_versions_are_left_out_by_the_repository_and_the_user() {
    let r = tree("imlate-masks");
    let loc = r.join("var/db/repos/gentoo");
    fs::write(loc.join("profiles/package.mask"), "=cat-a/old-2\n").unwrap();
    let (_, out, _) = on(&r, &["imlate"]);
    assert_eq!(
        rows(&out),
        ["cat-a/slotted:3 3", "cat-a/~nokw 1"].map(String::from)
    );
    fs::create_dir_all(r.join("etc/portage")).unwrap();
    fs::write(r.join("etc/portage/package.mask"), "cat-a/nokw\n").unwrap();
    let (_, out, _) = on(&r, &["imlate"]);
    assert_eq!(rows(&out), ["cat-a/slotted:3 3"].map(String::from));
}
