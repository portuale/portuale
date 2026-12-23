//! `emaint` on hand-built state files, log directories, VDB trees and binary package directories.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn r(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap()
}

/// Every file under `root` with its bytes.
fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.insert(p.clone(), fs::read(&p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(root, &mut m);
    m
}

const WORLD: &str = "var/lib/portage/world";

fn world_root(name: &str) -> PathBuf {
    let root = support::scratch(name);
    support::entry(&root, "app-misc", "inst-1.0", "0", "", &[]);
    let repo = support::repo(&root, "gentoo");
    support::ebuild(&repo, "app-misc", "intree-2.0", &[("SLOT", "0")]);
    w(
        &root,
        WORLD,
        "# my world\napp-misc/inst\napp-misc/gone\n\n=app-misc/intree-2.0\n>=app-misc/inst-9\n\
         app-misc/inst:0\n@system\n@mystery\nnot an atom\n",
    );
    root
}

#[test]
fn world_check_reports_and_writes_nothing() {
    let root = world_root("em-world-check");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "world"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("app-misc/gone"), "{out}");
    assert!(out.contains(">=app-misc/inst-9"), "{out}");
    assert!(out.contains("note: @mystery"), "{out}");
    assert!(!out.contains("world: stale: app-misc/inst:"), "{out}");
    assert!(!out.contains("intree"), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn world_fix_removes_only_stale_lines() {
    let root = world_root("em-world-fix");
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "world"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("removed: app-misc/gone"), "{out}");
    assert_eq!(
        r(&root, WORLD),
        "# my world\napp-misc/inst\n\n=app-misc/intree-2.0\napp-misc/inst:0\n@system\n@mystery\nnot an atom\n"
    );
    assert!(!root.join("var/lib/portage/world.emaint-tmp").exists());
    let (rc, _, _) = support::on(&root, &["emaint", "-c", "world"]);
    assert_eq!(rc, 0);
}

#[test]
fn world_without_a_tree_uses_the_installed_packages_only() {
    let root = support::scratch("em-world-notree");
    support::entry(&root, "app-misc", "inst-1.0", "0", "", &[]);
    w(&root, WORLD, "app-misc/inst\napp-misc/intree\n");
    let (rc, out, _) = support::on(&root, &["emaint", "world", "--json"]);
    assert_eq!(rc, 1);
    assert_eq!(
        out.trim(),
        r#"{"command":"world","status":"stale","item":"app-misc/intree","why":"matches no installed package or ebuild"}"#
    );
}

#[test]
fn set_file_makes_a_set_known() {
    let root = world_root("em-world-set");
    w(&root, "etc/portage/sets/mystery", "app-misc/inst\n");
    let (_, out, _) = support::on(&root, &["emaint", "world"]);
    assert!(!out.contains("@mystery"), "{out}");
}

#[cfg(all(feature = "vdb-sqlite", feature = "vdb-redb"))]
#[test]
fn world_gives_the_same_answer_on_every_backend() {
    let root = support::scratch("em-world-backends");
    support::entry(&root, "app-misc", "inst-1.0", "0", "", &[]);
    w(&root, WORLD, "app-misc/inst\napp-misc/gone\n");
    let files = portage_vdb::FilesDb::new(&root);
    let sqlite = root.join("vdb.sqlite");
    let redb = root.join("vdb.redb");
    portage_vdb::copy_all(
        &files,
        &portage_vdb::SqliteDb::open(&sqlite).unwrap(),
        false,
    )
    .unwrap();
    portage_vdb::copy_all(&files, &portage_vdb::RedbDb::open(&redb).unwrap(), false).unwrap();
    let want = support::on(&root, &["emaint", "world"]);
    assert_eq!(want.0, 1);
    assert!(want.1.contains("app-misc/gone") && !want.1.contains("app-misc/inst"));
    for spec in [
        format!("--vdb=sqlite:{}", sqlite.display()),
        format!("--vdb=redb:{}", redb.display()),
    ] {
        assert_eq!(
            support::on(&root, &["emaint", &spec, "world"]),
            want,
            "{spec}"
        );
    }
}

#[test]
fn cleanresume_drops_empty_lists_keeps_the_rest() {
    let root = support::scratch("em-resume");
    let full = r#"{"mergelist":[["ebuild","/","a/b-1","merge"]],"favorites":["a/b"]}"#;
    w(
        &root,
        "var/cache/edb/mtimedb",
        &format!(
            r#"{{"resume":{{"mergelist":[]}},"resume_backup":{full},"starttime":0,"ldpath":{{"/lib":123}}}}"#
        ),
    );
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "cleanresume"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("cleanresume: stale: resume:"), "{out}");
    assert!(!out.contains("resume_backup"), "{out}");
    assert_eq!(snapshot(&root), before);
    let (rc, _, _) = support::on(&root, &["emaint", "-f", "cleanresume"]);
    assert_eq!(rc, 0);
    assert_eq!(
        r(&root, "var/cache/edb/mtimedb"),
        format!(r#"{{"resume_backup":{full},"starttime":0,"ldpath":{{"/lib":123}}}}"#)
    );
}

#[test]
fn bad_json_is_an_error_and_untouched() {
    let root = support::scratch("em-badjson");
    w(&root, "var/cache/edb/mtimedb", "{oops");
    let (rc, _, err) = support::on(&root, &["emaint", "--fix", "cleanresume"]);
    assert_eq!(rc, 2);
    assert!(err.contains("invalid JSON"), "{err}");
    assert_eq!(r(&root, "var/cache/edb/mtimedb"), "{oops");
}

#[test]
fn cleanconfmem_drops_entries_for_missing_files() {
    let root = support::scratch("em-confmem");
    w(&root, "etc/here.conf", "x");
    w(
        &root,
        "var/lib/portage/config",
        r#"{"/etc/here.conf":"aa","/etc/gone.conf":"bb"}"#,
    );
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "cleanconfmem"]);
    assert_eq!(rc, 1);
    assert!(out.contains("/etc/gone.conf"), "{out}");
    assert_eq!(snapshot(&root), before);
    let (rc, _, _) = support::on(&root, &["emaint", "--fix", "cleanconfmem"]);
    assert_eq!(rc, 0);
    assert_eq!(
        r(&root, "var/lib/portage/config"),
        r#"{"/etc/here.conf":"aa"}"#
    );
}

