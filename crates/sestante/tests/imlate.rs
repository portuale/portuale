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

/// The name of `name-version[-rN]`.
fn package_name(pf: &str) -> &str {
    for (i, _) in pf.match_indices('-') {
        if pf[i + 1..].starts_with(|c: char| c.is_ascii_digit()) {
            return &pf[..i];
        }
    }
    pf
}

/// Sets an ebuild's mtime `secs` seconds in the past.
fn age_secs(loc: &Path, cat: &str, pn: &str, pf: &str, secs: u64) {
    let f = fs::File::options()
        .write(true)
        .open(loc.join(cat).join(pn).join(format!("{pf}.ebuild")))
        .unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(secs))
        .unwrap();
}

/// An ebuild the original can read: the metadata is in the ebuild body as
/// well as in a cache entry whose `_md5_` is the body's. Portage re-sources
/// an ebuild whose cache entry has no valid `_md5_`, and the port reads the
/// cache directly.
fn oracle_ebuild(loc: &Path, cat: &str, pf: &str, meta: &[(&str, &str)]) {
    use md5::{Digest, Md5};
    let pn = package_name(pf);
    let d = loc.join(cat).join(pn);
    fs::create_dir_all(&d).unwrap();
    let body: String = meta.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    fs::write(d.join(format!("{pf}.ebuild")), &body).unwrap();
    let md5: String = Md5::digest(body.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let c = loc.join("metadata/md5-cache").join(cat);
    fs::create_dir_all(&c).unwrap();
    fs::write(c.join(pf), format!("{body}_md5_={md5}\n")).unwrap();
}

/// The main repository of a case: `archs` in `profiles/arch.list` and `cats`
/// in `profiles/categories`, both of which the original reads.
fn main_repo(root: &Path, archs: &[&str], cats: &[&str]) -> PathBuf {
    let loc = repo(root, "gentoo");
    let list = |items: &[&str]| -> String { items.iter().map(|x| format!("{x}\n")).collect() };
    fs::write(loc.join("profiles/arch.list"), list(archs)).unwrap();
    fs::write(loc.join("profiles/categories"), list(cats)).unwrap();
    loc
}

/// Adds an ebuild to `loc`, `days` old.
#[allow(clippy::too_many_arguments)]
fn add(loc: &Path, cat: &str, pf: &str, kw: &str, slot: &str, days: u64) {
    oracle_ebuild(
        loc,
        cat,
        pf,
        &[("EAPI", "8"), ("KEYWORDS", kw), ("SLOT", slot)],
    );
    age(loc, cat, package_name(pf), pf, days);
}

/// Adds an ebuild to `loc`, `secs` seconds old.
#[allow(clippy::too_many_arguments)]
fn add_secs(loc: &Path, cat: &str, pf: &str, kw: &str, slot: &str, secs: u64) {
    oracle_ebuild(
        loc,
        cat,
        pf,
        &[("EAPI", "8"), ("KEYWORDS", kw), ("SLOT", slot)],
    );
    age_secs(loc, cat, package_name(pf), pf, secs);
}

/// Builds the scratch root of one gap-list case.
fn build(name: &str, root: &Path) {
    match name {
        // Stable on both architectures: never late.
        "stable_both" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "done-1", "amd64 x86", "0", 60);
        }
        // A testing candidate 29.9 and 30.1 days old.
        "mtime_boundary" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add_secs(&loc, "cat-a", "young-1", "~amd64 x86", "0", 2_583_360);
            add_secs(&loc, "cat-a", "ripe-1", "~amd64 x86", "0", 2_600_640);
        }
        // `-*` with the target architecture, but not the main one.
        "star_keyword" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "star-1", "-* x86", "0", 60);
        }
        // `-amd64` on the main architecture.
        "minus_amd64" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "minus-1", "-amd64 x86", "0", 60);
        }
        // Slots 1 and 2 with different keywords; slot 1 also has our version.
        "slots" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "slotted-1", "amd64 x86", "1", 60);
            add(&loc, "cat-a", "slotted-2", "~amd64 x86", "1", 60);
            add(&loc, "cat-a", "slotted-3", "amd64 x86", "2", 60);
        }
        // Sub-slots of one slot, and `0/1` which is not the exact slot `0`.
        "subslot" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "sub-1", "~amd64 x86", "1/2", 60);
            add(&loc, "cat-a", "sub-2", "~amd64 x86", "1/3", 60);
            add(&loc, "cat-a", "zero-1", "~amd64 x86", "0/1", 60);
        }
        // A newest version masked by the repository, and one masked by the user.
        "masks" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            for pkg in ["plain", "repo-masked", "user-masked"] {
                add(&loc, "cat-a", &format!("{pkg}-1"), "amd64 x86", "0", 60);
                add(&loc, "cat-a", &format!("{pkg}-2"), "~amd64 x86", "0", 60);
            }
            fs::write(loc.join("profiles/package.mask"), "=cat-a/repo-masked-2\n").unwrap();
            fs::create_dir_all(root.join("etc/portage")).unwrap();
            fs::write(
                root.join("etc/portage/package.mask"),
                "=cat-a/user-masked-2\n",
            )
            .unwrap();
        }
        // An ebuild the main repository does not have.
        "overlay" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "main-1", "amd64 x86", "0", 60);
            let over = repo(root, "overlay");
            fs::write(over.join("profiles/arch.list"), "amd64\nx86\n").unwrap();
            add(&over, "cat-b", "over-1", "~amd64 x86", "0", 60);
        }
        // An architecture in `profiles/arch.list` that no ebuild names.
        "unused_arch" => {
            let loc = main_repo(root, &["amd64", "x86", "sparc"], &["cat-a"]);
            add(&loc, "cat-a", "nokw-1", "x86", "0", 60);
        }
        // `-m ~amd64` is in the original's archlist.
        "main_testing" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "held-1", "~amd64 x86", "0", 60);
        }
        // A tree for the port side of the live `-m auto` capture.
        "auto" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "ready-1", "amd64 x86", "0", 60);
        }
        // A category in `profiles/categories` that has no ebuild.
        "empty_category" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a", "cat-empty"]);
            add(&loc, "cat-a", "late-1", "~amd64 x86", "0", 60);
        }
        // An architecture that is not in `profiles/arch.list`.
        "bad_arch" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "late-1", "~amd64 x86", "0", 60);
        }
        // No "our version" anywhere, so the original's helper line runs together.
        "header" => {
            let loc = main_repo(root, &["amd64", "x86"], &["cat-a"]);
            add(&loc, "cat-a", "nokw-1", "x86", "0", 60);
        }
        other => panic!("unknown case {other}"),
    }
}

