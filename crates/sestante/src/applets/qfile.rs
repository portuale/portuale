//! `qfile`: which installed package owns a file.

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use portage_vdb::contents::{self, ContentsLine};

use super::args::{self, Parsed};
use super::atom_split::Split;
use super::format::expand;
use super::pkgmatch::Pkg;
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str =
    "usage: qfile [-S] [-d] [-v] [-q] [-F FORMAT] <filename>...  : list all pkgs owning files";
const KNOWN: &[&str] = &[
    "F",
    "format",
    "S",
    "slots",
    "R",
    "root-prefix",
    "d",
    "dir",
    "P",
    "skip-plibreg",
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
const LATER: &[&str] = &["o", "orphans", "x", "exclude"];

/// Runs `qfile`; 0 when some argument has an owner, 1 when none has.
pub fn run(common: &Common, argv: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let p = match args::parse(argv, &["F", "format", "x", "exclude"]) {
        Ok(p) => p,
        Err(e) => return fail(err, &e),
    };
    if p.has(&["h", "help"]) {
        let _ = writeln!(out, "{USAGE}");
        return 0;
    }
    if let Some(bad) = p.unknown(KNOWN) {
        let name = bad.trim_start_matches('-');
        let why = if LATER.contains(&name) {
            "is not implemented yet"
        } else {
            "is not an option of qfile"
        };
        return fail(err, &format!("{bad} {why}"));
    }
    if p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return 1;
    }
    let db = match ReadDb::open(common) {
        Ok(d) => d,
        Err(e) => return fail(err, &e),
    };
    match find(&db, &p, &common.root, common.output, out) {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(e) => fail(err, &e),
    }
}

fn fail(err: &mut dyn Write, msg: &str) -> u8 {
    let _ = writeln!(err, "qfile: {msg}");
    crate::EXIT_ERROR
}

/// A file of a package: its kind and, for a symlink, the target.
struct Hit {
    pkg: Pkg,
    path: String,
    kind: &'static str,
    target: Option<String>,
}

fn find(
    db: &ReadDb,
    p: &Parsed,
    root: &Path,
    output: Output,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let with_dirs = p.has(&["d", "dir"]);
    let all = if p.pos.iter().any(|a| !a.contains('/')) {
        Some(Pkg::all(db)?)
    } else {
        None
    };
    let mut found = false;
    for arg in &p.pos {
        let hits = if arg.contains('/') {
            by_path(db, &normalise(arg), root)?
        } else {
            by_name(db, all.as_deref().unwrap_or(&[]), arg, with_dirs)?
        };
        for h in hits {
            found = true;
            write_hit(db, &h, p, output, out)?;
        }
    }
    Ok(found)
}

/// The absolute path `arg` names, resolved against the current directory,
/// with `.` and `..` folded. Symlinks are not followed: `CONTENTS` records
/// the path the package installed.
fn normalise(arg: &str) -> String {
    let abs = if arg.starts_with('/') {
        PathBuf::from(arg)
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(arg)
    };
    let mut parts: Vec<String> = Vec::new();
    for c in abs.components() {
        match c {
            Component::Normal(n) => parts.push(n.to_string_lossy().into_owned()),
            Component::ParentDir => {
                parts.pop();
            }
            _ => {}
        }
    }
    format!("/{}", parts.join("/"))
}

/// `path` and, when its directory is reached through a symlink, the same
/// file under the directory's real path (`/usr/lib64/x` for `/usr/lib/x`).
fn spellings(path: &str, root: &Path) -> Vec<String> {
    let mut v = vec![path.to_string()];
    let p = Path::new(path);
    let (Some(parent), Some(base)) = (p.parent(), p.file_name()) else {
        return v;
    };
    let real_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let on_disk = root.join(parent.strip_prefix("/").unwrap_or(parent));
    if let Ok(real) = std::fs::canonicalize(on_disk)
        && let Ok(under) = real.strip_prefix(&real_root)
    {
        let alt = Path::new("/")
            .join(under)
            .join(base)
            .to_string_lossy()
            .into_owned();
        if alt != path {
            v.push(alt);
        }
    }
    v
}

