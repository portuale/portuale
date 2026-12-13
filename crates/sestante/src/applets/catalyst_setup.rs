//! `catalyst --setup`: the `bind` and `chroot_setup` steps of catalyst 4.2.0's
//! `build_sequence`, run in a private mount namespace. It binds the host
//! directories and file systems into the chroot, writes `make.conf`,
//! `resolv.conf`, `hosts` and the rest, lists what is mounted and stops. The
//! namespace ends with the process, so no mount outlives the run. Nothing is
//! built. Owner decisions 2026-11-30 for S6; this is slice S6b.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::catalyst_conf::Conf;
use super::catalyst_plan::{cache_paths, chroot_paths};
use super::catalyst_spec::Spec;

/// Set by our own re-exec under `unshare`; without the namespace check below
/// it proves nothing.
pub const NS_ENV: &str = "SESTANTE_CATALYST_NS";

const FLAGS: [&str; 7] = [
    "COMMON_FLAGS",
    "CFLAGS",
    "CXXFLAGS",
    "FCFLAGS",
    "FFLAGS",
    "LDFLAGS",
    "ASFLAGS",
];

/// What the caller decided.
pub struct Opts<'a> {
    pub cfg: &'a Conf,
    pub spec: &'a Spec,
    pub root: &'a Path,
    pub versioned_cachedir: bool,
}

/// A value of catalyst's settings: a string, a list or a table of lists.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Str(String),
    List(Vec<String>),
    Table(Vec<(String, Vec<String>)>),
}

impl Val {
    fn joined(&self) -> String {
        match self {
            Val::Str(s) => s.clone(),
            Val::List(l) => l.join(" "),
            Val::Table(_) => String::new(),
        }
    }
}

/// How one mount is made.
#[derive(Debug, PartialEq)]
pub enum Kind {
    Bind,
    Tmpfs(String),
    Squashfs,
}

/// One entry of catalyst's mount table.
#[derive(Debug, PartialEq)]
pub struct Mount {
    pub id: String,
    pub source: String,
    /// Absolute path inside the chroot.
    pub target: String,
    pub kind: Kind,
}

pub fn under(root: &Path, p: &str) -> PathBuf {
    root.join(p.trim_start_matches('/'))
}

fn norm(p: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            x => out.push(x),
        }
    }
    format!("/{}", out.join("/"))
}

/// The mount table of a build (`MOUNT_DEFAULTS`, then one entry per
/// repository), in catalyst's order; `repos` is `(name, source)` with the
/// snapshot first. Sources are host paths without `--root`.
///
/// # Errors
/// A missing spec key, or `ccache` without its directory.
pub fn mounts(o: &Opts, repos: &[(String, String)], chroot: &str) -> Result<Vec<Mount>, String> {
    let (cfg, spec) = (o.cfg, o.spec);
    let c = |k: &str| cfg.get(k).unwrap_or_default().to_string();
    let host = |p: &str| under(o.root, p).to_string_lossy().into_owned();
    let target = spec.text("target").unwrap_or_default();
    let mut table = vec![
        ("proc", "/proc".to_string(), "/proc".to_string(), Kind::Bind),
        ("dev", "/dev".into(), "/dev".into(), Kind::Bind),
        ("devpts", "/dev/pts".into(), "/dev/pts".into(), Kind::Bind),
        (
            "shm",
            "shm".into(),
            "/dev/shm".into(),
            Kind::Tmpfs("noexec,nosuid,nodev".into()),
        ),
        (
            "run",
            "tmpfs".into(),
            "/run".into(),
            Kind::Tmpfs(String::new()),
        ),
        (
            "distdir",
            host(&c("distdir")),
            c("target_distdir"),
            Kind::Bind,
        ),
    ];
    let (packages, kerncache) = cache_paths(spec, cfg, o.versioned_cachedir)?;
    if cfg.has_option("pkgcache") {
        table.push(("pkgdir", host(&packages), c("target_pkgdir"), Kind::Bind));
    }
    if let Some(gb) = cfg.get("var_tmpfs_portage") {
        table.push((
            "port_tmpdir",
            "tmpfs".into(),
            "/var/tmp/portage".into(),
            Kind::Tmpfs(format!("size={gb}G")),
        ));
    }
    if cfg.has_option("kerncache") {
        table.push((
            "kerncache",
            host(&kerncache),
            "/tmp/kerncache".into(),
            Kind::Bind,
        ));
    }
    if let Some(dir) = cfg.get("port_logdir") {
        let (rel, arch, stamp) = (
            spec.text("rel_type").unwrap_or_default(),
            spec.text("subarch").unwrap_or_default(),
            spec.text("version_stamp").unwrap_or_default(),
        );
        let sub = format!("{rel}/{target}-{arch}-{stamp}");
        table.push((
            "port_logdir",
            host(&norm(&format!("{dir}/{sub}/"))),
            "/var/log/portuale".into(),
            Kind::Bind,
        ));
    }
    if cfg.has_option("ccache") {
        let dir = std::env::var("CCACHE_DIR").unwrap_or_else(|_| "/var/tmp/ccache".into());
        if !under(o.root, &dir).is_dir() {
            return Err(format!(
                "Compiler cache support can't be enabled (can't find {dir})"
            ));
        }
        table.push(("ccache", host(&dir), "/var/tmp/ccache".into(), Kind::Bind));
    }
    if cfg.has_option("icecream") {
        table.push((
            "icecream",
            host(&c("icecream")),
            "/usr/lib/icecc/bin".into(),
            Kind::Bind,
        ));
    }
    let mut out: Vec<Mount> = table
        .into_iter()
        .map(|(id, source, target, kind)| Mount {
            id: id.into(),
            source,
            target,
            kind,
        })
        .collect();
    let basedir = c("repo_basedir");
    let root_path = if target == "stage1" {
        "/tmp/stage1root"
    } else {
        "/"
    };
    for (name, source) in repos {
        let loc = format!("{basedir}/{name}");
        out.push(Mount {
            id: format!("repo_{name}"),
            kind: if source.ends_with(".sqfs") {
                Kind::Squashfs
            } else {
                Kind::Bind
            },
            source: host(source),
            target: loc.clone(),
        });
        if root_path != "/" {
            out.push(Mount {
                id: format!("root_repo_{name}"),
                source: format!("{chroot}{loc}"),
                target: norm(&format!("{root_path}{loc}")),
                kind: Kind::Bind,
            });
        }
    }
    Ok(out)
}

