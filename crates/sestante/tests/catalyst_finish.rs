//! `catalyst --finish` (S6c): `clean`, `capture` and the removal of the chroot, run
//! through the applet on a stage1 chroot made by hand. No root and no mount are needed.

mod support;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::process::Command;
use support::{SPEC, STORE, on, root, spec};

fn stage_root(name: &str) -> (std::path::PathBuf, String, std::path::PathBuf) {
    let r = root(name, "\"autoresume\"");
    let conf = r.join("etc/catalyst/catalyst.conf");
    let text = fs::read_to_string(&conf).unwrap();
    fs::write(
        &conf,
        format!("{text}compression_mode = \"gzip\"\ndigests = [\"sha512\"]\n"),
    )
    .unwrap();
    let f = spec(&r, SPEC);
    let chroot = r.join(format!("{STORE}/tmp/default/stage1-amd64-1"));
    let stage = chroot.join("tmp/stage1root");
    fs::create_dir_all(stage.join("etc/portage")).unwrap();
    fs::create_dir_all(chroot.join("etc/portage")).unwrap();
    fs::write(stage.join("payload"), "built\n").unwrap();
    fs::write(stage.join("etc/resolv.conf"), "ns\n").unwrap();
    let resume = r.join(format!("{STORE}/tmp/default/.autoresume-stage1-amd64-1"));
    fs::create_dir_all(&resume).unwrap();
    fs::write(resume.join("unpack"), "").unwrap();
    (r, f, chroot)
}

#[test]
fn finish_makes_the_tarball_and_removes_the_chroot() {
    let (r, f, chroot) = stage_root("finish-main");
    let (rc, out, err) = on(&r, &["catalyst", "-f", &f, "--finish", "--no-root-check"]);
    assert_eq!(rc, 0, "{out}{err}");
    let tarball = r.join(format!("{STORE}/builds/default/stage1-amd64-1.tar.gz"));
    let list = Command::new("tar")
        .arg("-tzf")
        .arg(&tarball)
        .output()
        .unwrap();
    let list = String::from_utf8_lossy(&list.stdout).into_owned();
    assert!(list.contains("./payload"), "{list}");
    assert!(
        !list.contains("resolv.conf"),
        "the stage was cleaned first: {list}"
    );
    for ext in ["CONTENTS.gz", "DIGESTS", "sha256"] {
        assert!(
            tarball.with_extension(format!("gz.{ext}")).exists(),
            "{ext}"
        );
    }
    assert!(
        !chroot.exists()
            && !r
                .join(format!("{STORE}/tmp/default/.autoresume-stage1-amd64-1"))
                .exists()
    );
    assert!(out.contains("capture"), "{out}");
}

#[test]
fn finish_needs_root_unless_told_otherwise_and_is_not_combined() {
    let (r, f, chroot) = stage_root("finish-guards");
    if fs::metadata("/proc/self").unwrap().uid() != 0 {
        let (rc, _, err) = on(&r, &["catalyst", "-f", &f, "--finish"]);
        assert_eq!(rc, 1);
        assert!(err.contains("needs root"), "{err}");
    }
    let (rc, _, err) = on(&r, &["catalyst", "-f", &f, "--finish", "--prepare"]);
    assert_eq!(rc, 2, "a usage error");
    assert!(err.contains("a step of its own"), "{err}");
    assert!(chroot.exists(), "nothing was removed");
}
