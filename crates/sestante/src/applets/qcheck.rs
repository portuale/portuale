//! `qcheck`: compare the files of installed packages with their `CONTENTS`.
//! Read-only: the original's `-u` (rewrite `CONTENTS`) is refused.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use md5::Md5;
use portage_vdb::contents::{ContentsLine, parse_line};
use regex::Regex;
use sha1::{Digest, Sha1};

use super::args::{self, Parsed};
use super::cfgprotect::{mask_dirs, protect_dirs};
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: qcheck [-s REGEX] [-A] [-B] [-H] [-T] [-P] [-p] [-v] [-F FORMAT] [pkgname]...  : verify installed files against CONTENTS";
const KNOWN: &[&str] = &[
    "F",
    "format",
    "s",
    "skip",
    "A",
    "noafk",
    "B",
    "badonly",
    "H",
    "nohash",
    "T",
    "nomtime",
    "P",
    "skip-protected",
    "p",
    "prelink",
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

/// One thing wrong with one file.
struct Problem {
    kind: &'static str,
    path: String,
    detail: String,
}

/// Runs `qcheck`; 0 when every checked file is good, 1 otherwise.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["F", "format", "s", "skip"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if p.has(&["u", "update"]) {
        return fail(
            err,
            "-u would rewrite CONTENTS; sestante only reads the database",
        );
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qcheck"));
    }
    let mut skips = Vec::new();
    for (name, v) in &p.opts {
        if matches!(name.as_str(), "s" | "skip") {
            match Regex::new(v.as_deref().unwrap_or("")) {
                Ok(r) => skips.push(r),
                Err(e) => return fail(err, &format!("{}: {e}", v.as_deref().unwrap_or(""))),
            }
        }
    }
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match check_all(&db, common, &p, &skips, out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qcheck: {msg}");
    crate::EXIT_ERROR
}

fn check_all(
    db: &ReadDb,
    common: &Common,
    p: &Parsed,
    skips: &[Regex],
    out: &mut dyn Write,
) -> Result<bool, String> {
    let verbose = p.has(&["v", "verbose"]);
    let skip_protected = p.has(&["P", "skip-protected"]);
    let (protect, masks) = if skip_protected {
        (protect_dirs(&[]), mask_dirs(&[]))
    } else {
        (Vec::new(), Vec::new())
    };
    let prelink = if p.has(&["p", "prelink"]) {
        find_prelink()
    } else {
        None
    };
    let mut all_good = true;
    for pkg in Pkg::all(db)? {
        if !p.pos.is_empty() && !p.pos.iter().any(|a| matches(a, &pkg, true)) {
            continue;
        }
        let text = db.contents(&pkg.key)?;
        let mut problems = Vec::new();
        let (mut total, mut ignored) = (0usize, 0usize);
        let mut skipped: Vec<String> = Vec::new();
        for line in text.lines().filter_map(parse_line) {
            if skips.iter().any(|r| r.is_match(line.path())) {
                ignored += 1;
                if p.count(&["v", "verbose"]) > 1 {
                    skipped.push(format!("{}: matches regex", line.path()));
                }
                continue;
            }
            if skip_protected && let Some(via) = protecting_entry(line.path(), &protect, &masks) {
                ignored += 1;
                if p.count(&["v", "verbose"]) > 1 {
                    skipped.push(format!("{}: protected via {via}", line.path()));
                }
                continue;
            }
            total += 1;
            if let Some(pr) = check_line(&line, &common.root, p, prelink.as_deref()) {
                problems.push(pr);
            }
        }
        let good = total - problems.len();
        all_good &= problems.is_empty();
        let name = if verbose {
            pkg.cpv()
        } else {
            format!("{}/{}", pkg.key.category, pkg.pn)
        };
        let w = |e: std::io::Error| e.to_string();
        if common.output == Output::Json {
            let items: Vec<String> = problems
                .iter()
                .map(|x| {
                    json::object(&[
                        ("type", json::string(x.kind)),
                        ("path", json::string(&x.path)),
                    ])
                })
                .collect();
            writeln!(
                out,
                "{}",
                json::object(&[
                    ("cpv", json::string(&pkg.cpv())),
                    ("good", good.to_string()),
                    ("total", total.to_string()),
                    ("problems", json::array(&items)),
                ])
            )
            .map_err(w)?;
        } else if p.has(&["B", "badonly"]) {
            if !problems.is_empty() {
                writeln!(out, "{name}").map_err(w)?;
            }
        } else {
            writeln!(out, "Checking {name} ...").map_err(w)?;
            for skip in &skipped {
                writeln!(out, " SKIP {skip}").map_err(w)?;
            }
            for x in &problems {
                let d = if verbose { x.detail.as_str() } else { "" };
                writeln!(out, " {}: {}{d}", x.kind, x.path).map_err(w)?;
            }
            let tail = match ignored {
                0 => String::new(),
                1 => " (1 file was ignored)".to_string(),
                n => format!(" ({n} files were ignored)"),
            };
            writeln!(out, "  * {good} out of {total} files are good{tail}").map_err(w)?;
        }
    }
    Ok(all_good)
}

