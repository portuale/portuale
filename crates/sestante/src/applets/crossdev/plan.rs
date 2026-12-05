//! The plan: the steps, their printed form and the derived configuration.

use std::io::Write;

use super::tuple::Target;
use super::{LAYOUT_CONF, MAIN_TREE, OVERLAY_NAME};
use crate::json;

/// One thing crossdev would do.
pub(super) struct Step {
    kind: &'static str,
    /// The stage that first needs an emerge step; 0 for the rest.
    pub(super) stage: u8,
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
/// main-tree name, stage that first needs it)`.
pub(super) fn packages(t: &Target, o: &Opts) -> Vec<(String, &'static str, String, u8)> {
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
