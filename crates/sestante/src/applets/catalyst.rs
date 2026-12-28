//! `catalyst`, following catalyst 4.2.0: check a spec file, show
//! `catalyst.conf`, print the paths a run would use and the steps it would
//! take, and with `-s TREEISH` make a repository snapshot. Nothing else is
//! built, purged or written.

use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::args;
use super::catalyst_conf::{self as conf, Conf};
use super::catalyst_finish as finish;
use super::catalyst_keys as keys;
use super::catalyst_plan as plan;
use super::catalyst_prepare as prepare;
use super::catalyst_run as run_step;
use super::catalyst_setup as setup;
use super::catalyst_snapshot as snapshot;
use super::catalyst_spec::{self as spec, Spec};
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: catalyst [-f SPEC] [--check] [--show-config] [--plan] \
     [--explain TARGET] [-s TREEISH [--repo-uri URI]] [--prepare [--no-root-check]] [--setup] [--run [--builder-dir DIR]] [--finish [--no-root-check]] [-c CONF]... [--versioned-cachedir] [-V]";
const WITH_VALUE: &[&str] = &[
    "f",
    "file",
    "c",
    "configs",
    "config",
    "s",
    "snapshot",
    "log-level",
    "log-file",
    "explain",
    "repo-uri",
    "builder-dir",
];
const KNOWN: &[&str] = &[
    "f",
    "file",
    "c",
    "configs",
    "config",
    "s",
    "snapshot",
    "a",
    "clear-autoresume",
    "p",
    "purge",
    "P",
    "purgeonly",
    "T",
    "purgetmponly",
    "F",
    "fetchonly",
    "enter-chroot",
    "versioned-cachedir",
    "unversioned-cachedir",
    "d",
    "debug",
    "v",
    "verbose",
    "log-level",
    "log-file",
    "color",
    "nocolor",
    "trace",
    "profile",
    "V",
    "version",
    "h",
    "help",
    "check",
    "show-config",
    "plan",
    "explain",
    "repo-uri",
    "prepare",
    "setup",
    "run",
    "builder-dir",
    "finish",
    "no-root-check",
];
const CONF: &str = "etc/catalyst/catalyst.conf";
/// Suffixes of the per-kernel keys, `boot/kernel/<name>/<suffix>`.
const KERNEL_SUFFIXES: &[&str] = &[
    "aliases",
    "config",
    "console",
    "distkernel",
    "dracut_args",
    "extraversion",
    "gk_action",
    "gk_kernargs",
    "initramfs_overlay",
    "packages",
    "softlevel",
    "sources",
    "use",
];

/// One finding or plan step, printed as a text line or a JSON object.
pub(super) struct Item {
    pub kind: &'static str,
    pub line: usize,
    pub key: String,
    pub msg: String,
}

