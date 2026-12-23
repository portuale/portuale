//! `sestante profile` on hand-built roots. Behaviour source:
//! `/usr/share/eselect/modules/profile.eselect`. The binary is run so that the
//! environment (`PORTAGE_CONFIGROOT`, `ROOT`) is the test's own.

mod support;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

const LINK: &str = "etc/portage/make.profile";
const GENTOO: &str = "var/db/repos/gentoo";

fn sestante(root: &Path, args: &[&str], env: &[(&str, &Path)]) -> (i32, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sestante"));
    command
        .args(["profile", "--root"])
        .arg(root)
        .args(args)
        .env_remove("PORTAGE_CONFIGROOT")
        .env_remove("PORTAGE_REPOSITORIES")
        .env_remove("ROOT");
    for (key, value) in env {
        command.env(key, value);
    }
    let o = command.output().unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}

fn run(root: &Path, args: &[&str]) -> (i32, String, String) {
    sestante(root, args, &[])
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A repository whose `repos.conf` location is written as a path inside the root.
fn repo(root: &Path, name: &str, profiles: &[(&str, &str, &str)]) -> PathBuf {
    let dir = root.join("var/db/repos").join(name);
    write(&dir.join("profiles/repo_name"), &format!("{name}\n"));
    let main = if name == "gentoo" {
        "[DEFAULT]\nmain-repo = gentoo\n"
    } else {
        ""
    };
    write(
        &root.join(format!("etc/portage/repos.conf/{name}.conf")),
        &format!("{main}[{name}]\nlocation = /var/db/repos/{name}\n"),
    );
    let mut desc = String::from("# arch profile status\n\n");
    for (arch, profile, status) in profiles {
        desc.push_str(&format!("{arch}\t\t{profile}\t\t{status}\n"));
        write(
            &dir.join("profiles").join(profile).join("make.defaults"),
            &format!("ARCH=\"{arch}\"\n"),
        );
    }
    write(&dir.join("profiles/profiles.desc"), &desc);
    dir
}

/// `gentoo` with two amd64 profiles and one arm one, and an overlay.
/// The selected profile is `default/a`.
fn tree(name: &str) -> PathBuf {
    let root = support::scratch(name);
    repo(&root, "aaa", &[("amd64", "mine", "dev")]);
    repo(
        &root,
        "gentoo",
        &[
            ("amd64", "default/a", "stable"),
            ("arm", "default/arm", "stable"),
            ("amd64", "default/b", "exp"),
        ],
    );
    fs::create_dir_all(root.join("etc/portage")).unwrap();
    symlink(
        "../../var/db/repos/gentoo/profiles/default/a",
        root.join(LINK),
    )
    .unwrap();
    root
}

fn target(root: &Path, link: &str) -> String {
    fs::read_link(root.join(link))
        .unwrap()
        .to_str()
        .unwrap()
        .to_string()
}

#[test]
fn list_shows_this_arch_with_gentoo_first_and_marks_the_active_one() {
    let root = tree("profile-list");
    let (rc, out, err) = run(&root, &["list"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out,
        "Available profile symlink targets:\n  [1]   default/a (stable) *\n  \
         [2]   default/b (exp)\n  [3]   aaa:mine (dev)\n"
    );
    let (rc, out, _) = run(&root, &["list", "--brief"]);
    assert_eq!((rc, out.as_str()), (0, "default/a\ndefault/b\naaa:mine\n"));
    assert_eq!(
        target(&root, LINK),
        "../../var/db/repos/gentoo/profiles/default/a"
    );
}

#[test]
fn a_parent_line_with_a_repository_prefix_is_followed() {
    let root = tree("profile-parent-prefix");
    let gentoo = root.join(GENTOO);
    write(
        &gentoo.join("metadata/layout.conf"),
        "profile-formats = portage-2\naliases = older-name\n",
    );
    for (leaf, parent) in [
        ("same-repo", ":default/a\n"),
        ("by-alias", "older-name:default/a\n"),
        ("by-name", "gentoo:default/a\n"),
    ] {
        write(&gentoo.join("profiles").join(leaf).join("parent"), parent);
        fs::remove_file(root.join(LINK)).unwrap();
        symlink(format!("../../{GENTOO}/profiles/{leaf}"), root.join(LINK)).unwrap();
        let (rc, out, err) = run(&root, &["list", "--brief"]);
        assert_eq!(
            (rc, out.as_str()),
            (0, "default/a\ndefault/b\naaa:mine\n"),
            "{parent:?}: {err}"
        );
    }
}

#[test]
fn a_parent_that_does_not_resolve_is_named() {
    let root = tree("profile-parent-broken");
    write(
        &root.join(GENTOO).join("profiles/default/a/parent"),
        "nowhere:base\n",
    );
    let (rc, _, err) = run(&root, &["list"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("nowhere:base"), "{err}");
}

#[test]
fn show_names_the_active_profile() {
    let root = tree("profile-show");
    let (rc, out, err) = run(&root, &["show"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out,
        format!(
            "Current {} symlink:\n  default/a\n",
            root.join(LINK).display()
        )
    );
    fs::remove_file(root.join(LINK)).unwrap();
    let (rc, out, _) = run(&root, &["show", "--brief"]);
    assert_eq!((rc, out.as_str()), (0, "  (unset)\n"));
    symlink("../../var/db/repos/aaa/profiles/mine", root.join(LINK)).unwrap();
    assert_eq!(run(&root, &["show", "--brief"]).1, "  aaa:mine\n");
}

#[test]
fn set_writes_a_relative_link_by_number_and_name() {
    let root = tree("profile-set");
    for (word, to) in [
        ("3", "../../var/db/repos/aaa/profiles/mine"),
        ("default/a", "../../var/db/repos/gentoo/profiles/default/a"),
        ("aaa:mine", "../../var/db/repos/aaa/profiles/mine"),
        (
            "gentoo:default/a",
            "../../var/db/repos/gentoo/profiles/default/a",
        ),
    ] {
        let (rc, out, err) = run(&root, &["set", word]);
        assert_eq!((rc, out.as_str()), (0, ""), "{word}: {err}");
        assert_eq!(target(&root, LINK), to, "{word}");
    }
    let (rc, _, err) = run(&root, &["set", "2"]);
    assert_eq!(rc, 0);
    assert!(err.contains("experimental"), "{err}");
    // Nothing but the link is left beside it.
    let left: Vec<_> = fs::read_dir(root.join("etc/portage"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
}

#[test]
fn set_refuses_what_is_not_a_profile_of_this_arch() {
    let root = tree("profile-refuse");
    let before = target(&root, LINK);
    for words in [
        &["set"][..],
        &["set", "1", "2"],
        &["set", "0"],
        &["set", "4"],
        &["set", "default/arm"],
        &["set", "default/nope"],
        &["set", "nowhere:default/a"],
        &["set", "--bogus"],
        &["remove"],
        &[],
    ] {
        let (rc, _, err) = run(&root, words);
        assert_eq!(rc, 2, "{words:?}");
        assert!(!err.is_empty(), "{words:?}");
        assert_eq!(target(&root, LINK), before, "{words:?}");
    }
    let (_, _, err) = run(&root, &["set", "default/arm"]);
    assert!(err.contains("not a valid profile for amd64"), "{err}");
    // --force skips the arch check, not the directory one.
    assert_eq!(run(&root, &["set", "--force", "default/nope"]).0, 2);
    let (rc, _, err) = run(&root, &["set", "--force", "default/arm"]);
    assert_eq!(rc, 0, "{err}");
    assert!(target(&root, LINK).ends_with("default/arm"));
}

#[test]
fn a_make_profile_that_is_not_a_link_is_left_alone() {
    let root = tree("profile-dir");
    fs::remove_file(root.join(LINK)).unwrap();
    write(&root.join(LINK).join("parent"), "x\n");
    let (rc, _, err) = run(&root, &["set", "--force", "default/a"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not a symlink"), "{err}");
    assert!(root.join(LINK).join("parent").is_file());
}

#[test]
fn a_deprecated_profile_warns_with_the_upgrade() {
    let root = tree("profile-deprecated");
    write(
        &root.join(GENTOO).join("profiles/default/a/deprecated"),
        "default/b\nwhy\n",
    );
    let (rc, _, err) = run(&root, &["set", "default/a"]);
    assert_eq!(rc, 0);
    assert!(
        err.contains("default/a is deprecated") && err.contains("upgrade to default/b"),
        "{err}"
    );
}

#[test]
fn the_old_location_is_used_when_it_is_the_only_one() {
    let root = tree("profile-old");
    fs::remove_file(root.join(LINK)).unwrap();
    symlink(
        "../var/db/repos/gentoo/profiles/default/a",
        root.join("etc/make.profile"),
    )
    .unwrap();
    let (rc, _, err) = run(&root, &["set", "default/b"]);
    assert_eq!(rc, 0, "{err}");
    assert!(err.contains("Deprecated location"), "{err}");
    assert_eq!(
        target(&root, "etc/make.profile"),
        "../var/db/repos/gentoo/profiles/default/b"
    );
    assert!(fs::symlink_metadata(root.join(LINK)).is_err());
    // With both, the new one wins.
    symlink(
        "../../var/db/repos/gentoo/profiles/default/a",
        root.join(LINK),
    )
    .unwrap();
    let (rc, _, err) = run(&root, &["set", "3"]);
    assert_eq!(rc, 0);
    assert!(err.contains("Both"), "{err}");
    assert!(target(&root, LINK).ends_with("mine"));
    assert!(target(&root, "etc/make.profile").ends_with("default/b"));
}

/// `PORTAGE_CONFIGROOT` says where the link and `repos.conf` are.
#[test]
fn portage_configroot_wins_over_the_root() {
    let root = tree("profile-configroot");
    let other = support::scratch("profile-configroot-empty");
    let (rc, out, err) = sestante(
        &other,
        &["list", "--brief"],
        &[("PORTAGE_CONFIGROOT", &root)],
    );
    // The repository locations are still below the root, which has none.
    assert_eq!(rc, 2, "{out}");
    assert!(!err.is_empty());
    let (rc, out, err) = sestante(
        &root,
        &["list", "--brief"],
        &[("PORTAGE_CONFIGROOT", &root)],
    );
    assert_eq!(rc, 0, "{err}");
    assert!(out.starts_with("default/a\n"), "{out}");
}

#[test]
fn json_gives_one_object_per_profile() {
    let root = tree("profile-json");
    let (rc, out, _) = run(&root, &["list", "--json"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out.lines().next().unwrap(),
        r#"{"number":1,"profile":"default/a","status":"stable","active":true}"#
    );
    assert_eq!(
        run(&root, &["show", "--json"]).1,
        "{\"profile\":\"default/a\"}\n"
    );
}
