//! `qgrep` over a hand-written repository and its eclasses.
//!
//! Labels, line sets and the `-c`/`-l`/`-L`/`-N`/`-R`/`-vv` shapes are
//! grounded in the host's `qgrep` 0.97.1 (portage-utils) run against the same
//! tree (2026-12-01). Where our order differs from it, the docstring on the
//! test says so and why.
#![allow(clippy::too_many_arguments)]

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use support::{on, repo, scratch};

/// `category/pn` with an ebuild body and its md5-cache entry.
fn pkg(loc: &Path, cat: &str, pn: &str, pv: &str, slot: &str, body: &str) {
    let dir = loc.join(cat).join(pn);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{pn}-{pv}.ebuild")), body).unwrap();
    let cache = loc.join("metadata/md5-cache").join(cat);
    fs::create_dir_all(&cache).unwrap();
    fs::write(
        cache.join(format!("{pn}-{pv}")),
        format!("EAPI=8\nSLOT={slot}\n"),
    )
    .unwrap();
}

fn eclass(loc: &Path, name: &str, body: &str) {
    let dir = loc.join("eclass");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(format!("{name}.eclass")), body).unwrap();
}

/// `app-text/lesspipe-2.0`, `sys-apps/sed-4.9` and `sys-apps/sed-4.9-r1`.
fn tree(name: &str) -> (PathBuf, PathBuf) {
    let r = scratch(name);
    let loc = repo(&r, "gentoo");
    pkg(
        &loc,
        "app-text",
        "lesspipe",
        "2.0",
        "0",
        "EAPI=7\ninherit bar\n",
    );
    pkg(
        &loc,
        "sys-apps",
        "sed",
        "4.9",
        "0",
        "EAPI=8\n# comment inherit\ninherit flag-o-matic\nDESCRIPTION=\"Stream editor\"\n",
    );
    pkg(
        &loc,
        "sys-apps",
        "sed",
        "4.9-r1",
        "0",
        "EAPI=8\n# comment inherit\ninherit flag-o-matic\n",
    );
    (r, loc)
}

#[test]
fn tree_search_prints_the_ebuild_path_and_matching_lines() {
    let (r, _) = tree("qgrep-tree");
    // Versions ascend here; the original lists the newest first because it
    // walks its tree in reverse. Both are readable, ours matches the other
    // sestante applets that walk `Tree::ebuilds`.
    let (rc, out, _) = on(&r, &["qgrep", "inherit"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "app-text/lesspipe/lesspipe-2.0.ebuild:inherit bar\n\
sys-apps/sed/sed-4.9.ebuild:# comment inherit\n\
sys-apps/sed/sed-4.9.ebuild:inherit flag-o-matic\n\
sys-apps/sed/sed-4.9-r1.ebuild:# comment inherit\n\
sys-apps/sed/sed-4.9-r1.ebuild:inherit flag-o-matic\n"
    );
}

#[test]
fn tree_search_labels_counts_and_lists_as_the_original_does() {
    let (r, _) = tree("qgrep-labels");
    assert_eq!(
        on(&r, &["qgrep", "-N", "inherit"]).1,
        "app-text/lesspipe-2.0:inherit bar\n\
sys-apps/sed-4.9:# comment inherit\n\
sys-apps/sed-4.9:inherit flag-o-matic\n\
sys-apps/sed-4.9-r1:# comment inherit\n\
sys-apps/sed-4.9-r1:inherit flag-o-matic\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-R", "inherit"]).1,
        "app-text/lesspipe-2.0::gentoo:inherit bar\n\
sys-apps/sed-4.9::gentoo:# comment inherit\n\
sys-apps/sed-4.9::gentoo:inherit flag-o-matic\n\
sys-apps/sed-4.9-r1::gentoo:# comment inherit\n\
sys-apps/sed-4.9-r1::gentoo:inherit flag-o-matic\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-c", "inherit"]).1,
        "app-text/lesspipe/lesspipe-2.0.ebuild:1\n\
sys-apps/sed/sed-4.9.ebuild:2\n\
sys-apps/sed/sed-4.9-r1.ebuild:2\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-l", "inherit"]).1,
        "app-text/lesspipe/lesspipe-2.0.ebuild\n\
sys-apps/sed/sed-4.9.ebuild\n\
sys-apps/sed/sed-4.9-r1.ebuild\n"
    );
    // Our decision: exit 0 whenever a file name was reported; the original
    // exits 1 for `-L` because its status is the last file's match result.
    let (rc, out, _) = on(&r, &["qgrep", "-L", "zzz"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "app-text/lesspipe/lesspipe-2.0.ebuild\n\
sys-apps/sed/sed-4.9.ebuild\n\
sys-apps/sed/sed-4.9-r1.ebuild\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-vv", "inherit", "sed-4.9"]).1,
        "sys-apps/sed/sed-4.9.ebuild:2:# comment inherit\n\
sys-apps/sed/sed-4.9.ebuild:3:inherit flag-o-matic\n"
    );
    // Quiet drops the label and, as in the original, the line number too.
    assert_eq!(
        on(&r, &["qgrep", "-q", "-vv", "inherit", "sed-4.9"]).1,
        "# comment inherit\ninherit flag-o-matic\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-s", "inherit"]).1,
        "app-text/lesspipe/lesspipe-2.0.ebuild:inherit bar\n\
sys-apps/sed/sed-4.9.ebuild:inherit flag-o-matic\n\
sys-apps/sed/sed-4.9-r1.ebuild:inherit flag-o-matic\n"
    );
}

