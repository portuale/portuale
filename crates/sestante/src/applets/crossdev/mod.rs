//! `crossdev`: validate a target tuple, plan a cross toolchain, and with
//! `--execute` build it by calling `portuale` once per step. `--init-overlay`
//! writes the overlay skeleton under `--root`; `--clean` removes what the
//! build left; `--check` reports whether it is healthy.

mod abi;
mod check;
mod clean;
mod exec;
mod overlay;
mod plan;
mod spec;
mod tuple;

use std::io::Write;
use std::path::{Component, Path};

use super::args;
use super::common::portuale_binary;
use crate::common::{Common, Output};
use check::check;
use clean::clean;
use exec::{ExecEnv, run_steps};
use overlay::init_overlay;
use plan::{Opts, Step, plan, render, show_cfg};
use spec::Spec;
use tuple::parse_tuple;

const USAGE: &str = "usage: crossdev -t TUPLE [-S] [-v] [-P OPTS] [-s0..-s4] [--init-target] \
     [--show-target-cfg] [--ex-gcc] [--ex-gdb] [--binutils V] [--gcc V] [--libc V] [--kernel V] \
     [--gdb V] [-O DIR] [--init-overlay] [--execute] [--check] [--spec PATH] \
     [--with-headers] [--i-know-this-writes-the-live-system]\n\
     crossdev -C TUPLE [--yes] [-O DIR] [--i-know-this-writes-the-live-system]";
const WITH_VALUE: &[&str] = &[
    "t",
    "target",
    "C",
    "clean",
    "P",
    "portage",
    "O",
    "ov-output",
    "binutils",
    "gcc",
    "libc",
    "kernel",
    "gdb",
    "spec",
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
    "check",
    "spec",
    "yes",
    "with-headers",
    "i-know-this-writes-the-live-system",
    "h",
    "help",
];
const DEFAULT_OVERLAY: &str = "/var/db/repos/crossdev";
const OVERLAY_NAME: &str = "crossdev";
const MAIN_TREE: &str = "/var/db/repos/gentoo";
const LAYOUT_CONF: &str = "masters = gentoo\nthin-manifests = true\n";

