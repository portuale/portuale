//! The plan: the steps, their printed form and the derived configuration.

use std::io::Write;

use super::tuple::{Libc, Target};
use super::{LAYOUT_CONF, MAIN_TREE, OVERLAY_NAME};
use crate::json;

/// The flags the original always disables for a cross gcc (`crossdev:979`).
const GUSE_DISABLE_STAGE_1: &str =
    "-objc -objc++ -objc-gc -vtv -fortran -d -go -jit -cxx -openmp -sanitize -zstd -zlib";
/// The flags it disables for the stage 2 gcc; `sanitize` needs a libc.
const GUSE_DISABLE_STAGE_2: &str = "-objc -objc++ -objc-gc -vtv -sanitize";

/// One thing crossdev would do.
pub(super) struct Step {
    pub(super) kind: &'static str,
    /// The stage that first needs an emerge step; 0 for the rest.
    pub(super) stage: u8,
    /// A stable name for an emerge step; also the name in the progress marker.
    pub(super) name: &'static str,
    /// A path inside the system, or an atom.
    pub(super) path: String,
    pub(super) text: String,
    /// The options of an emerge step, after `--oneshot` and before the atom.
    pub(super) eopts: Vec<String>,
    /// The `USE` line this step rewrites into `package.use` first.
    pub(super) use_line: Option<String>,
}

impl Step {
    fn new(kind: &'static str, stage: u8, path: &str, text: &str) -> Step {
        Step {
            kind,
            stage,
            name: "",
            path: path.to_string(),
            text: text.to_string(),
            eopts: Vec::new(),
            use_line: None,
        }
    }
}

