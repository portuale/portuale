//! `qpkg`: the binary packages in `$PKGDIR`, and which of them nothing needs.
//!
//! Listing, and deleting the packages nothing needs (`-c`, `-E`; `-p` only
//! shows them). Building packages (`qpkg atom`) writes files and is refused.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;

use portage_vdb::EntryKey;

use super::args::{self, Parsed};
use super::atom_split::split_pnv;
use super::pkgmatch::{Pkg, matches};
use crate::binpkgs;
use crate::binpkgs::Bin;
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;
use crate::tree::Tree;

const USAGE: &str =
    "usage: qpkg [-c|-E|-l] [-p] [-P pkgdir] [atom]...  : binary packages in PKGDIR";
const KNOWN: &[&str] = &[
    "c", "clean", "E", "eclean", "l", "list", "p", "pretend", "P", "pkgdir", "v", "verbose", "q",
    "quiet", "C", "nocolor", "color", "h", "help",
];
const WRITES: &str = "writes files: not implemented yet";

/// Runs `qpkg`; 0 on success, 1 when nothing matched, 2 on a usage error or a
/// form that would write.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["P", "pkgdir"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(rc) = args::write_version(&p, "qpkg", out) {
        return rc;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        return fail(err, &format!("{bad} is not an option of qpkg"));
    }
    let clean = p.has(&["c", "clean"]);
    let eclean = p.has(&["E", "eclean"]);
    let pretend = p.has(&["p", "pretend"]);
    let list = p.has(&["l", "list"]);
    if !clean && !eclean && !list && !p.pos.is_empty() && !pretend {
        return fail(err, WRITES);
    }
    if !clean && !eclean && !list && p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    match go(common, &p, (clean, eclean, pretend), out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qpkg: {msg}");
    crate::EXIT_ERROR
}

fn go(
    common: &Common,
    p: &Parsed,
    (clean, eclean, pretend): (bool, bool, bool),
    out: &mut dyn Write,
) -> Result<bool, String> {
    let db = ReadDb::open(common)?;
    let installed = Pkg::all(&db)?;
    let io = |e: std::io::Error| e.to_string();
    if !clean && !eclean && !p.has(&["l", "list"]) {
        // `qpkg -p atom`: what building would do, without writing.
        let mut any = false;
        for arg in &p.pos {
            for pkg in installed.iter().filter(|k| matches(arg, k, false)) {
                any = true;
                writeln!(out, " - {}:", pkg.cpv()).map_err(io)?;
            }
        }
        if any {
            let dir = binpkgs::pkgdir(common, p.value(&["P", "pkgdir"]));
            writeln!(out, " * Packages can be found in {}", dir.display()).map_err(io)?;
        }
        return Ok(any);
    }
    let dir = binpkgs::pkgdir(common, p.value(&["P", "pkgdir"]));
    let mut bins = binpkgs::read(&dir)?;
    if !p.pos.is_empty() {
        bins.retain(|b| p.pos.iter().any(|a| matches(a, &as_pkg(b), false)));
    }
    let json_out = common.output == Output::Json;
    if clean || eclean {
        let known: HashSet<String> = if eclean {
            Tree::open(&common.root)?
                .ebuilds()
                .iter()
                .map(|e| e.cpv())
                .collect()
        } else {
            installed.iter().map(Pkg::cpv).collect()
        };
        bins.retain(|b| !known.contains(&b.cpv()));
    }
    let mut total = 0;
    for b in &bins {
        total += b.bytes;
        let removed = (clean || eclean) && !pretend && remove(&dir, b)?;
        let text = if json_out {
            let mut f = vec![
                ("cpv", json::string(&b.cpv())),
                ("slot", json::string(&b.slot)),
                ("path", json::opt(b.path.as_deref().and_then(Path::to_str))),
                ("bytes", b.bytes.to_string()),
            ];
            if clean || eclean {
                f.push(("removed", removed.to_string()));
            }
            json::object(&f)
        } else if clean || eclean {
            let (n, unit) = human(b.bytes);
            format!(" [ {n:>3} {unit} ] {}", b.cpv())
        } else {
            b.cpv()
        };
        writeln!(out, "{text}").map_err(io)?;
    }
    if (clean || eclean) && !json_out {
        let (n, unit) = human(total);
        let would = if pretend { "that would be " } else { "" };
        writeln!(
            out,
            " * Total space {would}freed in packages directory: {n} {unit}"
        )
        .map_err(io)?;
    }
    Ok(!bins.is_empty() || clean || eclean)
}

/// Deletes the one file `b` was found as, when it is a plain file below
/// `dir`. The `Packages` index and everything else stay as they are.
fn remove(dir: &Path, b: &Bin) -> Result<bool, String> {
    let Some(path) = &b.path else {
        return Ok(false);
    };
    let inside = path.strip_prefix(dir).is_ok_and(|rel| {
        rel.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
    });
    if !inside {
        return Err(format!(
            "{}: outside the packages directory, not removed",
            path.display()
        ));
    }
    match std::fs::symlink_metadata(path) {
        Ok(m) if m.is_file() || m.file_type().is_symlink() => std::fs::remove_file(path)
            .map(|()| true)
            .map_err(|e| format!("{}: {e}", path.display())),
        _ => Ok(false),
    }
}

/// A binary package as the installed-package matcher wants it.
fn as_pkg(b: &Bin) -> Pkg {
    let (pn, pv) = split_pnv(&b.pf)
        .map(|(n, v, r)| {
            (
                n.to_string(),
                r.map_or(v.to_string(), |r| format!("{v}-{r}")),
            )
        })
        .unwrap_or((b.pf.clone(), String::new()));
    Pkg {
        key: EntryKey::new(&b.category, &b.pf),
        pn,
        pv,
        slot: b.slot.clone(),
    }
}

/// A size in KiB, or MiB when over about a thousand KiB rounded to the nearest unit.
fn human(bytes: u64) -> (u64, &'static str) {
    if bytes / 1024 > 1000 {
        ((bytes + 524_288) / 1_048_576, "MiB")
    } else {
        ((bytes + 512) / 1024, "KiB")
    }
}

#[cfg(test)]
mod tests {
    use super::human;

    #[test]
    fn sizes_pick_a_unit_and_round() {
        assert_eq!(human(1536), (2, "KiB"));
        assert_eq!(human(3 * 1_048_576), (3, "MiB"));
    }
}
