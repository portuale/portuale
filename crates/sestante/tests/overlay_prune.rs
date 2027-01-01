//! `overlay-prune` over a hand-written main repository and overlay.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use md5::{Digest, Md5};
use support::{on, repo, scratch};

struct Fx {
    root: PathBuf,
    main: PathBuf,
    ovl: PathBuf,
}

fn fx(name: &str) -> Fx {
    let root = scratch(name);
    let main = repo(&root, "gentoo");
    let ovl = repo(&root, "ovl");
    fs::write(
        root.join("etc/portage/repos.conf/default.conf"),
        "[DEFAULT]\nmain-repo = gentoo\n",
    )
    .unwrap();
    fs::write(ovl.join("metadata/layout.conf"), "masters = gentoo\n").unwrap();
    Fx { root, main, ovl }
}

/// Writes `cat/pn-pv.ebuild` and a cache entry that is valid for it.
fn add(loc: &Path, cat: &str, pn: &str, pv: &str, meta: &[(&str, &str)]) {
    let dir = loc.join(cat).join(pn);
    fs::create_dir_all(&dir).unwrap();
    let text = "EAPI=8\n";
    fs::write(dir.join(format!("{pn}-{pv}.ebuild")), text).unwrap();
    let cache = loc.join("metadata/md5-cache").join(cat);
    fs::create_dir_all(&cache).unwrap();
    let sum: String = Md5::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut entry: String = meta.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    entry.push_str(&format!("_md5_={sum}\n"));
    fs::write(cache.join(format!("{pn}-{pv}")), entry).unwrap();
}

fn kw(k: &str) -> [(&str, &str); 3] {
    [("EAPI", "8"), ("SLOT", "0"), ("KEYWORDS", k)]
}

/// Runs the applet with `--no-git`, which the scratch overlay needs.
fn prune(f: &Fx, extra: &[&str]) -> String {
    let mut args = vec!["overlay-prune", "ovl", "--no-git"];
    args.extend(extra);
    let (rc, out, err) = on(&f.root, &args);
    assert_eq!(rc, 0, "{out}{err}");
    out
}

#[test]
fn a_package_goes_when_every_version_is_overtaken() {
    let f = fx("op-gone");
    add(&f.ovl, "cat", "old", "1", &kw("~amd64"));
    add(&f.ovl, "cat", "old", "2", &kw("~amd64"));
    add(&f.main, "cat", "old", "2", &kw("amd64"));
    let out = prune(&f, &[]);
    assert!(out.contains("remove cat/old: "), "{out}");
    assert!(
        f.ovl.join("cat/old").is_dir(),
        "a plain run deletes nothing"
    );
}

#[test]
fn one_newer_version_keeps_the_whole_package() {
    let f = fx("op-ahead");
    add(&f.ovl, "cat", "p", "1", &kw("amd64"));
    add(&f.ovl, "cat", "p", "3", &kw("amd64"));
    add(&f.main, "cat", "p", "2", &kw("amd64"));
    let out = prune(&f, &["--delete"]);
    assert!(
        out.contains("keep cat/p: nothing in gentoo replaces 3"),
        "{out}"
    );
    assert!(f.ovl.join("cat/p/p-1.ebuild").is_file());
}

#[test]
fn a_revision_counts_as_newer() {
    let f = fx("op-rev");
    add(&f.ovl, "cat", "p", "1-r1", &kw("amd64"));
    add(&f.main, "cat", "p", "1", &kw("amd64"));
    assert!(prune(&f, &[]).contains("keep cat/p: "));
}

#[test]
fn the_primary_ebuild_must_cover_the_keywords() {
    let f = fx("op-kw");
    add(&f.ovl, "cat", "stable", "1", &kw("amd64"));
    add(&f.main, "cat", "stable", "2", &kw("~amd64"));
    add(&f.ovl, "cat", "arch", "1", &kw("~amd64 ~arm64"));
    add(&f.main, "cat", "arch", "2", &kw("amd64"));
    add(&f.ovl, "cat", "none", "1", &kw(""));
    add(&f.main, "cat", "none", "2", &kw("amd64"));
    let out = prune(&f, &[]);
    for cp in ["cat/stable", "cat/arch", "cat/none"] {
        assert!(out.contains(&format!("keep {cp}: ")), "{out}");
    }
}

