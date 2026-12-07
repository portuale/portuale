//! The generated `package.env` files reach the phase environment of the real
//! `portuale`. Needs a built binary: `PORTUALE_REAL` names it, else
//! `target/release/portuale` of the workspace is used.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const TUPLE: &str = "riscv64-unknown-linux-gnu";

/// The real `portuale`; a missing one fails the test instead of skipping it.
fn real_portuale() -> PathBuf {
    let path = std::env::var_os("PORTUALE_REAL").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/release/portuale"),
        PathBuf::from,
    );
    assert!(path.is_file(), "{}: not a file", path.display());
    path
}

/// A root with a minimal `gentoo` main repo and a `crossdev` overlay whose
/// `cross-<tuple>/{binutils,glibc}` ebuilds write the variables they see.
fn root(name: &str) -> PathBuf {
    let root = support::scratch(name);
    let main = root.join("var/db/repos/gentoo");
    fs::create_dir_all(main.join("profiles/p")).unwrap();
    fs::create_dir_all(main.join("metadata")).unwrap();
    fs::write(main.join("profiles/repo_name"), "gentoo\n").unwrap();
    fs::write(main.join("profiles/arch.list"), "amd64\n").unwrap();
    fs::write(main.join("profiles/profiles.desc"), "amd64 p stable\n").unwrap();
    fs::write(main.join("profiles/p/eapi"), "8\n").unwrap();
    fs::write(
        main.join("profiles/p/make.defaults"),
        "ARCH=amd64\nCHOST=x86_64-pc-linux-gnu\nUSE=\"\"\n",
    )
    .unwrap();
    fs::write(main.join("metadata/layout.conf"), "thin-manifests = true\n").unwrap();
    let ov = root.join("var/db/repos/crossdev");
    fs::create_dir_all(ov.join("metadata")).unwrap();
    fs::create_dir_all(ov.join("profiles")).unwrap();
    fs::write(ov.join("profiles/repo_name"), "crossdev\n").unwrap();
    fs::write(
        ov.join("metadata/layout.conf"),
        "masters = gentoo\nthin-manifests = true\n",
    )
    .unwrap();
    for pn in ["binutils", "glibc"] {
        let dir = ov.join(format!("cross-{TUPLE}/{pn}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(format!("{pn}-1.ebuild")),
            format!(
                "EAPI=8\nDESCRIPTION=probe\nSLOT=0\nKEYWORDS=amd64\nS=\"${{WORKDIR}}\"\n\
                 pkg_setup() {{\n\tfor v in ABI TARGET_ABI MULTILIB_ABIS DEFAULT_ABI CHOST_lp64d \
                 CTARGET_lp64d ESYSROOT; do\n\t\tprintf '%s=<%s>\\n' \"$v\" \"${{!v-<UNSET>}}\"\n\
                 \tdone > '{}/probe-{pn}.txt'\n}}\n",
                root.display()
            ),
        )
        .unwrap();
    }
    fs::create_dir_all(root.join("etc/portage")).unwrap();
    // The build directory stays under the scratch root.
    fs::write(
        root.join("etc/portage/make.conf"),
        format!(
            "CHOST=\"x86_64-pc-linux-gnu\"\nACCEPT_KEYWORDS=\"amd64\"\nPORTAGE_TMPDIR=\"{}/tmp\"\n",
            root.display()
        ),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        root.join("var/db/repos/gentoo/profiles/p"),
        root.join("etc/portage/make.profile"),
    )
    .unwrap();
    fs::create_dir_all(root.join("etc/portage/repos.conf")).unwrap();
    fs::write(
        root.join("etc/portage/repos.conf/gentoo.conf"),
        format!(
            "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = {}\n",
            main.display()
        ),
    )
    .unwrap();
    root
}

/// The `KEY=<value>` lines one probe ebuild wrote.
fn probe(root: &Path, pn: &str) -> Vec<String> {
    let path = root.join(format!("probe-{pn}.txt"));
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn crossdev_env_reaches_the_phase_environment() {
    let portuale = real_portuale();
    let root = root("crossdev-package-env");
    let out = Command::new(env!("CARGO_BIN_EXE_sestante"))
        .args([
            "crossdev",
            "-t",
            TUPLE,
            "--init-target",
            "--execute",
            "--root",
        ])
        .arg(&root)
        .env("PORTUALE", &portuale)
        .env_remove("ROOT")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    for pn in ["binutils", "glibc"] {
        let ebuild = root.join(format!(
            "var/db/repos/crossdev/cross-{TUPLE}/{pn}/{pn}-1.ebuild"
        ));
        let out = Command::new(&portuale)
            .arg("ebuild")
            .arg(&ebuild)
            .arg("setup")
            .env("ROOT", &root)
            .env("PORTAGE_CONFIGROOT", &root)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{pn}: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let esysroot = format!("ESYSROOT=<{}>", root.display());
    let binutils = probe(&root, "binutils");
    for want in [
        "ABI=<amd64>",
        "TARGET_ABI=<lp64d>",
        "MULTILIB_ABIS=<amd64>",
        "CHOST_lp64d=<riscv64-unknown-linux-gnu>",
        "CTARGET_lp64d=<riscv64-unknown-linux-gnu>",
        esysroot.as_str(),
    ] {
        assert!(binutils.iter().any(|l| l == want), "{want}: {binutils:?}");
    }
    let glibc = probe(&root, "glibc");
    for want in [
        "ABI=<lp64d>",
        "TARGET_ABI=<<UNSET>>",
        "MULTILIB_ABIS=<lp64d>",
        "DEFAULT_ABI=<lp64d>",
        "CHOST_lp64d=<riscv64-unknown-linux-gnu>",
        "CTARGET_lp64d=<riscv64-unknown-linux-gnu>",
        esysroot.as_str(),
    ] {
        assert!(glibc.iter().any(|l| l == want), "{want}: {glibc:?}");
    }
}