fn run_mount(args: &[&str]) -> Result<(), String> {
    let o = Command::new("mount")
        .args(args)
        .output()
        .map_err(|e| format!("cannot run mount: {e}"))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!(
            "Couldn't mount: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        ))
    }
}

/// Mounts the table below `chroot` (a host path). Only call this in a private
/// mount namespace; [`in_private_namespace`] says whether that is so.
///
/// # Errors
/// A failed `mount`.
pub fn bind(
    table: &[Mount],
    chroot: &Path,
    say: &mut dyn FnMut(&str, String),
) -> Result<(), String> {
    for m in table {
        let target = under(chroot, &m.target);
        fs::create_dir_all(&target).map_err(|e| format!("{}: {e}", target.display()))?;
        let t = target.to_string_lossy().into_owned();
        let source = match m.kind {
            Kind::Bind => {
                let s = m.source.clone();
                fs::create_dir_all(&s).map_err(|e| format!("{s}: {e}"))?;
                run_mount(&["--bind", &s, &t])?;
                s
            }
            Kind::Tmpfs(ref opts) => {
                if opts.is_empty() {
                    run_mount(&["-t", "tmpfs", &m.source, &t])?;
                } else {
                    run_mount(&["-t", "tmpfs", "-o", opts, &m.source, &t])?;
                }
                m.source.clone()
            }
            Kind::Squashfs => {
                run_mount(&["-t", "squashfs", "-o", "ro,loop", &m.source, &t])?;
                m.source.clone()
            }
        };
        say("bind", format!("{}: {source} -> {t}", m.id));
    }
    Ok(())
}

/// Whether this process lives in a mount namespace of its own whose mounts
/// do not propagate to the host: its namespace differs from its parent's and
/// the mount that holds `dir` is not shared.
pub fn in_private_namespace(dir: &Path) -> bool {
    if std::env::var_os(NS_ENV).is_none() {
        return false;
    }
    let ppid = fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("PPid:").map(|v| v.trim().to_string()))
        })
        .unwrap_or_default();
    let mine = fs::read_link("/proc/self/ns/mnt").ok();
    let parent = fs::read_link(format!("/proc/{ppid}/ns/mnt")).ok();
    if mine.is_none() || mine == parent {
        return false;
    }
    let Ok(dir) = dir.canonicalize() else {
        return false;
    };
    let Ok(info) = fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    let best = info
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            let at = f.get(4)?.replace("\\040", " ");
            let dash = f.iter().position(|x| *x == "-")?;
            let shared = f.get(6..dash)?.iter().any(|x| x.starts_with("shared:"));
            dir.starts_with(&at).then_some((at.len(), shared))
        })
        .max_by_key(|(n, _)| *n);
    matches!(best, Some((_, false)))
}

