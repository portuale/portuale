//! `qcheck -P` (skip `CONFIG_PROTECT`-ed paths) and `-p` (undo prelink):
//! read-only gaps closed against portage-utils 0.97.1 `qcheck.c`
//! (`qcheck_cb`), `libq/prelink.c` (`prelink_undo_hash_cb`,
//! `prelink_available`) and `main.c` (the `CONFIG_PROTECT` default `/etc`).
//! `-u` stays refused: it rewrites `CONTENTS`, a write.

mod support;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use support::{entry, on, scratch};

/// One installed package with a normal file, a symlink and a protected file:
/// every digest is correct and every mtime is the bogus `1` the older tests
/// use, so `-T` isolates the skip logic from the mtime check.
fn tree(name: &str) -> PathBuf {
    let root = scratch(name);
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::create_dir_all(root.join("etc")).unwrap();
    fs::write(root.join("bin/tool"), "tool-bytes").unwrap();
    symlink("tool", root.join("bin/tool-link")).unwrap();
    fs::write(root.join("etc/protected"), "protected-bytes").unwrap();
    entry(
        &root,
        "sys-apps",
        "tool-1.0",
        "0",
        "dir /bin\nobj /bin/tool 89f0dbf88b6b05acc9b7dcf46cdfba15 1\n\
         sym /bin/tool-link -> tool 1\n\
         obj /etc/protected 21be862a3d4893172f400b655e78175b 1\n",
        &[],
    );
    root
}

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Runs `qcheck` with `vars` set (`None` removes the variable), restoring the
/// process environment afterwards.
fn on_env(root: &Path, args: &[&str], vars: &[(&str, Option<&str>)]) -> (u8, String, String) {
    let _lock = ENV_LOCK.lock().unwrap();
    let saved: Vec<(String, Option<String>)> = vars
        .iter()
        .map(|(k, _)| ((*k).to_string(), std::env::var(k).ok()))
        .collect();
    for (k, v) in vars {
        // SAFETY: `ENV_LOCK` serialises every environment change in this test
        // binary, and no other thread reads these variables concurrently.
        unsafe {
            match v {
                Some(s) => std::env::set_var(k, s),
                None => std::env::remove_var(k),
            }
        }
    }
    let out = on(root, args);
    for (k, old) in &saved {
        unsafe {
            match old {
                Some(s) => std::env::set_var(k, s),
                None => std::env::remove_var(k),
            }
        }
    }
    out
}

/// Without `-P` every file counts: `qcheck.c` only skips protected paths when
/// the flag clears `chk_config_protect`.
#[test]
fn baseline_counts_every_file() {
    let root = tree("qcheck-base");
    let (rc, out, _) = on(&root, &["qcheck", "-T", "sys-apps/tool"]);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "Checking sys-apps/tool ...\n  * 4 out of 4 files are good\n"
        )
    );
}

/// `-P` skips files under `$CONFIG_PROTECT`, counting them as ignored, and
/// `--skip-protected` agrees: `qcheck.c` compares the path against each
/// `CONFIG_PROTECT` prefix after the regex skips.
#[test]
fn skip_protected_ignores_config_protect_paths() {
    let root = tree("qcheck-prot");
    let vars = [
        ("CONFIG_PROTECT", Some("/etc")),
        ("CONFIG_PROTECT_MASK", None),
    ];
    let (rc, out, _) = on_env(&root, &["qcheck", "-T", "-P", "sys-apps/tool"], &vars);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "Checking sys-apps/tool ...\n  * 3 out of 3 files are good (1 file was ignored)\n"
        )
    );
    let (rc, out, _) = on_env(
        &root,
        &["qcheck", "-T", "--skip-protected", "sys-apps/tool"],
        &vars,
    );
    assert_eq!(rc, 0);
    assert!(
        out.contains("3 out of 3 files are good (1 file was ignored)"),
        "{out}"
    );
    // `-p` composes with `-P`: both flags are accepted together.
    let (rc, out, _) = on_env(&root, &["qcheck", "-T", "-P", "-p", "sys-apps/tool"], &vars);
    assert_eq!(rc, 0);
    assert!(
        out.contains("3 out of 3 files are good (1 file was ignored)"),
        "{out}"
    );
}

/// At `-vv` the skip names the protecting entry: `qcheck.c` prints
/// `SKIP %s: protected via %s`.
#[test]
fn skip_protected_names_the_entry_at_double_verbose() {
    let root = tree("qcheck-protv");
    let vars = [
        ("CONFIG_PROTECT", Some("/etc")),
        ("CONFIG_PROTECT_MASK", None),
    ];
    let (_, out, _) = on_env(
        &root,
        &["qcheck", "-T", "-P", "-vv", "sys-apps/tool"],
        &vars,
    );
    assert!(
        out.contains(" SKIP /etc/protected: protected via /etc\n"),
        "{out}"
    );
}

/// A `$CONFIG_PROTECT_MASK` prefix wins over every protect prefix, so the
/// file is checked normally: `qcheck.c` tests the mask list first.
#[test]
fn protect_mask_reinstates_covered_paths() {
    let root = tree("qcheck-mask");
    let vars = [
        ("CONFIG_PROTECT", Some("/etc")),
        ("CONFIG_PROTECT_MASK", Some("/etc/protected")),
    ];
    let (rc, out, _) = on_env(&root, &["qcheck", "-T", "-P", "sys-apps/tool"], &vars);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "Checking sys-apps/tool ...\n  * 4 out of 4 files are good\n"
        )
    );
}

