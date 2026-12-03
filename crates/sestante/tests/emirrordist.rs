//! `emirrordist` on a hand-built repository and distfiles directory. Nothing is fetched.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use portage_binpkg::bytes_hex_digest;

fn snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                out.insert(p.clone(), Vec::new());
                walk(&p, out);
            } else if m.is_symlink() {
                out.insert(
                    p.clone(),
                    fs::read_link(&p)
                        .unwrap()
                        .to_string_lossy()
                        .as_bytes()
                        .to_vec(),
                );
            } else {
                out.insert(p.clone(), fs::read(&p).unwrap());
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(root, &mut m);
    m
}

/// A root with one package whose Manifest names `good.tar` (ok), `bad.tar`
/// and `gone.tar`; returns the root and the distfiles directory.
fn setup(name: &str) -> (PathBuf, PathBuf) {
    let root = support::scratch(name);
    let repo = support::repo(&root, "gentoo");
    support::ebuild(&repo, "app-misc", "pkg-1.0", &[("SLOT", "0")]);
    let sum = |b: &[u8]| bytes_hex_digest(b, "SHA256").unwrap();
    let manifest = format!(
        "DIST good.tar 4 SHA256 {}\nDIST bad.tar 3 SHA256 {}\nDIST gone.tar 2 SHA256 {}\n",
        sum(b"good"),
        sum(b"bad"),
        sum(b"zz"),
    );
    fs::write(repo.join("app-misc/pkg/Manifest"), manifest).unwrap();
    let dist = root.join("mirror");
    fs::create_dir_all(&dist).unwrap();
    fs::write(dist.join("good.tar"), "good").unwrap();
    fs::write(dist.join("bad.tar"), "BAD").unwrap();
    fs::write(dist.join("stray.tar"), "stray").unwrap();
    (root, dist)
}

fn d(dist: &Path) -> String {
    dist.to_str().unwrap().to_string()
}

