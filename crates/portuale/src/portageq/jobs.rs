//! `portageq jobs`: what the running `emerge`/`mrg` processes publish.
//!
//! Each observed process writes `emerge-<pid>.json` (and may serve
//! `emerge-<pid>.sock`, one JSON line per connection) under
//! `<EPREFIX>/run/portage`. This is the reader; the schema is Portage's
//! schema 1, so either program's snapshots are readable.

#[path = "cgroup.rs"]
mod cgroup;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

/// Where status files live. Portage: `PORTAGE_RUN_PATH`.
const RUN_PATH: &str = "/run/portage";
const SOCKET_TIMEOUT: Duration = Duration::from_millis(500);

const NOT_ENABLED_HINT: &str = "Nothing to report. Note that emerge only publishes status when it is started with FEATURES=\"observability\"; see make.conf(5).\n";

/// A parsed JSON value. Numbers keep their source text.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Json {
    Null,
    Bool(bool),
    Num(String),
    Str(String),
    Arr(Vec<Json>),
    Obj(BTreeMap<String, Json>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(m) => m.get(key),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => n.parse().ok(),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Python's `json.dumps(sort_keys=True, indent=2)`.
    pub(super) fn dumps(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out
    }

    fn write(&self, out: &mut String, depth: usize) {
        let pad = |n: usize| "  ".repeat(n);
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Num(n) => out.push_str(n),
            Json::Str(s) => write_string(s, out),
            Json::Arr(items) if items.is_empty() => out.push_str("[]"),
            Json::Arr(items) => {
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    item.write(out, depth + 1);
                    out.push_str(if i + 1 < items.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(depth));
                out.push(']');
            }
            Json::Obj(m) if m.is_empty() => out.push_str("{}"),
            Json::Obj(m) => {
                out.push_str("{\n");
                for (i, (k, v)) in m.iter().enumerate() {
                    out.push_str(&pad(depth + 1));
                    write_string(k, out);
                    out.push_str(": ");
                    v.write(out, depth + 1);
                    out.push_str(if i + 1 < m.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad(depth));
                out.push('}');
            }
        }
    }
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Parse one JSON document; `None` on any deviation.
pub(super) fn parse_json(text: &str) -> Option<Json> {
    let mut chars = text.chars().peekable();
    let v = parse_value(&mut chars)?;
    skip_ws(&mut chars);
    chars.peek().is_none().then_some(v)
}

type Chars<'a> = std::iter::Peekable<std::str::Chars<'a>>;

fn skip_ws(c: &mut Chars<'_>) {
    while c.peek().is_some_and(|ch| ch.is_whitespace()) {
        c.next();
    }
}

fn parse_value(c: &mut Chars<'_>) -> Option<Json> {
    skip_ws(c);
    match *c.peek()? {
        '{' => {
            c.next();
            let mut m = BTreeMap::new();
            skip_ws(c);
            if c.peek() == Some(&'}') {
                c.next();
                return Some(Json::Obj(m));
            }
            loop {
                skip_ws(c);
                let k = parse_string(c)?;
                skip_ws(c);
                (c.next()? == ':').then_some(())?;
                m.insert(k, parse_value(c)?);
                skip_ws(c);
                match c.next()? {
                    ',' => {}
                    '}' => return Some(Json::Obj(m)),
                    _ => return None,
                }
            }
        }
        '[' => {
            c.next();
            let mut v = Vec::new();
            skip_ws(c);
            if c.peek() == Some(&']') {
                c.next();
                return Some(Json::Arr(v));
            }
            loop {
                v.push(parse_value(c)?);
                skip_ws(c);
                match c.next()? {
                    ',' => {}
                    ']' => return Some(Json::Arr(v)),
                    _ => return None,
                }
            }
        }
        '"' => parse_string(c).map(Json::Str),
        't' => word(c, "true", Json::Bool(true)),
        'f' => word(c, "false", Json::Bool(false)),
        'n' => word(c, "null", Json::Null),
        _ => {
            let mut n = String::new();
            while c
                .peek()
                .is_some_and(|ch| ch.is_ascii_digit() || "+-.eE".contains(*ch))
            {
                n.push(c.next()?);
            }
            n.parse::<f64>().ok()?;
            Some(Json::Num(n))
        }
    }
}

fn word(c: &mut Chars<'_>, w: &str, v: Json) -> Option<Json> {
    for expect in w.chars() {
        (c.next()? == expect).then_some(())?;
    }
    Some(v)
}

fn parse_string(c: &mut Chars<'_>) -> Option<String> {
    (c.next()? == '"').then_some(())?;
    let mut out = String::new();
    loop {
        match c.next()? {
            '"' => return Some(out),
            '\\' => match c.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                'b' => out.push('\u{8}'),
                'f' => out.push('\u{c}'),
                'u' => {
                    let mut unit = hex4(c)?;
                    if (0xd800..0xdc00).contains(&unit) {
                        (c.next()? == '\\' && c.next()? == 'u').then_some(())?;
                        let low = hex4(c)?;
                        unit = 0x10000 + ((unit - 0xd800) << 10) + (low.checked_sub(0xdc00)?);
                    }
                    out.push(char::from_u32(unit)?);
                }
                other => out.push(other),
            },
            ch => out.push(ch),
        }
    }
}

