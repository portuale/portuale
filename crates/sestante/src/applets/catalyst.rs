//! `catalyst`, read-only subset: check a stage spec file, show `catalyst.conf`
//! and print the directories and files a build of the spec would use.
//! Nothing is built, purged or written.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::args;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str = "usage: catalyst [-f SPEC] [--check] [--show-config] [--plan] \
     [-c CONF] [-C key=value]... [-d] [-v] [-V]";
const WITH_VALUE: &[&str] = &["f", "file", "c", "config", "C", "cli", "s", "snapshot"];
const KNOWN: &[&str] = &[
    "f",
    "file",
    "c",
    "config",
    "C",
    "cli",
    "s",
    "snapshot",
    "a",
    "clear-autoresume",
    "p",
    "purge",
    "P",
    "purgeonly",
    "d",
    "debug",
    "v",
    "verbose",
    "V",
    "version",
    "h",
    "help",
    "check",
    "show-config",
    "plan",
];
const CONF: &str = "etc/catalyst/catalyst.conf";
/// Targets this applet knows. Only the first five have their own rules.
const TARGETS: &[&str] = &[
    "stage1",
    "stage2",
    "stage3",
    "stage4",
    "snapshot",
    "livecd-stage1",
    "livecd-stage2",
    "embedded",
    "netboot",
    "netboot2",
    "tinderbox",
];
const STAGE_KEYS: &[&str] = &[
    "version",
    "target",
    "subarch",
    "rel_type",
    "profile",
    "snapshot",
    "source_subpath",
];
const SNAPSHOT_KEYS: &[&str] = &["version", "target"];
/// `(key, default used by the plan)`; the first three must be set.
const CONF_KEYS: &[(&str, &str, bool)] = &[
    ("storedir", "/var/tmp/catalyst", true),
    ("sharedir", "/usr/share/catalyst", true),
    ("distdir", "/var/cache/distfiles", true),
    ("options", "", false),
    ("jobs", "", false),
    ("load-average", "", false),
    ("envscript", "", false),
    ("digests", "", false),
    ("contents", "", false),
    ("hash_function", "", false),
    ("compression_mode", "", false),
    ("snapshot_cache", "", false),
    ("repo_basedir", "", false),
];
/// Spec keys whose values are local paths.
const PATH_KEYS: &[&str] = &["portage_confdir", "portage_overlay", "files", "fsscript"];

/// One finding or plan step, printed as a text line or a JSON object.
struct Item {
    kind: &'static str,
    line: usize,
    key: String,
    msg: String,
}

/// The parsed spec: `(key, value lines, line number)`; a `[section]` list
/// is stored under its name with one value line per item.
struct Spec {
    entries: Vec<(String, Vec<String>, usize)>,
}

impl Spec {
    fn get(&self, key: &str) -> Option<String> {
        self.entries
            .iter()
            .rev()
            .find(|(k, ..)| k == key)
            .map(|(_, v, _)| v.join(" "))
    }
}

/// Runs `catalyst`; 0 clean, 1 a problem found in the spec or the config, 2
/// for a usage error, an unreadable file or an action that is not done.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "catalyst: {msg}");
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
        return fail(err, &format!("{bad} is not an option of catalyst"));
    }
    if p.has(&["V", "version"]) {
        let _ = writeln!(
            out,
            "catalyst (sestante): read-only subset, builds are not done"
        );
        return 0;
    }
    for (names, what) in [
        (&["s", "snapshot"][..], "building a snapshot"),
        (&["a", "clear-autoresume"], "clearing the autoresume state"),
        (&["p", "purge"], "purging"),
        (&["P", "purgeonly"], "purging"),
    ] {
        if p.has(names) {
            return fail(
                err,
                &format!("{what} is not done: this applet only checks, shows and plans"),
            );
        }
    }
    let spec_path = p.value(&["f", "file"]);
    let show = p.has(&["show-config"]);
    let plan = p.has(&["plan"]);
    let check = p.has(&["check"]) || (spec_path.is_some() && !show && !plan);
    if spec_path.is_none() && !show {
        return fail(err, &format!("a spec file (-f) is needed\n{USAGE}"));
    }
    if (check || plan) && spec_path.is_none() {
        return fail(err, &format!("--check and --plan need -f SPEC\n{USAGE}"));
    }
    let json_out = common.output == Output::Json;
    let mut bad = false;
    let mut emit = |items: &[Item], out: &mut dyn Write| {
        for it in items {
            if it.kind == "error" {
                bad = true;
            }
            let _ = if json_out {
                writeln!(
                    out,
                    "{}",
                    json::object(&[
                        ("kind", json::string(it.kind)),
                        ("line", it.line.to_string()),
                        ("key", json::string(&it.key)),
                        ("message", json::string(&it.msg)),
                    ])
                )
            } else if it.line > 0 {
                writeln!(out, "{}:{}: {}: {}", it.key, it.line, it.kind, it.msg)
            } else {
                writeln!(out, "{}: {}: {}", it.key, it.kind, it.msg)
            };
        }
    };

    let conf_path = p
        .value(&["c", "config"])
        .map_or_else(|| common.root.join(CONF), PathBuf::from);
    if show {
        match fs::read_to_string(&conf_path) {
            Ok(text) => emit(&config_items(&text, &conf_path), out),
            Err(e) => return fail(err, &format!("{}: {e}", conf_path.display())),
        }
    }
    if let Some(path) = spec_path {
        let text = match fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => return fail(err, &format!("{path}: {e}")),
        };
        let mut problems = Vec::new();
        let mut spec = parse_spec(&text, path, &mut problems);
        for (n, v) in p.opts.iter().filter(|(n, _)| n == "C" || n == "cli") {
            let _ = n;
            let v = v.as_deref().unwrap_or_default();
            match v.split_once('=') {
                Some((k, val)) => {
                    spec.entries
                        .push((k.trim().to_string(), vec![val.trim().to_string()], 0))
                }
                None => return fail(err, &format!("-C {v}: expected key=value")),
            }
        }
        check_spec(&spec, &common.root, path, &mut problems);
        if check {
            emit(&problems, out);
        }
        if plan {
            let conf = fs::read_to_string(&conf_path).unwrap_or_default();
            match plan_items(&spec, &conf) {
                Ok(items) => emit(&items, out),
                Err(missing) => {
                    emit(&missing, out);
                    bad = true;
                }
            }
        }
    }
    u8::from(bad)
}