#[test]
fn dry_run_reports_and_writes_nothing() {
    let (root, dist) = setup("emd-dry");
    let before = snapshot(&root);
    let log = root.join("del.log");
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--delete",
            "--deletion-log",
            log.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("missing gone.tar"), "{out}");
    assert!(out.contains("bad bad.tar: SHA256 differs"), "{out}");
    assert!(out.contains("unused stray.tar"), "{out}");
    assert!(out.contains("1 ok, 1 missing, 1 bad, 1 unused"), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn real_run_with_a_fetch_needed_stops_and_removes_nothing() {
    let (root, dist) = setup("emd-fetch");
    let before = snapshot(&root);
    let (rc, _, err) = support::on(
        &root,
        &["emirrordist", "--delete", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 2);
    assert!(err.contains("fetching is not done"), "{err}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn delete_removes_only_unused_plain_files_and_keeps_the_whitelist() {
    let (root, dist) = setup("emd-delete");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    fs::write(dist.join("keep.tar"), "k").unwrap();
    let wl = root.join("wl");
    fs::write(&wl, "# kept\nkeep.tar\n").unwrap();
    let (log, ok_log) = (root.join("del.log"), root.join("ok.log"));
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--delete",
            "--distfiles",
            &d(&dist),
            "--whitelist-from",
            wl.to_str().unwrap(),
            "--deletion-log",
            log.to_str().unwrap(),
            "--success-log",
            ok_log.to_str().unwrap(),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("deleted stray.tar"), "{out}");
    assert!(!dist.join("stray.tar").exists());
    assert!(dist.join("keep.tar").exists() && dist.join("good.tar").exists());
    assert_eq!(fs::read_to_string(&log).unwrap(), "stray.tar\n");
    assert_eq!(
        fs::read_to_string(&ok_log).unwrap(),
        "bad.tar
gone.tar
good.tar
"
    );
    assert!(!root.join("del.log.emirrordist-tmp").exists());
}

#[test]
fn without_delete_nothing_is_removed() {
    let (root, dist) = setup("emd-nodelete");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    let before = snapshot(&root);
    let (rc, out, _) = support::on(&root, &["emirrordist", "--distfiles", &d(&dist)]);
    assert_eq!(rc, 0);
    assert!(out.contains("unused stray.tar"), "{out}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn recycle_dir_receives_the_file_instead_of_deletion() {
    let (root, dist) = setup("emd-recycle");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    let rec = root.join("recycle");
    fs::create_dir_all(&rec).unwrap();
    let (rc, out, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--delete",
            "--recycle-dir",
            rec.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}");
    assert!(out.contains("recycled stray.tar"), "{out}");
    assert_eq!(fs::read_to_string(rec.join("stray.tar")).unwrap(), "stray");
    assert!(!dist.join("stray.tar").exists());
}

#[test]
fn links_never_leave_the_directory() {
    let (root, dist) = setup("emd-escape");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    let outside = root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("precious"), "x").unwrap();
    std::os::unix::fs::symlink(outside.join("precious"), dist.join("link.tar")).unwrap();
    std::os::unix::fs::symlink(&outside, dist.join("ab")).unwrap();
    let (rc, out, _) = support::on(
        &root,
        &["emirrordist", "--delete", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 0, "{out}");
    assert!(
        !out.contains("link.tar") && !out.contains("precious"),
        "{out}"
    );
    assert!(outside.join("precious").exists());
    assert!(dist.join("link.tar").symlink_metadata().is_ok());
}

#[test]
fn hashed_layout_is_read_and_cleaned() {
    let (root, dist) = setup("emd-hash");
    fs::remove_file(dist.join("good.tar")).unwrap();
    fs::remove_file(dist.join("bad.tar")).unwrap();
    fs::remove_file(dist.join("stray.tar")).unwrap();
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = filename-hash BLAKE2B 4\n",
    )
    .unwrap();
    let sub = |name: &str| -> PathBuf {
        let h = bytes_hex_digest(name.as_bytes(), "BLAKE2B").unwrap();
        let p = dist.join(&h[..1]);
        fs::create_dir_all(&p).unwrap();
        p.join(name)
    };
    fs::write(sub("good.tar"), "good").unwrap();
    fs::write(sub("bad.tar"), "bad").unwrap();
    fs::write(sub("gone.tar"), "zz").unwrap();
    let stray = sub("stray.tar");
    fs::write(&stray, "stray").unwrap();
    // A file straight in the directory is not part of a hashed layout.
    fs::write(dist.join("top.tar"), "t").unwrap();
    let (rc, out, err) = support::on(
        &root,
        &["emirrordist", "--delete", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("3 ok, 0 missing, 0 bad, 1 unused"), "{out}");
    assert!(out.contains("deleted "), "{out}");
    assert!(!stray.exists());
    assert!(dist.join("top.tar").exists());
}

#[test]
fn unsupported_layout_is_refused() {
    let (root, dist) = setup("emd-layout");
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = content-hash SHA512 8:8:8\n",
    )
    .unwrap();
    let before = snapshot(&root);
    let (rc, _, err) = support::on(
        &root,
        &["emirrordist", "--dry-run", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 2);
    assert!(err.contains("not supported"), "{err}");
    assert_eq!(snapshot(&root), before);
}

#[test]
fn json_rows_and_usage_errors() {
    let (root, dist) = setup("emd-json");
    let (rc, out, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--json",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 1);
    assert!(
        out.contains(r#""status":"missing","name":"gone.tar""#),
        "{out}"
    );
    assert!(
        out.lines()
            .last()
            .unwrap()
            .contains(r#""status":"summary""#),
        "{out}"
    );
    let (rc, _, err) = support::on(&root, &["emirrordist", "--dry-run"]);
    assert_eq!(rc, 2);
    assert!(err.contains("--distfiles is needed"), "{err}");
    let (rc, _, _) = support::on(&root, &["emirrordist", "--bogus", "--distfiles", &d(&dist)]);
    assert_eq!(rc, 2);
}

/// `-j/--jobs` runs the same check in parallel: output is identical with one
/// or many jobs.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:47-51`
/// (`--jobs` option) and `MirrorDistTask.py:33-38` (fetch and delete phases
/// run under `TaskScheduler(max_jobs=jobs)`); determinism (sorted rows) is
/// our contract, not the original's.
#[test]
fn jobs_parallel_check_matches_serial_output() {
    let (root, dist) = setup("emd-jobs");
    let (rc1, out1, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--jobs",
            "1",
            "--distfiles",
            &d(&dist),
        ],
    );
    let (rc4, out4, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "-j",
            "4",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!((rc1, rc4), (1, 1), "{out1}{out4}");
    assert_eq!(out1, out4, "parallel check changed the rows");
}

/// A `--jobs` value that is not a positive integer is a usage error.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:47-51`
/// (`type=int`): `many` is argparse's own exit 2. `0` and `-2` are accepted
/// there and handed to `TaskScheduler(max_jobs=...)`, which then schedules
/// nothing, so a run would check zero files and exit 0; refusing them is a
/// decided difference (a silent no-op check is worse than a usage error).
#[test]
fn bad_jobs_value_is_a_usage_error() {
    let (root, dist) = setup("emd-badjobs");
    for jobs in ["many", "0", "-2"] {
        let (rc, _, err) = support::on(
            &root,
            &[
                "emirrordist",
                "--dry-run",
                "--jobs",
                jobs,
                "--distfiles",
                &d(&dist),
            ],
        );
        assert_eq!(rc, 2, "jobs={jobs}: {err}");
        assert!(err.contains("--jobs"), "jobs={jobs}: {err}");
    }
}

/// `--tries` and `--load-average` are validated like the original; with no
/// fetching they change nothing.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:53-64`
/// (`type=int` / `type=float`); honoured by the fetch loop
/// (`FetchTask.py:274-296`), which is owner-gated (plan 09.870 §4 S5).
#[test]
fn tries_and_load_average_are_validated_but_change_no_output() {
    let (root, dist) = setup("emd-tries");
    for bad in [("--tries", "often"), ("--load-average", "high")] {
        let (rc, _, err) = support::on(
            &root,
            &[
                "emirrordist",
                "--dry-run",
                bad.0,
                bad.1,
                "--distfiles",
                &d(&dist),
            ],
        );
        assert_eq!(rc, 2, "{}={}: {err}", bad.0, bad.1);
    }
    let (rc, out_plain, _) = support::on(
        &root,
        &["emirrordist", "--dry-run", "--distfiles", &d(&dist)],
    );
    let (rc2, out_tuned, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--tries",
            "3",
            "--load-average",
            "99.5",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!((rc, rc2), (1, 1));
    assert_eq!(
        out_plain, out_tuned,
        "tries/load-average changed a read-only run"
    );
}

/// `--fetch-log-dir` and `--temp-dir` must be writable directories when
/// given; with no fetching they only gate the run.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:330-337`
/// (`--temp-dir`) and `:404-413` (`--fetch-log-dir`); both are consumed by
/// the fetch flow (`FetchTask.py:445-449`, `:51-58`), which is owner-gated
/// (plan 09.870 §4 S5). Our check reads the mode bits where the original
/// asks `os.access`, so a 0555 directory is refused even for root.
#[test]
fn fetch_log_dir_and_temp_dir_must_be_writable_dirs() {
    let (root, dist) = setup("emd-dirs");
    let missing = root.join("no-such-dir");
    for opt in ["--fetch-log-dir", "--temp-dir"] {
        let (rc, _, err) = support::on(
            &root,
            &[
                "emirrordist",
                "--dry-run",
                opt,
                missing.to_str().unwrap(),
                "--distfiles",
                &d(&dist),
            ],
        );
        assert_eq!(rc, 2, "{opt}: {err}");
        assert!(err.contains(opt), "{opt}: {err}");
    }
    let file = root.join("plain-file");
    fs::write(&file, "x").unwrap();
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--temp-dir",
            file.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 2, "{err}");
    // Real directories pass validation and change nothing without fetching.
    let (fetch_dir, tmp) = (root.join("flogs"), root.join("tmp"));
    fs::create_dir_all(&fetch_dir).unwrap();
    fs::create_dir_all(&tmp).unwrap();
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--fetch-log-dir",
            fetch_dir.to_str().unwrap(),
            "--temp-dir",
            tmp.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("1 ok, 1 missing, 1 bad, 1 unused"), "{out}");
}

/// A directory without any write bit is refused, even though the run might be
/// root and could write into it.
///
/// Decided difference: Portage 3.0.83
/// `lib/portage/_emirrordist/main.py:330-337` asks
/// `os.access(dir, W_OK | X_OK)` on the normalised absolute path, which root
/// passes on a 0555 directory; we look at the permission bits, so the verdict
/// does not depend on the user. ACLs are not consulted either.
#[test]
fn readonly_dir_is_refused() {
    let (root, dist) = setup("emd-ro");
    let ro = root.join("readonly");
    fs::create_dir_all(&ro).unwrap();
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o555)).unwrap();
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--temp-dir",
            ro.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    fs::set_permissions(&ro, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("--temp-dir"), "{err}");
}

/// A file present in `--distfiles-local` is never reported unused and never
/// deleted, like a whitelisted one.
///
/// Source: Portage 3.0.83
/// `lib/portage/_emirrordist/DeletionIterator.py:73-79` (the
/// `distfiles_local` exemption); the copy-from-local fast path
/// (`FetchTask.py:217-222`) is owner-gated with fetching (plan 09.870 §4
/// S5).
#[test]
fn distfiles_local_exempts_from_unused_and_delete() {
    let (root, dist) = setup("emd-local");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    let local = root.join("local");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("stray.tar"), "stray").unwrap();
    let (rc, out, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--delete",
            "--distfiles-local",
            local.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}");
    assert!(!out.contains("stray.tar"), "{out}");
    assert!(dist.join("stray.tar").exists(), "exempt file was deleted");
    assert!(out.contains("0 unused"), "{out}");
    // A missing --distfiles-local is a usage error, like the original.
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--distfiles-local",
            root.join("no-such-local").to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("--distfiles-local"), "{err}");
}

// ---- S1: option and table parity (T7)

/// Runs the real binary (not the in-process entry point) so an environment
/// variable reaches it without leaking into the other parallel tests.
fn on_bin(root: &Path, args: &[&str], envs: &[(&str, &str)]) -> (u8, String, String) {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_sestante"));
    cmd.arg(args[0]).arg("--root").arg(root);
    cmd.args(&args[1..]);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let o = cmd.output().unwrap();
    (
        o.status.code().unwrap_or(-1) as u8,
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

/// `--mirror` is the original's action; without it this port keeps the
/// comparison run (decided difference), so existing invocations still work.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:210-216`
/// (the action), `:457` (required) and plan 09.889 T7.
#[test]
fn mirror_is_the_only_action() {
    let (root, dist) = setup("emd-mirror-action");
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("missing gone.tar"), "{out}");
    assert!(!err.contains("is not an option"), "{err}");
}

/// `--version` answers in the port's own banner, like `eix --version`.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:210`; the
/// banner text is the sestante convention (`eix.rs`), a decided difference.
#[test]
fn version_prints_sestante_version() {
    let (root, _) = setup("emd-version");
    let (rc, out, err) = support::on(&root, &["emirrordist", "--version"]);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        out,
        format!("emirrordist (sestante) {}\n", env!("CARGO_PKG_VERSION"))
    );
}

/// `EMIRRORDIST_DEFAULT_OPTS` is prepended unless `--ignore-default-opts`.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:37-41,256-263`.
#[test]
fn default_opts_env_and_ignore() {
    let (root, dist) = setup("emd-default-opts");
    let before = snapshot(&root);
    let (rc, out, err) = on_bin(
        &root,
        &["emirrordist", "--distfiles", &d(&dist)],
        &[("EMIRRORDIST_DEFAULT_OPTS", "--dry-run")],
    );
    assert_eq!(rc, 1, "env default opts were not applied: {out}{err}");
    assert!(out.contains("1 ok, 1 missing, 1 bad, 1 unused"), "{out}");
    assert_eq!(snapshot(&root), before, "a dry run wrote something");
    let (rc, _, err) = on_bin(
        &root,
        &[
            "emirrordist",
            "--ignore-default-opts",
            "--distfiles",
            &d(&dist),
        ],
        &[("EMIRRORDIST_DEFAULT_OPTS", "--dry-run")],
    );
    assert_eq!(
        rc, 2,
        "env default opts survived --ignore-default-opts: {err}"
    );
    assert!(err.contains("fetching is not done"), "{err}");
}

/// `--distfiles` must be a writable directory, with the original's message.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:339-350`;
/// message captured from the host in `LLM/evidence/09.889/t7-capture.txt`.
#[test]
fn distfiles_must_be_writable() {
    let (root, dist) = setup("emd-distfiles-ro");
    fs::set_permissions(&dist, fs::Permissions::from_mode(0o555)).unwrap();
    let (rc, _, err) = support::on(
        &root,
        &["emirrordist", "--dry-run", "--distfiles", &d(&dist)],
    );
    fs::set_permissions(&dist, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(rc, 2, "{err}");
    assert!(
        err.contains(&format!(
            "--distfiles '{}' is not a writable directory",
            d(&dist)
        )),
        "{err}"
    );
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--distfiles",
            "/no/such/distfiles",
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("is not a writable directory"), "{err}");
}

/// With more than one repository the original demands `--repo`.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:265-277`
/// (`len(prepos) == 2` is the only automatic case); capture in
/// `LLM/evidence/09.889/t7-capture.txt`.
#[test]
fn two_repos_need_an_explicit_repo() {
    let (root, dist) = setup("emd-two-repos");
    support::repo(&root, "other");
    let (rc, _, err) = support::on(
        &root,
        &["emirrordist", "--dry-run", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("--repo option is required"), "{err}");
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--repo",
            "nope",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert!(
        err.contains("Unable to locate repository named 'nope'"),
        "{err}"
    );
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--repo",
            "gentoo",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("missing gone.tar"), "{out}");
}

/// `--config-root` moves where `repos.conf` is read, and
/// `--repositories-configuration` supplies the repository table as text.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:67-74,249-254`.
#[test]
fn config_root_and_repositories_configuration() {
    let (root, dist) = setup("emd-config-root");
    let repo = root.join("var/db/repos/gentoo");
    // A config root with no repos.conf at all: only --repositories-configuration can help.
    let conf = root.join("empty-config");
    fs::create_dir_all(&conf).unwrap();
    let text = format!("[gentoo]\nlocation = {}\n", repo.display());
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--config-root",
            conf.to_str().unwrap(),
            "--repositories-configuration",
            &text,
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 1, "{out}{err}");
    assert!(out.contains("missing gone.tar"), "{out}");
    // --config-root alone reads that root's repos.conf.
    let (rc2, out2, err2) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--config-root",
            root.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc2, 1, "{out2}{err2}");
}