#[test]
fn a_live_ebuild_is_never_overtaken_nor_overtakes() {
    let f = fx("op-live");
    let live = [
        ("SLOT", "0"),
        ("KEYWORDS", "~amd64"),
        ("PROPERTIES", "live"),
    ];
    add(&f.ovl, "cat", "mine", "9999", &live);
    add(&f.main, "cat", "mine", "9999", &live);
    add(&f.ovl, "cat", "theirs", "1", &kw("~amd64"));
    add(&f.main, "cat", "theirs", "9999", &live);
    let out = prune(&f, &[]);
    assert!(out.contains("keep cat/mine: "), "{out}");
    assert!(out.contains("keep cat/theirs: "), "{out}");
}

#[test]
fn the_primary_ebuild_must_offer_every_use_flag() {
    let f = fx("op-iuse");
    let with = |iuse| [("SLOT", "0"), ("KEYWORDS", "amd64"), ("IUSE", iuse)];
    let old = "python_targets_python3_13";
    let new = "python_targets_python3_13 python_targets_python3_14";
    add(&f.ovl, "cat", "lost", "1", &with(new));
    add(&f.main, "cat", "lost", "1", &with(old));
    add(&f.ovl, "cat", "same", "1", &with("+test"));
    add(&f.main, "cat", "same", "1", &with("doc test"));
    let out = prune(&f, &[]);
    assert!(
        out.contains("keep cat/lost: nothing in gentoo replaces 1"),
        "{out}"
    );
    assert!(out.contains("remove cat/same: "), "{out}");
}

#[test]
fn a_masked_primary_version_does_not_count() {
    let f = fx("op-mask");
    add(&f.ovl, "cat", "p", "1", &kw("amd64"));
    add(&f.main, "cat", "p", "2", &kw("amd64"));
    fs::write(f.main.join("profiles/package.mask"), "# gone soon\ncat/p\n").unwrap();
    assert!(prune(&f, &[]).contains("keep cat/p: "));
}

#[test]
fn a_stale_or_missing_cache_entry_keeps_the_package() {
    let f = fx("op-stale");
    add(&f.ovl, "cat", "p", "1", &kw("amd64"));
    add(&f.main, "cat", "p", "2", &kw("amd64"));
    fs::write(f.ovl.join("cat/p/p-1.ebuild"), "EAPI=8\n# edited\n").unwrap();
    let out = prune(&f, &["--delete"]);
    assert!(
        out.contains("keep cat/p: no current metadata for 1"),
        "{out}"
    );
}

#[test]
fn slots_matter_only_with_by_slot() {
    let f = fx("op-slot");
    add(
        &f.ovl,
        "cat",
        "p",
        "1",
        &[("SLOT", "1/1"), ("KEYWORDS", "amd64")],
    );
    add(&f.main, "cat", "p", "2", &kw("amd64"));
    assert!(prune(&f, &[]).contains("remove cat/p: "));
    assert!(prune(&f, &["--by-slot"]).contains("keep cat/p: "));
}

#[test]
fn a_keep_file_wins_and_a_same_version_copy_is_labelled() {
    let f = fx("op-keep");
    add(&f.ovl, "cat", "kept", "1", &kw("amd64"));
    add(&f.main, "cat", "kept", "2", &kw("amd64"));
    fs::write(f.ovl.join("cat/kept/.keep"), "").unwrap();
    add(&f.ovl, "cat", "same", "1", &kw("amd64"));
    add(&f.main, "cat", "same", "1", &kw("amd64"));
    add(&f.ovl, "cat", "patched", "1", &kw("amd64"));
    add(&f.main, "cat", "patched", "1", &kw("amd64"));
    fs::write(f.main.join("cat/patched/patched-1.ebuild"), "EAPI=8\n#x\n").unwrap();
    // The main repo's entry has to stay current after that edit.
    add_text(&f.main, "cat", "patched", "1", "EAPI=8\n#x\n");
    let out = prune(&f, &[]);
    assert!(out.contains("keep cat/kept: .keep file"), "{out}");
    assert!(out.contains("remove cat/same: 1 <= 1\n"), "{out}");
    assert!(
        out.contains("remove cat/patched: 1 <= 1 (differs)\n"),
        "{out}"
    );
}