/// Reads the spec. Syntax errors go to `problems` with their line number.
fn parse_spec(text: &str, file: &str, problems: &mut Vec<Item>) -> Spec {
    let mut spec = Spec {
        entries: Vec::new(),
    };
    let mut item = |kind, line, msg: String| {
        problems.push(Item {
            kind,
            line,
            key: file.to_string(),
            msg,
        });
    };
    // Index of the entry a continuation line extends; `None` outside one.
    let mut open: Option<usize> = None;
    let mut in_section = false;
    for (i, raw) in text.lines().enumerate() {
        let n = i + 1;
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let cont = raw.starts_with([' ', '\t']);
        if t.starts_with('[') && t.ends_with(']') {
            let name = t[1..t.len() - 1].trim();
            if name == "end" || name.starts_with('/') {
                in_section = false;
                open = None;
            } else if name.is_empty() {
                item("error", n, "empty section name".to_string());
            } else {
                in_section = true;
                spec.entries.push((name.to_string(), Vec::new(), n));
                open = Some(spec.entries.len() - 1);
            }
        } else if in_section || (cont && open.is_some()) {
            if let Some(o) = open {
                spec.entries[o].1.push(t.to_string());
            }
        } else if cont {
            item(
                "error",
                n,
                "an indented line with no key before it".to_string(),
            );
        } else if let Some((k, v)) = t.split_once(':') {
            let k = k.trim();
            if k.is_empty()
                || !k
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_/.-".contains(c))
            {
                item("error", n, format!("{k:?} is not a valid key"));
                open = None;
                continue;
            }
            if spec.entries.iter().any(|(e, ..)| e == k) {
                item(
                    "warning",
                    n,
                    format!("key {k} is set again, the last value wins"),
                );
            }
            let v = v.trim();
            let lines = if v.is_empty() {
                Vec::new()
            } else {
                vec![v.to_string()]
            };
            spec.entries.push((k.to_string(), lines, n));
            open = Some(spec.entries.len() - 1);
        } else {
            item("error", n, format!("expected `key: value`, got {t:?}"));
            open = None;
        }
    }
    spec
}

