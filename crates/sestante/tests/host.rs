//! `--host`: the applet runs through `ssh` and its output and exit status come back.
//! A stub `ssh` that runs the remote command locally stands in for a real host.
//!
//! `--host` is sestante's own (plan §2), not an original option; the
//! never-fall-back rule is the owner decision recorded in
//! `LLM/code-notes/sestante/host.md`.

use std::fs;
use std::os::unix::fs::PermissionsExt;

mod support;

fn stub(name: &str, body: &str) -> String {
    let dir = support::scratch(name);
    let p = dir.join("ssh");
    fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p.to_str().unwrap().to_string()
}

fn run(args: &[&str]) -> (u8, String, String) {
    let argv: Vec<std::ffi::OsString> = std::iter::once("sestante")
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

// One test: the stub is chosen through process-wide environment variables.
/// The remote answer is relayed unchanged and its exit status becomes ours;
/// a connection failure exits 255 and never falls back to a local query
/// (plan §1.4 and §2: `--host` is portuale's own, and the safety rule is the
/// owner decision in `LLM/code-notes/sestante/host.md`).
#[test]
fn the_remote_answer_is_relayed_and_failures_never_fall_back() {
    let root = support::scratch("host-root");
    support::entry(&root, "sys-apps", "sed-4.10-r1", "0", "", &[]);
    let r = root.to_str().unwrap();

    // Skips `-o BatchMode=yes -- HOST`, then runs the quoted command line.
    // SAFETY: this is the only test of the file, so nothing else reads the environment.
    unsafe {
        std::env::set_var("SESTANTE_SSH", stub("host-ok", "shift 4; eval \"$1\""));
        std::env::set_var("SESTANTE_REMOTE", env!("CARGO_BIN_EXE_sestante"));
    }
    let (rc, out, _) = run(&["qlist", "--host=box", "--root", r, "-I"]);
    assert_eq!((rc, out.as_str()), (0, "sys-apps/sed\n"));
    let (rc, _, _) = run(&["qlist", "--host", "box", "--root", r, "-I", "nosuchpkg"]);
    assert_eq!(rc, 1, "the remote exit status is relayed");

    unsafe {
        std::env::set_var(
            "SESTANTE_SSH",
            stub("host-down", "echo refused >&2; exit 255"),
        );
    }
    let (rc, out, err) = run(&["qlist", "--host=box", "--root", r, "-I"]);
    assert_eq!(rc, 255);
    assert!(out.is_empty(), "no local answer: {out}");
    assert!(err.contains("cannot reach host box"), "{err}");

    unsafe {
        std::env::set_var("SESTANTE_SSH", "/nonexistent/ssh");
    }
    assert_eq!(run(&["qlist", "--host=box", "-I"]).0, 255);
    assert_eq!(run(&["qlist", "--host"]).0, 2);
}
