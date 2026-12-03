//! `qtegrity`: compare the digests the kernel's IMA measured with a store of
//! known-good digests, or record one executable in the user's own store (`-a`).

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;

use super::args;
use crate::common::{Common, Output};
use crate::json;

const USAGE: &str =
    "usage: qtegrity [-i] [-s]  : check IMA measurements against known-good digests";
const KNOWN: &[&str] = &[
    "i",
    "ignore-non-existent",
    "s",
    "show-matches",
    "a",
    "add",
    "v",
    "verbose",
    "q",
    "quiet",
    "C",
    "nocolor",
    "color",
    "h",
    "help",
];
const MEASUREMENTS: &str = "sys/kernel/security/ima/ascii_runtime_measurements";
/// The user's own store is looked at before the system one.
const STORES: &[&str] = &["var/db/QTEGRITY_custom", "var/db/QTEGRITY"];

/// What one measurement came to.
struct Finding {
    status: &'static str,
    path: String,
    recorded: Option<String>,
    known: Option<String>,
}

/// Runs `qtegrity`; 0 when nothing differs, 1 when a digest does not match or
/// has no known-good value, 2 when the measurements cannot be read.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "qtegrity: {msg}");
        crate::EXIT_ERROR
    };
    let p = match args::parse(argv, &["a", "add"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "qtegrity", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qtegrity"));
    }
    if let Some(file) = p.value(&["a", "add"]) {
        return match add(common, file, out) {
            Ok(()) => 0,
            Err(e) => fail(err, &e),
        };
    }
    if p.has(&["a", "add"]) {
        return fail(err, "-a needs the file to record");
    }
    let path = common.root.join(MEASUREMENTS);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            return fail(
                err,
                &format!("cannot read {}: {e} (is IMA enabled?)", path.display()),
            );
        }
    };
    let store = load_stores(common);
    let (ignore_missing, show) = (
        p.has(&["i", "ignore-non-existent"]),
        p.has(&["s", "show-matches"]),
    );
    let mut bad = false;
    for f in check(common, &text, &store, ignore_missing) {
        bad |= matches!(f.status, "mismatch" | "no-digest");
        if f.status == "match" && !show {
            continue;
        }
        let _ = writeln!(out, "{}", render(&f, common.output == Output::Json));
    }
    u8::from(bad)
}

/// `-a FILE`: records the SHA-256 of the executable `FILE` in the user's
/// store, replacing an earlier line for the same path. Nothing else is
/// written; the store is replaced in one step.
fn add(common: &Common, file: &str, out: &mut dyn Write) -> Result<(), String> {
    let store = common.root.join(STORES[0]);
    let src = common.root.join(file.trim_start_matches('/'));
    let meta = fs::metadata(&src).map_err(|e| format!("Couldn't access file '{file}': {e}"))?;
    if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
        return Err(format!("File '{file}' is not an executable file"));
    }
    let bytes = fs::read(&src).map_err(|e| format!("{file}: {e}"))?;
    let digest = portage_binpkg::bytes_hex_digest(&bytes, "SHA256").ok_or("no SHA-256")?;
    let _ = writeln!(out, "Adding {file} to /{}", STORES[0]);
    let old = match fs::read_to_string(&store) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", store.display())),
    };
    let mut text = String::new();
    for line in old.lines() {
        if line.split_once(" file:").is_some_and(|(_, p)| p == file) {
            let _ = writeln!(
                out,
                "Executable already recorded, replacing digest with {digest}"
            );
        } else {
            text.push_str(line);
            text.push('\n');
        }
    }
    text.push_str(&format!("sha256:{digest} file:{file}\n"));
    if let Some(dir) = store.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let tmp = store.with_extension("new");
    fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    fs::rename(&tmp, &store).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("{}: {e}", store.display())
    })
}

/// Known-good digests by `(algorithm, path)`; the user's store wins.
fn load_stores(common: &Common) -> HashMap<(String, String), String> {
    let mut m = HashMap::new();
    for s in STORES {
        let Ok(t) = fs::read_to_string(common.root.join(s)) else {
            continue;
        };
        for line in t.lines() {
            // `algo:digest file:/path`
            let Some((dig, rest)) = line.split_once(' ') else {
                continue;
            };
            let (Some((algo, hex)), Some(path)) = (dig.split_once(':'), rest.strip_prefix("file:"))
            else {
                continue;
            };
            m.entry((algo.to_string(), path.to_string()))
                .or_insert_with(|| hex.to_string());
        }
    }
    m
}

/// One finding per measurement line of the runtime list.
fn check(
    common: &Common,
    text: &str,
    store: &HashMap<(String, String), String>,
    ignore_missing: bool,
) -> Vec<Finding> {
    let mut v = Vec::new();
    for line in text.lines() {
        // `10 <template hash> ima-ng <algo>:<digest> <path>`
        let mut t = line.splitn(5, ' ');
        let (Some("10"), Some(_), Some(_), Some(dig), Some(rest)) =
            (t.next(), t.next(), t.next(), t.next(), t.next())
        else {
            continue;
        };
        let Some((algo, hex)) = dig.split_once(':') else {
            continue;
        };
        let path = rest.to_string();
        let mk = |status, known| Finding {
            status,
            path: path.clone(),
            recorded: Some(hex.to_string()),
            known,
        };
        if !path.starts_with('/') {
            v.push(mk("kernel", None));
            continue;
        }
        let Ok(meta) = fs::metadata(common.root.join(path.trim_start_matches('/'))) else {
            if !ignore_missing {
                v.push(mk("missing", None));
            }
            continue;
        };
        if meta.permissions().mode() & 0o111 == 0 {
            continue;
        }
        match store.get(&(algo.to_string(), path.clone())) {
            None => v.push(mk("no-digest", None)),
            Some(k) if k.eq_ignore_ascii_case(hex) => v.push(mk("match", Some(k.clone()))),
            Some(k) => v.push(mk("mismatch", Some(k.clone()))),
        }
    }
    v
}

fn render(f: &Finding, as_json: bool) -> String {
    if as_json {
        return json::object(&[
            ("status", json::string(f.status)),
            ("path", json::string(&f.path)),
            ("recorded", json::opt(f.recorded.as_deref())),
            ("known_good", json::opt(f.known.as_deref())),
        ]);
    }
    let (recorded, known) = (
        f.recorded.as_deref().unwrap_or(""),
        f.known.as_deref().unwrap_or(""),
    );
    match f.status {
        "kernel" => format!("Seems like a kernel process: {}", f.path),
        "missing" => format!("Couldn't access recorded file '{}'", f.path),
        "no-digest" => format!("No digest found for: {}", f.path),
        "match" => format!("Success! Digest matched for {}", f.path),
        _ => format!(
            "Digest didn't match for {}\nKnown-good: '{known}'...\nRecorded: '{recorded}'\n",
            f.path
        ),
    }
}
