//! Metadata for ebuilds that have no cache entry: the `portuale` binary
//! sources them into a scratch copy of the repository, never into the real one.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::tree::Ebuild;

/// Fills the entries of `metas` (one per ebuild) that are empty or stale by
/// sourcing the ebuilds.
///
/// A cache entry is stale when its `_md5_` no longer matches the ebuild; entries without `_md5_` are trusted. Prints a warning on stderr
/// and keeps what was there when no `portuale` is found or an ebuild fails.
pub fn fill(
    root: &Path,
    repos: &[portage_repo::RepoConfig],
    ebuilds: &[Ebuild],
    metas: &mut [HashMap<String, String>],
    warn: &mut dyn Write,
) {
    let todo: Vec<usize> = (0..metas.len())
        .filter(|&i| metas[i].is_empty() || stale(&ebuilds[i], &metas[i]))
        .collect();
    if todo.is_empty() {
        return;
    }
    let Some(exe) = portuale() else {
        let _ = writeln!(
            warn,
            "eix-update: warning: no portuale binary found; {} ebuilds without a usable cache entry keep what the cache says",
            todo.len()
        );
        return;
    };
    static RUNS: AtomicU32 = AtomicU32::new(0);
    let n = RUNS.fetch_add(1, Ordering::Relaxed);
    let scratch = std::env::temp_dir().join(format!("sestante-eix-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&scratch);
    let wanted: Vec<&Ebuild> = todo.iter().map(|&i| &ebuilds[i]).collect();
    if let Err(e) = regen(&exe, root, repos, &wanted, &scratch) {
        let _ = writeln!(warn, "eix-update: warning: sourcing ebuilds failed: {e}");
    }
    let mut failed = 0;
    for &i in &todo {
        let e = &ebuilds[i];
        let at = Ebuild {
            location: scratch.join("repos").join(&e.repo),
            ..e.clone()
        };
        let fresh = at.metadata();
        if fresh.is_empty() {
            failed += 1;
        } else {
            metas[i] = fresh;
        }
    }
    if failed > 0 {
        let _ = writeln!(
            warn,
            "eix-update: warning: {failed} ebuilds could not be sourced; listed with what the cache says, if anything"
        );
    }
    let _ = fs::remove_dir_all(&scratch);
}

/// True when the entry carries an `_md5_` that no longer matches the ebuild
/// file, the check eix makes.
fn stale(e: &Ebuild, meta: &HashMap<String, String>) -> bool {
    use md5::{Digest, Md5};
    let Some(want) = meta.get("_md5_") else {
        return false;
    };
    let Ok(text) = fs::read(e.path()) else {
        return false;
    };
    let have: String = Md5::digest(&text)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    &have != want
}

/// Where the `portuale` binary is: `$PORTUALE`, beside this executable, or in `PATH`.
fn portuale() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("PORTUALE") {
        return Some(PathBuf::from(p));
    }
    let beside = std::env::current_exe()
        .ok()?
        .ancestors()
        .skip(1)
        .take(2)
        .map(|d| d.join("portuale"))
        .find(|p| p.is_file());
    beside.or_else(|| {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|d| d.join("portuale"))
            .find(|p| p.is_file())
    })
}

/// Builds the scratch tree and runs `portuale emerge --regen` on it.
///
/// Each repository is a skeleton: links to `eclass` and the entries of `profiles`, a copy of
/// `layout.conf`, and a copy of each ebuild that misses an entry. The cache is
/// written into the skeleton only.
fn regen(
    exe: &Path,
    root: &Path,
    repos: &[portage_repo::RepoConfig],
    wanted: &[&Ebuild],
    scratch: &Path,
) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let cfg = scratch.join("cfg/etc/portage");
    fs::create_dir_all(cfg.join("repos.conf")).map_err(io)?;
    // The user's profile and make.conf stay in force; only repos.conf is ours.
    for f in fs::read_dir(root.join("etc/portage"))
        .into_iter()
        .flatten()
        .flatten()
    {
        if f.file_name() != "repos.conf" {
            symlink(f.path(), cfg.join(f.file_name())).map_err(io)?;
        }
    }
    let mut conf = String::new();
    if let Some(main) = repos.iter().find(|r| r.is_main) {
        conf.push_str(&format!("[DEFAULT]\nmain-repo = {}\n", main.name));
    }
    for r in repos {
        let at = scratch.join("repos").join(&r.name);
        fs::create_dir_all(at.join("metadata")).map_err(io)?;
        if r.location.join("eclass").exists() {
            symlink(r.location.join("eclass"), at.join("eclass")).map_err(io)?;
        }
        // `profiles` is a directory of links, so `categories` can name the
        // categories of the ebuilds to source even when the repository lists none.
        let profiles = at.join("profiles");
        fs::create_dir_all(&profiles).map_err(io)?;
        let mut categories = String::new();
        for f in fs::read_dir(r.location.join("profiles"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if f.file_name() == "categories" {
                categories = fs::read_to_string(f.path()).unwrap_or_default();
            } else {
                symlink(f.path(), profiles.join(f.file_name())).map_err(io)?;
            }
        }
        for e in wanted.iter().filter(|e| e.repo == r.name) {
            categories.push_str(&format!("\n{}", e.category));
        }
        fs::write(profiles.join("categories"), categories).map_err(io)?;
        let _ = fs::copy(
            r.location.join("metadata/layout.conf"),
            at.join("metadata/layout.conf"),
        );
        conf.push_str(&format!("[{}]\nlocation = {}\n", r.name, at.display()));
    }
    fs::write(cfg.join("repos.conf/sestante.conf"), conf).map_err(io)?;
    for e in wanted {
        // A copy, not a link: the phase resolves links and would find the real repository.
        let dir = scratch
            .join("repos")
            .join(&e.repo)
            .join(&e.category)
            .join(&e.pn);
        fs::create_dir_all(&dir).map_err(io)?;
        let file = e.path();
        fs::copy(&file, dir.join(file.file_name().unwrap_or_default())).map_err(io)?;
    }
    let cfg_root = scratch.join("cfg");
    let out = Command::new(exe)
        .args(["emerge", "--regen"])
        .env("PORTAGE_CONFIGROOT", &cfg_root)
        .env("ROOT", &cfg_root)
        .stdout(Stdio::null())
        .output()
        .map_err(|e| format!("{}: {e}", exe.display()))?;
    if out.status.success() {
        return Ok(());
    }
    // Some ebuilds failing is normal; the caller counts what is still missing.
    let text = String::from_utf8_lossy(&out.stderr);
    let failed: Vec<&str> = text
        .lines()
        .filter_map(|l| l.strip_prefix(" * depend phase failed for "))
        .collect();
    Err(format!("{} --regen: {}", exe.display(), failed.join("; ")))
}