/// `--strict-manifests y` refuses a Manifest line this port cannot read.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:75-80,437-441`
/// (the `strict` feature).
#[test]
fn strict_manifests_fails_on_a_bad_manifest() {
    let (root, dist) = setup("emd-strict");
    let manifest = root.join("var/db/repos/gentoo/app-misc/pkg/Manifest");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("DIST broken.tar 2 NOSUCHHASH deadbeef\n");
    fs::write(&manifest, text).unwrap();
    let (rc, out, err) = support::on(
        &root,
        &["emirrordist", "--dry-run", "--distfiles", &d(&dist)],
    );
    assert_eq!(rc, 1, "non-strict must keep reading: {out}{err}");
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--strict-manifests",
            "y",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("Manifest"), "{err}");
    assert!(err.contains("NOSUCHHASH"), "{err}");
}

/// `--whitelist-from` takes a directory and reads every file below it.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:415-435`
/// (`_recursive_file_list`).
#[test]
fn whitelist_from_directory_form() {
    let (root, dist) = setup("emd-whitelist-dir");
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    fs::write(dist.join("keep.tar"), "k").unwrap();
    let wl = root.join("whitelist.d");
    fs::create_dir_all(&wl).unwrap();
    fs::write(wl.join("00-keep"), "keep.tar\n").unwrap();
    let (rc, out, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--distfiles",
            &d(&dist),
            "--whitelist-from",
            wl.to_str().unwrap(),
        ],
    );
    assert_eq!(rc, 0, "{out}");
    assert!(!out.contains("unused keep.tar"), "{out}");
    assert!(out.contains("1 unused"), "{out}");
}

