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
