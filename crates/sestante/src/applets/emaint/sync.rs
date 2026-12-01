//! `emaint sync`: fetch a repository with the transport its `sync-type` names.
//!
//! Every other emaint command checks first and writes only with `--fix`; sync
//! has no check mode and no dry run: it writes at once, as Portage does. It
//! runs `git`, `rsync` or `emerge-webrsync` as a child process and writes
//! nothing of its own below `--root` except the stamp
//! `var/cache/sestante/last-sync`; the transports write the repositories.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use super::replace_file;
use crate::applets::args;
use crate::common::{Common, Output};
use crate::json;

/// The transports this applet runs, in the order the message lists them.
const TRANSPORTS: &[&str] = &["git", "rsync", "webrsync"];
/// `repos.conf`, a file or a directory of files merged in name order.
const REPOS_CONF: &str = "etc/portage/repos.conf";
/// The stamp a successful sync leaves below `--root`.
const LAST_SYNC: &str = "var/cache/sestante/last-sync";
/// `rsync`'s own list of version-control directories.
/// Portage: `portage/sync/modules/rsync/rsync.py` (`VCS_DIRS`).
const VCS_DIRS: &[&str] = &["CVS", "RCS", "SCCS", ".bzr", ".git", ".hg", ".svn"];

/// A repository as one `repos.conf` section declares it.
struct Repo {
    /// The section name.
    name: String,
    location: Option<PathBuf>,
    sync_type: Option<String>,
    sync_uri: Option<String>,
    /// `auto-sync`, yes when unset (repos.conf(5)).
    auto_sync: bool,
    /// Whether the working tree may be changed by the user. Unset means yes:
    /// only an explicit `volatile = no` lets a failed merge be discarded.
    volatile: bool,
    /// The section's keys with `[DEFAULT]` merged under them.
    keys: BTreeMap<String, String>,
}

/// Runs `emaint sync`; 0 when every selected repository synced, 2 for a usage
/// error, a write outside `--root`, or a transport that failed.
pub(super) fn run(
    common: &Common,
    p: &args::Parsed,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let fail = |err: &mut dyn Write, msg: &str| {
        let _ = writeln!(err, "emaint: sync: {msg}");
        crate::EXIT_ERROR
    };
    // One resolved root for every path the transports are given: `--root` may
    // be relative or go through a symlink, and the children need a real path.
    let root = common
        .root
        .canonicalize()
        .unwrap_or_else(|_| common.root.clone());
    let repos = match read_repos(&root) {
        Ok(r) => r,
        Err(e) => return fail(err, &e),
    };
    let selected = match select(&repos, p, &root) {
        Ok(s) => s,
        Err(e) => return fail(err, &e),
    };
    let mut rc = 0;
    for repo in selected {
        match one(common, &root, repo, out, err) {
            Ok((kind, uri)) => {
                if common.output == Output::Json {
                    let _ = writeln!(
                        out,
                        "{}",
                        json::object(&[
                            ("command", json::string("sync")),
                            ("status", json::string("synced")),
                            ("item", json::string(&repo.name)),
                            ("why", json::string(&format!("{kind} {uri}"))),
                        ])
                    );
                } else {
                    let _ = writeln!(out, "sync: synced: {}: {kind} {uri}", repo.name);
                }
            }
            Err(e) => {
                let _ = writeln!(err, "emaint: sync: {}: {e}", repo.name);
                rc = crate::EXIT_ERROR;
            }
        }
    }
    rc
}

/// Which repositories to sync: the named ones, all of them, or the
/// `auto-sync` ones (the default, and the original's `-a`).
fn select<'r>(repos: &'r [Repo], p: &args::Parsed, root: &Path) -> Result<Vec<&'r Repo>, String> {
    let all = p.has(&["A", "allrepos"]);
    let named: Vec<&str> = p
        .opts
        .iter()
        .filter(|(n, _)| n == "r" || n == "repo")
        .filter_map(|(_, v)| v.as_deref())
        .collect();
    if !named.is_empty() {
        let mut chosen: Vec<&Repo> = Vec::new();
        for want in named {
            let Some(repo) = repos.iter().find(|r| is_named(r, want, root)) else {
                return Err(format!(
                    "no repository {want} in {REPOS_CONF} (by section name or profiles/repo_name)"
                ));
            };
            if repo.sync_type.as_deref().unwrap_or_default().is_empty() {
                return Err(format!("sync is disabled for {want} (no sync-type)"));
            }
            if !chosen.iter().any(|r| r.name == repo.name) {
                chosen.push(repo);
            }
        }
        return Ok(chosen);
    }
    Ok(repos
        .iter()
        .filter(|r| !r.sync_type.as_deref().unwrap_or_default().is_empty() && (all || r.auto_sync))
        .collect())
}