/// Runs `crossdev`; 0 on a plan (or a finished `--init-overlay`, `--execute`,
/// `--check` or `--clean`), 1 when a write, step, check or removal fails, 2 for
/// usage errors, refusals and the host's own tuple.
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
    if p.has(&["C", "clean"]) && p.has(&["t", "target"]) {
        return fail(
            err,
            "give the tuple to either -t TUPLE or -C TUPLE, not both",
        );
    }
    let execute = p.has(&["execute"]);
    let cleaning = p.has(&["C", "clean"]);
    let spec = match read_spec(&p) {
        Ok(s) => s,
        Err(e) => return fail(err, &e),
    };
    if (execute || cleaning)
        && is_live_root(&common.root)
        && !p.has(&["i-know-this-writes-the-live-system"])
    {
        return fail(
            err,
            "refusing to write the live system: give --root (or ROOT), or pass \
             --i-know-this-writes-the-live-system",
        );
    }
    let Some(tuple) = p
        .value(&["t", "target"])
        .or_else(|| p.value(&["C", "clean"]))
        .or_else(|| spec.as_ref().and_then(|s| s.target.as_deref()))
    else {
        return fail(
            err,
            &format!("a target is needed (-t TUPLE, -C TUPLE or a spec's TARGET)\n{USAGE}"),
        );
    };
    let target = match parse_tuple(tuple) {
        Ok(t) => t,
        Err(e) => return fail(err, &e),
    };
    let mut opts = match options(&p, spec.as_ref()) {
        Ok(o) => o,
        Err(e) => return fail(err, &e),
    };
    // A disposable root has no headers to build against, so its run builds
    // them; a plan and the live root keep the explicit flag.
    if execute && !is_live_root(&common.root) && opts.stage >= 1 {
        opts.with_headers = true;
    }
    let json_out = common.output == Output::Json;
    if p.has(&["check"]) {
        return check(common, &target, out);
    }
    if p.has(&["show-target-cfg"]) {
        show_cfg(&target, &opts, json_out, out);
        return 0;
    }
    let steps = plan(&target, &opts);
    if cleaning {
        let Some(chost) = host_chost(&common.root) else {
            return fail(
                err,
                "cannot read the host CHOST under --root; refusing to clean",
            );
        };
        if chost == target.tuple {
            return fail(
                err,
                &format!("refusing to remove the host's own toolchain ({chost})"),
            );
        }
        let Some(env) = exec_env(common, &opts, &steps, json_out) else {
            return fail(
                err,
                "no portuale binary found (set PORTUALE or put portuale in PATH)",
            );
        };
        return match clean(&env, &target, p.has(&["yes"]), out) {
            Ok(()) => 0,
            Err(e) => {
                let _ = writeln!(err, "crossdev: {e}");
                1
            }
        };
    }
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
        let Some(env) = exec_env(common, &opts, &steps, json_out) else {
            return fail(
                err,
                "no portuale binary found (set PORTUALE or put portuale in PATH)",
            );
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

/// The execution context for `--execute`/`--clean`: the root, the child
/// binary and the plan's emerge steps. `None` when `portuale` is missing.
fn exec_env(common: &Common, opts: &Opts, steps: &[Step], json: bool) -> Option<ExecEnv> {
    Some(ExecEnv {
        root: common.root.clone(),
        portuale: portuale_binary()?,
        emerge: steps
            .iter()
            .filter(|s| s.kind == "emerge")
            .map(|s| (s.name.to_string(), s.path.clone()))
            .collect(),
        overlay: opts.overlay.clone(),
        json,
    })
}

/// The `CHOST` of the system under `root`, from the settings Portage reads.
fn host_chost(root: &Path) -> Option<String> {
    super::useflags::profile_config(root)
        .other_vars
        .get("CHOST")
        .filter(|c| !c.is_empty())
        .cloned()
}

/// True when `root` is the live system.
fn is_live_root(root: &Path) -> bool {
    root == Path::new("/") || std::fs::canonicalize(root).is_ok_and(|p| p == Path::new("/"))
}

/// Reads and parses the file `--spec` names, if the option was given.
fn read_spec(p: &args::Parsed) -> Result<Option<Spec>, String> {
    let Some(path) = p.value(&["spec"]) else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    spec::parse(&text)
        .map(Some)
        .map_err(|e| format!("{path}: {e}"))
}

/// True for a version selector the CLI accepts.
fn version_ok(v: &str) -> bool {
    !v.is_empty()
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-')
}

/// Reads the stage, selectors, overlay directory and flags. A flag the user
/// passed wins over the spec file; an absent flag leaves the spec's value.
fn options(p: &args::Parsed, spec: Option<&Spec>) -> Result<Opts, String> {
    let digit = ["0", "1", "2", "3", "4"]
        .into_iter()
        .rfind(|d| p.has(&[d, &format!("stage{d}")]));
    if p.has(&["s"]) && digit.is_none() {
        return Err("-s needs a stage digit, as in -s4".to_string());
    }
    let stage = digit
        .map(|d| d.parse().unwrap_or(4))
        .or_else(|| spec.and_then(|s| s.stage))
        .unwrap_or(4);
    let mut versions = Vec::new();
    for (opt, pn) in [
        ("binutils", "binutils"),
        ("gcc", "gcc"),
        ("libc", "libc"),
        ("kernel", "linux-headers"),
        ("gdb", "gdb"),
    ] {
        let value = if p.has(&[opt]) {
            p.value(&[opt])
        } else {
            spec.and_then(|s| s.version(pn))
        };
        if let Some(v) = value {
            if v == "latest" {
                continue;
            }
            if !version_ok(v) {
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
