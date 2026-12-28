//! Shared helpers for the equery test files.
#![allow(dead_code, clippy::too_many_arguments)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};

thread_local! {
    static SCRATCHES: RefCell<HashMap<String, portage_util::TempDir>> =
        RefCell::new(HashMap::new());
}

static PROCESS_SCRATCHES: OnceLock<Mutex<Vec<portage_util::TempDir>>> = OnceLock::new();

extern "C" fn cleanup_process_scratches() {
    if let Some(dirs) = PROCESS_SCRATCHES.get()
        && let Ok(mut dirs) = dirs.lock()
    {
        dirs.clear();
    }
}

/// A scratch root shared by every test in this process, removed at process
/// exit (one `atexit` registration, as `runtime_paths` does for its overlay).
pub fn scratch_process(name: &str) -> PathBuf {
    static ATEXIT: Once = Once::new();
    let dir = portage_util::TempDir::new_in(
        Path::new(env!("CARGO_TARGET_TMPDIR")),
        &format!("sestante-{name}"),
    );
    let path = dir.path().to_path_buf();
    PROCESS_SCRATCHES
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap()
        .push(dir);
    ATEXIT.call_once(|| {
        // SAFETY: the callback only drops the guarded temp directories.
        let _ = unsafe { libc::atexit(cleanup_process_scratches) };
    });
    path
}

/// A scratch root under the target directory, removed when the test thread
/// ends (libtest gives each test its own thread). A repeated name in the same
/// test gets the same path, emptied first.
pub fn scratch(name: &str) -> PathBuf {
    SCRATCHES.with(|scratches| {
        let mut scratches = scratches.borrow_mut();
        if let Some(dir) = scratches.get(name) {
            let _ = fs::remove_dir_all(dir.path());
            fs::create_dir_all(dir.path()).unwrap();
            return dir.path().to_path_buf();
        }
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let dir = portage_util::TempDir::new_in(parent, &format!("sestante-{name}"));
        let path = dir.path().to_path_buf();
        scratches.insert(name.to_string(), dir);
        path
    })
}