/// What is wrong with the file `line` describes, if anything.
fn check_line(
    line: &ContentsLine,
    root: &Path,
    p: &Parsed,
    prelink: Option<&Path>,
) -> Option<Problem> {
    let path = line.path();
    let real = root.join(path.trim_start_matches('/'));
    let problem = |kind, detail: String| {
        Some(Problem {
            kind,
            path: path.to_string(),
            detail,
        })
    };
    let meta = match fs::symlink_metadata(&real) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return if p.has(&["A", "noafk"]) {
                None
            } else {
                problem("AFK", String::new())
            };
        }
        Err(e) => return problem("ERROR", format!(" ({e})")),
    };
    let nohash = p.has(&["H", "nohash"]);
    let nomtime = p.has(&["T", "nomtime"]);
    let recorded_mtime = match line {
        ContentsLine::Obj { mtime, .. } | ContentsLine::Sym { mtime, .. } => *mtime,
        _ => 0,
    };
    if let ContentsLine::Obj { md5, .. } = line
        && !nohash
    {
        match digest_undo(&real, md5.len(), prelink) {
            Digest3::Unknown => return problem("UNKNOWN DIGEST", format!(" ({md5})")),
            Digest3::Unreadable(e) => return problem("PERM", format!(" ({e})")),
            Digest3::Value(d) if !d.eq_ignore_ascii_case(md5) => {
                let kind = if md5.len() == 32 {
                    "MD5-DIGEST"
                } else {
                    "SHA1-DIGEST"
                };
                return problem(kind, format!(" (recorded '{md5}' != actual '{d}')"));
            }
            Digest3::Value(_) => {}
        }
    }
    if !nomtime && recorded_mtime != 0 && meta.mtime() != recorded_mtime {
        return problem(
            "MTIME",
            format!(
                " (recorded '{recorded_mtime}' != actual '{}')",
                meta.mtime()
            ),
        );
    }
    None
}

pub(crate) enum Digest3 {
    Value(String),
    Unknown,
    Unreadable(String),
}

/// The `CONFIG_PROTECT` entry covering `path`, unless a mask prefix wins:
/// both lists match by prefix, the mask first.
// Portage: portage-utils 0.97.1 `qcheck.c`, `qcheck_cb`.
fn protecting_entry<'a>(path: &str, protect: &'a [String], masks: &[String]) -> Option<&'a str> {
    if masks.iter().any(|m| path.starts_with(m.as_str())) {
        return None;
    }
    protect
        .iter()
        .find(|e| path.starts_with(e.as_str()))
        .map(String::as_str)
}

