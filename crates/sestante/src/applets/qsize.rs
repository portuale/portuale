//! `qsize`: how many files an installed package has and how much space they use.

use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use portage_vdb::contents::{self, ContentsLine};
use regex::Regex;

use super::args::{self, Parsed};
use super::atom_split::Split;
use super::format::expand;
use super::pkgmatch::{Pkg, matches};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: qsize [-f] [-s] [-S] [-m|-k|-b] [-i REGEXP] [-F FORMAT] [-v] [pkgname]...  : calculate size usage";
const KNOWN: &[&str] = &[
    "f",
    "filesystem",
    "F",
    "format",
    "s",
    "sum",
    "S",
    "sum-only",
    "m",
    "megabytes",
    "k",
    "kilobytes",
    "b",
    "bytes",
    "i",
    "ignore",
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

/// What one package, or the whole run, adds up to.
#[derive(Default, Clone, Copy)]
struct Total {
    files: u64,
    /// Files with a distinct inode: a hard link is counted once.
    unique: u64,
    non_files: u64,
    ignored: u64,
    bytes: u64,
}

impl Total {
    fn add(&mut self, o: Total) {
        self.files += o.files;
        self.unique += o.unique;
        self.non_files += o.non_files;
        self.ignored += o.ignored;
        self.bytes += o.bytes;
    }
}

/// Runs `qsize`; 0 when a package matched, 1 when none did.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["i", "ignore", "F", "format"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "qsize", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qsize"));
    }
    let ignore = match p.value(&["i", "ignore"]).map(Regex::new).transpose() {
        Ok(r) => r,
        Err(e) => return fail(err, &format!("invalid regular expression: {e}")),
    };
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match report(&db, common, &p, ignore.as_ref(), out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qsize: {msg}");
    crate::EXIT_ERROR
}

fn report(
    db: &ReadDb,
    common: &Common,
    p: &Parsed,
    ignore: Option<&Regex>,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let (verbose, on_disk) = (p.has(&["v", "verbose"]), p.has(&["f", "filesystem"]));
    let sum_only = p.has(&["S", "sum-only"]);
    let mut all = Total::default();
    let mut any = false;
    let mut scan = Scan {
        root: &common.root,
        ignore,
        on_disk,
        seen: Default::default(),
    };
    for pkg in Pkg::all(db)? {
        if !p.pos.is_empty() && !p.pos.iter().any(|a| matches(a, &pkg, true)) {
            continue;
        }
        any = true;
        let t = measure(db, &pkg, &mut scan)?;
        all.add(t);
        if !sum_only {
            writeln!(
                out,
                "{}",
                line(
                    &name(db, &pkg, p, verbose)?,
                    &pkg.cpv(),
                    t,
                    p,
                    common.output
                )
            )
            .map_err(|e| e.to_string())?;
        }
    }
    if any && (sum_only || p.has(&["s", "sum"])) {
        writeln!(out, "{}", line("Totals", "", all, p, common.output))
            .map_err(|e| e.to_string())?;
    }
    Ok(any)
}

/// What one run of `qsize` measures with: where the files are, what to skip,
/// and the inodes already counted (one set for the whole run, so a file
/// linked into two packages counts once).
struct Scan<'a> {
    root: &'a Path,
    ignore: Option<&'a Regex>,
    on_disk: bool,
    seen: std::collections::HashSet<(u64, u64)>,
}

/// Counts the files of `pkg` on disk. Every object and symlink of `CONTENTS`
/// is a file, even one that cannot be read; its size is added once per
/// inode. Directories and devices are non-files.
fn measure(db: &ReadDb, pkg: &Pkg, scan: &mut Scan) -> Result<Total, String> {
    let mut t = Total::default();
    for l in db
        .contents(&pkg.key)?
        .lines()
        .filter_map(contents::parse_line)
    {
        if scan.ignore.is_some_and(|r| r.is_match(l.path())) {
            t.ignored += 1;
        } else if let ContentsLine::Obj { .. } | ContentsLine::Sym { .. } = l {
            t.files += 1;
            let real = scan.root.join(l.path().trim_start_matches('/'));
            if let Ok(m) = std::fs::symlink_metadata(&real)
                && scan.seen.insert((m.dev(), m.ino()))
            {
                t.unique += 1;
                t.bytes += if scan.on_disk {
                    m.blocks() * 512
                } else {
                    m.len()
                };
            }
        } else {
            t.non_files += 1;
        }
    }
    Ok(t)
}

