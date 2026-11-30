//! `catalyst --prepare`: the `prepare_sequence` of catalyst 4.2.0 (`unpack`,
//! `config_profile_link`, `setup_confdir`, `process_repos`) up to the point
//! where the first mount would happen. It unpacks the seed into the chroot
//! directory and writes the profile link and the repository configuration
//! there. It mounts nothing, enters no chroot and runs no package manager.
//! Owner decisions 2026-11-30 for S6: builds will run as root in a private
//! mount namespace with portuale as the builder; this is slice S6a.

use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use sha1::{Digest, Sha1};

use super::catalyst_conf::Conf;
use super::catalyst_plan::{cache_paths, chroot_paths, find_seed};
use super::catalyst_spec::Spec;

/// `confdefaults` of catalyst: not settable in `catalyst.conf`.
const PORT_CONF: &str = "/etc/portage";
const REPOS_CONF: &str = "/etc/portage/repos.conf";
const XATTRS: [&str; 3] = [
    "--xattrs",
    "--xattrs-include=security.capability",
    "--xattrs-include=user.pax.flags",
];

/// What the caller decided.
pub struct Opts<'a> {
    pub cfg: &'a Conf,
    pub spec: &'a Spec,
    pub root: &'a Path,
    /// Run although the process is not root (owners and xattrs are lost).
    pub no_root_check: bool,
    /// `--versioned-cachedir`: the caches carry the version stamp.
    pub versioned_cachedir: bool,
}

fn under(root: &Path, p: &str) -> PathBuf {
    root.join(p.trim_start_matches('/'))
}

/// A path without `.` and `..` parts, `to` as seen from the directory `from`.
fn relative(to: &Path, from: &Path) -> PathBuf {
    let t: Vec<Component> = to.components().collect();
    let f: Vec<Component> = from.components().collect();
    let common = t.iter().zip(&f).take_while(|(a, b)| a == b).count();
    let mut out = PathBuf::new();
    for _ in common..f.len() {
        out.push("..");
    }
    for c in &t[common..] {
        out.push(c.as_os_str());
    }
    out
}

/// Whether a mount point lies at or below `dir` (`/proc/self/mountinfo`).
fn mounted_below(dir: &Path) -> bool {
    let Ok(text) = fs::read_to_string("/proc/self/mountinfo") else {
        return true; // cannot tell: do not delete
    };
    let Ok(dir) = dir.canonicalize() else {
        return false;
    };
    text.lines()
        .filter_map(|l| l.split(' ').nth(4))
        .any(|m| Path::new(&m.replace("\\040", " ")).starts_with(&dir))
}

/// catalyst's `generate_hash(path, "sha1")`: a header line, then the digest.
fn seed_hash(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha1::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    Ok(format!(
        "# SHA1 HASH\n{hex}  {}\n",
        name.unwrap_or_default()
    ))
}

fn run_tool(cmd: &mut Command, what: &str) -> Result<(), String> {
    let o = cmd
        .output()
        .map_err(|e| format!("cannot run {what}: {e}"))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!(
            "{what} failed: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        ))
    }
}

/// The repository name of a directory or SquashFS file (`profiles/repo_name`).
fn repo_name(path: &Path) -> Result<String, String> {
    let text = if path.is_dir() {
        fs::read_to_string(path.join("profiles/repo_name"))
            .map_err(|e| format!("{}: {e}", path.display()))?
    } else {
        let sq = Command::new("sqfs2tar")
            .args(["-k", "-d", "profiles"])
            .arg(path)
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("cannot run sqfs2tar: {e}"))?;
        let mut tar = Command::new("tar")
            .args(["-xO", "profiles/repo_name"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("cannot run tar: {e}"))?;
        std::io::Write::write_all(&mut tar.stdin.take().ok_or("no pipe")?, &sq.stdout)
            .map_err(|e| e.to_string())?;
        String::from_utf8_lossy(&tar.wait_with_output().map_err(|e| e.to_string())?.stdout)
            .into_owned()
    };
    let name = text.lines().next().unwrap_or("").trim().to_string();
    if name.is_empty() {
        Err(format!("no repository name in {}", path.display()))
    } else {
        Ok(name)
    }
}

