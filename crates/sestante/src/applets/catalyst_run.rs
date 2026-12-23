//! `catalyst --run`: the `run_local` and `preclean` steps of a stage1, stage2
//! or stage3 build. catalyst runs `targets/<stage>/chroot.sh` and
//! `preclean-chroot.sh` in the chroot; here the same steps are done by
//! portuale: the files are edited from the host, and every package manager call
//! is one [`Call`] that a chroot executes. The calls are data, so a test sees
//! them without a chroot. Nothing is built unless the caller's `exec` does.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::catalyst_setup::{Opts, Val, read_makeconf, settings, under};

// The seed has no usable database to ask, so the plain file is emptied directly.
const WORLD: &str = "var/lib/portage/world";
const MAKE_CONF: &str = "etc/portage/make.conf";
/// Where the builder lives inside the chroot.
const BIN: &str = "usr/local/bin";
const STAGE1_ROOT: &str = "/tmp/stage1root";

/// One program run in the chroot, with the environment the step sets.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub env: Vec<(String, String)>,
    pub argv: Vec<String>,
}

type Exec<'a> = &'a mut dyn FnMut(&Call) -> Result<(), String>;
type Say<'a> = &'a mut dyn FnMut(&str, String);

/// Copies the builder into the chroot: `portuale` and `sestante` from `dir`,
/// and the names the build scripts call (`emerge`, `portageq`, `etc-update`,
/// `env-update`).
///
/// # Errors
/// A binary is missing in `dir` or cannot be written.
pub fn install_builder(chroot: &Path, dir: &Path) -> Result<(), String> {
    let bin = chroot.join(BIN);
    fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
    for name in ["portuale", "sestante"] {
        let from = dir.join(name);
        let to = bin.join(name);
        let _ = fs::remove_file(&to);
        fs::copy(&from, &to).map_err(|e| format!("{}: {e}", from.display()))?;
        fs::set_permissions(&to, fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    }
    for (link, target) in [
        ("emerge", "portuale"),
        ("portageq", "portuale"),
        ("etc-update", "sestante"),
        ("env-update", "sestante"),
    ] {
        let to = bin.join(link);
        let _ = fs::remove_file(&to);
        std::os::unix::fs::symlink(target, &to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    Ok(())
}

/// Takes the builder out of the chroot again, so it is not in the stage.
pub fn remove_builder(chroot: &Path) {
    let bin = chroot.join(BIN);
    for name in [
        "portuale",
        "sestante",
        "emerge",
        "portageq",
        "etc-update",
        "env-update",
    ] {
        let _ = fs::remove_file(bin.join(name));
    }
}

/// Runs `call` in `chroot` through a login shell, so that `/etc/profile` (the
/// `PATH` of `env.d`) and `/tmp/envscript` apply, as `update_env_settings` does.
///
/// # Errors
/// `chroot` cannot start or the program exits non-zero.
pub fn exec_in_chroot(chroot: &Path, call: &Call) -> Result<(), String> {
    let status = Command::new("chroot")
        .arg(chroot)
        .args([
            "/bin/bash",
            "-lc",
            "[ -f /tmp/envscript ] && . /tmp/envscript; exec \"$@\"",
            "sh",
        ])
        .args(&call.argv)
        .envs(call.env.iter().map(|(k, v)| (k, v)))
        .status()
        .map_err(|e| format!("chroot: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{} failed: {status}", call.argv.join(" ")))
    }
}

/// The package atoms of the profile's `packages.build`, each replaced by the
/// entry of `packages` that names the same package (a `*` in front dropped).
/// This is `targets/stage1/build.py`, from the stacked profile files.
///
/// # Errors
/// The list is empty: the profile is broken.
pub fn build_packages(chroot: &Path) -> Result<Vec<String>, String> {
    let chain = super::eixprofile::chain(chroot)?;
    let stack = |file: &str| -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for dir in &chain {
            for line in super::eixprofile::lines(&dir.join(file)) {
                if let Some(rm) = line.strip_prefix('-') {
                    out.retain(|x| x != rm);
                } else if !out.contains(&line) {
                    out.push(line);
                }
            }
        }
        out
    };
    let system = stack("packages");
    let mut build = stack("packages.build");
    for pkg in &system {
        let key = dep_key(pkg);
        if let Some(i) = build.iter().position(|b| *b == key) {
            build[i] = pkg.strip_prefix('*').unwrap_or(pkg).to_string();
        }
    }
    if build.is_empty() {
        return Err(
            "the profile is broken: no build packages from its packages files; check the \
             /etc/portage/make.profile link"
                .into(),
        );
    }
    Ok(build)
}

/// `category/package` of an atom (`dep_getkey`): no `*`, operator, version,
/// slot or USE dependencies.
fn dep_key(atom: &str) -> String {
    let a = atom.trim_start_matches(['*', '!']);
    let has_op = a.starts_with(['<', '>', '=', '~']);
    let a = a.trim_start_matches(['<', '>', '=', '~']);
    let a = a.split(['[', ':']).next().unwrap_or(a);
    let a = a.strip_suffix('*').unwrap_or(a);
    if !has_op {
        return a.to_string();
    }
    let at = a.find('/').map_or(0, |s| s + 1);
    let bytes = a.as_bytes();
    for i in at..a.len().saturating_sub(1) {
        if bytes[i] == b'-' && bytes[i + 1].is_ascii_digit() {
            return a[..i].to_string();
        }
    }
    a.to_string()
}

/// What the steps need to know about the build.
struct Ctx<'a, 'b> {
    o: &'a Opts<'a>,
    chroot: &'a Path,
    exec: Exec<'b>,
    say: Say<'b>,
    /// `/` or `/tmp/stage1root`.
    root: &'static str,
    target: String,
}

impl Ctx<'_, '_> {
    fn option(&self, name: &str) -> bool {
        self.o.cfg.has_option(name)
            || self
                .o
                .spec
                .entry("options")
                .is_some_and(|e| e.tokens.iter().any(|t| t == name))
    }

    fn setting(&self, key: &str) -> Option<String> {
        self.o
            .spec
            .text(key)
            .or_else(|| self.o.cfg.get(key).map(String::from))
    }

    fn make_conf(&self) -> PathBuf {
        self.chroot.join(MAKE_CONF)
    }

    fn make_conf_exists(&self) -> bool {
        self.make_conf().exists()
    }

    /// Appends a line to `make.conf`.
    fn append(&self, line: &str) -> Result<(), String> {
        use std::io::Write;
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(self.make_conf())
            .map_err(|e| format!("{}: {e}", self.make_conf().display()))?;
        writeln!(f, "{line}").map_err(|e| e.to_string())
    }

    /// `sed -i '/…/d'`: drops the lines of `make.conf` for which `hit` holds.
    fn drop_lines(&self, hit: &dyn Fn(&str) -> bool) -> Result<(), String> {
        let path = self.make_conf();
        let Ok(text) = fs::read_to_string(&path) else {
            return Ok(());
        };
        let kept: String = text
            .lines()
            .filter(|l| !hit(l))
            .map(|l| format!("{l}\n"))
            .collect();
        fs::write(&path, kept).map_err(|e| format!("{}: {e}", path.display()))
    }

    fn chost(&self) -> String {
        let seed = fs::read_to_string(self.make_conf())
            .map(|t| read_makeconf(&t))
            .unwrap_or_default();
        if let Ok(s) = settings(self.o, &seed)
            && let Some(Val::Str(c)) = s.get("CHOST")
        {
            return c.clone();
        }
        self.setting("chost")
            .or_else(|| {
                let chain = super::eixprofile::chain(self.chroot).ok()?;
                super::eixprofile::variable(&chain, "CHOST")
            })
            .unwrap_or_default()
    }

    fn arch_list(&self, key: &str) -> String {
        let seed = fs::read_to_string(self.make_conf())
            .map(|t| read_makeconf(&t))
            .unwrap_or_default();
        match settings(self.o, &seed)
            .ok()
            .and_then(|s| s.get(key).cloned())
        {
            Some(Val::List(l)) => l.join(" "),
            Some(Val::Str(s)) => s,
            _ => String::new(),
        }
    }

    /// `setup_emerge_opts`; `seed_update` is the `update_seed=yes` phase.
    fn emerge_opts(&self, seed_update: bool) -> Vec<String> {
        let mut v = vec![
            if self.option("verbose") {
                "--verbose"
            } else {
                "--quiet"
            }
            .to_string(),
        ];
        if self.option("fetch") {
            v.push("--fetchonly".into());
        }
        if let Some(j) = self.setting("jobs") {
            v.extend(["--jobs".into(), j]);
        }
        if let Some(l) = self.setting("load-average") {
            v.extend(["--load-average".into(), l]);
        }
        if self.option("pkgcache") && !seed_update {
            v.extend(
                [
                    "--usepkg",
                    "--buildpkg",
                    "--binpkg-respect-use=y",
                    "--newuse",
                ]
                .map(String::from),
            );
        }
        v
    }

    /// `run_merge`: one `emerge` in `root` with `opts` then `args`; `scope` is
    /// `(root, features, CONFIG_PROTECT)`, where `features` is the `FEATURES` of
    /// `setup_features` and is off where the script has none.
    fn merge(
        &mut self,
        (root, features, config_protect): (&str, bool, &str),
        opts: &[String],
        args: &[&str],
    ) -> Result<(), String> {
        let mut env: Vec<(String, String)> = vec![
            ("ROOT".into(), root.into()),
            ("EMERGE_WARNING_DELAY".into(), "0".into()),
            ("CLEAN_DELAY".into(), "0".into()),
            ("CONFIG_PROTECT".into(), config_protect.into()),
            ("PORTUALE_STAGE_BUILD".into(), "1".into()),
            ("PORTUALE_ALLOW_RUNNING_ROOT_WRITES".into(), "1".into()),
        ];
        if features {
            env.push((
                "FEATURES".into(),
                "-news binpkg-multi-instance clean-logs parallel-install".into(),
            ));
        }
        let mut argv = vec![format!("/{BIN}/emerge")];
        argv.extend(opts.iter().cloned());
        argv.extend(args.iter().map(|s| (*s).to_string()));
        if self.option("verbose") {
            let mut pretend = argv.clone();
            pretend.insert(1 + opts.len(), "-pt".into());
            (self.exec)(&Call {
                env: env.clone(),
                argv: pretend,
            })?;
        }
        (self.say)("emerge", format!("ROOT={root} {}", argv[1..].join(" ")));
        (self.exec)(&Call { env, argv })
    }

    fn update_env(&mut self) -> Result<(), String> {
        if self.chroot.join("usr/sbin/env-update").exists() {
            (self.exec)(&Call {
                env: Vec::new(),
                argv: vec!["/usr/sbin/env-update".into()],
            })?;
        }
        Ok(())
    }

    /// `setup_gcc` and `setup_binutils`: select the first toolchain of the CHOST.
    fn select_toolchain(&mut self, tool: &str, dir: &str) -> Result<(), String> {
        if !self.chroot.join("usr/bin").join(tool).exists() {
            return Ok(());
        }
        let chost = self.chost();
        let mut found: Vec<String> = fs::read_dir(under(
            self.chroot,
            &format!("{}/etc/env.d/{dir}", self.root.trim_end_matches('/')),
        ))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(&format!("{chost}-")))
        .collect();
        found.sort();
        let pick = found.into_iter().next().unwrap_or_else(|| "1".into());
        // `preclean-chroot.sh` exports `ROOT`. The stage root has no profile link, so
        // `gcc-config` cannot ask Portage for `CHOST` there and trusts the environment.
        let env = vec![
            ("ROOT".to_string(), self.root.to_string()),
            ("CHOST".to_string(), chost.clone()),
        ];
        (self.exec)(&Call {
            env: env.clone(),
            argv: vec![format!("/usr/bin/{tool}"), pick],
        })?;
        if self.chroot.join("usr/sbin/env-update").exists() {
            (self.exec)(&Call {
                env,
                argv: vec!["/usr/sbin/env-update".into()],
            })?;
        }
        Ok(())
    }

    /// `cleanup_stages`: depclean for stage3, an empty world file, the
    /// `bindist` lines of `make.conf` and the logs.
    fn cleanup_stages(&mut self) -> Result<(), String> {
        if self.target == "stage3" {
            self.merge(("/", false, "-*"), &[], &["--depclean", "--with-bdeps=y"])?;
        }
        let world = self.chroot.join(WORLD);
        if let Some(d) = world.parent() {
            fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        fs::write(&world, "").map_err(|e| format!("{}: {e}", world.display()))?;
        self.drop_lines(&|l| l.contains("USE=\"${USE} bindist\""))?;
        self.drop_lines(&|l| l.contains("USE=\"bindist\""))?;
        let _ = fs::remove_file(self.chroot.join("var/log/emerge.log"));
        for e in fs::read_dir(self.chroot.join("var/log/portage/elog"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let _ = fs::remove_file(e.path());
        }
        Ok(())
    }

    fn refuse_unsupported(&self) -> Result<(), String> {
        for opt in ["ccache", "distcc", "icecream"] {
            if self.option(opt) {
                return Err(format!(
                    "the {opt} option is not supported by --run yet; remove it from the configuration"
                ));
            }
        }
        Ok(())
    }

    fn stage1_run(&mut self) -> Result<(), String> {
        let bindist = if self.option("bindist") {
            "bindist"
        } else {
            ""
        };
        let stage = under(self.chroot, STAGE1_ROOT);
        for d in ["etc", "etc/portage"] {
            fs::create_dir_all(stage.join(d)).map_err(|e| e.to_string())?;
        }
        if self.make_conf_exists() {
            fs::copy(self.make_conf(), stage.join(MAKE_CONF)).map_err(|e| e.to_string())?;
        }
        let packages = build_packages(self.chroot)?;
        let chain = super::eixprofile::chain(self.chroot)?;
        let bootstrap = super::eixprofile::variable(&chain, "BOOTSTRAP_USE").unwrap_or_default();
        self.globals_to_zstd();
        let use_line = format!("USE=\"{bindist} \"");
        if self.make_conf_exists() {
            self.append(&use_line)?;
        }
        match self.setting("update_seed").as_deref() {
            Some("yes") => {
                (self.say)("update_seed", "updating the seed stage".into());
                let opts = self.emerge_opts(true);
                match self.setting("update_seed_command") {
                    Some(c) => {
                        let mut args = vec!["--buildpkg=n"];
                        let words: Vec<String> = c.split_whitespace().map(String::from).collect();
                        args.extend(words.iter().map(String::as_str));
                        self.merge(("/", true, "-*"), &opts, &args)?;
                    }
                    None => self.merge(
                        ("/", true, "-*"),
                        &opts,
                        &["--buildpkg=n", "--update", "--deep", "--newuse", "@world"],
                    )?,
                }
            }
            Some("no") | None => (self.say)("update_seed", "skipped".into()),
            Some(other) => return Err(format!("Invalid setting for update_seed: {other}")),
        }
        let opts = self.emerge_opts(false);
        self.drop_lines(&|l| l.starts_with(&use_line))?;
        fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
        if self.make_conf_exists() {
            self.append("USE=\" build\"")?;
        }
        self.merge(
            (STAGE1_ROOT, true, "-*"),
            &opts,
            &["--oneshot", "--nodeps", "sys-apps/baselayout"],
        )?;
        self.drop_lines(&|l| l.contains("USE=\" build\""))?;
        let locales = "\nC.UTF-8 UTF-8\n";
        fs::write(self.chroot.join("etc/locale.gen"), locales).map_err(|e| e.to_string())?;
        for etc in [self.chroot.join("etc"), stage.join("etc")] {
            let d = etc.join("env.d");
            fs::create_dir_all(&d).map_err(|e| e.to_string())?;
            fs::write(d.join("02locale"), "LANG=C.UTF-8\n").map_err(|e| e.to_string())?;
        }
        self.update_env()?;
        if self.make_conf_exists() {
            // catalyst exports no `CATALYST_USE` or `HOSTUSEEXPAND` to the script
            // (see the code note), so they are empty here too.
            self.append(&format!("CATALYST_USE=\"-* build {bindist} \""))?;
            self.append(&format!(
                "USE=\"${{CATALYST_USE}} {bootstrap} {}\"",
                self.arch_list("HOSTUSE")
            ))?;
        }
        let mut args = vec!["--implicit-system-deps=n", "--oneshot"];
        args.extend(packages.iter().map(String::as_str));
        self.merge((STAGE1_ROOT, true, "-*"), &opts, &args)?;
        self.locale_gen()?;
        self.drop_lines(&|l| l.starts_with("CATALYST_USE"))?;
        self.drop_lines(&|l| l.starts_with("USE=\"${CATALYST_USE}"))?;
        Ok(())
    }

    /// `sed -i 's:BINPKG_COMPRESS="bzip2":BINPKG_COMPRESS="zstd":'` on the
    /// `make.globals` of the seed.
    fn globals_to_zstd(&self) {
        let p = self.chroot.join("usr/share/portage/config/make.globals");
        if let Ok(t) = fs::read_to_string(&p) {
            let _ = fs::write(
                &p,
                t.replace("BINPKG_COMPRESS=\"bzip2\"", "BINPKG_COMPRESS=\"zstd\""),
            );
        }
    }

    /// Runs `locale-gen` for the new root, as the script does.
    fn locale_gen(&mut self) -> Result<(), String> {
        if !self.chroot.join("usr/sbin/locale-gen").exists() {
            return Ok(());
        }
        let new_style = std::process::Command::new("chroot")
            .arg(self.chroot)
            .args(["/usr/sbin/locale-gen", "-V"])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("locale-gen-2."));
        let argv: Vec<String> = if new_style {
            ["/usr/sbin/locale-gen", "--destdir", "/tmp/stage1root/"]
                .map(String::from)
                .to_vec()
        } else {
            [
                "/usr/sbin/locale-gen",
                "--config",
                "/etc/locale.gen",
                "--prefix",
                "/tmp/stage1root/",
            ]
            .map(String::from)
            .to_vec()
        };
        (self.exec)(&Call {
            env: Vec::new(),
            argv,
        })
        .map_err(|e| format!("locale-gen failed: {e}"))
    }

    fn stage23_run(&mut self) -> Result<(), String> {
        let locales = "\nC.UTF-8 UTF-8\n";
        let protect = "-* /etc/locale.gen";
        fs::write(self.chroot.join("etc/locale.gen"), locales).map_err(|e| e.to_string())?;
        let opts = self.emerge_opts(false);
        if self.target == "stage2" {
            let repo = self
                .setting("repo_basedir")
                .unwrap_or_else(|| "/var/db/repos".into());
            let name = self.setting("repo_name").unwrap_or_else(|| "gentoo".into());
            let script = format!("{repo}/{name}/scripts/bootstrap.sh");
            let mut argv = vec![script];
            argv.extend(opts.iter().map(|o| match o.as_str() {
                "--verbose" => "-v".to_string(),
                "--quiet" => "-q".to_string(),
                "--fetchonly" => "-f".to_string(),
                _ => String::new(),
            }));
            if self.option("pkgcache") {
                argv.push("-r".into());
            }
            argv.retain(|a| !a.is_empty());
            (self.say)("bootstrap", argv.join(" "));
            let env = vec![
                (
                    "FEATURES".to_string(),
                    "-news binpkg-multi-instance clean-logs parallel-install nodoc noman noinfo"
                        .to_string(),
                ),
                ("CONFIG_PROTECT".to_string(), protect.to_string()),
            ];
            (self.exec)(&Call { env, argv })?;
        } else {
            self.merge(
                ("/", true, protect),
                &opts,
                &["-e", "--update", "--deep", "--with-bdeps=y", "@system"],
            )?;
        }
        // `etc-update` exits 1 when no update is pending, which is not a failure.
        match (self.exec)(&Call {
            env: Vec::new(),
            argv: vec![
                format!("/{BIN}/etc-update"),
                "--automode".into(),
                "-5".into(),
            ],
        }) {
            Err(e) if e.ends_with("exit status: 1") => Ok(()),
            other => other,
        }
    }
}

fn start<'a, 'b>(
    o: &'a Opts<'a>,
    chroot: &'a Path,
    exec: Exec<'b>,
    say: Say<'b>,
) -> Result<Ctx<'a, 'b>, String> {
    let target = o.spec.text("target").unwrap_or_default();
    if !matches!(target.as_str(), "stage1" | "stage2" | "stage3") {
        return Err(format!(
            "--run builds stage1, stage2 and stage3, not {target}"
        ));
    }
    let root = if target == "stage1" { STAGE1_ROOT } else { "/" };
    let ctx = Ctx {
        o,
        chroot,
        exec,
        say,
        root,
        target,
    };
    ctx.refuse_unsupported()?;
    Ok(ctx)
}

fn resumed(o: &Opts, resume_dir: &Path, step: &str, say: Say) -> bool {
    if o.cfg.has_option("autoresume") && resume_dir.join(step).exists() {
        say(step, "resume point detected, skipped".into());
        return true;
    }
    false
}

fn mark(o: &Opts, resume_dir: &Path, step: &str) -> Result<(), String> {
    if o.cfg.has_option("autoresume") {
        fs::create_dir_all(resume_dir).map_err(|e| e.to_string())?;
        fs::write(resume_dir.join(step), "").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `run_local`: builds the stage's packages in the chroot.
///
/// # Errors
/// An unsupported target or option, a broken profile, a failed call.
pub fn run_local(
    o: &Opts,
    chroot: &Path,
    resume_dir: &Path,
    exec: Exec,
    say: Say,
) -> Result<(), String> {
    let mut ctx = start(o, chroot, exec, say)?;
    if resumed(o, resume_dir, "run_local", &mut *ctx.say) {
        return Ok(());
    }
    if ctx.target == "stage1" {
        ctx.stage1_run()?;
    } else {
        ctx.stage23_run()?;
    }
    mark(o, resume_dir, "run_local")
}

/// `preclean`: selects the toolchain, trims documentation, cleans up. It also
/// takes the builder out of the chroot.
///
/// # Errors
/// An unsupported target or option, a failed call.
pub fn preclean(
    o: &Opts,
    chroot: &Path,
    resume_dir: &Path,
    exec: Exec,
    say: Say,
) -> Result<(), String> {
    let mut ctx = start(o, chroot, exec, say)?;
    if resumed(o, resume_dir, "preclean", &mut *ctx.say) {
        return Ok(());
    }
    ctx.update_env()?;
    if ctx.target == "stage1" {
        ctx.select_toolchain("gcc-config", "gcc")?;
        ctx.select_toolchain("binutils-config", "binutils")?;
        let root = under(chroot, STAGE1_ROOT);
        fs::create_dir_all(root.join("etc")).map_err(|e| e.to_string())?;
        if root.join("usr/share/zoneinfo").is_dir() {
            let _ = fs::remove_file(root.join("etc/localtime"));
            std::os::unix::fs::symlink("../usr/share/zoneinfo/Factory", root.join("etc/localtime"))
                .map_err(|e| e.to_string())?;
        } else {
            fs::write(root.join("etc/TZ"), "UTC\n").map_err(|e| e.to_string())?;
        }
        for d in ["man", "doc", "info"] {
            let dir = root.join("usr/share").join(d);
            for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
                let p = e.path();
                let _ = if p.is_dir() && !p.is_symlink() {
                    fs::remove_dir_all(&p)
                } else {
                    fs::remove_file(&p)
                };
            }
        }
    }
    ctx.cleanup_stages()?;
    remove_builder(chroot);
    mark(o, resume_dir, "preclean")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::applets::catalyst_conf::{self as conf, Conf};
    use crate::applets::catalyst_spec::{self as specs, Spec};

    const SPEC: &str = "subarch: amd64\nrel_type: default\nprofile: p\nsnapshot_treeish: abc\n\
        source_subpath: default/s\nversion_stamp: 1\n";

    /// A root holding a chroot with a profile, a `make.conf` and an arch table.
    fn fixture(
        name: &str,
        target: &str,
        conf_text: &str,
        extra: &str,
    ) -> (portage_util::TempDir, PathBuf, Opts<'static>) {
        let r = portage_util::TempDir::new(&format!("sestante-run-unit-{name}"));
        let c = r.join("chroot");
        let prof = c.join("var/db/repos/gentoo/profiles");
        fs::create_dir_all(prof.join("base")).unwrap();
        fs::create_dir_all(prof.join("top")).unwrap();
        fs::write(prof.join("base/parent"), "").unwrap();
        fs::write(prof.join("top/parent"), "../base\n").unwrap();
        fs::write(
            prof.join("base/packages"),
            "# system\n*sys-apps/baselayout\n*>=sys-libs/glibc-2.40\n*sys-apps/old\n",
        )
        .unwrap();
        fs::write(prof.join("top/packages"), "-*sys-apps/old\n").unwrap();
        fs::write(
            prof.join("base/packages.build"),
            "sys-apps/baselayout\nsys-libs/glibc\nsys-apps/old\napp-shells/bash\n",
        )
        .unwrap();
        fs::write(
            prof.join("base/make.defaults"),
            "BOOTSTRAP_USE=\"unicode\"\n",
        )
        .unwrap();
        fs::create_dir_all(c.join("etc/portage")).unwrap();
        std::os::unix::fs::symlink(
            "../../var/db/repos/gentoo/profiles/top",
            c.join("etc/portage/make.profile"),
        )
        .unwrap();
        fs::write(
            c.join("etc/portage/make.conf"),
            "CHOST=\"x86_64-pc-linux-gnu\"\n",
        )
        .unwrap();
        fs::create_dir_all(r.join("usr/share/catalyst/arch")).unwrap();
        fs::write(
            r.join("usr/share/catalyst/arch/amd64.toml"),
            "[amd64.amd64]\nCOMMON_FLAGS = \"-O2 -pipe\"\nCHOST = \"x86_64-pc-linux-gnu\"\nHOSTUSE = [ \"mmx\",]\n",
        )
        .unwrap();
        let cfg: &'static Conf =
            Box::leak(Box::new(conf::build(&[conf::read(conf_text).unwrap()])));
        let spec: &'static Spec = Box::leak(Box::new(
            specs::parse(&format!("target: {target}\n{SPEC}{extra}")).0,
        ));
        let root: &'static Path = Box::leak(r.path().to_path_buf().into_boxed_path());
        let o = Opts {
            cfg,
            spec,
            root,
            versioned_cachedir: false,
        };
        (r, c, o)
    }

    fn record(
        o: &Opts,
        c: &Path,
        f: fn(&Opts, &Path, &Path, Exec, Say) -> Result<(), String>,
    ) -> (Result<(), String>, Vec<Call>) {
        let mut calls = Vec::new();
        let mut exec = |x: &Call| {
            calls.push(x.clone());
            Ok(())
        };
        let mut say = |_: &str, _: String| {};
        let res = f(o, c, &c.join("resume"), &mut exec, &mut say);
        (res, calls)
    }

    #[test]
    fn dep_key_strips_everything_but_the_package() {
        for (atom, key) in [
            ("sys-apps/baselayout", "sys-apps/baselayout"),
            ("*sys-apps/baselayout", "sys-apps/baselayout"),
            (">=sys-libs/glibc-2.40-r1", "sys-libs/glibc"),
            ("=dev-lang/python-3*", "dev-lang/python"),
            ("~app-shells/bash-5.2", "app-shells/bash"),
            ("sys-libs/zlib:0/1[static-libs]", "sys-libs/zlib"),
            ("<net-libs/x-1:2", "net-libs/x"),
        ] {
            assert_eq!(dep_key(atom), key, "{atom}");
        }
    }

    #[test]
    fn the_build_list_is_packages_build_with_the_versions_of_packages() {
        let (_root, c, _) = fixture("list", "stage1", "options = []\n", "");
        // `sys-apps/old` is removed from `packages` by the child profile, but it
        // stays in `packages.build` as a plain key.
        assert_eq!(
            build_packages(&c).unwrap(),
            [
                "sys-apps/baselayout",
                ">=sys-libs/glibc-2.40",
                "sys-apps/old",
                "app-shells/bash"
            ]
        );
        fs::remove_file(c.join("var/db/repos/gentoo/profiles/base/packages.build")).unwrap();
        assert!(
            build_packages(&c)
                .unwrap_err()
                .contains("profile is broken")
        );
    }

    #[test]
    fn stage1_merges_the_baselayout_then_the_packages_into_the_new_root() {
        let (_root, c, o) = fixture(
            "s1",
            "stage1",
            "options = [\"bindist\", \"pkgcache\"]\n",
            "jobs: 4\n",
        );
        let (res, calls) = record(&o, &c, run_local);
        res.unwrap();
        let emerges: Vec<&Call> = calls
            .iter()
            .filter(|x| x.argv[0].ends_with("/emerge"))
            .collect();
        assert_eq!(emerges.len(), 2);
        assert_eq!(
            emerges[0].argv[1..],
            [
                "--quiet",
                "--jobs",
                "4",
                "--usepkg",
                "--buildpkg",
                "--binpkg-respect-use=y",
                "--newuse",
                "--oneshot",
                "--nodeps",
                "sys-apps/baselayout"
            ]
        );
        assert!(
            emerges[0]
                .env
                .contains(&("ROOT".into(), "/tmp/stage1root".into()))
        );
        assert!(
            emerges[0]
                .env
                .contains(&("CONFIG_PROTECT".into(), "-*".into()))
        );
        assert_eq!(
            emerges[1].argv[8..],
            [
                "--implicit-system-deps=n",
                "--oneshot",
                "sys-apps/baselayout",
                ">=sys-libs/glibc-2.40",
                "sys-apps/old",
                "app-shells/bash"
            ]
        );
        // the helper lines are gone again from make.conf
        let conf = fs::read_to_string(c.join("etc/portage/make.conf")).unwrap();
        assert_eq!(conf, "CHOST=\"x86_64-pc-linux-gnu\"\n");
        assert_eq!(
            fs::read_to_string(c.join("etc/locale.gen")).unwrap(),
            "\nC.UTF-8 UTF-8\n"
        );
        assert_eq!(
            fs::read_to_string(c.join("tmp/stage1root/etc/env.d/02locale")).unwrap(),
            "LANG=C.UTF-8\n"
        );
        assert!(c.join("tmp/stage1root/etc/portage/make.conf").exists());
    }

    #[test]
    fn stage1_make_conf_carries_the_use_lines_while_the_packages_build() {
        let (_root, c, o) = fixture("s1use", "stage1", "options = [\"bindist\"]\n", "");
        let seen = std::cell::RefCell::new(Vec::new());
        let mut exec = |x: &Call| {
            if x.argv[0].ends_with("/emerge") {
                seen.borrow_mut()
                    .push(fs::read_to_string(c.join("etc/portage/make.conf")).unwrap());
            }
            Ok(())
        };
        let mut say = |_: &str, _: String| {};
        run_local(&o, &c, &c.join("resume"), &mut exec, &mut say).unwrap();
        let seen = seen.into_inner();
        assert!(seen[0].ends_with("USE=\" build\"\n"), "{}", seen[0]);
        assert!(seen[1].contains("CATALYST_USE=\"-* build bindist \"\n"));
        assert!(
            seen[1].contains("USE=\"${CATALYST_USE} unicode mmx\"\n"),
            "{}",
            seen[1]
        );
    }

    #[test]
    fn stage3_updates_the_system_and_runs_etc_update() {
        let (_root, c, o) = fixture("s3", "stage3", "options = []\n", "");
        let (res, calls) = record(&o, &c, run_local);
        res.unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[0].argv[1..],
            [
                "--quiet",
                "-e",
                "--update",
                "--deep",
                "--with-bdeps=y",
                "@system"
            ]
        );
        assert!(
            calls[0]
                .env
                .contains(&("CONFIG_PROTECT".into(), "-* /etc/locale.gen".into()))
        );
        assert!(calls[0].env.contains(&("ROOT".into(), "/".into())));
        assert_eq!(calls[1].argv[1..], ["--automode", "-5"]);
    }

    #[test]
    fn stage3_accepts_an_etc_update_with_nothing_pending() {
        let (_root, c, o) = fixture("s3e", "stage3", "options = []\n", "");
        let mut exec = |x: &Call| {
            if x.argv[0].ends_with("/etc-update") {
                Err(format!("{} failed: exit status: 1", x.argv.join(" ")))
            } else {
                Ok(())
            }
        };
        let mut say = |_: &str, _: String| {};
        run_local(&o, &c, &c.join("resume"), &mut exec, &mut say).unwrap();
        let mut exec = |x: &Call| {
            if x.argv[0].ends_with("/etc-update") {
                Err(format!("{} failed: exit status: 2", x.argv.join(" ")))
            } else {
                Ok(())
            }
        };
        assert!(run_local(&o, &c, &c.join("resume"), &mut exec, &mut say).is_err());
    }

    #[test]
    fn an_update_of_the_seed_runs_before_the_build_without_the_binary_cache() {
        let (_root, c, o) = fixture(
            "seed",
            "stage1",
            "options = [\"pkgcache\"]\n",
            "update_seed: yes\n",
        );
        let (res, calls) = record(&o, &c, run_local);
        res.unwrap();
        let e: Vec<&Call> = calls
            .iter()
            .filter(|x| x.argv[0].ends_with("/emerge"))
            .collect();
        assert_eq!(
            e[0].argv[1..],
            [
                "--quiet",
                "--buildpkg=n",
                "--update",
                "--deep",
                "--newuse",
                "@world"
            ]
        );
        assert!(e[0].env.contains(&("ROOT".into(), "/".into())));
        assert!(e[1].argv.contains(&"--usepkg".to_string()));
        let (_root, c, o) = fixture(
            "seedbad",
            "stage1",
            "options = []\n",
            "update_seed: maybe\n",
        );
        let (res, _) = record(&o, &c, run_local);
        assert!(
            res.unwrap_err()
                .contains("Invalid setting for update_seed: maybe")
        );
    }

    #[test]
    fn preclean_empties_the_world_file_and_takes_the_builder_out() {
        let (_root, c, o) = fixture("pre3", "stage3", "options = []\n", "");
        fs::create_dir_all(c.join("var/lib/portage")).unwrap();
        fs::write(c.join(WORLD), "app-misc/x\n").unwrap();
        fs::write(c.join("var/log/emerge.log"), "").unwrap_or_else(|_| {
            fs::create_dir_all(c.join("var/log")).unwrap();
            fs::write(c.join("var/log/emerge.log"), "").unwrap();
        });
        fs::write(
            c.join("etc/portage/make.conf"),
            "USE=\"${USE} bindist\"\nUSE=\"bindist\"\nCHOST=\"c\"\n",
        )
        .unwrap();
        let bin = c.join(BIN);
        fs::create_dir_all(&bin).unwrap();
        fs::write(bin.join("portuale"), "").unwrap();
        let (res, calls) = record(&o, &c, preclean);
        res.unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].argv[1..], ["--depclean", "--with-bdeps=y"]);
        assert_eq!(fs::read_to_string(c.join(WORLD)).unwrap(), "");
        assert_eq!(
            fs::read_to_string(c.join("etc/portage/make.conf")).unwrap(),
            "CHOST=\"c\"\n"
        );
        assert!(!c.join("var/log/emerge.log").exists());
        assert!(!bin.join("portuale").exists());
    }

    #[test]
    fn stage1_preclean_selects_the_toolchain_under_the_stage_root() {
        let (_root, c, o) = fixture("pre1tc", "stage1", "options = []\n", "");
        fs::create_dir_all(c.join("usr/bin")).unwrap();
        fs::write(c.join("usr/bin/gcc-config"), "").unwrap();
        fs::create_dir_all(c.join("tmp/stage1root/etc/env.d/gcc")).unwrap();
        fs::write(c.join("tmp/stage1root/etc/env.d/gcc/c-15"), "").unwrap();
        let (res, calls) = record(&o, &c, preclean);
        res.unwrap();
        let call = calls
            .iter()
            .find(|x| x.argv[0] == "/usr/bin/gcc-config")
            .expect("gcc-config ran");
        assert!(
            call.env
                .contains(&("ROOT".into(), "/tmp/stage1root".into()))
        );
        assert!(call.env.iter().any(|(k, v)| k == "CHOST" && !v.is_empty()));
    }

    #[test]
    fn stage1_preclean_keeps_a_factory_timezone_and_drops_the_documentation() {
        let (_root, c, o) = fixture("pre1", "stage1", "options = []\n", "");
        let root = c.join("tmp/stage1root");
        fs::create_dir_all(root.join("usr/share/zoneinfo")).unwrap();
        fs::create_dir_all(root.join("usr/share/man/man1")).unwrap();
        fs::write(root.join("usr/share/doc"), "").unwrap_or(());
        let (res, calls) = record(&o, &c, preclean);
        res.unwrap();
        assert!(calls.is_empty());
        assert_eq!(
            fs::read_link(root.join("etc/localtime")).unwrap(),
            Path::new("../usr/share/zoneinfo/Factory")
        );
        assert!(!root.join("usr/share/man/man1").exists());
        let (_root, c, o) = fixture("pre1b", "stage1", "options = []\n", "");
        let (res, _) = record(&o, &c, preclean);
        res.unwrap();
        assert_eq!(
            fs::read_to_string(c.join("tmp/stage1root/etc/TZ")).unwrap(),
            "UTC\n"
        );
    }

    #[test]
    fn an_unsupported_option_or_target_is_refused_before_anything_is_done() {
        let (_root, c, o) = fixture("ccache", "stage3", "options = [\"ccache\"]\n", "");
        let (res, calls) = record(&o, &c, run_local);
        assert!(res.unwrap_err().contains("ccache option is not supported"));
        assert!(calls.is_empty());
        let (_root, c, o) = fixture("s4", "stage4", "options = []\n", "");
        assert!(
            record(&o, &c, run_local)
                .0
                .unwrap_err()
                .contains("not stage4")
        );
    }

    #[test]
    fn a_resume_point_skips_the_step() {
        let (_root, c, o) = fixture("resume", "stage3", "options = [\"autoresume\"]\n", "");
        let (res, calls) = record(&o, &c, run_local);
        res.unwrap();
        assert_eq!(calls.len(), 2);
        assert!(c.join("resume/run_local").exists());
        let (res, calls) = record(&o, &c, run_local);
        res.unwrap();
        assert!(calls.is_empty());
    }
}