/// Whether `want` names `repo`, by section name or by `profiles/repo_name`.
fn is_named(repo: &Repo, want: &str, root: &Path) -> bool {
    if repo.name == want {
        return true;
    }
    let Some(location) = repo.location.as_deref() else {
        return false;
    };
    let location = if location.is_absolute() {
        location.to_path_buf()
    } else {
        root.join(location)
    };
    fs::read_to_string(location.join("profiles/repo_name"))
        .ok()
        .and_then(|t| t.lines().next().map(|l| l.trim() == want))
        .unwrap_or(false)
}

/// What the transports share: the resolved `--root`, whether stdout is a JSON
/// stream, and the two output streams.
struct Sync<'a, 'o> {
    root: &'a Path,
    json: bool,
    out: &'o mut dyn Write,
    err: &'o mut dyn Write,
}

/// Syncs one repository, records it in the stamp and reports it. The paths it
/// may write are the repository's own directory and the stamp, both proved to
/// be below `--root`.
fn one<'r>(
    common: &Common,
    root: &Path,
    repo: &'r Repo,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(&'r str, &'r str), String> {
    let Some(declared) = repo.location.as_deref() else {
        return Err("no location in repos.conf".into());
    };
    let location = below_root(root, declared)?;
    // Every transport writes into the location; rsync will not create its
    // parent directories, and git and emerge-webrsync accept an empty one.
    fs::create_dir_all(&location).map_err(|e| format!("{}: {e}", location.display()))?;
    let kind = repo.sync_type.as_deref().unwrap_or_default();
    let uri = repo.sync_uri.as_deref().unwrap_or_default();
    {
        let mut w = Sync {
            root,
            json: common.output == Output::Json,
            out,
            err,
        };
        match kind.to_ascii_lowercase().as_str() {
            "git" => w.git(repo, &location, uri)?,
            "rsync" => w.rsync(repo, &location, uri)?,
            "webrsync" => w.webrsync(repo)?,
            other => {
                return Err(format!(
                    "sync-type {other:?} is not one of {}",
                    TRANSPORTS.join(", ")
                ));
            }
        }
    }
    write_last_sync(root, &repo.name, kind)?;
    Ok((kind, uri))
}

/// A program the transports run; `SESTANTE_SYNC_<NAME>` replaces it (tests
/// point it at a stub).
fn program(env: &str, default: &str) -> String {
    std::env::var(env).unwrap_or_else(|_| default.into())
}

/// What one child process is asked to do.
struct Job {
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
}

impl Job {
    fn new(program: String, args: Vec<String>) -> Job {
        Job {
            program,
            args,
            env: Vec::new(),
        }
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args).stdin(Stdio::null());
        for (k, v) in &self.env {
            cmd.env(k, v);
        }
        cmd
    }

    /// Runs it, passes its output on (`--json` keeps stdout clean) and fails
    /// on a non-zero exit. A program that cannot be started is an error too.
    fn run(&self, w: &mut Sync) -> Result<(), String> {
        let o = self
            .command()
            .output()
            .map_err(|e| format!("cannot run {}: {e}", self.program))?;
        if w.json {
            let _ = w.err.write_all(&o.stdout);
        } else {
            let _ = w.out.write_all(&o.stdout);
        }
        let _ = w.err.write_all(&o.stderr);
        if !o.status.success() {
            return Err(match o.status.code() {
                Some(c) => format!("{} exited with {c}", self.program),
                None => format!("{} was killed by a signal", self.program),
            });
        }
        Ok(())
    }

    /// Runs it and hands its stdout back instead of passing it on.
    fn capture(&self) -> Result<String, String> {
        let o = self
            .command()
            .output()
            .map_err(|e| format!("cannot run {}: {e}", self.program))?;
        if !o.status.success() {
            return Err(format!("{} exited with {}", self.program, o.status));
        }
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    }
}