#[test]
fn missing_state_files_are_nothing_to_do() {
    let root = support::scratch("em-none");
    let (rc, out, _) = support::on(&root, &["emaint", "world", "cleanresume", "cleanconfmem"]);
    assert_eq!((rc, out.as_str()), (0, ""));
}

#[test]
fn all_runs_the_implemented_commands() {
    // Check mode: finds the stale world line, writes nothing.
    let root = world_root("em-all");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "all"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("world: stale"), "{out}");
    assert_eq!(snapshot(&root), before);
    // Fix mode repairs it and the next check is clean.
    assert_eq!(support::on(&root, &["emaint", "-f", "all"]).0, 0);
    assert_eq!(support::on(&root, &["emaint", "all"]).0, 0);
}

#[test]
fn other_commands_and_bad_usage_exit_2() {
    let root = support::scratch("em-usage");
    for cmd in ["movebin", "moveinst"] {
        let (rc, _, err) = support::on(&root, &["emaint", cmd]);
        assert_eq!(rc, 2);
        assert!(err.contains("not done by sestante"), "{err}");
    }
    assert_eq!(support::on(&root, &["emaint"]).0, 2);
    assert_eq!(support::on(&root, &["emaint", "nope"]).0, 2);
    assert_eq!(support::on(&root, &["emaint", "-c", "-f", "world"]).0, 2);
}

/// Sets the modification time of `path` to `days` days ago.
fn age(path: &Path, days: u64) {
    let t = std::time::SystemTime::now() - std::time::Duration::from_secs(days * 86_400 + 3600);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(t)
        .unwrap();
}

fn logs_root(name: &str) -> PathBuf {
    let root = support::scratch(name);
    for (f, days) in [
        ("var/log/portuale/old.log", 30),
        ("var/log/portuale/new.log", 1),
        ("var/log/portuale/elog/old-elog.log", 30),
        ("var/log/portuale/summary.log", 30),
    ] {
        w(&root, f, "x");
        age(&root.join(f), days);
    }
    root
}

#[test]
fn logs_check_reports_and_writes_nothing() {
    let root = logs_root("em-logs-check");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "logs"]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("old.log") && out.contains("old-elog.log"),
        "{out}"
    );
    assert!(
        !out.contains("new.log") && !out.contains("summary.log"),
        "{out}"
    );
    assert_eq!(snapshot(&root), before);
    let mtimes = |r: &Path| {
        fs::metadata(r.join("var/log/portuale/old.log"))
            .unwrap()
            .modified()
            .unwrap()
    };
    assert!(mtimes(&root) < std::time::SystemTime::now() - std::time::Duration::from_secs(86_400));
}

#[test]
fn logs_fix_removes_old_files_only_and_honours_days() {
    let root = logs_root("em-logs-fix");
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "-t", "0", "logs"]);
    assert_eq!(rc, 0, "{out}");
    assert!(!root.join("var/log/portuale/new.log").exists());
    assert!(root.join("var/log/portuale/summary.log").exists());
    assert!(root.join("var/log/portuale/elog").is_dir());
    let root = logs_root("em-logs-fix7");
    let (rc, _, _) = support::on(&root, &["emaint", "-f", "--time=60", "logs"]);
    assert_eq!(rc, 0);
    assert!(root.join("var/log/portuale/old.log").exists());
    let (rc, _, _) = support::on(&root, &["emaint", "-f", "logs"]);
    assert_eq!(rc, 0);
    assert!(!root.join("var/log/portuale/old.log").exists());
    assert!(!root.join("var/log/portuale/elog/old-elog.log").exists());
    assert!(root.join("var/log/portuale/new.log").exists());
    assert!(root.join("var/log/portuale/summary.log").exists());
    assert_eq!(support::on(&root, &["emaint", "-t", "x", "logs"]).0, 2);
}

#[test]
fn logs_never_follow_symlinks_out_of_the_log_dir() {
    let root = logs_root("em-logs-escape");
    let outside = support::scratch("em-logs-outside");
    w(&outside, "precious", "keep");
    age(&outside.join("precious"), 99);
    w(&outside, "dir/inner", "keep");
    age(&outside.join("dir/inner"), 99);
    let log = root.join("var/log/portuale");
    std::os::unix::fs::symlink(outside.join("precious"), log.join("link-file")).unwrap();
    std::os::unix::fs::symlink(outside.join("dir"), log.join("link-dir")).unwrap();
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "-t", "0", "logs"]);
    assert_eq!(rc, 0, "{out}");
    assert!(!out.contains("link-"), "{out}");
    assert_eq!(
        fs::read_to_string(outside.join("precious")).unwrap(),
        "keep"
    );
    assert_eq!(
        fs::read_to_string(outside.join("dir/inner")).unwrap(),
        "keep"
    );
    assert!(fs::symlink_metadata(log.join("link-file")).is_ok());
    assert!(fs::symlink_metadata(log.join("link-dir")).is_ok());
}