// ---- S3: deletion and recycle databases (T8)

/// The deletion database format header, as written by the applet.
const DB_HEADER: &str = "# sestante emirrordist db 1";

/// A root whose named files all match, so only `stray.tar` is unused.
fn clean_setup(name: &str) -> (PathBuf, PathBuf) {
    let (root, dist) = setup(name);
    fs::write(dist.join("gone.tar"), "zz").unwrap();
    fs::write(dist.join("bad.tar"), "bad").unwrap();
    (root, dist)
}

/// `--deletion-db`/`--deletion-delay`, `--scheduled-deletion-log` and
/// `--recycle-db` are paired exactly as the original demands.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:99-120,305-328,
/// :396-402`; messages captured in `LLM/evidence/09.889/t7-capture.txt`.
#[test]
fn deletion_db_and_delay_are_required_together() {
    let (root, dist) = clean_setup("emd-db-pairing");
    let db = root.join("deletion.db");
    for (args, needle) in [
        (
            vec!["--delete", "--deletion-db", db.to_str().unwrap()],
            "--deletion-db requires --deletion-delay",
        ),
        (
            vec!["--delete", "--deletion-delay", "5"],
            "--deletion-delay requires --deletion-db",
        ),
        (
            vec![
                "--scheduled-deletion-log",
                root.join("s.log").to_str().unwrap(),
            ],
            "--scheduled-deletion-log requires --deletion-db",
        ),
        (
            vec!["--recycle-db", root.join("r.db").to_str().unwrap()],
            "--recycle-db requires --recycle-dir",
        ),
    ] {
        let dist_s = d(&dist);
        let mut v = vec!["emirrordist", "--dry-run", "--distfiles", &dist_s];
        v.extend(args);
        let (rc, _, err) = support::on(&root, &v);
        assert_eq!(rc, 2, "{needle}: {err}");
        assert!(err.contains(needle), "{needle}: {err}");
    }
}