/// Writes an executable script. A child process does the writing: a file
/// this process had open for writing can be inherited by another test's
/// fork, and running it then fails with "Text file busy".
pub fn write_exec(path: &Path, text: impl AsRef<[u8]>) {
    let mut child = Command::new("sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut child.stdin.take().unwrap(), text.as_ref()).unwrap();
    assert!(child.wait().unwrap().success(), "{}", path.display());
}

/// Stops the `gpg-agent` (and `dirmngr`, `keyboxd`) that `gpg` leaves running
/// for a scratch `GNUPGHOME`, when dropped, so an early return or a failed
/// assertion does not leak the daemon.
pub struct GpgAgent(PathBuf);

impl GpgAgent {
    pub fn of(home: &Path) -> GpgAgent {
        GpgAgent(home.to_path_buf())
    }
}

impl Drop for GpgAgent {
    fn drop(&mut self) {
        let _ = std::process::Command::new("gpgconf")
            .arg("--homedir")
            .arg(&self.0)
            .args(["--kill", "all"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        if let Ok(out) = std::process::Command::new("gpgconf")
            .arg("--homedir")
            .arg(&self.0)
            .args(["--list-dirs", "socketdir"])
            .output()
        {
            let dir = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if dir.starts_with('/') {
                let _ = fs::remove_dir_all(dir);
            }
        }
    }
}

/// One installed package under `root/var/db/pkg`; `extra` are more metadata files.
pub fn entry(root: &Path, cat: &str, pf: &str, slot: &str, contents: &str, extra: &[(&str, &str)]) {
    let d = root.join("var/db/pkg").join(cat).join(pf);
    fs::create_dir_all(&d).unwrap();
    for (f, v) in [
        ("SLOT", slot),
        ("repository", "gentoo"),
        ("EAPI", "8"),
        ("CONTENTS", contents),
    ]
    .into_iter()
    .chain(extra.iter().copied())
    {
        fs::write(d.join(f), format!("{v}\n")).unwrap();
    }
}

/// Runs the multicall binary in-process with `--root` after the applet name.
pub fn on(root: &Path, args: &[&str]) -> (u8, String, String) {
    let r = root.to_str().unwrap();
    let mut v = vec!["sestante", args[0], "--root", r];
    v.extend(&args[1..]);
    let argv: Vec<OsString> = v.into_iter().map(Into::into).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let rc = sestante::run_with(&argv, &mut out, &mut err);
    (
        rc,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// Adds repository `name` under `root` (its `repos.conf` section and `profiles/repo_name`)
/// and returns its directory. The first one added is the main repository.
pub fn repo(root: &Path, name: &str) -> PathBuf {
    let loc = root.join("var/db/repos").join(name);
    fs::create_dir_all(loc.join("profiles")).unwrap();
    fs::create_dir_all(loc.join("metadata/md5-cache")).unwrap();
    fs::write(loc.join("profiles/repo_name"), format!("{name}\n")).unwrap();
    let conf = root.join("etc/portage/repos.conf");
    fs::create_dir_all(&conf).unwrap();
    fs::write(
        conf.join(format!("{name}.conf")),
        format!("[{name}]\nlocation = {}\n", loc.display()),
    )
    .unwrap();
    loc
}

/// An ebuild `category/pf` in repository `loc` and its md5-cache entry
/// (`meta` are the `KEY=value` lines, e.g. `("KEYWORDS", "amd64 ~arm")`).
pub fn ebuild(loc: &Path, cat: &str, pf: &str, meta: &[(&str, &str)]) {
    let pn = pf.rsplitn(2, '-').last().unwrap_or(pf);
    // `pf` is `name-version[-rN]`; the package directory is the name.
    let pn = if let Some((n, _)) = split_name(pf) {
        n
    } else {
        pn
    };
    let d = loc.join(cat).join(pn);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join(format!("{pf}.ebuild")), "EAPI=8\n").unwrap();
    let c = loc.join("metadata/md5-cache").join(cat);
    fs::create_dir_all(&c).unwrap();
    let text: String = meta.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    fs::write(c.join(pf), text).unwrap();
}

/// Splits `name-1.2-r1` into the name and the version.
fn split_name(pf: &str) -> Option<(&str, &str)> {
    let mut idx = None;
    for (i, _) in pf.match_indices('-') {
        if pf[i + 1..].starts_with(|c: char| c.is_ascii_digit()) {
            idx = Some(i);
            break;
        }
    }
    idx.map(|i| (&pf[..i], &pf[i + 1..]))
}

// ---- a catalyst store: seed, snapshot, arch tables, distdir (S6)

use std::process::Command;

pub const SPEC: &str = "subarch: amd64\ntarget: stage1\nversion_stamp: 1\nrel_type: default\n\
profile: default/linux/amd64/23.0\nsnapshot_treeish: abc123\nsource_subpath: default/stage3-amd64-1\n";
pub const STORE: &str = "var/tmp/catalyst";

pub fn sh(dir: &Path, prog: &str, args: &[&str]) {
    let o = Command::new(prog)
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("{prog} is needed by this test: {e}"));
    assert!(
        o.status.success(),
        "{prog} {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// A root holding the seed, the snapshot (repository name `gentoo`), arch
/// tables, a distdir and a portage config directory to copy.
pub fn root(name: &str, options: &str) -> PathBuf {
    let r = scratch(name);
    for d in [
        "etc/catalyst/portage/package.use",
        "usr/share/catalyst/arch",
        "var/cache/distfiles",
        &format!("{STORE}/builds/default"),
        &format!("{STORE}/snapshots"),
    ] {
        fs::create_dir_all(r.join(d)).unwrap();
    }
    fs::write(
        r.join("usr/share/catalyst/arch/amd64.toml"),
        "[amd64.amd64]\nA = \"b\"\n",
    )
    .unwrap();
    fs::write(r.join("etc/catalyst/portage/make.conf"), "CFLAGS=\"-O2\"\n").unwrap();
    fs::write(r.join("etc/catalyst/portage/package.use/x"), "a/b foo\n").unwrap();
    fs::write(
        r.join("etc/catalyst/catalyst.conf"),
        format!("options = [{options}]\n"),
    )
    .unwrap();
    seed(&r, "one");
    snapshot(&r, "gentoo");
    r
}

/// The seed: a small stage (no `tmp`, so the one made by `--prepare` shows) and a `marker` file.
pub fn seed(r: &Path, marker: &str) {
    let s = r.join("seed-src");
    let _ = fs::remove_dir_all(&s);
    for d in ["etc/portage", "usr/bin", "var/db/repos"] {
        fs::create_dir_all(s.join(d)).unwrap();
    }
    fs::write(s.join("etc/portage/make.conf"), "OLD=1\n").unwrap();
    fs::write(s.join("usr/bin/marker"), marker).unwrap();
    let out = r.join(format!("{STORE}/builds/default/stage3-amd64-1.tar.xz"));
    sh(&s, "tar", &["-cJf", out.to_str().unwrap(), "."]);
}

/// A SquashFS snapshot whose `profiles/repo_name` is `name`.
pub fn snapshot(r: &Path, name: &str) {
    let d = r.join("snap-src");
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(d.join("profiles")).unwrap();
    fs::write(d.join("profiles/repo_name"), format!("{name}\n")).unwrap();
    let out = r.join(format!("{STORE}/snapshots/gentoo-abc123.sqfs"));
    let _ = fs::remove_file(&out);
    let tar = Command::new("tar")
        .args(["-cf", "-", "profiles"])
        .current_dir(&d)
        .output()
        .unwrap();
    let mut c = Command::new("tar2sqfs")
        .args([out.to_str().unwrap(), "-q", "-f"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("tar2sqfs is needed by this test");
    std::io::Write::write_all(&mut c.stdin.take().unwrap(), &tar.stdout).unwrap();
    assert!(c.wait().unwrap().success());
}

pub fn spec(r: &Path, text: &str) -> String {
    let p = r.join("t.spec");
    fs::write(&p, text).unwrap();
    p.to_str().unwrap().to_string()
}
