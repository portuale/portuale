//! `qpkg`: the binary packages in `$PKGDIR`, which of them nothing needs, and
//! building one from the installed files.
//!
//! Listing and deleting (`-c`, `-E`; `-p` only shows) plus the build half
//! (`qpkg ATOM`, or `world` for every installed package), which runs the same
//! Portage-`quickpkg` build portuale uses.

use std::collections::HashSet;
use std::ffi::CString;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use md5::{Digest, Md5};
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

/// What `build` needs from the front end that resolved the command line.
/// `qpkg` fills it from `-P`/`-p`; `quickpkg` from Portage's own options.
pub(crate) struct BuildOpts {
    pub pkgdir: PathBuf,
    pub include_config: bool,
    pub include_unmodified_config: bool,
    /// `--umask` (Portage's `quickpkg` defaults to `0077`); `None` leaves the
    /// process umask alone, as portage-utils' `qpkg` does.
    pub umask: Option<u32>,
    pub pretend: bool,
}

/// Runs `qpkg`; 0 on success, 1 when nothing matched, 2 on a usage error.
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
    let building = !clean && !eclean && !list;
    if building && p.pos.is_empty() {
        let _ = writeln!(err, "{USAGE}");
        return crate::EXIT_ERROR;
    }
    if building {
        let pkgdir = match binpkgs::pkgdir(common, p.value(&["P", "pkgdir"])) {
            Ok(dir) => dir,
            Err(e) => return fail(err, &e),
        };
        let o = BuildOpts {
            pkgdir,
            include_config: false,
            include_unmodified_config: false,
            umask: None,
            pretend,
        };
        return build(common, &p.pos, &o, out, err);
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
    let dir = binpkgs::pkgdir(common, p.value(&["P", "pkgdir"]))?;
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

/// Builds one binary package per selected installed package through
/// portuale's `dblink.quickpkg` entry point. Returns 0 when everything the
/// command line selected was built, 1 when an atom matched nothing or a
/// package failed, and 2 when the database or `$PKGDIR` cannot be used.
pub(crate) fn build(
    common: &Common,
    atoms: &[String],
    o: &BuildOpts,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let db = match ReadDb::open(common) {
        Ok(db) => db,
        Err(e) => {
            let _ = writeln!(err, "{e}");
            return crate::EXIT_ERROR;
        }
    };
    let installed = match Pkg::all(&db) {
        Ok(v) => v,
        Err(e) => {
            let _ = writeln!(err, "{e}");
            return crate::EXIT_ERROR;
        }
    };
    let (picked, unmatched) = select(&installed, atoms);
    for arg in &unmatched {
        let _ = writeln!(err, "no match for '{arg}'");
    }
    if picked.is_empty() {
        return 1;
    }
    if o.pretend {
        for pkg in &picked {
            let _ = writeln!(out, " - {}:", pkg.cpv());
        }
        let _ = writeln!(out, " * Packages can be found in {}", o.pkgdir.display());
        return 0;
    }
    if let Err(e) = writable_pkgdir(&o.pkgdir) {
        let _ = writeln!(err, "{e}");
        return crate::EXIT_ERROR;
    }

    let cfg = super::useflags::profile_config(&common.root);
    let features = cfg.resolved_incremental("FEATURES").map(|v| v.join(" "));
    let mut options = portuale::package_options_from_env(
        portuale::ShellBackend::default(),
        false,
        features.as_deref(),
        Some(&cfg),
    );
    options.pkgdir = o.pkgdir.clone();
    options.config_root = common.root.clone();
    let protect = cfg
        .resolved_incremental("CONFIG_PROTECT")
        .unwrap_or_default()
        .join(" ");
    let mask = cfg
        .resolved_incremental("CONFIG_PROTECT_MASK")
        .unwrap_or_default()
        .join(" ");
    let portage_tmpdir = tmpdir_under_root(&common.root, &cfg);
    let scratch = portage_tmpdir.join("portage").join("quickpkg-src");
    if let Err(e) = std::fs::create_dir_all(&scratch) {
        let _ = writeln!(err, "{}: {e}", scratch.display());
        return crate::EXIT_ERROR;
    }

    let _umask = o.umask.map(Umask::set);
    let mut made = 0;
    let mut failed = false;
    for pkg in &picked {
        let (protect, mask) = if o.include_config {
            (String::new(), String::new())
        } else if o.include_unmodified_config {
            match unmodified_protected(&db, &pkg.key, &common.root, &protect, &mask) {
                Ok(keep) => (protect.clone(), format!("{mask} {}", keep.join(" "))),
                Err(e) => {
                    failed = true;
                    let _ = writeln!(err, "{}: {e}", pkg.cpv());
                    continue;
                }
            }
        } else {
            (protect.clone(), mask.clone())
        };
        let args = portuale::QuickpkgFromVdbArgs {
            root: &common.root,
            category: &pkg.key.category,
            package: &pkg.pn,
            pf: &pkg.key.pf,
            scratch_ebuild_dir: &scratch,
            portage_tmpdir: &portage_tmpdir,
            options: &options,
            config_protect: &protect,
            config_protect_mask: &mask,
        };
        match portuale::quickpkg_from_vdb(args) {
            Ok(Some(path)) => {
                made += 1;
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let _ = writeln!(out, " - {}: {} KiB", pkg.cpv(), size / 1024);
            }
            // An archive already there: the build leaves it alone (the
            // conservative overwrite cut in `quickpkg_from_vdb`).
            Ok(None) => made += 1,
            Err(e) => {
                failed = true;
                let _ = writeln!(err, "{}: {e}", pkg.cpv());
            }
        }
    }
    if made > 0 {
        let _ = writeln!(out, " * Packages can be found in {}", o.pkgdir.display());
    }
    if failed || !unmatched.is_empty() || made == 0 {
        1
    } else {
        0
    }
}

/// The installed packages `atoms` select, in atom order; `world` selects all
/// and ignores the rest (portage-utils 0.97.1 `qpkg.c:416-421`). The second
/// half is the atoms that matched nothing.
fn select<'a>(installed: &'a [Pkg], atoms: &'a [String]) -> (Vec<&'a Pkg>, Vec<&'a String>) {
    if atoms.iter().any(|a| a == "world") {
        return (installed.iter().collect(), Vec::new());
    }
    let mut picked = Vec::new();
    let mut unmatched = Vec::new();
    for atom in atoms {
        let mut any = false;
        for pkg in installed {
            if matches(atom, pkg, false) {
                picked.push(pkg);
                any = true;
            }
        }
        if !any {
            unmatched.push(atom);
        }
    }
    (picked, unmatched)
}