fn by_path(db: &ReadDb, path: &str, root: &Path) -> Result<Vec<Hit>, String> {
    let mut hits = Vec::new();
    let spelled = spellings(path, root);
    let wanted: Vec<&[u8]> = spelled.iter().map(|s| s.as_bytes()).collect();
    let mut seen = std::collections::HashSet::new();
    for (found, key) in db.owners(&wanted)? {
        if !seen.insert((found.clone(), key.clone())) {
            continue;
        }
        let path = String::from_utf8_lossy(&found).into_owned();
        let path = path.as_str();
        let Some(pkg) = Pkg::load(db, key)? else {
            continue;
        };
        let text = db.contents(&pkg.key)?;
        let line = text
            .lines()
            .filter_map(contents::parse_line)
            .find(|l| l.path().trim_end_matches('/') == path.trim_end_matches('/'));
        let (kind, target) = describe(line);
        hits.push(Hit {
            pkg,
            path: path.to_string(),
            kind,
            target,
        });
    }
    Ok(hits)
}

fn by_name(db: &ReadDb, pkgs: &[Pkg], name: &str, with_dirs: bool) -> Result<Vec<Hit>, String> {
    let mut hits = Vec::new();
    for pkg in pkgs {
        let text = db.contents(&pkg.key)?;
        for line in text.lines().filter_map(contents::parse_line) {
            let is_dir = matches!(line, ContentsLine::Dir { .. });
            let base = Path::new(line.path()).file_name().and_then(|n| n.to_str());
            if base == Some(name) && (with_dirs || !is_dir) {
                let (kind, target) = describe(Some(line));
                hits.push(Hit {
                    pkg: Pkg::load(db, pkg.key.clone())?.ok_or("package vanished")?,
                    path: line.path().to_string(),
                    kind,
                    target,
                });
            }
        }
    }
    Ok(hits)
}

fn describe(line: Option<ContentsLine<'_>>) -> (&'static str, Option<String>) {
    match line {
        Some(l @ ContentsLine::Sym { target, .. }) => (l.kind(), Some(target.to_string())),
        Some(l) => (l.kind(), None),
        None => ("obj", None),
    }
}

fn write_hit(
    db: &ReadDb,
    h: &Hit,
    p: &Parsed,
    output: Output,
    out: &mut dyn Write,
) -> Result<(), String> {
    let verbose = p.has(&["v", "verbose"]);
    let slot = h.pkg.slot_only();
    let line = if output == Output::Json {
        json::object(&[
            ("cpv", json::string(&h.pkg.cpv())),
            ("slot", json::string(&h.pkg.slot)),
            ("type", json::string(h.kind)),
            ("path", json::string(&h.path)),
            ("target", json::opt(h.target.as_deref())),
        ])
    } else {
        let mut name = if let Some(f) = p.value(&["F", "format"]) {
            let repo = db.field(&h.pkg.key, "repository")?;
            let atom = format!(
                "{}:{slot}{}",
                h.pkg.cpv(),
                if repo.is_empty() {
                    String::new()
                } else {
                    format!("::{repo}")
                }
            );
            expand(f, &Split::parse(&atom)?)?
        } else {
            let mut n = h.pkg.name(verbose);
            if p.has(&["S", "slots"]) {
                n.push(':');
                n.push_str(slot);
            }
            n
        };
        if !p.has(&["q", "quiet"]) {
            name.push_str(": ");
            name.push_str(&h.path);
            if let (true, Some(t)) = (verbose, &h.target) {
                name.push_str(" -> ");
                name.push_str(t);
            }
        }
        name
    };
    writeln!(out, "{line}").map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_folded_without_following_symlinks() {
        assert_eq!(normalise("/usr/./lib/../bin/sed"), "/usr/bin/sed");
        assert_eq!(normalise("/bin//sed"), "/bin/sed");
        assert_eq!(normalise("/.."), "/");
    }
}
