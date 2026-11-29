//! `enalyze` over a small hand-written system: USE and keyword reports, the
//! rebuild lines, and the refusals for everything that would write.

mod support;

use std::fs;
use std::path::PathBuf;

use support::{ebuild, entry, on, repo, scratch};

/// amd64 system with USE `a b`, ACCEPT_KEYWORDS `~amd64`, and four installed packages:
/// `app-a/one` (flags used by default, one switched off, one extra on),
/// `app-a/two` (a testing keyword), `app-b/three` (no flags), `virtual/v`.
fn system(name: &str) -> PathBuf {
    let r = scratch(name);
    let loc = repo(&r, "gentoo");
    fs::write(loc.join("profiles/arch.list"), "amd64\nx86\n").unwrap();
    let prof = loc.join("profiles/base");
    fs::create_dir_all(&prof).unwrap();
    fs::write(
        prof.join("make.defaults"),
        "ARCH=\"amd64\"\nUSE=\"a b\"\nACCEPT_KEYWORDS=\"amd64\"\n",
    )
    .unwrap();
    std::os::unix::fs::symlink(&prof, r.join("etc/portage/make.profile")).unwrap();
    fs::write(
        r.join("etc/portage/make.conf"),
        "ACCEPT_KEYWORDS=\"~amd64\"\n",
    )
    .unwrap();
    let meta = |iuse: &'static str, kw: &'static str| {
        [
            ("IUSE", iuse),
            ("KEYWORDS", kw),
            ("SLOT", "0"),
            ("EAPI", "8"),
        ]
    };
    ebuild(&loc, "app-a", "one-1", &meta("a +b c d", "amd64"));
    ebuild(&loc, "app-a", "two-2", &meta("a", "~amd64"));
    ebuild(&loc, "app-b", "three-3", &meta("", "amd64"));
    let rec = |cat: &str, pf: &str, use_: &'static str, iuse: &'static str, kw: &'static str| {
        entry(
            &r,
            cat,
            pf,
            "0",
            "",
            &[("USE", use_), ("IUSE", iuse), ("KEYWORDS", kw)],
        )
    };
    // a is default on and used; b is default on (+b) but off; c is used; d is neither.
    rec("app-a", "one-1", "a c amd64", "a +b c d", "amd64");
    rec("app-a", "two-2", "a amd64", "a", "~amd64");
    rec("app-b", "three-3", "amd64", "", "amd64");
    rec("virtual", "v-1", "", "", "amd64");
    r
}

#[test]
fn analyze_use_counts_each_flag() {
    let r = system("enalyze-use");
    let (rc, out, err) = on(&r, &["enalyze", "analyze", "use"]);
    assert_eq!((rc, err.as_str()), (0, ""), "{out}");
    let want = [
        " Flag                                 System  #pkgs",
        "+a .................................. default     2",
        "-b .................................. .......     1",
        "+c .................................. .......     1",
        "===================================================",
        "Total number of flags in report = 3",
        "",
    ]
    .join("\n");
    assert_eq!(out, format!("{want}\n"), "{out}");
}

#[test]
fn analyze_use_verbose_unset_prepend_and_quiet() {
    let r = system("enalyze-use-v");
    let (_, out, _) = on(&r, &["enalyze", "analyze", "use", "-v", "-u", "-P", "* "]);
    assert!(
        out.contains("* +a .................................. default     2 app-a/one-1\n"),
        "{out}"
    );
    assert!(
        out.contains(&format!("{}app-a/two-2\n", " ".repeat(52))),
        "{out}"
    );
    let unset_row = format!("*  d {} ....... {:>5} app-a/one-1\n", ".".repeat(34), 1);
    assert!(out.contains(&unset_row), "{out}");
    assert!(
        out.contains("Total number of installed ebuilds = 4"),
        "{out}"
    );
    let (_, out, _) = on(&r, &["enalyze", "-q", "analyze", "use"]);
    assert_eq!(out.lines().count(), 3, "{out}");
    assert!(!out.contains("Flag"), "{out}");
}

#[test]
fn analyze_keywords_reports_stable_and_testing() {
    let r = system("enalyze-kw");
    let (rc, out, _) = on(&r, &["enalyze", "analyze", "keywords"]);
    assert_eq!(rc, 0);
    let want = "\n Keyword               System  #pkgs\n amd64 ............... default     2\n\
~amd64 ............... default     1\n\
===================================================\n\
Total number of keywords in report = 1\n\n";
    assert_eq!(out, want);
    let (_, out, _) = on(&r, &["enalyze", "analyze", "keywords", "-v"]);
    assert!(
        out.contains(
            "Current system ARCH = amd64\nCurrent system ACCEPT_KEYWORDS = amd64 ~amd64\n"
        ),
        "{out}"
    );
    assert!(out.contains("default     2 app-a/one-1\n"), "{out}");
}

