//! `quse` over a hand-written repository and VDB: tree search, `-a`, `-L`,
//! `-D` and `-F`.

mod support;

use std::fs;
use std::path::PathBuf;

use support::{ebuild, entry, on, repo, scratch};

/// The world the tests below run in: a repository with four ebuilds, three
/// `use.desc` lines in non-alphabetical file order, three `use.local.desc`
/// lines, one `profiles/desc` file, and four installed packages (one of
/// which has no `IUSE` file at all).
fn world(name: &str) -> PathBuf {
    let root = scratch(name);
    let loc = repo(&root, "gentoo");
    fs::write(
        loc.join("profiles/use.desc"),
        "ssl - Secure sockets\nnls - Native language support\nacl - Access control lists\n",
    )
    .unwrap();
    fs::write(
        loc.join("profiles/use.local.desc"),
        "sys-apps/sed:static - Static link note\n\
         sys-apps/sed:nls - Sed native language\n\
         app-text/flpsed:nls - Flpsed native language\n\
         dev-libs/ghost:nls - Ghost flag\n\
         # a comment\n\
         a line without a colon\n",
    )
    .unwrap();
    fs::create_dir_all(loc.join("profiles/desc")).unwrap();
    fs::write(
        loc.join("profiles/desc/cpu_flags_x86.desc"),
        "sse2 - Use the SSE2 instruction set\n",
    )
    .unwrap();
    let meta = |iuse: &'static str, license: &'static str| {
        [
            ("IUSE", iuse),
            ("LICENSE", license),
            ("SLOT", "0"),
            ("EAPI", "8"),
        ]
    };
    ebuild(
        &loc,
        "sys-apps",
        "sed-4.10-r1",
        &meta("+nls acl -static", "GPL-3+"),
    );
    ebuild(&loc, "sys-apps", "sed-4.9", &meta("nls static", "GPL-3+"));
    ebuild(&loc, "app-text", "flpsed-0.7.3", &meta("nls", "GPL-2"));
    ebuild(&loc, "app-misc", "nodesc-1", &meta("mystery", "GPL-2+"));
    entry(
        &root,
        "sys-apps",
        "sed-4.10-r1",
        "0",
        "",
        &[
            ("IUSE", "+nls acl -static"),
            ("USE", "nls acl"),
            ("LICENSE", "GPL-3+"),
        ],
    );
    entry(
        &root,
        "app-text",
        "flpsed-0.7.3",
        "0",
        "",
        &[("IUSE", "nls"), ("USE", ""), ("LICENSE", "GPL-2")],
    );
    entry(
        &root,
        "app-misc",
        "nodesc-1",
        "0",
        "",
        &[
            ("IUSE", "mystery"),
            ("USE", "mystery"),
            ("LICENSE", "GPL-2+"),
        ],
    );
    // Installed but with no `IUSE` file: skipped by every mode that reads
    // `IUSE`, matched by `-L` through its `LICENSE` file.
    let d = root.join("var/db/pkg/dev-libs/nometa-2");
    fs::create_dir_all(&d).unwrap();
    for (f, v) in [
        ("SLOT", "0"),
        ("repository", "gentoo"),
        ("EAPI", "8"),
        ("CONTENTS", ""),
        ("LICENSE", "MIT"),
    ] {
        fs::write(d.join(f), format!("{v}\n")).unwrap();
    }
    root
}

