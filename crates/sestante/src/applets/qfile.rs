//! `qfile`: which installed package owns a file.

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use portage_vdb::contents::{self, ContentsLine};

use super::args::{self, Parsed};
use super::atom_split::Split;
use super::format::expand;
use super::pkgmatch::{self, Pkg};
use crate::common::{Common, Output};
use crate::ctx::ReadDb;
use crate::json;

const USAGE: &str = "usage: qfile [-S] [-d] [-v] [-q] [-F FORMAT] [-o] [-x ATOM] <filename>...  : list all pkgs owning files";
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
    "o",
    "orphans",
    "x",
    "exclude",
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

/// Runs `qfile`; 0 when some argument has an owner, 1 when none has (with
/// `-o` the other way: 1 when some argument has none).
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
        return fail(err, &format!("{bad} is not an option of qfile"));
    }
    // Portage: qfile.c, qfile_main: --exclude is read once, at option time.
    if p.count(&["x", "exclude"]) > 1 {
        return fail(err, "--exclude can only be used once.");
    }
    if let Some(atom) = p.value(&["x", "exclude"])
        && Split::parse(atom).is_err()
    {
        return fail(err, &format!("invalid atom {atom}"));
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

/// Finds the owners of each argument and writes them, or, with `--orphans`,
/// only the arguments nothing owns.
///
/// Returns whether the run succeeded: some argument has an owner, or, with
/// `--orphans`, none is an orphan.
fn find(
    db: &ReadDb,
    p: &Parsed,
    root: &Path,
    output: Output,
    out: &mut dyn Write,
) -> Result<bool, String> {
    let with_dirs = p.has(&["d", "dir"]);
    let orphans = p.has(&["o", "orphans"]);
    let quiet = p.has(&["q", "quiet"]);
    let exclude = p.value(&["x", "exclude"]);
    let all = if p.pos.iter().any(|a| !a.contains('/')) {
        Some(Pkg::all(db)?)
    } else {
        None
    };
    let mut found = false;
    let mut stray = false;
    for arg in &p.pos {
        // "." and ".." name a directory rather than a file of that name.
        // Portage: qfile.c, prepare_qfile_args records no basename for them.
        let is_path = arg.contains('/') || arg == "." || arg == "..";
        let hits = if is_path {
            by_path(db, &normalise(arg, root), root, exclude)?
        } else {
            by_name(db, all.as_deref().unwrap_or(&[]), arg, with_dirs, exclude)?
        };
        if orphans {
            // Portage: qfile.c, qfile_main prints the argument as typed and
            // never a hit when --orphans is on.
            if hits.is_empty() {
                stray = true;
                write_orphan(arg, quiet, output, out)?;
            }
        } else {
            for h in hits {
                found = true;
                write_hit(db, &h, p, output, out)?;
            }
        }
    }
    Ok(if orphans { !stray } else { found })
}

/// Writes one `--orphans` line: the argument as given, or, in JSON, the
/// path and that it has no owner.
fn write_orphan(arg: &str, quiet: bool, output: Output, out: &mut dyn Write) -> Result<(), String> {
    if output == Output::Json {
        let line = json::object(&[("path", json::string(arg)), ("orphan", "true".to_string())]);
        return writeln!(out, "{line}").map_err(|e| e.to_string());
    }
    if !quiet {
        writeln!(out, "{arg}").map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The install-relative path `arg` names, resolved against the current
/// directory inside the installation and folded. Symlinks are not followed:
/// `CONTENTS` records the path the package installed.
///
/// Portage: qfile.c, `prepare_qfile_args` builds `$PWD` + `arg` and drops the
/// `$ROOT` prefix, so a relative argument is never resolved under the real
/// root.
fn normalise(arg: &str, root: &Path) -> String {
    let abs = if arg.starts_with('/') {
        PathBuf::from(arg)
    } else {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"));
        let real_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let inside = cwd.strip_prefix(&real_root).unwrap_or(&cwd);
        inside.join(arg)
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

fn by_path(
    db: &ReadDb,
    path: &str,
    root: &Path,
    exclude: Option<&str>,
) -> Result<Vec<Hit>, String> {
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
        if is_excluded(exclude, &pkg) {
            continue;
        }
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

fn by_name(
    db: &ReadDb,
    pkgs: &[Pkg],
    name: &str,
    with_dirs: bool,
    exclude: Option<&str>,
) -> Result<Vec<Hit>, String> {
    let mut hits = Vec::new();
    for pkg in pkgs {
        if is_excluded(exclude, pkg) {
            continue;
        }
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

/// Whether `--exclude` names `pkg`; a `:slot` narrows the atom to one slot.
fn is_excluded(exclude: Option<&str>, pkg: &Pkg) -> bool {
    exclude.is_some_and(|atom| pkgmatch::matches(atom, pkg, true))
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
        let root = Path::new("/");
        assert_eq!(normalise("/usr/./lib/../bin/sed", root), "/usr/bin/sed");
        assert_eq!(normalise("/bin//sed", root), "/bin/sed");
        assert_eq!(normalise("/..", root), "/");
    }

    #[test]
    fn a_relative_path_is_taken_inside_the_root() {
        // The test process runs outside any scratch root, so the whole
        // current directory is the install-relative one.
        let here = std::env::current_dir().unwrap();
        let want = format!("{}/bin/sed", here.to_string_lossy().trim_end_matches('/'));
        assert_eq!(
            normalise("bin/sed", Path::new("/nonexistent-for-this-test")),
            want
        );
    }
}