/// The `prelink` tool the original shells out to, or `None` when it is not
/// installed: without it `-p` hashes plainly.
// Portage: portage-utils 0.97.1 `libq/prelink.c`, `prelink_available`.
fn find_prelink() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for d in ["/sbin", "/usr/sbin", "/usr/local/sbin"] {
        if !dirs.iter().any(|x| x.as_os_str() == d) {
            dirs.push(PathBuf::from(d));
        }
    }
    find_prelink_in(&dirs)
}

/// `prelink` in the first of `dirs` holding an executable by that name.
fn find_prelink_in(dirs: &[PathBuf]) -> Option<PathBuf> {
    dirs.iter()
        .map(|d| d.join("prelink"))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0))
}

/// True when `head` starts an ELF `ET_EXEC`/`ET_DYN` image, the only files
/// `prelink --undo` understands.
// Portage: portage-utils 0.97.1 `libq/prelink.c`, `is_prelink_elf`.
fn is_prelink_elf(head: &[u8]) -> bool {
    if head.len() < 18 || head[..4] != *b"\x7fELF" {
        return false;
    }
    let e_type = match head[5] {
        1 => u16::from(head[16]) | (u16::from(head[17]) << 8),
        2 => u16::from(head[17]) | (u16::from(head[16]) << 8),
        _ => return false,
    };
    e_type == 2 || e_type == 3
}

/// True when `path` opens to an ELF `ET_EXEC`/`ET_DYN` image; an unreadable
/// file is not one, so the plain digest still reports the error.
fn is_prelink_elf_path(path: &Path) -> bool {
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let mut head = [0u8; 18];
    let mut n = 0;
    while n < head.len() {
        match file.read(&mut head[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return false,
        }
    }
    is_prelink_elf(&head[..n])
}

/// `path` piped through `prelink --undo`, like the original feeding
/// `/dev/stdin`; `None` when prelink fails, so the caller hashes plainly.
// Portage: portage-utils 0.97.1 `libq/prelink.c`, `prelink_undo_hash_cb`.
fn prelink_undone(path: &Path, bin: &Path) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let out = std::process::Command::new(bin)
        .args(["--undo", "--undo-output=-", "/dev/stdin"])
        .stdin(file)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// The hex digest of `path`: MD5 for 32 recorded characters, SHA-1 for 40.
pub(crate) fn digest(path: &Path, recorded_len: usize) -> Digest3 {
    digest_undo(path, recorded_len, None)
}

/// The hex digest of `path`, undoing prelinking first when `prelink` names
/// the tool: only ELF executables go through it, and a prelink failure falls
/// back to the plain file.
// Portage: portage-utils 0.97.1 `qcheck.c`, `qcheck_cb` digest checks.
pub(crate) fn digest_undo(path: &Path, recorded_len: usize, prelink: Option<&Path>) -> Digest3 {
    if let Some(bin) = prelink
        && is_prelink_elf_path(path)
        && let Some(bytes) = prelink_undone(path, bin)
    {
        return hash_bytes(&bytes, recorded_len);
    }
    match fs::File::open(path) {
        Ok(file) => hash_stream(file, recorded_len),
        Err(e) => Digest3::Unreadable(e.to_string()),
    }
}

/// The hex digest of an open file: MD5 for 32 recorded characters, SHA-1
/// for 40.
fn hash_stream(mut file: fs::File, recorded_len: usize) -> Digest3 {
    let mut buf = vec![0u8; 64 * 1024];
    macro_rules! run {
        ($h:expr) => {{
            let mut h = $h;
            loop {
                match file.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => Digest::update(&mut h, &buf[..n]),
                    Err(e) => return Digest3::Unreadable(e.to_string()),
                }
            }
            Digest3::Value(
                Digest::finalize(h)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            )
        }};
    }
    match recorded_len {
        32 => run!(Md5::new()),
        40 => run!(Sha1::new()),
        _ => Digest3::Unknown,
    }
}