fn hex4(c: &mut Chars<'_>) -> Option<u32> {
    let s: String = (0..4).filter_map(|_| c.next()).collect();
    u32::from_str_radix(&s, 16).ok()
}

/// `<eprefix>/run/portage`, always absolute: an empty prefix gives
/// `/run/portage`, never a path relative to the working directory.
pub(super) fn status_dir(eprefix: &str) -> PathBuf {
    PathBuf::from(format!("{}{RUN_PATH}", eprefix.trim_end_matches('/')))
}

/// The pid in an `emerge-<pid>.{json,sock}` file name.
fn path_pid(path: &Path) -> Option<i64> {
    let stem = path.file_stem()?.to_str()?;
    let pid = stem.strip_prefix("emerge-")?;
    pid.chars()
        .all(|c| c.is_ascii_digit())
        .then(|| pid.parse().ok())?
}

fn pid_alive(pid: i64) -> bool {
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    // SAFETY: signal 0 only checks that the process exists.
    let rc = unsafe { libc::kill(pid, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

/// A snapshot is live when it is an object whose `emerge_pid` is a
/// positive integer equal to the pid in its file name and that process
/// exists: a recycled pid must not claim a stale file.
fn live_pid(snapshot: &Json, path: &Path) -> Option<i64> {
    let Json::Num(n) = snapshot.get("emerge_pid")? else {
        return None;
    };
    let pid: i64 = n.parse().ok()?;
    (pid > 0 && Some(pid) == path_pid(path) && pid_alive(pid)).then_some(pid)
}

fn read_socket(path: &Path) -> Option<Json> {
    let stream = std::os::unix::net::UnixStream::connect(path).ok()?;
    stream.set_read_timeout(Some(SOCKET_TIMEOUT)).ok()?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).ok()?;
    parse_json(&line)
}

/// Every live snapshot, ordered by pid. The socket answers with a fresh
/// snapshot, so it is tried first; the status file is the fallback.
pub(super) fn read_snapshots(eprefix: &str) -> Vec<Json> {
    let dir = status_dir(eprefix);
    let mut by_pid: BTreeMap<i64, Json> = BTreeMap::new();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    files.sort();
    for p in files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "sock"))
    {
        if let Some(s) = read_socket(p)
            && let Some(pid) = live_pid(&s, p)
        {
            by_pid.insert(pid, s);
        }
    }
    for p in files
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
    {
        if path_pid(p).is_some_and(|pid| by_pid.contains_key(&pid)) {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(p)
            && let Some(s) = parse_json(&text)
            && let Some(pid) = live_pid(&s, p)
        {
            by_pid.insert(pid, s);
        }
    }
    by_pid.into_values().collect()
}

/// The cgroup counters Portage renders, in its order, with its labels.
// Portage: lib/_emerge/_observability.py, _RESOURCE_FIELDS
const RESOURCE_FIELDS: [(&str, &str); 8] = [
    ("cpu_usec", "CPU"),
    ("mem_current", "Mem"),
    ("mem_peak", "MaxMem"),
    ("mem_swap_current", "Swap"),
    ("mem_swap_peak", "MaxSwap"),
    ("mem_zswap_current", "ZSwap"),
    ("io_read_bytes", "I/O R"),
    ("io_write_bytes", "I/O W"),
];

/// Portage's `bytes_to_human`: binary units, two decimals.
// Portage: lib/portage/util/human_readable.py, bytes_to_human
fn human_bytes(bytes: f64) -> String {
    const UNITS: [&str; 6] = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
    let mut size = bytes;
    let mut unit = 0;
    while size >= 1024.0 && unit + 1 < UNITS.len() {
        size /= 1024.0;
        unit += 1;
    }
    format!("{size:.2} {}", UNITS[unit])
}

/// Mean CPUs kept busy over the build, appended when that duration is
/// known and positive; the quotient means nothing otherwise.
// Portage: lib/_emerge/_observability.py, _format_cpu / average_parallelism
fn cpu_seconds(usec: f64, build_elapsed: Option<f64>) -> String {
    let seconds = usec / 1e6;
    match build_elapsed {
        Some(elapsed) if elapsed > 0.0 => format!("{seconds:.2}s ({:.2}x)", seconds / elapsed),
        _ => format!("{seconds:.2}s"),
    }
}

/// Portage's `format_resources`: `Label: value` pairs joined with `", "`,
/// empty when the object is missing, empty, or holds no known counter.
/// Zero-valued counters render: no I/O is a fact about the build.
// Portage: lib/_emerge/_observability.py, format_resources
fn format_resources(task: &Json) -> String {
    let Some(Json::Obj(counters)) = task.get("resources") else {
        return String::new();
    };
    let build_elapsed = task.get("build_elapsed").and_then(Json::as_f64);
    let mut parts = Vec::new();
    for (key, label) in RESOURCE_FIELDS {
        let Some(value) = counters.get(key).and_then(Json::as_f64) else {
            continue;
        };
        let rendered = if key == "cpu_usec" {
            cpu_seconds(value, build_elapsed)
        } else {
            human_bytes(value)
        };
        parts.push(format!("{label}: {rendered}"));
    }
    parts.join(", ")
}

fn count(jobs: Option<&Json>, key: &str) -> String {
    jobs.and_then(|j| j.get(key))
        .and_then(Json::as_f64)
        .map_or_else(|| "0".to_string(), |v| (v as i64).to_string())
}

/// The table `portageq jobs` prints.
pub(super) fn format_snapshots(snapshots: &[Json]) -> String {
    if snapshots.is_empty() {
        return "No emerge processes are currently running.\n".to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    for s in snapshots {
        let jobs = s.get("jobs");
        let pid = s
            .get("emerge_pid")
            .and_then(Json::as_f64)
            .map_or_else(|| "?".to_string(), |p| (p as i64).to_string());
        lines.push(format!(
            "emerge[{pid}]: {} running, {}/{} done, {} failed",
            count(jobs, "running"),
            count(jobs, "completed"),
            count(jobs, "total"),
            count(jobs, "failed")
        ));
        // Older snapshots carry no `resolve` object and print as before.
        if let Some(resolve) = s.get("resolve").filter(|v| matches!(v, Json::Obj(_))) {
            let phase = resolve.get("phase").and_then(Json::as_str).unwrap_or("?");
            lines.push(format!(
                "  resolving: {phase}, {} packages, {} dependencies, backtrack {}/{}",
                count(Some(resolve), "nodes"),
                count(Some(resolve), "deps"),
                count(Some(resolve), "restarts"),
                count(Some(resolve), "max_restarts"),
            ));
        }
        let Some(Json::Arr(tasks)) = s.get("tasks") else {
            continue;
        };
        for t in tasks {
            let elapsed = t
                .get("elapsed")
                .and_then(Json::as_f64)
                .map_or_else(|| "-".to_string(), |e| format!("{}s", (e as i64).max(0)));
            let nonempty = |k: &str| t.get(k).and_then(Json::as_str).filter(|v| !v.is_empty());
            let phase = nonempty("phase")
                .or_else(|| nonempty("kind"))
                .unwrap_or("-");
            let cpv = t.get("cpv").and_then(Json::as_str).unwrap_or("?");
            let mut line = format!("  {cpv:<45} {phase:<10} {elapsed:>7}");
            let resources = format_resources(t);
            if !resources.is_empty() {
                line.push_str(&format!("  [{resources}]"));
            }
            lines.push(line);
        }
    }
    lines.join("\n") + "\n"
}

/// `emerge --status`: the viewer half of the reader. Unlike `jobs` (the
/// reader rule: exit 0 always), the viewer follows the missing-feature
/// hint: nothing read and no `observability` means empty stdout, the hint
/// on stderr, and exit 1; otherwise the table (or the `--json` list).
// Portage: _emerge/main.py, myaction == "status"
pub(crate) fn run_status(json: bool) -> ExitCode {
    let eprefix = std::env::var("EPREFIX").unwrap_or_default();
    let snapshots = read_snapshots(&eprefix);
    if snapshots.is_empty() && !observability_on() {
        eprint!("{NOT_ENABLED_HINT}");
        return ExitCode::from(1);
    }
    if json {
        println!("{}", Json::Arr(snapshots).dumps());
    } else {
        print!("{}", format_snapshots(&snapshots));
    }
    ExitCode::SUCCESS
}

pub(super) fn jobs(args: &[String]) -> u8 {
    let eprefix = std::env::var("EPREFIX").unwrap_or_default();
    let snapshots = read_snapshots(&eprefix);
    let hint = snapshots.is_empty() && !observability_on();
    if hint {
        eprint!("{NOT_ENABLED_HINT}");
    }
    if args.iter().any(|a| a == "--json") {
        println!("{}", Json::Arr(snapshots).dumps());
    } else if !hint {
        print!("{}", format_snapshots(&snapshots));
    }
    0
}

/// Whether this configuration's FEATURES has `observability`.
fn observability_on() -> bool {
    let config_root = portage_repo::config_root_from_env();
    let root = portage_repo::root_from_env();
    crate::pretend::load_config_quiet(&config_root, &root)
        .ok()
        .and_then(|c| c.resolved_incremental("FEATURES"))
        .is_some_and(|f| f.iter().any(|t| t == "observability"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(text: &str) -> Json {
        parse_json(text).expect("the pinned snapshot parses")
    }

    /// A resolve-time snapshot gets one more line under the emerge line.
    #[test]
    fn jobs_prints_the_resolving_line() {
        let s = snapshot(
            r#"{"emerge_pid": 4242, "jobs": {"completed": 0, "failed": 0, "running": 0, "total": 0}, "resolve": {"deps": 3870, "max_restarts": 20, "nodes": 1240, "phase": "resolve", "restarts": 2}, "tasks": []}"#,
        );
        assert_eq!(
            format_snapshots(&[s]),
            "emerge[4242]: 0 running, 0/0 done, 0 failed\n  \
             resolving: resolve, 1240 packages, 3870 dependencies, backtrack 2/20\n"
        );
    }

    /// A snapshot from an older portuale has no `resolve` key and prints
    /// exactly as before.
    #[test]
    fn jobs_without_resolve_key_prints_as_before() {
        let s = snapshot(
            r#"{"emerge_pid": 4242, "jobs": {"completed": 3, "failed": 0, "running": 1, "total": 5}, "tasks": []}"#,
        );
        assert_eq!(
            format_snapshots(&[s]),
            "emerge[4242]: 1 running, 3/5 done, 0 failed\n"
        );
    }
}
