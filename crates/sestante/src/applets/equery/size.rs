//! `equery size`: how many files an installed package has and how many bytes
//! they take, counted from `CONTENTS` and the files on disk.

use std::collections::HashSet;
use std::io::Write;
use std::os::unix::fs::MetadataExt;

use portage_vdb::contents;

use super::Eq;
use super::query::select;
use crate::applets::args::{self, Parsed};
use crate::applets::pkgmatch::Pkg;
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: equery size [-b] [-f] <query>...  : print the total size of the files of installed packages";
const KNOWN: &[&str] = &[
    "b",
    "bytes",
    "f",
    "full-regex",
    "e",
    "exact-name",
    "h",
    "help",
];

/// What one package adds up to.
struct Size {
    /// Entries of `CONTENTS` that exist on disk, hard links counted once.
    files: u64,
    /// Entries that cannot be looked at.
    missing: u64,
    bytes: u64,
}

/// Runs `equery size`; 0 when every query named a package, 1 when one did not.
pub fn run(eq: &Eq, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &[]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of equery size"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    // Portage: gentoolkit 0.8.2, equery/size.py, parse_module_options warns
    // that exact matching is now the default, then continues as normal.
    if p.has(&["e", "exact-name"]) {
        let _ = writeln!(
            err,
            "equery size: -e, --exact-name is now default; use globbing to simulate the old behavior"
        );
    }
    let db = match ReadDb::open(eq.common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match report(eq, &db, &p, out, err) {
        Ok(all) => u8::from(!all),
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "equery size: {msg}");
    crate::EXIT_ERROR
}

fn report(
    eq: &Eq,
    db: &ReadDb,
    p: &Parsed,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<bool, String> {
    let w = |e: std::io::Error| e.to_string();
    let regex = p.has(&["f", "full-regex"]);
    let mut all_named = true;
    let mut first = true;
    for arg in &p.pos {
        let pkgs = select(db, arg, regex)?;
        if pkgs.is_empty() {
            writeln!(err, "!!! No installed packages matching '{arg}'").map_err(w)?;
            all_named = false;
        }
        for pkg in pkgs {
            let s = measure(db, eq, &pkg)?;
            if !eq.quiet && !first && eq.common.output == Output::Text {
                writeln!(out).map_err(w)?;
            }
            first = false;
            write_one(eq, p, &pkg, &s, out).map_err(w)?;
        }
    }
    Ok(all_named)
}

fn write_one(eq: &Eq, p: &Parsed, pkg: &Pkg, s: &Size, out: &mut dyn Write) -> std::io::Result<()> {
    let cpv = pkg.cpv();
    if eq.common.output == Output::Json {
        return writeln!(
            out,
            "{}",
            json::object(&[
                ("cpv", json::string(&cpv)),
                ("files", s.files.to_string()),
                ("inaccessible", s.missing.to_string()),
                ("bytes", s.bytes.to_string()),
            ])
        );
    }
    if eq.quiet {
        return writeln!(
            out,
            "{cpv}: total({}), inaccessible({}), size({})",
            s.files, s.missing, s.bytes
        );
    }
    let size = if p.has(&["b", "bytes"]) {
        s.bytes.to_string()
    } else {
        human(s.bytes)
    };
    writeln!(out, " * {cpv}")?;
    writeln!(out, "         Total files : {}", s.files)?;
    writeln!(out, "         Total size  : {size}")
}

/// Counts the entries of `CONTENTS` that exist on disk and adds their sizes;
/// a file with several hard links counts once.
fn measure(db: &ReadDb, eq: &Eq, pkg: &Pkg) -> Result<Size, String> {
    let mut s = Size {
        files: 0,
        missing: 0,
        bytes: 0,
    };
    let mut seen: HashSet<(u64, u64)> = HashSet::new();
    for l in db
        .contents(&pkg.key)?
        .lines()
        .filter_map(contents::parse_line)
    {
        let real = eq.common.root.join(l.path().trim_start_matches('/'));
        match std::fs::symlink_metadata(&real) {
            Ok(m) => {
                if seen.insert((m.dev(), m.ino())) {
                    s.files += 1;
                    s.bytes += m.len();
                }
            }
            Err(_) => s.missing += 1,
        }
    }
    Ok(s)
}

/// Binary units, two decimals cut (not rounded), `.00` left off, `.50` kept; below a
/// kilobyte the bare number.
fn human(n: u64) -> String {
    let units = ["KiB", "MiB", "GiB", "TiB"];
    if n < 1024 {
        return n.to_string();
    }
    let mut unit = 0;
    while unit + 1 < units.len() && n >> (10 * (unit + 2)) > 0 {
        unit += 1;
    }
    // Hundredths of the unit, computed on integers so nothing rounds.
    let hundredths = (u128::from(n) * 100) >> (10 * (unit + 1));
    let (whole, frac) = (hundredths / 100, hundredths % 100);
    match frac {
        0 => format!("{whole} {}", units[unit]),
        f => format!("{whole}.{f:02} {}", units[unit]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_cut_to_two_decimals() {
        assert_eq!(human(0), "0");
        assert_eq!(human(2741), "2.67 KiB");
        assert_eq!(human(622_944), "608.34 KiB");
        assert_eq!(human(1024), "1 KiB");
        assert_eq!(human(1024 * 1024 + 1024 * 512), "1.50 MiB");
        assert_eq!(human(1u64 << 40), "1 TiB");
    }
}