/// The saved stdout of the patched original for `name`.
fn capture(name: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/imlate")
        .join(format!("{name}.original.txt"));
    fs::read_to_string(p).unwrap()
}

/// The rows of a capture. The saved file drops the timestamp line, so a
/// stand-in is put back for `rows()`, which drops seven header lines.
fn original_rows(name: &str) -> Vec<String> {
    rows(&format!("Generated on: .\n{}", capture(name)))
}

/// A case's scratch root, freshly built.
fn case(name: &str) -> PathBuf {
    let r = scratch(&format!("imlate-case-{name}"));
    build(name, &r);
    r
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
fn masked_versions_are_left_out_by_the_repository_only() {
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
    // The user's mask is not read, as with the original's `local_config=False`.
    let (_, out, _) = on(&r, &["imlate"]);
    assert_eq!(
        rows(&out),
        ["cat-a/slotted:3 3", "cat-a/~nokw 1"].map(String::from)
    );
}

// ---- The gap list: one case per hypothesis, captured from the patched
// original and compared by rows. The saved captures drop the timestamp line.

#[test]
fn imlate_stable_both_matches_the_original() {
    let r = case("stable_both");
    let (rc, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "x86"]);
    assert_eq!((rc, rows(&out)), (0, original_rows("stable_both")));
}

#[test]
fn imlate_mtime_boundary_matches_the_original() {
    let r = case("mtime_boundary");
    let (rc, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "x86"]);
    assert_eq!((rc, rows(&out)), (0, original_rows("mtime_boundary")));
}

#[test]
fn imlate_star_keyword_matches_the_original() {
    let r = case("star_keyword");
    let (rc, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "x86"]);
    assert_eq!((rc, rows(&out)), (0, original_rows("star_keyword")));
}

#[test]
fn imlate_minus_amd64_matches_the_original() {
    let r = case("minus_amd64");
    let (rc, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "x86"]);
    assert_eq!((rc, rows(&out)), (0, original_rows("minus_amd64")));
}

#[test]
fn imlate_slots_matches_the_original() {
    let r = case("slots");
    let (rc, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "x86"]);
    assert_eq!((rc, rows(&out)), (0, original_rows("slots")));
}

/// The original prints `cat-a/sub:1/2 1`, `cat-a/sub:1/3 2` and
/// `cat-a/zero:0/1 1`: one row per full `SLOT`, and only exactly `0` has no
/// label.
#[test]
fn imlate_subslot_matches_the_original() {
    let r = case("subslot");
    let (rc, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "x86"]);
    assert_eq!((rc, rows(&out)), (0, original_rows("subslot")));
}

/// The original ignores `/etc/portage/package.mask` (`local_config=False`)
/// and prints `cat-a/plain 1 2` and `cat-a/user-masked 1 2`.
#[test]
fn imlate_masks_matches_the_original() {
    let r = case("masks");
    let (rc, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "x86"]);
    assert_eq!((rc, rows(&out)), (0, original_rows("masks")));
    assert_eq!(rows(&out), ["cat-a/plain 1 2", "cat-a/user-masked 1 2"]);
}

/// The original reads the main repository only and prints no rows; the port
/// reads the overlay and prints `cat-b/over 1`.
#[test]
fn imlate_overlay_is_a_decided_difference() {
    let r = case("overlay");
    let (rc, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "x86"]);
    assert_eq!(rc, 0);
    assert_eq!(
        rows(&out),
        ["cat-b/over 1"],
        "original: {:?}",
        original_rows("overlay")
    );
}

