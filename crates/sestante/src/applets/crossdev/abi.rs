//! The per-package environment of a cross build: which ABI each package sees
//! and the `CHOST_<abi>`/`CTARGET_<abi>` values that make the toolchain
//! eclass configure for the target. Single-ABI targets only.

use std::collections::BTreeMap;
use std::path::Path;

use super::tuple::Target;

/// One multilib ABI: its name, library directory and compiler flags.
struct Abi {
    name: &'static str,
    libdir: &'static str,
    cflags: &'static str,
}

/// The ABI a CPU word of a tuple builds for; `None` when the table has no
/// entry for it.
fn abi_of(arch: &str) -> Option<Abi> {
    let (name, libdir, cflags) = match arch {
        "x86_64" => ("amd64", "lib64", "-m64"),
        "i386" | "i486" | "i586" | "i686" => ("x86", "lib", "-m32"),
        "riscv64" => ("lp64d", "lib64", "-mabi=lp64d -march=rv64gc"),
        "riscv32" => ("ilp32d", "lib32/ilp32d", "-mabi=ilp32d -march=rv32imafdc"),
        "loongarch64" => ("lp64d", "lib64", "-mabi=lp64d"),
        _ if arch.starts_with("aarch64") => ("arm64", "lib64", ""),
        _ if arch.starts_with("arm") => ("arm", "lib", ""),
        _ => return None,
    };
    Some(Abi {
        name,
        libdir,
        cflags,
    })
}

/// Single-quotes a value for a shell-style env file.
fn quote(v: &str) -> String {
    format!("'{}'", v.replace('\'', "'\\''"))
}

/// True for the packages that run for the target: the kernel headers and the
/// libc. The compilers and binutils run on the host.
fn is_target_package(t: &Target, pn: &str) -> bool {
    pn == "linux-headers" || pn == t.libc.package().1
}

