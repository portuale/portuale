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
            "--mirror",
            "--dry-run",
            "--delete",
            "--deletion-log",
            log.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("missing gone.tar"), "{out}");
    assert!(out.contains("bad bad.tar: SHA256 differs"), "{out}");
    assert!(out.contains("unused stray.tar"), "{out}");
    assert!(out.contains("1 ok, 1 missing, 1 bad, 1 unused"), "{out}");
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
            "--mirror",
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
    let (rc, out, _) = support::on(
        &root,
        &["emirrordist", "--mirror", "--distfiles", &d(&dist)],
    );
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
            "--mirror",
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
        &[
            "emirrordist",
            "--mirror",
            "--delete",
            "--distfiles",
            &d(&dist),
        ],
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
        &[
            "emirrordist",
            "--mirror",
            "--delete",
            "--distfiles",
            &d(&dist),
        ],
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
        "[structure]\n0 = no-such-structure\n",
    )
    .unwrap();
    let before = snapshot(&root);
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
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
            "--mirror",
            "--json",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}");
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
            "--mirror",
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
            "--mirror",
            "--dry-run",
            "-j",
            "4",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!((rc1, rc4), (0, 0), "{out1}{out4}");
    assert_eq!(out1, out4, "parallel check changed the rows");
}

/// A large distfile is checked without holding it in memory: the check streams
/// it through the 64 KiB verifier.
#[test]
fn check_streams_a_large_file() {
    const SIZE: u64 = 512 * 1024 * 1024;
    const SHA256_OF_ZEROS: &str =
        "9acca8e8c22201155389f65abbf6bc9723edc7384ead80503839f49dcc56d767";
    if !Path::new("/usr/bin/time").is_file() {
        eprintln!("skip check_streams_a_large_file: /usr/bin/time is not installed");
        return;
    }
    let root = support::scratch("emd-stream");
    let repo = support::repo(&root, "gentoo");
    support::ebuild(&repo, "app-misc", "pkg-1.0", &[("SLOT", "0")]);
    let dist = root.join("mirror");
    fs::create_dir_all(&dist).unwrap();
    let file = fs::File::create(dist.join("big.tar")).unwrap();
    file.set_len(SIZE).unwrap();
    drop(file);
    fs::write(
        repo.join("app-misc/pkg/Manifest"),
        format!("DIST big.tar {SIZE} SHA256 {SHA256_OF_ZEROS}\n"),
    )
    .unwrap();
    let run = std::process::Command::new("/usr/bin/time")
        .arg("-f")
        .arg("%M")
        .arg(env!("CARGO_BIN_EXE_sestante"))
        .arg("emirrordist")
        .arg("--root")
        .arg(&root)
        .arg("--mirror")
        .arg("--dry-run")
        .arg("--distfiles")
        .arg(&dist)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&run.stdout);
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{out}{err}");
    assert!(out.contains("1 ok"), "{out}{err}");
    let peak_kib: u64 = err
        .lines()
        .rev()
        .find_map(|l| l.trim().parse().ok())
        .unwrap_or_else(|| panic!("no peak RSS from /usr/bin/time: {err}"));
    eprintln!("check_streams_a_large_file peak RSS: {peak_kib} KiB");
    assert!(peak_kib < 128 * 1024, "the check used {peak_kib} KiB");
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
                "--mirror",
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
                "--mirror",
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
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
    );
    let (rc2, out_tuned, _) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--tries",
            "3",
            "--load-average",
            "99.5",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!((rc, rc2), (0, 0));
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
                "--mirror",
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
            "--mirror",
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
            "--mirror",
            "--dry-run",
            "--fetch-log-dir",
            fetch_dir.to_str().unwrap(),
            "--temp-dir",
            tmp.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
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
            "--mirror",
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
            "--mirror",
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
            "--mirror",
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

/// Without `--mirror` (and without `--version`/`--help`) the run is a usage
/// error, like the original's `No action specified`.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:457-459`
/// (`parser.error("No action specified")`, after the option validation);
/// capture `LLM/evidence/09.968/t2-action.txt`.
#[test]
fn no_action_is_a_usage_error() {
    let (root, dist) = setup("emd-no-action");
    let (rc, out, err) = support::on(&root, &["emirrordist", "--distfiles", &d(&dist)]);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(err.contains("No action specified"), "{err}");
    assert!(err.contains("usage: emirrordist"), "{err}");
}

/// `--mirror` is the original's only action; without it the run is a usage
/// error, as `main.py:457-459` raises `No action specified` after the option
/// validation.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:210-216`
/// (the action), `:457-459` (required).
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
    // The mirror action is accepted; a dry run only reports what it would do.
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("missing gone.tar"), "{out}");
    assert!(!err.contains("is not an option"), "{err}");
}