/// Runs `catalyst`; 0 clean, 1 a problem found in the spec or the config, 2
/// for a usage error, an unreadable file or an action that is not done.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let mut report = Report {
        out,
        err,
        json_out: common.output == Output::Json,
        bad: false,
    };
    let p = match args::parse(argv, WITH_VALUE) {
        Ok(p) => p,
        Err(e) => return report.fail(&e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(report.out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return report.fail(&format!("{bad} is not an option of catalyst"));
    }
    if p.has(&["V", "version"]) {
        let _ = writeln!(
            report.out,
            "catalyst (sestante): read-only subset after catalyst 4.2.0, builds are not done"
        );
        return 0;
    }
    for (names, what) in [
        (
            &["a", "clear-autoresume"][..],
            "clearing the autoresume state",
        ),
        (&["p", "purge"], "purging"),
        (&["P", "purgeonly"], "purging"),
        (&["T", "purgetmponly"], "purging"),
        (&["F", "fetchonly"], "fetching"),
        (&["enter-chroot"], "entering the chroot"),
    ] {
        if p.has(names) {
            return report.fail(&format!(
                "{what} is not done: this applet only checks, shows, plans and explains"
            ));
        }
    }
    let spec_path = p.value(&["f", "file"]);
    let show = p.has(&["show-config"]);
    let want_plan = p.has(&["plan"]);
    let explain = p.value(&["explain"]);
    let snapshot_of = p.value(&["s", "snapshot"]);
    let want_run = p.has(&["run"]);
    let want_setup = p.has(&["setup"]) || want_run;
    let want_prepare = p.has(&["prepare"]) || want_setup;
    let want_finish = p.has(&["finish"]);
    if want_finish && want_prepare {
        return report.fail("--finish is a step of its own: not with --prepare, --setup or --run");
    }
    let check = p.has(&["check"])
        || (spec_path.is_some()
            && !show
            && !want_plan
            && !want_prepare
            && !want_finish
            && explain.is_none()
            && snapshot_of.is_none());
    if spec_path.is_none() && !show && explain.is_none() && snapshot_of.is_none() {
        return report.fail(&format!("a spec file (-f) is needed\n{USAGE}"));
    }
    if (check || want_plan || want_prepare || want_finish) && spec_path.is_none() {
        return report.fail(&format!(
            "--check, --plan, --prepare and --finish need -f SPEC\n{USAGE}"
        ));
    }

    if let Some(target) = explain {
        match plan::explain(target) {
            Some(items) => report.emit(&items),
            None => {
                return report.fail(&format!(
                    "unknown target {target:?}; known: {}",
                    known_targets().join(" ")
                ));
            }
        }
    }

    let (cfg, conf_problems, paths) = match load_config_layers(common, &p, show, &mut report) {
        Ok(loaded) => loaded,
        Err(code) => return code,
    };
    if let Some(treeish) = snapshot_of
        && let Some(code) = run_snapshot_action(SnapshotActionArgs {
            cfg: &cfg,
            common,
            treeish,
            p: &p,
            show,
            spec_path_none: spec_path.is_none(),
            conf_problems: &conf_problems,
            report: &mut report,
        })
    {
        return code;
    }
    if show {
        report.emit(&conf_problems);
        report.emit(&config_items(&cfg, &paths));
    }
    if let Some(path) = spec_path {
        return process_spec(SpecActionArgs {
            path,
            common,
            p: &p,
            argv,
            cfg: &cfg,
            conf_problems,
            check,
            want_plan,
            want_prepare,
            want_setup,
            want_run,
            want_finish,
            report: &mut report,
        });
    }
    u8::from(report.bad)
}

/// Output sinks and error state of one `catalyst` run.
struct Report<'a> {
    out: &'a mut dyn Write,
    err: &'a mut dyn Write,
    json_out: bool,
    bad: bool,
}

impl Report<'_> {
    /// Writes findings as text lines or JSON objects and records any error.
    fn emit(&mut self, items: &[Item]) {
        for it in items {
            if it.kind == "error" {
                self.bad = true;
            }
            let _ = if self.json_out {
                writeln!(
                    self.out,
                    "{}",
                    json::object(&[
                        ("kind", json::string(it.kind)),
                        ("line", it.line.to_string()),
                        ("key", json::string(&it.key)),
                        ("message", json::string(&it.msg)),
                    ])
                )
            } else if it.line > 0 {
                writeln!(self.out, "{}:{}: {}: {}", it.key, it.line, it.kind, it.msg)
            } else {
                writeln!(self.out, "{}: {}: {}", it.key, it.kind, it.msg)
            };
        }
    }

    /// Writes an error line and returns the usage-error exit code.
    fn fail(&mut self, msg: &str) -> u8 {
        let _ = writeln!(self.err, "catalyst: {msg}");
        crate::EXIT_ERROR
    }
}

