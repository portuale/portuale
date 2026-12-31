//! `freeze`: package.use/mask/unmask/accept_keywords that pin installed packages.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use support::{entry, on, scratch};

/// A root whose `make.conf` sets `ARCH=amd64`.
fn root(name: &str) -> PathBuf {
    let r = scratch(name);
    fs::create_dir_all(r.join("etc/portage/sets")).unwrap();
    fs::write(r.join("etc/portage/make.conf"), "ARCH=\"amd64\"\n").unwrap();
    r
}

fn set(root: &Path, name: &str, atoms: &str) {
    fs::write(root.join("etc/portage/sets").join(name), atoms).unwrap();
}

/// An installed package with stable keywords and `extra` metadata.
fn installed(root: &Path, cpf: &str, slot: &str, extra: &[(&str, &str)]) {
    let (cat, pf) = cpf.split_once('/').unwrap();
    let mut meta = vec![("KEYWORDS", "amd64 arm64")];
    meta.retain(|(k, _)| !extra.iter().any(|(e, _)| e == k));
    meta.extend_from_slice(extra);
    entry(root, cat, pf, slot, "", &meta);
}

/// Runs `freeze`; the four files without their comment lines.
fn freeze(root: &Path, args: &[&str]) -> [Vec<String>; 4] {
    let out = root.join("out");
    let mut argv = vec!["freeze", "--output", out.to_str().unwrap()];
    argv.extend(args);
    let (rc, _, err) = on(root, &argv);
    assert_eq!(rc, 0, "{err}");
    [
        "package.use",
        "package.mask",
        "package.unmask",
        "package.accept_keywords",
    ]
    .map(|d| {
        fs::read_to_string(out.join(d).join("zz-freeze"))
            .unwrap()
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(String::from)
            .collect()
    })
}

#[test]
fn pins_version_and_the_iuse_flags_that_are_on() {
    let r = root("freeze-basic");
    installed(
        &r,
        "app-misc/a-1.0-r1",
        "0",
        &[
            ("IUSE", "+ssl doc python_targets_python3_13 -static"),
            (
                "USE",
                "amd64 elibc_glibc python_targets_python3_13 ssl userland_GNU",
            ),
        ],
    );
    installed(&r, "app-misc/noflags-2", "0", &[]);
    installed(
        &r,
        "app-misc/alloff-3",
        "0",
        &[("IUSE", "doc"), ("USE", "amd64")],
    );
    installed(&r, "app-misc/other-1", "0", &[]);
    set(&r, "s", "app-misc/a\napp-misc/noflags\napp-misc/alloff\n");
    let [uses, mask, unmask, keywords] = freeze(&r, &["@s"]);
    assert_eq!(
        uses,
        [
            "=app-misc/a-1.0-r1 -* python_targets_python3_13 ssl",
            "=app-misc/alloff-3 -*",
        ]
    );
    assert_eq!(mask, ["app-misc/a", "app-misc/alloff", "app-misc/noflags"]);
    assert_eq!(
        unmask,
        [
            "=app-misc/a-1.0-r1",
            "=app-misc/alloff-3",
            "=app-misc/noflags-2",
        ]
    );
    assert!(keywords.is_empty());
}

#[test]
fn every_installed_slot_of_a_frozen_package_is_unmasked() {
    let r = root("freeze-slots");
    installed(&r, "dev-lang/python-3.13.1", "3.13", &[]);
    installed(&r, "dev-lang/python-3.14.0", "3.14", &[]);
    set(&r, "s", "dev-lang/python:3.13\n");
    let [_, mask, unmask, _] = freeze(&r, &["@s"]);
    assert_eq!(mask, ["dev-lang/python"]);
    assert_eq!(
        unmask,
        ["=dev-lang/python-3.13.1", "=dev-lang/python-3.14.0"]
    );
}

#[test]
fn follows_runtime_dependencies_and_build_ones_only_when_asked() {
    let r = root("freeze-deps");
    installed(
        &r,
        "app-misc/top-1",
        "0",
        &[
            ("IUSE", "x"),
            ("USE", "x"),
            (
                "RDEPEND",
                "x? ( dev-libs/cond:0/2= ) !x? ( dev-libs/off ) !dev-libs/blocked \
                 || ( dev-libs/absent >=dev-libs/alt-1[ssl(+)] )",
            ),
            ("PDEPEND", "dev-libs/post"),
            ("IDEPEND", "dev-libs/inst"),
            ("DEPEND", "dev-libs/headers"),
            ("BDEPEND", "dev-build/tool"),
        ],
    );
    installed(
        &r,
        "dev-libs/cond-1",
        "0/2",
        &[("RDEPEND", "dev-libs/deep")],
    );
    for p in [
        "deep-1",
        "off-1",
        "blocked-1",
        "alt-1",
        "post-1",
        "inst-1",
        "headers-1",
    ] {
        installed(&r, &format!("dev-libs/{p}"), "0", &[]);
    }
    installed(&r, "dev-build/tool-1", "0", &[]);
    set(&r, "s", "app-misc/top\n");
    let [_, mask, _, _] = freeze(&r, &["@s"]);
    assert_eq!(
        mask,
        [
            "app-misc/top",
            "dev-libs/alt",
            "dev-libs/cond",
            "dev-libs/deep",
            "dev-libs/inst",
            "dev-libs/post",
        ]
    );
    let [_, mask, _, _] = freeze(&r, &["--with-bdeps", "@s"]);
    assert!(mask.contains(&"dev-build/tool".to_string()));
    assert!(mask.contains(&"dev-libs/headers".to_string()));
}

#[test]
fn versions_without_a_stable_keyword_are_accepted() {
    let r = root("freeze-kw");
    installed(
        &r,
        "app-misc/testing-1",
        "0",
        &[("KEYWORDS", "~amd64 arm64")],
    );
    installed(&r, "app-misc/live-9999", "0", &[("KEYWORDS", "")]);
    installed(&r, "app-misc/stable-1", "0", &[]);
    let [_, _, _, keywords] = freeze(
        &r,
        &["app-misc/testing", "app-misc/live", "app-misc/stable"],
    );
    assert_eq!(
        keywords,
        ["=app-misc/live-9999 **", "=app-misc/testing-1 **"]
    );
}

#[test]
fn an_atom_that_is_not_installed_is_named_and_the_rest_is_frozen() {
    let r = root("freeze-absent");
    installed(&r, "app-misc/a-1", "0", &[]);
    let out = r.join("out");
    let (rc, _, err) = on(
        &r,
        &[
            "freeze",
            "--output",
            out.to_str().unwrap(),
            "app-misc/a",
            "app-misc/gone",
        ],
    );
    assert_eq!(rc, 0);
    assert_eq!(err, "freeze: app-misc/gone is not installed\n");
}

#[test]
fn refuses_to_run_without_output_or_with_nothing_to_freeze() {
    let r = root("freeze-usage");
    installed(&r, "app-misc/a-1", "0", &[]);
    let out = r.join("out");
    let o = out.to_str().unwrap();
    assert_eq!(on(&r, &["freeze", "app-misc/a"]).0, 2);
    assert_eq!(on(&r, &["freeze", "--output", o]).0, 2);
    assert_eq!(on(&r, &["freeze", "--output", o, "@nosuchset"]).0, 2);
    assert_eq!(on(&r, &["freeze", "--output", o, "app-misc/gone"]).0, 1);
    assert!(!out.exists());
}

#[test]
fn answers_the_version_request() {
    let r = root("freeze-version");
    let (rc, out, _) = on(&r, &["freeze", "--version"]);
    let banner = format!("freeze (sestante) {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!((rc, out), (0, banner));
}