/// Target and key rules, then the local paths the spec names.
fn check_spec(spec: &Spec, root: &Path, file: &str, problems: &mut Vec<Item>) {
    let mut add = |kind, key: &str, msg: String| {
        let line = spec
            .entries
            .iter()
            .rev()
            .find(|(k, ..)| k == key)
            .map_or(0, |e| e.2);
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
    let Some(target) = spec.get("target") else {
        add("error", "target", "the key target is missing".to_string());
        return;
    };
    if !TARGETS.contains(&target.as_str()) {
        add("error", "target", format!("unknown target {target:?}"));
        return;
    }
    let need = if target == "snapshot" {
        SNAPSHOT_KEYS
    } else {
        STAGE_KEYS
    };
    for k in need {
        if spec.get(k).is_none_or(|v| v.trim().is_empty()) {
            add("error", k, format!("the key {k} is missing for {target}"));
        }
    }
    for (k, vals, _) in &spec.entries {
        let is_path =
            PATH_KEYS.contains(&k.as_str()) || k.ends_with("/fsscript") || k.ends_with("/files");
        if !is_path {
            continue;
        }
        for item in vals.iter().flat_map(|v| v.split_whitespace()) {
            if let Some(rel) = item.strip_prefix('/') {
                if !root.join(rel).exists() {
                    add(
                        "error",
                        k,
                        format!("{item} does not exist under {}", root.display()),
                    );
                }
            } else {
                add(
                    "warning",
                    k,
                    format!("{item} is a relative path, not checked"),
                );
            }
        }
    }
}

/// The wanted keys of `catalyst.conf`, each with its value or "missing".
fn config_items(text: &str, path: &Path) -> Vec<Item> {
    let file = path.display().to_string();
    let mut items = Vec::new();
    let mut seen: Vec<(String, String)> = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let t = raw.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        match t.split_once('=') {
            Some((k, v)) => seen.push((k.trim().to_string(), unquote(v.trim()).to_string())),
            None => items.push(Item {
                kind: "error",
                line: i + 1,
                key: file.clone(),
                msg: format!("expected `key = value`, got {t:?}"),
            }),
        }
    }
    for (k, _, required) in CONF_KEYS {
        let v = seen.iter().rev().find(|(n, _)| n == k);
        let (kind, msg) = match (v, required) {
            (Some((_, v)), _) => ("config", format!("{k} = {v}")),
            (None, true) => ("error", format!("{k} is not set")),
            (None, false) => ("config", format!("{k} is not set")),
        };
        items.push(Item {
            kind,
            line: 0,
            key: file.clone(),
            msg,
        });
    }
    items
}

fn unquote(v: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = v.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return inner;
        }
    }
    v
}

/// The directories and files a build of the spec would use. `Err` carries
/// the findings when a key the names are made of is missing.
fn plan_items(spec: &Spec, conf: &str) -> Result<Vec<Item>, Vec<Item>> {
    let conf_val = |k: &str| {
        conf.lines()
            .filter_map(|l| l.split_once('='))
            .rev()
            .find(|(n, _)| n.trim() == k)
            .map(|(_, v)| unquote(v.trim()).to_string())
    };
    let store = conf_val("storedir").unwrap_or_else(|| CONF_KEYS[0].1.to_string());
    let get = |k: &str| spec.get(k).filter(|v| !v.trim().is_empty());
    let (Some(target), Some(version)) = (get("target"), get("version")) else {
        return Err(vec![Item {
            kind: "error",
            line: 0,
            key: "plan".into(),
            msg: "target and version are needed to plan".into(),
        }]);
    };
    let step = |what: &str, path: String| Item {
        kind: "step",
        line: 0,
        key: what.to_string(),
        msg: path,
    };
    let mut items = Vec::new();
    if target == "snapshot" {
        items.push(step(
            "artefact",
            format!("{store}/snapshots/gentoo-{version}.tar.xz"),
        ));
        return Ok(items);
    }
    let (Some(subarch), Some(rel)) = (get("subarch"), get("rel_type")) else {
        return Err(vec![Item {
            kind: "error",
            line: 0,
            key: "plan".into(),
            msg: "subarch and rel_type are needed to plan".into(),
        }]);
    };
    let name = format!("{target}-{subarch}-{version}");
    if let Some(src) = get("source_subpath") {
        items.push(step(
            "seed",
            format!("{store}/builds/{src}.tar.xz (compression suffix may differ)"),
        ));
    }
    if let Some(snap) = get("snapshot") {
        items.push(step(
            "snapshot",
            format!("{store}/snapshots/gentoo-{snap}.tar.xz"),
        ));
    }
    items.push(step("chroot", format!("{store}/tmp/{rel}/{name}")));
    items.push(step(
        "autoresume",
        format!("{store}/tmp/{rel}/.autoresume-{name}"),
    ));
    items.push(step("packages", format!("{store}/packages/{rel}/{name}")));
    items.push(step("kerncache", format!("{store}/kerncache/{rel}/{name}")));
    let base = format!("{store}/builds/{rel}/{name}.tar.xz");
    items.push(step("artefact", base.clone()));
    items.push(step("artefact", format!("{base}.DIGESTS")));
    items.push(step("artefact", format!("{base}.CONTENTS.gz")));
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuation_and_errors_have_line_numbers() {
        let mut p = Vec::new();
        let s = parse_spec("a: 1\n  2\n# c\nbogus\n\tx y\nb: 3\nb: 4\n", "f", &mut p);
        assert_eq!(s.get("a").as_deref(), Some("1 2"));
        assert_eq!(s.get("b").as_deref(), Some("4"));
        let lines: Vec<(&str, usize)> = p.iter().map(|i| (i.kind, i.line)).collect();
        assert_eq!(lines, [("error", 4), ("error", 5), ("warning", 7)]);
    }
}