/// Reads the configuration layers and returns the built config and problems.
fn load_config_layers(
    common: &Common,
    p: &args::Parsed,
    show: bool,
    report: &mut Report<'_>,
) -> Result<(Conf, Vec<Item>, Vec<PathBuf>), u8> {
    // The configuration layers: every `-c`, else the default file if there is one.
    let explicit: Vec<&str> = p
        .opts
        .iter()
        .filter(|(n, _)| n == "c" || n == "configs" || n == "config")
        .filter_map(|(_, v)| v.as_deref())
        .collect();
    let paths: Vec<PathBuf> = if explicit.is_empty() {
        vec![common.root.join(CONF)]
    } else {
        explicit.iter().map(PathBuf::from).collect()
    };
    let mut layers = Vec::new();
    let mut conf_problems = Vec::new();
    for path in &paths {
        match fs::read_to_string(path) {
            Ok(text) => match conf::read(&text) {
                Ok(l) => layers.push(l),
                Err(list) => {
                    for (line, msg) in list {
                        conf_problems.push(Item {
                            kind: "error",
                            line,
                            key: path.display().to_string(),
                            msg,
                        });
                    }
                }
            },
            Err(e) if !explicit.is_empty() || show => {
                return Err(report.fail(&format!("{}: {e}", path.display())));
            }
            Err(_) => {}
        }
    }
    if !layers.is_empty() && !layers.iter().any(|l| l.iter().any(|(k, _)| k == "options")) {
        conf_problems.push(Item {
            kind: "warning",
            line: 0,
            key: paths
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(","),
            msg: "no `options` list: catalyst 4.2.0 stops with an AttributeError without one"
                .into(),
        });
    }
    let cfg = conf::build(&layers);
    Ok((cfg, conf_problems, paths))
}

/// Arguments of [`run_snapshot_action`].
struct SnapshotActionArgs<'a, 'r, 'w> {
    cfg: &'a Conf,
    common: &'a Common,
    treeish: &'a str,
    p: &'a args::Parsed,
    show: bool,
    spec_path_none: bool,
    conf_problems: &'a [Item],
    report: &'r mut Report<'w>,
}

/// Makes the repository snapshot and returns an exit code when the run ends here.
fn run_snapshot_action(args: SnapshotActionArgs<'_, '_, '_>) -> Option<u8> {
    let SnapshotActionArgs {
        cfg,
        common,
        treeish,
        p,
        show,
        spec_path_none,
        conf_problems,
        report,
    } = args;
    report.emit(conf_problems);
    if conf_problems.iter().any(|i| i.kind == "error") {
        return Some(1);
    }
    let uri = p.value(&["repo-uri"]).unwrap_or(snapshot::DEFAULT_REPO_URI);
    let mut said = Vec::new();
    let made = snapshot::make(cfg, &common.root, treeish, uri, &mut |m| {
        said.push(Item {
            kind: "step",
            line: 0,
            key: "snapshot".into(),
            msg: m.to_string(),
        });
    });
    report.emit(&said);
    match made {
        Ok(file) => report.emit(&[Item {
            kind: "step",
            line: 0,
            key: "wrote".into(),
            msg: file.display().to_string(),
        }]),
        Err(e) => {
            let _ = writeln!(report.err, "catalyst: {e}");
            return Some(1);
        }
    }
    if !show && spec_path_none {
        return Some(0);
    }
    None
}

/// Arguments of [`process_spec`].
struct SpecActionArgs<'a, 'r, 'w> {
    path: &'a str,
    common: &'a Common,
    p: &'a args::Parsed,
    argv: &'a [String],
    cfg: &'a Conf,
    conf_problems: Vec<Item>,
    check: bool,
    want_plan: bool,
    want_prepare: bool,
    want_setup: bool,
    want_run: bool,
    want_finish: bool,
    report: &'r mut Report<'w>,
}

/// Parses the spec file and runs the selected spec actions.
fn process_spec(args: SpecActionArgs<'_, '_, '_>) -> u8 {
    let SpecActionArgs {
        path,
        common,
        p,
        argv,
        cfg,
        conf_problems,
        check,
        want_plan,
        want_prepare,
        want_setup,
        want_run,
        want_finish,
        report,
    } = args;
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => return report.fail(&format!("{path}: {e}")),
    };
    let (spec, found) = spec::parse(&text);
    let mut problems: Vec<Item> = conf_problems;
    for (is_err, line, msg) in found {
        problems.push(Item {
            kind: if is_err { "error" } else { "warning" },
            line,
            key: path.to_string(),
            msg,
        });
    }
    check_spec(&spec, cfg, &common.root, path, &mut problems);
    if want_prepare
        && let Some(code) = run_prepare_step(PrepareStepArgs {
            cfg,
            spec: &spec,
            common,
            p,
            argv,
            want_setup,
            want_run,
            problems: &problems,
            report,
        })
    {
        return code;
    }
    if want_finish {
        report.emit(&problems);
        if problems.iter().any(|i| i.kind == "error") {
            return 1;
        }
        if let Some(code) = run_finish_step(cfg, &spec, common, p, report) {
            return code;
        }
    }
    if check {
        report.emit(&problems);
    }
    if want_plan {
        let versioned = p.has(&["versioned-cachedir"]) && !p.has(&["unversioned-cachedir"]);
        match plan::plan(&spec, cfg, versioned) {
            Ok(items) => report.emit(&items),
            Err(missing) => {
                report.emit(&missing);
                report.bad = true;
            }
        }
    }
    u8::from(report.bad)
}