/// `PORTAGE_TMPDIR` from the resolved config (else the calling env), placed
/// under `root` so a `--root` run keeps every build directory inside it.
fn tmpdir_under_root(root: &Path, cfg: &portage_profile::Config) -> PathBuf {
    let configured = portage_repo::portage_tmpdir_from_env_or_config(cfg);
    match configured.strip_prefix("/") {
        Ok(rel) => root.join(rel),
        Err(_) => root.join(&configured),
    }
}

/// Creates `dir` when missing and refuses one this process cannot write,
/// before any package is built. The message is portage-utils 0.97.1's
/// `errp("%s", qpkg_bindir)` (`qpkg.c:338-343`): `<dir>: <strerror>`.
fn writable_pkgdir(dir: &Path) -> Result<(), String> {
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Err(format!("{}: {e}", dir.display()));
    }
    let c = CString::new(dir.as_os_str().as_bytes())
        .map_err(|_| format!("{}: path holds a NUL byte", dir.display()))?;
    // SAFETY: `c` is a valid NUL-terminated path.
    if unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0 {
        return Ok(());
    }
    let errno = std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EACCES);
    // SAFETY: `strerror` returns a valid string for a known errno.
    let text = unsafe { std::ffi::CStr::from_ptr(libc::strerror(errno)) }.to_string_lossy();
    Err(format!("{}: {text}", dir.display()))
}

/// The `CONTENTS` entries that keep their protected status under
/// `--include-unmodified-config`: a protected `obj` whose recorded md5 still
/// matches its file is added to the mask (so the protect prefix no longer
/// matches it); everything else protected stays excluded. Portage:
/// `dbapi/vartree.py:2296-2312`.
fn unmodified_protected(
    db: &ReadDb,
    key: &EntryKey,
    root: &Path,
    protect: &str,
    mask: &str,
) -> Result<Vec<String>, String> {
    let contents = db.contents(key)?;
    let mut keep = Vec::new();
    for line in contents.lines() {
        let Some(portage_vdb::ContentsLine::Obj { path, md5, .. }) = portage_vdb::parse_line(line)
        else {
            continue;
        };
        let abs = root.join(path.trim_start_matches('/'));
        if !is_protected(root, protect, mask, &abs) {
            continue;
        }
        if let Ok(bytes) = std::fs::read(&abs)
            && md5_hex(&bytes) == md5
        {
            keep.push(path.to_string());
        }
    }
    Ok(keep)
}

fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Portage's `ConfigProtect.isprotected` for one path: the longest matching
/// protect prefix wins, a directory entry matches below it and a file entry
/// matches exactly. This copy only chooses the
/// `--include-unmodified-config` mask; the exclusion itself stays in
/// portuale's own `is_protected`.
fn is_protected(root: &Path, protect: &str, mask: &str, dest: &Path) -> bool {
    fn longest(root: &Path, list: &str, dest: &Path) -> usize {
        let dest = dest.to_string_lossy();
        let mut best = 0;
        for entry in list.split_whitespace() {
            let path = root.join(entry.trim_start_matches('/'));
            let text = path.to_string_lossy().trim_end_matches('/').to_string();
            let hit = if path.is_dir() {
                dest == text.as_str() || dest.starts_with(&format!("{text}/"))
            } else {
                dest == text.as_str()
            };
            if hit {
                best = best.max(text.len());
            }
        }
        best
    }
    let protected = longest(root, protect, dest);
    protected > 0 && protected > longest(root, mask, dest)
}

/// Sets the process umask for the build and restores it on drop, like
/// Portage's `bin/quickpkg` around `quickpkg_main`.
struct Umask(libc::mode_t);

impl Umask {
    fn set(mask: u32) -> Umask {
        // SAFETY: `umask` is process-wide and lock-free; the guard restores it.
        Umask(unsafe { libc::umask(mask as libc::mode_t) })
    }
}

impl Drop for Umask {
    fn drop(&mut self) {
        // SAFETY: restoring the value `set` returned.
        unsafe {
            libc::umask(self.0);
        }
    }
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
