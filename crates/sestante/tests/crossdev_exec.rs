//! `crossdev --execute` drives a fake `portuale`; nothing is built.

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

const TUPLE: &str = "riscv64-unknown-linux-gnu";

/// A scratch root with a fake `portuale` that logs its argv and environment,
/// refuses to run before the configuration is there, and creates the files
/// `verify` expects.
struct Fixture {
    root: PathBuf,
    fake: PathBuf,
    log: PathBuf,
}

fn fixture(name: &str) -> Fixture {
    let root = support::scratch(name);
    let fake = root.join("fake-portuale");
    let log = root.join("fake.log");
    fs::write(
        &fake,
        format!(
            r#"#!/bin/sh
log='{log}'
cfg="${{PORTAGE_CONFIGROOT:?}}"
if [ ! -f "$cfg/etc/portage/repos.conf/crossdev.conf" ]; then
    printf 'config-missing\n' >> "$log"
    exit 9
fi
printf 'root=%s\n' "${{ROOT-}}" >> "$log"
printf 'configroot=%s\n' "${{PORTAGE_CONFIGROOT-}}" >> "$log"
for a in "$@"; do printf 'arg=%s\n' "$a" >> "$log"; done
atom=""
for a in "$@"; do atom="$a"; done
cat="${{atom%%/*}}"
cat="${{cat#=}}"
t="${{cat#cross-}}"
if [ -f "$cfg/etc/portage/package.use/$cat" ]; then
    printf 'use=%s\n' "$(tr '\n' '|' < "$cfg/etc/portage/package.use/$cat")" >> "$log"
fi
printf -- '--\n' >> "$log"
case "$atom" in
    */gcc|*/gcc-*)
        if [ -e "$ROOT/fake-fail-gcc" ]; then
            rm -f "$ROOT/fake-fail-gcc"
            exit 1
        fi
        ;;
esac
[ -e "$ROOT/fake-no-files" ] && exit 0
mkdir -p "$ROOT/usr/bin" "$ROOT/usr/$t/usr/include/linux" \
    "$ROOT/usr/$t/lib64" "$ROOT/usr/$t/lib"
: > "$ROOT/usr/bin/$t-ld"
: > "$ROOT/usr/bin/$t-gcc"
: > "$ROOT/usr/bin/$t-gdb"
: > "$ROOT/usr/$t/usr/include/stdio.h"
: > "$ROOT/usr/$t/usr/include/linux/version.h"
: > "$ROOT/usr/$t/lib64/libc.so.6"
: > "$ROOT/usr/$t/lib/libc.so.6"
exit 0
"#,
            log = log.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    Fixture { root, fake, log }
}

impl Fixture {
    /// Spawns the real binary so `PORTUALE` and a missing `ROOT` reach it.
    fn run(&self, args: &[&str], with_root: bool) -> (u8, String, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_sestante"));
        cmd.arg("crossdev");
        if with_root {
            cmd.arg("--root").arg(&self.root);
        }
        cmd.args(args);
        cmd.env("PORTUALE", &self.fake).env_remove("ROOT");
        let o = cmd.output().unwrap();
        (
            o.status.code().unwrap_or(-1) as u8,
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        )
    }

    /// The blocks the fake logged, one per call: its argv.
    fn calls(&self) -> Vec<Vec<String>> {
        let text = fs::read_to_string(&self.log).unwrap_or_default();
        text.split("--\n")
            .filter(|b| !b.trim().is_empty())
            .map(|b| {
                b.lines()
                    .filter_map(|l| l.strip_prefix("arg="))
                    .map(str::to_string)
                    .collect()
            })
            .collect()
    }

    fn atom<'a>(&self, call: &'a [String]) -> &'a str {
        call.last().map(String::as_str).unwrap_or("")
    }
}

#[test]
fn execute_honours_the_stage_limit() {
    let f = fixture("crossdev-exec-stage");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute", "-s1", "--with-headers"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let atoms: Vec<String> = f.calls().iter().map(|c| f.atom(c).to_string()).collect();
    assert_eq!(
        atoms,
        [
            "cross-riscv64-unknown-linux-gnu/binutils",
            "cross-riscv64-unknown-linux-gnu/linux-headers",
            "cross-riscv64-unknown-linux-gnu/glibc",
            "cross-riscv64-unknown-linux-gnu/gcc",
        ]
    );
}

#[test]
fn execute_refuses_the_live_root_without_the_flag() {
    let f = fixture("crossdev-exec-live");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], false);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(
        err.contains("--i-know-this-writes-the-live-system"),
        "{err}"
    );
    assert!(!f.log.exists(), "the fake was called: {err}");
}

#[test]
fn execute_writes_the_config_before_the_first_merge() {
    let f = fixture("crossdev-exec-config");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let log = fs::read_to_string(&f.log).unwrap();
    assert!(!log.contains("config-missing"), "{log}");
    let categories = f.root.join("var/db/repos/crossdev/profiles/categories");
    assert_eq!(
        fs::read_to_string(categories).unwrap(),
        "cross-riscv64-unknown-linux-gnu\n"
    );
    assert!(
        f.root
            .join("etc/portage/repos.conf/crossdev.conf")
            .is_file()
    );
}