/// An unused file is recorded once, then deleted only once the delay passed.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/DeletionIterator.py:
/// :87-110` (`deletion_entry + deletion_delay <= start_time`), `main.py:99-120`.
#[test]
fn unused_file_is_scheduled_then_deleted_after_the_delay() {
    let (root, dist) = clean_setup("emd-schedule");
    let db = root.join("deletion.db");
    let run = |now: &str| {
        support::on(
            &root,
            &[
                "emirrordist",
                "--delete",
                "--deletion-db",
                db.to_str().unwrap(),
                "--deletion-delay",
                "60",
                "--now",
                now,
                "--distfiles",
                &d(&dist),
            ],
        )
    };
    let (rc, out, err) = run("1000");
    assert_eq!(rc, 0, "{out}{err}");
    assert!(dist.join("stray.tar").exists(), "scheduled too early");
    assert!(out.contains("scheduled stray.tar"), "{out}");
    assert_eq!(
        fs::read_to_string(&db).unwrap(),
        format!("{DB_HEADER}\nstray.tar\t1000\n")
    );
    let (rc, out, _) = run("1059");
    assert_eq!(rc, 0, "{out}");
    assert!(dist.join("stray.tar").exists());
    assert!(!out.contains("deleted stray.tar"), "{out}");
    let (rc, out, err) = run("1060");
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        !dist.join("stray.tar").exists(),
        "delay elapsed, still there"
    );
    assert!(out.contains("deleted stray.tar"), "{out}");
    assert_eq!(fs::read_to_string(&db).unwrap(), format!("{DB_HEADER}\n"));
}

