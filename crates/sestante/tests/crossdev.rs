//! `crossdev` planning and `--init-overlay` on scratch roots; nothing is built.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

fn snapshot(root: &Path) -> BTreeMap<PathBuf, String> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, String>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                out.insert(p.clone(), "<dir>".into());
                walk(&p, out);
            } else if m.file_type().is_symlink() {
                out.insert(
                    p.clone(),
                    format!("-> {}", fs::read_link(&p).unwrap().display()),
                );
            } else {
                out.insert(p.clone(), fs::read_to_string(&p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(root, &mut m);
    m
}

/// A root with the main-tree directories crossdev links to.
fn tree(name: &str) -> PathBuf {
    let root = support::scratch(name);
    for d in [
        "sys-devel/binutils",
        "sys-devel/gcc",
        "sys-devel/gdb",
        "sys-kernel/linux-headers",
        "sys-libs/glibc",
        "sys-libs/musl",
        "sys-libs/newlib",
    ] {
        fs::create_dir_all(root.join("var/db/repos/gentoo").join(d)).unwrap();
    }
    root
}

#[test]
fn show_target_cfg_for_common_tuples() {
    let root = tree("crossdev-cfg");
    let (rc, out, _) = support::on(
        &root,
        &[
            "crossdev",
            "-t",
            "aarch64-unknown-linux-musl",
            "--show-target-cfg",
        ],
    );
    assert_eq!(rc, 0);
    for l in [
        "CTARGET=aarch64-unknown-linux-musl",
        "CATEGORY=cross-aarch64-unknown-linux-musl",
        "ARCH=arm64",
        "LIBC=musl",
        "LIBC_PACKAGE=sys-libs/musl",
        "KERNEL_HEADERS=sys-kernel/linux-headers",
    ] {
        assert!(out.lines().any(|x| x == l), "{l} in {out}");
    }
    let (_, out, _) = support::on(
        &root,
        &["crossdev", "-t", "arm-none-eabi", "--show-target-cfg"],
    );
    assert!(out.contains("LIBC=newlib") && out.contains("KERNEL_HEADERS=\n"));
    for (t, arch) in [
        ("x86_64-pc-linux-gnu", "amd64"),
        ("i686-pc-linux-gnu", "x86"),
        ("riscv64-unknown-linux-gnu", "riscv"),
        ("powerpc64le-unknown-linux-gnu", "ppc64"),
        ("mipsel-unknown-linux-uclibc", "mips"),
        ("s390x-ibm-linux-gnu", "s390"),
    ] {
        let (rc, out, _) = support::on(&root, &["crossdev", "-t", t, "--show-target-cfg"]);
        assert_eq!(rc, 0, "{t}");
        assert!(out.contains(&format!("ARCH={arch}\n")), "{t}: {out}");
    }
    let (_, out, _) = support::on(
        &root,
        &[
            "crossdev",
            "--json",
            "-t",
            "x86_64-pc-linux-gnu",
            "--show-target-cfg",
        ],
    );
    assert!(out.starts_with("{\"CTARGET\":\"x86_64-pc-linux-gnu\""));
}

#[test]
fn unknown_arch_and_os_exit_2() {
    let root = tree("crossdev-bad");
    let (rc, _, err) = support::on(
        &root,
        &[
            "crossdev",
            "-t",
            "foo-unknown-linux-gnu",
            "--show-target-cfg",
        ],
    );
    assert_eq!(rc, 2);
    assert!(err.contains("unknown architecture 'foo'"), "{err}");
    let (rc, _, err) = support::on(&root, &["crossdev", "-t", "x86_64-w64-mingw32"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not supported"), "{err}");
    assert_eq!(support::on(&root, &["crossdev"]).0, 2);
}

#[test]
fn plan_orders_the_stages_and_writes_nothing() {
    let root = tree("crossdev-plan");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(
        &root,
        &[
            "crossdev",
            "-t",
            "x86_64-pc-linux-gnu",
            "--gcc",
            "13.2.0",
            "--with-headers",
        ],
    );
    assert_eq!(rc, 0);
    let emerges: Vec<&str> = out.lines().filter(|l| l.starts_with("stage ")).collect();
    assert_eq!(
        emerges,
        [
            "stage 0: emerge --oneshot cross-x86_64-pc-linux-gnu/binutils",
            "stage 1: emerge --oneshot cross-x86_64-pc-linux-gnu/linux-headers  # USE=headers-only",
            "stage 1: emerge --oneshot --nodeps cross-x86_64-pc-linux-gnu/glibc  # USE=static-libs -libraries headers-only",
            "stage 1: emerge --oneshot =cross-x86_64-pc-linux-gnu/gcc-13.2.0*  # USE=-objc -objc++ -objc-gc -vtv -fortran -d -go -jit -cxx -openmp -sanitize -zstd -zlib; C compiler only, no libc yet",
            "stage 2: emerge --oneshot cross-x86_64-pc-linux-gnu/linux-headers  # USE=headers-only",
            "stage 3: emerge --oneshot cross-x86_64-pc-linux-gnu/glibc  # USE=static-libs -libraries; the C library",
            "stage 4: emerge --oneshot =cross-x86_64-pc-linux-gnu/gcc-13.2.0*  # USE=-objc -objc++ -objc-gc -vtv -sanitize; final compiler with the libc",
        ]
    );
    assert!(out.contains("overlay-link /var/db/repos/crossdev/cross-x86_64-pc-linux-gnu/gcc -> /var/db/repos/gentoo/sys-devel/gcc"));
    assert!(out.contains("config /etc/portage/package.mask/cross-x86_64-pc-linux-gnu: >cross-x86_64-pc-linux-gnu/gcc-13.2.0"));
    assert!(!out.contains("package.use/cross-x86_64-pc-linux-gnu:"));
    assert!(out.contains(
        "package.accept_keywords/cross-x86_64-pc-linux-gnu: cross-x86_64-pc-linux-gnu/gcc ~*"
    ));
    let (_, s2, _) = support::on(
        &root,
        &["crossdev", "-t", "x86_64-pc-linux-gnu", "-s2", "-S"],
    );
    assert!(s2.contains("stage 2:") && !s2.contains("stage 3:") && !s2.contains("accept_keywords"));
    let (_, s0, _) = support::on(&root, &["crossdev", "-t", "arm-none-eabi", "--init-target"]);
    assert!(!s0.contains("stage ") && s0.contains("overlay-link"));
    let (_, bare, _) = support::on(&root, &["crossdev", "-t", "arm-none-eabi"]);
    assert!(bare.contains("sys-libs/newlib") && !bare.contains("linux-headers"));
    let (_, j, _) = support::on(
        &root,
        &["crossdev", "--json", "-t", "x86_64-pc-linux-gnu", "-s1"],
    );
    assert!(j.lines().all(|l| l.starts_with('{')));
    assert!(j.contains("\"kind\":\"emerge\",\"stage\":1"));
    assert_eq!(snapshot(&root), before);
}

#[test]
fn plan_s0_is_what_the_original_builds_at_s0() {
    let root = tree("crossdev-plan-s0");
    let (rc, out, _) = support::on(&root, &["crossdev", "-t", "x86_64-pc-linux-gnu", "-s0"]);
    assert_eq!(rc, 0);
    let emerges: Vec<&str> = out.lines().filter(|l| l.starts_with("stage ")).collect();
    assert_eq!(
        emerges,
        ["stage 0: emerge --oneshot cross-x86_64-pc-linux-gnu/binutils"]
    );
}

#[test]
fn plan_default_skips_the_s1_header_steps() {
    let root = tree("crossdev-plan-default");
    let (rc, out, _) = support::on(&root, &["crossdev", "-t", "x86_64-pc-linux-gnu"]);
    assert_eq!(rc, 0);
    let emerges: Vec<&str> = out.lines().filter(|l| l.starts_with("stage ")).collect();
    assert_eq!(
        emerges,
        [
            "stage 0: emerge --oneshot cross-x86_64-pc-linux-gnu/binutils",
            "stage 1: emerge --oneshot cross-x86_64-pc-linux-gnu/gcc  # USE=-objc -objc++ -objc-gc -vtv -fortran -d -go -jit -cxx -openmp -sanitize -zstd -zlib; C compiler only, no libc yet",
            "stage 2: emerge --oneshot cross-x86_64-pc-linux-gnu/linux-headers  # USE=headers-only",
            "stage 3: emerge --oneshot cross-x86_64-pc-linux-gnu/glibc  # USE=static-libs -libraries; the C library",
            "stage 4: emerge --oneshot cross-x86_64-pc-linux-gnu/gcc  # USE=-objc -objc++ -objc-gc -vtv -sanitize; final compiler with the libc",
        ]
    );
    assert!(!out.contains("--nodeps"));
    assert!(!out.contains("stage 1: emerge --oneshot cross-x86_64-pc-linux-gnu/linux-headers"));
}

#[test]
fn plan_s1_includes_libc_headers_and_gcc_stage1() {
    let root = tree("crossdev-plan-s1");
    let (rc, out, _) = support::on(
        &root,
        &[
            "crossdev",
            "-t",
            "x86_64-pc-linux-gnu",
            "-s1",
            "--with-headers",
        ],
    );
    assert_eq!(rc, 0);
    let emerges: Vec<&str> = out.lines().filter(|l| l.starts_with("stage ")).collect();
    assert_eq!(
        emerges,
        [
            "stage 0: emerge --oneshot cross-x86_64-pc-linux-gnu/binutils",
            "stage 1: emerge --oneshot cross-x86_64-pc-linux-gnu/linux-headers  # USE=headers-only",
            "stage 1: emerge --oneshot --nodeps cross-x86_64-pc-linux-gnu/glibc  # USE=static-libs -libraries headers-only",
            "stage 1: emerge --oneshot cross-x86_64-pc-linux-gnu/gcc  # USE=-objc -objc++ -objc-gc -vtv -fortran -d -go -jit -cxx -openmp -sanitize -zstd -zlib; C compiler only, no libc yet",
        ]
    );
}

#[test]
fn refused_actions_exit_2() {
    let root = tree("crossdev-refuse");
    for a in ["-C", "--clean"] {
        let (rc, out, err) = support::on(&root, &["crossdev", "-t", "x86_64-pc-linux-gnu", a]);
        assert_eq!((rc, out.as_str()), (2, ""), "{a}");
        assert!(err.contains("not done"), "{err}");
    }
}

#[test]
fn init_overlay_writes_only_the_skeleton() {
    let root = tree("crossdev-init");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(
        &root,
        &[
            "crossdev",
            "-t",
            "x86_64-pc-linux-gnu",
            "--init-overlay",
            "--ex-gdb",
        ],
    );
    assert_eq!(rc, 0, "{out}");
    let ov = root.join("var/db/repos/crossdev");
    assert_eq!(
        fs::read_to_string(ov.join("profiles/repo_name")).unwrap(),
        "crossdev\n"
    );
    assert!(
        fs::read_to_string(ov.join("metadata/layout.conf"))
            .unwrap()
            .contains("masters = gentoo")
    );
    let c = ov.join("cross-x86_64-pc-linux-gnu");
    assert_eq!(
        fs::read_link(c.join("gcc")).unwrap(),
        Path::new("/var/db/repos/gentoo/sys-devel/gcc")
    );
    assert!(fs::read_link(c.join("glibc")).is_ok() && fs::read_link(c.join("gdb")).is_ok());
    let after = snapshot(&root);
    let new: Vec<_> = after.keys().filter(|k| !before.contains_key(*k)).collect();
    assert!(new.iter().all(|k| k.starts_with(&ov)), "{new:?}");
    assert!(!root.join("etc").exists());
    // A second run keeps everything.
    let (rc, out, _) = support::on(
        &root,
        &[
            "crossdev",
            "-t",
            "x86_64-pc-linux-gnu",
            "--init-overlay",
            "--ex-gdb",
        ],
    );
    assert_eq!(rc, 0);
    assert!(out.contains("init kept") && !out.contains("init wrote"));
    assert_eq!(snapshot(&root), after);
}

#[test]
fn init_overlay_refuses_links_out_of_the_root_and_missing_sources() {
    let root = tree("crossdev-escape");
    let outside = support::scratch("crossdev-outside");
    fs::create_dir_all(root.join("var/db/repos")).unwrap();
    symlink(&outside, root.join("var/db/repos/crossdev")).unwrap();
    let before = snapshot(&outside);
    let (rc, _, err) = support::on(
        &root,
        &["crossdev", "-t", "x86_64-pc-linux-gnu", "--init-overlay"],
    );
    assert_eq!(rc, 2);
    assert!(err.contains("leaves the root"), "{err}");
    assert_eq!(snapshot(&outside), before);

    let root = tree("crossdev-nosrc");
    fs::remove_dir_all(root.join("var/db/repos/gentoo/sys-libs/musl")).unwrap();
    let (rc, _, err) = support::on(
        &root,
        &["crossdev", "-t", "x86_64-pc-linux-musl", "--init-overlay"],
    );
    assert_eq!(rc, 2);
    assert!(err.contains("not in the main tree"), "{err}");
    assert!(!root.join("var/db/repos/crossdev").exists());
}