#[test]
fn execute_passes_root_and_configroot_to_portuale() {
    let f = fixture("crossdev-exec-env");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute", "--gcc", "13.2.0"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let log = fs::read_to_string(&f.log).unwrap();
    let root = f.root.display().to_string();
    assert!(log.lines().any(|l| l == format!("root={root}")), "{log}");
    assert!(
        log.lines().any(|l| l == format!("configroot={root}")),
        "{log}"
    );
    let calls = f.calls();
    let first = &calls[0];
    assert_eq!(
        first.first().map(String::as_str),
        Some("emerge"),
        "{first:?}"
    );
    assert_eq!(
        first.get(1).map(String::as_str),
        Some("--oneshot"),
        "{first:?}"
    );
    assert!(
        calls.iter().any(|c| c
            .iter()
            .any(|a| a == "=cross-riscv64-unknown-linux-gnu/gcc-13.2.0*")),
        "{calls:?}"
    );
}

#[test]
fn execute_refuses_a_bad_tuple() {
    let f = fixture("crossdev-exec-bad");
    let (rc, out, err) = f.run(&["-t", "foo-unknown-linux-gnu", "--execute"], true);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(err.contains("unknown architecture 'foo'"), "{err}");
    assert!(!f.log.exists());
}

/// The marker the run leaves: one finished step name per line.
fn marker(f: &Fixture) -> PathBuf {
    f.root
        .join("var/lib/sestante/crossdev")
        .join(format!("{TUPLE}.done"))
}

#[test]
fn execute_resumes_after_a_failed_step() {
    let f = fixture("crossdev-exec-resume");
    fs::write(f.root.join("fake-fail-gcc"), "").unwrap();
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(
        err.contains("crossdev: step gcc-stage1 failed (status 1)"),
        "{err}"
    );
    assert!(err.contains("run --execute again"), "{err}");
    assert_eq!(fs::read_to_string(marker(&f)).unwrap(), "binutils\n");
    let first = f.calls().len();

    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let second: Vec<String> = f.calls()[first..]
        .iter()
        .map(|c| f.atom(c).to_string())
        .collect();
    assert!(
        !second.iter().any(|a| a.ends_with("/binutils")),
        "binutils was built again: {second:?}"
    );
    assert_eq!(
        second,
        [
            "cross-riscv64-unknown-linux-gnu/gcc",
            "cross-riscv64-unknown-linux-gnu/linux-headers",
            "cross-riscv64-unknown-linux-gnu/glibc",
            "cross-riscv64-unknown-linux-gnu/gcc",
        ]
    );
    assert_eq!(
        fs::read_to_string(marker(&f)).unwrap(),
        "binutils\ngcc-stage1\nlinux-headers-stage1\nlibc\ngcc-stage2\n"
    );
}

#[test]
fn execute_builds_every_step_in_order() {
    for (name, extra, names) in [
        (
            "crossdev-exec-order",
            &[][..],
            &[
                "binutils",
                "gcc-stage1",
                "linux-headers-stage1",
                "libc",
                "gcc-stage2",
            ][..],
        ),
        (
            "crossdev-exec-order-headers",
            &["--with-headers"][..],
            &[
                "binutils",
                "linux-headers",
                "libc-headers",
                "gcc-stage1",
                "linux-headers-stage1",
                "libc",
                "gcc-stage2",
            ][..],
        ),
    ] {
        let f = fixture(name);
        let mut args = vec!["-t", TUPLE, "--execute"];
        args.extend(extra.iter().copied());
        let (rc, out, err) = f.run(&args, true);
        assert_eq!(rc, 0, "{name}: {out}{err}");

        let mut planned_args = vec!["crossdev", "-t", TUPLE];
        planned_args.extend(extra.iter().copied());
        let (rc, plan, _) = support::on(&f.root, &planned_args);
        assert_eq!(rc, 0, "{name}: {plan}");
        let planned: Vec<&str> = plan
            .lines()
            .filter(|l| l.starts_with("stage "))
            .map(|l| {
                l.split_whitespace()
                    .find(|w| w.trim_start_matches('=').starts_with("cross-"))
                    .unwrap()
            })
            .collect();
        let built: Vec<String> = f.calls().iter().map(|c| f.atom(c).to_string()).collect();
        assert_eq!(
            built, planned,
            "{name}: the fake was not called in plan order"
        );
        assert_eq!(
            fs::read_to_string(marker(&f)).unwrap(),
            format!("{}\n", names.join("\n")),
            "{name}: the marker is not the finished steps in order"
        );
        if extra.is_empty() {
            let log = fs::read_to_string(&f.log).unwrap();
            let cat = format!("cross-{TUPLE}");
            assert!(
                log.contains(&format!(
                    "{cat}/gcc -sanitize -vtv -objc -objc++ -objc-gc -vtv -fortran -d -go -jit -cxx -openmp -sanitize -zstd -zlib|"
                )),
                "{name}: gcc stage 1 did not get its USE line: {log}"
            );
            assert!(
                log.contains(&format!("{cat}/glibc static-libs -libraries|")),
                "{name}: the libc did not get its USE line: {log}"
            );
            assert!(
                log.contains(&format!(
                    "{cat}/gcc -sanitize -vtv -objc -objc++ -objc-gc -vtv -sanitize|"
                )),
                "{name}: gcc stage 2 did not get its USE line: {log}"
            );
        }
    }
}

#[test]
fn execute_verify_failure_stops_the_run() {
    let f = fixture("crossdev-exec-verify");
    fs::write(f.root.join("fake-no-files"), "").unwrap();
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(err.contains("step binutils failed"), "{err}");
    assert!(err.contains(&format!("usr/bin/{TUPLE}-ld")), "{err}");
    assert!(err.contains("run --execute again"), "{err}");
    assert_eq!(f.calls().len(), 1, "{:?}", f.calls());
    assert!(!marker(&f).exists(), "a failed step was recorded as done");
}