/// `(name, source)` of the repositories of a build, the snapshot first: its SquashFS
/// file and the directories of `repos`, as host paths without `--root`.
///
/// # Errors
/// A missing key, or a repository with no name.
pub fn repo_list(cfg: &Conf, spec: &Spec, root: &Path) -> Result<Vec<(String, String)>, String> {
    let store = cfg.get("storedir").unwrap_or_default();
    let repo = cfg.get("repo_name").unwrap_or("gentoo");
    let treeish = spec
        .text("snapshot_treeish")
        .ok_or("snapshot_treeish is needed")?;
    let snapshot = format!("{store}/snapshots/{repo}-{treeish}.sqfs");
    let mut out = vec![(repo_name(&under(root, &snapshot))?, snapshot)];
    for r in spec
        .entry("repos")
        .map(|e| e.tokens.clone())
        .unwrap_or_default()
    {
        out.push((repo_name(&under(root, &r))?, r));
    }
    Ok(out)
}

/// Runs the four steps; `say` gets `(step, message)`.
///
/// # Errors
/// A precondition (root, tools, seed, snapshot, mounts under the chroot) or a
/// failed step.
pub fn prepare(o: &Opts, say: &mut dyn FnMut(&str, String)) -> Result<(), String> {
    let (cfg, spec) = (o.cfg, o.spec);
    if !o.no_root_check && fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(1) != 0 {
        return Err(
            "preparing a stage needs root, so that the seed keeps its owners; \
             --no-root-check allows a trial run whose result is not a usable stage"
                .into(),
        );
    }
    if spec.text("target").as_deref() == Some("snapshot") {
        return Err("the snapshot target has nothing to prepare; use -s TREEISH".into());
    }
    let opt = |n: &str| cfg.has_option(n);
    if opt("seedcache") {
        return Err("the seedcache option is not done in --prepare".into());
    }
    let store = cfg.get("storedir").unwrap_or_default();
    let (chroot_s, resume_s, lock_s) = chroot_paths(spec, cfg)?;
    let (chroot, resume_dir, lock) = (
        under(o.root, &chroot_s),
        under(o.root, &resume_s),
        under(o.root, &lock_s),
    );
    let tmp_root = under(o.root, &format!("{store}/tmp"));
    if !chroot.starts_with(&tmp_root) || chroot == tmp_root {
        return Err(format!(
            "{} is not inside {}",
            chroot.display(),
            tmp_root.display()
        ));
    }
    let src = spec
        .text("source_subpath")
        .ok_or("source_subpath is needed")?;
    let seed = find_seed(&under(o.root, &format!("{store}/builds/{src}")))?;
    if seed
        .extension()
        .is_some_and(|e| e == "squashfs" || e == "sfs")
    {
        return Err("a squashfs seed is not done in --prepare".into());
    }
    let repo = cfg.get("repo_name").unwrap_or("gentoo");
    let treeish = spec
        .text("snapshot_treeish")
        .ok_or("snapshot_treeish is needed")?;
    let snapshot = under(o.root, &format!("{store}/snapshots/{repo}-{treeish}.sqfs"));
    if !snapshot.is_file() {
        return Err(format!(
            "snapshot {} not found; make it with `catalyst -s {treeish}`",
            snapshot.display()
        ));
    }
    for tool in ["tar"]
        .into_iter()
        .chain(spec.text("portage_confdir").is_some().then_some("rsync"))
    {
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
    fs::create_dir_all(chroot.parent().unwrap_or(&tmp_root)).map_err(|e| e.to_string())?;
    let lock_file = File::create(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
    lock_file
        .lock()
        .map_err(|e| format!("cannot lock {}: {e}", lock.display()))?;
    fs::create_dir_all(&resume_dir).map_err(|e| e.to_string())?;
    let point = |n: &str| resume_dir.join(n);

    // unpack
    let hash = seed_hash(&seed)?;
    let flat = |s: &str| s.replace('\n', " ");
    let autoresume = opt("autoresume");
    let valid = autoresume
        && chroot.is_dir()
        && fs::read_to_string(point("unpack")).is_ok_and(|d| flat(&d) == flat(&hash));
    if valid {
        say("unpack", "resume point matches the seed, skipped".into());
    } else {
        if mounted_below(&chroot) {
            return Err(format!(
                "something is mounted below {}; refusing to clear it",
                chroot.display()
            ));
        }
        if autoresume && let Ok(rd) = fs::read_dir(&resume_dir) {
            for e in rd.flatten() {
                let _ = fs::remove_file(e.path());
            }
        }
        if chroot.exists() {
            say("unpack", format!("clearing {}", chroot.display()));
            fs::remove_dir_all(&chroot).map_err(|e| format!("{}: {e}", chroot.display()))?;
        }
        fs::create_dir_all(chroot.join("tmp")).map_err(|e| e.to_string())?;
        set_mode(&chroot, 0o755)?;
        set_mode(&chroot.join("tmp"), 0o1777)?;
        let (packages, kerncache) = cache_paths(spec, cfg, o.versioned_cachedir)?;
        for (option, dir) in [("pkgcache", packages), ("kerncache", kerncache)] {
            if opt(option) {
                let path = under(o.root, &dir);
                fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            }
        }
        say(
            "unpack",
            format!("{} to {}", seed.display(), chroot.display()),
        );
        run_tool(
            Command::new("tar")
                .args(XATTRS)
                .arg("-xpf")
                .arg(&seed)
                .arg("-C")
                .arg(&chroot),
            "tar",
        )?;
        if autoresume {
            fs::write(point("unpack"), &hash).map_err(|e| e.to_string())?;
        }
    }

    // config_profile_link
    let port_conf = chroot.join(PORT_CONF.trim_start_matches('/'));
    let make_profile = port_conf.join("make.profile");
    let _ = fs::remove_file(&make_profile);
    let profile = spec.text("profile").ok_or("profile is needed")?;
    let (repo_for_profile, profile) = profile
        .split_once(':')
        .map_or((repo.to_string(), profile.clone()), |(r, p)| {
            (r.to_string(), p.to_string())
        });
    let basedir = cfg.get("repo_basedir").unwrap_or("/var/db/repos");
    let target = chroot
        .join(basedir.trim_start_matches('/'))
        .join(&repo_for_profile)
        .join("profiles")
        .join(&profile);
    let link_to = relative(&target, &port_conf);
    std::os::unix::fs::symlink(&link_to, &make_profile)
        .map_err(|e| format!("{}: {e}", make_profile.display()))?;
    say(
        "config_profile_link",
        format!("{} -> {}", make_profile.display(), link_to.display()),
    );

    // setup_confdir
    if let Some(confdir) = spec.text("portage_confdir")
        && !(autoresume && point("setup_confdir").exists())
    {
        let from = format!("{}/", under(o.root, &confdir).display());
        let to = format!("{}/", port_conf.display());
        fs::create_dir_all(&port_conf).map_err(|e| e.to_string())?;
        say("setup_confdir", format!("{from} to {to}"));
        run_tool(Command::new("rsync").args(["-a", &from, &to]), "rsync")?;
        if autoresume {
            fs::write(point("setup_confdir"), "").map_err(|e| e.to_string())?;
        }
    }

    // process_repos: the snapshot first, then `repos`. Only the snapshot has a default
    // location, `/var/db/repos/gentoo` (`confdefaults`); it needs no file when it sits there.
    let repos: Vec<(String, bool)> = repo_list(cfg, spec, o.root)?
        .into_iter()
        .enumerate()
        .map(|(i, (name, _))| (name, i == 0))
        .collect();
    for (name, has_default) in repos {
        let location = format!("{basedir}/{name}");
        if has_default && location == "/var/db/repos/gentoo" {
            continue;
        }
        let mut conf = String::new();
        if has_default {
            conf.push_str(&format!("[DEFAULT]\nmain-repo = {name}\n\n"));
        }
        conf.push_str(&format!("[{name}]\nlocation = {location}\n\n"));
        let file = chroot
            .join(REPOS_CONF.trim_start_matches('/'))
            .join(format!("{name}.conf"));
        fs::create_dir_all(file.parent().unwrap_or(&chroot)).map_err(|e| e.to_string())?;
        fs::write(&file, conf).map_err(|e| format!("{}: {e}", file.display()))?;
        say("process_repos", file.display().to_string());
    }
    Ok(())
}

fn set_mode(p: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("{}: {e}", p.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mount_point_is_seen_and_a_plain_directory_is_not() {
        assert!(mounted_below(Path::new("/proc")));
        assert!(!mounted_below(
            &std::env::temp_dir().join("no-such-sestante-dir")
        ));
    }

    #[test]
    fn relative_paths_go_up_and_down() {
        let r = relative(
            Path::new("/c/var/db/repos/gentoo/profiles/p"),
            Path::new("/c/etc/portage"),
        );
        assert_eq!(r, Path::new("../../var/db/repos/gentoo/profiles/p"));
    }
}