impl Sync<'_, '_> {
    /// `git`: clone into an empty location, or fetch and move the tree to the
    /// fetched head. A tree the user may change is only fast-forwarded.
    fn git(&mut self, repo: &Repo, location: &Path, uri: &str) -> Result<(), String> {
        if uri.is_empty() {
            return Err("no sync-uri in repos.conf".into());
        }
        let git = program("SESTANTE_SYNC_GIT", "git");
        let at = location.display().to_string();
        if location.join(".git").exists() {
            let mut fetch = Job::new(git.clone(), vec!["-C".into(), at.clone(), "fetch".into()]);
            // A shallow update would hide the commits a fast-forward needs, so
            // the fetch is complete unless the repo sets a depth.
            if let Some(depth) = depth(repo, "sync-depth", None)? {
                fetch.args.push(format!("--depth={depth}"));
            }
            fetch.run(self)?;
            let (verb, extra) = if repo.volatile {
                ("merge", Some("--ff-only"))
            } else {
                ("reset", Some("--hard"))
            };
            let mut args = vec!["-C".to_string(), at, verb.to_string()];
            args.extend(extra.map(str::to_string));
            args.push("FETCH_HEAD".into());
            Job::new(git.clone(), args).run(self)?;
        } else {
            let mut clone = Job::new(git.clone(), vec!["clone".into()]);
            if let Some(depth) = depth(repo, "clone-depth", Some(1))? {
                clone.args.push(format!("--depth={depth}"));
            }
            clone
                .args
                .extend([uri.strip_prefix("file://").unwrap_or(uri).to_string(), at]);
            clone.run(self)?;
        }
        if verify_signature(repo)? {
            self.check_signature(repo, location, &git)?;
        }
        Ok(())
    }
}

/// The value of `key` as a git depth; a missing key gives `default` and 0
/// means no depth at all.
fn depth(repo: &Repo, key: &str, default: Option<u32>) -> Result<Option<u32>, String> {
    match repo.keys.get(key).map(String::as_str) {
        None => Ok(default),
        Some("0") => Ok(None),
        Some(v) => v
            .parse::<u32>()
            .map(Some)
            .map_err(|_| format!("{key} is not a whole number: {v}")),
    }
}

/// Whether the repository asks for its top commit to be signed.
fn verify_signature(repo: &Repo) -> Result<bool, String> {
    match repo
        .keys
        .get("sync-git-verify-commit-signature")
        .map(|v| v.to_ascii_lowercase())
        .as_deref()
    {
        None | Some("no" | "false") => Ok(false),
        Some("yes" | "true") => Ok(true),
        Some(other) => Err(format!(
            "sync-git-verify-commit-signature is not yes or no: {other}"
        )),
    }
}

/// Asks `git` for the top commit's signature status and accepts a good one
/// and an untrusted-but-valid one, as Portage does.
/// Portage: `portage/sync/modules/git/git.py`, `verify_head`.
impl Sync<'_, '_> {
    fn check_signature(&mut self, repo: &Repo, location: &Path, git: &str) -> Result<(), String> {
        let keyring = match repo.keys.get("sync-openpgp-key-path") {
            Some(k) => Some(Keyring::new(Path::new(k))?),
            None => None,
        };
        let mut job = Job::new(
            git.to_string(),
            [
                "-C",
                &location.display().to_string(),
                "-c",
                "log.showsignature=0",
                "log",
                "-n1",
                "--pretty=format:%G?%n%GF",
                "HEAD",
            ]
            .iter()
            .map(|a| a.to_string())
            .collect(),
        );
        if let Some(k) = &keyring {
            job.env
                .push(("GNUPGHOME".into(), k.home.display().to_string()));
        }
        let text = job.capture()?;
        let mut lines = text.lines();
        let status = lines.next().unwrap_or("").trim();
        let signer = lines.next().unwrap_or("").trim();
        match status {
            "G" => Ok(()),
            "U" => {
                let _ = writeln!(
                    self.err,
                    "emaint: sync: {}: the top commit's signature is valid but its key is not trusted",
                    repo.name
                );
                Ok(())
            }
            other => Err(match other {
                "N" => "the top commit is not signed".to_string(),
                "B" => format!("bad signature by {signer}"),
                "E" => "no public key for the signature".to_string(),
                "X" => format!("expired signature by {signer}"),
                "Y" => format!("expired key {signer}"),
                "R" => format!("revoked key {signer}"),
                _ => format!("git reported signature status {other:?}"),
            }),
        }
    }
}

