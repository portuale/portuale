//! `catalyst -s TREEISH`: make a SquashFS snapshot of the ebuild repository,
//! as catalyst 4.2.0's `snapshot` target does. It runs `git` and `tar2sqfs`
//! and writes only below `storedir` (the bare clone in `repos_storedir`, the
//! snapshot in `snapshots/`). Needs no root and no chroot. The treeish
//! `stable` clones or fetches from the network.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::catalyst_conf::Conf;
use super::gemato::sig::Env;

/// Where catalyst clones the repository from.
pub const DEFAULT_REPO_URI: &str = "https://anongit.gentoo.org/git/repo/sync/gentoo.git";

fn git(gitdir: &Path, args: &[&str], home: Option<&Path>) -> Result<String, String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(gitdir).args(args);
    if let Some(h) = home {
        c.env("GNUPGHOME", h);
    }
    let o = c.output().map_err(|e| format!("cannot run git: {e}"))?;
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    } else {
        Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&o.stderr).trim()
        ))
    }
}

/// Clones the repository bare (depth 1, branch `stable`) or fetches into
/// it, checks the signature of the new head when `repo_openpgp_key_path` is
/// set, and returns the commit `stable` names.
fn update_repo(
    gitdir: &Path,
    uri: &str,
    keyring: Option<&Path>,
    say: &mut dyn FnMut(&str),
) -> Result<String, String> {
    let ok = |c: &mut Command| -> Result<(), String> {
        let o = c.output().map_err(|e| format!("cannot run git: {e}"))?;
        if o.status.success() {
            Ok(())
        } else {
            Err(format!(
                "git failed: {}",
                String::from_utf8_lossy(&o.stderr).trim()
            ))
        }
    };
    if gitdir.is_dir() {
        say("fetching into the existing clone");
        git(gitdir, &["fetch", "--quiet", "--depth=1"], None)?;
        git(gitdir, &["update-ref", "HEAD", "FETCH_HEAD"], None)?;
        git(gitdir, &["gc", "--quiet"], None)?;
    } else {
        say(&format!("cloning {uri}"));
        let mut c = Command::new("git");
        c.args(["clone", "--quiet", "--depth=1", "--bare"]);
        for cfg in [
            "gc.reflogExpire=0",
            "gc.reflogExpireUnreachable=0",
            "gc.rerereresolved=0",
            "gc.rerereunresolved=0",
            "gc.pruneExpire=now",
        ] {
            c.args(["-c", cfg]);
        }
        c.arg("--branch=stable").arg(uri).arg(gitdir);
        ok(&mut c)?;
    }
    if let Some(key) = keyring {
        let env = Env::new(Some(key))?;
        git(gitdir, &["verify-commit", "HEAD"], env.home())
            .map_err(|e| format!("the signature of the new head did not verify: {e}"))?;
        say("the signature of the new head verified");
    }
    git(gitdir, &["rev-parse", "stable"], None)
}

/// A name that is safe to put in a file name.
fn plain(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && !s.contains(['/', '\0']) && s != "." && s != ".."
}

/// Makes the snapshot; returns the file written.
///
/// # Errors
/// An unsafe name, a missing tool, a failed `git` or `tar2sqfs`, or an I/O error.
pub fn make(
    cfg: &Conf,
    root: &Path,
    treeish: &str,
    repo_uri: &str,
    say: &mut dyn FnMut(&str),
) -> Result<PathBuf, String> {
    let under = |p: &str| root.join(p.trim_start_matches('/'));
    let repo_name = cfg.get("repo_name").unwrap_or("gentoo");
    if !plain(treeish) || !plain(repo_name) {
        return Err(format!(
            "{treeish:?} or {repo_name:?} cannot be used in a file name"
        ));
    }
    for tool in ["git", "tar2sqfs"] {
        if Command::new(tool)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_err()
        {
            return Err(format!("{tool} was not found: install it first"));
        }
    }
    let snap_dir = under(&format!(
        "{}/snapshots",
        cfg.get("storedir").unwrap_or_default()
    ));
    let gitdir = under(&format!(
        "{}/{repo_name}.git",
        cfg.get("repos_storedir").unwrap_or_default()
    ));
    let key = cfg.get("repo_openpgp_key_path").filter(|k| !k.is_empty());
    let keyring = match key {
        Some(k) => {
            let p = under(k);
            if !p.is_file() {
                return Err(format!(
                    "the OpenPGP keyring {} does not exist (set repo_openpgp_key_path to \"\" to skip the check)",
                    p.display()
                ));
            }
            Some(p)
        }
        None => None,
    };
    fs::create_dir_all(&snap_dir).map_err(|e| format!("{}: {e}", snap_dir.display()))?;
    if let Some(parent) = gitdir.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let treeish = if treeish == "stable" {
        update_repo(&gitdir, repo_uri, keyring.as_deref(), say)?
    } else {
        treeish.to_string()
    };
    let file = snap_dir.join(format!("{repo_name}-{treeish}.sqfs"));
    let lock = File::create(file.with_extension("lock")).map_err(|e| e.to_string())?;
    lock.lock()
        .map_err(|e| format!("cannot lock {}: {e}", file.display()))?;
    let partial = file.with_extension("sqfs.partial");
    say(&format!(
        "git archive {treeish} | tar2sqfs {}",
        file.display()
    ));
    let mut archive = Command::new("git")
        .arg("-C")
        .arg(&gitdir)
        .args(["archive", "--format=tar", &treeish])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run git: {e}"))?;
    let pack = Command::new("tar2sqfs")
        .arg(&partial)
        .args(["-q", "-f", "-j1", "-c", "gzip"])
        .stdin(Stdio::from(archive.stdout.take().ok_or("no pipe")?))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("cannot run tar2sqfs: {e}"))?;
    let git_out = archive.wait_with_output().map_err(|e| e.to_string())?;
    if !git_out.status.success() || !pack.status.success() {
        let _ = fs::remove_file(&partial);
        let mut why = String::from_utf8_lossy(&git_out.stderr).trim().to_string();
        why.push_str(String::from_utf8_lossy(&pack.stderr).trim());
        return Err(format!("failed to create the snapshot: {why}"));
    }
    fs::rename(&partial, &file).map_err(|e| format!("{}: {e}", file.display()))?;
    let _ = std::io::stdout().flush();
    Ok(file)
}