#[test]
fn imlate_unused_arch_matches_the_original() {
    let r = case("unused_arch");
    let (rc, out, _) = on(&r, &["imlate", "-m", "sparc", "-t", "x86"]);
    assert_eq!((rc, rows(&out)), (0, original_rows("unused_arch")));
}

/// The original accepts `-m ~amd64` and prints no rows: our version is the
/// testing one.
#[test]
fn imlate_main_testing_matches_the_original() {
    let r = case("main_testing");
    let (rc, out, _) = on(&r, &["imlate", "-m", "~amd64", "-t", "x86"]);
    assert_eq!((rc, rows(&out)), (0, original_rows("main_testing")));
}

/// The original accepts a category from `profiles/categories` that no ebuild
/// uses and prints an empty report.
#[test]
fn imlate_empty_category_matches_the_original() {
    let r = case("empty_category");
    let (rc, out, _) = on(
        &r,
        &["imlate", "-C", "cat-empty", "-m", "amd64", "-t", "x86"],
    );
    assert_eq!((rc, rows(&out)), (0, original_rows("empty_category")));
}

/// An invalid MAIN ARCH: the original raises `ValueError` and exits 1 with a
/// traceback and no report; the port prints one line and exits 2.
#[test]
fn imlate_bad_arch_is_a_decided_difference() {
    let r = case("bad_arch");
    let (rc, out, err) = on(&r, &["imlate", "-m", "mips", "-t", "x86"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("invalid MAIN ARCH defined!"), "{err}");
    assert_eq!(rows(&out), Vec::<String>::new());
}

/// `-m auto` on this host (ACCEPT_KEYWORDS `amd64 ~amd64`) makes the original
/// use main `amd64`; with no configuration the port's defaults are the same.
#[test]
fn imlate_auto_matches_the_original() {
    let r = case("auto");
    let (rc, out, err) = on(&r, &["imlate", "-m", "auto"]);
    assert_eq!(rc, 0, "{err}");
    assert!(out.contains("candidates for 'gentoo' on 'amd64'"), "{out}");
    assert_eq!(rows(&out), original_rows("auto"));
}

/// With no `ACCEPT_KEYWORDS`, `auto` means the defaults: main `amd64`,
/// target `x86` (so an `x86`-only newest version is a keyword candidate).
#[test]
fn imlate_auto_defaults_to_amd64_x86() {
    let r = case("header");
    let (rc, out, err) = on(&r, &["imlate", "-m", "auto", "-t", "auto"]);
    assert_eq!(rc, 0, "{err}");
    assert!(out.contains("on 'amd64'"), "{out}");
    assert_eq!(rows(&out), original_rows("header"));
}

/// `ACCEPT_KEYWORDS="~arm64"` makes `-m auto` main `arm64` (the `~`
/// stripped) and `-t auto` target `~arm64`.
#[test]
fn imlate_auto_resolves_from_accept_keywords() {
    let r = scratch("imlate-auto-accept");
    let loc = main_repo(&r, &["amd64", "arm64", "x86"], &["cat-a"]);
    add(&loc, "cat-a", "late-1", "~arm64", "0", 60);
    fs::create_dir_all(r.join("etc/portage")).unwrap();
    fs::write(
        r.join("etc/portage/make.conf"),
        "ACCEPT_KEYWORDS=\"~arm64\"\n",
    )
    .unwrap();
    let (rc, out, err) = on(&r, &["imlate", "-m", "auto", "-t", "auto"]);
    assert_eq!(rc, 0, "{err}");
    assert!(
        out.contains("1 Stable and 0 Keyword(~) candidates for 'gentoo' on 'arm64'"),
        "{out}"
    );
    assert_eq!(rows(&out), ["cat-a/late 1"].map(String::from));
}

/// The original's helper line glues the columns when no row has an "our
/// version"; the port widens both columns to their headings.
#[test]
fn imlate_header_columns_are_a_decided_difference() {
    let r = scratch("imlate-case-header-lines");
    build("header", &r);
    let (rc, out, _) = on(&r, &["imlate", "-m", "amd64", "-t", "x86"]);
    assert_eq!(rc, 0);
    let lines: Vec<&str> = out.lines().collect();
    assert!(
        lines[0].starts_with("Generated on: ") && lines[0].contains(" GMT "),
        "{out}"
    );
    assert_eq!(
        lines[2],
        "0 Stable and 1 Keyword(~) candidates for 'gentoo' on 'amd64'"
    );
    assert_eq!(
        lines[5], "category/package[:SLOT]) our version best version",
        "{out}"
    );
    assert_eq!(lines[6], "-".repeat(lines[5].len()));
    assert_eq!(rows(&out), original_rows("header"));
    assert!(
        capture("header").contains("\ncategory/package[:SLOT])our versionbest version\n"),
        "{}",
        capture("header")
    );
}