/// A stray positional word is refused, though the original ignores one
/// (`parse_known_args`). Decided difference: a word the port cannot place is
/// more likely a mistake than an option the user meant to be ignored.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:229`
/// (`parse_known_args`); capture `LLM/evidence/09.968/t2-action.txt`
/// (`--mirror stray-word` exits 0 there).
#[test]
fn stray_positional_is_refused() {
    let (root, dist) = setup("emd-stray-word");
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &d(&dist),
            "stray-word",
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("no arguments are taken"), "{err}");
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
        &["emirrordist", "--mirror", "--distfiles", &d(&dist)],
        &[("EMIRRORDIST_DEFAULT_OPTS", "--dry-run")],
    );
    assert_eq!(rc, 0, "env default opts were not applied: {out}{err}");
    assert!(err.contains("dry-run: fetch 'gone.tar'"), "{err}");
    assert!(out.contains("1 ok, 1 missing, 1 bad, 1 unused"), "{out}");
    assert_eq!(snapshot(&root), before, "a dry run wrote something");
    let (rc, out, err) = on_bin(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--ignore-default-opts",
            "--distfiles",
            &d(&dist),
        ],
        &[("EMIRRORDIST_DEFAULT_OPTS", "--dry-run")],
    );
    assert_eq!(
        rc, 0,
        "env default opts survived --ignore-default-opts: {out}{err}"
    );
    assert!(!err.contains("dry-run:"), "{err}");
    assert!(out.contains("skipped gone.tar"), "{out}");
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
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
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
            "--mirror",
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
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("--repo option is required"), "{err}");
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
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
            "--mirror",
            "--dry-run",
            "--repo",
            "gentoo",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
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
            "--mirror",
            "--dry-run",
            "--config-root",
            conf.to_str().unwrap(),
            "--repositories-configuration",
            &text,
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("missing gone.tar"), "{out}");
    // --config-root alone reads that root's repos.conf.
    let (rc2, out2, err2) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--config-root",
            root.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc2, 0, "{out2}{err2}");
}

/// Runs the dry-run mirror with `--strict-manifests <flag>`, or without the
/// option for `None`.
fn run_strict(root: &Path, dist: &Path, flag: Option<&str>) -> (u8, String, String) {
    let dir = d(dist);
    let mut args = vec!["emirrordist", "--mirror", "--dry-run"];
    if let Some(f) = flag {
        args.extend(["--strict-manifests", f]);
    }
    args.extend(["--distfiles", dir.as_str()]);
    support::on(root, &args)
}

/// `--strict-manifests y` refuses a DIST line with an unknown digest name;
/// `n` (and the default) keeps the line and the absent file is reported
/// missing.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:75-80,437-441`
/// (the `strict` feature). The original never consults it while mirroring: it
/// keeps `NOSUCHHASH` and writes `app-misc/pkg-1.0<TAB>broken.tar<TAB>incomplete
/// digests: NOSUCHHASH size` to the failure log, rc 0, under both `y` and `n`
/// (`LLM/evidence/09.968/t3-strict.txt`). Refusing the line is a decided
/// difference: the digest cannot be checked, so the port will not mirror it.
#[test]
fn strict_manifests_unknown_digest() {
    let (root, dist) = setup("emd-strict-unknown");
    let manifest = root.join("var/db/repos/gentoo/app-misc/pkg/Manifest");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("DIST broken.tar 1 NOSUCHHASH deadbeef\n");
    fs::write(&manifest, text).unwrap();
    for flag in [None, Some("n")] {
        let (rc, out, err) = run_strict(&root, &dist, flag);
        assert_eq!(rc, 0, "{flag:?}: {out}{err}");
        assert!(out.contains("missing broken.tar"), "{flag:?}: {out}");
        assert!(out.contains("1 ok, 2 missing, 1 bad, 1 unused"), "{out}");
    }
    let (rc, _, err) = run_strict(&root, &dist, Some("y"));
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("unknown digest NOSUCHHASH"), "{err}");
    assert!(err.contains("(strict manifests)"), "{err}");
}

/// `--strict-manifests y` refuses a DIST line whose size is not a number;
/// `n` (and the default) drops the line and the file is reported missing.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:75-80,437-441`
/// (the `strict` feature). The original's Manifest parser's regex does not
/// match the line at all, so the run reports `digest entry missing` in the
/// failure log, rc 0, under both `y` and `n`
/// (`LLM/evidence/09.968/t3-strict.txt`). Refusing the line is a decided
/// difference: the port cannot tell which file the line meant. Without the
/// option the port drops the line and never learns the name (it reads names
/// from the Manifest, not `SRC_URI`), so nothing is reported for `broken.tar`.
#[test]
fn strict_manifests_malformed_line() {
    let (root, dist) = setup("emd-strict-malformed");
    let manifest = root.join("var/db/repos/gentoo/app-misc/pkg/Manifest");
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str("DIST broken.tar SHA256 deadbeef\n");
    fs::write(&manifest, text).unwrap();
    for flag in [None, Some("n")] {
        let (rc, out, err) = run_strict(&root, &dist, flag);
        assert_eq!(rc, 0, "{flag:?}: {out}{err}");
        assert!(!out.contains("broken.tar"), "{flag:?}: {out}");
        assert!(out.contains("1 ok, 1 missing, 1 bad, 1 unused"), "{out}");
    }
    let (rc, _, err) = run_strict(&root, &dist, Some("y"));
    assert_eq!(rc, 2, "{err}");
    assert!(err.contains("unreadable DIST line"), "{err}");
    assert!(err.contains("(strict manifests)"), "{err}");
}

