//! `eix-update` and `eix`: write the index from a hand-made repository and
//! search it.

mod support;

use std::fs;
use std::path::{Path, PathBuf};

use support::{ebuild, entry, on, repo, scratch};

/// A root with a profile for amd64 and a small repository named `gentoo`.
fn tree(name: &str) -> (PathBuf, PathBuf) {
    let root = scratch(name);
    let loc = repo(&root, "gentoo");
    let profile = loc.join("profiles/default");
    fs::create_dir_all(&profile).unwrap();
    fs::write(
        profile.join("make.defaults"),
        "ARCH=\"amd64\"\nUSE_EXPAND=\"PYTHON_TARGETS\"\n",
    )
    .unwrap();
    let link = root.join("etc/portage/make.profile");
    std::os::unix::fs::symlink(&profile, &link).unwrap();
    ebuild(
        &loc,
        "app-misc",
        "foo-1.0",
        &[
            ("KEYWORDS", "amd64"),
            ("DESCRIPTION", "The foo tool"),
            ("HOMEPAGE", "https://example.org/foo"),
            ("LICENSE", "GPL-2"),
            ("IUSE", "+ssl doc"),
            ("EAPI", "8"),
            ("SLOT", "0"),
            ("RESTRICT", "test"),
        ],
    );
    ebuild(
        &loc,
        "app-misc",
        "foo-2.0",
        &[
            ("KEYWORDS", "~amd64"),
            ("DESCRIPTION", "The foo tool"),
            ("HOMEPAGE", "https://example.org/foo"),
            ("LICENSE", "GPL-2"),
            ("IUSE", "+ssl doc"),
            ("EAPI", "8"),
            ("SLOT", "0"),
        ],
    );
    ebuild(
        &loc,
        "dev-util",
        "bar-3",
        &[
            ("KEYWORDS", "amd64"),
            ("DESCRIPTION", "Edits things"),
            ("HOMEPAGE", "https://example.org/bar"),
            ("LICENSE", "MIT"),
            ("EAPI", "8"),
            ("SLOT", "1/3"),
        ],
    );
    (root, loc)
}

fn update(root: &Path) {
    let (rc, out, err) = on(root, &["eix-update", "-q"]);
    assert_eq!((rc, out.as_str(), err.as_str()), (0, "", ""));
}