/// A throwaway keyring holding only the keys of `key`, so the check does not
/// depend on the user's own keyring. Portage's git module builds the same kind
/// of keyring through gemato.
struct Keyring {
    home: PathBuf,
}

impl Keyring {
    fn new(key: &Path) -> Result<Keyring, String> {
        let keys = fs::read(key).map_err(|e| format!("{}: {e}", key.display()))?;
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let home =
            std::env::temp_dir().join(format!("sestante-sync-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
        let _ = fs::set_permissions(&home, fs::Permissions::from_mode(0o700));
        let gpg = program("SESTANTE_SYNC_GPG", "gpg");
        let mut child = Command::new(&gpg)
            .args(["--batch", "--import"])
            .env("GNUPGHOME", &home)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot run {gpg}: {e}"))?;
        if let Some(mut pipe) = child.stdin.take() {
            let _ = pipe.write_all(&keys);
        }
        let done = child
            .wait_with_output()
            .map_err(|e| format!("cannot run {gpg}: {e}"))?;
        if !done.status.success() {
            let why = String::from_utf8_lossy(&done.stderr);
            return Err(format!(
                "cannot import the keys of {}: {}",
                key.display(),
                why.trim().replace('\n', "; ")
            ));
        }
        Ok(Keyring { home })
    }
}

impl Drop for Keyring {
    fn drop(&mut self) {
        let _ = Command::new("gpgconf")
            .args(["--kill", "gpg-agent"])
            .env("GNUPGHOME", &self.home)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = fs::remove_dir_all(&self.home);
    }
}

impl Sync<'_, '_> {
    /// `rsync`: one transfer of the whole tree. The option list is the one
    /// Portage uses when `PORTAGE_RSYNC_OPTS` is unset.
    /// Portage: `portage/sync/modules/rsync/rsync.py`, `_set_rsync_defaults`.
    fn rsync(&mut self, repo: &Repo, location: &Path, uri: &str) -> Result<(), String> {
        if uri.is_empty() {
            return Err("no sync-uri in repos.conf".into());
        }
        let ignore = matches!(
            repo.keys.get("sync-rsync-vcs-ignore").map(String::as_str),
            Some(v) if v.eq_ignore_ascii_case("yes") || v.eq_ignore_ascii_case("true")
        );
        if !ignore && let Some(dir) = VCS_DIRS.iter().find(|d| location.join(d).exists()) {
            return Err(format!(
                "{} is under revision control ({dir}); refusing to rsync over it \
                 (set sync-rsync-vcs-ignore = true to override)",
                location.display()
            ));
        }
        let mut args: Vec<String> = [
            "--recursive",
            "--links",
            "--safe-links",
            "--perms",
            "--times",
            "--omit-dir-times",
            "--compress",
            "--force",
            "--whole-file",
            "--delete",
            "--stats",
            "--human-readable",
            "--verbose",
            "--timeout=180",
            "--exclude=/distfiles",
            "--exclude=/local",
            "--exclude=/packages",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        if let Some(extra) = repo.keys.get("sync-rsync-extra-opts") {
            args.extend(words(extra));
        }
        args.push(format!("{}/", uri.trim_end_matches('/')));
        args.push(format!("{}/", location.display()));
        Job::new(program("SESTANTE_SYNC_RSYNC", "rsync"), args).run(self)?;
        if matches!(
            repo.keys
                .get("sync-rsync-verify-metamanifest")
                .map(|v| v.to_ascii_lowercase())
                .as_deref(),
            Some("yes" | "true")
        ) {
            let _ = writeln!(
                self.err,
                "emaint: sync: {}: sync-rsync-verify-metamanifest is set; sestante does not \
                 verify the MetaManifest, use `gemato verify`",
                repo.name
            );
        }
        Ok(())
    }

    /// `webrsync`: `emerge-webrsync` downloads, checks and unpacks the snapshot
    /// itself, so its gpg check is the signature check. The child gets `ROOT` and
    /// `PORTAGE_CONFIGROOT` so it reads this installation's `repos.conf`, and its
    /// scratch files stay below `--root`.
    fn webrsync(&mut self, repo: &Repo) -> Result<(), String> {
        if repo.name != "gentoo" {
            return Err(
                "emerge-webrsync always syncs the repository named gentoo, so only a \
                 [gentoo] section can use sync-type = webrsync"
                    .into(),
            );
        }
        let root = self.root.display().to_string();
        let mut job = Job::new(
            program("SESTANTE_SYNC_WEBRSYNC", "emerge-webrsync"),
            Vec::new(),
        );
        let verify = matches!(
            repo.keys
                .get("sync-webrsync-verify-signature")
                .map(|v| v.to_ascii_lowercase())
                .as_deref(),
            Some("yes" | "true")
        );
        if verify {
            let Some(key) = repo.keys.get("sync-openpgp-key-path") else {
                return Err(
                    "sync-webrsync-verify-signature is set but sync-openpgp-key-path is not".into(),
                );
            };
            if !Path::new(key).is_file() {
                return Err(format!("sync-openpgp-key-path: {key}: no such file"));
            }
            job.env
                .push(("PORTAGE_SYNC_WEBRSYNC_GPG".into(), "1".into()));
            job.env.push(("PORTAGE_GPG_KEY".into(), key.clone()));
        } else {
            job.args.push("--no-pgp-verify".into());
        }
        if matches!(
            repo.keys
                .get("sync-webrsync-keep-snapshots")
                .map(|v| v.to_ascii_lowercase())
                .as_deref(),
            Some("yes" | "true")
        ) {
            job.args.push("-k".into());
            let distdir = self.root.join("var/cache/sestante/webrsync");
            fs::create_dir_all(&distdir).map_err(|e| format!("{}: {e}", distdir.display()))?;
            job.env
                .push(("DISTDIR".into(), distdir.display().to_string()));
        }
        let tmp = self.root.join("var/tmp");
        fs::create_dir_all(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        job.env.push(("ROOT".into(), root.clone()));
        job.env.push(("PORTAGE_CONFIGROOT".into(), root));
        job.env
            .push(("PORTAGE_TMPDIR".into(), tmp.display().to_string()));
        job.run(self)
    }
}

/// Splits a `repos.conf` value into words like `shlex.split`: quotes group,
/// a backslash escapes the next character.
fn words(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let mut quote: Option<char> = None;
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if q == '"' && c == '\\' {
                    match chars.next() {
                        Some(n) => cur.push(n),
                        None => cur.push('\\'),
                    }
                } else {
                    cur.push(c);
                }
            }
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    started = true;
                }
                '\\' => {
                    if let Some(n) = chars.next() {
                        cur.push(n);
                    }
                    started = true;
                }
                c if c.is_whitespace() => {
                    if started {
                        out.push(std::mem::take(&mut cur));
                        started = false;
                    }
                }
                c => {
                    cur.push(c);
                    started = true;
                }
            },
        }
    }
    if started {
        out.push(cur);
    }
    out
}

