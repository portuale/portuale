//! `qatom`: splitting atoms, comparing two of them, looking one up in a tree.
//!
//! The expected output is portage-utils 0.97.1's own: every case here was
//! read off `qatom` 0.97.1 on this host on 2026-12-01, and comes from
//! `qatom.c` (`qatom_main`) and `libq/atom.c` (`atom_compare_flg`).

mod support;

use std::fs;

use support::{ebuild, repo, scratch};

fn sestante(args: &[&str]) -> (u8, String, String) {
    let argv: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let rc = sestante::run_with(&argv, &mut out, &mut err);
    (
        rc,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// Runs `qatom` with `/` as the root: splitting and comparing never read it.
fn qatom(args: &[&str]) -> (u8, String, String) {
    let mut v = vec!["qatom", "--root", "/"];
    v.extend_from_slice(args);
    sestante(&v)
}

/// Runs `qatom` on the tree under `root`.
fn on_tree(root: &std::path::Path, args: &[&str]) -> (u8, String, String) {
    let mut v = vec!["qatom", "--root", root.to_str().unwrap()];
    v.extend_from_slice(args);
    sestante(&v)
}

/// The default format keeps its seven columns, empty ones included
/// (`qatom.c`, QATOM_FORMAT).
#[test]
fn splitting_prints_the_default_columns() {
    let (rc, out, _) = qatom(&["sys-apps/portage-3.0.83-r1", "app-shells/bash"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "sys-apps portage 3.0.83 r1   \napp-shells bash <unset>    \n"
    );
}

/// `-c` prints `left <op> right`, the op being how `data` relates to
/// `query` (`libq/atom.c`, `atom_compare_flg` and the `booga` table).
#[test]
fn compare_prints_the_relation_in_the_order_given() {
    for (left, right, op) in [
        ("a/b-1", "a/b-2", "<"),
        ("a/b-2", "a/b-1", ">"),
        ("a/b-1", "a/b-1", "=="),
        ("a/b-1.0", "a/b-1", ">"),
        ("a/b-1", "a/b-1.0", "<"),
        ("a/b-1-r1", "a/b-1", ">"),
        ("a/b-1", "a/b-1-r1", "<"),
        ("a/b-1.2", "a/b-1.2.0", "<"),
    ] {
        let (rc, out, err) = qatom(&["-c", left, right]);
        assert_eq!(rc, 0, "{left} {right}: {err}");
        assert_eq!(out, format!("{left} {op} {right}\n"), "{left} {right}");
    }
}

/// `-c` makes the second atom the query when the first one carries the
/// operator, and the atom with a category the query when the other has
/// none: `qatom -c foo-1 sys-apps/foo-2` prints `<`.
#[test]
fn compare_picks_the_query_atom_like_the_original() {
    for (args, line) in [
        (
            ["-c", "foo-1", "sys-apps/foo-2"],
            "foo-1 < sys-apps/foo-2\n",
        ),
        (
            ["-c", "sys-apps/foo-2", "foo-1"],
            "sys-apps/foo-2 > foo-1\n",
        ),
        (["-c", "a/b-1", ">=a/b-2"], "a/b-1 != >=a/b-2\n"),
        (["-c", "a/b-1", ">=a/b-1"], "a/b-1 == >=a/b-1\n"),
        (["-c", ">=a/b-1", "a/b-2"], ">=a/b-1 == a/b-2\n"),
    ] {
        let (rc, out, err) = qatom(&args);
        assert_eq!(rc, 0, "{args:?}: {err}");
        assert_eq!(out, line, "{args:?}");
    }
}

/// `-s` never reorders the pair: it is `data`, `query` as typed
/// (`qatom.c`, the `_SCOMPARE` arm skips the swap).
#[test]
fn scompare_keeps_the_given_order() {
    for (args, line) in [
        (["-s", ">=a/b-1", "a/b-2"], ">=a/b-1 < a/b-2\n"),
        (["-s", "a/b-2", ">=a/b-1"], "a/b-2 == >=a/b-1\n"),
        (["-s", "a/b-2", "a/b-1"], "a/b-2 > a/b-1\n"),
    ] {
        let (rc, out, err) = qatom(&args);
        assert_eq!(rc, 0, "{args:?}: {err}");
        assert_eq!(out, line, "{args:?}");
    }
}

/// A slot or a repo the query names has to match; a sub-slot counts only
/// when it is written (PMS 7.2, `atom_compare_flg`'s slot block).
#[test]
fn slots_and_repos_are_compared_only_when_the_query_has_them() {
    for (left, right, op) in [
        ("a/b:0", "a/b", "!="),
        ("a/b:1", "a/b:0", "!="),
        ("a/b:0", "a/b:0", "=="),
        ("a/b:0/5", "a/b:0", "!="),
        ("a/b:0", "a/b:0/5", "=="),
        ("a/b::gentoo", "a/b::other", "!="),
        ("a/b-1::gentoo", "a/b-1::gentoo", "=="),
    ] {
        let (rc, out, err) = qatom(&["-c", left, right]);
        assert_eq!(rc, 0, "{left} {right}: {err}");
        assert_eq!(out, format!("{left} {op} {right}\n"), "{left} {right}");
    }
}

/// `~` ignores the revision and `=…*` a longer version, a missing suffix
/// number or the revision (`atom_compare_flg`'s `ATOM_OP_STAR` arms).
#[test]
fn tilde_and_star_operators_keep_their_meaning() {
    for (left, right, op) in [
        ("a/b-1.2-r5", "~a/b-1.2", "=="),
        ("a/b-1.2.3", "~a/b-1.2", "!="),
        ("a/b-1.2.3", "=a/b-1.2*", "=="),
        ("a/b-1.1", "=a/b-1.2*", "!="),
        ("a/b-1.2_alpha1", "=a/b-1.2_alpha*", "=="),
        ("a/b-1.2-r2", "=a/b-1.2-r1*", "!="),
        ("a/b-1.2-r1", "=a/b-1.2-r1*", "=="),
    ] {
        let (rc, out, err) = qatom(&["-c", left, right]);
        assert_eq!(rc, 0, "{left} {right}: {err}");
        assert_eq!(out, format!("{left} {op} {right}\n"), "{left} {right}");
    }
}

/// A blocker inverts the operator, and a blocker without a version matches
/// the bare name (`atom_compare_flg`'s blocker block).
#[test]
fn a_blocker_inverts_the_operator() {
    for (left, right, op) in [
        ("a/b", "!a/b", "=="),
        ("a/b-1", "!a/b-2", "!="),
        ("c/b", "!a/b", "=="),
    ] {
        let (rc, out, err) = qatom(&["-c", left, right]);
        assert_eq!(rc, 0, "{left} {right}: {err}");
        assert_eq!(out, format!("{left} {op} {right}\n"), "{left} {right}");
    }
}

/// Two atoms are compared in pairs; an odd count is refused before any
/// output, with the original's message (`qatom.c`, `err(...)`, exit 1).
#[test]
fn compare_needs_an_even_number_of_atoms() {
    let (rc, out, err) = qatom(&["-c", "a/b"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    assert_eq!(err, "qatom: compare needs even number of arguments\n");
    let (rc, out, _) = qatom(&["-s", "a/b-1", "a/b-2", "a/b-3"]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

/// A bad atom is an error here even though the original's lenient parser
/// would accept it, and the good atoms of the same run still print.
#[test]
fn a_bad_atom_does_not_stop_the_other_pairs() {
    let (rc, out, err) = qatom(&["-c", "a/b-1", "a/@@bad", "a/b-2", "a/b-1"]);
    assert_eq!(rc, 2);
    assert_eq!(out, "a/b-2 > a/b-1\n");
    assert!(err.contains("invalid atom"), "{err}");
}

/// `-l` prints the matching ebuilds of the tree, the oldest version first
/// within a category and the prefixed atom unless `-q`
/// (`qatom.c`, the `_LOOKUP` arm).
#[test]
fn lookup_prints_every_matching_ebuild() {
    let root = scratch("qatom-lookup");
    let loc = repo(&root, "gentoo");
    ebuild(&loc, "app-misc", "binwalk-2.4.3", &[("SLOT", "0")]);
    ebuild(&loc, "app-misc", "binwalk-3.1.0-r1", &[("SLOT", "3")]);
    ebuild(&loc, "app-misc", "binwalk-9999", &[("SLOT", "3")]);
    ebuild(&loc, "dev-python", "binwalk-1.0", &[("SLOT", "0")]);

    let run = |args: &[&str]| on_tree(&root, args);

    let (rc, out, err) = run(&["-l", "app-misc/binwalk"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out,
        "app-misc/binwalk: app-misc binwalk 2.4.3    \n\
         app-misc/binwalk: app-misc binwalk 3.1.0 r1   \n\
         app-misc/binwalk: app-misc binwalk 9999    \n"
    );

    let (rc, out, _) = run(&["-l", "-q", "app-misc/binwalk"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "app-misc binwalk 2.4.3    \napp-misc binwalk 3.1.0 r1   \napp-misc binwalk 9999    \n"
    );

    let (rc, out, _) = run(&["-l", "-F", "%{PF}", "app-misc/binwalk"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "app-misc/binwalk: binwalk-2.4.3\napp-misc/binwalk: binwalk-3.1.0-r1\n\
         app-misc/binwalk: binwalk-9999\n"
    );

    // A name in two categories comes out in reverse category order, the
    // way the original prepends each match.
    let (rc, out, _) = run(&["-l", "-F", "%{CATEGORY} %{PV}", "binwalk"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "binwalk: dev-python 1.0\nbinwalk: app-misc 2.4.3\nbinwalk: app-misc 3.1.0\nbinwalk: app-misc 9999\n"
    );
}

/// `-l` filters on the query's version, operator and slot.
#[test]
fn lookup_honours_the_query_atom() {
    let root = scratch("qatom-lookup-filter");
    let loc = repo(&root, "gentoo");
    ebuild(&loc, "app-misc", "binwalk-2.4.3", &[("SLOT", "0")]);
    ebuild(&loc, "app-misc", "binwalk-3.1.0-r1", &[("SLOT", "3")]);
    ebuild(&loc, "app-misc", "binwalk-9999", &[("SLOT", "3")]);
    let run = |args: &[&str]| on_tree(&root, args);

    let (rc, out, _) = run(&["-l", ">=app-misc/binwalk-3"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        ">=app-misc/binwalk-3: app-misc binwalk 3.1.0 r1   \n\
         >=app-misc/binwalk-3: app-misc binwalk 9999    \n"
    );

    let (rc, out, _) = run(&["-l", "app-misc/binwalk:0"]);
    assert_eq!(rc, 0);
    assert_eq!(out, "app-misc/binwalk:0: app-misc binwalk 2.4.3  0  \n");

    let (rc, out, _) = run(&["--json", "-l", "app-misc/binwalk:0"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "{\"category\":\"app-misc\",\"pn\":\"binwalk\",\"pv\":\"2.4.3\",\"pr\":null,\
         \"slot\":\"0\",\"subslot\":null,\"repo\":null,\"pfx\":null,\"sfx\":null}\n"
    );

    let (rc, out, _) = run(&["-l", "app-misc/binwalk-2.4.3"]);
    assert_eq!(rc, 0);
    assert_eq!(out, "app-misc/binwalk-2.4.3: app-misc binwalk 2.4.3    \n");
}

/// A package the tree does not have prints nothing and still exits 0.
#[test]
fn lookup_of_a_missing_package_is_silent() {
    let root = scratch("qatom-lookup-missing");
    let loc = repo(&root, "gentoo");
    ebuild(&loc, "app-misc", "binwalk-2.4.3", &[("SLOT", "0")]);
    let (rc, out, err) = on_tree(&root, &["-l", "app-misc/nothing-1"]);
    assert_eq!((rc, out.as_str()), (0, ""));
    assert_eq!(err, "");
}

/// `-l` reads the tree only; a root without repositories is an error.
#[test]
fn lookup_needs_a_tree() {
    let root = scratch("qatom-no-tree");
    fs::create_dir_all(root.join("etc")).unwrap();
    let (rc, out, err) = on_tree(&root, &["-l", "a/b"]);
    assert_eq!((rc, out.as_str()), (2, ""));
    assert!(err.contains("failed to open tree"), "{err}");
}
