//! `crossdev --execute` and `--clean` drive a fake `portuale`; nothing is
//! built.

mod support;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

const TUPLE: &str = "riscv64-unknown-linux-gnu";

/// A scratch root with a fake `portuale` that logs its argv and environment,
/// refuses to run before the configuration is there, and creates the files
/// `verify` expects. The root also carries the Portage settings `--clean`
/// reads its host `CHOST` from.
struct Fixture {
    root: PathBuf,
    fake: PathBuf,
    log: PathBuf,
}

fn fixture(name: &str) -> Fixture {
    let root = support::scratch(name);
    let fake = root.join("fake-portuale");
    let log = root.join("fake.log");
    let repo = root.join("var/db/repos/scratch");
    fs::create_dir_all(repo.join("profiles")).unwrap();
    fs::write(repo.join("profiles/repo_name"), "scratch\n").unwrap();
    let conf = root.join("etc/portage/repos.conf");
    fs::create_dir_all(&conf).unwrap();
    fs::write(
        conf.join("scratch.conf"),
        format!(
            "[DEFAULT]\nmain-repo = scratch\n\n[scratch]\nlocation = {}\n",
            repo.display()
        ),
    )
    .unwrap();
    fs::write(
        root.join("etc/portage/make.conf"),
        "CHOST=\"x86_64-pc-linux-gnu\"\n",
    )
    .unwrap();
    fs::write(
        &fake,
        format!(
            r#"#!/bin/sh
log='{log}'
cfg="${{PORTAGE_CONFIGROOT:?}}"
atom=""
for a in "$@"; do atom="$a"; done
if [ "$atom" = "--regen" ]; then
    printf 'regen root=%s configroot=%s config=%s\n' "${{ROOT-}}" "${{PORTAGE_CONFIGROOT-}}" \
        "$([ -f "$cfg/etc/portage/repos.conf/crossdev.conf" ] && echo yes || echo no)" >> '{log}.regen'
    [ -e "$ROOT/fake-fail-regen" ] && exit 1
    exit 0
fi
cat="${{atom%%/*}}"
cat="${{cat#=}}"
t="${{cat#cross-}}"
if [ ! -f "$cfg/etc/portage/repos.conf/crossdev.conf" ]; then
    printf 'config-missing\n' >> "$log"
    exit 9
fi
if [ -e "$ROOT/fake-check-config" ]; then
    for f in "repos.conf/crossdev.conf" "package.accept_keywords/$cat" \
        "package.mask/$cat" "package.use/$cat"; do
        if [ ! -f "$cfg/etc/portage/$f" ]; then
            printf 'config-missing=%s\n' "$f" >> "$log"
            exit 9
        fi
    done
    if ! grep -qx "$cat" "$ROOT/var/db/repos/crossdev/profiles/categories"; then
        printf 'categories-missing\n' >> "$log"
        exit 9
    fi
fi
if [ -e "$ROOT/fake-check-env" ]; then
    for pn in binutils linux-headers gcc glibc; do
        if [ ! -f "$cfg/etc/portage/env/$cat/$pn.conf" ] \
            || ! grep -qx "$cat/$pn $cat/$pn.conf" "$cfg/etc/portage/package.env/$cat"; then
            printf 'env-missing=%s\n' "$pn" >> "$log"
            exit 9
        fi
    done
fi
printf 'root=%s\n' "${{ROOT-}}" >> "$log"
printf 'configroot=%s\n' "${{PORTAGE_CONFIGROOT-}}" >> "$log"
for a in "$@"; do printf 'arg=%s\n' "$a" >> "$log"; done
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
if [ ! -e "$ROOT/fake-no-gcc-bin" ]; then
    : > "$ROOT/usr/bin/$t-gcc"
fi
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
        cmd.env("PORTUALE", &self.fake)
            .env_remove("ROOT")
            .env_remove("CHOST");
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

fn regen_log(f: &Fixture) -> Vec<String> {
    let path = PathBuf::from(format!("{}.regen", f.log.display()));
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn execute_writes_the_md5_cache_once_before_the_first_merge() {
    let f = fixture("exec-md5-cache");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let root = f.root.display();
    assert_eq!(
        regen_log(&f),
        vec![format!("regen root={root} configroot={root} config=yes")],
        "one regen, with the configuration already written"
    );
}

#[test]
fn a_failed_md5_cache_write_does_not_stop_the_steps() {
    let f = fixture("exec-md5-cache-fails");
    fs::write(f.root.join("fake-fail-regen"), "").unwrap();
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute", "-s0"], true);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(err.contains("emerge --regen failed"), "{err}");
    assert!(fs::read_to_string(&f.log).unwrap().contains("binutils"));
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
    // The fake refuses its first call unless every Focus 6 file is there.
    fs::write(f.root.join("fake-check-config"), "").unwrap();
    let cat = format!("cross-{TUPLE}");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute", "--gcc", "13.2.0"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let log = fs::read_to_string(&f.log).unwrap();
    assert!(!log.contains("config-missing"), "{log}");
    assert!(!log.contains("categories-missing"), "{log}");
    for rel in [
        "repos.conf/crossdev.conf".to_string(),
        format!("package.accept_keywords/{cat}"),
        format!("package.mask/{cat}"),
        format!("package.use/{cat}"),
    ] {
        assert!(
            f.root.join("etc/portage").join(&rel).is_file(),
            "{rel} is missing after the run"
        );
    }
    let categories = f.root.join("var/db/repos/crossdev/profiles/categories");
    assert_eq!(fs::read_to_string(categories).unwrap(), format!("{cat}\n"));
    // The child reads this file on the host, and a repo `location` is
    // host-absolute, so it must name the overlay under the root.
    let repos = fs::read_to_string(f.root.join("etc/portage/repos.conf/crossdev.conf")).unwrap();
    let overlay = f.root.join("var/db/repos/crossdev");
    assert!(
        repos.contains(&format!("location = {}", overlay.display())),
        "the repos.conf location does not name the root's overlay: {repos}"
    );
}

/// A run whose configuration path leaves the root fails before any fake call
/// and leaves the outside directory untouched.
fn refused_config_escape(f: &Fixture, outside: &Path) {
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(
        err.contains("leaves the root"),
        "the refusal is not the root-escape one: {err}"
    );
    assert!(!f.log.exists(), "the fake was called: {err}");
    assert_eq!(
        fs::read_dir(outside).unwrap().count(),
        0,
        "something was written outside the root"
    );
}

#[test]
fn execute_refuses_a_config_path_outside_the_root() {
    // A symlinked `etc/portage` covers the config write sites.
    let f = fixture("crossdev-exec-config-escape");
    let outside = support::scratch("crossdev-exec-config-outside");
    fs::remove_dir_all(f.root.join("etc/portage")).unwrap();
    symlink(&outside, f.root.join("etc/portage")).unwrap();
    refused_config_escape(&f, &outside);

    // A symlinked overlay covers the `profiles/categories` read.
    let f = fixture("crossdev-exec-categories-escape");
    let outside = support::scratch("crossdev-exec-categories-outside");
    assert!(f.root.join("var/db/repos").is_dir());
    symlink(&outside, f.root.join("var/db/repos/crossdev")).unwrap();
    refused_config_escape(&f, &outside);
}

#[test]
fn execute_refuses_a_symlinked_package_use() {
    let f = fixture("crossdev-exec-use-symlink");
    let outside = support::scratch("crossdev-exec-use-outside");
    let use_dir = f.root.join("etc/portage/package.use");
    fs::create_dir_all(&use_dir).unwrap();
    symlink(&outside, use_dir.join(format!("cross-{TUPLE}"))).unwrap();

    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(err.contains("is a symlink"), "{err}");
    assert!(!f.log.exists(), "the fake was called: {err}");
    assert_eq!(
        fs::read_dir(&outside).unwrap().count(),
        0,
        "something was written outside the root"
    );
}

#[test]
fn use_rewrite_keeps_other_packages() {
    let f = fixture("crossdev-exec-use-keep");
    let cat = format!("cross-{TUPLE}");
    let use_dir = f.root.join("etc/portage/package.use");
    fs::create_dir_all(&use_dir).unwrap();
    fs::write(use_dir.join(&cat), "other/pkg foo\n").unwrap();

    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute", "-s0"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let text = fs::read_to_string(use_dir.join(&cat)).unwrap();
    assert!(text.contains("other/pkg foo"), "{text}");
    let log = fs::read_to_string(&f.log).unwrap();
    assert!(
        f.calls()
            .iter()
            .any(|c| f.atom(c) == format!("{cat}/binutils")),
        "the binutils call is missing: {log}"
    );
    assert!(
        log.contains("use=other/pkg foo|"),
        "the binutils call did not see the kept line: {log}"
    );
}

#[test]
fn execute_accepts_a_pinned_binutils() {
    let f = fixture("crossdev-exec-pinned-binutils");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--binutils", "2.40", "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        f.calls()
            .iter()
            .any(|c| f.atom(c) == "=cross-riscv64-unknown-linux-gnu/binutils-2.40*"),
        "the pinned atom did not reach the fake: {:?}",
        f.calls()
    );
}

#[test]
fn execute_uses_nodeps_in_a_disposable_root() {
    let f = fixture("crossdev-exec-nodeps");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute", "-s1", "--with-headers"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let calls = f.calls();
    let log = fs::read_to_string(&f.log).unwrap();
    // The original runs on `/`, where the build dependencies are already
    // installed; a disposable root's VDB is empty, so every child needs
    // `--nodeps` or it would merge the host's dependency tree there.
    for call in &calls {
        assert_eq!(
            call.get(1).map(String::as_str),
            Some("--oneshot"),
            "{call:?}"
        );
        assert_eq!(
            call.iter().filter(|a| *a == "--nodeps").count(),
            1,
            "not exactly one --nodeps before the step's own options: {call:?}"
        );
        assert_eq!(
            call.get(2).map(String::as_str),
            Some("--nodeps"),
            "{call:?}"
        );
    }
    let binutils = calls
        .iter()
        .find(|c| f.atom(c) == "cross-riscv64-unknown-linux-gnu/binutils")
        .unwrap_or_else(|| panic!("the binutils call is missing: {log}"));
    assert!(
        binutils.iter().any(|a| a == "--nodeps"),
        "the binutils call has no --nodeps: {binutils:?}"
    );
}

#[test]
fn execute_verify_checks_the_gcc_binary() {
    let f = fixture("crossdev-exec-verify-gcc");
    fs::write(f.root.join("fake-no-gcc-bin"), "").unwrap();
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(err.contains("step gcc-stage1 failed"), "{err}");
    assert!(err.contains(&format!("usr/bin/{TUPLE}-gcc")), "{err}");
    assert_eq!(
        fs::read_to_string(marker(&f)).unwrap(),
        "binutils\nlinux-headers\nlibc-headers\n"
    );
    assert!(!f.root.join(format!("usr/bin/{TUPLE}-gcc")).exists());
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
    assert_eq!(
        fs::read_to_string(marker(&f)).unwrap(),
        "binutils\nlinux-headers\nlibc-headers\n"
    );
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
        "binutils\nlinux-headers\nlibc-headers\ngcc-stage1\nlinux-headers-stage1\nlibc\ngcc-stage2\n"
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
                "linux-headers",
                "libc-headers",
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

        // A disposable root's run implies the header steps, so its plan is
        // the one printed with the flag.
        let mut planned_args = vec!["crossdev", "-t", TUPLE, "--with-headers"];
        planned_args.extend(extra.iter().copied().filter(|a| *a != "--with-headers"));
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

/// The `--unmerge` atoms the fake saw, in order.
fn unmerges(f: &Fixture) -> Vec<String> {
    f.calls()
        .iter()
        .filter(|c| c.iter().any(|a| a == "--unmerge"))
        .map(|c| f.atom(c).to_string())
        .collect()
}

#[test]
fn clean_without_yes_only_lists() {
    let f = fixture("crossdev-clean-list");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let built = f.calls().len();

    let (rc, out, err) = f.run(&["-C", TUPLE], true);
    assert_eq!(rc, 0, "{out}{err}");
    for pn in ["gcc", "glibc", "linux-headers", "binutils"] {
        assert!(
            out.contains(&format!("cross-{TUPLE}/{pn}")),
            "{pn} is not listed: {out}"
        );
    }
    assert!(out.contains("unmerge"), "{out}");
    assert!(out.contains("repos.conf/crossdev.conf"), "{out}");
    assert!(marker(&f).exists(), "the marker went without --yes");
    assert!(
        f.root
            .join("etc/portage/repos.conf/crossdev.conf")
            .is_file(),
        "the config went without --yes"
    );
    assert_eq!(f.calls().len(), built, "the fake was called without --yes");
}

#[test]
fn clean_never_touches_native_packages() {
    let f = fixture("crossdev-clean-native");
    let native = f.root.join("var/db/pkg/sys-devel/binutils-2.42");
    fs::create_dir_all(&native).unwrap();
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");

    let (rc, out, err) = f.run(&["-C", TUPLE, "--yes"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let atoms = unmerges(&f);
    assert!(!atoms.is_empty(), "nothing was unmerged: {out}{err}");
    for atom in &atoms {
        assert!(
            atom.starts_with(&format!("cross-{TUPLE}/")),
            "{atom} is not a cross atom"
        );
    }
    assert!(native.is_dir(), "a native package was removed");
    assert!(!marker(&f).exists(), "the marker was not removed");
    assert!(
        !f.root.join("etc/portage/repos.conf/crossdev.conf").exists(),
        "the config was not removed"
    );
}

#[test]
fn clean_of_a_target_never_built_says_nothing_to_remove() {
    let f = fixture("crossdev-clean-empty");
    let (rc, out, err) = f.run(&["-C", TUPLE, "--yes"], true);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        out.to_lowercase().contains("nothing to remove"),
        "unexpected output: {out}"
    );
    assert!(!f.log.exists(), "the fake was called: {err}");
}

#[test]
fn clean_refuses_the_host_tuple() {
    let f = fixture("crossdev-clean-host");
    fs::write(
        f.root.join("etc/portage/make.conf"),
        format!("CHOST=\"{TUPLE}\"\n"),
    )
    .unwrap();
    let categories = f.root.join("var/db/repos/crossdev/profiles/categories");
    fs::create_dir_all(categories.parent().unwrap()).unwrap();
    fs::write(&categories, format!("cross-{TUPLE}\n")).unwrap();

    let (rc, out, err) = f.run(&["-C", TUPLE, "--yes"], true);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(
        err.contains(&format!(
            "refusing to remove the host's own toolchain ({TUPLE})"
        )),
        "the refusal is not the host-tuple one: {err}"
    );
    assert!(!f.log.exists(), "the fake was called: {err}");
    assert_eq!(
        fs::read_to_string(&categories).unwrap(),
        format!("cross-{TUPLE}\n"),
        "a refused clean changed the overlay"
    );
}

#[test]
fn clean_takes_the_tuple_as_its_value() {
    let f = fixture("crossdev-clean-value");
    let attached = format!("-C{TUPLE}");
    let long_attached = format!("--clean={TUPLE}");
    for args in [
        vec!["-C", TUPLE],
        vec!["--clean", TUPLE],
        vec![attached.as_str()],
        vec![long_attached.as_str()],
    ] {
        let (rc, out, err) = f.run(&args, true);
        assert_eq!(rc, 0, "{args:?}: {out}{err}");
        assert!(
            out.to_lowercase().contains("nothing to remove"),
            "{args:?}: {out}"
        );
    }
    let (rc, _, err) = f.run(&["-t", TUPLE, "-C", TUPLE], true);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("not both") || err.contains("either"), "{err}");
}

/// A root a healthy `--check` accepts: the plan's packages in the VDB, the
/// sysroot links the libc step writes and a compiler that answers
/// `-dumpmachine`.
fn healthy(name: &str) -> PathBuf {
    let root = support::scratch(name);
    let cat = format!("cross-{TUPLE}");
    for (pn, ver) in [
        ("binutils", "2.42"),
        ("linux-headers", "6.6"),
        ("gcc", "13.2.0"),
        ("glibc", "2.38"),
    ] {
        support::entry(&root, &cat, &format!("{pn}-{ver}"), "0", "", &[]);
    }
    let sysroot = root.join("usr").join(TUPLE);
    for dir in ["lib64", "usr/lib64"] {
        fs::create_dir_all(sysroot.join(dir)).unwrap();
        symlink(".", sysroot.join(dir).join("lp64d")).unwrap();
    }
    let bin = root.join("usr/bin");
    fs::create_dir_all(&bin).unwrap();
    let gcc = bin.join(format!("{TUPLE}-gcc"));
    fs::write(&gcc, format!("#!/bin/sh\necho {TUPLE}\n")).unwrap();
    fs::set_permissions(&gcc, fs::Permissions::from_mode(0o755)).unwrap();
    root
}

#[test]
fn check_reports_a_healthy_toolchain() {
    let root = healthy("crossdev-check-healthy");
    let (rc, out, err) = support::on(&root, &["crossdev", "-t", TUPLE, "--check"]);
    assert_eq!(rc, 0, "{out}{err}");
    for line in out.lines() {
        assert!(line.starts_with("ok "), "unexpected check line: {line}");
    }
    assert!(
        out.contains(&format!("cross-{TUPLE}/")),
        "the packages are not reported: {out}"
    );
    assert!(
        out.contains(&format!("usr/bin/{TUPLE}-gcc")),
        "the compiler is not reported: {out}"
    );
}

#[test]
fn check_reports_a_removed_sysroot_link() {
    let root = healthy("crossdev-check-link");
    let link = root.join("usr").join(TUPLE).join("usr/lib64/lp64d");
    fs::remove_file(&link).unwrap();
    let (rc, out, err) = support::on(&root, &["crossdev", "-t", TUPLE, "--check"]);
    assert_eq!(rc, 1, "{out}{err}");
    let path = format!("usr/{TUPLE}/usr/lib64/lp64d");
    assert!(
        out.lines()
            .any(|l| l.starts_with("missing ") && l.contains(&path)),
        "the removed link is not reported: {out}"
    );
}

#[test]
fn check_reports_a_missing_compiler() {
    let root = healthy("crossdev-check-gcc");
    fs::remove_file(root.join("usr/bin").join(format!("{TUPLE}-gcc"))).unwrap();
    let (rc, out, err) = support::on(&root, &["crossdev", "-t", TUPLE, "--check"]);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("missing ") && l.contains(&format!("usr/bin/{TUPLE}-gcc"))),
        "the missing compiler is not reported: {out}"
    );
    assert!(
        out.contains("skipped"),
        "the -dumpmachine run is not noted as skipped: {out}"
    );
}

#[test]
fn check_reports_no_cross_packages() {
    let root = support::scratch("crossdev-check-empty");
    let (rc, out, err) = support::on(&root, &["crossdev", "-t", TUPLE, "--check"]);
    assert_eq!(rc, 1, "{out}{err}");
    assert!(
        out.lines()
            .any(|l| l.starts_with("missing ") && l.contains("not installed")),
        "no package is reported as not installed: {out}"
    );
    assert!(
        out.contains(&format!("cross-{TUPLE}/binutils")),
        "the package name is not reported: {out}"
    );
}

#[test]
fn clean_json_lists_one_object_per_removal() {
    let f = fixture("crossdev-clean-json");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");

    let (rc, out, err) = f.run(&["--json", "-C", TUPLE], true);
    assert_eq!(rc, 0, "{out}{err}");
    let mut kinds = Vec::new();
    for line in out.lines() {
        let v: serde_json::Value = serde_json::from_str(line).unwrap_or_else(|e| {
            panic!("not one JSON object per line: {line}: {e}");
        });
        let kind = v["kind"].as_str().unwrap_or_default().to_string();
        match kind.as_str() {
            "unmerge" => assert!(v["atom"].as_str().is_some(), "{line}"),
            "remove" => assert!(v["path"].as_str().is_some(), "{line}"),
            "drop" => {
                assert!(v["line"].as_str().is_some(), "{line}");
                assert!(v["path"].as_str().is_some(), "{line}");
            }
            other => panic!("unexpected clean object: {other}: {line}"),
        }
        kinds.push(kind);
    }
    assert!(kinds.iter().any(|k| k == "unmerge"), "{out}");
    assert!(kinds.iter().any(|k| k == "remove"), "{out}");
    assert!(marker(&f).exists(), "the JSON list removed something");

    let empty = fixture("crossdev-clean-json-empty");
    let (rc, out, err) = empty.run(&["--json", "-C", TUPLE, "--yes"], true);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(
        out.trim(),
        r#"{"kind":"clean","result":"nothing to remove"}"#,
        "{out}"
    );
}

/// Writes a spec file into `root` and returns its path.
fn spec_file(root: &Path, name: &str, text: &str) -> PathBuf {
    let path = root.join(name);
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn spec_sets_target_and_versions() {
    let root = support::scratch("crossdev-spec-set");
    let spec = spec_file(
        &root,
        "board.spec",
        &format!(
            "# a board\n\nTARGET={TUPLE}\nBINUTILS=2.40\nGCC=13.2.0\nLIBC=2.38\n\
             KERNEL=6.6\nGDB=14.1\nSTAGE=1\n"
        ),
    );
    let sp = spec.to_str().unwrap();

    // `TARGET` supplies the tuple and `STAGE=1` the default stage.
    let (rc, out, err) = support::on(&root, &["crossdev", "--spec", sp, "--with-headers"]);
    assert_eq!(rc, 0, "{out}{err}");
    for atom in [
        "binutils-2.40*",
        "linux-headers-6.6*",
        "glibc-2.38*",
        "gcc-13.2.0*",
    ] {
        assert!(
            out.contains(&format!("=cross-{TUPLE}/{atom}")),
            "{atom} is missing: {out}"
        );
    }
    for stage in ["stage 2:", "stage 3:", "stage 4:"] {
        assert!(!out.contains(stage), "{stage} ran past STAGE=1: {out}");
    }

    // The gdb selector applies once its step is planned.
    let (rc, out, err) = support::on(&root, &["crossdev", "--spec", sp, "-s4", "--ex-gdb"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        out.contains(&format!("=cross-{TUPLE}/gdb-14.1*")),
        "GDB from the spec is missing: {out}"
    );
}

#[test]
fn spec_unknown_key_is_refused() {
    let root = support::scratch("crossdev-spec-unknown");
    let spec = spec_file(
        &root,
        "board.spec",
        &format!("TARGET={TUPLE}\nHOSTCC=gcc\n"),
    );
    let (rc, out, err) = support::on(&root, &["crossdev", "--spec", spec.to_str().unwrap()]);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(err.contains("line 2"), "the line is not named: {err}");
    assert!(err.contains("HOSTCC"), "{err}");
}

#[test]
fn spec_repeated_key_is_refused() {
    let root = support::scratch("crossdev-spec-repeat");
    let spec = spec_file(
        &root,
        "board.spec",
        &format!("TARGET={TUPLE}\nGCC=14\nGCC=15\n"),
    );
    let (rc, out, err) = support::on(&root, &["crossdev", "--spec", spec.to_str().unwrap()]);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(err.contains("line 3"), "the line is not named: {err}");
    assert!(err.contains("GCC"), "{err}");
}

#[test]
fn cli_flag_overrides_the_spec() {
    let root = support::scratch("crossdev-spec-override");
    let spec = spec_file(
        &root,
        "board.spec",
        &format!("TARGET={TUPLE}\nGCC=14\nBINUTILS=2.40\nSTAGE=0\n"),
    );
    let (rc, out, err) = support::on(
        &root,
        &[
            "crossdev",
            "--spec",
            spec.to_str().unwrap(),
            "--gcc",
            "15",
            "-s1",
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        out.contains(&format!("=cross-{TUPLE}/gcc-15*")),
        "--gcc 15 is missing: {out}"
    );
    assert!(
        !out.contains(&format!("=cross-{TUPLE}/gcc-14*")),
        "the spec's GCC=14 was used: {out}"
    );
    assert!(
        out.contains(&format!("=cross-{TUPLE}/binutils-2.40*")),
        "the spec's BINUTILS was dropped: {out}"
    );
    assert!(out.contains("stage 1:"), "-s1 did not beat STAGE=0: {out}");
    assert!(!out.contains("stage 2:"), "-s1 did not beat STAGE=0: {out}");
}

#[test]
fn spec_target_is_validated_like_t() {
    let root = support::scratch("crossdev-spec-bad-target");
    let spec = spec_file(&root, "board.spec", "TARGET=foo-unknown-linux-gnu\n");
    let (rc, out, err) = support::on(&root, &["crossdev", "--spec", spec.to_str().unwrap()]);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(
        err.contains("unknown architecture 'foo'"),
        "not the -t refusal: {err}"
    );
    assert!(err.contains("line 1"), "the line is not named: {err}");

    let (rc, out, direct) = support::on(&root, &["crossdev", "-t", "foo-unknown-linux-gnu"]);
    assert_eq!(rc, 2, "{out}{direct}");
    assert!(
        direct.contains("unknown architecture 'foo'"),
        "the CLI refusal moved: {direct}"
    );
}

/// The text of a generated env file for `pn`.
fn env_file(f: &Fixture, pn: &str) -> String {
    let path = f
        .root
        .join(format!("etc/portage/env/cross-{TUPLE}/{pn}.conf"));
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn execute_writes_per_package_env_before_first_merge() {
    let f = fixture("crossdev-exec-env-files");
    fs::write(f.root.join("fake-check-env"), "").unwrap();
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let log = fs::read_to_string(&f.log).unwrap();
    assert!(!log.contains("env-missing"), "{log}");

    let binutils = env_file(&f, "binutils");
    for want in [
        "ABI='amd64'",
        "MULTILIB_ABIS='amd64'",
        "DEFAULT_ABI='amd64'",
        "TARGET_ABI='lp64d'",
        "CHOST_lp64d='riscv64-unknown-linux-gnu'",
        "CTARGET_lp64d='riscv64-unknown-linux-gnu'",
        "CHOST_amd64='x86_64-pc-linux-gnu'",
        "SYMLINK_LIB=no",
        "COLLISION_IGNORE=\"${COLLISION_IGNORE} /usr/lib/debug/.build-id\"",
        &format!("ESYSROOT='{}'", f.root.display()),
    ] {
        assert!(
            binutils.lines().any(|l| l == want),
            "binutils.conf lacks {want}: {binutils}"
        );
    }
    let glibc = env_file(&f, "glibc");
    for want in [
        "ABI='lp64d'",
        "MULTILIB_ABIS='lp64d'",
        "DEFAULT_ABI='lp64d'",
    ] {
        assert!(
            glibc.lines().any(|l| l == want),
            "glibc.conf lacks {want}: {glibc}"
        );
    }
    assert!(!glibc.contains("TARGET_ABI"), "{glibc}");
    // The role split: host tools keep the host ABI, target packages the target one.
    assert!(env_file(&f, "gcc").contains("\nABI='amd64'\n"));
    assert!(env_file(&f, "linux-headers").contains("\nABI='lp64d'\n"));
    // gdb is not part of the plan, so it gets no file.
    assert!(
        !f.root
            .join(format!("etc/portage/env/cross-{TUPLE}/gdb.conf"))
            .exists()
    );
}

#[test]
fn a_second_execute_keeps_one_mapping_per_package() {
    let f = fixture("crossdev-exec-env-resume");
    let map = f
        .root
        .join(format!("etc/portage/package.env/cross-{TUPLE}"));
    fs::create_dir_all(map.parent().unwrap()).unwrap();
    fs::write(
        &map,
        format!("other/pkg other.conf\ncross-{TUPLE}/gcc stale.conf\n"),
    )
    .unwrap();
    for _ in 0..2 {
        let (rc, out, err) = f.run(&["-t", TUPLE, "--execute", "-s0"], true);
        assert_eq!(rc, 0, "{out}{err}");
    }
    let text = fs::read_to_string(&map).unwrap();
    assert!(text.lines().any(|l| l == "other/pkg other.conf"), "{text}");
    assert!(!text.contains("stale.conf"), "{text}");
    for pn in ["binutils", "linux-headers", "gcc", "glibc"] {
        let key = format!("cross-{TUPLE}/{pn} cross-{TUPLE}/{pn}.conf");
        assert_eq!(
            text.lines().filter(|l| *l == key).count(),
            1,
            "{pn}: {text}"
        );
    }
}

#[test]
fn execute_refuses_an_env_path_outside_the_root() {
    for (name, rel) in [
        ("crossdev-exec-env-link", "etc/portage/env"),
        ("crossdev-exec-pkgenv-link", "etc/portage/package.env"),
    ] {
        let f = fixture(name);
        let outside = support::scratch(&format!("{name}-outside"));
        symlink(&outside, f.root.join(rel)).unwrap();
        let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
        assert_eq!(rc, 1, "{name}: {out}{err}");
        assert!(err.contains("leaves the root"), "{name}: {err}");
        assert!(!f.log.exists(), "{name}: the fake was called: {err}");
        assert_eq!(
            fs::read_dir(&outside).unwrap().count(),
            0,
            "{name}: something was written outside the root"
        );
    }
}

#[test]
fn execute_implies_headers_only_in_a_disposable_root() {
    let f = fixture("crossdev-exec-implied-headers");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let atoms: Vec<String> = f.calls().iter().map(|c| f.atom(c).to_string()).collect();
    let cat = format!("cross-{TUPLE}");
    assert_eq!(
        atoms,
        [
            "binutils",
            "linux-headers",
            "glibc",
            "gcc",
            "linux-headers",
            "glibc",
            "gcc"
        ]
        .map(|pn| format!("{cat}/{pn}"))
    );
    // Stage 0 alone has no header steps to imply.
    let g = fixture("crossdev-exec-implied-headers-s0");
    let (rc, out, err) = g.run(&["-t", TUPLE, "--execute", "-s0"], true);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(g.calls().len(), 1);
    // A plan never implies them: the s1 header steps stay behind the flag.
    let (rc, plan, _) = f.run(&["-t", TUPLE], false);
    assert_eq!(rc, 0, "{plan}");
    assert!(
        !plan.contains("stage 1: emerge --oneshot cross-riscv64-unknown-linux-gnu/linux-headers"),
        "{plan}"
    );
}

#[test]
fn clean_removes_only_this_targets_env() {
    let f = fixture("crossdev-clean-env");
    let (rc, out, err) = f.run(&["-t", TUPLE, "--execute"], true);
    assert_eq!(rc, 0, "{out}{err}");
    let other = "cross-aarch64-unknown-linux-gnu";
    let portage = f.root.join("etc/portage");
    fs::create_dir_all(portage.join("env").join(other)).unwrap();
    fs::write(portage.join("env").join(other).join("gcc.conf"), "X=1\n").unwrap();
    fs::write(portage.join("package.env").join(other), "a b\n").unwrap();

    let (rc, out, err) = f.run(&["-C", TUPLE, "--yes"], true);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!portage.join("env").join(format!("cross-{TUPLE}")).exists());
    assert!(
        !portage
            .join("package.env")
            .join(format!("cross-{TUPLE}"))
            .exists()
    );
    assert!(portage.join("env").join(other).join("gcc.conf").is_file());
    assert!(portage.join("package.env").join(other).is_file());
}