/// A name listed twice with different sizes uses the first line here.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:75-80,437-441`
/// (the `strict` feature). The original's parser merges the two lines, the
/// last size and digest winning, so it accepts `dup.tar`; `y` and `n` behave
/// identically (`LLM/evidence/09.968/t3-strict.txt`). The port keeps the first
/// line and reports the size mismatch: a Manifest that contradicts itself is
/// invalid, and reporting it is safer than silently choosing either line
/// (decided difference, `emirrordist.md`).
#[test]
fn strict_manifests_duplicate_name() {
    let (root, dist) = setup("emd-strict-duplicate");
    let manifest = root.join("var/db/repos/gentoo/app-misc/pkg/Manifest");
    let sum = |b: &[u8]| bytes_hex_digest(b, "SHA256").unwrap();
    let mut text = fs::read_to_string(&manifest).unwrap();
    text.push_str(&format!(
        "DIST dup.tar 2 SHA256 {}\nDIST dup.tar 3 SHA256 {}\n",
        sum(b"aa"),
        sum(b"bbb")
    ));
    fs::write(&manifest, text).unwrap();
    fs::write(dist.join("dup.tar"), "bbb").unwrap();
    for flag in [None, Some("n"), Some("y")] {
        let (rc, out, err) = run_strict(&root, &dist, flag);
        assert_eq!(rc, 0, "{flag:?}: {out}{err}");
        assert!(
            out.contains("bad dup.tar: size 3 but the Manifest says 2"),
            "{flag:?}: {out}"
        );
        assert!(out.contains("1 ok, 1 missing, 2 bad, 1 unused"), "{out}");
    }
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
            "--mirror",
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
        let mut v = vec![
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &dist_s,
        ];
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
                "--mirror",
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
        "--mirror",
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
                "--mirror",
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
/// The port fills the map during the Manifest scan, before any fetch, where
/// the original writes a name only when its fetch starts. The scan already
/// knows the owner and writing it earlier loses nothing, so it is a decided
/// difference: the map and the logs are complete even for files never fetched.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:60-67`
/// (`distfiles_db[distfile] = str(cpv)` inside `_start`).
#[test]
fn distfiles_db_maps_each_name_to_its_cpv() {
    let (root, dist) = clean_setup("emd-distfiles-db");
    let db = root.join("distfiles.db");
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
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
        "--mirror",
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
            "--mirror",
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
            "--mirror",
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
            "--mirror",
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
/// The line comes from a fetch that failed; a file with no fetchable URI is
/// skipped silently, as the original's `FetchIterator` does, and leaves no
/// line.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/Config.py:122-143`
/// (`_open_log`, tab-delimited) and `FetchTask.py:77,269`.
#[test]
fn failure_log_lines_carry_the_cpv() {
    let (root, dist, src, stub, wget_log) = one_file("emd-failure-log", "https://x/f.tar", "fail");
    let with_db = root.join("fail-cpv.log");
    let db = root.join("distfiles.db");
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--failure-log",
            with_db.to_str().unwrap(),
            "--distfiles-db",
            db.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &wget_log,
        &src,
        "fail",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(
        fs::read_to_string(&with_db).unwrap(),
        "app-misc/pkg-1.0\tf.tar\tfetch failed: all uris failed\n"
    );
    let (root, dist, src, stub, wget_log) =
        one_file("emd-failure-log-bare", "https://x/f.tar", "fail");
    let bare = root.join("fail-bare.log");
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--failure-log",
            bare.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &wget_log,
        &src,
        "fail",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(fs::read_to_string(&bare).unwrap(), "f.tar\n");
}

/// Without `--distfiles-db` the success and deletion logs keep the bare file
/// name, one per line, instead of the original's tab-delimited row.
///
/// The original always writes `cpv<TAB>file<TAB>msg` (`Config.py:122-143`;
/// `FetchTask.py:159` for success, `DeletionTask.py:128` for deletion), because
/// both tasks hold the cpv. The port has it only when the user asks for
/// `--distfiles-db`, so without one it writes the name alone rather than
/// inventing a database or a cpv: a decided difference.
#[test]
fn success_and_deletion_logs_without_a_db_carry_bare_names() {
    let (root, dist) = setup("emd-logs-bare");
    let ok_log = root.join("ok.log");
    let del_log = root.join("del.log");
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--delete",
            "--success-log",
            ok_log.to_str().unwrap(),
            "--deletion-log",
            del_log.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(fs::read_to_string(&ok_log).unwrap(), "good.tar\n");
    assert_eq!(fs::read_to_string(&del_log).unwrap(), "stray.tar\n");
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
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
    );
    let v1 = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "-v",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
    );
    let v2 = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "-vv",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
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
            "--mirror",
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
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
    );
    let flagged = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--verify-existing-digest",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!((plain.0, flagged.0), (0, 0));
    assert_eq!(plain.1, flagged.1);
    assert!(
        flagged.1.contains("bad bad.tar: SHA256 differs"),
        "{}",
        flagged.1
    );
}

// ---- S5: fetching (T10)

use std::os::unix::fs::MetadataExt;
use std::process::Command;