/// Arguments of [`run_prepare_step`].
struct PrepareStepArgs<'a, 'r, 'w> {
    cfg: &'a Conf,
    spec: &'a Spec,
    common: &'a Common,
    p: &'a args::Parsed,
    argv: &'a [String],
    want_setup: bool,
    want_run: bool,
    problems: &'a [Item],
    report: &'r mut Report<'w>,
}

/// Runs `--prepare` (and `--setup`/`--run` when asked); returns an exit code to stop.
fn run_prepare_step(args: PrepareStepArgs<'_, '_, '_>) -> Option<u8> {
    let PrepareStepArgs {
        cfg,
        spec,
        common,
        p,
        argv,
        want_setup,
        want_run,
        problems,
        report,
    } = args;
    // Inside the namespace the outer run has already reported and prepared.
    let inner = want_setup && std::env::var_os(setup::NS_ENV).is_some();
    if !inner {
        report.emit(problems);
    }
    if problems.iter().any(|i| i.kind == "error") {
        return Some(1);
    }
    let versioned = p.has(&["versioned-cachedir"]) && !p.has(&["unversioned-cachedir"]);
    let mut said = Vec::new();
    let mut note = |step: &str, msg: String| {
        said.push(Item {
            kind: "step",
            line: 0,
            key: step.to_string(),
            msg,
        });
    };
    let done = if inner {
        let opts = setup::Opts {
            cfg,
            spec,
            root: &common.root,
            versioned_cachedir: versioned,
        };
        prepare::repo_list(cfg, spec, &common.root).and_then(|repos| {
            setup::setup(&opts, &repos, &mut note)?;
            if want_run {
                build_stage(&opts, p.value(&["builder-dir"]), &mut note)?;
            }
            Ok(())
        })
    } else {
        let opts = prepare::Opts {
            cfg,
            spec,
            root: &common.root,
            no_root_check: p.has(&["no-root-check"]),
            versioned_cachedir: versioned,
        };
        prepare::prepare(&opts, &mut note)
    };
    report.emit(&said);
    if let Err(e) = done {
        let _ = writeln!(report.err, "catalyst: {e}");
        return Some(1);
    }
    if want_setup && !inner {
        return Some(run_in_namespace(
            &common.root,
            argv,
            &mut *report.out,
            &mut *report.err,
        ));
    }
    None
}

/// Runs `--finish`; returns an exit code to stop.
fn run_finish_step(
    cfg: &Conf,
    spec: &Spec,
    common: &Common,
    p: &args::Parsed,
    report: &mut Report<'_>,
) -> Option<u8> {
    let lenient = p.has(&["no-root-check"]);
    if !lenient && fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(1) != 0 {
        let _ = writeln!(
            report.err,
            "catalyst: finishing a stage needs root, so that the tarball keeps its owners; \
             --no-root-check allows a trial run whose result is not a usable stage"
        );
        return Some(1);
    }
    let mut said = Vec::new();
    let mut note = |step: &str, msg: String| {
        said.push(Item {
            kind: "step",
            line: 0,
            key: step.to_string(),
            msg,
        });
    };
    let opts = setup::Opts {
        cfg,
        spec,
        root: &common.root,
        versioned_cachedir: false,
    };
    let done = prepare::repo_list(cfg, spec, &common.root).and_then(|repos| {
        let names: Vec<String> = repos.into_iter().map(|(n, _)| n).collect();
        finish::finish(&opts, &names, lenient, &mut note)
    });
    report.emit(&said);
    if let Err(e) = done {
        let _ = writeln!(report.err, "catalyst: {e}");
        return Some(1);
    }
    None
}

fn known_targets() -> Vec<&'static str> {
    let mut t = plan::targets_with_sequences();
    t.push("snapshot");
    t
}

