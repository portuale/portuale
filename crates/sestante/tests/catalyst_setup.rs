//! `catalyst --setup` (S6b): the mounts and `chroot_setup` of a stage build
//! inside a private mount namespace. Mounting needs root, so the test that
//! mounts runs the built binary through `sudo -n` and is skipped when that is
//! not possible. It checks that no mount is left on the host afterwards.

mod support;

use std::fs;
use std::path::Path;
use std::process::Command;
use support::{SPEC, STORE, root, spec};

const BIN: &str = env!("CARGO_BIN_EXE_sestante");

fn can_sudo() -> bool {
    Command::new("sudo")
        .args(["-n", "true"])
        .status()
        .is_ok_and(|s| s.success())
        && Command::new("unshare").arg("--help").output().is_ok()
}

/// Whether the kernel can mount a SquashFS file (this container cannot: no
/// `squashfs` in `/proc/filesystems`, no loop devices).
fn squashfs_ok() -> bool {
    fs::read_to_string("/proc/filesystems")
        .is_ok_and(|t| t.lines().any(|l| l.ends_with("squashfs")))
        && Path::new("/dev/loop-control").exists()
}

fn mounted_under(dir: &Path) -> bool {
    let d = dir.to_string_lossy().into_owned();
    fs::read_to_string("/proc/self/mountinfo")
        .unwrap()
        .lines()
        .any(|l| l.split(' ').nth(4).is_some_and(|m| m.starts_with(&d)))
}

fn arch(r: &Path) {
    fs::write(
        r.join("usr/share/catalyst/arch/amd64.toml"),
        "[amd64.amd64]\nCOMMON_FLAGS = \"-O2 -pipe\"\nCHOST = \"x86_64-pc-linux-gnu\"\n\
         HOSTUSE = [ \"mmx\", \"sse\",]\n",
    )
    .unwrap();
}

fn chroot(r: &Path) -> std::path::PathBuf {
    r.join(format!("{STORE}/tmp/default/stage1-amd64-1"))
}

#[test]
fn mounts_live_in_a_namespace_and_chroot_setup_writes_the_files() {
    if !can_sudo() {
        eprintln!("skipped: needs `sudo -n` and unshare");
        return;
    }
    let r = root("setup-main", "\"bindist\"");
    arch(&r);
    let f = spec(&r, SPEC);
    let o = Command::new("sudo")
        .args([
            "-n",
            BIN,
            "catalyst",
            "--root",
            r.to_str().unwrap(),
            "-f",
            &f,
            "--setup",
        ])
        .output()
        .unwrap();
    let (out, err) = (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    );
    let c = chroot(&r);
    let left = mounted_under(&r);
    let made = fs::read_to_string(c.join("etc/portage/make.conf")).unwrap_or_default();
    let resolv = c.join("etc/resolv.conf").exists();
    let _ = Command::new("sudo")
        .args(["-n", "rm", "-rf", r.to_str().unwrap()])
        .status();
    assert!(!left, "a mount was left on the host");
    let first = ["proc", "dev", "devpts", "shm", "run", "distdir"];
    for id in first {
        assert!(
            out.contains(&format!("bind: step: {id}: ")),
            "{id} missing:\n{out}"
        );
    }
    if !squashfs_ok() {
        // The repository mount is the first that fails here; the namespace
        // must still take every earlier mount with it.
        assert_eq!(o.status.code(), Some(1), "{out}{err}");
        assert!(err.contains("Couldn't mount"), "{err}");
        return;
    }
    assert!(o.status.success(), "{out}{err}");
    for id in ["repo_gentoo", "root_repo_gentoo"] {
        assert!(
            out.contains(&format!("bind: step: {id}: ")),
            "{id} missing:\n{out}"
        );
    }
    assert!(out.contains("squashfs"), "{out}");
    assert!(out.contains("mounted: step: "), "{out}");
    assert!(resolv);
    assert_eq!(
        made,
        "# These settings were set by the catalyst build script that automatically\n\
         # built this stage.\n\
         # Please consult /usr/share/portage/config/make.conf.example for a more\n\
         # detailed example.\n\
         COMMON_FLAGS=\"-O2 -pipe\"\nCFLAGS=\"${COMMON_FLAGS}\"\nCXXFLAGS=\"${COMMON_FLAGS}\"\n\
         FCFLAGS=\"${COMMON_FLAGS}\"\nFFLAGS=\"${COMMON_FLAGS}\"\n\
         \n# WARNING: Changing your CHOST is not something that should be done lightly.\n\
         # Please consult https://wiki.gentoo.org/wiki/Changing_the_CHOST_variable before changing.\n\
         CHOST=\"x86_64-pc-linux-gnu\"\n\
         \n# NOTE: This stage was built with the bindist USE flag enabled\n\
         # These are the USE and USE_EXPAND flags that were used for\n\
         # building in addition to what is provided by the profile.\n\
         USE=\"bindist mmx sse\"\n\
         \n# This sets the language of build output to English.\n\
         # Please keep this setting intact when reporting bugs.\nLC_MESSAGES=C.UTF-8\n"
    );
}

#[test]
fn a_process_outside_a_private_namespace_refuses_to_mount() {
    let r = root("setup-refuse", "");
    arch(&r);
    let f = spec(&r, SPEC);
    let (rc, _, err) = support::on(&r, &["catalyst", "-f", &f, "--prepare", "--no-root-check"]);
    assert_eq!(rc, 0, "{err}");
    let o = Command::new(BIN)
        .env("SESTANTE_CATALYST_NS", "1")
        .args([
            "catalyst",
            "--root",
            r.to_str().unwrap(),
            "-f",
            &f,
            "--setup",
        ])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(1));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(
        err.contains("refusing to mount outside a private mount namespace"),
        "{err}"
    );
    assert!(!mounted_under(&r));
}