/// A stub `wget` in its own directory; `mode` selects its behaviour.
fn stub_wget(dir: &Path, mode: &str) {
    fs::create_dir_all(dir).unwrap();
    let script = format!(
        "#!/bin/sh\n\
         printf '%s\\n' \"$*\" >> \"$EMD_LOG\"\n\
         out=\"\"; prev=\"\"; uri=\"\"\n\
         for a in \"$@\"; do\n\
           if [ \"$prev\" = \"-O\" ]; then out=\"$a\"; fi\n\
           prev=\"$a\"; uri=\"$a\"\n\
         done\n\
         name=$(basename \"$uri\")\n\
         case \"{mode}\" in\n\
           fail) exit 1 ;;\n\
           corrupt) printf 'HELLO' > \"$out\"; exit 0 ;;\n\
           noise) printf 'wget-noise\\n'; exit 1 ;;\n\
           wait) : > \"$EMD_MARKERS/$name.marker\"\n\
                 i=0; n=0\n\
                 while [ \"$i\" -lt 100 ]; do\n\
                   n=$(ls \"$EMD_MARKERS\" 2>/dev/null | wc -l)\n\
                   [ \"$n\" -ge 2 ] && break\n\
                   sleep 0.1; i=$((i+1))\n\
                 done\n\
                 [ \"$n\" -ge 2 ] || exit 1\n\
                 cp \"$EMD_SRC/$name\" \"$out\"; exit 0 ;;\n\
           *) cp \"$EMD_SRC/$name\" \"$out\" ;;\n\
         esac\n"
    );
    let p = dir.join("wget");
    support::write_exec(&p, script);
}

/// A root with one package whose Manifest names `files` and whose SRC_URI
/// is `src_uri`; returns root, distfiles dir and the stub source dir.
fn fetch_root(
    name: &str,
    src_uri: &str,
    restrict: &str,
    files: &[(&str, &[u8])],
) -> (PathBuf, PathBuf, PathBuf) {
    let root = support::scratch(name);
    let repo = support::repo(&root, "gentoo");
    support::ebuild(
        &repo,
        "app-misc",
        "pkg-1.0",
        &[
            ("SLOT", "0"),
            ("SRC_URI", src_uri),
            ("RESTRICT", restrict),
            ("USE", ""),
        ],
    );
    let mut manifest = String::new();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    for (file, bytes) in files {
        manifest.push_str(&format!(
            "DIST {file} {} SHA256 {}\n",
            bytes.len(),
            bytes_hex_digest(bytes, "SHA256").unwrap()
        ));
        fs::write(src.join(file), bytes).unwrap();
    }
    fs::write(repo.join("app-misc/pkg/Manifest"), manifest).unwrap();
    let dist = root.join("mirror");
    fs::create_dir_all(&dist).unwrap();
    (root, dist, src)
}