/// `(target, source, fstype)` of the mounts at or below `dir`.
pub fn mounted_below(dir: &Path) -> Vec<(String, String, String)> {
    let Ok(dir) = dir.canonicalize() else {
        return Vec::new();
    };
    let Ok(info) = fs::read_to_string("/proc/self/mountinfo") else {
        return Vec::new();
    };
    info.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(' ').collect();
            let at = f.get(4)?.replace("\\040", " ");
            let dash = f.iter().position(|x| *x == "-")?;
            Path::new(&at).starts_with(&dir).then(|| {
                (
                    at,
                    f.get(dash + 2).unwrap_or(&"").to_string(),
                    f.get(dash + 1).unwrap_or(&"").to_string(),
                )
            })
        })
        .collect()
}

// ---------------------------------------------------------------- make.conf

fn shown(v: &toml_edit::Value) -> String {
    match v {
        toml_edit::Value::String(s) => s.value().clone(),
        other => other.to_string().trim().to_string(),
    }
}

fn val_of(v: &toml_edit::Item) -> Option<Val> {
    match v {
        toml_edit::Item::Value(toml_edit::Value::Array(a)) => {
            Some(Val::List(a.iter().map(shown).collect()))
        }
        toml_edit::Item::Value(toml_edit::Value::InlineTable(t)) => Some(Val::Table(
            t.iter().map(|(k, v)| (k.to_string(), list_of(v))).collect(),
        )),
        toml_edit::Item::Value(v) => Some(Val::Str(shown(v))),
        toml_edit::Item::Table(t) => Some(Val::Table(
            t.iter()
                .filter_map(|(k, v)| v.as_value().map(|v| (k.to_string(), list_of(v))))
                .collect(),
        )),
        _ => None,
    }
}

fn list_of(v: &toml_edit::Value) -> Vec<String> {
    match v {
        toml_edit::Value::Array(a) => a.iter().map(shown).collect(),
        other => vec![shown(other)],
    }
}

/// The settings of a subarch from `<sharedir>/arch/*.toml`, which catalyst
/// copies into its settings (`StageBase.__init__`).
///
/// # Errors
/// The subarch is in no arch file.
pub fn arch_settings(cfg: &Conf, root: &Path, sub: &str) -> Result<BTreeMap<String, Val>, String> {
    let share = cfg.get("sharedir").unwrap_or("/usr/share/catalyst");
    let dir = under(root, share).join("arch");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    for f in files {
        let stem = f
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let Ok(text) = fs::read_to_string(&f) else {
            continue;
        };
        let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
            continue;
        };
        for (k, v) in doc.iter() {
            if k.starts_with(&stem)
                && let Some(t) = v.as_table_like()
                && let Some(sub_t) = t.get(sub).and_then(|s| s.as_table_like())
            {
                return Ok(sub_t
                    .iter()
                    .filter_map(|(k, v)| val_of(v).map(|v| (k.to_string(), v)))
                    .collect());
            }
        }
    }
    Err(format!("Unknown host machine type {sub}"))
}

/// The variables a shell-style `make.conf` assigns (`KEY=value`, quotes,
/// `$X` and `${X}`), as snakeoil's `read_bash_dict` reads them. Anything
/// that is not an assignment is ignored.
pub fn read_makeconf(text: &str) -> BTreeMap<String, String> {
    let mut vars: BTreeMap<String, String> = BTreeMap::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let l = line.trim();
        let l = l.strip_prefix("export ").unwrap_or(l).trim_start();
        let Some((key, rest)) = l.split_once('=') else {
            continue;
        };
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let mut raw = rest.to_string();
        // A quoted value may continue on the next lines.
        if let Some(q) = raw.chars().next().filter(|c| *c == '"' || *c == '\'') {
            while raw[1..].find(q).is_none() {
                match lines.next() {
                    Some(more) => {
                        raw.push('\n');
                        raw.push_str(more);
                    }
                    None => break,
                }
            }
        }
        vars.insert(key.to_string(), expand(&raw, &vars));
    }
    vars
}

