//! `equery which`, `meta`, `depgraph` and the tree side of `list`, over a
//! hand-written repository, an overlay and a one-line profile.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use support::{ebuild, entry, on, repo, scratch};

/// A root with a profile for amd64 and the main repository `gentoo`.
fn world(name: &str) -> (PathBuf, PathBuf) {
    let r = scratch(name);
    let prof = r.join("etc/portage/make.profile");
    fs::create_dir_all(&prof).unwrap();
    fs::write(
        prof.join("make.defaults"),
        "ARCH=\"amd64\"\nACCEPT_KEYWORDS=\"${ARCH}\"\n",
    )
    .unwrap();
    let g = repo(&r, "gentoo");
    (r, g)
}

fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

#[test]
fn which_picks_the_best_visible_ebuild() {
    let (r, g) = world("eqt-which");
    ebuild(
        &g,
        "app-misc",
        "foo-1",
        &[("KEYWORDS", "amd64"), ("SLOT", "0")],
    );
    ebuild(
        &g,
        "app-misc",
        "foo-2",
        &[("KEYWORDS", "~amd64"), ("SLOT", "0")],
    );
    ebuild(&g, "app-misc", "foo-3", &[("KEYWORDS", ""), ("SLOT", "0")]);
    let path = |v: &str| format!("{}/app-misc/foo/foo-{v}.ebuild\n", g.display());
    let (rc, out, _) = on(&r, &["equery", "which", "foo"]);
    assert_eq!((rc, out), (0, path("1")));
    // The unstable keyword is accepted by the user.
    write(
        &r.join("etc/portage/package.accept_keywords/x"),
        "app-misc/foo ~amd64\n",
    );
    let (_, out, _) = on(&r, &["equery", "which", "app-misc/foo"]);
    assert_eq!(out, path("2"));
    // A mask hides it again; -m ignores the visibility.
    write(&r.join("etc/portage/package.mask"), "=app-misc/foo-2\n");
    let (_, out, _) = on(&r, &["equery", "which", "foo"]);
    assert_eq!(out, path("1"));
    let (_, out, _) = on(&r, &["equery", "which", "-m", "foo"]);
    assert_eq!(out, path("3"));
    let (rc, out, err) = on(&r, &["equery", "which", "nosuch"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    assert!(err.contains("No packages matching 'nosuch'"));
    let (_, out, _) = on(&r, &["equery", "which", "<app-misc/foo-2"]);
    assert_eq!(out, path("1"));
}

#[test]
fn meta_shows_maintainers_keywords_and_flags() {
    let (r, g) = world("eqt-meta");
    ebuild(
        &g,
        "app-misc",
        "foo-1",
        &[
            ("KEYWORDS", "amd64 ~arm -sparc"),
            ("SLOT", "0"),
            ("LICENSE", "MIT"),
            ("DESCRIPTION", "short"),
        ],
    );
    ebuild(
        &g,
        "app-misc",
        "foo-2",
        &[
            ("KEYWORDS", "amd64 ~arm"),
            ("SLOT", "0"),
            ("LICENSE", "MIT"),
            ("HOMEPAGE", "https://x.example"),
        ],
    );
    write(
        &g.join("app-misc/foo/metadata.xml"),
        "<pkgmetadata>\n<maintainer type=\"person\"><email>a@b.c</email><name>Ann</name></maintainer>\n\
         <longdescription>\n  Long text\n  here.\n</longdescription>\n\
         <use><flag name=\"x\">Does x</flag></use>\n\
         <upstream><remote-id type=\"github\">o/r</remote-id></upstream>\n</pkgmetadata>\n",
    );
    let (rc, out, _) = on(&r, &["equery", "-N", "meta", "foo"]);
    assert_eq!(rc, 0);
    let dir = g.join("app-misc/foo");
    let want = format!(
        " * app-misc/foo [gentoo]\nMaintainer:  a@b.c (Ann)\nUpstream:    Remote-ID:   o/r (github)\n\
         Homepage:    https://x.example\n\
         Location:    {}\nKeywords:    1:0: -sparc\nKeywords:    2:0: amd64 ~arm\nLicense:     MIT\n",
        dir.display()
    );
    assert_eq!(out, want);
    let (_, out, _) = on(&r, &["equery", "-N", "meta", "-m", "-l", "-u", "-d", "foo"]);
    assert_eq!(
        out,
        " * app-misc/foo [gentoo]\na@b.c (Ann)\nLong text here.\nx\nDoes x\n\nMIT\n"
    );
    let (rc, _, err) = on(&r, &["equery", "meta", "nosuch"]);
    assert_eq!(rc, 1);
    assert!(err.contains("No packages matching"));
}

#[test]
fn meta_stablereq_lists_ccs_for_unstable_keywords() {
    // Behaviour source: gentoolkit 0.8.2, equery/meta.py:98-116 (stablereq:
    // each unstable ~arch keyword maps through STABLEREQ_arches to a cc
    // address) and :296-299 (the "fullversion:slot: ccs" line).
    let (r, g) = world("eqt-stablereq");
    ebuild(
        &g,
        "app-misc",
        "foo-1",
        &[("KEYWORDS", "~amd64 ~x86"), ("SLOT", "0")],
    );
    ebuild(
        &g,
        "app-misc",
        "foo-2",
        &[("KEYWORDS", "~arm amd64"), ("SLOT", "0")],
    );
    write(&g.join("app-misc/foo/metadata.xml"), "<pkgmetadata/>\n");
    let (rc, out, _) = on(&r, &["equery", "-N", "meta", "-S", "foo"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        " * app-misc/foo [gentoo]\n1:0: amd64@gentoo.org,x86@gentoo.org\n2:0: arm@gentoo.org\n"
    );
}

#[test]
fn depgraph_walks_the_tree_depth_first() {
    let (r, g) = world("eqt-depgraph");
    let m = |kw: &'static str, rd: &'static str| -> Vec<(&'static str, &'static str)> {
        vec![("KEYWORDS", kw), ("SLOT", "0"), ("RDEPEND", rd)]
    };
    ebuild(
        &g,
        "app-misc",
        "top-1",
        &m(
            "amd64",
            ">=app-misc/mid-1:=[x,y(+)] !app-misc/old app-misc/gone",
        ),
    );
    ebuild(&g, "app-misc", "mid-1", &m("amd64", "app-misc/leaf"));
    ebuild(&g, "app-misc", "mid-2", &m("~amd64", ""));
    ebuild(&g, "app-misc", "leaf-1", &m("amd64", ""));
    let (rc, out, _) = on(&r, &["equery", "-N", "depgraph", "top"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        " * Searching for top ...\n\n * dependency graph for app-misc/top-1\n `--  app-misc/top-1  amd64 \n\
         \x20  `--  app-misc/mid-1  (>=app-misc/mid-1) amd64  [x y(+)]\n\
         [ app-misc/top-1 stats: packages (2), max depth (1) ]\n"
    );
    let (_, out, _) = on(
        &r,
        &["equery", "-N", "depgraph", "--depth=2", "-A", "-U", "top"],
    );
    assert!(out.contains("    `--  app-misc/leaf-1  amd64 \n"), "{out}");
    assert!(out.ends_with("packages (3), max depth (2) ]\n"), "{out}");
    let (_, out, _) = on(
        &r,
        &[
            "equery",
            "-N",
            "depgraph",
            "-l",
            "--depth=0",
            "-M",
            "-A",
            "-U",
            "top",
        ],
    );
    assert!(
        out.contains(
            " [  0]  app-misc/top-1   \n [  1]  app-misc/mid-1   \n [  2]  app-misc/leaf-1   \n"
        ),
        "{out}"
    );
    let (_, out, _) = on(&r, &["equery", "-q", "depgraph", "top"]);
    assert_eq!(
        out,
        "\napp-misc/top-1:\n [  0]  app-misc/top-1   \n [  1]  app-misc/mid-1   \n"
    );
    let (rc, _, err) = on(&r, &["equery", "depgraph", "--depth=x", "top"]);
    assert_eq!(rc, 2);
    assert!(err.contains("--depth"));
}

#[test]
fn depgraph_labels_masked_dependencies() {
    let (r, g) = world("eqt-depgraph-mask");
    ebuild(
        &g,
        "app-misc",
        "top-1",
        &[
            ("KEYWORDS", "amd64"),
            ("SLOT", "0"),
            ("RDEPEND", "app-misc/hid app-misc/unst"),
        ],
    );
    ebuild(
        &g,
        "app-misc",
        "hid-1",
        &[("KEYWORDS", "amd64"), ("SLOT", "0")],
    );
    ebuild(
        &g,
        "app-misc",
        "unst-1",
        &[("KEYWORDS", "~amd64"), ("SLOT", "0")],
    );
    write(&g.join("profiles/package.mask"), "# why\napp-misc/hid\n");
    let (_, out, _) = on(&r, &["equery", "-N", "depgraph", "-U", "top"]);
    assert!(
        out.contains("app-misc/hid-1  (app-misc/hid) M[package.mask] \n"),
        "{out}"
    );
    assert!(
        out.contains("app-misc/unst-1  (app-misc/unst) M[~amd64 keyword] \n"),
        "{out}"
    );
}

#[test]
fn list_reads_the_tree_with_p_o_i_and_m() {
    let (r, g) = world("eqt-list");
    let o = repo(&r, "ovl");
    ebuild(
        &g,
        "app-misc",
        "foo-1",
        &[("KEYWORDS", "amd64"), ("SLOT", "0")],
    );
    ebuild(
        &g,
        "app-misc",
        "foo-2",
        &[("KEYWORDS", "~amd64"), ("SLOT", "0")],
    );
    ebuild(
        &g,
        "app-misc",
        "foo-3",
        &[("KEYWORDS", "amd64"), ("SLOT", "0")],
    );
    ebuild(
        &o,
        "app-misc",
        "foo-4",
        &[("KEYWORDS", "amd64"), ("SLOT", "0")],
    );
    write(
        &g.join("profiles/package.mask"),
        "# Too new\n# for now\n=app-misc/foo-3\n",
    );
    entry(&r, "app-misc", "foo-1", "0", "", &[]);
    entry(&r, "app-misc", "gone-1", "0", "", &[]);
    let (rc, out, _) = on(&r, &["equery", "-N", "list", "-p", "foo"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        " * Searching for foo ...\n[IP-] [  ] app-misc/foo-1:0\n[-P-] [ ~] app-misc/foo-2:0\n[-P-] [M ] app-misc/foo-3:0\n"
    );
    let (_, out, _) = on(&r, &["equery", "-q", "list", "-o", "foo"]);
    assert_eq!(out, "app-misc/foo-1\napp-misc/foo-4\n");
    let (_, out, _) = on(&r, &["equery", "-N", "list", "-p", "-o", "-I", "foo"]);
    assert_eq!(
        out,
        " * Searching for foo ...\n[-P-] [ ~] app-misc/foo-2:0\n[-P-] [M ] app-misc/foo-3:0\n[--O] [  ] app-misc/foo-4:0\n"
    );
    let (_, out, _) = on(
        &r,
        &["equery", "-N", "list", "-p", "-m", "-I", "=app-misc/foo-3"],
    );
    assert_eq!(
        out,
        format!(
            " * Searching for =app-misc/foo-3 ...\n[-P-] [M ] app-misc/foo-3:0\n * Masked by 'package.mask'\n * {}:\n * Too new\n * for now\n",
            g.join("profiles/package.mask").display()
        )
    );
    // An installed package with no ebuild is flagged.
    let (_, out, _) = on(&r, &["equery", "-N", "list", "-p", "gone"]);
    assert_eq!(
        out,
        " * Searching for gone ...\n[I--] [??] app-misc/gone-1:0\n"
    );
    let (_, out, _) = on(
        &r,
        &[
            "equery",
            "-N",
            "list",
            "-p",
            "-F",
            "$cpv|$location|$mask|$keywords|$repo",
            "=app-misc/foo-1",
        ],
    );
    assert_eq!(
        out,
        " * Searching for =app-misc/foo-1 ...\napp-misc/foo-1|IP-|  |amd64|gentoo\n"
    );
    let (rc, _, err) = on(&r, &["equery", "list", "-I", "foo"]);
    assert_eq!(rc, 2);
    assert!(err.contains("nothing to do"));
    let (rc, _, err) = on(&r, &["equery", "-N", "list", "-p", "-I", "nosuch"]);
    assert_eq!(rc, 1);
    assert!(err.contains("No packages matching 'nosuch'"));
}