/// One env file per package in `pns`, as `(package name, file text)`.
///
/// `host_chost` is the build machine's `CHOST`; `esysroot` is set only for a
/// root that is not the live system, where the sysroot paths the toolchain
/// derives from it would otherwise name the host.
///
/// # Errors
/// The target or the host has no ABI in the table.
pub(super) fn env_files(
    t: &Target,
    host_chost: &str,
    pns: &[String],
    esysroot: Option<&Path>,
) -> Result<Vec<(String, String)>, String> {
    if !t.linux {
        return Err(format!(
            "{}: no per-package environment for a bare-metal target",
            t.tuple
        ));
    }
    let target = abi_of(&t.arch).ok_or_else(|| {
        format!(
            "{}: no ABI known for '{}', cannot write the per-package environment",
            t.tuple, t.arch
        )
    })?;
    let host_arch = host_chost.split('-').next().unwrap_or_default();
    let host = abi_of(host_arch)
        .ok_or_else(|| format!("host CHOST {host_chost}: no ABI known for '{host_arch}'"))?;

    // Keyed by ABI name; the target wins if both name the same ABI.
    let mut abis: BTreeMap<&str, (&Abi, &str)> = BTreeMap::new();
    abis.insert(host.name, (&host, host_chost));
    abis.insert(target.name, (&target, &t.tuple));

    let mut common = String::from(
        "SYMLINK_LIB=no\n\
         COLLISION_IGNORE=\"${COLLISION_IGNORE} /usr/lib/debug/.build-id\"\n",
    );
    for (name, (abi, _)) in &abis {
        common.push_str(&format!("CFLAGS_{name}={}\n", quote(abi.cflags)));
    }
    common.push_str("CHOST_default=''\n");
    for (name, (_, chost)) in &abis {
        common.push_str(&format!("CHOST_{name}={}\n", quote(chost)));
    }
    common.push_str(&format!("CTARGET_default={}\n", quote(&t.tuple)));
    for (name, (_, chost)) in &abis {
        common.push_str(&format!("CTARGET_{name}={}\n", quote(chost)));
    }
    for name in abis.keys() {
        common.push_str(&format!("LDFLAGS_{name}=''\n"));
    }
    common.push_str("LIBDIR_default='lib'\n");
    for (name, (abi, _)) in &abis {
        common.push_str(&format!("LIBDIR_{name}={}\n", quote(abi.libdir)));
    }

    Ok(pns
        .iter()
        .map(|pn| {
            let mut text = String::new();
            let abi = if is_target_package(t, pn) {
                target.name
            } else {
                for var in ["TARGET_ABI", "TARGET_MULTILIB_ABIS", "TARGET_DEFAULT_ABI"] {
                    text.push_str(&format!("{var}={}\n", quote(target.name)));
                }
                host.name
            };
            // The host ABI keeps the host's own CHOST/CTARGET values.
            text.push_str(&common);
            for var in ["ABI", "MULTILIB_ABIS", "DEFAULT_ABI"] {
                text.push_str(&format!("{var}={}\n", quote(abi)));
            }
            if let Some(root) = esysroot {
                text.push_str(&format!(
                    "ESYSROOT={}\n",
                    quote(&root.display().to_string())
                ));
                // The compiler's own sysroot names the host path; its build
                // sysroot must point at the headers and libc inside the root.
                if pn == "gcc" {
                    let sysroot = root.join("usr").join(&t.tuple);
                    text.push_str(&format!(
                        "EXTRA_ECONF={}\n",
                        // One ABI is built, so the compiler builds one too: the
                        // profile's `multilib` USE would add libgcc variants whose
                        // libc headers (`gnu/stubs-ilp32.h`) are never installed.
                        quote(&format!(
                            "--with-build-sysroot={} --disable-multilib",
                            sysroot.display()
                        ))
                    ));
                }
            }
            (pn.clone(), text)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::applets::crossdev::tuple::parse_tuple;

    fn files(tuple: &str, host: &str) -> Result<Vec<(String, String)>, String> {
        let pns = ["binutils", "linux-headers", "gcc", "glibc"].map(String::from);
        env_files(&parse_tuple(tuple).unwrap(), host, &pns, None)
    }

    #[test]
    fn the_tuple_maps_to_its_abi() {
        for (arch, abi) in [
            ("x86_64", "amd64"),
            ("i686", "x86"),
            ("aarch64", "arm64"),
            ("armv7a", "arm"),
            ("riscv64", "lp64d"),
            ("riscv32", "ilp32d"),
            ("loongarch64", "lp64d"),
        ] {
            assert_eq!(abi_of(arch).unwrap().name, abi, "{arch}");
        }
        assert!(abi_of("powerpc").is_none());
    }

    #[test]
    fn host_packages_keep_the_host_abi() {
        let f = files("riscv64-unknown-linux-gnu", "x86_64-pc-linux-gnu").unwrap();
        let get = |pn: &str| f.iter().find(|(p, _)| p == pn).unwrap().1.clone();
        assert!(get("gcc").contains("\nABI='amd64'\n"));
        assert!(get("gcc").contains("TARGET_ABI='lp64d'\n"));
        assert!(get("glibc").contains("\nABI='lp64d'\n"));
        assert!(!get("glibc").contains("TARGET_ABI"));
        assert!(get("linux-headers").contains("\nDEFAULT_ABI='lp64d'\n"));
        assert!(get("glibc").contains("CTARGET_lp64d='riscv64-unknown-linux-gnu'\n"));
    }

    #[test]
    fn a_scratch_root_points_the_compiler_at_its_own_sysroot() {
        let pns = ["gcc", "glibc"].map(String::from);
        let t = parse_tuple("riscv64-unknown-linux-gnu").unwrap();
        let root = Path::new("/scratch/r");
        let f = env_files(&t, "x86_64-pc-linux-gnu", &pns, Some(root)).unwrap();
        let gcc = &f[0].1;
        assert!(gcc.contains(
            "EXTRA_ECONF='--with-build-sysroot=/scratch/r/usr/riscv64-unknown-linux-gnu --disable-multilib'\n"
        ));
        assert!(!f[1].1.contains("EXTRA_ECONF"));
    }

    #[test]
    fn an_unknown_target_is_refused() {
        let e = files("powerpc-unknown-linux-gnu", "x86_64-pc-linux-gnu").unwrap_err();
        assert!(e.contains("no ABI known"), "{e}");
    }
}