/// A file that becomes wanted again is dropped from the deletion database.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/DeletionIterator.py:73-85`
/// (the wanted branch deletes the row).
#[test]
fn a_file_that_is_wanted_again_leaves_the_db() {
    let (root, dist) = clean_setup("emd-db-wanted");
    let db = root.join("deletion.db");
    let base = [
        "emirrordist",
        "--delete",
        "--deletion-db",
        db.to_str().unwrap(),
        "--deletion-delay",
        "60",
        "--distfiles",
        &d(&dist),
    ];
    let (rc, _, err) = support::on(&root, &[base.as_slice(), &["--now", "1000"]].concat());
    assert_eq!(rc, 0, "{err}");
    assert!(fs::read_to_string(&db).unwrap().contains("stray.tar\t1000"));
    let wl = root.join("wl");
    fs::write(&wl, "stray.tar\n").unwrap();
    let (rc, out, err) = support::on(
        &root,
        &[
            base.as_slice(),
            &["--now", "1001", "--whitelist-from", wl.to_str().unwrap()],
        ]
        .concat(),
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(fs::read_to_string(&db).unwrap(), format!("{DB_HEADER}\n"));
    assert!(dist.join("stray.tar").exists());
}

/// Files in the recycle directory expire from it after the recycle delay,
/// and nothing outside that directory is touched.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/MirrorDistTask.py:80-137`
/// (`r_time + r_deletion_delay < start_time`), `main.py:162-175`.
#[test]
fn recycle_dir_move_expires_after_recycle_deletion_delay() {
    let (root, dist) = clean_setup("emd-recycle-expiry");
    let rec = root.join("recycle");
    fs::create_dir_all(&rec).unwrap();
    fs::write(rec.join("old.tar"), "x").unwrap();
    let db = root.join("recycle.db");
    let run = |now: &str| {
        support::on(
            &root,
            &[
                "emirrordist",
                "--recycle-dir",
                rec.to_str().unwrap(),
                "--recycle-db",
                db.to_str().unwrap(),
                "--now",
                now,
                "--distfiles",
                &d(&dist),
            ],
        )
    };
    let (rc, _, err) = run("0");
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        fs::read_to_string(&db).unwrap(),
        format!("{DB_HEADER}\nold.tar\t1 0\n")
    );
    // The default is 60 days; the original expires only strictly after it.
    let (rc, _, err) = run("5184000");
    assert_eq!(rc, 0, "{err}");
    assert!(rec.join("old.tar").exists(), "deleted at the boundary");
    let (rc, _, err) = run("5184001");
    assert_eq!(rc, 0, "{err}");
    assert!(!rec.join("old.tar").exists(), "expiry did not unlink");
    assert_eq!(fs::read_to_string(&db).unwrap(), format!("{DB_HEADER}\n"));
    assert!(dist.join("stray.tar").exists(), "outside the recycle dir");
}