/// Runs the binary with the stub directory first on PATH.
#[allow(clippy::too_many_arguments)]
fn with_stub(
    root: &Path,
    args: &[&str],
    stub: &Path,
    log: &Path,
    src: &Path,
    mode: &str,
    markers: &Path,
) -> (u8, String, String) {
    let path = format!(
        "{}:{}",
        stub.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let envs = vec![
        ("PATH".to_string(), path),
        ("EMD_LOG".to_string(), log.display().to_string()),
        ("EMD_SRC".to_string(), src.display().to_string()),
        ("EMD_MODE".to_string(), mode.to_string()),
        ("EMD_MARKERS".to_string(), markers.display().to_string()),
    ];
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sestante"));
    cmd.arg(args[0]).arg("--root").arg(root).args(&args[1..]);
    for (k, v) in &envs {
        cmd.env(k, v);
    }
    let o = cmd.output().unwrap();
    (
        o.status.code().unwrap_or(-1) as u8,
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

/// A fixture for the common single-file fetch case.
fn one_file(
    name: &str,
    src_uri: &str,
    mode: &str,
) -> (PathBuf, PathBuf, PathBuf, PathBuf, PathBuf) {
    let (root, dist, src) = fetch_root(name, src_uri, "", &[("f.tar", b"hello")]);
    let stub = root.join("stub");
    stub_wget(&stub, mode);
    let log = root.join("wget.log");
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    (root, dist, src, stub, log)
}

/// A missing distfile is fetched with the emirrordist `wget` line.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:26-28`
/// (the command) and `:444-485` (temp file, direct spawn, merged output).
#[test]
fn missing_file_is_fetched_with_the_emirrordist_wget_line() {
    let (root, dist, src, stub, log) =
        one_file("emd-fetch-one", "https://example.test/f.tar", "ok");
    let (rc, out, err) = with_stub(
        &root,
        &["emirrordist", "--mirror", "--distfiles", &d(&dist)],
        &stub,
        &log,
        &src,
        "ok",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(fs::read_to_string(dist.join("f.tar")).unwrap(), "hello");
    let line = fs::read_to_string(&log).unwrap();
    for part in [
        "-c -v -t 1 --passive-ftp --no-check-certificate --timeout=60",
        "-U Portage (Gentoo, gentoo.org) emirrordist",
        "-O ",
        "https://example.test/f.tar",
    ] {
        assert!(line.contains(part), "{part}: {line}");
    }
    assert!(line.contains("._emirrordist_fetch_."), "{line}");
    let leftovers: Vec<_> = fs::read_dir(&dist)
        .unwrap()
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("._emirrordist_fetch_")
        })
        .collect();
    assert!(leftovers.is_empty(), "temp file left behind");
}

/// `--distfiles-local` is copied before any network access.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:214-226`.
#[test]
fn distfiles_local_is_copied_first() {
    let (root, dist, src, stub, log) = one_file("emd-fetch-local", "https://x/f.tar", "fail");
    let local = root.join("local");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("f.tar"), "hello").unwrap();
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--distfiles-local",
            local.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "fail",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(fs::read_to_string(dist.join("f.tar")).unwrap(), "hello");
    assert!(!log.exists(), "the network was used: {:?}", fs::read(&log));
}

/// A copy in `--recycle-dir` is tried before the network.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:223-226`.
#[test]
fn recycle_dir_copy_before_network() {
    let (root, dist, src, stub, log) = one_file("emd-fetch-recycle", "https://x/f.tar", "fail");
    let rec = root.join("recycle");
    fs::create_dir_all(&rec).unwrap();
    fs::write(rec.join("f.tar"), "hello").unwrap();
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--recycle-dir",
            rec.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "fail",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert_eq!(fs::read_to_string(dist.join("f.tar")).unwrap(), "hello");
    assert!(!log.exists(), "the network was used");
}

/// `mirror://` candidates are tried in the injected (seeded) order and a
/// mirror group comes before the primaries.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:230-252`
/// (reversed stacks, random pop); the seed is ours so the test is
/// deterministic.
#[test]
fn mirror_uris_are_tried_in_the_injected_random_order() {
    let (root, dist, src) = fetch_root(
        "emd-fetch-mirror",
        "mirror://gentoo/f.tar https://primary/f.tar",
        "",
        &[("f.tar", b"hello")],
    );
    fs::write(
        root.join("var/db/repos/gentoo/profiles/thirdpartymirrors"),
        "gentoo https://one/ https://two/\n",
    )
    .unwrap();
    let stub = root.join("stub");
    stub_wget(&stub, "fail");
    let log = root.join("wget.log");
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let run = || {
        with_stub(
            &root,
            &[
                "emirrordist",
                "--mirror",
                "--seed",
                "7",
                "--tries",
                "3",
                "--distfiles",
                &d(&dist),
            ],
            &stub,
            &log,
            &src,
            "fail",
            &markers,
        )
    };
    run();
    let uris = |log: &Path| -> Vec<String> {
        fs::read_to_string(log)
            .unwrap()
            .lines()
            .map(|l| l.rsplit(' ').next().unwrap().to_string())
            .collect()
    };
    let first = uris(&log);
    fs::remove_file(&log).unwrap();
    run();
    let second = uris(&log);
    assert_eq!(first, second, "the seeded order changed between runs");
    assert_eq!(first.len(), 3, "{first:?}");
    assert!(
        first[..2].iter().any(|l| l.ends_with("https://one/f.tar"))
            && first[..2].iter().any(|l| l.ends_with("https://two/f.tar")),
        "{first:?}"
    );
    assert!(first[2].ends_with("https://primary/f.tar"), "{first:?}");
}

/// The attempt order equals the captured `_next_uri` one, and `--tries 0`
/// stays unlimited as a decided difference.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:274-296`;
/// capture `LLM/evidence/09.968/t5-tries.txt`, quirk Q37.
#[test]
fn tries_limit_stops_the_loop() {
    let (root, dist, src) = fetch_root(
        "emd-fetch-tries",
        "http://127.0.0.1:9/p1/f.tar mirror://g1/f.tar \
         http://127.0.0.1:9/p2/f.tar mirror://g2/f.tar",
        "",
        &[("f.tar", b"hello")],
    );
    fs::write(
        root.join("var/db/repos/gentoo/profiles/thirdpartymirrors"),
        "g1 http://127.0.0.1:9/g1/\ng2 http://127.0.0.1:9/g2/\n",
    )
    .unwrap();
    let stub = root.join("stub");
    stub_wget(&stub, "fail");
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let g1 = "http://127.0.0.1:9/g1/f.tar";
    let g2 = "http://127.0.0.1:9/g2/f.tar";
    let p1 = "http://127.0.0.1:9/p1/f.tar";
    let p2 = "http://127.0.0.1:9/p2/f.tar";
    for (tries, want) in [
        ("1", vec![g1, p1, p2]),
        ("2", vec![g1, p1, p2]),
        ("3", vec![g1, g2, p1, p2]),
        ("10", vec![g1, g2, p1, p2]),
        ("0", vec![g1, g2, p1, p2]),
    ] {
        let log = root.join(format!("wget-{tries}.log"));
        let (rc, out, err) = with_stub(
            &root,
            &[
                "emirrordist",
                "--mirror",
                "--tries",
                tries,
                "--distfiles",
                &d(&dist),
            ],
            &stub,
            &log,
            &src,
            "fail",
            &markers,
        );
        assert_eq!(rc, 0, "{out}{err}");
        let text = fs::read_to_string(&log).unwrap();
        let got: Vec<&str> = text
            .lines()
            .map(|l| l.rsplit(' ').next().unwrap())
            .collect();
        assert_eq!(got, want, "tries={tries}");
    }
}

/// A downloaded file whose digest is wrong is not installed.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:506-527`.
#[test]
fn bad_digest_is_not_installed() {
    let (root, dist, src, stub, log) = one_file("emd-fetch-bad", "https://x/f.tar", "corrupt");
    let failure = root.join("fail.log");
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--failure-log",
            failure.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "corrupt",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!dist.join("f.tar").exists(), "a bad file was installed");
    assert!(
        fs::read_dir(&dist).unwrap().flatten().all(|e| !e
            .file_name()
            .to_string_lossy()
            .starts_with("._emirrordist_fetch_")),
        "temp file left behind"
    );
    let lines = fs::read_to_string(&failure).unwrap();
    assert!(lines.contains("f.tar"), "{lines}");
    assert!(err.contains("all uris failed"), "{err}");
}