/// Resolves a `repos.conf` `location` to the path inside `--root`: a relative
/// one is joined to the root, an absolute one that already lies below the root
/// is kept, and any other absolute one is read as relative to the root (a
/// rooted installation's `location = /var/db/repos/gentoo`).
fn below_root(root: &Path, declared: &Path) -> Result<PathBuf, String> {
    if declared
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(format!(
            "{}: the repository location must not contain '..'",
            declared.display()
        ));
    }
    let root = normalize(root);
    let declared = if declared.is_absolute() {
        let candidate = normalize(declared);
        if candidate.starts_with(&root) {
            candidate
        } else {
            normalize(&root.join(declared.strip_prefix("/").unwrap_or(declared)))
        }
    } else {
        normalize(&root.join(declared))
    };
    if !declared.starts_with(&root) {
        return Err(format!(
            "{}: outside --root {}",
            declared.display(),
            root.display()
        ));
    }
    // A symlink inside the root must not lead outside it.
    let root_real = root
        .canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()))?;
    let mut probe = declared.clone();
    loop {
        if let Ok(real) = probe.canonicalize() {
            if !real.starts_with(&root_real) {
                return Err(format!(
                    "{}: resolves outside --root {}",
                    declared.display(),
                    root.display()
                ));
            }
            return Ok(declared);
        }
        if !probe.pop() {
            return Err(format!(
                "{}: outside --root {}",
                declared.display(),
                root.display()
            ));
        }
    }
}