#[test]
fn update_writes_the_index_where_eix_looks() {
    let (root, _) = tree("eix-update");
    let (rc, out, _) = on(&root, &["eix-update"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("Wrote 2 packages to "), "{out}");
    let bytes = fs::read(root.join("var/cache/eix/portage.eix")).unwrap();
    assert_eq!(&bytes[..4], b"eix\n");
}

#[test]
fn update_can_write_another_file() {
    let (root, _) = tree("eix-update-o");
    let file = root.join("elsewhere.eix");
    let (rc, _, _) = on(&root, &["eix-update", "-q", "-o", file.to_str().unwrap()]);
    assert_eq!(rc, 0);
    assert!(!root.join("var/cache/eix/portage.eix").exists());
    let (rc, out, _) = on(
        &root,
        &["eix", "-c", "--cache-file", file.to_str().unwrap(), "bar"],
    );
    assert_eq!(rc, 0);
    assert_eq!(out, "[N] dev-util/bar (3(1/3)): Edits things\n");
}

#[test]
fn compact_search_by_name_regex() {
    let (root, _) = tree("eix-compact");
    update(&root);
    let (rc, out, _) = on(&root, &["eix", "-c", "FOO"]);
    assert_eq!(rc, 0);
    assert_eq!(out, "[N] app-misc/foo (1.0): The foo tool\n");
}

#[test]
fn several_patterns_must_all_match_and_nothing_found_is_exit_one() {
    let (root, _) = tree("eix-and");
    update(&root);
    let (rc, out, _) = on(&root, &["eix", "-c", "fo", "oo"]);
    assert_eq!(
        (rc, out.as_str()),
        (0, "[N] app-misc/foo (1.0): The foo tool\n")
    );
    let (rc, out, err) = on(&root, &["eix", "-c", "foo", "bar"]);
    assert_eq!(
        (rc, out.as_str(), err.as_str()),
        (1, "", "No matches found\n")
    );
}

#[test]
fn field_options_choose_where_a_pattern_is_looked_for() {
    let (root, _) = tree("eix-fields");
    update(&root);
    let run = |a: &[&str]| {
        let mut v = vec!["eix", "-c"];
        v.extend(a);
        on(&root, &v).1
    };
    assert_eq!(
        run(&["-S", "edits"]),
        "[N] dev-util/bar (3(1/3)): Edits things\n"
    );
    assert_eq!(
        run(&["-C", "^app-misc$"]),
        "[N] app-misc/foo (1.0): The foo tool\n"
    );
    assert_eq!(
        run(&["-A", "-e", "dev-util/bar"]),
        "[N] dev-util/bar (3(1/3)): Edits things\n"
    );
    assert_eq!(
        run(&["-H", "example.org/bar"]),
        "[N] dev-util/bar (3(1/3)): Edits things\n"
    );
    assert_eq!(
        run(&["-L", "^MIT$"]),
        "[N] dev-util/bar (3(1/3)): Edits things\n"
    );
    assert_eq!(run(&["-e", "fo"]), "");
    assert_eq!(run(&["-z", "oo"]), "[N] app-misc/foo (1.0): The foo tool\n");
    assert_eq!(run(&["-b", "fo"]), "[N] app-misc/foo (1.0): The foo tool\n");
    assert_eq!(
        run(&["--end", "ar"]),
        "[N] dev-util/bar (3(1/3)): Edits things\n"
    );
}

#[test]
fn normal_output_shows_versions_flags_and_tags() {
    let (root, _) = tree("eix-normal");
    update(&root);
    let (rc, out, _) = on(&root, &["eix", "-e", "foo"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "* app-misc/foo\n     Available versions:  1.0^t ~2.0 {doc +ssl}\n     \
         Homepage:            https://example.org/foo\n     \
         Description:         The foo tool\n\n"
    );
}

#[test]
fn several_matches_end_with_a_count() {
    let (root, _) = tree("eix-count");
    update(&root);
    let (_, out, _) = on(&root, &["eix", "-c"]);
    assert_eq!(
        out,
        "[N] app-misc/foo (1.0): The foo tool\n[N] dev-util/bar (3(1/3)): Edits things\nFound 2 matches\n"
    );
    let (_, out, _) = on(&root, &["eix", "-#"]);
    assert_eq!(out, "app-misc/foo\ndev-util/bar\n");
    let (_, out, _) = on(
        &root,
        &[
            "eix",
            "--format",
            "<category>/<name> <description>\\n",
            "-e",
            "foo",
        ],
    );
    assert_eq!(out, "app-misc/foo The foo tool\n");
}

#[test]
fn versionlines_put_one_version_on_each_line() {
    let (root, _) = tree("eix-l");
    update(&root);
    let (_, out, _) = on(&root, &["eix", "-l", "-e", "foo"]);
    assert_eq!(
        out,
        "* app-misc/foo\n     Available versions:  \n            1.0       ^t\t[doc +ssl]\n       \
         ~    2.0\t[doc +ssl]\n     Homepage:            https://example.org/foo\n     \
         Description:         The foo tool\n\n"
    );
}

#[test]
fn package_mask_marks_versions_and_leaves_no_best_version() {
    let (root, loc) = tree("eix-mask");
    fs::write(
        loc.join("profiles/package.mask"),
        "# Too new.\n=dev-util/bar-3\n",
    )
    .unwrap();
    update(&root);
    let (_, out, _) = on(&root, &["eix", "-c", "-e", "bar"]);
    assert_eq!(out, "[N] dev-util/bar (--): Edits things\n");
    let (_, out, _) = on(&root, &["eix", "-l", "-e", "bar"]);
    assert!(
        out.contains("[M]  3 (1/3)") || out.contains("[M]  3"),
        "{out}"
    );
    assert!(out.contains("\nToo new.\n"), "{out}");
}

#[test]
fn installed_packages_are_marked_and_listed() {
    let (root, _) = tree("eix-installed");
    entry(
        &root,
        "app-misc",
        "foo-1.0",
        "0",
        "",
        &[("IUSE", "ssl doc\n"), ("USE", "ssl\n")],
    );
    update(&root);
    let (_, out, _) = on(&root, &["eix", "-I", "-c"]);
    assert_eq!(
        out,
        "[I] app-misc/foo (1.0 -> --): The foo tool\n".replace(" -> --", "")
    );
    let (_, out, _) = on(&root, &["eix", "-I", "-e", "foo"]);
    assert_eq!(
        out,
        "[I] app-misc/foo\n     Available versions:  1.0^t ~2.0 {doc +ssl}\n     \
         Installed versions:  1.0(ssl -doc)\n     Homepage:            https://example.org/foo\n     \
         Description:         The foo tool\n\n"
    );
    // Not installed, so `-I` leaves it out.
    let (rc, _, _) = on(&root, &["eix", "-I", "-c", "bar"]);
    assert_eq!(rc, 1);
}

#[test]
fn use_expand_flags_are_grouped() {
    let (root, loc) = tree("eix-expand");
    ebuild(
        &loc,
        "dev-python",
        "baz-1",
        &[
            ("KEYWORDS", "amd64"),
            ("DESCRIPTION", "Baz"),
            (
                "IUSE",
                "test python_targets_python3_12 +python_targets_python3_13",
            ),
            ("EAPI", "8"),
            ("SLOT", "0"),
        ],
    );
    update(&root);
    let (_, out, _) = on(&root, &["eix", "-e", "baz"]);
    assert!(
        out.contains("{test PYTHON_TARGETS=\"python3_12 +python3_13\"}"),
        "{out}"
    );
}

/// Whether a `portuale` binary can be found the way `eix-update` looks for it.
fn have_portuale() -> bool {
    if std::env::var_os("PORTUALE").is_some() {
        return true;
    }
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .skip(1)
        .take(2)
        .any(|d| d.join("portuale").is_file())
}

#[test]
fn ebuilds_without_a_cache_entry_are_sourced() {
    if !have_portuale() {
        eprintln!("skipped: no portuale binary to source ebuilds with");
        return;
    }
    let (root, loc) = tree("eix-nocache");
    fs::create_dir_all(loc.join("app-misc/nocache")).unwrap();
    fs::write(
        loc.join("app-misc/nocache/nocache-1.ebuild"),
        "EAPI=8\nDESCRIPTION=\"Sourced, not cached\"\nSLOT=\"0\"\nKEYWORDS=\"amd64\"\n",
    )
    .unwrap();
    update(&root);
    let (rc, out, _) = on(&root, &["eix", "-c", "nocache"]);
    assert_eq!(rc, 0);
    assert_eq!(out, "[N] app-misc/nocache (1): Sourced, not cached\n");
    // The repository itself is left as it was.
    assert!(!loc.join("metadata/md5-cache/app-misc/nocache-1").exists());
}

#[test]
fn an_ebuild_that_cannot_be_sourced_is_listed_with_a_warning() {
    if !have_portuale() {
        eprintln!("skipped: no portuale binary to source ebuilds with");
        return;
    }
    let (root, loc) = tree("eix-nosource");
    fs::create_dir_all(loc.join("app-misc/broken")).unwrap();
    fs::write(
        loc.join("app-misc/broken/broken-1.ebuild"),
        "EAPI=8\ndie broken\n",
    )
    .unwrap();
    let (rc, _, err) = on(&root, &["eix-update", "-q"]);
    assert_eq!(rc, 0);
    assert!(err.contains("could not be sourced"), "{err}");
    let (rc, _, _) = on(&root, &["eix", "-c", "broken"]);
    assert_eq!(rc, 0);
}

#[test]
fn json_lines_name_the_package() {
    let (root, _) = tree("eix-json");
    update(&root);
    let (rc, out, _) = on(&root, &["eix", "--json", "-e", "bar"]);
    assert_eq!(rc, 0);
    assert!(
        out.starts_with("{\"category\":\"dev-util\",\"name\":\"bar\""),
        "{out}"
    );
    assert!(out.contains("\"slot\":\"1/3\""), "{out}");
}

#[test]
fn unsupported_things_say_so_and_exit_two() {
    let (root, _) = tree("eix-refuse");
    let (rc, _, err) = on(&root, &["eix", "-c", "foo"]);
    assert_eq!(rc, 2);
    assert!(err.contains("run eix-update first"), "{err}");
    update(&root);
    let (rc, _, err) = on(&root, &["eix", "--xml", "foo"]);
    assert_eq!(
        (rc, err.as_str()),
        (2, "eix: --xml is not implemented yet\n")
    );
    let (rc, _, err) = on(&root, &["eix", "--bogus"]);
    assert_eq!(
        (rc, err.as_str()),
        (2, "eix: --bogus is not an option of eix\n")
    );
    let (rc, _, err) = on(&root, &["eix", "--format", "<homepages>", "foo"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not implemented yet"), "{err}");
    let (rc, _, err) = on(&root, &["eix-update", "-x", "gentoo"]);
    assert_eq!(
        (rc, err.as_str()),
        (2, "eix-update: -x is not implemented yet\n")
    );
}

/// Colour needs a terminal unless forced: precedence probed on host eix 0.36.9
/// (GPL-2, behaviour only: `-F` colours piped output, `-n` after `-F` turns it
/// off again, `--color=always` overrides `-n`, `--color=never` overrides `-F`,
/// force wins over `NO_COLOR`). The off-a-terminal default itself is pinned by
/// the `colour_matrix` unit test in `eix.rs` (`is_tty=false` case): this
/// integration test only pins the forced cases, because `colour_on` reads the
/// real stdout TTY state and an unforced assertion would depend on how the
/// harness was invoked. `NO_COLOR` wiring (`var_os` in `search`) is pinned the
/// same unit way, since setting process environment in a parallel test would
/// be racy.
#[test]
fn colour_stays_off_a_terminal_unless_forced() {
    let (root, _) = tree("eix-colour");
    update(&root);
    let (_, out, _) = on(&root, &["eix", "-c", "-e", "foo", "--force-color"]);
    assert!(out.contains("\x1b[1m[N]\x1b[0m"), "{out:?}");
    let (_, out, _) = on(&root, &["eix", "-e", "foo", "-F"]);
    assert!(out.contains("\x1b[1m*\x1b[0m"), "{out:?}");
    let (_, out, _) = on(&root, &["eix", "-c", "-e", "foo", "-F", "-n"]);
    assert!(!out.contains('\x1b'), "{out:?}");
    let (_, out, _) = on(&root, &["eix", "-c", "-e", "foo", "--color=always"]);
    assert!(out.contains("\x1b[1m"), "{out:?}");
    let (_, out, _) = on(&root, &["eix", "-c", "-e", "foo", "--color=never", "-F"]);
    assert!(!out.contains('\x1b'), "{out:?}");
    let (_, out, _) = on(&root, &["eix", "--json", "-e", "foo", "-F"]);
    assert!(!out.contains('\x1b'), "{out:?}");
    let (rc, _, err) = on(&root, &["eix", "-c", "--color", "bogus", "foo"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("--color"), "{err}");
}

/// The real `eix`, when installed, reads our file and agrees on the packages.
#[test]
fn the_real_eix_reads_what_eix_update_wrote() {
    let Ok(real) = std::process::Command::new("eix").arg("--version").output() else {
        return;
    };
    if !real.status.success() {
        return;
    }
    let (root, _) = tree("eix-host");
    update(&root);
    let out = std::process::Command::new("eix")
        .args(["-n", "-c", "--cache-file"])
        .arg(root.join("var/cache/eix/portage.eix"))
        .env("NO_COLOR", "1")
        .env("PORTAGE_CONFIGROOT", &root)
        .env("ROOT", &root)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("app-misc/foo (1.0): The foo tool"), "{text}");
    assert!(text.contains("dev-util/bar"), "{text}");
}