/// The name one per-package line starts with: with `-F` the format expanded
/// over the full atom (`category/pf:slot::repo`), otherwise `category/name`
/// or `category/pf` with `-v` (`-F` wins over `-v`).
///
/// # Errors
/// The database cannot be read, or the package's atom does not split.
fn name(db: &ReadDb, pkg: &Pkg, p: &Parsed, verbose: bool) -> Result<String, String> {
    // Portage: qsize.c, `qsize_cb` prints `atom_format(fmt, full_atom)`;
    // the summary line below never uses the format.
    if let Some(f) = p.value(&["F", "format"]) {
        let repo = db.field(&pkg.key, "repository")?;
        let atom = if repo.is_empty() {
            format!("{}:{}", pkg.cpv(), pkg.slot)
        } else {
            format!("{}:{}::{repo}", pkg.cpv(), pkg.slot)
        };
        return Ok(expand(f, &Split::parse(&atom)?));
    }
    Ok(pkg.name(verbose))
}

fn line(name: &str, cpv: &str, t: Total, p: &Parsed, output: Output) -> String {
    if output == Output::Json {
        return json::object(&[
            ("cpv", json::string(cpv)),
            ("files", t.files.to_string()),
            ("unique", t.unique.to_string()),
            ("non_files", t.non_files.to_string()),
            ("ignored", t.ignored.to_string()),
            ("bytes", t.bytes.to_string()),
        ]);
    }
    let ign = if t.ignored > 0 {
        format!(", {} names-ignored", t.ignored)
    } else {
        String::new()
    };
    let files = if t.unique == t.files {
        format!("{} files", t.files)
    } else {
        format!("{} files ({} unique)", t.files, t.unique)
    };
    format!(
        "{name}: {files}, {} non-files{ign}, {}",
        t.non_files,
        size(t.bytes, p)
    )
}

fn size(n: u64, p: &Parsed) -> String {
    let rounded = |div: f64, unit: &str| format!("{} {unit}", (n as f64 / div).round() as u64);
    if p.has(&["b", "bytes"]) {
        format!("{n} bytes")
    } else if p.has(&["m", "megabytes"]) {
        rounded(1024.0 * 1024.0, "MiB")
    } else if p.has(&["k", "kilobytes"]) {
        rounded(1024.0, "KiB")
    } else {
        human(n)
    }
}

/// `598.1K`, `22.8M`; a size under 1 KiB is the bare number of bytes.
fn human(n: u64) -> String {
    // Like the original, the part above a kilobyte is cut to whole units of
    // the step before it, so 53.5508 M still shows as 53.5M.
    for (i, unit) in ["", "K", "M", "G", "T"].into_iter().enumerate() {
        let v = match i {
            0 => n as f64,
            _ => (n >> (10 * (i - 1))) as f64 / 1024.0,
        };
        if v < 1024.0 || unit == "T" {
            return if i == 0 {
                n.to_string()
            } else {
                format!("{:.1}{unit}", (v * 10.0 + 0.5).floor() / 10.0)
            };
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn human_sizes_use_one_decimal_from_a_kilobyte_up() {
        assert_eq!(human(0), "0");
        assert_eq!(human(1023), "1023");
        assert_eq!(human(612_471), "598.1K");
        assert_eq!(human(23_861_268), "22.8M");
        // Exactly 748.25 K: halves round up, as the original does.
        assert_eq!(human(766_208), "748.3K");
        // 53.5508 M: the step before is cut to whole units, as the original does.
        assert_eq!(human(56_151_846), "53.5M");
    }

    #[test]
    fn explicit_units_round_to_the_nearest() {
        let p = |f: &str| args::parse(&[f.to_string()], &[]).unwrap();
        assert_eq!(size(118_608, &p("-k")), "116 KiB");
        assert_eq!(size(118_608, &p("-m")), "0 MiB");
        assert_eq!(size(814_537, &p("-m")), "1 MiB");
        assert_eq!(size(5, &p("-b")), "5 bytes");
    }
}