/// The file lands at the primary layout path and the secondary layout is a
/// link to it.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:528-548,576-613`.
#[test]
fn fetch_installs_by_atomic_rename_and_layout_links() {
    let (root, dist, src, stub, log) = one_file("emd-fetch-links", "https://x/f.tar", "ok");
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = flat\n1 = filename-hash BLAKE2B 4\n",
    )
    .unwrap();
    let (rc, out, err) = with_stub(
        &root,
        &["emirrordist", "--mirror", "--distfiles", &d(&dist)],
        &stub,
        &log,
        &src,
        "ok",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    let h = bytes_hex_digest(b"f.tar", "BLAKE2B").unwrap();
    let link = dist.join(&h[..1]).join("f.tar");
    assert_eq!(fs::read_to_string(&link).unwrap(), "hello");
    assert_eq!(
        fs::metadata(&link).unwrap().ino(),
        fs::metadata(dist.join("f.tar")).unwrap().ino(),
        "not a hardlink"
    );
}

/// `RESTRICT=fetch` is never fetched.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchIterator.py:190-217`.
#[test]
fn restrict_fetch_is_never_fetched() {
    let (root, dist, src) = fetch_root(
        "emd-fetch-restrict",
        "https://x/f.tar",
        "fetch",
        &[("f.tar", b"hello")],
    );
    let stub = root.join("stub");
    stub_wget(&stub, "ok");
    let log = root.join("wget.log");
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let (rc, out, err) = with_stub(
        &root,
        &["emirrordist", "--mirror", "--distfiles", &d(&dist)],
        &stub,
        &log,
        &src,
        "ok",
        &markers,
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!log.exists(), "a RESTRICT=fetch file was fetched");
    assert!(!dist.join("f.tar").exists());
}

/// `RESTRICT=mirror` needs a named exemption before a mirror URI is used.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchIterator.py:203-217`.
#[test]
fn restrict_mirror_needs_an_exemption() {
    let (root, dist, src) = fetch_root(
        "emd-fetch-restrict-mirror",
        "mirror://gentoo/f.tar",
        "mirror",
        &[("f.tar", b"hello")],
    );
    fs::write(
        root.join("var/db/repos/gentoo/profiles/thirdpartymirrors"),
        "gentoo https://one/\n",
    )
    .unwrap();
    let stub = root.join("stub");
    stub_wget(&stub, "ok");
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let blocked = root.join("wget-blocked.log");
    let (rc, out, err) = with_stub(
        &root,
        &["emirrordist", "--mirror", "--distfiles", &d(&dist)],
        &stub,
        &blocked,
        &src,
        "ok",
        &markers,
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!blocked.exists(), "RESTRICT=mirror was ignored");
    let log = root.join("wget-ok.log");
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--restrict-mirror-exemptions",
            "gentoo",
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "ok",
        &markers,
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(log.exists(), "the exempted mirror was not used");
    assert_eq!(fs::read_to_string(dist.join("f.tar")).unwrap(), "hello");
}

/// An unbalanced `RESTRICT` skips every distfile of the cpv and logs the
/// exception; it does not fall back to an empty `RESTRICT`.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchIterator.py:168-176`.
#[test]
fn unbalanced_restrict_skips_the_package_and_logs() {
    let (root, dist, src) = fetch_root(
        "emd-fetch-restrict-unbalanced",
        "https://x/f.tar https://x/g.tar",
        "test? ( fetch",
        &[("f.tar", b"hello"), ("g.tar", b"world")],
    );
    let stub = root.join("stub");
    stub_wget(&stub, "ok");
    let log = root.join("wget.log");
    let failure = root.join("failure.log");
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--distfiles",
            &d(&dist),
            "--failure-log",
            failure.to_str().unwrap(),
        ],
        &stub,
        &log,
        &src,
        "ok",
        &markers,
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        !log.exists(),
        "a distfile of the restricted cpv was fetched"
    );
    assert!(!dist.join("f.tar").exists() && !dist.join("g.tar").exists());
    assert_eq!(
        fs::read_to_string(&failure).unwrap(),
        "app-misc/pkg-1.0\t\tuse_reduce exception Missing ')' at end of string\n"
    );
}

