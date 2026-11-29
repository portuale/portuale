//! `equery check`: compare the files of installed packages with the
//! `CONTENTS` list of the database.

use std::fs;
use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use portage_vdb::contents::{ContentsLine, parse_line};

use super::Eq;
use super::query::select;
use crate::applets::args::{self, Parsed};
use crate::applets::pkgmatch::Pkg;
use crate::applets::qcheck::{Digest3, digest};
use crate::common::Output;
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: equery check [-o] [-f] <query>...  : check the files of installed packages against CONTENTS";
const KNOWN: &[&str] = &["f", "full-regex", "o", "only-failures", "h", "help"];

/// Runs `equery check`; 0 when every query named a package (failed files
/// are reported, not signalled), 1 when one did not.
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
        return fail(err, &format!("{bad} is not an option of equery check"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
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
    let _ = writeln!(err, "equery check: {msg}");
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
    let only_failures = p.has(&["o", "only-failures"]);
    let mut all_named = true;
    for (i, arg) in p.pos.iter().enumerate() {
        if i > 0 && !eq.quiet && eq.common.output == Output::Text {
            writeln!(out).map_err(w)?;
        }
        let pkgs = select(db, arg, regex)?;
        if pkgs.is_empty() {
            writeln!(err, "!!! No installed packages matching '{arg}'").map_err(w)?;
            all_named = false;
        }
        for pkg in pkgs {
            let (total, failures) = check_package(db, &eq.common.root, &pkg)?;
            if only_failures && failures.is_empty() {
                continue;
            }
            let cpv = pkg.cpv();
            let passed = total - failures.len();
            if eq.common.output == Output::Json {
                let items: Vec<String> = failures
                    .iter()
                    .map(|(path, why)| {
                        json::object(&[("path", json::string(path)), ("why", json::string(why))])
                    })
                    .collect();
                writeln!(
                    out,
                    "{}",
                    json::object(&[
                        ("cpv", json::string(&cpv)),
                        ("passed", passed.to_string()),
                        ("total", total.to_string()),
                        ("failures", json::array(&items)),
                    ])
                )
                .map_err(w)?;
            } else if eq.quiet {
                writeln!(out, "{cpv}: failed({})", failures.len()).map_err(w)?;
            } else {
                writeln!(out, "* Checking {cpv} ...").map_err(w)?;
                for (path, why) in &failures {
                    writeln!(err, "!!! {path} {why}").map_err(w)?;
                }
                writeln!(out, "   {passed} out of {total} files passed").map_err(w)?;
                writeln!(out).map_err(w)?;
            }
        }
    }
    Ok(all_named)
}

/// The number of entries of `CONTENTS` and the `(path, what is wrong)` of
/// each one that does not match the disk.
fn check_package(
    db: &ReadDb,
    root: &Path,
    pkg: &Pkg,
) -> Result<(usize, Vec<(String, String)>), String> {
    let (mut total, mut bad) = (0, Vec::new());
    for l in db.contents(&pkg.key)?.lines().filter_map(parse_line) {
        total += 1;
        if let Some(why) = problem(&l, root) {
            bad.push((l.path().to_string(), why));
        }
    }
    Ok((total, bad))
}

/// What is wrong with the file `line` describes; the first problem only.
fn problem(line: &ContentsLine, root: &Path) -> Option<String> {
    let path = line.path();
    let real = root.join(path.trim_start_matches('/'));
    let meta = match fs::symlink_metadata(&real) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Some("does not exist".into());
        }
        Err(_) => return Some(format!("Insufficient permissions to read {path}")),
    };
    match line {
        // A directory reached through a symlink (merged `/bin`) is fine.
        ContentsLine::Dir { .. } if !fs::metadata(&real).is_ok_and(|m| m.is_dir()) => {
            Some("exists, but is not a directory".into())
        }
        ContentsLine::Sym { target, .. } => {
            if !meta.file_type().is_symlink() {
                return Some("exists, but is not a symlink".into());
            }
            match fs::read_link(&real) {
                Ok(t) if t.as_os_str() == *target => None,
                Ok(_) => Some(format!("does not point to {target}")),
                Err(_) => Some(format!("Insufficient permissions to read {path}")),
            }
        }
        ContentsLine::Obj { md5, mtime, .. } => {
            match digest(&real, md5.len()) {
                Digest3::Value(d) if !d.eq_ignore_ascii_case(md5) => {
                    let name = if md5.len() == 32 { "MD5sum" } else { "SHA1sum" };
                    return Some(format!("has incorrect {name}"));
                }
                Digest3::Unreadable(_) => {
                    return Some(format!("Insufficient permissions to read {path}"));
                }
                Digest3::Value(_) | Digest3::Unknown => {}
            }
            (meta.mtime() != *mtime)
                .then(|| format!("has wrong mtime (is {}, should be {mtime})", meta.mtime()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_does_not_exist() {
        let l = ContentsLine::Dir {
            path: "/definitely/not/here",
        };
        assert_eq!(
            problem(&l, Path::new("/nonexistent-root")).as_deref(),
            Some("does not exist")
        );
    }
}