/// `quse nls` lists one row per matching ebuild version, newest first, with
/// no collapsing of the two `sys-apps/sed` versions (newest first).
///
/// Portage-utils 0.97.1 `quse nls`: `app-accessibility/brltty` prints four
/// identical rows, one per version (host probe).
#[test]
fn tree_search_lists_every_matching_ebuild_version() {
    let root = world("quse-tree");
    let (rc, out, _) = on(&root, &["quse", "nls"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "app-text/flpsed: nls\nsys-apps/sed: +nls acl -static\nsys-apps/sed: nls static\n"
    );
}

/// Without `-e` the flag is a substring of an `IUSE` word, with `-e` it must
/// equal the word without its `+`/`-` marker; nothing matching is exit 1.
///
/// Portage-utils 0.97.1 `quse stat` matches `static`, `quse -e stat` is
/// exit 1 (host probe).
#[test]
fn exact_and_substring_matching() {
    let root = world("quse-match");
    let (rc, out, _) = on(&root, &["quse", "-e", "acl"]);
    assert_eq!((rc, out.as_str()), (0, "sys-apps/sed: +nls acl -static\n"));
    let (rc, out, _) = on(&root, &["quse", "stat"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "sys-apps/sed: +nls acl -static\nsys-apps/sed: nls static\n"
        )
    );
    // `-static` strips its marker before the comparison, so both match.
    let (rc, out, _) = on(&root, &["quse", "-e", "static"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "sys-apps/sed: +nls acl -static\nsys-apps/sed: nls static\n"
        )
    );
    let (rc, out, _) = on(&root, &["quse", "-e", "stat"]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

/// `-v` shows `category/name-version`, `-R` appends `::repo`.
///
/// Portage-utils 0.97.1 `quse -v nls`, `quse -R nls` (host probe).
#[test]
fn verbose_and_repo_qualify_the_name() {
    let root = world("quse-vr");
    let (rc, out, _) = on(&root, &["quse", "-v", "-p", "app-text/flpsed", "nls"]);
    assert_eq!((rc, out.as_str()), (0, "app-text/flpsed-0.7.3: nls\n"));
    let (rc, out, _) = on(&root, &["quse", "-R", "-p", "app-text/flpsed", "nls"]);
    assert_eq!((rc, out.as_str()), (0, "app-text/flpsed::gentoo: nls\n"));
    let (rc, out, _) = on(&root, &["quse", "-vR", "-p", "app-text/flpsed", "nls"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "app-text/flpsed-0.7.3::gentoo: nls\n")
    );
}

/// `-p` is an atom: a bare name or glob matches, a bare category matches
/// nothing.
///
/// Portage-utils 0.97.1 `quse -I -p sed -e nls` matches,
/// `quse -I -p sys-apps nls` is exit 1 with no output (host probe).
#[test]
fn package_restricts_by_atom_not_category() {
    let root = world("quse-p");
    let (rc, out, _) = on(&root, &["quse", "-p", "sed", "nls"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "sys-apps/sed: +nls acl -static\nsys-apps/sed: nls static\n"
        )
    );
    let (rc, out, _) = on(&root, &["quse", "-p", "sys-apps", "nls"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    let (rc, out, _) = on(&root, &["quse", "-p", "sys-apps/sed-4.9", "nls"]);
    assert_eq!((rc, out.as_str()), (0, "sys-apps/sed: nls static\n"));
    let (rc, out, _) = on(&root, &["quse", "-p", "sys-apps/*", "nls"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "sys-apps/sed: +nls acl -static\nsys-apps/sed: nls static\n"
        )
    );
}

/// `-a` lists every ebuild with its `IUSE`, ignoring the query; `-a -I`
/// lists every installed package but skips the one with no `IUSE` file.
///
/// Portage-utils 0.97.1 `quse -a`, `quse -a -I` (host probe: installed
/// entries print `cat/pn: ` with an empty flag list).
#[test]
fn all_lists_every_ebuild() {
    let root = world("quse-a");
    let (rc, out, _) = on(&root, &["quse", "-a"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "app-misc/nodesc: mystery\n\
             app-text/flpsed: nls\n\
             sys-apps/sed: +nls acl -static\n\
             sys-apps/sed: nls static\n"
        )
    );
    // The query is ignored when everything is listed.
    let (rc, out, _) = on(&root, &["quse", "-a", "nls"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("app-misc/nodesc: mystery\n"));
    let (rc, out, _) = on(&root, &["quse", "-a", "-I"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "app-misc/nodesc: mystery\napp-text/flpsed: nls\nsys-apps/sed: +nls acl -static\n"
        )
    );
    assert!(!out.contains("nometa"), "{out}");
    let (rc, out, _) = on(&root, &["quse", "-a", "-v", "-p", "flpsed"]);
    assert_eq!((rc, out.as_str()), (0, "app-text/flpsed-0.7.3: nls\n"));
}

/// `-L` matches against `LICENSE` instead of `IUSE`; `-e` compares whole
/// whitespace-separated tokens.
///
/// Portage-utils 0.97.1 `quse -L -I GPL-2` matches `LGPL-2.1+` too
/// (substring), `quse -I -L -e GPL-2` does not (host probe).
#[test]
fn license_searches_the_license_field() {
    let root = world("quse-L");
    let (rc, out, _) = on(&root, &["quse", "-L", "-I", "GPL-2"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "app-misc/nodesc: GPL-2+\napp-text/flpsed: GPL-2\n")
    );
    let (rc, out, _) = on(&root, &["quse", "-L", "-I", "-e", "GPL-2"]);
    assert_eq!((rc, out.as_str()), (0, "app-text/flpsed: GPL-2\n"));
    // The entry without `IUSE` still matches through its `LICENSE` file.
    let (rc, out, _) = on(&root, &["quse", "-L", "-I", "-e", "MIT"]);
    assert_eq!((rc, out.as_str()), (0, "dev-libs/nometa: MIT\n"));
    let (rc, out, _) = on(&root, &["quse", "-L", "GPL-3+"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "sys-apps/sed: GPL-3+\nsys-apps/sed: GPL-3+\n")
    );
    let (rc, out, _) = on(&root, &["quse", "-a", "-L", "-p", "flpsed"]);
    assert_eq!((rc, out.as_str()), (0, "app-text/flpsed: GPL-2\n"));
}

/// `-F` replaces the package name with the format string: `%[X]` prints the
/// part (prefixes match, `CATEGORY` carries the slash only before another
/// placeholder, `REPO`/`SLOT` carry their separators only when adjacent to
/// one), unknown fields print `<BAD:X>`, a lone `%` is dropped.
///
/// Portage-utils 0.97.1 `quse -I -e -F '...'` (host probe; `libq/atom.c`
/// `atom_format_r` for the `connected` separator rule).
#[test]
fn format_replaces_the_name() {
    let root = world("quse-F");
    let (rc, out, _) = on(
        &root,
        &["quse", "-I", "-e", "-F", "%[CATEGORY]/%[PN]", "nls"],
    );
    assert_eq!(
        (rc, out.as_str()),
        (0, "app-text/flpsed: nls\nsys-apps/sed: +nls acl -static\n")
    );
    // Adjacent placeholders connect: `%[REPO]` renders `::gentoo` here.
    let (rc, out, _) = on(&root, &["quse", "-I", "-e", "-F", "%[PN]%[REPO]", "nls"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "flpsed::gentoo: nls\nsed::gentoo: +nls acl -static\n")
    );
    // After literal text there is no separator to add.
    let (rc, out, _) = on(&root, &["quse", "-I", "-e", "-F", "a%[PN]", "nls"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "aflpsed: nls\nased: +nls acl -static\n")
    );
    let (rc, out, _) = on(
        &root,
        &[
            "quse",
            "-I",
            "-e",
            "-F",
            "%[CATEGORY]/%[PF]::%[REPO]",
            "-p",
            "sed",
            "nls",
        ],
    );
    assert_eq!(
        (rc, out.as_str()),
        (0, "sys-apps/sed-4.10-r1::gentoo: +nls acl -static\n")
    );
    let (rc, out, _) = on(
        &root,
        &["quse", "-I", "-e", "-F", "%[BOGUS]", "-p", "flpsed", "nls"],
    );
    assert_eq!((rc, out.as_str()), (0, "<BAD:BOGUS>: nls\n"));
    // Prefixes match (`CAT` is `CATEGORY`); a lone `%` is dropped.
    let (rc, out, _) = on(
        &root,
        &[
            "quse",
            "-I",
            "-e",
            "-F",
            "%[CAT]/%[P]",
            "-p",
            "flpsed",
            "nls",
        ],
    );
    assert_eq!((rc, out.as_str()), (0, "app-text/flpsed-0.7.3: nls\n"));
    let (rc, out, _) = on(
        &root,
        &["quse", "-I", "-e", "-F", "a%b", "-p", "flpsed", "nls"],
    );
    assert_eq!((rc, out.as_str()), (0, "ab: nls\n"));
    // The tree path formats ebuild atoms the same way.
    let (rc, out, _) = on(&root, &["quse", "-F", "X", "-e", "-p", "flpsed", "nls"]);
    assert_eq!((rc, out.as_str()), (0, "X: nls\n"));
}

/// `-q` prints only the names.
///
/// Portage-utils 0.97.1 `quse -q -I -e nls` (host probe).
#[test]
fn quiet_prints_names_only() {
    let root = world("quse-q");
    let (rc, out, _) = on(&root, &["quse", "-q", "-I", "-e", "nls"]);
    assert_eq!((rc, out.as_str()), (0, "app-text/flpsed\nsys-apps/sed\n"));
    let (rc, out, _) = on(&root, &["quse", "-q", "-e", "nls"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "app-text/flpsed\nsys-apps/sed\nsys-apps/sed\n")
    );
    let (rc, out, _) = on(&root, &["quse", "-q", "-I", "-e", "-F", "X", "nls"]);
    assert_eq!((rc, out.as_str()), (0, "X\nX\n"));
}

/// `-D` without `-p` describes the flag: the global description first, then
/// the package-local ones in `use.local.desc` file order, whether or not the
/// package exists in the tree.
///
/// Portage-utils 0.97.1 `quse -D nls` (host probe).
#[test]
fn describe_flag_searches_the_profiles() {
    let root = world("quse-D");
    let (rc, out, _) = on(&root, &["quse", "-D", "nls"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "global[nls] Native language support\n\
             sys-apps/sed[nls] Sed native language\n\
             app-text/flpsed[nls] Flpsed native language\n\
             dev-libs/ghost[nls] Ghost flag\n"
        )
    );
    // `-I` changes nothing here; `-a` is ignored too.
    let (rc, out, _) = on(&root, &["quse", "-D", "-I", "nls"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("global[nls] Native language support\n"));
    let (rc, out, _) = on(&root, &["quse", "-D", "-a", "nls"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("global[nls] Native language support\n"));
    // Matches come in file order, not sorted order.
    let (rc, out, _) = on(&root, &["quse", "-D", "l"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "global[ssl] Secure sockets\n\
             global[nls] Native language support\n\
             global[acl] Access control lists\n\
             sys-apps/sed[nls] Sed native language\n\
             app-text/flpsed[nls] Flpsed native language\n\
             dev-libs/ghost[nls] Ghost flag\n"
        )
    );
    let (rc, out, _) = on(&root, &["quse", "-D", "-e", "nls"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("global[nls] Native language support\n"));
    let (rc, out, _) = on(&root, &["quse", "-D", "-e", "nl"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    let (rc, out, _) = on(&root, &["quse", "-D", "nosuchflag"]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

/// `-D` also reads `profiles/desc`: the scope is the upper-cased file stem,
/// and a full `stem_flag` query matches exactly.
///
/// Portage-utils 0.97.1 `quse -D sse2` prints
/// `CPU_FLAGS_X86[sse2] Use the SSE2 instruction set` (host probe).
#[test]
fn describe_flag_reads_desc_directories() {
    let root = world("quse-Dd");
    let (rc, out, _) = on(&root, &["quse", "-D", "sse2"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "CPU_FLAGS_X86[sse2] Use the SSE2 instruction set\n")
    );
    let (rc, out, _) = on(&root, &["quse", "-D", "cpu_flags_x86_sse2"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "CPU_FLAGS_X86[sse2] Use the SSE2 instruction set\n")
    );
}

/// With `-R` or `-F` the global line carries the repository name; local lines
/// show the format instead of `category/name`.
///
/// Portage-utils 0.97.1 `quse -D -R nls` prints `globalgentoo[nls] ...`
/// (host probe; the original concatenates without a separator).
#[test]
fn describe_flag_repo_and_format() {
    let root = world("quse-DR");
    let (rc, out, _) = on(&root, &["quse", "-D", "-R", "nls"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "globalgentoo[nls] Native language support\n\
             sys-apps/sed[nls] Sed native language\n\
             app-text/flpsed[nls] Flpsed native language\n\
             dev-libs/ghost[nls] Ghost flag\n"
        )
    );
    let (rc, out, _) = on(&root, &["quse", "-D", "-F", "ZZZ", "nls"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "globalgentoo[nls] Native language support\n\
             ZZZ[nls] Sed native language\n\
             ZZZ[nls] Flpsed native language\n\
             ZZZ[nls] Ghost flag\n"
        )
    );
}

/// `-D -p` lists every `IUSE` flag of the package with its description:
/// `use.local.desc` first, then `use.desc`, then `profiles/desc`, else
/// `<no description found>`. The marker is the flag's own `+`/`-`.
///
/// Portage-utils 0.97.1 `quse -D -p sys-apps/sed` (host probe).
#[test]
fn describe_package_lists_flags_with_sources() {
    let root = world("quse-Dp");
    let (rc, out, _) = on(&root, &["quse", "-D", "-p", "app-text/flpsed"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "app-text/flpsed\n  nls   Flpsed native language\n")
    );
    // Two versions installed... two blocks in tree order, IUSE order kept.
    let (rc, out, _) = on(&root, &["quse", "-D", "-p", "sys-apps/sed"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "sys-apps/sed\n\
             \x20+nls      Sed native language\n\
             \x20 acl      Access control lists\n\
             \x20-static   Static link note\n\
             sys-apps/sed\n\
             \x20 nls      Sed native language\n\
             \x20 static   Static link note\n"
        )
    );
    // A flag the package query does not have filters the package out.
    let (rc, out, _) = on(&root, &["quse", "-D", "-p", "sys-apps/sed", "nosuchflag"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    // A flag it has keeps every flag listed.
    let (rc, _, _) = on(&root, &["quse", "-D", "-p", "sys-apps/sed-4.9", "nls"]);
    assert_eq!(rc, 0);
    let (rc, out, _) = on(&root, &["quse", "-D", "-p", "dev-libs/nosuch"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    let (rc, out, _) = on(&root, &["quse", "-D", "-R", "-p", "app-text/flpsed"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "app-text/flpsed::gentoo\n  nls   Flpsed native language\n"
        )
    );
    let (rc, out, _) = on(&root, &["quse", "-D", "-v", "-p", "app-text/flpsed"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "app-text/flpsed-0.7.3\n  nls   Flpsed native language\n")
    );
    let (rc, out, _) = on(&root, &["quse", "-D", "-F", "ZZZ", "-p", "app-text/flpsed"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "ZZZ\n  nls   Flpsed native language\n")
    );
    let (rc, out, _) = on(&root, &["quse", "-D", "-p", "sys-apps/*"]);
    assert_eq!(rc, 0);
    assert_eq!(out.matches("sys-apps/sed\n").count(), 2);
}

/// `-D -I -p` adds the installed state: an enabled flag gets `*`, and the
/// package must be installed.
///
/// Portage-utils 0.97.1 `quse -D -I -p sys-apps/sed` (host probe: `acl*`).
#[test]
fn describe_package_installed_marks_enabled_flags() {
    let root = world("quse-DIp");
    let (rc, out, _) = on(&root, &["quse", "-D", "-I", "-p", "sys-apps/sed"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "sys-apps/sed\n\
             \x20+nls*     Sed native language\n\
             \x20 acl*     Access control lists\n\
             \x20-static   Static link note\n"
        )
    );
    // A flag with no description anywhere says so.
    let (rc, out, _) = on(&root, &["quse", "-D", "-I", "-p", "app-misc/nodesc"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "app-misc/nodesc\n  mystery*  <no description found>\n")
    );
    // Not installed: exit 1.
    let (rc, out, _) = on(&root, &["quse", "-D", "-I", "-p", "dev-libs/ghost"]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

/// `-D -L -p` ignores `-D` and prints the package's licenses.
///
/// Portage-utils 0.97.1 `quse -D -L -p sys-apps/sed` prints
/// `sys-apps/sed: GPL-3+` (host probe).
#[test]
fn describe_license_with_package_lists_the_field() {
    let root = world("quse-DLp");
    let (rc, out, _) = on(&root, &["quse", "-D", "-L", "-p", "app-text/flpsed"]);
    assert_eq!((rc, out.as_str()), (0, "app-text/flpsed: GPL-2\n"));
    let (rc, out, _) = on(&root, &["quse", "-D", "-L", "-p", "sys-apps/sed"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "sys-apps/sed: GPL-3+\nsys-apps/sed: GPL-3+\n")
    );
    // `-D -L` without `-p` describes USE flags, so a license matches nothing.
    let (rc, out, _) = on(&root, &["quse", "-D", "-L", "GPL-2"]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

/// No flag means the usage, on stderr with exit 1; `-p` alone lists the
/// whole package.
///
/// Portage-utils 0.97.1 `quse -D` prints the usage to stderr, exit 1;
/// `quse -p sys-apps/sed` lists the package (host probe).
#[test]
fn no_flag_is_usage_error() {
    let root = world("quse-nousage");
    let (rc, out, err) = on(&root, &["quse", "-D"]);
    assert_eq!(rc, 1);
    assert_eq!(out, "");
    assert!(err.contains("usage: quse"), "{err}");
    let (rc, _, err) = on(&root, &["quse"]);
    assert_eq!(rc, 1);
    assert!(err.contains("usage: quse"), "{err}");
    let (rc, out, _) = on(&root, &["quse", "-p", "app-text/flpsed"]);
    assert_eq!((rc, out.as_str()), (0, "app-text/flpsed: nls\n"));
}

/// `--json` prints one object per row: the search rows keep the installed
/// shape, the describe rows name their scope.
///
/// sestante's own output mode (not the original's): one JSON object per
/// line, headers stay text-free.
#[test]
fn json_prints_one_object_per_row() {
    let root = world("quse-json");
    let (rc, out, _) = on(
        &root,
        &["quse", "--json", "-I", "-e", "-p", "app-text/flpsed", "nls"],
    );
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "{\"cpv\":\"app-text/flpsed-0.7.3\",\"repo\":\"gentoo\",\"iuse\":[\"nls\"]}\n"
    );
    let (rc, out, _) = on(&root, &["quse", "--json", "-D", "sse2"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "{\"scope\":\"local\",\"package\":\"CPU_FLAGS_X86\",\"flag\":\"sse2\",\
         \"description\":\"Use the SSE2 instruction set\"}\n"
    );
    let (rc, out, _) = on(&root, &["quse", "--json", "-D", "-p", "app-text/flpsed"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "{\"package\":\"app-text/flpsed\",\"flag\":\"nls\",\"marker\":\" \",\"enabled\":null,\
         \"description\":\"Flpsed native language\"}\n"
    );
}

/// The installed search from the old suite still holds: exact, `-p`, `-v`,
/// `-R` and substring matching over the VDB.
#[test]
fn installed_search_still_matches() {
    let root = world("quse-I");
    let (rc, out, _) = on(&root, &["quse", "-I", "-e", "mystery"]);
    assert_eq!((rc, out.as_str()), (0, "app-misc/nodesc: mystery\n"));
    let (rc, out, _) = on(&root, &["quse", "-I", "-e", "-vR", "static"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "sys-apps/sed-4.10-r1::gentoo: +nls acl -static\n")
    );
    let (rc, _, _) = on(&root, &["quse", "-I", "-e", "stat"]);
    assert_eq!(rc, 1);
}