/// What the command line asked for.
pub(super) struct Opts {
    pub(super) stage: u8,
    pub(super) stable: bool,
    pub(super) verbose: bool,
    pub(super) ex_gcc: bool,
    pub(super) ex_gdb: bool,
    pub(super) portage: Option<String>,
    pub(super) overlay: String,
    /// `(package name, version)` selectors, e.g. `("gcc", "13.2.0")`.
    pub(super) versions: Vec<(&'static str, String)>,
    /// `--init-target`: config and overlay only, no emerge steps.
    pub(super) init_target: bool,
    /// `--with-headers`: the s1 kernel- and libc-headers steps, off by default.
    pub(super) with_headers: bool,
}

impl Opts {
    fn version(&self, pn: &str) -> Option<&str> {
        self.versions
            .iter()
            .find(|(n, _)| *n == pn)
            .map(|(_, v)| v.as_str())
    }
}

/// The toolchain packages of a target: `(pn in the overlay, main-tree category,
/// main-tree name)`.
pub(super) fn packages(t: &Target, o: &Opts) -> Vec<(String, &'static str, String)> {
    let (lcat, lpn) = t.libc.package();
    let mut v = vec![("binutils".to_string(), "sys-devel", "binutils".to_string())];
    if t.linux {
        v.push(("linux-headers".into(), "sys-kernel", "linux-headers".into()));
    }
    v.push(("gcc".into(), "sys-devel", "gcc".into()));
    v.push((lpn.to_string(), lcat, lpn.to_string()));
    if o.ex_gdb {
        v.push(("gdb".into(), "sys-devel", "gdb".into()));
    }
    v
}

/// The `GUSE` additions the original makes for a target: asan and vtv only
/// work on a whitelisted glibc target (`crossdev:484-595`).
fn guse(t: &Target) -> String {
    let a = t.arch.as_str();
    let x86 = a == "x86_64" || matches!(a, "i386" | "i486" | "i586" | "i686");
    let gnu = t.libc == Libc::Glibc;
    let arm = a.starts_with("arm") || a.starts_with("aarch64");
    let sanitize = gnu && (x86 || arm || a.starts_with("powerpc"));
    let vtv = gnu && (x86 || arm);
    let mut s = String::new();
    if !sanitize {
        s.push_str(" -sanitize");
    }
    if !vtv {
        s.push_str(" -vtv");
    }
    s.trim_start().to_string()
}

/// The `USE` line the original rewrites into `package.use` before a step
/// (`crossdev:1918-2074`); `None` when the step clears the line instead.
fn step_use(t: &Target, name: &str) -> Option<String> {
    let libc = if t.libc == Libc::Glibc {
        "static-libs -libraries"
    } else {
        "-libraries"
    };
    let guse = guse(t);
    let stage_1 = join(&guse, GUSE_DISABLE_STAGE_1);
    let stage_2 = join(&guse, GUSE_DISABLE_STAGE_2);
    let line = match name {
        "linux-headers" | "linux-headers-stage1" => "headers-only".to_string(),
        "libc-headers" => format!("{libc} headers-only"),
        "libc" => libc.to_string(),
        "gcc-stage1" => stage_1,
        "gcc-stage2" => stage_2,
        "gcc-extra" => guse,
        _ => return None,
    };
    Some(line).filter(|l| !l.is_empty())
}

/// Joins two flag lists with one space, skipping an empty part.
fn join(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a} {b}"),
    }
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
pub(super) fn plan(t: &Target, o: &Opts) -> Vec<Step> {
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
            &cat,
        ),
    ];
    for (pn, c, n) in &pk {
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
            "[{OVERLAY_NAME}]\nlocation = {ov}\nmasters = gentoo\npriority = 10\nauto-sync = no"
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
    if o.init_target {
        return s;
    }
    let mut common: Vec<String> = Vec::new();
    if o.verbose {
        common.push("--verbose".to_string());
    }
    if let Some(x) = &o.portage {
        common.extend(x.split_whitespace().map(str::to_string));
    }
    let emerge = |name: &'static str, stage: u8, pn: &str, flags: &[&str], comment: &str| -> Step {
        let a = atom(t, o, pn);
        let use_line = step_use(t, name);
        let mut eopts: Vec<String> = flags.iter().map(|f| f.to_string()).collect();
        eopts.extend(common.iter().cloned());
        let printed = if eopts.is_empty() {
            String::new()
        } else {
            format!(" {}", eopts.join(" "))
        };
        let note = match (use_line.as_deref(), comment.is_empty()) {
            (Some(u), true) => format!("  # USE={u}"),
            (Some(u), false) => format!("  # USE={u}; {comment}"),
            (None, true) => String::new(),
            (None, false) => format!("  # {comment}"),
        };
        let mut step = Step::new(
            "emerge",
            stage,
            &a,
            &format!("emerge --oneshot{printed} {a}{note}"),
        );
        step.name = name;
        step.eopts = eopts;
        step.use_line = use_line;
        step
    };
    s.push(emerge("binutils", 0, "binutils", &[], ""));
    if t.linux && o.with_headers {
        s.push(emerge("linux-headers", 1, "linux-headers", &[], ""));
        s.push(emerge(
            "libc-headers",
            1,
            t.libc.package().1,
            &["--nodeps"],
            "",
        ));
    }
    s.push(emerge(
        "gcc-stage1",
        1,
        "gcc",
        &[],
        "C compiler only, no libc yet",
    ));
    if t.linux {
        s.push(emerge("linux-headers-stage1", 2, "linux-headers", &[], ""));
    }
    s.push(emerge("libc", 3, t.libc.package().1, &[], "the C library"));
    s.push(emerge(
        "gcc-stage2",
        4,
        "gcc",
        &[],
        "final compiler with the libc",
    ));
    if o.ex_gcc {
        s.push(emerge("gcc-extra", 4, "gcc", &[], "full language set"));
    }
    if o.ex_gdb {
        s.push(emerge("gdb", 4, "gdb", &[], ""));
    }
    s.sort_by_key(|x| (x.kind == "emerge", x.stage));
    s
}

pub(super) fn render(s: &Step, json_out: bool) -> String {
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
pub(super) fn show_cfg(t: &Target, o: &Opts, json_out: bool, out: &mut dyn Write) {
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