/// Every key of `catalyst.conf` with its effective value.
fn config_items(cfg: &Conf, paths: &[PathBuf]) -> Vec<Item> {
    let file = paths
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join(",");
    conf::KEYS
        .iter()
        .map(|(k, _)| {
            let msg = match cfg.values.iter().find(|(n, ..)| n == k) {
                Some((_, v, true)) => format!("{k} = {v}"),
                Some((_, v, false)) => format!("{k} = {v} (default)"),
                None => format!("{k} is not set"),
            };
            Item {
                kind: "config",
                line: 0,
                key: file.clone(),
                msg,
            }
        })
        .collect()
}

/// The keys a spec of `target` may hold, with the dynamic per-kernel and
/// per-netboot-package ones.
fn allowed_keys(spec: &Spec, target: &str) -> (Vec<String>, Vec<String>) {
    let (own_req, own_valid) = keys::TARGETS
        .iter()
        .find(|(t, ..)| *t == target)
        .map_or((&[][..], &[][..]), |(_, r, v)| (*r, *v));
    let mut required: Vec<String> = own_req.iter().map(|s| (*s).to_string()).collect();
    let mut valid: Vec<String> = own_valid.iter().map(|s| (*s).to_string()).collect();
    if target != "snapshot" {
        required.extend(keys::BASE_REQUIRED.iter().map(|s| (*s).to_string()));
        valid.extend(keys::BASE_VALID.iter().map(|s| (*s).to_string()));
    }
    let names = |key: &str| -> Vec<String> {
        spec.entry(key)
            .map(|e| e.tokens.clone())
            .unwrap_or_default()
    };
    for k in names("boot/kernel") {
        valid.extend(
            KERNEL_SUFFIXES
                .iter()
                .map(|s| format!("boot/kernel/{k}/{s}")),
        );
    }
    for k in names("netboot/packages") {
        valid.push(format!("netboot/packages/{k}/files"));
    }
    valid.extend(required.iter().cloned());
    (required, valid)
}

/// The rules of catalyst's own `addl_arg_parse`, the subarch lookup and the
/// two paths it checks at start-up.
fn check_spec(spec: &Spec, cfg: &Conf, root: &Path, file: &str, problems: &mut Vec<Item>) {
    let line_of = |key: &str| spec.entry(key).map_or(0, |e| e.line);
    let mut add = |kind, key: &str, msg: String| {
        let line = line_of(key);
        problems.push(Item {
            kind,
            line,
            key: if line > 0 {
                file.to_string()
            } else {
                format!("{file} ({key})")
            },
            msg,
        });
    };
    let Some(target) = spec.text("target") else {
        add(
            "error",
            "target",
            "Required value \"target\" not specified.".into(),
        );
        return;
    };
    if !known_targets().contains(&target.as_str()) {
        add(
            "error",
            "target",
            format!("Target {target:?} not available."),
        );
        return;
    }
    let (required, valid) = allowed_keys(spec, &target);
    for e in &spec.entries {
        if !valid.contains(&e.key) {
            add(
                "error",
                &e.key,
                format!("Argument \"{}\" not recognized.", e.key),
            );
        }
    }
    for k in &required {
        if spec.entry(k).is_none() {
            add(
                "error",
                k,
                format!("Required argument \"{k}\" not specified."),
            );
        }
    }
    if target == "snapshot" {
        return;
    }
    if let Some(sub) = spec.text("subarch") {
        subarch_known(cfg, root, &sub, &mut |kind, msg| add(kind, "subarch", msg));
    }
    seed_and_snapshot(spec, cfg, root, &mut |msg| {
        add("warning", "source_subpath", msg)
    });
    let mut path_check = |what: &str, key: &str, value: &str| {
        if let Some(rel) = value.strip_prefix('/') {
            if !root.join(rel).exists() {
                add(
                    "error",
                    key,
                    format!("{what} {value} does not exist under {}", root.display()),
                );
            }
        } else {
            add(
                "warning",
                key,
                format!("{what} {value} is a relative path, not checked"),
            );
        }
    };
    if let Some(v) = spec.text("portage_confdir") {
        path_check("portage_confdir", "portage_confdir", &v);
    }
    if let Some(d) = cfg.get("distdir") {
        path_check("distdir", "distdir", d);
    }
}