#[test]
fn logs_use_portage_logdir_from_make_conf() {
    let root = support::scratch("em-logs-conf");
    support::repo(&root, "gentoo");
    w(
        &root,
        "etc/portage/make.conf",
        "PORTAGE_LOGDIR=\"/srv/logs\"\n",
    );
    w(&root, "srv/logs/a.log", "x");
    age(&root.join("srv/logs/a.log"), 30);
    w(&root, "var/log/portuale/b.log", "x");
    age(&root.join("var/log/portuale/b.log"), 30);
    let (rc, out, _) = support::on(&root, &["emaint", "logs"]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("srv/logs/a.log") && !out.contains("b.log"),
        "{out}"
    );
    let (rc, out, _) = support::on(&support::scratch("em-logs-none"), &["emaint", "logs"]);
    assert_eq!((rc, out.as_str()), (0, ""));
}

fn merges_root(name: &str) -> PathBuf {
    let root = support::scratch(name);
    support::entry(&root, "app-misc", "inst-1.0", "0", "", &[]);
    support::entry(&root, "app-misc", "-MERGING-half-2.0", "0", "", &[]);
    w(&root, "var/db/pkg/sys-apps/-MERGING-lone-1/CONTENTS", "");
    root
}

#[test]
fn merges_check_reports_and_writes_nothing() {
    let root = merges_root("em-merges-check");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "merges"]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("app-misc/half-2.0") && out.contains("sys-apps/lone-1"),
        "{out}"
    );
    assert!(!out.contains("inst-1.0"), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn merges_fix_removes_only_pending_entries() {
    let root = merges_root("em-merges-fix");
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "--json", "merges"]);
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("\"status\":\"removed\""), "{out}");
    let vdb = root.join("var/db/pkg");
    assert!(vdb.join("app-misc/inst-1.0/SLOT").is_file());
    assert!(!vdb.join("app-misc/-MERGING-half-2.0").exists());
    assert!(!vdb.join("sys-apps/-MERGING-lone-1").exists());
    assert_eq!(support::on(&root, &["emaint", "merges"]).0, 0);
}

fn binpkg(root: &Path, cpv: &str) {
    let (cat, pf) = cpv.split_once('/').unwrap();
    let seg = portage_binpkg::xpak_segment(&[
        ("CATEGORY", cat.as_bytes()),
        ("PF", pf.as_bytes()),
        ("SLOT", b"0"),
        ("EAPI", b"8"),
    ]);
    let path = root
        .join("var/cache/binpkgs")
        .join(cat)
        .join(format!("{pf}.tbz2"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, portage_binpkg::join_tbz2(b"BZh-pretend", &seg)).unwrap();
}

#[test]
fn binhost_check_reports_and_writes_nothing() {
    let root = support::scratch("em-binhost-check");
    binpkg(&root, "app-misc/one-1");
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emaint", "binhost"]);
    assert_eq!(rc, 1, "{out}");
    assert!(
        out.contains("Packages: ") || out.contains("the index is missing"),
        "{out}"
    );
    assert_eq!(snapshot(&root), before);
    assert!(!root.join("var/cache/binpkgs/Packages").exists());
}

#[test]
fn binhost_fix_writes_the_index_and_then_is_clean() {
    let root = support::scratch("em-binhost-fix");
    binpkg(&root, "app-misc/one-1");
    binpkg(&root, "app-misc/two-2");
    let (rc, out, _) = support::on(&root, &["emaint", "--fix", "binhost"]);
    assert_eq!(rc, 0, "{out}");
    let idx = r(&root, "var/cache/binpkgs/Packages");
    assert!(
        idx.contains("PACKAGES: 2\n") && idx.contains("VERSION: 0\n"),
        "{idx}"
    );
    assert!(
        idx.contains("CPV: app-misc/one-1\n") && idx.contains("CPV: app-misc/two-2\n"),
        "{idx}"
    );
    assert!(!root.join("var/cache/binpkgs/Packages.emaint-tmp").exists());
    assert_eq!(
        support::on(&root, &["emaint", "binhost"]),
        (0, String::new(), String::new())
    );
    // A new package makes the index stale; removing one does too.
    binpkg(&root, "app-misc/three-3");
    assert_eq!(support::on(&root, &["emaint", "binhost"]).0, 1);
    assert_eq!(support::on(&root, &["emaint", "-f", "binhost"]).0, 0);
    assert!(r(&root, "var/cache/binpkgs/Packages").contains("PACKAGES: 3\n"));
    fs::remove_file(root.join("var/cache/binpkgs/app-misc/one-1.tbz2")).unwrap();
    assert_eq!(support::on(&root, &["emaint", "binhost"]).0, 1);
    assert_eq!(support::on(&root, &["emaint", "-f", "binhost"]).0, 0);
    assert!(!r(&root, "var/cache/binpkgs/Packages").contains("one-1"));
    // No packages and no index is nothing to do.
    assert_eq!(
        support::on(&support::scratch("em-binhost-none"), &["emaint", "binhost"]).0,
        0
    );
}

/// `emaint binhost` writes every `Packages` index digest (`MD5`, `SHA1`,
/// `BLAKE2B`, `SHA512`) and treats an entry missing `SHA512` as stale,
/// matching Portage 3.0.84's `_need_update`.
// Portage: lib/portage/emaint/modules/binhost/binhost.py, BinhostHandler._need_update
#[test]
fn binhost_requires_sha512_and_fix_writes_all_index_digests() {
    let root = support::scratch("em-binhost-sha512");
    binpkg(&root, "app-misc/one-1");
    assert_eq!(support::on(&root, &["emaint", "--fix", "binhost"]).0, 0);
    let index_path = root.join("var/cache/binpkgs/Packages");
    let index = r(&root, "var/cache/binpkgs/Packages");
    for key in ["MD5: ", "SHA1: ", "BLAKE2B: ", "SHA512: "] {
        assert!(index.contains(key), "{key} missing from {index}");
    }
    let pkg = root.join("var/cache/binpkgs/app-misc/one-1.tbz2");
    let bytes = fs::read(&pkg).unwrap();
    let expected = portage_binpkg::bytes_hex_digest(&bytes, "SHA512").unwrap();
    assert!(index.contains(&format!("SHA512: {expected}\n")), "{index}");
    assert_eq!(
        support::on(&root, &["emaint", "binhost"]),
        (0, String::new(), String::new()),
        "an index carrying SHA512 is clean"
    );

    let without_sha512: String = index
        .lines()
        .filter(|l| !l.starts_with("SHA512:"))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    fs::write(&index_path, without_sha512).unwrap();
    let (rc, out, _) = support::on(&root, &["emaint", "binhost"]);
    assert_eq!(rc, 1, "{out}");
    assert!(out.contains("SHA512"), "{out}");
    assert_eq!(support::on(&root, &["emaint", "--fix", "binhost"]).0, 0);
    assert!(
        r(&root, "var/cache/binpkgs/Packages").contains(&format!("SHA512: {expected}\n")),
        "fix restores SHA512"
    );
    assert_eq!(
        support::on(&root, &["emaint", "binhost"]),
        (0, String::new(), String::new())
    );
}

// `emaint sync` runs a transport as a child process. The transport stubs are
// chosen through process-wide variables, so the sync tests take turns.
static SYNC_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn sync_guard() -> std::sync::MutexGuard<'static, ()> {
    SYNC_ENV.lock().unwrap_or_else(|p| p.into_inner())
}