/// `--distfiles-db` records the cpv that owns each distfile.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:60-67`
/// (`distfiles_db[distfile] = str(cpv)`).
#[test]
fn distfiles_db_maps_each_name_to_its_cpv() {
    let (root, dist) = clean_setup("emd-distfiles-db");
    let db = root.join("distfiles.db");
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--distfiles-db",
            db.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(
        fs::read_to_string(&db).unwrap(),
        format!(
            "{DB_HEADER}\nbad.tar\tapp-misc/pkg-1.0\ngone.tar\tapp-misc/pkg-1.0\n\
             good.tar\tapp-misc/pkg-1.0\n"
        )
    );
}

/// The scheduled-deletion log groups names by the day they expire.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/MirrorDistTask.py:139-176`
/// (`timestamp + deletion_delay`, `%Y-%m-%d`, `write_atomic`).
#[test]
fn scheduled_deletion_log_is_atomic() {
    let (root, dist) = clean_setup("emd-sched-log");
    let db = root.join("deletion.db");
    let log = root.join("scheduled.log");
    let distfiles_db = root.join("distfiles.db");
    let args = [
        "emirrordist",
        "--delete",
        "--deletion-db",
        db.to_str().unwrap(),
        "--deletion-delay",
        "86400",
        "--scheduled-deletion-log",
        log.to_str().unwrap(),
        "--distfiles-db",
        distfiles_db.to_str().unwrap(),
        "--now",
        "0",
        "--distfiles",
        &d(&dist),
    ];
    let (rc, out, err) = support::on(&root, &args);
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        // An unused file was never a named distfile, so the cpv lookup
        // says "unknown" (Config.py:92-120).
        "1970-01-02\n\tstray.tar\tunknown\n"
    );
    assert!(!root.join("scheduled.log.emirrordist-tmp").exists());
    assert!(dist.join("stray.tar").exists());
}

/// A dry run opens the database read-only: nothing is created or expired.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/Config.py:145-176`
/// (`_open_shelve`, dry-run flag `r` and a volatile dict).
#[test]
fn dry_run_never_writes_the_db() {
    let (root, dist) = clean_setup("emd-db-dry");
    let db = root.join("deletion.db");
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--delete",
            "--deletion-db",
            db.to_str().unwrap(),
            "--deletion-delay",
            "60",
            "--now",
            "5000",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{err}");
    assert!(!db.exists(), "a dry run created the database");
    // An existing row past its delay is not consumed either.
    fs::write(&db, format!("{DB_HEADER}\nstray.tar\t1000\n")).unwrap();
    let before = fs::read(&db).unwrap();
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--delete",
            "--deletion-db",
            db.to_str().unwrap(),
            "--deletion-delay",
            "60",
            "--now",
            "5000",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(dist.join("stray.tar").exists(), "a dry run deleted a file");
    assert_eq!(fs::read(&db).unwrap(), before);
}

