//! `crossdev`: validate a target tuple and plan a cross toolchain. Nothing is
//! built: the plan is printed, and only `--init-overlay` writes the overlay
//! skeleton under `--root`.

use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};

use super::args;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: crossdev -t TUPLE [-S] [-v] [-P OPTS] [-s0..-s4] [--init-target] \
     [--show-target-cfg] [--ex-gcc] [--ex-gdb] [--binutils V] [--gcc V] [--libc V] [--kernel V] \
     [--gdb V] [-O DIR] [--init-overlay]";
const WITH_VALUE: &[&str] = &[
    "t",
    "target",
    "P",
    "portage",
    "O",
    "ov-output",
    "binutils",
    "gcc",
    "libc",
    "kernel",
    "gdb",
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
    "h",
    "help",
];
const DEFAULT_OVERLAY: &str = "/var/db/repos/crossdev";
const OVERLAY_NAME: &str = "crossdev";
const MAIN_TREE: &str = "/var/db/repos/gentoo";
const LAYOUT_CONF: &str = "masters = gentoo\nthin-manifests = true\n";

/// The C library a target uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Libc {
    Glibc,
    Musl,
    Uclibc,
    Newlib,
}

impl Libc {
    fn name(self) -> &'static str {
        match self {
            Libc::Glibc => "glibc",
            Libc::Musl => "musl",
            Libc::Uclibc => "uclibc",
            Libc::Newlib => "newlib",
        }
    }

    /// The main-tree package (category, name) that provides it.
    fn package(self) -> (&'static str, &'static str) {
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
struct Target {
    tuple: String,
    arch: String,
    gentoo_arch: &'static str,
    libc: Libc,
    /// Linux targets need kernel headers; bare-metal ones do not.
    linux: bool,
}

impl Target {
    fn category(&self) -> String {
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
fn parse_tuple(tuple: &str) -> Result<Target, String> {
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

/// One thing crossdev would do.
struct Step {
    kind: &'static str,
    /// The stage that first needs an emerge step; 0 for the rest.
    stage: u8,
    /// A path inside the system, or an atom.
    path: String,
    text: String,
}

impl Step {
    fn new(kind: &'static str, stage: u8, path: &str, text: &str) -> Step {
        Step {
            kind,
            stage,
            path: path.to_string(),
            text: text.to_string(),
        }
    }
}

/// What the command line asked for.
struct Opts {
    stage: u8,
    stable: bool,
    verbose: bool,
    ex_gcc: bool,
    ex_gdb: bool,
    portage: Option<String>,
    overlay: String,
    /// `(package name, version)` selectors, e.g. `("gcc", "13.2.0")`.
    versions: Vec<(&'static str, String)>,
}

impl Opts {
    fn version(&self, pn: &str) -> Option<&str> {
        self.versions
            .iter()
            .find(|(n, _)| *n == pn)
            .map(|(_, v)| v.as_str())
    }
}

/// Runs `crossdev`; 0 on a plan (or a finished `--init-overlay`), 1 when the
/// overlay could not be written, 2 for usage errors and refused actions.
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
    if p.has(&["C", "clean"]) {
        return fail(err, "-C (clean) is not done: nothing is removed");
    }
    if p.has(&["execute"]) {
        return fail(
            err,
            "building the toolchain is not done: crossdev here only plans",
        );
    }
    let Some(tuple) = p.value(&["t", "target"]) else {
        return fail(err, &format!("a target is needed (-t TUPLE)\n{USAGE}"));
    };
    let target = match parse_tuple(tuple) {
        Ok(t) => t,
        Err(e) => return fail(err, &e),
    };
    let opts = match options(&p) {
        Ok(o) => o,
        Err(e) => return fail(err, &e),
    };
    let json_out = common.output == Output::Json;
    if p.has(&["show-target-cfg"]) {
        show_cfg(&target, &opts, json_out, out);
        return 0;
    }
    let steps = plan(&target, &opts);
    for s in &steps {
        if s.stage <= opts.stage {
            let _ = writeln!(out, "{}", render(s, json_out));
        }
    }
    if p.has(&["init-overlay"]) {
        return init_overlay(common, &target, &opts, out, err);
    }
    0
}

/// Reads the stage, selectors, overlay directory and flags.
fn options(p: &args::Parsed) -> Result<Opts, String> {
    let digit = ["0", "1", "2", "3", "4"]
        .into_iter()
        .rfind(|d| p.has(&[d, &format!("stage{d}")]));
    if p.has(&["s"]) && digit.is_none() {
        return Err("-s needs a stage digit, as in -s4".to_string());
    }
    let mut stage = digit.map_or(4, |d| d.parse().unwrap_or(4));
    if p.has(&["init-target"]) {
        stage = 0;
    }
    let mut versions = Vec::new();
    for (opt, pn) in [
        ("binutils", "binutils"),
        ("gcc", "gcc"),
        ("libc", "libc"),
        ("kernel", "linux-headers"),
        ("gdb", "gdb"),
    ] {
        if let Some(v) = p.value(&[opt]) {
            if v == "latest" {
                continue;
            }
            let fine = !v.is_empty()
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-');
            if !fine {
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
    })
}

/// The toolchain packages of a target: `(pn in the overlay, main-tree category,
/// main-tree name, stage that first needs it)`.
fn packages(t: &Target, o: &Opts) -> Vec<(String, &'static str, String, u8)> {
    let (lcat, lpn) = t.libc.package();
    let mut v = vec![(
        "binutils".to_string(),
        "sys-devel",
        "binutils".to_string(),
        1,
    )];
    if t.linux {
        v.push((
            "linux-headers".into(),
            "sys-kernel",
            "linux-headers".into(),
            1,
        ));
    }
    v.push(("gcc".into(), "sys-devel", "gcc".into(), 2));
    v.push((lpn.to_string(), lcat, lpn.to_string(), 3));
    if o.ex_gdb {
        v.push(("gdb".into(), "sys-devel", "gdb".into(), 4));
    }
    v
}

/// The atom for `pn` in the target's category, narrowed by a version selector.
fn atom(t: &Target, o: &Opts, pn: &str) -> String {
    // `--libc` names the version of whichever libc the target uses.
    let key = if pn == t.libc.package().1 { "libc" } else { pn };
    match o.version(key) {
        Some(v) => format!("={}/{pn}-{v}*", t.category()),
        None => format!("{}/{pn}", t.category()),
    }
}

/// Every step, overlay and configuration first, then the emerges by stage.
fn plan(t: &Target, o: &Opts) -> Vec<Step> {
    let cat = t.category();
    let ov = &o.overlay;
    let pk = packages(t, o);
    let mut s = vec![
        Step::new(
            "overlay-file",
            0,
            &format!("{ov}/metadata/layout.conf"),
            LAYOUT_CONF.trim_end(),
        ),
        Step::new(
            "overlay-file",
            0,
            &format!("{ov}/profiles/repo_name"),
            OVERLAY_NAME,
        ),
        Step::new(
            "overlay-file",
            0,
            &format!("{ov}/profiles/categories"),
            &format!("{cat} (added to the list; not written by --init-overlay)"),
        ),
    ];
    for (pn, c, n, _) in &pk {
        s.push(Step::new(
            "overlay-link",
            0,
            &format!("{ov}/{cat}/{pn}"),
            &format!("{MAIN_TREE}/{c}/{n}"),
        ));
    }
    s.push(Step::new(
        "config",
        0,
        "/etc/portage/repos.conf/crossdev.conf",
        &format!(
            "[{OVERLAY_NAME}] location = {ov}, masters = gentoo, priority = 10, auto-sync = no"
        ),
    ));
    if !o.stable {
        for (pn, ..) in &pk {
            s.push(Step::new(
                "config",
                0,
                &format!("/etc/portage/package.accept_keywords/{cat}"),
                &format!("{cat}/{pn} ~*"),
            ));
        }
    }
    if !o.ex_gcc {
        s.push(Step::new(
            "config",
            0,
            &format!("/etc/portage/package.use/{cat}"),
            &format!("{cat}/gcc -fortran -go -sanitize"),
        ));
    }
    for (key, v) in &o.versions {
        // Selecting a version masks the newer ones of the same package.
        let pn = if *key == "libc" {
            t.libc.package().1
        } else {
            key
        };
        if pk.iter().any(|(p, ..)| p == pn) {
            s.push(Step::new(
                "config",
                0,
                &format!("/etc/portage/package.mask/{cat}"),
                &format!(">{cat}/{pn}-{v}"),
            ));
        }
    }
    let extra = match (&o.portage, o.verbose) {
        (Some(x), true) => format!(" --verbose {x}"),
        (Some(x), false) => format!(" {x}"),
        (None, true) => " --verbose".to_string(),
        (None, false) => String::new(),
    };
    let note = |pn: &str, stage: u8| -> &'static str {
        match (pn, stage) {
            ("gcc", _) => "C compiler only, no libc yet",
            (_, 3) => "the C library",
            _ => "",
        }
    };
    for (pn, _, _, stage) in &pk {
        s.push(Step::new(
            "emerge",
            *stage,
            &atom(t, o, pn),
            &format!(
                "emerge --oneshot{extra} {}{}",
                atom(t, o, pn),
                match note(pn, *stage) {
                    "" => String::new(),
                    n => format!("  # {n}"),
                }
            ),
        ));
    }
    // The compiler is built again once the libc is there.
    s.push(Step::new(
        "emerge",
        4,
        &atom(t, o, "gcc"),
        &format!(
            "emerge --oneshot{extra} {}  # final compiler with the libc",
            atom(t, o, "gcc")
        ),
    ));
    s.sort_by_key(|x| (x.kind == "emerge", x.stage));
    s
}

fn render(s: &Step, json_out: bool) -> String {
    if json_out {
        let mut f = vec![("kind", json::string(s.kind))];
        if s.kind == "emerge" {
            f.push(("stage", s.stage.to_string()));
        }
        f.push(("path", json::string(&s.path)));
        f.push(("text", json::string(&s.text)));
        return json::object(&f);
    }
    match s.kind {
        "overlay-file" => format!("overlay-file {}: {}", s.path, s.text.replace('\n', "; ")),
        "overlay-link" => format!("overlay-link {} -> {}", s.path, s.text),
        "config" => format!("config {}: {}", s.path, s.text),
        _ => format!("stage {}: {}", s.stage, s.text),
    }
}

/// The derived configuration, as `KEY=value` lines or one object.
fn show_cfg(t: &Target, o: &Opts, json_out: bool, out: &mut dyn Write) {
    let (lc, ln) = t.libc.package();
    let libc_atom = format!("{lc}/{ln}");
    let kernel = if t.linux {
        "sys-kernel/linux-headers"
    } else {
        ""
    };
    let rows: Vec<(&str, String)> = vec![
        ("CTARGET", t.tuple.clone()),
        ("CATEGORY", t.category()),
        ("CPU", t.arch.clone()),
        ("ARCH", t.gentoo_arch.to_string()),
        ("LIBC", t.libc.name().to_string()),
        ("KERNEL_HEADERS", kernel.to_string()),
        ("BINUTILS", "sys-devel/binutils".to_string()),
        ("GCC", "sys-devel/gcc".to_string()),
        ("LIBC_PACKAGE", libc_atom),
        ("OVERLAY", o.overlay.clone()),
    ];
    if json_out {
        let f: Vec<(&str, String)> = rows.iter().map(|(k, v)| (*k, json::string(v))).collect();
        let _ = writeln!(out, "{}", json::object(&f));
    } else {
        for (k, v) in rows {
            let _ = writeln!(out, "{k}={v}");
        }
    }
}

/// Creates the overlay skeleton under the root: `layout.conf`, `repo_name` and
/// the links to the main tree. Everything is checked before the first write.
fn init_overlay(
    common: &Common,
    t: &Target,
    o: &Opts,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let json_out = common.output == Output::Json;
    let root = &common.root;
    let ov = root.join(o.overlay.trim_start_matches('/'));
    let cat = t.category();
    let files = [
        (ov.join("metadata/layout.conf"), LAYOUT_CONF.to_string()),
        (ov.join("profiles/repo_name"), format!("{OVERLAY_NAME}\n")),
    ];
    let links: Vec<(PathBuf, String, PathBuf)> = packages(t, o)
        .iter()
        .map(|(pn, c, n, _)| {
            (
                ov.join(&cat).join(pn),
                format!("{MAIN_TREE}/{c}/{n}"),
                root.join(MAIN_TREE.trim_start_matches('/')).join(c).join(n),
            )
        })
        .collect();
    // Preflight: nothing is written when any of this fails.
    let mut problems = Vec::new();
    for dir in [ov.join("metadata"), ov.join("profiles"), ov.join(&cat)] {
        if let Err(e) = inside(root, &dir) {
            problems.push(e);
        }
    }
    let repo_name = ov.join("profiles/repo_name");
    if let Ok(old) = fs::read_to_string(&repo_name)
        && old.trim() != OVERLAY_NAME
    {
        problems.push(format!(
            "{}: holds '{}', not '{OVERLAY_NAME}'",
            repo_name.display(),
            old.trim()
        ));
    }
    for (path, to, source) in &links {
        if !source.is_dir() {
            problems.push(format!(
                "{}: not in the main tree, cannot link {}",
                source.display(),
                path.display()
            ));
        }
        match fs::read_link(path) {
            Ok(old) if old.to_str() != Some(to.as_str()) => problems.push(format!(
                "{}: a link to {} already, expected {to}",
                path.display(),
                old.display()
            )),
            Err(_) if fs::symlink_metadata(path).is_ok() => {
                problems.push(format!("{}: exists and is not a link", path.display()));
            }
            _ => {}
        }
    }
    for (path, _) in &files {
        if fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
            problems.push(format!("{}: is a directory", path.display()));
        }
    }
    if !problems.is_empty() {
        for p in &problems {
            let _ = writeln!(err, "crossdev: {p}");
        }
        let _ = writeln!(err, "crossdev: --init-overlay refused, nothing was written");
        return crate::EXIT_ERROR;
    }
    let mut report = |what: &str, path: &Path| {
        if json_out {
            let _ = writeln!(
                out,
                "{}",
                json::object(&[
                    ("kind", json::string("init")),
                    ("result", json::string(what)),
                    ("path", json::string(&path.display().to_string())),
                ])
            );
        } else {
            let _ = writeln!(out, "init {what} {}", path.display());
        }
    };
    for (path, text) in &files {
        // An existing file is left as the owner has it.
        if path.exists() {
            report("kept", path);
            continue;
        }
        if let Err(e) = write_new(path, text) {
            let _ = writeln!(err, "crossdev: {e}");
            return 1;
        }
        report("wrote", path);
    }
    for (path, to, _) in &links {
        if fs::read_link(path).is_ok() {
            report("kept", path);
            continue;
        }
        let made = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| symlink(to, path));
        if let Err(e) = made {
            let _ = writeln!(err, "crossdev: {}: {e}", path.display());
            return 1;
        }
        report("linked", path);
    }
    0
}

/// Refuses `dir` when its deepest existing part resolves outside `root`.
fn inside(root: &Path, dir: &Path) -> Result<(), String> {
    let mut at = dir;
    while fs::symlink_metadata(at).is_err() {
        at = match at.parent() {
            Some(p) => p,
            None => break,
        };
    }
    let real = fs::canonicalize(at).map_err(|e| format!("{}: {e}", at.display()))?;
    let base = fs::canonicalize(root).map_err(|e| format!("{}: {e}", root.display()))?;
    if real.starts_with(&base) {
        Ok(())
    } else {
        Err(format!(
            "{}: a link that leaves the root ({}), refusing to write",
            dir.display(),
            real.display()
        ))
    }
}

/// Writes a file that is not there yet: a temporary file next to it, then one
/// rename.
fn write_new(path: &Path, text: &str) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".crossdev-tmp");
    let tmp = path.with_file_name(name);
    let _ = fs::remove_file(&tmp);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("{}: {e}", path.display())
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
    }
}
