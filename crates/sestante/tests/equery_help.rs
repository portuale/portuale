//! `equery -h <module>` shows that module's help.
//!
//! gentoolkit 0.8.2 `equery/__init__.py:263-292` (`parse_global_options`) sets
//! `need_help` when `-h`/`--help` is given and a module name follows, and
//! `main` at `:335-342` appends `--help` to the module's arguments before
//! dispatching it. `equery -h` with no module still prints the global help and
//! exits 0. The module help sestante prints is its own module usage, the same
//! text `equery <module> -h` gives, not gentoolkit's longer per-module help:
//! this slice adopts the dispatch rule and keeps sestante's help wording.
//!
//! Host package `app-portage/gentoolkit-0.8.2` (`equery --version` prints
//! `equery (0.8.2)`); `equery -h belongs` and `equery -h uses` both exit 0 and
//! print the module's help.

mod support;

use std::path::Path;

use support::{on, scratch};

/// The 13 modules and the usage line their help starts with. `keywords` shares
/// `eshowkw`'s usage, exactly as `equery keywords --help` does.
const MODULES: &[(&str, &str)] = &[
    ("belongs", "usage: equery belongs"),
    ("check", "usage: equery check"),
    ("depends", "usage: equery depends"),
    ("depgraph", "usage: equery depgraph"),
    ("files", "usage: equery files"),
    ("has", "usage: equery has"),
    ("hasuse", "usage: equery hasuse"),
    ("keywords", "usage: eshowkw"),
    ("list", "usage: equery list"),
    ("meta", "usage: equery meta"),
    ("size", "usage: equery size"),
    ("uses", "usage: equery uses"),
    ("which", "usage: equery which"),
];

const GLOBAL_USAGE: &str = "usage: equery [-q] [-N] [-C] [-V] <module>";

fn run(root: &Path, args: &[&str]) -> (u8, String, String) {
    let mut v = vec!["equery"];
    v.extend_from_slice(args);
    on(root, &v)
}

#[test]
fn each_module_help_before_the_module_name() {
    let root = scratch("eqh-modules");
    for &(module, usage) in MODULES {
        let (rc, out, err) = run(&root, &["-h", module]);
        assert_eq!(rc, 0, "{module}: {out}{err}");
        assert!(out.starts_with(usage), "{module}: {out:?}");
        assert!(
            !out.starts_with(GLOBAL_USAGE),
            "{module} showed global usage"
        );
    }
}

#[test]
fn long_help_spelling_does_the_same() {
    let root = scratch("eqh-long");
    for &(module, usage) in MODULES {
        let (rc, out, _) = run(&root, &["--help", module]);
        assert_eq!(rc, 0, "{module}");
        assert!(out.starts_with(usage), "{module}: {out:?}");
    }
}

#[test]
fn help_alone_keeps_the_global_usage() {
    let root = scratch("eqh-alone");
    for flag in ["-h", "--help"] {
        let (rc, out, err) = run(&root, &[flag]);
        assert_eq!(rc, 0, "{flag}: {err}");
        assert!(out.starts_with(GLOBAL_USAGE), "{flag}: {out:?}");
    }
}

#[test]
fn other_global_flags_may_precede_the_module() {
    let root = scratch("eqh-flags");
    for args in [
        ["-q", "-h", "belongs"],
        ["-h", "-q", "belongs"],
        ["-h", "-N", "b"],
    ] {
        let (rc, out, err) = run(&root, &args);
        assert_eq!(rc, 0, "{args:?}: {err}");
        assert!(
            out.starts_with("usage: equery belongs"),
            "{args:?}: {out:?}"
        );
    }
}

#[test]
fn a_short_alias_names_the_same_module() {
    let root = scratch("eqh-alias");
    let (rc, out, _) = run(&root, &["-h", "b"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("usage: equery belongs"), "{out:?}");
}

#[test]
fn help_before_an_unknown_module_still_errors() {
    let root = scratch("eqh-unknown");
    let (rc, out, err) = run(&root, &["-h", "nosuch"]);
    assert_eq!(rc, 2);
    assert!(out.is_empty(), "{out:?}");
    assert!(err.contains("nosuch is not a module of equery"), "{err:?}");
}

#[test]
fn help_before_a_module_matches_the_module_own_help() {
    let root = scratch("eqh-same");
    for &(module, _) in MODULES {
        let (_, before, _) = run(&root, &["-h", module]);
        let (_, after, _) = run(&root, &[module, "-h"]);
        assert_eq!(before, after, "{module}");
    }
}