#[test]
fn tree_search_atoms_narrow_to_a_package_version_or_slot() {
    let (r, _) = tree("qgrep-atoms");
    // A bare name is exact, so `sed` leaves `app-text/lesspipe` out.
    assert_eq!(
        on(&r, &["qgrep", "-q", "inherit", "sed"]).1,
        "# comment inherit\ninherit flag-o-matic\n# comment inherit\ninherit flag-o-matic\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-q", "inherit", "sed-4.9"]).1,
        "# comment inherit\ninherit flag-o-matic\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "inherit", "sys-apps/sed-4.9-r1"]).1,
        "sys-apps/sed/sed-4.9-r1.ebuild:# comment inherit\n\
sys-apps/sed/sed-4.9-r1.ebuild:inherit flag-o-matic\n"
    );
    assert_eq!(on(&r, &["qgrep", "inherit", "lesspipe"]).0, 0);
    assert_eq!(
        on(&r, &["qgrep", "-N", "inherit", "sed:0"]).1,
        "sys-apps/sed-4.9:# comment inherit\n\
sys-apps/sed-4.9:inherit flag-o-matic\n\
sys-apps/sed-4.9-r1:# comment inherit\n\
sys-apps/sed-4.9-r1:inherit flag-o-matic\n"
    );
    assert_eq!(on(&r, &["qgrep", "inherit", "sed:1"]).0, 1);
    assert_eq!(on(&r, &["qgrep", "inherit", "nosuch"]).0, 1);
}

#[test]
fn tree_search_repo_atoms_and_labels_cover_every_repository() {
    let r = scratch("qgrep-repos");
    let gentoo = repo(&r, "gentoo");
    let overlay = repo(&r, "overlay");
    pkg(
        &gentoo,
        "sys-apps",
        "sed",
        "4.9",
        "0",
        "EAPI=8\ninherit gentoo-copy\n",
    );
    pkg(
        &overlay,
        "sys-apps",
        "sed",
        "4.9",
        "0",
        "EAPI=8\ninherit overlay-copy\n",
    );
    pkg(
        &overlay,
        "sys-apps",
        "sed",
        "4.9-r2",
        "0",
        "EAPI=8\ninherit overlay-newer\n",
    );
    assert_eq!(
        on(&r, &["qgrep", "-R", "inherit"]).1,
        "sys-apps/sed-4.9::gentoo:inherit gentoo-copy\n\
sys-apps/sed-4.9::overlay:inherit overlay-copy\n\
sys-apps/sed-4.9-r2::overlay:inherit overlay-newer\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "inherit", "sed::overlay"]).1,
        "sys-apps/sed/sed-4.9.ebuild:inherit overlay-copy\n\
sys-apps/sed/sed-4.9-r2.ebuild:inherit overlay-newer\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "inherit", "sed-4.9::overlay"]).1,
        "sys-apps/sed/sed-4.9.ebuild:inherit overlay-copy\n"
    );
    assert_eq!(on(&r, &["qgrep", "inherit", "sed::nosuch"]).0, 1);
}

#[test]
fn tree_search_finds_an_ebuild_without_a_cache_entry() {
    // The original walks `metadata/md5-cache`, so it never sees this package.
    // We grep every ebuild `Tree::ebuilds` lists: the file exists, so hiding
    // it would be a wrong listing rather than a harmless difference.
    let r = scratch("qgrep-nocache");
    let loc = repo(&r, "gentoo");
    let dir = loc.join("sys-apps/uncached");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("uncached-1.0.ebuild"), "EAPI=8\ninherit nocache\n").unwrap();
    assert_eq!(
        on(&r, &["qgrep", "inherit"]).1,
        "sys-apps/uncached/uncached-1.0.ebuild:inherit nocache\n"
    );
}

fn eclass_tree(name: &str) -> (PathBuf, PathBuf) {
    let (r, loc) = tree(name);
    eclass(&loc, "bar", "x\n");
    eclass(&loc, "ctx", "a\nb\ntarget\nc\nd\n");
    eclass(&loc, "ctx2", "target\n");
    eclass(
        &loc,
        "foo",
        "# eclass inherit\ndefault_foo() { inherit x; }\n",
    );
    eclass(&loc, "foobar", "one\ntwo inherit\nthree\nfour\n");
    (r, loc)
}