/// The hex digest of `bytes`, picked by the recorded length like a file.
fn hash_bytes(bytes: &[u8], recorded_len: usize) -> Digest3 {
    macro_rules! run {
        ($h:expr) => {{
            let mut h = $h;
            Digest::update(&mut h, bytes);
            Digest3::Value(
                Digest::finalize(h)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect(),
            )
        }};
    }
    match recorded_len {
        32 => run!(Md5::new()),
        40 => run!(Sha1::new()),
        _ => Digest3::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_picks_the_algorithm_from_the_recorded_length() {
        let dir = std::env::temp_dir().join(format!("sestante-qcheck-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("a");
        fs::write(&f, b"abc").unwrap();
        let Digest3::Value(m) = digest(&f, 32) else {
            panic!()
        };
        assert_eq!(m, "900150983cd24fb0d6963f7d28e17f72");
        let Digest3::Value(s) = digest(&f, 40) else {
            panic!()
        };
        assert_eq!(s, "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert!(matches!(digest(&f, 7), Digest3::Unknown));
        fs::remove_dir_all(dir).ok();
    }

    /// The ELF gate matches `is_prelink_elf`: magic, then `e_type` at byte
    /// 16 in the file's endianness; only `ET_EXEC`/`ET_DYN` qualify.
    #[test]
    fn prelink_elf_gate_matches_the_original() {
        let mut le = vec![0u8; 18];
        le[..4].copy_from_slice(b"\x7fELF");
        le[4] = 1; // 32-bit
        le[5] = 1; // little-endian
        le[16] = 2; // ET_EXEC
        assert!(is_prelink_elf(&le));
        le[16] = 3; // ET_DYN
        assert!(is_prelink_elf(&le));
        le[16] = 1; // ET_REL: not prelinkable
        assert!(!is_prelink_elf(&le));
        let mut be = le.clone();
        be[5] = 2; // big-endian
        be[16] = 0;
        be[17] = 2; // ET_EXEC
        assert!(is_prelink_elf(&be));
        assert!(!is_prelink_elf(b"tool-bytes"));
        assert!(!is_prelink_elf(&le[..10]));
    }

    /// The tool search needs an executable named `prelink` in one of the
    /// directories.
    #[test]
    fn prelink_search_needs_an_executable() {
        assert_eq!(find_prelink_in(&[]), None);
        let dir = std::env::temp_dir().join(format!("sestante-qcheck-pre-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(find_prelink_in(std::slice::from_ref(&dir)), None);
        let bin = dir.join("prelink");
        fs::write(&bin, "x").unwrap();
        assert_eq!(find_prelink_in(std::slice::from_ref(&dir)), None);
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(find_prelink_in(std::slice::from_ref(&dir)), Some(bin));
        fs::remove_dir_all(dir).ok();
    }

    /// A failing tool falls back to the plain file, like the original's
    /// `cat` fallback; without the tool the plain digest is unchanged.
    #[test]
    fn digest_undo_falls_back_when_prelink_fails() {
        let dir = std::env::temp_dir().join(format!("sestante-qcheck-undo-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut elf = vec![0u8; 64];
        elf[..4].copy_from_slice(b"\x7fELF");
        elf[4] = 1;
        elf[5] = 1;
        elf[16] = 2; // ET_EXEC
        let e = dir.join("e");
        fs::write(&e, &elf).unwrap();
        let Digest3::Value(plain) = digest(&e, 32) else {
            panic!()
        };
        // `/bin/false` exits nonzero, like prelink refusing the file.
        let Digest3::Value(fallback) = digest_undo(&e, 32, Some(Path::new("/bin/false"))) else {
            panic!()
        };
        assert_eq!(plain, fallback);
        let Digest3::Value(missing) = digest_undo(&e, 32, Some(Path::new("/nonexistent-prelink")))
        else {
            panic!()
        };
        assert_eq!(plain, missing);
        assert!(matches!(
            digest_undo(&e, 7, Some(Path::new("/bin/false"))),
            Digest3::Unknown
        ));
        fs::remove_dir_all(dir).ok();
    }
}