/// Drops `.` components and repeated separators without touching the
/// filesystem, so a path that does not exist yet can be compared to the root.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Records `name` and the moment it synced in `var/cache/sestante/last-sync`,
/// a line per repository, sorted by name.
fn write_last_sync(root: &Path, name: &str, kind: &str) -> Result<(), String> {
    let path = root.join(LAST_SYNC);
    let mut stamp: BTreeMap<String, (String, u64)> = BTreeMap::new();
    if let Ok(text) = fs::read_to_string(&path) {
        for line in text.lines() {
            let mut f = line.split_whitespace();
            let (Some(n), Some(k), Some(t)) = (f.next(), f.next(), f.next()) else {
                continue;
            };
            if let Ok(t) = t.parse::<u64>() {
                stamp.insert(n.to_string(), (k.to_string(), t));
            }
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    stamp.insert(name.to_string(), (kind.to_string(), now));
    let text: String = stamp
        .iter()
        .map(|(n, (k, t))| format!("{n} {k} {t}\n"))
        .collect();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    replace_file(&path, &text)
}

/// Reads `repos.conf` below `root`: a file, or every regular file of a
/// directory in name order (not recursive; Portage's recursive walk with its
/// backup-file filter is not needed). `[DEFAULT]` keys are merged under every
/// section.
fn read_repos(root: &Path) -> Result<Vec<Repo>, String> {
    let path = root.join(REPOS_CONF);
    let files: Vec<PathBuf> = if path.is_dir() {
        let mut v: Vec<PathBuf> = fs::read_dir(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        v.sort();
        v
    } else if path.is_file() {
        vec![path]
    } else {
        return Ok(Vec::new());
    };
    let mut order: Vec<String> = Vec::new();
    let mut sections: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for file in &files {
        let text = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
        parse_ini(&text, &mut sections, &mut order);
    }
    let default = sections.get("DEFAULT").cloned().unwrap_or_default();
    let mut repos = Vec::new();
    for name in order.iter().filter(|n| n.as_str() != "DEFAULT") {
        let mut keys = default.clone();
        keys.extend(sections[name].clone());
        let location = keys.get("location").map(PathBuf::from);
        let auto_sync = !matches!(
            keys.get("auto-sync")
                .map(|v| v.to_ascii_lowercase())
                .as_deref(),
            Some("no" | "false")
        );
        let volatile = matches!(
            keys.get("volatile")
                .map(|v| v.to_ascii_lowercase())
                .as_deref(),
            None | Some("yes" | "true")
        );
        repos.push(Repo {
            name: name.clone(),
            location,
            sync_type: keys.get("sync-type").cloned(),
            sync_uri: keys.get("sync-uri").cloned(),
            auto_sync,
            volatile,
            keys,
        });
    }
    Ok(repos)
}

/// One `repos.conf` file: `[section]` headers and `key = value` lines.
fn parse_ini(
    text: &str,
    sections: &mut BTreeMap<String, BTreeMap<String, String>>,
    order: &mut Vec<String>,
) {
    let mut current: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let name = inner.trim().to_string();
            if !sections.contains_key(&name) {
                order.push(name.clone());
            }
            sections.entry(name.clone()).or_default();
            current = Some(name);
            continue;
        }
        if let Some(eq) = line.find('=')
            && let Some(section) = &current
        {
            sections.entry(section.clone()).or_default().insert(
                line[..eq].trim().to_string(),
                line[eq + 1..].trim().to_string(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_follow_shell_quoting() {
        assert_eq!(
            words("--exclude=/a --b 'c d' \"e\\\"f\""),
            ["--exclude=/a", "--b", "c d", "e\"f"]
        );
        assert_eq!(words("  x  y  "), ["x", "y"]);
    }

    #[test]
    fn sections_keep_their_order_and_merge() {
        let mut sections = BTreeMap::new();
        let mut order = Vec::new();
        parse_ini(
            "[DEFAULT]\nmain-repo = a\n[a]\nlocation = /r/a\n[a]\nsync-type = git\n",
            &mut sections,
            &mut order,
        );
        assert_eq!(order, ["DEFAULT", "a"]);
        assert_eq!(sections["a"]["sync-type"], "git");
    }

    #[test]
    fn a_location_must_stay_below_the_root() {
        let root = std::env::temp_dir().join(format!("sestante-sync-unit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        assert!(below_root(&root, Path::new("../etc")).is_err());
        assert_eq!(
            below_root(&root, Path::new("/etc/portage")).unwrap(),
            root.join("etc/portage")
        );
        assert_eq!(
            below_root(&root, &root.join("var/db/repos/a")).unwrap(),
            root.join("var/db/repos/a")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