/// Rewrites an entry `add` wrote so it matches `text`.
fn add_text(loc: &Path, cat: &str, pn: &str, pv: &str, text: &str) {
    let sum: String = Md5::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    fs::write(
        loc.join("metadata/md5-cache")
            .join(cat)
            .join(format!("{pn}-{pv}")),
        format!("EAPI=8\nSLOT=0\nKEYWORDS=amd64\n_md5_={sum}\n"),
    )
    .unwrap();
}

#[test]
fn delete_removes_the_package_its_cache_and_an_empty_category() {
    let f = fx("op-del");
    add(&f.ovl, "cat", "old", "1", &kw("amd64"));
    add(&f.main, "cat", "old", "2", &kw("amd64"));
    prune(&f, &["--delete"]);
    assert!(!f.ovl.join("cat").exists());
    assert!(!f.ovl.join("metadata/md5-cache/cat").exists());
    assert!(f.main.join("cat/old").is_dir());
}

#[test]
fn a_dependency_the_primary_cannot_satisfy_keeps_the_package() {
    let f = fx("op-dep");
    for pn in ["lib", "base"] {
        add(&f.main, "cat", pn, "2", &kw("amd64"));
    }
    add(&f.ovl, "cat", "base", "1", &kw("amd64"));
    // `lib` is held by `app`, and `lib` in turn holds `base`.
    add(
        &f.ovl,
        "cat",
        "lib",
        "1",
        &[
            ("SLOT", "0"),
            ("KEYWORDS", "amd64"),
            ("RDEPEND", "=cat/base-1"),
        ],
    );
    add(
        &f.ovl,
        "cat",
        "app",
        "1",
        &[
            ("SLOT", "0"),
            ("KEYWORDS", "amd64"),
            ("DEPEND", "x? ( <cat/lib-2 )"),
        ],
    );
    let out = prune(&f, &["--delete"]);
    assert!(
        out.contains("keep cat/lib: cat/app needs <cat/lib-2"),
        "{out}"
    );
    assert!(
        out.contains("keep cat/base: cat/lib needs =cat/base-1"),
        "{out}"
    );
    assert!(f.ovl.join("cat/base").is_dir());
}

#[test]
fn delete_needs_a_clean_git_checkout() {
    let f = fx("op-git");
    for pn in ["clean", "dirty"] {
        add(&f.ovl, "cat", pn, "1", &kw("amd64"));
        add(&f.main, "cat", pn, "2", &kw("amd64"));
    }
    // The scratch tree is not a checkout of its own yet.
    let (_, out, _) = on(&f.root, &["overlay-prune", "ovl", "--delete"]);
    assert!(out.contains("keep cat/clean: "), "{out}");
    assert!(f.ovl.join("cat/clean").is_dir());
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&f.ovl)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.org"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    };
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "x"]);
    fs::write(f.ovl.join("cat/dirty/notes"), "mine").unwrap();
    let (rc, out, err) = on(&f.root, &["overlay-prune", "ovl", "--delete"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("keep cat/dirty: uncommitted changes"), "{out}");
    assert!(!f.ovl.join("cat/clean").exists());
    assert!(f.ovl.join("cat/dirty").is_dir());
}

#[test]
fn an_unknown_repository_and_the_primary_itself_are_errors() {
    let f = fx("op-err");
    for name in ["nope", "gentoo"] {
        let (rc, _, err) = on(&f.root, &["overlay-prune", name]);
        assert_eq!(rc, 2, "{err}");
    }
}
