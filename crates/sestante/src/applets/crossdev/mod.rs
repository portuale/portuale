//! `crossdev`: validate a target tuple, plan a cross toolchain, and with
//! `--execute` build it by calling `portuale` once per step. `--init-overlay`
//! writes the overlay skeleton under `--root`.

mod exec;
mod overlay;
mod plan;
mod tuple;

use std::io::Write;
use std::path::{Component, Path};

use super::args;
use super::common::portuale_binary;
use crate::common::{Common, Output};
use exec::{ExecEnv, run_steps};
use overlay::init_overlay;
use plan::{Opts, plan, render, show_cfg};
use tuple::parse_tuple;

const USAGE: &str = "usage: crossdev -t TUPLE [-S] [-v] [-P OPTS] [-s0..-s4] [--init-target] \
     [--show-target-cfg] [--ex-gcc] [--ex-gdb] [--binutils V] [--gcc V] [--libc V] [--kernel V] \
     [--gdb V] [-O DIR] [--init-overlay] [--execute] [--with-headers] \
     [--i-know-this-writes-the-live-system]";
const WITH_VALUE: &[&str] = &[
    "t",
    "target",
    "P",
    "portage",
    "O",
    "ov-output",
    "binutils",
    "gcc",
    "libc",
    "kernel",
    "gdb",
];
const KNOWN: &[&str] = &[
    "t",
    "target",
    "S",
    "stable",
    "v",
    "verbose",
    "P",
    "portage",
    "C",
    "clean",
    "s",
    "0",
    "1",
    "2",
    "3",
    "4",
    "stage0",
    "stage1",
    "stage2",
    "stage3",
    "stage4",
    "init-target",
    "show-target-cfg",
    "ex-gcc",
    "ex-gdb",
    "binutils",
    "gcc",
    "libc",
    "kernel",
    "gdb",
    "o",
    "O",
    "ov-output",
    "init-overlay",
    "execute",
    "with-headers",
    "i-know-this-writes-the-live-system",
    "h",
    "help",
];
const DEFAULT_OVERLAY: &str = "/var/db/repos/crossdev";
const OVERLAY_NAME: &str = "crossdev";
const MAIN_TREE: &str = "/var/db/repos/gentoo";
const LAYOUT_CONF: &str = "masters = gentoo\nthin-manifests = true\n";

/// Runs `crossdev`; 0 on a plan (or a finished `--init-overlay`), 1 when the
/// overlay could not be written, 2 for usage errors and refused actions.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "crossdev: {msg}");
        crate::EXIT_ERROR
    };
    let p = match args::parse(argv, WITH_VALUE) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of crossdev"));
    }
    if !p.pos.is_empty() {
        return fail(err, &format!("unexpected argument {}\n{USAGE}", p.pos[0]));
    }
    if p.has(&["C", "clean"]) {
        return fail(err, "-C (clean) is not done: nothing is removed");
    }
    let execute = p.has(&["execute"]);
    if execute && is_live_root(&common.root) && !p.has(&["i-know-this-writes-the-live-system"]) {
        return fail(
            err,
            "refusing to write the live system: give --root (or ROOT), or pass \
             --i-know-this-writes-the-live-system",
        );
    }
    let Some(tuple) = p.value(&["t", "target"]) else {
        return fail(err, &format!("a target is needed (-t TUPLE)\n{USAGE}"));
    };
    let target = match parse_tuple(tuple) {
        Ok(t) => t,
        Err(e) => return fail(err, &e),
    };
    let opts = match options(&p) {
        Ok(o) => o,
        Err(e) => return fail(err, &e),
    };
    let json_out = common.output == Output::Json;
    if p.has(&["show-target-cfg"]) {
        show_cfg(&target, &opts, json_out, out);
        return 0;
    }
    let steps = plan(&target, &opts);
    if !execute {
        for s in &steps {
            if s.stage <= opts.stage {
                let _ = writeln!(out, "{}", render(s, json_out));
            }
        }
    }
    if p.has(&["init-overlay"]) {
        let rc = init_overlay(common, &target, &opts, out, err);
        if rc != 0 {
            return rc;
        }
    }
    if execute {
        let Some(portuale) = portuale_binary() else {
            return fail(
                err,
                "no portuale binary found (set PORTUALE or put portuale in PATH)",
            );
        };
        let env = ExecEnv {
            root: common.root.clone(),
            portuale,
        };
        return match run_steps(&env, &steps, opts.stage, out) {
            Ok(()) => 0,
            Err(f) => {
                match (f.status, f.detail.is_empty()) {
                    (Some(n), _) => {
                        let _ = writeln!(
                            err,
                            "crossdev: step {} failed (status {n}); fix it and run --execute again",
                            f.step
                        );
                    }
                    (None, false) => {
                        let _ = writeln!(
                            err,
                            "crossdev: step {} failed: {}; fix it and run --execute again",
                            f.step, f.detail
                        );
                    }
                    (None, true) => {
                        let _ = writeln!(
                            err,
                            "crossdev: step {} failed; fix it and run --execute again",
                            f.step
                        );
                    }
                }
                1
            }
        };
    }
    0
}

/// True when `root` is the live system.
fn is_live_root(root: &Path) -> bool {
    root == Path::new("/") || std::fs::canonicalize(root).is_ok_and(|p| p == Path::new("/"))
}

/// Reads the stage, selectors, overlay directory and flags.
fn options(p: &args::Parsed) -> Result<Opts, String> {
    let digit = ["0", "1", "2", "3", "4"]
        .into_iter()
        .rfind(|d| p.has(&[d, &format!("stage{d}")]));
    if p.has(&["s"]) && digit.is_none() {
        return Err("-s needs a stage digit, as in -s4".to_string());
    }
    let stage = digit.map_or(4, |d| d.parse().unwrap_or(4));
    let mut versions = Vec::new();
    for (opt, pn) in [
        ("binutils", "binutils"),
        ("gcc", "gcc"),
        ("libc", "libc"),
        ("kernel", "linux-headers"),
        ("gdb", "gdb"),
    ] {
        if let Some(v) = p.value(&[opt]) {
            if v == "latest" {
                continue;
            }
            let fine = !v.is_empty()
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
            if !fine {
                return Err(format!("--{opt} {v}: not a version"));
            }
            versions.push((pn, v.to_string()));
        }
    }
    let overlay = p
        .value(&["O", "ov-output"])
        .unwrap_or(DEFAULT_OVERLAY)
        .to_string();
    let path = Path::new(&overlay);
    if !path.is_absolute()
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(format!(
            "{overlay}: the overlay directory must be an absolute path without . or .."
        ));
    }
    Ok(Opts {
        stage,
        stable: p.has(&["S", "stable"]),
        verbose: p.has(&["v", "verbose"]),
        ex_gcc: p.has(&["ex-gcc"]),
        ex_gdb: p.has(&["ex-gdb"]),
        portage: p.value(&["P", "portage"]).map(str::to_string),
        overlay: overlay.trim_end_matches('/').to_string(),
        versions,
        init_target: p.has(&["init-target"]),
        with_headers: p.has(&["with-headers"]),
    })
}