/// A stub transport program: it appends one `argv` line and the transport
/// environment it was given to `log`, then runs `body`.
fn stub(name: &str, log: &Path, body: &str) -> String {
    let dir = support::scratch(name);
    let p = dir.join("stub");
    support::write_exec(
        &p,
        format!(
            "#!/bin/sh\n\
             log='{}'\n\
             {{ printf 'argv'; for a in \"$@\"; do printf '\\t%s' \"$a\"; done; printf '\\n'; }} >> \"$log\"\n\
             env | awk '/^(GNUPGHOME|ROOT|PORTAGE_[A-Z_]+|DISTDIR)=/ {{ print \"env\\t\" $0 }}' >> \"$log\"\n\
             {body}\n\
             exit 0\n",
            log.display()
        ),
    );
    p.to_str().unwrap().to_string()
}

/// Points each transport at its stub (`None` restores the real program).
fn transports(git: Option<&str>, rsync: Option<&str>, webrsync: Option<&str>, gpg: Option<&str>) {
    for (var, value) in [
        ("SESTANTE_SYNC_GIT", git),
        ("SESTANTE_SYNC_RSYNC", rsync),
        ("SESTANTE_SYNC_WEBRSYNC", webrsync),
        ("SESTANTE_SYNC_GPG", gpg),
    ] {
        // SAFETY: every sync test holds the SYNC_ENV lock, and no other test
        // spawns a transport or reads these variables.
        unsafe {
            match value {
                Some(v) => std::env::set_var(var, v),
                None => std::env::remove_var(var),
            }
        }
    }
}

/// The calls the stub recorded.
fn calls(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter(|l| l.starts_with("argv"))
        .map(ToString::to_string)
        .collect()
}

/// The environment lines the stub recorded, unindented.
fn envs(log: &Path) -> Vec<String> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("env\t").map(ToString::to_string))
        .collect()
}

/// The repository directory the configuration will use.
fn repo_dir(root: &Path) -> PathBuf {
    root.join("var/db/repos/gentoo")
}

fn conf(root: &Path, text: &str) {
    w(root, "etc/portage/repos.conf", text);
}

fn git_conf(root: &Path, extra: &str) {
    conf(
        root,
        &format!(
            "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = {}\n\
             sync-type = git\nsync-uri = https://example.invalid/gentoo.git\n{extra}",
            repo_dir(root).display()
        ),
    );
}

fn calls_log(name: &str) -> PathBuf {
    support::scratch(name).join("calls.log")
}

fn stamp(root: &Path) -> String {
    r(root, "var/cache/sestante/last-sync")
}

/// The stamp is `<repo> <sync-type> <unix seconds>`.
fn stamp_epoch(root: &Path) -> u64 {
    stamp(root)
        .split_whitespace()
        .nth(2)
        .expect("a last-sync line")
        .parse()
        .unwrap()
}