/// One shell word with quotes removed and variables replaced; text after an
/// unquoted `#` is a comment.
fn expand(raw: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    let mut chars = raw.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match (c, quote) {
            ('\'', None) => quote = Some('\''),
            ('"', None) => quote = Some('"'),
            (q, Some(open)) if q == open => quote = None,
            ('#', None) => break,
            (c, None) if c.is_whitespace() => break,
            ('$', Some('"') | None) => {
                let braced = chars.peek() == Some(&'{');
                if braced {
                    chars.next();
                }
                let mut name = String::new();
                while let Some(&n) = chars.peek() {
                    if n.is_ascii_alphanumeric() || n == '_' {
                        name.push(n);
                        chars.next();
                    } else {
                        break;
                    }
                }
                if braced && chars.peek() == Some(&'}') {
                    chars.next();
                }
                out.push_str(vars.get(&name).map_or("", String::as_str));
            }
            ('\\', Some('"') | None) => {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            }
            (c, _) => out.push(c),
        }
    }
    out
}

fn spec_val(spec: &Spec, key: &str) -> Option<Val> {
    let e = spec.entry(key).filter(|e| !e.none)?;
    Some(if e.tokens.len() == 1 {
        Val::Str(e.tokens[0].clone())
    } else {
        Val::List(e.tokens.clone())
    })
}

