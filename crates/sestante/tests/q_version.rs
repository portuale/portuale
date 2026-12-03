//! Every q* applet answers `-V`/`--version` with the sestante banner.
//!
//! sestante's convention for a version request is `<applet> (sestante)
//! <version>` on stdout and exit 0: `etc-update`
//! (`src/applets/etc_update.rs:59-61`), `dispatch-conf`
//! (`src/applets/dispatch_conf.rs:156-162`) and `eix`
//! (`src/applets/eix.rs:191-193`) answer that way. This is a deliberate
//! difference from portage-utils 0.97.1, which gives every applet
//! `-V`/`--version` through the common flags (`src/applets.h:127-128`) and
//! prints `portage-utils-0.97.1` and `written for Gentoo by solar, vapier and
//! grobian` with `version_barf` (`src/applets.h:150`, `src/main.c:180-204`;
//! host probes 2026-12-03). sestante reports its own name and version instead
//! of impersonating the original.

use std::ffi::OsString;

/// The banner every q* applet prints: its name as part of sestante and the
/// sestante version, on one line.
fn banner(applet: &str) -> String {
    format!("{applet} (sestante) {}\n", env!("CARGO_PKG_VERSION"))
}

/// The applets in this workspace that were ported from portage-utils 0.97.1.
const APPLETS: &[&str] = &[
    "qatom",
    "qcheck",
    "qdepends",
    "qfile",
    "qgrep",
    "qkeyword",
    "qlist",
    "qlop",
    "qmanifest",
    "qpkg",
    "qsearch",
    "qsize",
    "qtbz2",
    "qtegrity",
    "quse",
    "qwhich",
    "qxpak",
];

fn on(args: &[&str]) -> (u8, String, String) {
    let argv: Vec<OsString> = std::iter::once("sestante")
        .chain(args.iter().copied())
        .map(Into::into)
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let rc = sestante::run_with(&argv, &mut out, &mut err);
    (
        rc,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// `-V` and `--version` print the sestante banner and nothing else, exit 0.
/// The format follows `etc-update` (`src/applets/etc_update.rs:59-61`); the
/// original instead prints its own `portage-utils` banner
/// (`src/applets.h:150`, `src/main.c:180-204`), which sestante does not copy.
#[test]
fn every_q_applet_answers_the_version_request() {
    for applet in APPLETS {
        for flag in ["-V", "--version"] {
            let (rc, out, err) = on(&[applet, flag]);
            assert_eq!(rc, 0, "{applet} {flag}: rc {rc}, out {out:?}, err {err:?}");
            assert_eq!(out, banner(applet), "{applet} {flag}");
            assert_eq!(err, "", "{applet} {flag}: {err:?}");
            assert!(
                !out.contains("portage-utils"),
                "{applet} {flag} names the original: {out:?}"
            );
        }
    }
}

/// A clustered short flag that contains `V` is the same request
/// (portage-utils 0.97.1 `src/applets.h:148-150`, where `-Vq` dispatches on
/// `V` first); `q` is a common flag, so this needs no applet-specific option.
#[test]
fn a_clustered_short_flag_that_contains_v_answers_the_version_request() {
    for applet in APPLETS {
        let (rc, out, err) = on(&[applet, "-Vq"]);
        assert_eq!(rc, 0, "{applet}: {out:?}{err:?}");
        assert_eq!(out, banner(applet), "{applet}");
        assert_eq!(err, "", "{applet}: {err:?}");
    }
}

/// `qlist -F -V` gives `-V` to `-F` as its value, so it is not a version
/// request (portage-utils 0.97.1 `qlist.c:470` reads `-F` with an argument;
/// the original then answers the usage line, rc 1).
#[test]
fn a_version_flag_read_as_another_options_value_is_not_a_request() {
    let (rc, out, err) = on(&["qlist", "-F", "-V"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    assert!(err.starts_with("usage: qlist"), "{err}");
}