#[test]
fn eclass_search_labels_lines_and_counts() {
    let (r, _) = eclass_tree("qgrep-eclass");
    assert_eq!(
        on(&r, &["qgrep", "-E", "inherit"]).1,
        "eclass/foo.eclass:# eclass inherit\n\
eclass/foo.eclass:default_foo() { inherit x; }\n\
eclass/foobar.eclass:two inherit\n"
    );
    // -N and -R both drop the `eclass/` directory and the suffix; -R adds no
    // repository name in eclass mode, which the original also does.
    assert_eq!(
        on(&r, &["qgrep", "-E", "-N", "inherit"]).1,
        "foo:# eclass inherit\nfoo:default_foo() { inherit x; }\n\
foobar:two inherit\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-E", "-R", "inherit"]).1,
        "foo:# eclass inherit\nfoo:default_foo() { inherit x; }\n\
foobar:two inherit\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-E", "-c", "inherit"]).1,
        "eclass/foo.eclass:2\neclass/foobar.eclass:1\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-E", "-l", "inherit"]).1,
        "eclass/foo.eclass\neclass/foobar.eclass\n"
    );
    let (rc, out, _) = on(&r, &["qgrep", "-E", "-L", "inherit"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "eclass/bar.eclass\neclass/ctx.eclass\neclass/ctx2.eclass\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-E", "-vv", "inherit"]).1,
        "eclass/foo.eclass:1:# eclass inherit\n\
eclass/foo.eclass:2:default_foo() { inherit x; }\n\
eclass/foobar.eclass:2:two inherit\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-E", "-q", "inherit"]).1,
        "# eclass inherit\ndefault_foo() { inherit x; }\ntwo inherit\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-E", "-s", "inherit"]).1,
        "eclass/foo.eclass:default_foo() { inherit x; }\n\
eclass/foobar.eclass:two inherit\n"
    );
    assert_eq!(on(&r, &["qgrep", "-E", "-i", "INHERIT"]).0, 0);
    let (rc, j, _) = on(&r, &["qgrep", "-E", "--json", "-l", "inherit"]);
    assert_eq!(
        (rc, j.as_str()),
        (0, "{\"eclass\":\"foo\"}\n{\"eclass\":\"foobar\"}\n")
    );
}

#[test]
fn eclass_search_context_and_name_prefixes() {
    let (r, _) = eclass_tree("qgrep-eclass-ctx");
    assert_eq!(
        on(&r, &["qgrep", "-E", "-A1", "-q", "target", "ctx"]).1,
        "target\nc\ntarget\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-E", "-B1", "-q", "target", "ctx"]).1,
        "b\ntarget\ntarget\n"
    );
    // The original compares the atom name as a prefix of the file name.
    assert_eq!(
        on(&r, &["qgrep", "-E", "-l", "inherit", "fo"]).1,
        "eclass/foo.eclass\neclass/foobar.eclass\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-E", "-l", "inherit", "foobar"]).1,
        "eclass/foobar.eclass\n"
    );
    assert_eq!(on(&r, &["qgrep", "-E", "inherit", "bar"]).0, 1);
    assert_eq!(on(&r, &["qgrep", "-E", "inherit", "nosuch"]).0, 1);
}

#[test]
fn eclass_search_covers_every_repository_under_the_same_labels() {
    let r = scratch("qgrep-eclass-repos");
    let gentoo = repo(&r, "gentoo");
    let overlay = repo(&r, "overlay");
    eclass(&gentoo, "foo", "inherit gentoo\n");
    eclass(&overlay, "foo", "inherit overlay\n");
    eclass(&overlay, "only-overlay", "inherit overlay-only\n");
    // No repository is in an eclass label, so the two `foo` lines are alike.
    assert_eq!(
        on(&r, &["qgrep", "-E", "inherit", "foo"]).1,
        "eclass/foo.eclass:inherit gentoo\neclass/foo.eclass:inherit overlay\n"
    );
    assert_eq!(
        on(&r, &["qgrep", "-E", "-l", "inherit"]).1,
        "eclass/foo.eclass\neclass/foo.eclass\neclass/only-overlay.eclass\n"
    );
}

#[test]
fn tree_search_needs_a_repository_and_the_sources_cannot_be_combined() {
    let empty = scratch("qgrep-norepo");
    assert_eq!(on(&empty, &["qgrep", "inherit"]).0, 2);
    assert_eq!(on(&empty, &["qgrep", "-E", "inherit"]).0, 2);
    let (r, _) = tree("qgrep-flags");
    let (rc, out, err) = on(&r, &["qgrep", "-J", "-E", "inherit"]);
    assert_eq!((rc, out.as_str()), (2, ""));
    assert!(err.contains("--installed and --eclass"), "{err}");
}
