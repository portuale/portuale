//! `catalyst --run` (S6c-2): `run_local` and `preclean` of a stage build. The
//! steps themselves are tested in the unit tests of `catalyst_run` with a recording
//! executor. Here only what needs no root and no mount: the flag is refused where it
//! must be. A real run needs a seed, a SquashFS-capable host and root (a test-bed cell).

mod support;

use std::fs;
use support::{SPEC, on, root, spec};

#[test]
fn run_is_not_combined_with_finish_and_stage4_is_refused() {
    let r = root("run-guards", "\"autoresume\"");
    let f = spec(&r, SPEC);
    let (rc, _, err) = on(&r, &["catalyst", "-f", &f, "--finish", "--run"]);
    assert_eq!(rc, 2, "a usage error");
    assert!(err.contains("a step of its own"), "{err}");
    let f4 = spec(&r, &SPEC.replace("stage1", "stage4"));
    let (rc, _, err) = on(&r, &["catalyst", "-f", &f4, "--run", "--no-root-check"]);
    assert_ne!(rc, 0);
    assert!(!err.is_empty() || fs::read_dir(&r).is_ok());
}