/// Behaviour from portage 3.0.83's `portage/sync/modules/git/git.py` (clone
/// argv, `--depth 1`, the stamp is sestante's own) and the owner decision of
/// 2026-11-30 (writes at once, no dry run).
#[test]
fn sync_git_clones_and_stamps() {
    let _g = sync_guard();
    let root = support::scratch("em-sync-git-clone");
    git_conf(&root, "");
    let log = calls_log("em-sync-git-clone-log");
    let git = stub(
        "em-sync-git-clone-stub",
        &log,
        "for a in \"$@\"; do last=$a; done; mkdir -p \"$last\"; : > \"$last/.stub-ran\"",
    );
    transports(Some(&git), None, None, None);
    let before = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let (rc, out, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!((rc, err.as_str()), (0, ""), "{out}");
    assert_eq!(
        out,
        "sync: synced: gentoo: git https://example.invalid/gentoo.git\n"
    );
    assert_eq!(
        calls(&log),
        [format!(
            "argv\tclone\t--depth=1\thttps://example.invalid/gentoo.git\t{}",
            repo_dir(&root).display()
        )]
    );
    assert!(repo_dir(&root).join(".stub-ran").is_file());
    assert_eq!(stamp(&root), format!("gentoo git {}\n", stamp_epoch(&root)));
    assert!(stamp_epoch(&root) + 60 >= before);
    assert!(
        !root
            .join("var/cache/sestante/last-sync.emaint-tmp")
            .exists()
    );
}

/// Behaviour from the same module: `update()` fetches and then merges the
/// fetched head; Portage only clobbers a tree marked non-volatile. The fetch
/// is complete unless the repo sets a depth, so the fast-forward can see its
/// ancestor.
#[test]
fn sync_git_fast_forwards_and_respects_volatile() {
    let _g = sync_guard();
    let root = support::scratch("em-sync-git-update");
    git_conf(&root, "sync-depth = 2\n");
    fs::create_dir_all(repo_dir(&root).join(".git")).unwrap();
    let log = calls_log("em-sync-git-update-log");
    let git = stub("em-sync-git-update-stub", &log, ":");
    transports(Some(&git), None, None, None);
    let (rc, out, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!((rc, err.as_str()), (0, ""), "{out}");
    let at = repo_dir(&root).display().to_string();
    assert_eq!(
        calls(&log),
        [
            format!("argv\t-C\t{at}\tfetch\t--depth=2"),
            format!("argv\t-C\t{at}\tmerge\t--ff-only\tFETCH_HEAD"),
        ]
    );
    // An explicit `volatile = no` lets a failed fast-forward be discarded.
    let root = support::scratch("em-sync-git-update-hard");
    git_conf(&root, "volatile = no\n");
    fs::create_dir_all(repo_dir(&root).join(".git")).unwrap();
    let log = calls_log("em-sync-git-update-hard-log");
    let git = stub("em-sync-git-update-hard-stub", &log, ":");
    transports(Some(&git), None, None, None);
    assert_eq!(support::on(&root, &["emaint", "sync"]).0, 0);
    let at = repo_dir(&root).display().to_string();
    assert_eq!(
        calls(&log),
        [
            format!("argv\t-C\t{at}\tfetch"),
            format!("argv\t-C\t{at}\treset\t--hard\tFETCH_HEAD"),
        ]
    );
}

/// Behaviour from `git.py` `verify_head()`: a good signature passes, an
/// untrusted-but-valid one warns, anything else fails; a declared
/// `sync-openpgp-key-path` is imported into a throwaway keyring.
#[test]
fn sync_git_signature_checks_follow_the_repo_settings() {
    let _g = sync_guard();
    let root = support::scratch("em-sync-git-sign");
    git_conf(&root, "sync-git-verify-commit-signature = true\n");
    let log = calls_log("em-sync-git-sign-log");
    let git = stub(
        "em-sync-git-sign-stub",
        &log,
        "case \"$*\" in *'log -n1'*) printf 'G\\nABCD\\n';; esac; :",
    );
    transports(Some(&git), None, None, None);
    assert_eq!(support::on(&root, &["emaint", "sync"]).0, 0);
    let at = repo_dir(&root).display().to_string();
    assert_eq!(
        calls(&log)[1],
        format!(
            "argv\t-C\t{at}\t-c\tlog.showsignature=0\tlog\t-n1\t--pretty=format:%G?%n%GF\tHEAD"
        )
    );
    // An unsigned head is a failure and leaves no stamp.
    let root = support::scratch("em-sync-git-unsigned");
    git_conf(&root, "sync-git-verify-commit-signature = yes\n");
    let log = calls_log("em-sync-git-unsigned-log");
    let git = stub(
        "em-sync-git-unsigned-stub",
        &log,
        "case \"$*\" in *'log -n1'*) printf 'N\\n\\n';; esac; :",
    );
    transports(Some(&git), None, None, None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("the top commit is not signed"), "{err}");
    assert!(!root.join("var/cache/sestante/last-sync").exists());
    // A bad signature names the signer and fails the same way.
    let root = support::scratch("em-sync-git-badsig");
    git_conf(&root, "sync-git-verify-commit-signature = true\n");
    let log = calls_log("em-sync-git-badsig-log");
    let git = stub(
        "em-sync-git-badsig-stub",
        &log,
        "case \"$*\" in *'log -n1'*) printf 'B\\nFEEDFACE\\n';; esac; :",
    );
    transports(Some(&git), None, None, None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("bad signature by FEEDFACE"), "{err}");
    assert!(!root.join("var/cache/sestante/last-sync").exists());
    // With a key path the check runs in a keyring built from that file.
    let root = support::scratch("em-sync-git-keyring");
    let key = root.join("release.asc");
    fs::write(&key, "pretend key\n").unwrap();
    git_conf(
        &root,
        &format!(
            "sync-git-verify-commit-signature = true\nsync-openpgp-key-path = {}\n",
            key.display()
        ),
    );
    let log = calls_log("em-sync-git-keyring-log");
    let git = stub(
        "em-sync-git-keyring-stub",
        &log,
        "case \"$*\" in *'log -n1'*) printf 'G\\nABCD\\n';; esac; :",
    );
    let glog = calls_log("em-sync-git-keyring-gpg-log");
    let gpg = stub("em-sync-git-keyring-gpg", &glog, ":");
    transports(Some(&git), None, None, Some(&gpg));
    assert_eq!(support::on(&root, &["emaint", "sync"]).0, 0);
    assert_eq!(calls(&glog), ["argv\t--batch\t--import"]);
    let home = envs(&log)
        .into_iter()
        .find(|e| e.starts_with("GNUPGHOME="))
        .expect("GNUPGHOME for the signature check");
    assert!(!home.ends_with("GNUPGHOME="), "{home}");
}

/// Behaviour from `portage/sync/modules/rsync/rsync.py`
/// (`_set_rsync_defaults`, the VCS-directory refusal).
#[test]
fn sync_rsync_uses_the_portage_option_list() {
    let _g = sync_guard();
    let root = support::scratch("em-sync-rsync");
    conf(
        &root,
        &format!(
            "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = {}\n\
             sync-type = rsync\nsync-uri = rsync://example.invalid/gentoo-portage\n\
             sync-rsync-extra-opts = --exclude=/local2\n",
            repo_dir(&root).display()
        ),
    );
    let log = calls_log("em-sync-rsync-log");
    let rsync = stub(
        "em-sync-rsync-stub",
        &log,
        "for a in \"$@\"; do last=$a; done; mkdir -p \"$last\"; : > \"$last/.stub-ran\"",
    );
    transports(None, Some(&rsync), None, None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!((rc, err.as_str()), (0, ""), "{err}");
    assert_eq!(
        calls(&log),
        [format!(
            "argv\t--recursive\t--links\t--safe-links\t--perms\t--times\t--omit-dir-times\
             \t--compress\t--force\t--whole-file\t--delete\t--stats\t--human-readable\
             \t--verbose\t--timeout=180\t--exclude=/distfiles\t--exclude=/local\
             \t--exclude=/packages\t--exclude=/local2\trsync://example.invalid/gentoo-portage/\t{}/",
            repo_dir(&root).display()
        )]
    );
    assert_eq!(
        stamp(&root),
        format!("gentoo rsync {}\n", stamp_epoch(&root))
    );
    // A tree under revision control is not rsynced over unless told to.
    let root = support::scratch("em-sync-rsync-vcs");
    conf(
        &root,
        &format!(
            "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = {}\n\
             sync-type = rsync\nsync-uri = rsync://example.invalid/gentoo-portage\n",
            repo_dir(&root).display()
        ),
    );
    fs::create_dir_all(repo_dir(&root).join(".git")).unwrap();
    let log = calls_log("em-sync-rsync-vcs-log");
    let rsync = stub("em-sync-rsync-vcs-stub", &log, ":");
    transports(None, Some(&rsync), None, None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("revision control"), "{err}");
    assert!(calls(&log).is_empty());
    fs::write(repo_dir(&root).join("keep"), "x").unwrap();
    conf(
        &root,
        &format!(
            "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = {}\n\
             sync-type = rsync\nsync-uri = rsync://example.invalid/gentoo-portage\n\
             sync-rsync-vcs-ignore = true\n",
            repo_dir(&root).display()
        ),
    );
    assert_eq!(support::on(&root, &["emaint", "sync"]).0, 0);
    assert_eq!(calls(&log).len(), 1);
}

/// Behaviour from `portage/sync/modules/webrsync/webrsync.py`: the gpg check
/// is emerge-webrsync's own, `--no-pgp-verify` when the repo does not ask for
/// it, `PORTAGE_GPG_KEY` when it does; `--root` is the child's ROOT and
/// PORTAGE_CONFIGROOT so no path escapes the installation.
#[test]
fn sync_webrsync_runs_emerge_webrsync_with_the_root_environment() {
    let _g = sync_guard();
    let root = support::scratch("em-sync-webrsync");
    conf(
        &root,
        &format!(
            "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = {}\n\
             sync-type = webrsync\nsync-uri = rsync://example.invalid/gentoo-portage\n",
            repo_dir(&root).display()
        ),
    );
    let log = calls_log("em-sync-webrsync-log");
    let webrsync = stub("em-sync-webrsync-stub", &log, ":");
    transports(None, None, Some(&webrsync), None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!((rc, err.as_str()), (0, ""), "{err}");
    assert_eq!(calls(&log), ["argv\t--no-pgp-verify"]);
    let env = envs(&log);
    assert!(env.contains(&format!("ROOT={}", root.display())), "{env:?}");
    assert!(
        env.contains(&format!("PORTAGE_CONFIGROOT={}", root.display())),
        "{env:?}"
    );
    assert!(
        env.contains(&format!(
            "PORTAGE_TMPDIR={}",
            root.join("var/tmp").display()
        )),
        "{env:?}"
    );
    assert!(
        !env.iter().any(|e| e.starts_with("PORTAGE_GPG_KEY=")),
        "{env:?}"
    );
    // Asking for the signature check hands emerge-webrsync the key.
    let root = support::scratch("em-sync-webrsync-gpg");
    let key = root.join("release.asc");
    fs::write(&key, "pretend key\n").unwrap();
    conf(
        &root,
        &format!(
            "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = {}\n\
             sync-type = webrsync\nsync-uri = rsync://example.invalid/gentoo-portage\n\
             sync-webrsync-verify-signature = true\nsync-openpgp-key-path = {}\n",
            repo_dir(&root).display(),
            key.display()
        ),
    );
    let log = calls_log("em-sync-webrsync-gpg-log");
    let webrsync = stub("em-sync-webrsync-gpg-stub", &log, ":");
    transports(None, None, Some(&webrsync), None);
    assert_eq!(support::on(&root, &["emaint", "sync"]).0, 0);
    assert_eq!(calls(&log), ["argv"]);
    let env = envs(&log);
    assert!(
        env.contains(&format!("PORTAGE_GPG_KEY={}", key.display())),
        "{env:?}"
    );
    assert!(
        env.contains(&"PORTAGE_SYNC_WEBRSYNC_GPG=1".to_string()),
        "{env:?}"
    );
    // Without a key the check cannot be honoured, and nothing runs.
    let root = support::scratch("em-sync-webrsync-nokey");
    conf(
        &root,
        &format!(
            "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = {}\n\
             sync-type = webrsync\nsync-uri = rsync://example.invalid/gentoo-portage\n\
             sync-webrsync-verify-signature = true\n",
            repo_dir(&root).display()
        ),
    );
    let log = calls_log("em-sync-webrsync-nokey-log");
    let webrsync = stub("em-sync-webrsync-nokey-stub", &log, ":");
    transports(None, None, Some(&webrsync), None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("sync-openpgp-key-path"), "{err}");
    assert!(calls(&log).is_empty());
    // emerge-webrsync always syncs the repository called gentoo.
    let root = support::scratch("em-sync-webrsync-named");
    conf(
        &root,
        &format!(
            "[DEFAULT]\nmain-repo = other\n\n[other]\nlocation = {}\n\
             sync-type = webrsync\nsync-uri = rsync://example.invalid/other\n",
            root.join("var/db/repos/other").display()
        ),
    );
    let log = calls_log("em-sync-webrsync-named-log");
    let webrsync = stub("em-sync-webrsync-named-stub", &log, ":");
    transports(None, None, Some(&webrsync), None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("named gentoo"), "{err}");
    assert!(calls(&log).is_empty());
}

/// Behaviour from `portage/emaint/modules/sync/sync.py` `_get_repos()`:
/// `auto-sync` decides the default set, `-A` takes every repository with a
/// sync-uri, `-r` names one; a repository with no sync-type is sync-disabled.
#[test]
fn sync_selection_follows_auto_sync_and_the_flags() {
    let _g = sync_guard();
    let root = support::scratch("em-sync-select");
    conf(
        &root,
        &format!(
            "[DEFAULT]\nmain-repo = one\n\n\
             [one]\nlocation = {one}\nsync-type = git\nsync-uri = https://example.invalid/one.git\n\
             \n[two]\nlocation = {two}\nsync-type = git\nsync-uri = https://example.invalid/two.git\n\
             auto-sync = no\n\
             \n[three]\nlocation = {three}\n",
            one = root.join("var/db/repos/one").display(),
            two = root.join("var/db/repos/two").display(),
            three = root.join("var/db/repos/three").display()
        ),
    );
    let log = calls_log("em-sync-select-log");
    let git = stub("em-sync-select-stub", &log, ":");
    transports(Some(&git), None, None, None);
    let cloned = |log: &Path| -> Vec<String> {
        calls(log)
            .into_iter()
            .filter_map(|l| l.split('\t').nth(3).map(ToString::to_string))
            .collect()
    };
    assert_eq!(support::on(&root, &["emaint", "sync"]).0, 0);
    assert_eq!(cloned(&log), ["https://example.invalid/one.git"]);
    fs::remove_file(&log).unwrap();
    assert_eq!(support::on(&root, &["emaint", "sync", "-a"]).0, 0);
    assert_eq!(cloned(&log), ["https://example.invalid/one.git"]);
    fs::remove_file(&log).unwrap();
    assert_eq!(support::on(&root, &["emaint", "sync", "-A"]).0, 0);
    assert_eq!(
        cloned(&log),
        [
            "https://example.invalid/one.git",
            "https://example.invalid/two.git"
        ]
    );
    fs::remove_file(&log).unwrap();
    assert_eq!(support::on(&root, &["emaint", "sync", "--repo=two"]).0, 0);
    assert_eq!(cloned(&log), ["https://example.invalid/two.git"]);
    let (rc, _, err) = support::on(&root, &["emaint", "sync", "-r", "nope"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("no repository nope"), "{err}");
    let (rc, _, err) = support::on(&root, &["emaint", "sync", "-r", "three"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("sync is disabled for three"), "{err}");
    assert_eq!(support::on(&root, &["emaint", "sync", "-a", "-A"]).0, 2);
    assert_eq!(
        support::on(&root, &["emaint", "sync", "-r", "one", "-A"]).0,
        2
    );
    // The last-sync file keeps one line per repository, sorted by name.
    let stamp = r(&root, "var/cache/sestante/last-sync");
    assert!(stamp.starts_with("one git "), "{stamp}");
    assert!(stamp.contains("\ntwo git "), "{stamp}");
}

/// Owner decision of 2026-11-30: sync writes at once with no dry run, the one
/// exception to the check/fix rule of the other commands — and no write may
/// leave --root.
/// Behaviour from `repos.conf(5)` and Portage's `RepoConfigLoader._parse`: a
/// `repos.conf` directory is merged file by file in name order, and the file
/// names need no extension.
#[test]
fn sync_reads_a_repos_conf_directory() {
    let _g = sync_guard();
    let root = support::scratch("em-sync-confdir");
    let dir = root.join("etc/portage/repos.conf");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("10-main"), "[DEFAULT]\nmain-repo = gentoo\n").unwrap();
    fs::write(
        dir.join("20-repo"),
        format!(
            "[gentoo]\nlocation = {}\nsync-type = git\nsync-uri = https://example.invalid/g.git\n",
            repo_dir(&root).display()
        ),
    )
    .unwrap();
    let log = calls_log("em-sync-confdir-log");
    let git = stub("em-sync-confdir-stub", &log, ":");
    transports(Some(&git), None, None, None);
    let (rc, out, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!((rc, err.as_str()), (0, ""), "{out}");
    assert_eq!(calls(&log).len(), 1);
}

#[test]
fn sync_writes_at_once_and_never_outside_the_root() {
    let _g = sync_guard();
    let root = support::scratch("em-sync-once");
    git_conf(&root, "");
    let log = calls_log("em-sync-once-log");
    let git = stub("em-sync-once-stub", &log, ":");
    transports(Some(&git), None, None, None);
    // Plain `sync` is the writing mode: no --fix, no prompt.
    assert_eq!(support::on(&root, &["emaint", "sync"]).0, 0);
    assert_eq!(calls(&log).len(), 1);
    let (rc, _, err) = support::on(&root, &["emaint", "sync", "--check"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("writes at once"), "{err}");
    let (rc, _, err) = support::on(&root, &["emaint", "--fix", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("writes at once"), "{err}");
    assert_eq!(calls(&log).len(), 1);
    let (rc, out, _) = support::on(&root, &["emaint", "sync", "--help"]);
    assert_eq!(rc, 0);
    assert!(out.contains("no dry run"), "{out}");
    // The sync options belong to sync only.
    let (rc, _, err) = support::on(&root, &["emaint", "-r", "gentoo", "world"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("options of sync only"), "{err}");

    // A location with `..` is refused, and nothing runs or is written.
    let root = support::scratch("em-sync-escape");
    conf(
        &root,
        "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = ../outside\nsync-type = git\nsync-uri = https://example.invalid/g.git\n",
    );
    let log = calls_log("em-sync-escape-log");
    let git = stub("em-sync-escape-stub", &log, ":");
    transports(Some(&git), None, None, None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("must not contain"), "{err}");
    assert!(calls(&log).is_empty());
    assert!(!root.join("var/cache/sestante").exists());
    // A symlink out of the root is refused too.
    let root = support::scratch("em-sync-symlink");
    let outside = support::scratch("em-sync-symlink-outside");
    fs::create_dir_all(root.join("var/db/repos")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("var/db/repos/gentoo")).unwrap();
    git_conf(&root, "");
    let log = calls_log("em-sync-symlink-log");
    let git = stub("em-sync-symlink-stub", &log, ":");
    transports(Some(&git), None, None, None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("outside --root"), "{err}");
    assert!(calls(&log).is_empty());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
}

/// Owner decision of 2026-11-30: `--json` stays parseable, so the transport's
/// own output goes to stderr; failures are per repository and the exit is 2.
#[test]
fn sync_reports_failures_and_keeps_json_clean() {
    let _g = sync_guard();
    let root = support::scratch("em-sync-json");
    git_conf(&root, "");
    let log = calls_log("em-sync-json-log");
    let git = stub(
        "em-sync-json-stub",
        &log,
        "echo chatter; echo trouble >&2; :",
    );
    transports(Some(&git), None, None, None);
    let (rc, out, err) = support::on(&root, &["emaint", "sync", "--json"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out.trim(),
        r#"{"command":"sync","status":"synced","item":"gentoo","why":"git https://example.invalid/gentoo.git"}"#
    );
    assert!(err.contains("chatter") && err.contains("trouble"), "{err}");
    // A transport that fails leaves no stamp and exits 2.
    let root = support::scratch("em-sync-fail");
    git_conf(&root, "");
    let log = calls_log("em-sync-fail-log");
    let git = stub("em-sync-fail-stub", &log, "echo broken >&2; exit 7");
    transports(Some(&git), None, None, None);
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("exited with 7"), "{err}");
    assert!(!root.join("var/cache/sestante/last-sync").exists());
    // A type sestante does not run is named with the ones it does.
    let root = support::scratch("em-sync-type");
    conf(
        &root,
        "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = var/db/repos/gentoo\nsync-type = svn\nsync-uri = svn://example.invalid/gentoo\n",
    );
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("not one of git, rsync, webrsync"), "{err}");
    // No sync-uri is an error too.
    let root = support::scratch("em-sync-nouri");
    conf(
        &root,
        "[DEFAULT]\nmain-repo = gentoo\n\n[gentoo]\nlocation = var/db/repos/gentoo\nsync-type = git\n",
    );
    let (rc, _, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("no sync-uri"), "{err}");
    // A root with no repos.conf has nothing to sync.
    let root = support::scratch("em-sync-none");
    let (rc, out, err) = support::on(&root, &["emaint", "sync"]);
    assert_eq!((rc, out.as_str(), err.as_str()), (0, "", ""));
}

#[test]
fn world_fix_refuses_when_part_of_the_tree_cannot_be_read() {
    let root = world_root("em-world-partial");
    std::os::unix::fs::symlink("nowhere", root.join("var/db/repos/gentoo/dev-libs")).unwrap();
    let before = r(&root, WORLD);
    let (rc, _, err) = support::on(&root, &["emaint", "--fix", "world"]);
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("cannot read"), "{err}");
    assert_eq!(r(&root, WORLD), before);
}