/// The per-file transcript stays after a failure and is removed on success.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:51-58,163-168`.
#[test]
fn fetch_log_dir_keeps_a_transcript_only_on_failure() {
    let (root, dist, src, stub, log) = one_file("emd-fetch-log", "https://x/f.tar", "noise");
    let logs = root.join("fetch-logs");
    fs::create_dir_all(&logs).unwrap();
    let markers = root.join("markers");
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--fetch-log-dir",
            logs.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "noise",
        &markers,
    );
    assert_eq!(rc, 0, "{out}{err}");
    let transcript = logs.join("f.tar.log");
    assert!(
        fs::read_to_string(&transcript)
            .unwrap()
            .contains("wget-noise"),
        "no transcript"
    );
    let (root, dist, src, stub, log) = one_file("emd-fetch-log-ok", "https://x/f.tar", "ok");
    let logs = root.join("fetch-logs");
    fs::create_dir_all(&logs).unwrap();
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--fetch-log-dir",
            logs.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "ok",
        &markers,
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!logs.join("f.tar.log").exists(), "success left a log");
}

/// A Manifest name with a path component is refused before any fetch.
///
/// Review Focus 4; Portage 3.0.83 `_emirrordist/FetchTask.py` never sees a
/// name with `/` (the Manifest reader yields plain file names).
#[test]
fn unsafe_name_is_refused() {
    let root = support::scratch("emd-fetch-unsafe");
    let repo = support::repo(&root, "gentoo");
    support::ebuild(
        &repo,
        "app-misc",
        "pkg-1.0",
        &[("SLOT", "0"), ("SRC_URI", "https://x/f.tar"), ("USE", "")],
    );
    let bytes = b"hello";
    fs::write(
        repo.join("app-misc/pkg/Manifest"),
        format!(
            "DIST f.tar 5 SHA256 {}\nDIST ../evil.tar 5 SHA256 {}\n",
            bytes_hex_digest(bytes, "SHA256").unwrap(),
            bytes_hex_digest(bytes, "SHA256").unwrap()
        ),
    )
    .unwrap();
    let dist = root.join("mirror");
    fs::create_dir_all(&dist).unwrap();
    let src = root.join("src");
    fs::create_dir_all(&src).unwrap();
    let stub = root.join("stub");
    stub_wget(&stub, "ok");
    let log = root.join("wget.log");
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let (rc, out, err) = with_stub(
        &root,
        &["emirrordist", "--mirror", "--distfiles", &d(&dist)],
        &stub,
        &log,
        &src,
        "ok",
        &markers,
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        !log.exists() || !fs::read_to_string(&log).unwrap().contains("evil"),
        "an unsafe name reached wget"
    );
    assert!(!root.join("evil.tar").exists());
}

/// A dry run fetches nothing.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:436-442`
/// (a dry run only reports the fetch).
#[test]
fn dry_run_fetches_nothing() {
    let (root, dist, src, stub, log) = one_file("emd-fetch-dry", "https://x/f.tar", "ok");
    let before = snapshot(&root);
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "ok",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!log.exists(), "a dry run called wget");
    assert_eq!(snapshot(&root), before, "a dry run wrote something");
    assert!(err.contains("dry-run: fetch 'f.tar'"), "{err}");
}

/// `-j 2` runs two fetches at once; `-j 1` does not. The stub waits for the
/// other file's marker and fails if it never appears, so the parallel case
/// proves concurrency without timing the test.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/MirrorDistTask.py:31-39`
/// (`TaskScheduler(max_jobs=jobs, max_load=load_average)`).
#[test]
fn jobs_and_load_average_are_honoured() {
    let (root, dist, src) = fetch_root(
        "emd-fetch-jobs",
        "https://x/f1.tar https://x/f2.tar",
        "",
        &[("f1.tar", b"hello"), ("f2.tar", b"hello")],
    );
    let stub = root.join("stub");
    stub_wget(&stub, "wait");
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let log = root.join("wget.log");
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "-j",
            "2",
            "-l",
            "99.9",
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "wait",
        &markers,
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(dist.join("f1.tar").exists() && dist.join("f2.tar").exists());
    let fetched: Vec<&str> = out.lines().filter(|l| l.starts_with("fetched ")).collect();
    assert_eq!(fetched, vec!["fetched f1.tar", "fetched f2.tar"], "{out}");

    let (root, dist, src) = fetch_root(
        "emd-fetch-jobs-1",
        "https://x/f1.tar https://x/f2.tar",
        "",
        &[("f1.tar", b"hello"), ("f2.tar", b"hello")],
    );
    let stub = root.join("stub");
    stub_wget(&stub, "ok");
    let markers = root.join("markers");
    fs::create_dir_all(&markers).unwrap();
    let log = root.join("wget.log");
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "-j",
            "1",
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "ok",
        &markers,
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(dist.join("f1.tar").exists() && dist.join("f2.tar").exists());
}

// ---- S6: content-hash layout (T11)

