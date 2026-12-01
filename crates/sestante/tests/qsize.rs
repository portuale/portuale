//! `qsize -F`: the per-package name is a user format over the full atom.
//!
//! Expected behaviour comes from portage-utils 0.97.1: `qsize.c` (`-F`
//! stores the format and asks for the full atom, and the `-s`/`-S`
//! summary line never uses it) and `libq/atom.c` (`atom_format_r`
//! expands `%{X}`/`%[X]`), checked against the host's `qsize` 0.97.1.

mod support;

use std::fs;
use std::path::PathBuf;

use support::{entry, on, scratch};

/// `sed` with two on-disk files sharing one inode plus a symlink (3 files,
/// 2 unique, 2 non-files, 13 bytes), and a second package with one `dir`.
fn root(name: &str) -> PathBuf {
    let r = scratch(name);
    entry(
        &r,
        "sys-apps",
        "sed-4.10-r1",
        "0",
        "dir /bin\nobj /bin/sed d41d8cd98f00b204e9800998ecf8427e 1\nobj /bin/sed2 d41d8cd98f00b204e9800998ecf8427e 1\nsym /bin/gsed -> sed 1\ndir /usr/share/man\n",
        &[],
    );
    entry(&r, "app-text", "flpsed-0.7.3", "0", "dir /usr/bin\n", &[]);
    fs::create_dir_all(r.join("bin")).unwrap();
    fs::write(r.join("bin/sed"), "0123456789").unwrap();
    fs::hard_link(r.join("bin/sed"), r.join("bin/sed2")).unwrap();
    std::os::unix::fs::symlink("sed", r.join("bin/gsed")).unwrap();
    r
}

/// `-F` replaces just the name; the counts, the `unique` note and the size
/// stay as without it (portage-utils 0.97.1 `qsize.c`, `qsize_cb` prints
/// `atom_format(fmt, full_atom)` where the name used to be).
#[test]
fn format_replaces_only_the_package_name() {
    let r = root("qsize-format");
    assert_eq!(
        on(&r, &["qsize", "-F", "%{PN}", "sed"]).1,
        "sed: 3 files (2 unique), 2 non-files, 13\n"
    );
    // Slot and repository come from the full atom, as in `qfile -F`.
    assert_eq!(
        on(
            &r,
            &["qsize", "-F", "%{CATEGORY}/%{PN}:%{SLOT}::%{REPO}", "sed"]
        )
        .1,
        "sys-apps/sed:0::gentoo: 3 files (2 unique), 2 non-files, 13\n"
    );
    // The documented defaults reproduce the plain output.
    assert_eq!(
        on(&r, &["qsize", "-F", "%[CATEGORY]%[PN]", "sed"]).1,
        "sys-apps/sed: 3 files (2 unique), 2 non-files, 13\n"
    );
    assert_eq!(
        on(&r, &["qsize", "-v", "-F", "%[CATEGORY]%[PF]", "sed"]).1,
        "sys-apps/sed-4.10-r1: 3 files (2 unique), 2 non-files, 13\n"
    );
}

/// `-v` changes nothing once `-F` is given, and the summary still says
/// `Totals` (portage-utils 0.97.1 `qsize.c`: verbose only picks the
/// default format; the summary block never formats the name).
#[test]
fn format_wins_over_verbose_and_ignores_the_summary() {
    let r = root("qsize-format-sum");
    assert_eq!(
        on(&r, &["qsize", "-v", "-F", "%{PN}", "sed"]).1,
        "sed: 3 files (2 unique), 2 non-files, 13\n"
    );
    assert_eq!(
        on(&r, &["qsize", "-s", "-F", "%{PN}"]).1,
        "flpsed: 0 files, 1 non-files, 0\n\
         sed: 3 files (2 unique), 2 non-files, 13\n\
         Totals: 3 files (2 unique), 3 non-files, 13\n"
    );
    assert_eq!(
        on(&r, &["qsize", "-S", "-F", "%{PN}"]).1,
        "Totals: 3 files (2 unique), 3 non-files, 13\n"
    );
}

/// A variable the shared expander does not know is an error here, as with
/// `qfile -F` and `qdepends -F`. Residue against portage-utils 0.97.1
/// `libq/atom.c`, which prints `<BAD:NOPE>` inline with exit 0; aligning
/// the edge cases (also unterminated `%{` and a lone `%`) belongs to a
/// `format.rs` slice covering all three applets at once.
#[test]
fn unknown_format_variable_is_an_error() {
    let r = root("qsize-format-bad");
    let (rc, _, err) = on(&r, &["qsize", "-F", "%{NOPE}", "sed"]);
    assert_eq!(rc, 2);
    assert_eq!(err, "qsize: unknown format variable \"NOPE\"\n");
}