/// catalyst stops at start-up when the seed or the snapshot file is missing;
/// here that is a warning, because it depends on the host and not on the spec.
fn seed_and_snapshot(spec: &Spec, cfg: &Conf, root: &Path, add: &mut dyn FnMut(String)) {
    let under = |p: &str| root.join(p.trim_start_matches('/'));
    let store = cfg.get("storedir").unwrap_or_default();
    if let Some(src) = spec.text("source_subpath")
        && let Err(e) = plan::find_seed(&under(&format!("{store}/builds/{src}")))
    {
        add(format!("seed {store}/builds/{src}: {e}; catalyst stops"));
    }
    if let Some(t) = spec.text("snapshot_treeish") {
        let repo = cfg.get("repo_name").unwrap_or("gentoo");
        let file = format!("{store}/snapshots/{repo}-{t}.sqfs");
        if !under(&file).is_file() {
            add(format!(
                "snapshot {file} not found; make it first with `catalyst -s {t}`"
            ));
        }
    }
}

/// Looks the subarch up in `<sharedir>/arch/*.toml` as catalyst does: a
/// table `<arch>` of a file named `<arch…>.toml` that holds a table `<subarch>`.
fn subarch_known(cfg: &Conf, root: &Path, sub: &str, add: &mut dyn FnMut(&'static str, String)) {
    let share = cfg.get("sharedir").unwrap_or("/usr/share/catalyst");
    let dir = root.join(share.trim_start_matches('/')).join("arch");
    let Ok(rd) = fs::read_dir(&dir) else {
        add(
            "warning",
            format!(
                "no arch definitions in {}: subarch {sub} is not checked",
                dir.display()
            ),
        );
        return;
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    for f in files {
        let Some(stem) = f.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(&f) else {
            continue;
        };
        let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
            continue;
        };
        if doc
            .iter()
            .any(|(k, v)| k.starts_with(stem) && v.as_table().is_some_and(|t| t.contains_key(sub)))
        {
            return;
        }
    }
    add("error", format!("Unknown host machine type {sub}"));
}

/// Runs this applet again under `unshare --mount`, so that its mounts live in a
/// mount namespace of their own and vanish when it ends. `unshare` makes the
/// propagation private; the child checks that itself before it mounts.
fn run_in_namespace(root: &Path, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let Ok(exe) = std::env::current_exe() else {
        let _ = writeln!(err, "catalyst: cannot find my own executable");
        return 1;
    };
    let child = std::process::Command::new("unshare")
        .args(["--mount", "--propagation", "private", "--"])
        .arg(exe)
        .arg("catalyst")
        .arg(format!("--root={}", root.display()))
        .args(argv)
        .env(setup::NS_ENV, "1")
        .output();
    match child {
        Ok(o) => {
            let _ = out.write_all(&o.stdout);
            let _ = err.write_all(&o.stderr);
            u8::from(!o.status.success())
        }
        Err(e) => {
            let _ = writeln!(err, "catalyst: cannot run unshare: {e}");
            1
        }
    }
}

/// `--run`, inside the namespace after `--setup`: the builder goes into the
/// chroot, then `run_local` and `preclean`.
fn build_stage(
    o: &setup::Opts,
    builder_dir: Option<&str>,
    note: &mut dyn FnMut(&str, String),
) -> Result<(), String> {
    let (chroot_s, resume_s, _) = plan::chroot_paths(o.spec, o.cfg)?;
    let chroot = setup::under(o.root, &chroot_s);
    let resume = setup::under(o.root, &resume_s);
    let dir = match builder_dir {
        Some(d) => PathBuf::from(d),
        None => std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
            .ok_or("cannot find the directory of the builder: give --builder-dir")?,
    };
    run_step::install_builder(&chroot, &dir)?;
    note("builder", format!("installed from {}", dir.display()));
    let mut exec = |c: &run_step::Call| run_step::exec_in_chroot(&chroot, c);
    let built = run_step::run_local(o, &chroot, &resume, &mut exec, note)
        .and_then(|()| run_step::preclean(o, &chroot, &resume, &mut exec, note));
    if built.is_err() {
        run_step::remove_builder(&chroot);
    }
    built
}
