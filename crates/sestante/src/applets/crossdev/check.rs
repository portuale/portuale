//! `--check`: a read-only report of whether a target's toolchain is installed
//! and usable under the root.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::Command;

use super::DEFAULT_OVERLAY;
use super::plan::{Opts, packages};
use super::tuple::Target;
use crate::common::Common;
use crate::ctx::ReadDb;

/// Reports each expected package, sysroot link and compiler; 0 only when every
/// check passes. A check prints `ok`, `missing` or `broken`, and the
/// `-dumpmachine` run prints `skipped` when the compiler cannot start.
pub(super) fn check(common: &Common, target: &Target, out: &mut dyn Write) -> u8 {
    let mut failed = false;
    check_packages(common, target, out, &mut failed);
    check_links(common, target, out, &mut failed);
    let gcc = super::exec::inside_root_path(&common.root, &format!("usr/bin/{}-gcc", target.tuple));
    let shown = gcc.as_deref().map_or_else(
        || format!("usr/bin/{}-gcc", target.tuple),
        |path| path.display().to_string(),
    );
    if gcc.as_ref().is_some_and(|path| path.is_file()) {
        let _ = writeln!(out, "ok {shown}: exists");
    } else {
        failed = true;
        let _ = writeln!(out, "missing {shown}: not found");
    }
    check_dumpmachine(target, gcc.as_deref(), out, &mut failed);
    u8::from(failed)
}

/// The options `--check` assumes: the plan without the optional extras.
fn default_opts() -> Opts {
    Opts {
        stage: 4,
        stable: false,
        verbose: false,
        ex_gcc: false,
        ex_gdb: false,
        portage: None,
        overlay: DEFAULT_OVERLAY.to_string(),
        versions: Vec::new(),
        init_target: false,
        with_headers: false,
    }
}

/// Every package of the target's plan, looked up in the installed-package
/// database.
fn check_packages(common: &Common, target: &Target, out: &mut dyn Write, failed: &mut bool) {
    let cat = target.category();
    let entries = match ReadDb::open(common).and_then(|db| db.entries()) {
        Ok(entries) => entries,
        Err(e) => {
            *failed = true;
            let _ = writeln!(
                out,
                "missing {cat}: cannot read the installed-package database: {e}"
            );
            return;
        }
    };
    for (pn, ..) in packages(target, &default_opts()) {
        match entries
            .iter()
            .find(|key| key.category == cat && package_name(&key.pf) == pn.as_str())
        {
            Some(key) => {
                let _ = writeln!(out, "ok {cat}/{pn}: {} installed", key.pf);
            }
            None => {
                *failed = true;
                let _ = writeln!(out, "missing {cat}/{pn}: not installed");
            }
        }
    }
}

/// The package name of a `PF` (`binutils-2.42` -> `binutils`).
fn package_name(pf: &str) -> &str {
    for (i, _) in pf.match_indices('-') {
        if pf[i + 1..].starts_with(|c: char| c.is_ascii_digit()) {
            return &pf[..i];
        }
    }
    pf
}

/// The sysroot compatibility links the libc step writes, relative to the root:
/// `(path, target)`. Only the riscv targets have one (`crossdev:1763-1783`).
fn sysroot_links(t: &Target) -> Vec<(String, &'static str)> {
    let (dir, abi, to) = match (t.linux, t.arch.as_str()) {
        (true, "riscv64") => ("lib64", "lp64d", "."),
        (true, "riscv32") => ("lib32", "ilp32d", "../lib"),
        _ => return Vec::new(),
    };
    let base = format!("usr/{}/", t.tuple);
    vec![
        (format!("{base}{dir}/{abi}"), to),
        (format!("{base}usr/{dir}/{abi}"), to),
    ]
}

/// Each sysroot link is a symlink to the expected target.
fn check_links(common: &Common, target: &Target, out: &mut dyn Write, failed: &mut bool) {
    for (rel, want) in sysroot_links(target) {
        let path = common.root.join(&rel);
        let state = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_symlink() => match fs::read_link(&path) {
                Ok(got) if got == Path::new(want) => {
                    let _ = writeln!(out, "ok {} -> {want}", path.display());
                    continue;
                }
                Ok(got) => format!("points to {}, want {want}", got.display()),
                Err(e) => e.to_string(),
            },
            Ok(_) => "exists and is not a symlink".to_string(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let _ = writeln!(out, "missing {}: no such link", path.display());
                *failed = true;
                continue;
            }
            Err(e) => e.to_string(),
        };
        *failed = true;
        let _ = writeln!(out, "broken {}: {state}", path.display());
    }
}

/// `<tuple>-gcc -dumpmachine` names the tuple; a compiler that cannot start
/// is skipped, because the kernel or the host may not run the target's ELF.
fn check_dumpmachine(target: &Target, gcc: Option<&Path>, out: &mut dyn Write, failed: &mut bool) {
    let Some(gcc) = gcc else {
        let _ = writeln!(
            out,
            "skipped {}-gcc -dumpmachine: the compiler path does not resolve inside the root",
            target.tuple
        );
        return;
    };
    let subject = format!("{} -dumpmachine", gcc.display());
    match Command::new(gcc).arg("-dumpmachine").output() {
        Ok(o) if o.status.success() => {
            let got = String::from_utf8_lossy(&o.stdout).trim().to_string();
            if got == target.tuple {
                let _ = writeln!(out, "ok {subject}: {got}");
            } else {
                *failed = true;
                let _ = writeln!(out, "broken {subject}: got {got}");
            }
        }
        Ok(o) => {
            *failed = true;
            let how = o
                .status
                .code()
                .map_or_else(|| "on a signal".to_string(), |c| c.to_string());
            let _ = writeln!(out, "broken {subject}: exited {how}");
        }
        Err(e) => {
            let _ = writeln!(out, "skipped {subject}: cannot run: {e}");
        }
    }
}