/// A file that is not this format is refused untouched, never read as empty.
///
/// Decided difference D3: a new line-oriented file, not a Python `shelve`.
#[test]
fn db_refuses_a_foreign_file() {
    let (root, dist) = clean_setup("emd-db-foreign");
    let db = root.join("deletion.db");
    let foreign = b"\x00\x01 not a sestante database\n";
    fs::write(&db, foreign).unwrap();
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--delete",
            "--deletion-db",
            db.to_str().unwrap(),
            "--deletion-delay",
            "60",
            "--now",
            "0",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains(db.to_str().unwrap()), "{err}");
    assert!(err.contains("not a sestante emirrordist database"), "{err}");
    assert_eq!(fs::read(&db).unwrap(), foreign);
}

// ---- S4: logs, -v levels and summary counters (T9)

/// With a distfiles database the failure log is `cpv<TAB>file<TAB>msg`;
/// without one it keeps the bare-name form (a decided difference).
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/Config.py:122-143`
/// (`_open_log`, tab-delimited) and `FetchTask.py:77,269`.
#[test]
fn failure_log_lines_carry_the_cpv() {
    let (root, dist) = setup("emd-failure-log");
    let with_db = root.join("fail-cpv.log");
    let db = root.join("distfiles.db");
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--failure-log",
            with_db.to_str().unwrap(),
            "--distfiles-db",
            db.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert_eq!(
        fs::read_to_string(&with_db).unwrap(),
        "app-misc/pkg-1.0\tbad.tar\tSHA256 differs from the Manifest\n\
         app-misc/pkg-1.0\tgone.tar\tmissing\n"
    );
    let bare = root.join("fail-bare.log");
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--failure-log",
            bare.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert_eq!(fs::read_to_string(&bare).unwrap(), "bad.tar\ngone.tar\n");
}

/// `-v` adds stderr detail and `-vv` more; stdout does not change.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:29-35` and
/// `:452-454` (each `-v` lowers the logging level by 10).
#[test]
fn v_levels_on_stderr() {
    let (root, dist) = setup("emd-verbose");
    let plain = support::on(
        &root,
        &["emirrordist", "--dry-run", "--distfiles", &d(&dist)],
    );
    let v1 = support::on(
        &root,
        &["emirrordist", "-v", "--dry-run", "--distfiles", &d(&dist)],
    );
    let v2 = support::on(
        &root,
        &["emirrordist", "-vv", "--dry-run", "--distfiles", &d(&dist)],
    );
    assert_eq!(plain.1, v1.1, "stdout changed at -v");
    assert_eq!(plain.1, v2.1, "stdout changed at -vv");
    assert!(v1.2.contains("missing gone.tar"), "{}", v1.2);
    assert!(v2.2.lines().count() > v1.2.lines().count(), "{}", v2.2);
}

/// The `-v` summary carries the original's five counters.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/MirrorDistTask.py:178-191`.
#[test]
fn summary_counters_match_the_original() {
    let (root, dist) = clean_setup("emd-counters");
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "-v",
            "--delete",
            "--now",
            "0",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    for line in [
        "failed to fetch 0 files",
        "deleted 1 files",
        "deletion of 0 files scheduled",
        "added 0 files",
        "added 0 bytes total",
    ] {
        assert!(err.contains(line), "{line}: {err}");
    }
}

/// `--verify-existing-digest` is accepted and changes nothing: an existing
/// distfile is always verified.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:134-145`;
/// our always-on verification is a decided difference.
#[test]
fn verify_existing_digest_is_accepted_and_always_done() {
    let (root, dist) = setup("emd-verify-existing");
    let plain = support::on(
        &root,
        &["emirrordist", "--dry-run", "--distfiles", &d(&dist)],
    );
    let flagged = support::on(
        &root,
        &[
            "emirrordist",
            "--dry-run",
            "--verify-existing-digest",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!((plain.0, flagged.0), (1, 1));
    assert_eq!(plain.1, flagged.1);
    assert!(
        flagged.1.contains("bad bad.tar: SHA256 differs"),
        "{}",
        flagged.1
    );
}