#[test]
fn analyze_packages_lists_flags_per_package() {
    let r = system("enalyze-pk");
    let (_, out, _) = on(&r, &["enalyze", "analyze", "packages"]);
    assert!(
        out.starts_with("   cat/pkg-ver                             USE Flags\n"),
        "{out}"
    );
    assert!(out.contains("\napp-a/one-1 a, c, -b\n"), "{out}");
    assert!(out.contains("\napp-b/three-3 \n"), "{out}");
    assert!(out.contains("\nvirtual/v-1 \n"), "{out}");
    assert!(
        out.contains("Total number of installed ebuilds = 4\n"),
        "{out}"
    );
    let (_, out, _) = on(&r, &["enalyze", "analyze", "packages", "-u", "-v"]);
    assert!(
        out.contains(&format!("\napp-a/one-1{}a, c, -b, -d\n", ".".repeat(34))),
        "{out}"
    );
    // A narrow width wraps with the continuation indented under the flags.
    let (_, out, _) = on(&r, &["enalyze", "analyze", "packages", "-W", "18", "-u"]);
    assert!(
        out.contains("\napp-a/one-1 a, c,\n            -b, -d\n"),
        "{out}"
    );
}

#[test]
fn rebuild_pretend_shows_what_differs_from_the_defaults() {
    let r = system("enalyze-rebuild");
    let (rc, out, _) = on(&r, &["enalyze", "rebuild", "use", "-p"]);
    assert_eq!(rc, 0);
    assert!(
        out.contains("  -- Scanning installed packages for USE flag settings that\n"),
        "{out}"
    );
    assert!(out.contains("\n  app-a/one -b c\n"), "{out}");
    assert!(!out.contains("two"), "{out}");
    let (_, out, _) = on(&r, &["enalyze", "rebuild", "use", "--pretend", "-e", "-v"]);
    assert!(out.contains("\n  =app-a/one-1 -b c\n"), "{out}");
    assert!(
        out.contains("-- Found 1 packages that need entries"),
        "{out}"
    );
    assert!(out.contains("     1 different packages"), "{out}");
    let (_, out, _) = on(&r, &["enalyze", "rebuild", "use", "-p", "-s"]);
    assert!(out.contains("\n  app-a/one:0 -b c\n"), "{out}");
    let (_, out, _) = on(&r, &["enalyze", "r", "keywords", "-p"]);
    assert!(
        out.contains("Total number of entries in report = 0"),
        "{out}"
    );
}

#[test]
fn json_lists_rows() {
    let r = system("enalyze-json");
    let (_, out, _) = on(&r, &["enalyze", "--json", "analyze", "use"]);
    let first = out.lines().next().unwrap();
    assert!(
        first.starts_with(r#"{"flag":"a","state":"enabled","default":true,"count":2"#),
        "{out}"
    );
    let (_, out, _) = on(&r, &["enalyze", "--json", "rebuild", "use", "-p"]);
    assert_eq!(out, "{\"package\":\"app-a/one\",\"use\":[\"-b\",\"c\"]}\n");
    let (_, out, _) = on(&r, &["enalyze", "--json", "analyze", "keywords"]);
    assert!(
        out.lines().count() == 2 && out.contains(r#""state":"testing""#),
        "{out}"
    );
}

#[test]
fn writing_and_unfinished_parts_are_refused() {
    let r = system("enalyze-refuse");
    let home = r.join("home");
    fs::create_dir_all(&home).unwrap();
    for args in [
        &["enalyze", "rebuild", "use"][..],
        &["enalyze", "rebuild", "keywords", "-v"],
    ] {
        let (rc, out, err) = on(&r, args);
        assert_eq!((rc, out.as_str()), (2, ""), "{args:?}");
        assert!(err.contains("writes files: not implemented yet"), "{err}");
    }
    for (args, word) in [
        (&["enalyze", "analyze", "pkguse"][..], "pkguse"),
        (&["enalyze", "analyze", "unmask"], "unmask"),
        (&["enalyze", "rebuild", "unmask", "-p"], "unmask"),
        (&["enalyze", "analyze", "use", "-p"], "prefix"),
    ] {
        let (rc, _, err) = on(&r, args);
        assert_eq!(rc, 2, "{args:?}");
        assert!(
            err.contains(word) && err.contains("not implemented yet"),
            "{err}"
        );
    }
    let (rc, _, err) = on(&r, &["enalyze", "analyze", "use", "--bogus"]);
    assert_eq!((rc, err.contains("--bogus")), (2, true));
    let (rc, _, err) = on(&r, &["enalyze", "nothing"]);
    assert_eq!((rc, err.contains("unknown module")), (2, true));
    let (rc, _, _) = on(&r, &["enalyze", "analyze"]);
    assert_eq!(rc, 2);
    let (rc, _, err) = on(&r, &["enalyze", "analyze", "packages", "-W", "wide"]);
    assert_eq!((rc, err.contains("-W")), (2, true));
    let (rc, out, _) = on(&r, &["enalyze", "-V"]);
    assert!(rc == 0 && out.starts_with("enalyze"), "{out}");
    let (rc, out, _) = on(&r, &["enalyze", "--help"]);
    assert!(rc == 0 && out.contains("rebuild"), "{out}");
}