/// An empty environment falls back to `/etc`: `main.c` defaults
/// `CONFIG_PROTECT` to `/etc` and `CONFIG_PROTECT_MASK` to empty.
#[test]
fn empty_config_protect_falls_back_to_etc() {
    let root = tree("qcheck-def");
    let vars = [("CONFIG_PROTECT", None), ("CONFIG_PROTECT_MASK", None)];
    let (rc, out, _) = on_env(&root, &["qcheck", "-T", "-P", "sys-apps/tool"], &vars);
    assert_eq!(rc, 0);
    assert!(
        out.contains("3 out of 3 files are good (1 file was ignored)"),
        "{out}"
    );
}

/// The protect skip runs before the existence check, so a missing protected
/// file is ignored rather than `AFK`: `qcheck.c` continues past protected
/// entries before `fstatat`.
#[test]
fn skip_protected_hides_missing_protected_files() {
    let root = tree("qcheck-afk");
    fs::remove_file(root.join("etc/protected")).unwrap();
    let vars = [
        ("CONFIG_PROTECT", Some("/etc")),
        ("CONFIG_PROTECT_MASK", None),
    ];
    let (rc, out, _) = on_env(&root, &["qcheck", "-T", "sys-apps/tool"], &vars);
    assert_eq!(rc, 1);
    assert!(out.contains(" AFK: /etc/protected\n"), "{out}");
    let (rc, out, _) = on_env(&root, &["qcheck", "-T", "-P", "sys-apps/tool"], &vars);
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "Checking sys-apps/tool ...\n  * 3 out of 3 files are good (1 file was ignored)\n"
        )
    );
}

/// `-p` is accepted and changes nothing for non-ELF files:
/// `libq/prelink.c` only rewrites `ET_EXEC`/`ET_DYN` images, and without the
/// `prelink` tool the original hashes plainly (`prelink_available` gates the
/// flag at parse time).
#[test]
fn prelink_flag_leaves_non_elf_digests_alone() {
    let root = tree("qcheck-pre");
    let (rc, plain, _) = on(&root, &["qcheck", "-T", "sys-apps/tool"]);
    let (rcp, undone, _) = on(&root, &["qcheck", "-T", "-p", "sys-apps/tool"]);
    assert_eq!((rc, rcp), (0, 0));
    assert_eq!(plain, undone);
    let (_, long, _) = on(&root, &["qcheck", "-T", "--prelink", "sys-apps/tool"]);
    assert_eq!(plain, long);
}

/// `-p` pipes ELF executables through `prelink --undo`: with a stub `prelink`
/// on `PATH` that rewrites the bytes the way undoing would, the recorded
/// (undone) digest matches; without `-p` the raw bytes mismatch. Source:
/// portage-utils 0.97.1 `libq/prelink.c` (`prelink_undo_hash_cb`).
#[test]
fn prelink_flag_undoes_prelinking_through_the_tool() {
    let root = scratch("qcheck-undop");
    let stub = root.join("stubbin");
    fs::create_dir_all(&stub).unwrap();
    fs::write(stub.join("prelink"), "#!/bin/sh\nexec tr X Y\n").unwrap();
    fs::set_permissions(stub.join("prelink"), fs::Permissions::from_mode(0o755)).unwrap();
    let mut elf = vec![
        0x7fu8, b'E', b'L', b'F', 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0,
    ];
    elf.extend_from_slice(b"X-payload");
    fs::create_dir_all(root.join("bin")).unwrap();
    fs::write(root.join("bin/tool"), &elf).unwrap();
    entry(
        &root,
        "sys-apps",
        "tool-1.0",
        "0",
        "dir /bin\nobj /bin/tool 032e2df9a8f6d142c58b7899ef907d55 1\n",
        &[],
    );
    // The raw bytes do not match the recorded (undone) digest.
    let (rc, out, _) = on(&root, &["qcheck", "-T", "sys-apps/tool"]);
    assert_eq!(rc, 1);
    assert!(out.contains(" MD5-DIGEST: /bin/tool\n"), "{out}");
    // Piped through the stub they do.
    let path = format!(
        "{}:{}",
        stub.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let (rc, out, _) = on_env(
        &root,
        &["qcheck", "-T", "-p", "sys-apps/tool"],
        &[("PATH", Some(path.as_str()))],
    );
    assert_eq!(
        (rc, out.as_str()),
        (
            0,
            "Checking sys-apps/tool ...\n  * 2 out of 2 files are good\n"
        )
    );
}

/// `-u` stays refused: `qcheck.c` rewrites each package's `CONTENTS` file
/// through a temp file when `qc_update` is set, a write sestante never does.
#[test]
fn update_still_refused() {
    let root = tree("qcheck-upd");
    let (rc, _, err) = on(&root, &["qcheck", "-u", "sys-apps/tool"]);
    assert_eq!(rc, 2);
    assert!(err.contains("would rewrite CONTENTS"), "{err}");
}