/// The `[structure]` parser accepts `content-hash ALGO CUTOFFS`.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:460-465` and
/// `lib/portage/package/ebuild/fetch.py:ContentHashLayout`.
#[test]
fn content_hash_layout_conf_is_parsed() {
    let (root, dist) = clean_setup("emd-content-parse");
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = content-hash SHA256 4:4\n",
    )
    .unwrap();
    let db = root.join("content.db");
    let (rc, out, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--dry-run",
            "--content-db",
            db.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_ne!(rc, 2, "the structure was refused: {out}{err}");
    assert!(!err.contains("not supported"), "{err}");
}

/// `--delete` with a content-hash layout requires `--content-db`.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/main.py:151-155,460-465`.
#[test]
fn content_hash_without_content_db_is_an_error() {
    let (root, dist) = clean_setup("emd-content-nodb");
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = content-hash SHA256 4:4\n",
    )
    .unwrap();
    let (rc, _, err) = support::on(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--delete",
            "--distfiles",
            &d(&dist),
        ],
    );
    assert_eq!(rc, 2, "{err}");
    assert!(
        err.contains("content-hash layout requires --content-db"),
        "{err}"
    );
}

/// A fetched file lands under its content digest and the database maps both
/// directions.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/ContentDB.py:31-67`
/// (`digest:<ALGO>:<hex>` <-> `filename:<name>`) and
/// `FetchTask.py:528-548` (the digest path).
#[test]
fn fetched_file_lands_under_its_digest_path_and_the_db_maps_it() {
    let (root, dist, src, stub, log) = one_file("emd-content-fetch", "https://x/f.tar", "ok");
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = content-hash SHA256 4:4\n",
    )
    .unwrap();
    let db = root.join("content.db");
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--content-db",
            db.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "ok",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    let h = bytes_hex_digest(b"hello", "SHA256").unwrap();
    let path = dist.join(&h[0..1]).join(&h[1..2]).join(&h);
    assert_eq!(fs::read_to_string(&path).unwrap(), "hello");
    let rows = fs::read_to_string(&db).unwrap();
    assert!(rows.starts_with(DB_HEADER), "{rows}");
    assert!(
        rows.contains(&format!("digest:SHA256:{h}\tf.tar")),
        "{rows}"
    );
    assert!(
        rows.contains(&format!("filename:f.tar\tSHA256:{h}")),
        "{rows}"
    );
}

/// The `--distfiles-local` copy path works with a content-hash layout too.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:217-222`.
#[test]
fn distfiles_local_is_a_copy_fast_path() {
    let (root, dist, src, stub, log) = one_file("emd-content-local", "https://x/f.tar", "fail");
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = content-hash SHA256 4:4\n",
    )
    .unwrap();
    let db = root.join("content.db");
    let local = root.join("local");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("f.tar"), "hello").unwrap();
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--content-db",
            db.to_str().unwrap(),
            "--distfiles-local",
            local.to_str().unwrap(),
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "fail",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    let h = bytes_hex_digest(b"hello", "SHA256").unwrap();
    assert_eq!(
        fs::read_to_string(dist.join(&h[0..1]).join(&h[1..2]).join(&h)).unwrap(),
        "hello"
    );
    assert!(!log.exists(), "the network was used");
}

/// `--symlinks` makes the secondary layout a relative symlink.
///
/// Source: Portage 3.0.83 `lib/portage/_emirrordist/FetchTask.py:576-601`.
#[test]
fn symlinks_option_links_after_fetch() {
    let (root, dist, src, stub, log) = one_file("emd-symlinks", "https://x/f.tar", "ok");
    fs::write(
        dist.join("layout.conf"),
        "[structure]\n0 = flat\n1 = filename-hash BLAKE2B 4\n",
    )
    .unwrap();
    let (rc, out, err) = with_stub(
        &root,
        &[
            "emirrordist",
            "--mirror",
            "--symlinks",
            "--distfiles",
            &d(&dist),
        ],
        &stub,
        &log,
        &src,
        "ok",
        &root.join("markers"),
    );
    assert_eq!(rc, 0, "{out}{err}");
    let h = bytes_hex_digest(b"f.tar", "BLAKE2B").unwrap();
    let link = dist.join(&h[..1]).join("f.tar");
    let meta = fs::symlink_metadata(&link).unwrap();
    assert!(meta.file_type().is_symlink(), "not a symlink");
    assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from("../f.tar"));
}

#[test]
fn delete_refuses_when_part_of_the_tree_cannot_be_read() {
    let (root, dist) = setup("emd-partial");
    std::os::unix::fs::symlink("nowhere", root.join("var/db/repos/gentoo/dev-libs")).unwrap();
    let before = snapshot(&dist);
    let args = |delete: bool| {
        let mut a = vec!["emirrordist", "--mirror", "--distfiles"];
        a.push(dist.to_str().unwrap());
        if delete {
            a.push("--delete");
        }
        support::on(&root, &a)
    };
    let (rc, out, err) = args(true);
    assert_eq!(rc, 2, "{out}{err}");
    assert!(err.contains("nothing was deleted"), "{err}");
    assert_eq!(snapshot(&dist), before);
    let (_, _, err) = args(false);
    assert!(err.contains("warning: cannot read"), "{err}");
}