/// The settings `make.conf` is written from: the subarch's table, then the
/// values of the seed's `make.conf` (for `stage1`, the spec's lowercase keys
/// for the flags and `chost`).
///
/// # Errors
/// The subarch is unknown.
pub fn settings(
    o: &Opts,
    seed_makeconf: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, Val>, String> {
    let sub = o.spec.text("subarch").ok_or("subarch is needed")?;
    let mut s = arch_settings(o.cfg, o.root, &sub)?;
    let stage1 = o.spec.text("target").as_deref() == Some("stage1");
    for key in ["CBUILD", "CHOST"]
        .into_iter()
        .chain(FLAGS)
        .filter(|k| !stage1 || matches!(*k, "CBUILD" | "ASFLAGS"))
    {
        if let Some(v) = seed_makeconf.get(key) {
            s.insert(key.to_string(), Val::Str(v.clone()));
        }
    }
    if stage1 {
        for key in ["CHOST"].into_iter().chain(FLAGS) {
            if key == "ASFLAGS" {
                continue;
            }
            if let Some(v) = spec_val(o.spec, &key.to_lowercase()) {
                s.insert(key.to_string(), v);
            }
        }
    }
    Ok(s)
}

/// The text of the chroot's `make.conf`: `write_make_conf(setup=True)` when `setup`,
/// else the clean one of `--finish` (no `catalyst_use` unless `sticky-config`).
///
/// # Errors
/// A flag is set but `COMMON_FLAGS` is not (catalyst fails there too).
pub fn make_conf(o: &Opts, s: &BTreeMap<String, Val>, setup: bool) -> Result<String, String> {
    let mut t = String::from(
        "# These settings were set by the catalyst build script that automatically\n\
         # built this stage.\n\
         # Please consult /usr/share/portage/config/make.conf.example for a more\n\
         # detailed example.\n",
    );
    for f in FLAGS {
        if matches!(f, "LDFLAGS" | "ASFLAGS") {
            if !s.contains_key(f) {
                continue;
            }
            t.push_str(&format!("# {f} is unsupported.  USE AT YOUR OWN RISK!\n"));
        }
        let same = match (s.get(f), s.get("COMMON_FLAGS")) {
            (Some(v), Some(c)) => v == c,
            (Some(_), None) if f != "COMMON_FLAGS" => {
                return Err("COMMON_FLAGS is not set for this subarch".into());
            }
            _ => false,
        };
        match s.get(f) {
            None => t.push_str(&format!("{f}=\"${{COMMON_FLAGS}}\"\n")),
            Some(_) if f != "COMMON_FLAGS" && same => {
                t.push_str(&format!("{f}=\"${{COMMON_FLAGS}}\"\n"));
            }
            Some(v) => t.push_str(&format!("{f}=\"{}\"\n", v.joined())),
        }
    }
    if let Some(v) = s.get("CBUILD") {
        t.push_str(&format!(
            "\n# This should not be changed unless you know exactly what you are doing.  You\n\
             # should probably be using a different stage, instead.\nCBUILD=\"{}\"\n",
            v.joined()
        ));
    }
    if let Some(v) = s.get("CHOST") {
        t.push_str(&format!(
            "\n# WARNING: Changing your CHOST is not something that should be done lightly.\n\
             # Please consult https://wiki.gentoo.org/wiki/Changing_the_CHOST_variable before changing.\n\
             CHOST=\"{}\"\n",
            v.joined()
        ));
    }
    let list = |key: &str| -> Vec<String> {
        match s.get(key) {
            Some(Val::List(l)) => l.clone(),
            Some(Val::Str(x)) => x.split_whitespace().map(String::from).collect(),
            _ => Vec::new(),
        }
    };
    let spec_list = |suffix: &str| -> Vec<String> {
        let target = o.spec.text("target").unwrap_or_default();
        o.spec
            .entry(&format!("{target}/{suffix}"))
            .map(|e| e.tokens.clone())
            .unwrap_or_default()
    };
    if o.cfg.has_option("bindist") {
        t.push_str("\n# NOTE: This stage was built with the bindist USE flag enabled\n");
    }
    let mut use_vars: Vec<String> = Vec::new();
    if setup || o.cfg.has_option("sticky-config") {
        use_vars.extend(spec_list("catalyst_use"));
        if o.cfg.has_option("bindist") {
            use_vars.push("bindist".into());
        }
    }
    use_vars.extend(list("HOSTUSE"));
    use_vars.extend(spec_list("use"));
    if !use_vars.is_empty() {
        t.push_str(
            "# These are the USE and USE_EXPAND flags that were used for\n\
             # building in addition to what is provided by the profile.\n",
        );
        use_vars.sort();
        use_vars.dedup();
        t.push_str(&format!("USE=\"{}\"\n", use_vars.join(" ")));
    }
    if let Some(Val::Table(rows)) = s.get("HOSTUSEEXPAND") {
        for (name, values) in rows {
            t.push_str(&format!("{name}=\"{}\"\n", values.join(" ")));
        }
    }
    for (key, default, var) in [
        ("target_distdir", "/var/cache/distfiles", "DISTDIR"),
        ("target_pkgdir", "/var/cache/binpkgs", "PKGDIR"),
    ] {
        let v = o.cfg.get(key).unwrap_or(default);
        if v != default {
            t.push_str(&format!("{var}=\"{v}\"\n"));
        }
    }
    t.push_str(
        "\n# This sets the language of build output to English.\n\
         # Please keep this setting intact when reporting bugs.\n\
         LC_MESSAGES=C.UTF-8\n",
    );
    Ok(t)
}

/// The text of `binrepos.conf`, when `binhost` and `binrepo_path` are both set.
pub fn binrepos_conf(o: &Opts) -> Option<String> {
    let host = o.cfg.get("binhost").filter(|h| !h.is_empty())?;
    let path = o.spec.text("binrepo_path")?;
    Some(format!(
        "# These settings were set by the catalyst build script that automatically\n\
         # built this stage.\n# Please consider using a local mirror.\n\n\
         [gentoo]\npriority = 1\nsync-uri = {host}{path}\n\
         location = /var/cache/binhost/gentoo\nverify-signature = true\n"
    ))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    fs::write(path, text).map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// `chroot_setup`: `resolv.conf`, interpreters, `envscript`, `hosts`,
/// `make.conf`, `binrepos.conf`, the resume point and the jobserver sandbox
/// file, all below `chroot`.
///
/// # Errors
/// A missing interpreter or `envscript`, an unknown subarch, an unwritable file.
pub fn chroot_setup(
    o: &Opts,
    chroot: &Path,
    resume_dir: &Path,
    say: &mut dyn FnMut(&str, String),
) -> Result<(), String> {
    let make_conf_path = under(chroot, "/etc/portage/make.conf");
    let seed = fs::read_to_string(&make_conf_path)
        .map(|t| read_makeconf(&t))
        .unwrap_or_default();
    let s = settings(o, &seed)?;
    let autoresume = o.cfg.has_option("autoresume");
    if autoresume && resume_dir.join("chroot_setup").exists() {
        say("chroot_setup", "resume point detected, skipped".into());
        return Ok(());
    }
    let copy = |from: &Path, to: &Path| -> Result<(), String> {
        fs::copy(from, to)
            .map(|_| ())
            .map_err(|e| format!("{} to {}: {e}", from.display(), to.display()))
    };
    copy(
        Path::new("/etc/resolv.conf"),
        &under(chroot, "/etc/resolv.conf"),
    )?;
    for i in o
        .spec
        .entry("interpreter")
        .map(|e| e.tokens.clone())
        .unwrap_or_default()
    {
        if !Path::new(&i).exists() {
            return Err(format!("Can't find interpreter {i}"));
        }
        let to = under(chroot, &i);
        if to.exists() {
            fs::rename(&to, format!("{}.catalyst", to.display())).map_err(|e| e.to_string())?;
        }
        if let Some(d) = to.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        copy(Path::new(&i), &to)?;
        say("chroot_setup", format!("interpreter {i}"));
    }
    if let Some(script) = o.cfg.get("envscript") {
        if !under(o.root, script).exists() {
            return Err(format!("Can't find envscript {script}"));
        }
        copy(&under(o.root, script), &under(chroot, "/tmp/envscript"))?;
    }
    let hosts = under(chroot, "/etc/hosts");
    if hosts.exists() {
        fs::rename(&hosts, format!("{}.catalyst", hosts.display())).map_err(|e| e.to_string())?;
        copy(Path::new("/etc/hosts"), &hosts)?;
    }
    write(&make_conf_path, &make_conf(o, &s, true)?)?;
    say(
        "chroot_setup",
        format!("wrote {}", make_conf_path.display()),
    );
    // A stage3 has no user `repos.conf`, only the global one; the builder wants
    // the user path to exist, so give it the global text.
    let user_repos = under(chroot, "/etc/portage/repos.conf");
    let global_repos = under(chroot, "/usr/share/portage/config/repos.conf");
    if user_repos.symlink_metadata().is_err() && global_repos.is_file() {
        let f = user_repos.join("gentoo.conf");
        write(
            &f,
            &fs::read_to_string(&global_repos).map_err(|e| e.to_string())?,
        )?;
        say("chroot_setup", format!("wrote {}", f.display()));
    }
    if let Some(text) = binrepos_conf(o) {
        let f = under(chroot, "/etc/portage/binrepos.conf/gentoo.conf");
        write(&f, &text)?;
        say("chroot_setup", format!("wrote {}", f.display()));
    }
    if autoresume {
        fs::create_dir_all(resume_dir).map_err(|e| e.to_string())?;
        fs::write(resume_dir.join("chroot_setup"), "").map_err(|e| e.to_string())?;
    }
    if let Some(fifo) = o.cfg.get("jobserver-fifo") {
        write(
            &under(chroot, "/etc/sandbox.d/99catalyst"),
            &format!("SANDBOX_WRITE=\"{fifo}\""),
        )?;
    }
    Ok(())
}

/// Inside the private namespace: mounts, then `chroot_setup`. `repos` is
/// `(name, source)`, the snapshot first.
///
/// # Errors
/// Not in a private mount namespace, or any failure of `bind` and `chroot_setup`.
pub fn setup(
    o: &Opts,
    repos: &[(String, String)],
    say: &mut dyn FnMut(&str, String),
) -> Result<(), String> {
    let (chroot_s, resume_s, _) = chroot_paths(o.spec, o.cfg)?;
    let chroot = under(o.root, &chroot_s);
    if !chroot.is_dir() {
        return Err(format!(
            "{} does not exist: run --prepare first",
            chroot.display()
        ));
    }
    if !in_private_namespace(&chroot) {
        return Err(
            "refusing to mount outside a private mount namespace; run --setup, which makes one"
                .into(),
        );
    }
    let table = mounts(o, repos, &chroot.to_string_lossy())?;
    bind(&table, &chroot, say)?;
    chroot_setup(o, &chroot, &under(o.root, &resume_s), say)?;
    for (at, source, fstype) in mounted_below(&chroot) {
        say("mounted", format!("{at} ({fstype}, {source})"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::applets::{catalyst_conf as conf, catalyst_spec as specs};

    const SPEC: &str = "subarch: amd64\ntarget: stage1\nversion_stamp: 1\nrel_type: default\n\
        profile: p\nsnapshot_treeish: abc\nsource_subpath: default/s\ninterpreter: /bin/sh\n";

    /// A root with one arch table and the pieces `chroot_setup` reads.
    fn fixture(
        name: &str,
        conf_text: &str,
        spec_text: &str,
    ) -> (portage_util::TempDir, Conf, Spec) {
        let r = portage_util::TempDir::new(&format!("sestante-setup-unit-{name}"));
        fs::create_dir_all(r.join("usr/share/catalyst/arch")).unwrap();
        fs::write(
            r.join("usr/share/catalyst/arch/amd64.toml"),
            "[amd64.amd64]\nCOMMON_FLAGS = \"-O2 -pipe\"\nCHOST = \"x86_64-pc-linux-gnu\"\n\
             HOSTUSE = [ \"mmx\",]\n[amd64.amd64.HOSTUSEEXPAND]\nCPU_FLAGS_X86 = [ \"mmx\", \"sse\",]\n",
        )
        .unwrap();
        let cfg = conf::build(&[conf::read(conf_text).unwrap()]);
        (r, cfg, specs::parse(spec_text).0)
    }

    #[test]
    fn norm_removes_dots_and_double_slashes() {
        assert_eq!(norm("/a//b/./c/../d/"), "/a/b/d");
    }

    #[test]
    fn a_shell_make_conf_is_read_with_quotes_and_variables() {
        let v = read_makeconf(
            "# c\nCOMMON_FLAGS=\"-O2 -pipe\"\nCFLAGS=\"${COMMON_FLAGS}\"\nexport X='a b' # note\nUSE=\"a\nb\"\nnot an assignment\n",
        );
        assert_eq!(v["COMMON_FLAGS"], "-O2 -pipe");
        assert_eq!(v["CFLAGS"], "-O2 -pipe");
        assert_eq!(v["X"], "a b");
        assert_eq!(v["USE"], "a\nb");
    }

    #[test]
    fn outside_a_namespace_the_guard_says_no() {
        assert!(!in_private_namespace(Path::new("/")));
    }

    #[test]
    fn the_mount_table_follows_catalyst_and_adds_the_stage1_root_repos() {
        let (r, cfg, spec) = fixture(
            "table",
            "options = [\"pkgcache\"]\nvar_tmpfs_portage = 4\n",
            SPEC,
        );
        let o = Opts {
            cfg: &cfg,
            spec: &spec,
            root: &r,
            versioned_cachedir: false,
        };
        let repos = [("gentoo".to_string(), "/s/gentoo-abc.sqfs".to_string())];
        let t = mounts(&o, &repos, "/c").unwrap();
        let ids: Vec<&str> = t.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "proc",
                "dev",
                "devpts",
                "shm",
                "run",
                "distdir",
                "pkgdir",
                "port_tmpdir",
                "repo_gentoo",
                "root_repo_gentoo"
            ]
        );
        assert_eq!(t[3].kind, Kind::Tmpfs("noexec,nosuid,nodev".into()));
        assert_eq!(t[7].kind, Kind::Tmpfs("size=4G".into()));
        assert_eq!(t[8].kind, Kind::Squashfs);
        assert_eq!(t[8].target, "/var/db/repos/gentoo");
        assert_eq!(t[9].source, "/c/var/db/repos/gentoo");
        assert_eq!(t[9].target, "/tmp/stage1root/var/db/repos/gentoo");
        assert!(
            t[6].source
                .ends_with("/var/tmp/catalyst/packages/default/stage1-amd64")
        );
    }

    #[test]
    fn make_conf_names_every_source_of_a_setting() {
        let (r, cfg, spec) = fixture(
            "makeconf",
            "options = [\"bindist\"]\ntarget_distdir = \"/d\"\n",
            &SPEC.replace("stage1", "stage4"),
        );
        let o = Opts {
            cfg: &cfg,
            spec: &spec,
            root: &r,
            versioned_cachedir: false,
        };
        let seed = read_makeconf("CFLAGS=\"-O3\"\nCBUILD=\"x\"\nLDFLAGS=\"-Wl,-O1\"\n");
        let text = make_conf(&o, &settings(&o, &seed).unwrap(), true).unwrap();
        assert!(
            text.contains(
                "COMMON_FLAGS=\"-O2 -pipe\"\nCFLAGS=\"-O3\"\nCXXFLAGS=\"${COMMON_FLAGS}\"\n"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "# LDFLAGS is unsupported.  USE AT YOUR OWN RISK!\nLDFLAGS=\"-Wl,-O1\"\n"
            )
        );
        assert!(
            text.contains("CBUILD=\"x\"")
                && text
                    .contains("USE=\"bindist mmx\"\nCPU_FLAGS_X86=\"mmx sse\"\nDISTDIR=\"/d\"\n"),
            "{text}"
        );
    }

    #[test]
    fn stage1_takes_its_flags_from_the_spec_not_from_the_seed() {
        let (r, cfg, spec) = fixture(
            "stage1",
            "options = []\n",
            &format!("{SPEC}cflags: -O1 -g\nchost: z-linux\n"),
        );
        let o = Opts {
            cfg: &cfg,
            spec: &spec,
            root: &r,
            versioned_cachedir: false,
        };
        let seed = read_makeconf("CFLAGS=\"-O3\"\nCHOST=\"seed\"\n");
        let text = make_conf(&o, &settings(&o, &seed).unwrap(), true).unwrap();
        assert!(
            text.contains("CFLAGS=\"-O1 -g\"\n") && text.contains("CHOST=\"z-linux\""),
            "{text}"
        );
    }

    #[test]
    fn chroot_setup_writes_the_files_and_the_resume_point() {
        let (r, cfg, spec) = fixture(
            "setup",
            "options = [\"autoresume\"]\nbinhost = \"https://h/\"\njobserver-fifo = \"/fifo\"\n",
            &format!("{SPEC}binrepo_path: x/y\n"),
        );
        let o = Opts {
            cfg: &cfg,
            spec: &spec,
            root: &r,
            versioned_cachedir: false,
        };
        let chroot = r.join("chroot");
        fs::create_dir_all(chroot.join("etc/portage")).unwrap();
        fs::write(chroot.join("etc/hosts"), "old\n").unwrap();
        let global = "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = /var/db/repos/gentoo\n";
        fs::create_dir_all(chroot.join("usr/share/portage/config")).unwrap();
        fs::write(chroot.join("usr/share/portage/config/repos.conf"), global).unwrap();
        let resume = r.join("resume");
        let mut said = Vec::new();
        chroot_setup(&o, &chroot, &resume, &mut |s, m| {
            said.push(format!("{s}: {m}"))
        })
        .unwrap();
        assert!(
            chroot.join("etc/make.conf").exists() || chroot.join("etc/portage/make.conf").exists()
        );
        assert_eq!(
            fs::read_to_string(chroot.join("etc/hosts.catalyst")).unwrap(),
            "old\n"
        );
        assert!(chroot.join("bin/sh").exists() && chroot.join("etc/resolv.conf").exists());
        assert!(
            fs::read_to_string(chroot.join("etc/portage/binrepos.conf/gentoo.conf"))
                .unwrap()
                .contains("sync-uri = https://h/x/y")
        );
        assert_eq!(
            fs::read_to_string(chroot.join("etc/sandbox.d/99catalyst")).unwrap(),
            "SANDBOX_WRITE=\"/fifo\""
        );
        assert_eq!(
            fs::read_to_string(chroot.join("etc/portage/repos.conf/gentoo.conf")).unwrap(),
            global,
            "a seed without a user repos.conf gets the global one"
        );
        assert!(resume.join("chroot_setup").exists());
        let n = said.len();
        chroot_setup(&o, &chroot, &resume, &mut |s, m| {
            said.push(format!("{s}: {m}"))
        })
        .unwrap();
        assert!(said[n].contains("resume point detected"), "{said:?}");
    }

    /// Files written by the real catalyst 4.2.0 `chroot_setup`, recorded by
    /// `LLM/tools/catalyst/compare_setup.py`; ours must be the same.
    #[test]
    fn real_catalyst_cases() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/catalyst_setup");
        let mut n = 0;
        for case in fs::read_dir(&dir).unwrap().flatten() {
            let d = case.path();
            let read = |f: &str| fs::read_to_string(d.join(f)).ok();
            let (spec_t, conf_t) = (read("spec").unwrap(), read("conf").unwrap());
            let name = d.file_name().unwrap().to_string_lossy().into_owned();
            let r = portage_util::TempDir::new(&format!("sestante-setup-real-{name}"));
            fs::create_dir_all(r.join("usr/share/catalyst/arch")).unwrap();
            fs::write(
                r.join("usr/share/catalyst/arch/amd64.toml"),
                read("arch.toml").unwrap(),
            )
            .unwrap();
            let cfg = conf::build(&[conf::read(&conf_t).unwrap()]);
            let spec = specs::parse(&spec_t).0;
            let o = Opts {
                cfg: &cfg,
                spec: &spec,
                root: &r,
                versioned_cachedir: false,
            };
            let seed = read_makeconf(&read("seed.make.conf").unwrap_or_default());
            let s = settings(&o, &seed).unwrap();
            if let Some(want) = read("expected.make.conf") {
                assert_eq!(make_conf(&o, &s, true).unwrap(), want, "{name}: make.conf");
            }
            if let Some(want) = read("expected.binrepos.conf") {
                assert_eq!(binrepos_conf(&o).unwrap(), want, "{name}: binrepos.conf");
            } else {
                assert!(binrepos_conf(&o).is_none(), "{name}: binrepos.conf");
            }
            n += 1;
        }
        assert!(n >= 7, "only {n} cases");
    }
}
