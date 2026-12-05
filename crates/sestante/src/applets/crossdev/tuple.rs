//! Target tuples: the libc a target uses and the parse of
//! `arch-vendor-os[-libc]`.

/// The C library a target uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Libc {
    Glibc,
    Musl,
    Uclibc,
    Newlib,
}

impl Libc {
    pub(super) fn name(self) -> &'static str {
        match self {
            Libc::Glibc => "glibc",
            Libc::Musl => "musl",
            Libc::Uclibc => "uclibc",
            Libc::Newlib => "newlib",
        }
    }

    /// The main-tree package (category, name) that provides it.
    pub(super) fn package(self) -> (&'static str, &'static str) {
        match self {
            Libc::Glibc => ("sys-libs", "glibc"),
            Libc::Musl => ("sys-libs", "musl"),
            Libc::Uclibc => ("sys-libs", "uclibc-ng"),
            Libc::Newlib => ("sys-libs", "newlib"),
        }
    }
}

/// A parsed target tuple.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) tuple: String,
    pub(super) arch: String,
    pub(super) gentoo_arch: &'static str,
    pub(super) libc: Libc,
    /// Linux targets need kernel headers; bare-metal ones do not.
    pub(super) linux: bool,
}

impl Target {
    pub(super) fn category(&self) -> String {
        format!("cross-{}", self.tuple)
    }
}

/// The Gentoo `ARCH` keyword for the CPU part of a tuple.
fn gentoo_arch(a: &str) -> Option<&'static str> {
    Some(match a {
        "x86_64" => "amd64",
        "i386" | "i486" | "i586" | "i686" => "x86",
        "aarch64" | "aarch64_be" => "arm64",
        "alpha" => "alpha",
        "ia64" => "ia64",
        "m68k" => "m68k",
        "s390" | "s390x" => "s390",
        "sparc" | "sparc64" => "sparc",
        "powerpc" | "powerpcle" => "ppc",
        "powerpc64" | "powerpc64le" => "ppc64",
        "riscv32" | "riscv64" => "riscv",
        "loongarch64" => "loong",
        _ if a.starts_with("hppa") => "hppa",
        _ if a.starts_with("arm") && a != "arm64" => "arm",
        _ if a.starts_with("mips") => "mips",
        _ if a.starts_with("sh") && a[2..].chars().all(|c| c.is_ascii_alphanumeric()) => "sh",
        _ => return None,
    })
}

/// Reads `arch-vendor-os[-libc]` (also `arch-os-abi` and `arch-elf`).
pub(super) fn parse_tuple(tuple: &str) -> Result<Target, String> {
    let parts: Vec<&str> = tuple.split('-').collect();
    let ok = |p: &&str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
    };
    if !parts.iter().all(ok) {
        return Err(format!(
            "{tuple}: a tuple has lower-case words joined by '-'"
        ));
    }
    if parts.len() < 2 || parts.len() > 4 {
        return Err(format!("{tuple}: expected arch-vendor-os[-libc]"));
    }
    let arch = parts[0];
    let gentoo = gentoo_arch(arch).ok_or_else(|| {
        format!("{tuple}: unknown architecture '{arch}' (no Gentoo ARCH is known for it)")
    })?;
    // The words after the arch, without the vendor when there is one.
    let (os, abi): (&str, Option<&str>) = match parts.as_slice() {
        [_, "elf"] => ("elf", None),
        [_, "linux", abi] => ("linux", Some(abi)),
        [_, _vendor, os] => (os, None),
        [_, _vendor, os, abi] => (os, Some(abi)),
        _ => return Err(format!("{tuple}: expected arch-vendor-os[-libc]")),
    };
    let (linux, libc) = match (os, abi) {
        ("linux", None) => (true, Libc::Glibc),
        ("linux", Some(a)) if a.starts_with("gnu") => (true, Libc::Glibc),
        ("linux", Some(a)) if a.starts_with("musl") => (true, Libc::Musl),
        ("linux", Some(a)) if a.starts_with("uclibc") => (true, Libc::Uclibc),
        ("linux", Some(a)) => {
            return Err(format!("{tuple}: unknown libc/ABI '{a}' for linux"));
        }
        ("elf" | "eabi" | "none" | "newlib", None | Some("newlib" | "elf" | "eabi")) => {
            (false, Libc::Newlib)
        }
        (os, _) => {
            return Err(format!(
                "{tuple}: operating system '{os}' is not supported (linux and bare-metal elf/eabi only)"
            ));
        }
    };
    Ok(Target {
        tuple: tuple.to_string(),
        arch: arch.to_string(),
        gentoo_arch: gentoo,
        libc,
        linux,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_tuples_parse() {
        let t = parse_tuple("aarch64-unknown-linux-musl").unwrap();
        assert_eq!(
            (t.gentoo_arch, t.libc, t.linux),
            ("arm64", Libc::Musl, true)
        );
        let t = parse_tuple("arm-none-eabi").unwrap();
        assert_eq!(
            (t.gentoo_arch, t.libc, t.linux),
            ("arm", Libc::Newlib, false)
        );
        assert_eq!(parse_tuple("x86_64-linux-gnu").unwrap().libc, Libc::Glibc);
        assert_eq!(
            parse_tuple("riscv64-unknown-elf").unwrap().gentoo_arch,
            "riscv"
        );
        assert_eq!(parse_tuple("i686-pc-linux-gnu").unwrap().gentoo_arch, "x86");
    }

    #[test]
    fn bad_tuples_are_refused() {
        assert!(parse_tuple("foo-unknown-linux-gnu").is_err());
        assert!(parse_tuple("x86_64-w64-mingw32").is_err());
        assert!(parse_tuple("x86_64").is_err());
        assert!(parse_tuple("X86_64-pc-linux-gnu").is_err());
        assert!(parse_tuple("riscv64-unknown-linux-gnu-").is_err());
        assert!(parse_tuple("riscv64-unknown-linux-gnu;rm").is_err());
    }
}
