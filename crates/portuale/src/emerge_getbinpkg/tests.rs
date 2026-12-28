use super::*;
use portage_repo::CandidateSource;
use portage_repo::PretendOutcome;
use portage_repo::find_remote_binpkg;
use portage_util::TempDir;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;

fn fixtures_root() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures")
}

fn tempdir() -> TempDir {
    TempDir::new("portuale-getbinpkg")
}

/// Serves each `routes` entry over loopback HTTP, one response per
/// connection, for `requests` connections total (the `Packages` fetch plus
/// the run's binpkg fetches).
fn serve(
    routes: HashMap<String, Vec<u8>>,
    requests: usize,
) -> (String, std::thread::JoinHandle<()>) {
    serve_with_status(
        routes
            .into_iter()
            .map(|(p, b)| (p, ("200 OK".to_string(), b)))
            .collect(),
        requests,
    )
}

/// [`serve`] with an explicit status line per route, for fault injection;
/// unlisted paths still 404.
fn serve_with_status(
    routes: HashMap<String, (String, Vec<u8>)>,
    requests: usize,
) -> (String, std::thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        for _ in 0..requests {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (status, body) = match routes.get(&path) {
                Some((s, b)) => (s.clone(), b.clone()),
                None => ("404 Not Found".to_string(), Vec::new()),
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}"), handle)
}

fn packages_index(entries: &[&str]) -> Vec<u8> {
    // A genuine binhost index always carries both gated headers, so the
    // helper stamps both.
    let mut s = format!("TIMESTAMP: 0\nVERSION: 0\nPACKAGES: {}\n\n", entries.len());
    for e in entries {
        s.push_str(e);
        s.push_str("\n\n");
    }
    s.into_bytes()
}

fn graph_entry(package: &str, source: CandidateSource, version: &str) -> GraphEntry {
    graph_entry_cat("dev-libs", package, source, version)
}

fn graph_entry_cat(
    category: &str,
    package: &str,
    source: CandidateSource,
    version: &str,
) -> GraphEntry {
    GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: category.into(),
        package: package.into(),
        outcome: PretendOutcome::New {
            version: version.into(),
        },
        blockers: vec![],
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        repo_name: Some("testrepo".into()),
        oldbest: vec![],
        use_flags_display: vec![],
        use_expand_display: vec![],
        use_expand_display_p: vec![],
        keyword_mask: None,
        new_slot: false,
        interactive: false,
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: vec![],
        required_by: vec![],
        source,
        provenance: Default::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: false,
        build_id: None,
        build_time: None,
        deps: Vec::new(),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    }
}

/// Portage reads a second blank line after the header as the end of the
/// index (zero packages), so stamping must keep exactly one blank line.
/// Expected shape: Portage's own cache writer (`bintree.py`,
/// `_populate_remote_repo`: header, one blank line, entries).
#[test]
fn stamping_the_download_timestamp_keeps_one_blank_line() {
    let fresh = "TIMESTAMP: 1\nVERSION: 0\n\nCPV: a/b-1\n\n";
    assert_eq!(
        stamp_download_timestamp(fresh, 5),
        "TIMESTAMP: 1\nVERSION: 0\nDOWNLOAD_TIMESTAMP: 5\n\nCPV: a/b-1\n\n"
    );
    let stamped = "TIMESTAMP: 1\nDOWNLOAD_TIMESTAMP: 2\n\nCPV: a/b-1\n\n";
    assert_eq!(
        stamp_download_timestamp(stamped, 9),
        "TIMESTAMP: 1\nDOWNLOAD_TIMESTAMP: 9\n\nCPV: a/b-1\n\n"
    );
}

#[test]
fn local_binpkg_of_takes_the_file_the_index_names_for_the_build() {
    let pkgdir = portage_util::TempDir::new("indexed-binpkg");
    let dir = pkgdir.join("media-fonts/noto");
    std::fs::create_dir_all(&dir).unwrap();
    // A single-instance file beside the numbered build.
    std::fs::write(pkgdir.join("media-fonts/noto-1.gpkg.tar"), "other").unwrap();
    std::fs::write(dir.join("noto-1-1.gpkg.tar"), "saved").unwrap();
    std::fs::write(
            pkgdir.join("Packages"),
            "VERSION: 0\n\nBUILD_ID: 1\nBUILD_TIME: 3\nCPV: media-fonts/noto-1\nPATH: media-fonts/noto/noto-1-1.gpkg.tar\n",
        )
        .unwrap();
    let mut entry = portage_repo::GraphEntry::installed_rebuild(
        "media-fonts".to_string(),
        "noto".to_string(),
        "1".to_string(),
        "0".to_string(),
    );
    entry.build_id = Some("1".to_string());
    entry.build_time = Some(3);
    assert_eq!(
        local_binpkg_of(&pkgdir, &entry, "1"),
        Some(dir.join("noto-1-1.gpkg.tar"))
    );
}

#[test]
fn resolve_local_binpkg_finds_the_multi_instance_layout() {
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");

    // Single-instance: `<cat>/<pf>.gpkg.tar`.
    std::fs::create_dir_all(pkgdir.join("media-fonts")).unwrap();
    let single = pkgdir.join("media-fonts/plain-1.gpkg.tar");
    std::fs::write(&single, b"x").unwrap();
    assert_eq!(
        resolve_local_binpkg(&pkgdir, "media-fonts", "plain", "1", None).as_deref(),
        Some(single.as_path())
    );

    // Multi-instance: `<cat>/<pn>/<pf>-<build_id>.gpkg.tar`. This is the
    // layout the lookup used to miss entirely.
    std::fs::create_dir_all(pkgdir.join("media-fonts/noto")).unwrap();
    let mi = pkgdir.join("media-fonts/noto/noto-20260901-1.gpkg.tar");
    std::fs::write(&mi, b"x").unwrap();
    assert_eq!(
        resolve_local_binpkg(&pkgdir, "media-fonts", "noto", "20260901", Some("1")).as_deref(),
        Some(mi.as_path()),
        "exact build_id"
    );
    assert_eq!(
        resolve_local_binpkg(&pkgdir, "media-fonts", "noto", "20260901", None).as_deref(),
        Some(mi.as_path()),
        "no build_id -> scan the <pn>/ subdir"
    );

    // Highest build_id wins when several instances are present.
    std::fs::write(
        pkgdir.join("media-fonts/noto/noto-20260901-4.gpkg.tar"),
        b"x",
    )
    .unwrap();
    assert_eq!(
        resolve_local_binpkg(&pkgdir, "media-fonts", "noto", "20260901", None)
            .unwrap()
            .file_name()
            .unwrap(),
        "noto-20260901-4.gpkg.tar"
    );

    assert!(resolve_local_binpkg(&pkgdir, "media-fonts", "absent", "1", Some("1")).is_none());
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A binhost entry never merges the `$PKGDIR` file with its version and
/// `BUILD_ID`: that is another build (Portage keys an instance by
/// `BUILD_TIME` too), so the chosen one is downloaded.
#[test]
fn a_remote_entry_does_not_take_the_local_file_with_its_build_id() {
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(pkgdir.join("dev-libs/inst")).unwrap();
    let file = pkgdir.join("dev-libs/inst/inst-1.0-2.gpkg.tar");
    std::fs::write(&file, b"x").unwrap();
    let mut entry = graph_entry("inst", CandidateSource::Binary, "1.0");
    entry.build_id = Some("2".into());
    assert_eq!(
        local_binpkg_of(&pkgdir, &entry, "1.0").as_deref(),
        Some(file.as_path())
    );
    entry.remote_binary = true;
    assert!(local_binpkg_of(&pkgdir, &entry, "1.0").is_none());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn a_build_the_index_names_is_not_replaced_by_another_file() {
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(pkgdir.join("dev-libs/inst")).unwrap();
    std::fs::write(
        pkgdir.join("Packages"),
        "VERSION: 0\n\nBUILD_ID: 2\nCPV: dev-libs/inst-1.0\n\
             PATH: dev-libs/inst/inst-1.0-2.gpkg.tar\n\n",
    )
    .unwrap();
    // Another file of the same version: not the build that was chosen.
    std::fs::write(pkgdir.join("dev-libs/inst-1.0.gpkg.tar"), b"x").unwrap();
    let mut entry = graph_entry("inst", CandidateSource::Binary, "1.0");
    entry.build_id = Some("2".into());

    assert_eq!(local_binpkg_of(&pkgdir, &entry, "1.0"), None);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_one_binary_entry_merges_a_multi_instance_local_gpkg() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(&root).unwrap();
    // The fixture gpkg, placed in the multi-instance layout.
    std::fs::create_dir_all(pkgdir.join("dev-libs/gpkgreadpkg")).unwrap();
    std::fs::copy(
        fixtures_root().join("pkgdir/dev-libs/gpkgreadpkg-1.0.gpkg.tar"),
        pkgdir.join("dev-libs/gpkgreadpkg/gpkgreadpkg-1.0-1.gpkg.tar"),
    )
    .unwrap();

    let mut entry = graph_entry("gpkgreadpkg", CandidateSource::Binary, "1.0");
    entry.build_id = Some("1".into());

    merge_one_binary_entry(MergeOneBinaryEntryArgs {
        entry: &entry,
        config: &Config::default(),
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &tmp.join("pt"),
        merge_options: &MergeOptions::default(),
        progress: mrg_director::MergeProgress::single(),
        display: &crate::emerge_build::StatusDisplay::for_tests(),
    })
    .expect("multi-instance local gpkg merges");

    assert!(
        root.join("var/db/pkg/dev-libs/gpkgreadpkg-1.0/CONTENTS")
            .is_file()
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_one_binary_entry_fails_a_truncated_index_vouched_binpkg_at_merge() {
    // End to end at the merge boundary: a truncated index-vouched binary is
    // selected at scan and fails at merge with `!!! Digest verification
    // failed:`, renaming the file, logging the block, and reporting `>>>
    // Failed to emerge ...` -- rc 1 with a clean root, before unpacking
    // anything. The `Err` is the silent sentinel, so the CLI boundary adds
    // no resume notice or `emerge:` line.
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(pkgdir.join("dev-libs")).unwrap();
    let whole =
        std::fs::read(fixtures_root().join("pkgdir/dev-libs/gpkgreadpkg-1.0.gpkg.tar")).unwrap();
    let dest = pkgdir.join("dev-libs/gpkgreadpkg-1.0.gpkg.tar");
    std::fs::write(&dest, &whole[..whole.len() / 2]).unwrap();
    use md5::Digest as _;
    let md5: String = md5::Md5::digest(&whole)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    std::fs::write(
            pkgdir.join("Packages"),
            format!(
                "TIMESTAMP: 0\n\nCPV: dev-libs/gpkgreadpkg-1.0\nSLOT: 0\nSIZE: {}\nMD5: {md5}\n_mtime_: 1\nPATH: dev-libs/gpkgreadpkg-1.0.gpkg.tar\n",
                whole.len()
            ),
        )
        .unwrap();

    // The scan half of the same shape: the truncated file is accepted on the
    // index's word, so resolution can select it.
    let scanned =
        crate::binpkg::populate_local_pkgdir(&pkgdir, true, false).expect("scan succeeds");
    assert_eq!(scanned.len(), 1, "{scanned:?}");

    let pt = tmp.join("pt");
    let entry = graph_entry("gpkgreadpkg", CandidateSource::Binary, "1.0");
    let err = merge_one_binary_entry(MergeOneBinaryEntryArgs {
        entry: &entry,
        config: &Config::default(),
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &pt,
        merge_options: &MergeOptions::default(),
        progress: mrg_director::MergeProgress::single(),
        display: &crate::emerge_build::StatusDisplay::for_tests(),
    })
    .expect_err("a truncated vouched binpkg must fail at merge");
    assert_eq!(
        err, "dev-libs/gpkgreadpkg-1.0: binpkg digest verification failed",
        "{err}"
    );
    assert!(
        is_binpkg_digest_failure(&err),
        "the CLI boundary must recognize the silent sentinel"
    );
    assert!(!dest.exists(), "the corrupt file is renamed away");
    let renamed: Vec<_> = portage_util::read_dir_paths(&pkgdir.join("dev-libs"))
        .unwrap()
        .into_iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("gpkgreadpkg-1.0.gpkg.tar._checksum_failure_."))
        })
        .collect();
    assert_eq!(renamed.len(), 1, "one checksum-failure sibling");
    let rand = renamed[0]
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.strip_prefix("gpkgreadpkg-1.0.gpkg.tar._checksum_failure_."))
        .unwrap_or("");
    assert_eq!(rand.len(), 8, "{renamed:?}");
    assert!(
        rand.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
        "{renamed:?}"
    );
    // The digest block lands in the package `build.log` too, non-empty so it
    // is reported.
    let log = pt.join("portage/dev-libs/gpkgreadpkg-1.0/temp/build.log");
    let logged = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        logged.contains("!!! Digest verification failed:")
            && logged.contains("!!! Reason: Failed on size verification"),
        "build.log holds the digest block: {log:?}"
    );
    // Clean root: nothing unpacked, no vdb entry, no merge marker.
    assert!(!root.join("var/db/pkg/dev-libs/gpkgreadpkg-1.0").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_one_binary_entry_aborts_a_stale_index_binary_like_portage() {
    // End to end at the merge boundary: a binary removed from `$PKGDIR` with
    // its stanza kept is selected from the trusted index and fails at merge
    // with the stale-index pair to stdout AND `build.log`, plus the `>>>
    // Failed to emerge ...` tail -- rc 1 with a clean root. The `Err` is the
    // silent sentinel. Used to fail with portuale's own `no binpkg file under
    // ...` error.
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(pkgdir.join("dev-libs")).unwrap();
    // No binpkg file on disk at all -- only the stale stanza,
    // exactly like the bed's `$nopkg` after `find -delete`.
    std::fs::write(
            pkgdir.join("Packages"),
            "TIMESTAMP: 0\n\nCPV: dev-libs/packagepkg-1.0\nSLOT: 0\nSIZE: 12345\n_mtime_: 1\nPATH: dev-libs/packagepkg-1.0.tbz2\n",
        )
        .unwrap();

    // The scan half: the removed file's stanza rejoins the pool, so the
    // binary can be selected.
    let scanned =
        crate::binpkg::populate_local_pkgdir(&pkgdir, true, false).expect("scan succeeds");
    assert_eq!(scanned.len(), 1, "{scanned:?}");
    assert_eq!(
        scanned[0].get("CPV").map(String::as_str),
        Some("dev-libs/packagepkg-1.0")
    );

    let pt = tmp.join("pt");
    let entry = graph_entry("packagepkg", CandidateSource::Binary, "1.0");
    let err = merge_one_binary_entry(MergeOneBinaryEntryArgs {
        entry: &entry,
        config: &Config::default(),
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &pt,
        merge_options: &MergeOptions::default(),
        progress: mrg_director::MergeProgress::single(),
        display: &crate::emerge_build::StatusDisplay::for_tests(),
    })
    .expect_err("a stale-index binary must fail at merge, not fall back");
    assert_eq!(
        err, "dev-libs/packagepkg-1.0: non-existent binary package",
        "{err}"
    );
    assert!(
        is_binpkg_missing_failure(&err),
        "the CLI boundary must recognize the silent sentinel"
    );
    // The two `!!!` lines land in `build.log` too -- byte for byte Portage's
    // pair -- non-empty so it is reported.
    let log = pt.join("portage/dev-libs/packagepkg-1.0/temp/build.log");
    let logged = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(
        logged,
        "!!! Tried to use non-existent binary for 'dev-libs/packagepkg-1.0'\n\
             !!! Likely caused by an outdated index. Run 'emaint binhost -f'.\n",
        "build.log holds real's stale-index pair: {log:?}"
    );
    // Clean root: nothing unpacked, no vdb entry, no merge marker.
    assert!(!root.join("var/db/pkg/dev-libs/packagepkg-1.0").exists());
    assert!(!root.join("usr/share/packagepkg/hello.txt").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_one_binary_entry_reports_fetching_failed_without_an_index_stanza() {
    // Portage's other ENOENT arm -- the cpv is NOT in the index, so the text
    // is `!!! Fetching Binary failed` instead of the stale-index pair. Same
    // stdout + `build.log` + tail and the same silent sentinel.
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(pkgdir.join("dev-libs")).unwrap();

    let pt = tmp.join("pt");
    let entry = graph_entry("packagepkg", CandidateSource::Binary, "1.0");
    let err = merge_one_binary_entry(MergeOneBinaryEntryArgs {
        entry: &entry,
        config: &Config::default(),
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &pt,
        merge_options: &MergeOptions::default(),
        progress: mrg_director::MergeProgress::single(),
        display: &crate::emerge_build::StatusDisplay::for_tests(),
    })
    .expect_err("a stanza-less missing binary must fail at merge");
    assert_eq!(
        err, "dev-libs/packagepkg-1.0: non-existent binary package",
        "{err}"
    );
    assert!(is_binpkg_missing_failure(&err));
    let log = pt.join("portage/dev-libs/packagepkg-1.0/temp/build.log");
    let logged = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(
        logged, "!!! Fetching Binary failed for 'dev-libs/packagepkg-1.0'\n",
        "build.log holds real's fetching-failed line: {log:?}"
    );
    assert!(!root.join("var/db/pkg/dev-libs/packagepkg-1.0").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn failed_pkg_msg_matches_portage_failed_pkg_msg_bytes() {
    // Each message emits its own leading blank line; the log line carries
    // Portage's own leading space; ` for <root>` only when `ROOT != "/"`.
    // The oracle's tail is the `ROOT == "/"` row below, byte for byte.
    assert_eq!(
        failed_pkg_msg(
            "l32/faultpkg-1.0",
            Path::new("/"),
            Some(Path::new(
                "/var/tmp/portage/l32/faultpkg-1.0/temp/build.log"
            ))
        ),
        "\n>>> Failed to emerge l32/faultpkg-1.0, Log file:\n\
             \n>>>  '/var/tmp/portage/l32/faultpkg-1.0/temp/build.log'\n"
    );
    assert_eq!(
        failed_pkg_msg(
            "dev-libs/packagepkg-1.0",
            Path::new("/tmp/r/root"),
            Some(Path::new(
                "/tmp/r/pt/portage/dev-libs/packagepkg-1.0/temp/build.log"
            ))
        ),
        "\n>>> Failed to emerge dev-libs/packagepkg-1.0 for /tmp/r/root/, Log file:\n\
             \n>>>  '/tmp/r/pt/portage/dev-libs/packagepkg-1.0/temp/build.log'\n"
    );
    assert_eq!(
        failed_pkg_msg("dev-libs/packagepkg-1.0", Path::new("/tmp/r/root"), None),
        "\n>>> Failed to emerge dev-libs/packagepkg-1.0 for /tmp/r/root/\n"
    );
    // `root_with_trailing_slash` is idempotent: a root that already
    // carries the slash keeps exactly one.
    assert_eq!(
        failed_pkg_msg("dev-libs/packagepkg-1.0", Path::new("/tmp/r/root/"), None),
        "\n>>> Failed to emerge dev-libs/packagepkg-1.0 for /tmp/r/root/\n"
    );
    // Only a lone failure is silent: a `--keep-going` combined
    // message keeps the normal tail.
    assert!(!is_binpkg_digest_failure(
        "2 package(s) failed to merge (--keep-going):\n  dev-libs/a-1.0: binpkg digest verification failed"
    ));
}

#[test]
fn failed_install_pkg_msg_matches_portage_failed_pkg_msg_bytes() {
    // The merge-phase half of `failed_pkg_msg`: `install`/`to`, never
    // `emerge`/`for`.
    // Ground truth: `LLM/evidence/2026-10-21-b444/portage.txt`
    // (`>>> Failed to install ... to ..., Log file:` rows).
    assert_eq!(
        failed_install_pkg_msg(
            "dev-util/postinstfail-1",
            Path::new("/var/tmp/b444/root"),
            Some(Path::new(
                "/var/tmp/b444/tmp/portage/dev-util/postinstfail-1/temp/build.log"
            ))
        ),
        "\n>>> Failed to install dev-util/postinstfail-1 to /var/tmp/b444/root/, Log file:\n\
             \n>>>  '/var/tmp/b444/tmp/portage/dev-util/postinstfail-1/temp/build.log'\n"
    );
    assert_eq!(
        failed_install_pkg_msg("dev-util/postinstfail-1", Path::new("/"), None),
        "\n>>> Failed to install dev-util/postinstfail-1\n"
    );
    assert_eq!(
        failed_install_pkg_msg("dev-util/postinstfail-1", Path::new("/tmp/r/root"), None),
        "\n>>> Failed to install dev-util/postinstfail-1 to /tmp/r/root/\n"
    );
}

/// A writable copy of the committed GnuPG test keyring (see `binpkg.rs`).
/// `gpg` refuses a homedir it doesn't own, so the tree itself is never used.
fn test_gpg_home() -> (TempDir, std::path::PathBuf) {
    fn copy_dir(src: &std::path::Path, dest: &std::path::Path) {
        std::fs::create_dir_all(dest).unwrap();
        for entry in portage_util::read_dir_entries(src).unwrap() {
            let to = dest.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &to);
            } else {
                std::fs::copy(entry.path(), &to).unwrap();
            }
        }
    }
    let tmp = tempdir();
    let dest = tmp.join("gpg-home");
    copy_dir(
        &std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/helpers/gpg-keyring"),
        &dest,
    );
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o700)).unwrap();
    (tmp, dest)
}

fn test_gpg_verify(home: &std::path::Path) -> crate::binpkg::GpgVerify {
    crate::binpkg::GpgVerify {
        verify_signature: true,
        request_signature: false,
        base_command: crate::binpkg::DEFAULT_GPG_VERIFY_BASE_COMMAND.to_string(),
        gpg_home: home.display().to_string(),
    }
}

#[test]
fn merge_binpkg_verifies_a_signed_gpkg_against_the_test_keyring() {
    // The committed signed fixture merges end to end with the test keyring:
    // policy enforced, image + metadata land in the vdb like any other merge.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let (_guard, home) = test_gpg_home();
    let options = MergeOptions {
        gpg_verify: test_gpg_verify(&home),
        ..MergeOptions::default()
    };

    let outcome = ebuild_merge::merge_binpkg(
        &fixtures_root().join("pkgdir/dev-libs/gpgsignedpkg-1.0.gpkg.tar"),
        &root,
        &tmp.join("portage_tmpdir"),
        &options,
    )
    .expect("signed gpkg merge succeeds");
    assert_eq!(outcome.status, 0);

    let vdb = root.join("var/db/pkg/dev-libs/gpgsignedpkg-1.0");
    assert!(vdb.join("CONTENTS").is_file());
    assert!(
        std::fs::read_to_string(vdb.join("CONTENTS"))
            .unwrap()
            .contains(" /hello.txt "),
        "the image file merged"
    );
    assert!(root.join("hello.txt").is_file());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_binpkg_rejects_a_tampered_signed_gpkg() {
    // Flip a byte of the signed container's `image.tar.gz` (repacked so the
    // tar framing stays parseable): the merge must fail on the `.sig` before
    // anything is unpacked.
    let tmp = tempdir();
    let outer = tmp.join("outer");
    std::fs::create_dir_all(&outer).unwrap();
    let src = fixtures_root().join("pkgdir/dev-libs/gpgsignedpkg-1.0.gpkg.tar");
    let status = std::process::Command::new("tar")
        .args(["-xf"])
        .arg(&src)
        .args(["-C"])
        .arg(&outer)
        .status()
        .unwrap();
    assert!(status.success());
    let member = outer.join("gpgsignedpkg-1.0/image.tar.gz");
    let mut bytes = std::fs::read(&member).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0xff;
    std::fs::write(&member, bytes).unwrap();
    let tampered = tmp.join("tampered.gpkg.tar");
    // List the prefix's files, not the prefix dir: a `<prefix>/` directory
    // member would be refused by the one-level structure check.
    let mut pack = std::process::Command::new("tar");
    pack.args(["-cf"]).arg(&tampered).args(["-C"]).arg(&outer);
    for file in std::fs::read_dir(outer.join("gpgsignedpkg-1.0")).unwrap() {
        pack.arg(format!(
            "gpgsignedpkg-1.0/{}",
            file.unwrap().file_name().to_string_lossy()
        ));
    }
    let status = pack.status().unwrap();
    assert!(status.success());

    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let (_guard, home) = test_gpg_home();
    let options = MergeOptions {
        gpg_verify: test_gpg_verify(&home),
        ..MergeOptions::default()
    };
    let err = ebuild_merge::merge_binpkg(&tampered, &root, &tmp.join("portage_tmpdir"), &options)
        .unwrap_err();
    assert!(err.contains("GnuPG verification failed"), "{err}");
    assert!(
        !root.join("var/db/pkg/dev-libs/gpgsignedpkg-1.0").exists(),
        "nothing is merged on a signature failure"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_binpkg_installs_a_real_tbz2_into_the_vdb() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let binpkg = fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2");

    let outcome = ebuild_merge::merge_binpkg(
        &binpkg,
        &root,
        &tmp.join("portage_tmpdir"),
        &MergeOptions::default(),
    )
    .expect("merge succeeds");
    assert_eq!(outcome.status, 0);

    // The image file landed under ROOT.
    let hello = root.join("usr/share/packagepkg/hello.txt");
    assert!(hello.is_file(), "{}", hello.display());
    assert!(std::fs::read_to_string(&hello).unwrap().contains("hello"));

    // A complete vdb entry, with CONTENTS naming the file and the
    // binpkg's own RDEPEND copied through.
    let vdb = root.join("var/db/pkg/dev-libs/packagepkg-1.0");
    assert!(vdb.join("CONTENTS").is_file());
    assert!(
        std::fs::read_to_string(vdb.join("CONTENTS"))
            .unwrap()
            .contains("/usr/share/packagepkg/hello.txt")
    );
    assert_eq!(
        std::fs::read_to_string(vdb.join("RDEPEND")).unwrap().trim(),
        "dev-libs/samepkg"
    );
    assert_eq!(
        std::fs::read_to_string(vdb.join("SLOT")).unwrap().trim(),
        "0"
    );
    // The saved env + ebuild are kept in the vdb now (needed for
    // pkg_preinst/pkg_postinst). This fixture's DEFINED_PHASES is `install`
    // only, so no hook ran.
    assert!(vdb.join("environment.bz2").is_file());
    assert!(vdb.join("packagepkg-1.0.ebuild").is_file());

    // The vdb entry carries a consolidated `metadata` file: `#format=1`
    // header, sorted `KEY=value` lines, `#dir_mtime=` last and matching the
    // entry dir's own `st_mtime_ns` (a stale value is rejected).
    let metadata = std::fs::read_to_string(vdb.join("metadata")).expect("metadata file");
    assert!(metadata.starts_with("#format=1\n"), "{metadata}");
    assert!(metadata.contains("\nSLOT=0\n"), "{metadata}");
    assert!(
        metadata.contains("\nRDEPEND=dev-libs/samepkg\n"),
        "{metadata}"
    );
    let dir_mtime_line = metadata
        .lines()
        .find_map(|l| l.strip_prefix("#dir_mtime="))
        .expect("#dir_mtime= line");
    assert_eq!(
        metadata.lines().last(),
        Some(format!("#dir_mtime={dir_mtime_line}").as_str()),
        "#dir_mtime= must be the final line"
    );
    {
        use std::os::unix::fs::MetadataExt as _;
        let st = std::fs::metadata(&vdb).unwrap();
        let ns = st.mtime() as i128 * 1_000_000_000 + st.mtime_nsec() as i128;
        assert_eq!(
            dir_mtime_line,
            ns.to_string(),
            "recorded #dir_mtime= must equal the entry dir's st_mtime_ns"
        );
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_binpkg_gpkg_strips_the_image_prefix_and_records_binpkgmd5_and_metadata() {
    // Regression: a gpkg merge used to write `/image`-prefixed CONTENTS, no
    // `BINPKGMD5`, no consolidated `metadata` -- all blocking `emerge -C`.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let binpkg = fixtures_root().join("pkgdir/dev-libs/gpkgreadpkg-1.0.gpkg.tar");

    let outcome = ebuild_merge::merge_binpkg(
        &binpkg,
        &root,
        &tmp.join("portage_tmpdir"),
        &MergeOptions::default(),
    )
    .expect("gpkg merge succeeds");
    assert_eq!(outcome.status, 0);

    let vdb = root.join("var/db/pkg/dev-libs/gpkgreadpkg-1.0");
    let contents = std::fs::read_to_string(vdb.join("CONTENTS")).unwrap();
    assert!(
        !contents.contains("/image"),
        "CONTENTS must not carry the gpkg `image/` prefix: {contents}"
    );
    assert!(contents.contains(" /hello.txt "), "{contents}");
    assert!(
        root.join("hello.txt").is_file(),
        "the image file merged at the real path, not under /image"
    );

    // BINPKGMD5 is the md5 of the whole binpkg file.
    let want_md5 = {
        use md5::Digest as _;
        let mut h = md5::Md5::new();
        h.update(std::fs::read(&binpkg).unwrap());
        h.finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    assert_eq!(
        std::fs::read_to_string(vdb.join("BINPKGMD5"))
            .unwrap()
            .trim(),
        want_md5
    );

    // Consolidated metadata file present and stamped.
    let metadata = std::fs::read_to_string(vdb.join("metadata")).expect("metadata file");
    assert!(metadata.starts_with("#format=1\n"), "{metadata}");
    assert!(
        metadata.lines().last().unwrap().starts_with("#dir_mtime="),
        "{metadata}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_binpkg_collision_protect_aborts_when_another_package_owns_the_file() {
    // `_collision_protect` (shared with the source merge): a pre-existing vdb
    // entry owning the same path aborts the binpkg merge rather than
    // overwriting it.
    let tmp = tempdir();
    let root = tmp.join("root");
    let shared = root.join("usr/share/packagepkg/hello.txt");
    std::fs::create_dir_all(shared.parent().unwrap()).unwrap();
    std::fs::write(&shared, "owned by collideowner\n").unwrap();

    let owner = root.join("var/db/pkg/dev-libs/collideowner-1.0");
    std::fs::create_dir_all(&owner).unwrap();
    std::fs::write(owner.join("SLOT"), "0\n").unwrap();
    std::fs::write(owner.join("PF"), "collideowner-1.0\n").unwrap();
    std::fs::write(owner.join("CATEGORY"), "dev-libs\n").unwrap();
    std::fs::write(
        owner.join("CONTENTS"),
        "obj /usr/share/packagepkg/hello.txt 0000 0\n",
    )
    .unwrap();

    let options = MergeOptions {
        collision_protect: true,
        ..MergeOptions::default()
    };
    let err = ebuild_merge::merge_binpkg(
        &fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2"),
        &root,
        &tmp.join("pt"),
        &options,
    )
    .unwrap_err();
    assert!(err.contains("dev-libs/collideowner-1.0"), "{err}");
    assert!(err.contains("/usr/share/packagepkg/hello.txt"), "{err}");
    assert!(err.contains("NOT merged"), "{err}");
    // Nothing was written: the file is untouched, no vdb entry.
    assert_eq!(
        std::fs::read_to_string(&shared).unwrap(),
        "owned by collideowner\n"
    );
    assert!(!root.join("var/db/pkg/dev-libs/packagepkg-1.0").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_binpkg_runs_pkg_preinst_and_pkg_postinst_from_the_saved_env() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let binpkg = fixtures_root().join("pkgdir/dev-libs/binpkgphasepkg-1.0.tbz2");

    let outcome = ebuild_merge::merge_binpkg(
        &binpkg,
        &root,
        &tmp.join("portage_tmpdir"),
        &MergeOptions::default(),
    )
    .expect("merge succeeds");
    assert_eq!(outcome.status, 0, "both hooks exited 0");

    // The image landed, vdb entry written.
    assert!(root.join("usr/share/binpkgphasepkg/payload.txt").is_file());
    assert!(
        root.join("var/db/pkg/dev-libs/binpkgphasepkg-1.0/CONTENTS")
            .is_file()
    );

    // The fixture's preinst `die`s if the payload is merged and postinst
    // `die`s if it is not -- so both lines prove the treewalk() ordering
    // (preinst before the copy, postinst after) held.
    let phases = root.join("var/lib/binpkgphasepkg.phases");
    assert_eq!(
        std::fs::read_to_string(&phases).unwrap(),
        "preinst\npostinst\n"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_one_binary_entry_postinst_failure_matches_the_portage_endgame() {
    // (Portage `vartree.py::dblink.merge`
    // `_postinst_failure`, `_emerge/EbuildMerge.py::_merge_exit`,
    // `_emerge/PackageMerge.py::_install_exit`,
    // `Scheduler.py::_do_merge_exit`; oracle
    // `LLM/evidence/2026-10-21-f459/`): a binary merge whose
    // `pkg_postinst` dies still lands (files and vdb entry) but the
    // entry reports the postinst marker, so the loop prints
    // `>>> Completed`, skips the world record and keeps the builddir.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let entry = graph_entry_cat(
        "dev-util",
        "f459-postinstfail",
        CandidateSource::Binary,
        "1",
    );
    let err = merge_one_binary_entry(MergeOneBinaryEntryArgs {
        entry: &entry,
        config: &Config::default(),
        root: &root,
        pkgdir: &fixtures_root().join("pkgdir"),
        portage_tmpdir: &tmp.join("portage_tmpdir"),
        merge_options: &MergeOptions::default(),
        progress: mrg_director::MergeProgress::single(),
        display: &crate::emerge_build::StatusDisplay::for_tests(),
    })
    .unwrap_err();
    assert!(
        crate::emerge_build::is_postinst_failure(&err),
        "the postinst marker, not a plain merge failure: {err}"
    );
    // The merge landed: the vdb entry is live ...
    assert!(
        root.join("var/db/pkg/dev-util/f459-postinstfail-1/CONTENTS")
            .is_file()
    );
    // ... but the builddir is kept (bug #704866), and the elog the
    // end-of-run `Messages` flush reads carries `FAILED postinst`.
    assert!(
        tmp.join("portage_tmpdir/portage/dev-util/f459-postinstfail-1")
            .is_dir(),
        "the builddir must be kept"
    );
    let logging = std::fs::read_to_string(
        tmp.join("portage_tmpdir/portage/dev-util/f459-postinstfail-1/temp/logging/postinst"),
    )
    .unwrap();
    assert!(
        logging.starts_with("ERROR FAILED postinst:"),
        "the elog heads the phase file: {logging:?}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_one_binary_entry_builds_under_the_entrys_own_portage_tmpdir() {
    // (Portage `_emerge/Binpkg.py::_start` reads
    // `settings["PORTAGE_TMPDIR"]` after `setcpv`, so `package.env`
    // moves the binary entry's build dir; oracle
    // `LLM/evidence/2026-10-21-r463/`). The matched directory need not
    // exist: `Binpkg` runs no `_check_temp_dir`, the merge creates it.
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let entry_tmp = tmp.join("entry-tmp");
    let entry = graph_entry_cat(
        "dev-util",
        "f459-postinstfail",
        CandidateSource::Binary,
        "1",
    );
    let options = MergeOptions {
        package_env_vars: vec![(
            "dev-util/f459-postinstfail".to_string(),
            vec![(
                "PORTAGE_TMPDIR".to_string(),
                entry_tmp.to_str().unwrap().to_string(),
            )],
        )],
        ..MergeOptions::default()
    };
    let err = merge_one_binary_entry(MergeOneBinaryEntryArgs {
        entry: &entry,
        config: &Config::default(),
        root: &root,
        pkgdir: &fixtures_root().join("pkgdir"),
        portage_tmpdir: &tmp.join("run-tmp"),
        merge_options: &options,
        progress: mrg_director::MergeProgress::single(),
        display: &crate::emerge_build::StatusDisplay::for_tests(),
    })
    .unwrap_err();
    assert!(crate::emerge_build::is_postinst_failure(&err), "{err}");
    assert!(
        entry_tmp
            .join("portage/dev-util/f459-postinstfail-1")
            .is_dir(),
        "the kept builddir is under the entry's tmpdir"
    );
    assert!(!tmp.join("run-tmp/portage").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_binpkg_runs_pkg_setup_then_preinst_then_postinst() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();

    let outcome = ebuild_merge::merge_binpkg(
        &fixtures_root().join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2"),
        &root,
        &tmp.join("portage_tmpdir"),
        &MergeOptions::default(),
    )
    .expect("merge succeeds");
    assert_eq!(outcome.status, 0);

    assert!(root.join("usr/share/binpkgrmpkg/payload-1.0.txt").is_file());
    // Each hook appends its own `<phase>-<PVR>` line, in call order.
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/binpkgrmpkg.log")).unwrap(),
        "setup-1.0\npreinst-1.0\npostinst-1.0\n"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// `pkg_pretend` runs for a binary package too, folded into `merge_binpkg`'s
/// hook chain before `pkg_setup`; the fixture proves it ran at the right point.
#[test]
fn merge_binpkg_runs_pkg_pretend_before_pkg_setup() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();

    let outcome = ebuild_merge::merge_binpkg(
        &fixtures_root().join("pkgdir/dev-libs/binpkgpretendpkg-1.0.tbz2"),
        &root,
        &tmp.join("portage_tmpdir"),
        &MergeOptions::default(),
    )
    .expect("merge succeeds");
    assert_eq!(outcome.status, 0);

    assert!(
        root.join("usr/share/binpkgpretendpkg/payload.txt")
            .is_file()
    );
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/binpkgpretendpkg.log")).unwrap(),
        "pretend\nsetup\npreinst\npostinst\n"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// The vdb `environment.bz2` is regenerated from the live merge-time
/// environment, so it carries merge-time `FEATURES`, not build-time ones.
#[test]
fn merge_binpkg_regenerates_a_curated_merge_time_vdb_environment() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();

    let opts = MergeOptions {
        features: "mergetimefeat splitdebug".to_string(),
        ..MergeOptions::default()
    };
    let outcome = ebuild_merge::merge_binpkg(
        &fixtures_root().join("pkgdir/dev-libs/binpkgpretendpkg-1.0.tbz2"),
        &root,
        &tmp.join("portage_tmpdir"),
        &opts,
    )
    .expect("merge succeeds");
    assert_eq!(outcome.status, 0);

    let env_bz2 = root.join("var/db/pkg/dev-libs/binpkgpretendpkg-1.0/environment.bz2");
    let out = std::process::Command::new("bzip2")
        .args(["-dc", "--"])
        .arg(&env_bz2)
        .output()
        .expect("bunzip2 the vdb environment");
    let env = String::from_utf8_lossy(&out.stdout);

    assert!(
        env.contains(r#"FEATURES="mergetimefeat splitdebug""#),
        "vdb environment must carry the merge-time FEATURES, got:\n{}",
        env.lines()
            .filter(|l| l.contains("FEATURES="))
            .collect::<Vec<_>>()
            .join("\n")
    );
    // The brush-wrapper's own `___`-prefixed locals must not leak.
    assert!(
        !env.contains("___sfe_") && !env.contains("___save_and_filter_ebuild_env"),
        "the env-regeneration wrapper's internals leaked into the vdb env"
    );
    // The phase env is filtered to the whitelist, so a non-whitelisted
    // process-env var never reaches the regenerated vdb env.
    assert!(
        std::env::var_os("CARGO_MANIFEST_DIR").is_some(),
        "test precondition: CARGO_MANIFEST_DIR is set under `cargo test`"
    );
    assert!(
        !env.contains("CARGO_MANIFEST_DIR"),
        "a non-whitelisted process-env var leaked into the vdb environment"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A binary merge's calling env is narrowed to the whitelist, so a
/// harness/portuale-only key in `build_env` never reaches the vdb env.
#[test]
fn merge_binpkg_filters_non_whitelisted_build_env_from_the_vdb_environment() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();

    let opts = MergeOptions {
        features: "mergetimefeat".to_string(),
        build_env: vec![
            (
                "CARGO_MANIFEST_DIR".to_string(),
                "/tmp/not-whitelisted".to_string(),
            ),
            ("L1_SKIP_PORTAGE_UPGRADE".to_string(), "0".to_string()),
            ("FEATURES".to_string(), "mergetimefeat".to_string()),
        ],
        ..MergeOptions::default()
    };
    let outcome = ebuild_merge::merge_binpkg(
        &fixtures_root().join("pkgdir/dev-libs/binpkgpretendpkg-1.0.tbz2"),
        &root,
        &tmp.join("portage_tmpdir"),
        &opts,
    )
    .expect("merge succeeds");
    assert_eq!(outcome.status, 0);

    let env_bz2 = root.join("var/db/pkg/dev-libs/binpkgpretendpkg-1.0/environment.bz2");
    let out = std::process::Command::new("bzip2")
        .args(["-dc", "--"])
        .arg(&env_bz2)
        .output()
        .expect("bunzip2 the vdb environment");
    let env = String::from_utf8_lossy(&out.stdout);
    assert!(
        !env.contains("CARGO_MANIFEST_DIR") && !env.contains("L1_SKIP_PORTAGE_UPGRADE"),
        "non-whitelisted build_env keys must be filtered from the vdb env"
    );
    assert!(
        env.contains(r#"FEATURES="mergetimefeat""#),
        "whitelisted FEATURES must survive the filter"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_binpkg_replace_runs_the_replaced_versions_pkg_prerm_and_pkg_postrm() {
    let tmp = tempdir();
    let root = tmp.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let portage_tmpdir = tmp.join("portage_tmpdir");

    // Install 1.0, then merge 2.0 over it (same slot).
    ebuild_merge::merge_binpkg(
        &fixtures_root().join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2"),
        &root,
        &portage_tmpdir,
        &MergeOptions::default(),
    )
    .expect("1.0 merges");
    let outcome = ebuild_merge::merge_binpkg(
        &fixtures_root().join("pkgdir/dev-libs/binpkgrmpkg-2.0.tbz2"),
        &root,
        &portage_tmpdir,
        &MergeOptions::default(),
    )
    .expect("2.0 merges");
    assert_eq!(outcome.status, 0);

    // 2.0 replaced 1.0 in the vdb; 1.0's own file is unmerged.
    assert!(
        root.join("var/db/pkg/dev-libs/binpkgrmpkg-2.0/CONTENTS")
            .is_file()
    );
    assert!(!root.join("var/db/pkg/dev-libs/binpkgrmpkg-1.0").exists());
    assert!(root.join("usr/share/binpkgrmpkg/payload-2.0.txt").is_file());
    assert!(!root.join("usr/share/binpkgrmpkg/payload-1.0.txt").exists());

    // The full interleaving: 2.0 setup+preinst, then 1.0's prerm+postrm (from
    // 1.0's own vdb-stored environment, inside the replace loop), then 2.0
    // postinst.
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/binpkgrmpkg.log")).unwrap(),
        "setup-1.0\npreinst-1.0\npostinst-1.0\n\
             setup-2.0\npreinst-2.0\nprerm-1.0\npostrm-1.0\npostinst-2.0\n"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn merge_binpkg_replaces_a_same_slot_installed_version() {
    let tmp = tempdir();
    let root = tmp.join("root");

    // An older same-slot version already installed: it owns one file the new
    // binpkg also ships (a shared path) and one it does not (a genuine orphan).
    let pkgshare = root.join("usr/share/packagepkg");
    std::fs::create_dir_all(&pkgshare).unwrap();
    std::fs::write(pkgshare.join("hello.txt"), "old hello\n").unwrap();
    std::fs::write(pkgshare.join("old-only.txt"), "gone after upgrade\n").unwrap();

    let installed = root.join("var/db/pkg/dev-libs/packagepkg-0.9");
    std::fs::create_dir_all(&installed).unwrap();
    std::fs::write(installed.join("SLOT"), "0\n").unwrap();
    std::fs::write(installed.join("COUNTER"), "1").unwrap();
    std::fs::write(installed.join("PF"), "packagepkg-0.9\n").unwrap();
    std::fs::write(installed.join("CATEGORY"), "dev-libs\n").unwrap();
    std::fs::write(
        installed.join("CONTENTS"),
        "dir /usr\ndir /usr/share\ndir /usr/share/packagepkg\n\
             obj /usr/share/packagepkg/hello.txt 0000 0\n\
             obj /usr/share/packagepkg/old-only.txt 0000 0\n",
    )
    .unwrap();

    let outcome = ebuild_merge::merge_binpkg(
        &fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2"),
        &root,
        &tmp.join("pt"),
        &MergeOptions::default(),
    )
    .expect("replace merge succeeds");
    assert_eq!(outcome.status, 0);

    // The new version is in the vdb; the old one is gone.
    assert!(
        root.join("var/db/pkg/dev-libs/packagepkg-1.0/CONTENTS")
            .is_file()
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/packagepkg-0.9").exists(),
        "the replaced version's vdb entry is removed"
    );

    // A file only the old version owned is unmerged; a file the new
    // version now owns survives with the new version's content.
    assert!(
        !pkgshare.join("old-only.txt").exists(),
        "the orphaned file is unmerged"
    );
    let hello = pkgshare.join("hello.txt");
    assert!(
        hello.is_file(),
        "the shared file the new version owns stays"
    );
    assert!(std::fs::read_to_string(&hello).unwrap().contains("hello"));
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn download_and_verify_runs_the_configured_fetchcommand_into_partial() {
    // Portage 3.0.82.2 (LLM/evidence/2026-10-20-b428, `f-fetchcommand`): the
    // FETCHCOMMAND runs with DISTDIR=<dir>, FILE=<name>.partial, then the
    // file is renamed once verified.
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    let body = std::fs::read(fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2")).unwrap();
    let mut routes = HashMap::new();
    routes.insert("/dev-libs/packagepkg-1.0.tbz2".to_string(), body.clone());
    let (base, _h) = serve(routes, 4);
    let marker = tmp.join("ran");
    let script = tmp.join("fc.sh");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho \"$1 $2\" > {}\nexec wget -q -O \"$1/$2\" \"$3\"\n",
            marker.display()
        ),
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut config = Config::default();
    config.other_vars.insert(
        "FETCHCOMMAND".to_string(),
        format!("sh {} ${{DISTDIR}} ${{FILE}} ${{URI}}", script.display()),
    );
    let record: HashMap<String, String> = [
        ("SIZE", "4618"),
        ("MD5", "54cab52a68eda02d7d41561b8f7d318a"),
        ("PATH", "dev-libs/packagepkg-1.0.tbz2"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let got = download_and_verify(DownloadAndVerifyArgs {
        sync_uri: &base,
        record: &record,
        category: "dev-libs",
        package: "packagepkg",
        version: "1.0",
        pkgdir: &pkgdir,
        config: &config,
    })
    .unwrap();
    assert_eq!(got, pkgdir.join("dev-libs/packagepkg-1.0.tbz2"));
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap().trim(),
        format!(
            "{} packagepkg-1.0.tbz2.partial",
            pkgdir.join("dev-libs").display()
        )
    );
    assert!(!pkgdir.join("dev-libs/packagepkg-1.0.tbz2.partial").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn local_index_record_sees_a_rewritten_packages_index() {
    // The cached local index is reused while the file identity is
    // unchanged; an atomic rewrite (new inode) reparses it so the digest
    // record reflects the new index, like Portage's `_local_pkgindex`.
    // Portage: lib/portage/dbapi/bintree.py, _local_pkgindex_metadata
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(pkgdir.join("dev-libs")).unwrap();
    let binpkg = pkgdir.join("dev-libs/a-1.gpkg.tar");
    std::fs::write(&binpkg, b"file").unwrap();
    let write_index = |md5: &str, sha512: Option<&str>| {
        let mut stanza = format!(
            "TIMESTAMP: 0\n\nCPV: dev-libs/a-1\nSLOT: 0\nSIZE: 4\n_mtime_: 1\nPATH: dev-libs/a-1.gpkg.tar\nMD5: {md5}\n"
        );
        if let Some(sha) = sha512 {
            stanza.push_str(&format!("SHA512: {sha}\n"));
        }
        let new_path = pkgdir.join("Packages.new");
        std::fs::write(&new_path, stanza).unwrap();
        std::fs::rename(&new_path, pkgdir.join("Packages")).unwrap();
    };
    write_index("old", None);
    let first = local_index_record(LocalIndexRecordArgs {
        pkgdir: &pkgdir,
        category: "dev-libs",
        package: "a",
        version: "1",
        build_id: None,
        binpkg_path: &binpkg,
    })
    .expect("record exists");
    assert_eq!(first.get("MD5").map(String::as_str), Some("old"));
    assert!(!first.contains_key("SHA512"));

    write_index("new", Some("zero"));
    let second = local_index_record(LocalIndexRecordArgs {
        pkgdir: &pkgdir,
        category: "dev-libs",
        package: "a",
        version: "1",
        build_id: None,
        binpkg_path: &binpkg,
    })
    .expect("record exists");
    assert_eq!(second.get("MD5").map(String::as_str), Some("new"));
    assert_eq!(second.get("SHA512").map(String::as_str), Some("zero"));
}

#[test]
fn verified_digest_names_sort_uppercase_hashes_before_size() {
    let rec = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    assert_eq!(
        verified_digest_names_filtered(&rec(&[("SIZE", "1"), ("SHA1", "x"), ("MD5", "y")]), None),
        Some(vec!["MD5".into(), "SHA1".into(), "size".into()])
    );
    assert_eq!(
        verified_digest_names_filtered(&rec(&[("SIZE", "1")]), None),
        Some(vec!["size".into()])
    );
    // No parseable SIZE: Portage verifies nothing and prints no line.
    assert_eq!(
        verified_digest_names_filtered(&rec(&[("MD5", "y")]), None),
        None
    );
    // (d): PORTAGE_CHECKSUM_FILTER filters hashes while preserving at least one.
    assert_eq!(
        verified_digest_names_filtered(
            &rec(&[("SIZE", "1"), ("SHA1", "x"), ("MD5", "y")]),
            Some("-md5")
        ),
        Some(vec!["SHA1".into(), "size".into()])
    );
    assert_eq!(
        verified_digest_names_filtered(
            &rec(&[("SIZE", "1"), ("SHA1", "x"), ("MD5", "y")]),
            Some("-*")
        )
        .map(|v| v.len()),
        Some(2),
        "at least one hash plus size must survive -*"
    );
}

/// A record with `SIZE`, `RMD160`, `WHIRLPOOL` and `SHA512` prints all
/// three hashes before `size`, ASCII-sorted the way Portage joins
/// `sorted(self._digests)`; `PORTAGE_CHECKSUM_FILTER="RMD160"` narrows
/// the line to `RMD160 size`.
// Portage: `lib/_emerge/BinpkgVerifier.py`, `_display_success`; `lib/portage/dbapi/bintree.py`, `_get_digests`
#[test]
fn success_line_lists_rmd160_and_whirlpool() {
    let rec = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };
    let record = rec(&[
        ("SIZE", "16"),
        ("RMD160", "r"),
        ("WHIRLPOOL", "w"),
        ("SHA512", "s"),
    ]);
    assert_eq!(
        verified_digest_names_filtered(&record, None),
        Some(vec![
            "RMD160".into(),
            "SHA512".into(),
            "WHIRLPOOL".into(),
            "size".into()
        ])
    );
    assert_eq!(
        verified_digest_names_filtered(&record, Some("RMD160")),
        Some(vec!["RMD160".into(), "size".into()])
    );
}

#[test]
fn binrepo_fetchcommand_and_resumecommand_override_global_config_and_equal_timestamp_notes_up_to_date()
 {
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    let root = tmp.join("root");
    let body = std::fs::read(fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2")).unwrap();
    let pkg_index = "TIMESTAMP: 42\nVERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/packagepkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n";
    let mut routes = HashMap::new();
    routes.insert("/Packages".to_string(), pkg_index.as_bytes().to_vec());
    routes.insert("/dev-libs/packagepkg-1.0.tbz2".to_string(), body.clone());
    let (base, _h) = serve(routes, 6);
    let marker = tmp.join("ran");
    let fc_script = tmp.join("fc.sh");
    std::fs::write(
        &fc_script,
        format!(
            "#!/bin/sh\necho \"FC $1 $2\" >> {}\nexec wget -q -O \"$1/$2\" \"$3\"\n",
            marker.display()
        ),
    )
    .unwrap();
    let rc_script = tmp.join("rc.sh");
    std::fs::write(
        &rc_script,
        format!(
            "#!/bin/sh\necho \"RC $1 $2\" >> {}\nexec wget -q -O \"$1/$2\" \"$3\"\n",
            marker.display()
        ),
    )
    .unwrap();
    let binrepo = BinRepo {
        name: "perrepo".to_string(),
        sync_uri: base.clone(),
        priority: 1,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: Some(format!(
            "sh {} ${{DISTDIR}} ${{FILE}} ${{URI}}",
            fc_script.display()
        )),
        resumecommand: Some(format!(
            "sh {} ${{DISTDIR}} ${{FILE}} ${{URI}}",
            rc_script.display()
        )),
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let cached = binrepo.packages_dir(&root).join("Packages");
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, pkg_index).unwrap();
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: false,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    });
    assert_eq!(
        outcome.stdout_note.as_deref(),
        Some("[perrepo] Local copy of remote index is up-to-date and will be used.\n")
    );

    let mut config = Config {
        binrepos: vec![binrepo],
        ..Default::default()
    };
    config
        .other_vars
        .insert("FETCHCOMMAND".into(), "/bin/false ${FILE}".into());
    config
        .other_vars
        .insert("RESUMECOMMAND".into(), "/bin/false ${FILE}".into());
    let record: HashMap<String, String> = [
        ("SIZE", "4618"),
        ("MD5", "54cab52a68eda02d7d41561b8f7d318a"),
        ("PATH", "dev-libs/packagepkg-1.0.tbz2"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    // Pre-seed `.partial` so the first call exercises `resumecommand`, then
    // remove the downloaded file so the second exercises `fetchcommand`.
    let partial = pkgdir.join("dev-libs/packagepkg-1.0.tbz2.partial");
    std::fs::create_dir_all(partial.parent().unwrap()).unwrap();
    std::fs::write(&partial, b"part").unwrap();
    let got1 = download_and_verify(DownloadAndVerifyArgs {
        sync_uri: &base,
        record: &record,
        category: "dev-libs",
        package: "packagepkg",
        version: "1.0",
        pkgdir: &pkgdir,
        config: &config,
    })
    .unwrap();
    std::fs::remove_file(&got1).unwrap();
    let _got2 = download_and_verify(DownloadAndVerifyArgs {
        sync_uri: &base,
        record: &record,
        category: "dev-libs",
        package: "packagepkg",
        version: "1.0",
        pkgdir: &pkgdir,
        config: &config,
    })
    .unwrap();
    let log = std::fs::read_to_string(&marker).unwrap();
    assert!(log.contains("RC ") && log.contains("FC "), "log: {log}");
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn binrepo_download_dir_follows_location_then_binhost_then_default() {
    let root = "/r";
    let pkgdir = Path::new("/p");
    let mut repo = portage_profile::BinRepo {
        name: "bh".into(),
        sync_uri: "http://x".into(),
        priority: 0,
        location: Some("/loc".into()),
        verify_signature: true,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let mut config = Config::default();
    assert_eq!(
        binrepo_download_dir(&config, &repo, root, pkgdir),
        Path::new("/loc")
    );
    repo.location = None;
    assert_eq!(
        binrepo_download_dir(&config, &repo, root, pkgdir),
        Path::new("/r/var/cache/binhost/bh")
    );
    assert_eq!(
        binrepo_download_dir(&config, &repo, "", pkgdir),
        Path::new("/var/cache/binhost/bh")
    );
    config
        .other_vars
        .insert("PORTAGE_BINHOST".into(), "http://x".into());
    assert_eq!(binrepo_download_dir(&config, &repo, root, pkgdir), pkgdir);
}

#[test]
fn download_and_verify_fetches_then_size_and_md5_checks() {
    // Committed fixture .tbz2 digests (`md5sum`/`sha1sum`, not invented).
    const FIXTURE_MD5: &str = "54cab52a68eda02d7d41561b8f7d318a";
    const FIXTURE_SHA1: &str = "750847f2903fcc4f84bc657c6bb172501c4db490";
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    let body = std::fs::read(fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2")).unwrap();
    let mut routes = HashMap::new();
    routes.insert("/dev-libs/packagepkg-1.0.tbz2".to_string(), body.clone());
    let (base, _h) = serve(routes, 4);

    let record = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    };

    // SIZE + matching MD5 + matching SHA1 -> ok.
    let ok = record(&[
        ("SIZE", "4618"),
        ("MD5", FIXTURE_MD5),
        ("SHA1", FIXTURE_SHA1),
        ("PATH", "dev-libs/packagepkg-1.0.tbz2"),
    ]);
    let got = download_and_verify(DownloadAndVerifyArgs {
        sync_uri: &base,
        record: &ok,
        category: "dev-libs",
        package: "packagepkg",
        version: "1.0",
        pkgdir: &pkgdir,
        config: &Config::default(),
    })
    .unwrap();
    assert_eq!(got, pkgdir.join("dev-libs/packagepkg-1.0.tbz2"));
    assert_eq!(std::fs::metadata(&got).unwrap().len(), 4618);

    std::fs::remove_file(&got).unwrap();

    // Wrong SIZE -> rejected, file removed.
    let bad_size = record(&[
        ("SIZE", "9999"),
        ("MD5", FIXTURE_MD5),
        ("PATH", "dev-libs/packagepkg-1.0.tbz2"),
    ]);
    let err = download_and_verify(DownloadAndVerifyArgs {
        sync_uri: &base,
        record: &bad_size,
        category: "dev-libs",
        package: "packagepkg",
        version: "1.0",
        pkgdir: &pkgdir,
        config: &Config::default(),
    })
    .unwrap_err()
    .to_string();
    assert!(err.contains("!= index SIZE 9999"), "{err}");
    assert!(!pkgdir.join("dev-libs/packagepkg-1.0.tbz2").is_file());
    assert!(!pkgdir.join("dev-libs/packagepkg-1.0.tbz2.partial").exists());

    // Right SIZE, wrong MD5 -> rejected, file removed.
    let bad_md5 = record(&[
        ("SIZE", "4618"),
        ("MD5", "00000000000000000000000000000000"),
        ("PATH", "dev-libs/packagepkg-1.0.tbz2"),
    ]);
    let err = download_and_verify(DownloadAndVerifyArgs {
        sync_uri: &base,
        record: &bad_md5,
        category: "dev-libs",
        package: "packagepkg",
        version: "1.0",
        pkgdir: &pkgdir,
        config: &Config::default(),
    })
    .unwrap_err()
    .to_string();
    assert!(err.contains("MD5 mismatch"), "{err}");
    assert!(!pkgdir.join("dev-libs/packagepkg-1.0.tbz2").is_file());

    // Right SIZE + MD5, wrong SHA1 -> rejected, file removed (every digest
    // present is verified, not just MD5).
    let bad_sha1 = record(&[
        ("SIZE", "4618"),
        ("MD5", FIXTURE_MD5),
        ("SHA1", "0000000000000000000000000000000000000000"),
        ("PATH", "dev-libs/packagepkg-1.0.tbz2"),
    ]);
    let err = download_and_verify(DownloadAndVerifyArgs {
        sync_uri: &base,
        record: &bad_sha1,
        category: "dev-libs",
        package: "packagepkg",
        version: "1.0",
        pkgdir: &pkgdir,
        config: &Config::default(),
    })
    .unwrap_err()
    .to_string();
    assert!(err.contains("SHA1 mismatch"), "{err}");
    assert!(!pkgdir.join("dev-libs/packagepkg-1.0.tbz2").is_file());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn download_and_verify_renames_a_digest_mismatch_to_the_failure_name() {
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    let body = std::fs::read(fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2")).unwrap();
    let mut routes = HashMap::new();
    routes.insert("/dev-libs/packagepkg-1.0.tbz2".to_string(), body.clone());
    let (base, handle) = serve(routes, 1);
    let record: HashMap<String, String> = [
        ("SIZE", "4618"),
        ("MD5", "00000000000000000000000000000000"),
        ("PATH", "dev-libs/packagepkg-1.0.tbz2"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect();
    let err = download_and_verify(DownloadAndVerifyArgs {
        sync_uri: &base,
        record: &record,
        category: "dev-libs",
        package: "packagepkg",
        version: "1.0",
        pkgdir: &pkgdir,
        config: &Config::default(),
    })
    .unwrap_err()
    .to_string();
    handle.join().unwrap();
    assert!(err.contains("MD5 mismatch"), "{err}");
    assert!(err.contains("_checksum_failure_"), "{err}");
    let dir = pkgdir.join("dev-libs");
    let failures: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("packagepkg-1.0.tbz2.partial._checksum_failure_."))
        .collect();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(std::fs::read(dir.join(&failures[0])).unwrap(), body);
    assert!(!dir.join("packagepkg-1.0.tbz2").exists());
    assert!(!dir.join("packagepkg-1.0.tbz2.partial").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn download_and_verify_refuses_a_record_without_size_and_checksum_after_the_fetch() {
    // The file IS fetched, then refused with rc 1, and the `.partial`
    // stays. The same for no digest at all, SIZE only and checksum only.
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    let body = std::fs::read(fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2")).unwrap();
    for pairs in [
        vec![],
        vec![("SIZE", "4618")],
        vec![("MD5", "54cab52a68eda02d7d41561b8f7d318a")],
    ] {
        let mut routes = HashMap::new();
        routes.insert("/dev-libs/packagepkg-1.0.tbz2".to_string(), body.clone());
        let (base, h) = serve(routes, 1);
        let mut record: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        record.insert("PATH".into(), "dev-libs/packagepkg-1.0.tbz2".into());
        let err = download_and_verify(DownloadAndVerifyArgs {
            sync_uri: &base,
            record: &record,
            category: "dev-libs",
            package: "packagepkg",
            version: "1.0",
            pkgdir: &pkgdir,
            config: &Config::default(),
        })
        .unwrap_err();
        h.join().unwrap();
        let partial = pkgdir.join("dev-libs/packagepkg-1.0.tbz2.partial");
        match err {
            DownloadError::MissingDigests { partial: p } => assert_eq!(p, partial),
            DownloadError::Other(e) => panic!("{pairs:?}: {e}"),
        }
        assert!(partial.is_file(), "{pairs:?}: the .partial is left behind");
        assert!(!pkgdir.join("dev-libs/packagepkg-1.0.tbz2").exists());
        std::fs::remove_file(&partial).unwrap();
    }
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn download_and_verify_names_the_uncreatable_destination_directory() {
    // A regular file standing where the destination parent directory
    // must be created makes `create_dir_all` fail even for root
    // (ENOTDIR), so the error names that directory instead of the lock
    // file the download never reaches.
    let tmp = tempdir();
    let pkgdir = tmp.join("pkgdir");
    std::fs::write(&pkgdir, b"not a directory").unwrap();
    let served = tmp.join("binhost");
    std::fs::create_dir_all(served.join("dev-libs")).unwrap();
    let body = b"payload";
    std::fs::write(served.join("dev-libs/pkg-1.0.tbz2"), body).unwrap();
    let digest = {
        use md5::Digest as _;
        portage_util::hex_lower(&md5::Md5::digest(body))
    };
    let record: HashMap<String, String> = [
        ("SIZE", body.len().to_string()),
        ("MD5", digest),
        ("PATH", "dev-libs/pkg-1.0.tbz2".to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let sync_uri = format!("file://{}", served.display());
    let err = download_and_verify(DownloadAndVerifyArgs {
        sync_uri: &sync_uri,
        record: &record,
        category: "dev-libs",
        package: "pkg",
        version: "1.0",
        pkgdir: &pkgdir,
        config: &Config::default(),
    })
    .expect_err("an uncreatable destination directory must fail");
    let text = err.to_string();
    let parent = pkgdir.join("dev-libs");
    assert!(
        text.starts_with(&format!("{}: ", parent.display())),
        "the error names the uncreatable directory, got: {text}"
    );
    assert!(
        !text.contains(".portage_lockfile"),
        "the lock is never attempted before the directory exists: {text}"
    );
}

#[test]
fn pretend_fetch_reuses_a_verified_final_in_a_read_only_download_dir() {
    use std::os::unix::fs::PermissionsExt as _;
    // A read-only download directory cannot host the lock file, yet it
    // admits no concurrent writer either, so the pretend fetch reuses
    // the verified final instead of failing on the lock.
    let tmp = tempdir();
    let served = tmp.join("binhost");
    std::fs::create_dir_all(served.join("dev-libs")).unwrap();
    let body = b"payload";
    let source = served.join("dev-libs/pkg-1.0.tbz2");
    std::fs::write(&source, body).unwrap();
    let digest = {
        use md5::Digest as _;
        portage_util::hex_lower(&md5::Md5::digest(body))
    };
    std::fs::write(
            served.join("Packages"),
            format!(
                "TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/pkg-1.0\nDEFINED_PHASES: -\nEAPI: 8\nMD5: {digest}\nPATH: dev-libs/pkg-1.0.tbz2\nREPO: testrepo\nSIZE: {}\nSLOT: 0\n",
                body.len()
            ),
        )
        .unwrap();
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(pkgdir.join("dev-libs")).unwrap();
    let final_path = pkgdir.join("dev-libs/pkg-1.0.tbz2");
    std::fs::write(&final_path, body).unwrap();
    let config = Config {
        binrepos: vec![BinRepo {
            name: "test".into(),
            sync_uri: format!("file://{}", served.display()),
            location: Some(pkgdir.display().to_string()),
            verify_signature: false,
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut entry = graph_entry("pkg", CandidateSource::Binary, "1.0");
    entry.remote_binary = true;
    let log = tmp.join("pretend.log");
    std::fs::write(&log, b"").unwrap();
    // The binhost no longer serves the file, so only the reused final
    // can satisfy the fetch. The destination's own directory is
    // read-only, so no lock file can be created beside it.
    std::fs::remove_file(&source).unwrap();
    let dest_dir = pkgdir.join("dev-libs");
    let original = std::fs::metadata(&dest_dir).unwrap().permissions().mode();
    std::fs::set_permissions(&dest_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let result = fetch_remote_binpkg_for_pretend(FetchRemoteBinpkgArgs {
        entry: &entry,
        version: "1.0",
        config: &config,
        root: tmp.path(),
        pkgdir: &pkgdir,
        log_path: &log,
        merge_options: &MergeOptions::default(),
    });
    std::fs::set_permissions(&dest_dir, std::fs::Permissions::from_mode(original)).unwrap();
    let reused = result.expect("a read-only download dir reuses its verified final");
    assert_eq!(reused, final_path);
    assert_eq!(std::fs::read(&reused).unwrap(), body);
    assert!(
        !pkgdir
            .join("dev-libs/.pkg-1.0.tbz2.portage_lockfile")
            .exists(),
        "the read-only directory holds no lock file"
    );
}

#[test]
fn download_and_verify_refuses_a_tampered_payload_on_any_supported_digest() {
    // Portage verifies every digest the remote record carries, not
    // just MD5/SHA1: SIZE plus only SHA512 (or only BLAKE2B) with a
    // tampered payload is refused. `file://` serves the bytes without
    // an HTTP server.
    // Portage: _emerge/BinpkgVerifier.py, _start;
    // lib/portage/checksum.py, verify_all
    let tmp = tempdir();
    let binhost = tmp.join("binhost");
    let body = b"tampered-payload";
    std::fs::create_dir_all(binhost.join("dev-libs")).unwrap();
    std::fs::write(binhost.join("dev-libs/tamp-1.0.tbz2"), body).unwrap();
    let pkgdir = tmp.join("pkgdir");
    let record = |pairs: &[(&str, &str)]| -> HashMap<String, String> {
        let mut record: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        record.insert("PATH".into(), "dev-libs/tamp-1.0.tbz2".into());
        record
    };
    let fetch = |record: &HashMap<String, String>| {
        download_and_verify(DownloadAndVerifyArgs {
            sync_uri: &format!("file://{}", binhost.display()),
            record,
            category: "dev-libs",
            package: "tamp",
            version: "1.0",
            pkgdir: &pkgdir,
            config: &Config::default(),
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
    };
    // One import covers both hashers: sha2/blake2 re-export the same
    // `digest::Digest` trait.
    use sha2::Digest as _;
    let sha512: String = sha2::Sha512::digest(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let blake2b: String = blake2::Blake2b512::digest(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    // Right SIZE, wrong SHA512 alone: refused, nothing kept.
    let err = fetch(&record(&[("SIZE", "16"), ("SHA512", &"0".repeat(128))]))
        .expect_err("tampered payload with wrong SHA512 must fail");
    assert!(err.contains("SHA512 mismatch"), "{err}");
    // Right SIZE, wrong BLAKE2B alone: refused, nothing kept.
    let err = fetch(&record(&[("SIZE", "16"), ("BLAKE2B", &"0".repeat(128))]))
        .expect_err("tampered payload with wrong BLAKE2B must fail");
    assert!(err.contains("BLAKE2B mismatch"), "{err}");
    // Right SIZE plus the matching SHA512 alone: verified and renamed.
    fetch(&record(&[("SIZE", "16"), ("SHA512", &sha512)])).expect("matching SHA512 must verify");
    assert!(pkgdir.join("dev-libs/tamp-1.0.tbz2").is_file());
    std::fs::remove_file(pkgdir.join("dev-libs/tamp-1.0.tbz2")).unwrap();
    // Right SIZE plus the matching BLAKE2B alone: verified and renamed.
    fetch(&record(&[("SIZE", "16"), ("BLAKE2B", &blake2b)])).expect("matching BLAKE2B must verify");
    assert!(pkgdir.join("dev-libs/tamp-1.0.tbz2").is_file());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_binhost_indexes_decompresses_a_packages_gz() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let plain = b"TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/foo-1.0\n\n".to_vec();
    // Genuine `gzip` output of `plain`.
    let mut gz_child = std::process::Command::new("gzip")
        .arg("-c")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        gz_child.stdin.take().unwrap().write_all(&plain).unwrap();
    }
    let gz = gz_child.wait_with_output().unwrap().stdout;

    let mut routes = HashMap::new();
    routes.insert("/Packages.gz".to_string(), gz);
    let (base, _h) = serve(routes, 1);

    let binrepo = BinRepo {
        name: "test".to_string(),
        sync_uri: base.clone(),
        priority: 1,
        location: None,
        verify_signature: true,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: std::slice::from_ref(&binrepo),
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    let cached = binrepo.packages_dir(&root).join("Packages");
    // The promoted index is cached with a fresh DOWNLOAD_TIMESTAMP header, so
    // it differs from the served bytes by exactly that line.
    let (header, entries) =
        portage_repo::parse_packages_index(&std::fs::read_to_string(&cached).unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].get("CPV").map(String::as_str),
        Some("dev-libs/foo-1.0")
    );
    assert!(
        header.contains_key("DOWNLOAD_TIMESTAMP"),
        "promotion stamps DOWNLOAD_TIMESTAMP"
    );
    assert!(!binrepo.packages_dir(&root).join("Packages.gz").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A binhost that answers every request after `delay`, one connection at
/// a time: `/Packages` is the index, every other path 404s.
fn slow_binhost(host: &str, index: Vec<u8>, delay: std::time::Duration) -> String {
    let listener = TcpListener::bind(format!("{host}:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            std::thread::sleep(delay);
            let (status, body) = if req.split_whitespace().nth(1) == Some("/Packages") {
                ("200 OK", index.clone())
            } else {
                ("404 Not Found", Vec::new())
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    format!("http://{host}:{port}")
}

/// Two binhosts that each take about a second to give their index are
/// refreshed in about one second, not two, and each lands in its own
/// cache: the waits overlap, the work after them stays in order.
#[test]
fn refresh_binhost_indexes_overlaps_the_waits_of_several_binhosts() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let delay = std::time::Duration::from_millis(350);
    let binrepos: Vec<BinRepo> = ["one", "two"]
        .iter()
        .enumerate()
        .map(|(n, name)| BinRepo {
            name: (*name).to_string(),
            // Another host each: the cache directory is named after it.
            sync_uri: slow_binhost(
                &format!("127.0.0.{}", n + 1),
                packages_index(&[&format!("CPV: dev-libs/{name}-1.0")]),
                delay,
            ),
            priority: n as i32 + 1,
            location: None,
            verify_signature: true,
            frozen: false,
            fetchcommand: None,
            resumecommand: None,
            getbinpkg_exclude: Vec::new(),
            getbinpkg_include: Vec::new(),
        })
        .collect();
    let started = std::time::Instant::now();
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: &binrepos,
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    let took = started.elapsed();
    for binrepo in &binrepos {
        let cached = std::fs::read_to_string(binrepo.packages_dir(&root).join("Packages")).unwrap();
        let (_, entries) = portage_repo::parse_packages_index(&cached);
        assert_eq!(entries.len(), 1, "{} is cached", binrepo.name);
    }
    // Each repo needs three requests (`.gz`, `.zst`, plain), 3 x 350 ms.
    // One after the other that is over 2.1 s; overlapped, about 1.05 s.
    assert!(
        took < std::time::Duration::from_millis(1900),
        "took {took:?}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_binhost_indexes_warns_immediately_on_a_corrupt_packages_gz() {
    // A downloaded-but-corrupt `Packages.gz` must NOT fall back to plain
    // `Packages`: Portage's `gzip.BadGzipFile` subclasses `OSError`
    // (verified against the stdlib), escaping to the outer handler. The stub
    // serves garbage for `.gz` and a valid plain index; no cache file may be
    // left at all.
    let tmp = tempdir();
    let root = tmp.join("root");
    let plain = b"TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 0\n\n".to_vec();
    let mut routes = HashMap::new();
    routes.insert("/Packages.gz".to_string(), b"this is not gzip\n".to_vec());
    routes.insert("/Packages".to_string(), plain);
    // The `.gz` attempt plus the never-made plain attempt's slot
    // (the helper thread just blocks on accept until teardown).
    let (base, _h) = serve(routes, 2);
    let binrepo = BinRepo {
        name: "test".to_string(),
        sync_uri: base.clone(),
        priority: 1,
        location: None,
        verify_signature: true,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: std::slice::from_ref(&binrepo),
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    assert!(
        !binrepo.packages_dir(&root).join("Packages").exists(),
        "a corrupt Packages.gz warns with no plain-Packages fallback"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_warns_with_the_untrimmed_sync_uri_but_fetches_stripped_urls() {
    // The warning keeps the configured trailing slash while fetches use the
    // stripped form: the stub 500s only stripped `/sub/...` paths, so the
    // `HTTP Error 500` detail proves the fetches hit stripped URLs and the
    // `from '.../sub/'` line proves the warning kept the slash.
    let tmp = tempdir();
    let root = tmp.join("root");
    let mut routes = HashMap::new();
    for path in ["/sub/Packages.gz", "/sub/Packages.zst", "/sub/Packages"] {
        routes.insert(
            path.to_string(),
            (
                "500 Internal Server Error".to_string(),
                b"stub 500\n".to_vec(),
            ),
        );
    }
    // One connection per attempt: Packages.gz + Packages.zst +
    // Packages (wget does not retry a 500).
    let (base, _h) = serve_with_status(routes, 3);
    let binrepo = BinRepo {
        name: "trail".to_string(),
        sync_uri: format!("{base}/sub/"),
        priority: 50,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let warning = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: false,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    })
    .stderr_warning
    .expect("a 500ing binhost warns");
    assert!(
        warning.contains(&format!("from '{base}/sub/'")),
        "warning keeps the configured trailing slash: {warning}"
    );
    assert!(
        warning.contains("HTTP Error 500: Internal Server Error"),
        "fetches hit the stripped URLs and recovered the status: {warning}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn wget_http_error_recovers_urllibs_http_error_shape() {
    // The shaped detail is byte-identical whenever the server sent a reason
    // phrase (verified against the stdlib); this transcript is a live `wget`
    // capture, not hand-written.
    let transcript = "--2026-09-27 06:19:14--  http://127.0.0.1:18765/Packages\n\
             Connecting to 127.0.0.1:18765... connected.\n\
             HTTP request sent, awaiting response... 500 Internal Server Error\n\
             2026-09-27 06:19:14 ERROR 500: Internal Server Error.\n";
    assert_eq!(
        wget_http_error(transcript).as_deref(),
        Some("HTTP Error 500: Internal Server Error")
    );
    // No response line (DNS failure, refused connection, ...): Portage
    // would print its own `URLError` string, which wget cannot reproduce --
    // the caller falls back to the fetch summary.
    assert_eq!(
        wget_http_error("wget: unable to resolve host address 'example.invalid'\n"),
        None
    );
    assert_eq!(wget_http_error(""), None);
}

#[test]
fn hide_binhost_passwd_masks_only_a_userinfo_password() {
    // Portage's `_hide_url_passwd` (`//user:secret@` -> `//user:*password*@`),
    // as the same single regex substitution.
    assert_eq!(
        hide_binhost_passwd("http://user:secret@host:1234/path"),
        "http://user:*password*@host:1234/path"
    );
    assert_eq!(
        hide_binhost_passwd("http://127.0.0.1:18765"),
        "http://127.0.0.1:18765"
    );
    assert_eq!(
        hide_binhost_passwd("http://user@host/"),
        "http://user@host/"
    );
    // A space inside the password is left alone: `[^@\s]+` cannot span it,
    // so the regex never matches.
    assert_eq!(
        hide_binhost_passwd("http://user:pass word@host/"),
        "http://user:pass word@host/"
    );
    // A `/` inside the user is still masked: `[^:\s]+` allows it.
    assert_eq!(
        hide_binhost_passwd("http://a/b:c@host/"),
        "http://a/b:*password*@host/"
    );
}

#[test]
fn binhost_fetch_warning_matches_portages_two_line_shape() {
    // The leading blank line, two `!!!` lines, trailing blank line -- all on
    // stderr -- for the bed's all-500ing stub.
    assert_eq!(
        binhost_fetch_warning(
            "l32-500",
            "http://127.0.0.1:18765",
            "HTTP Error 500: Internal Server Error"
        ),
        "\n\n!!! [l32-500] Error fetching binhost package info from \
             'http://127.0.0.1:18765'\n\
             !!! [l32-500] HTTP Error 500: Internal Server Error\n\n"
    );
}

#[test]
fn http_date_matches_pythons_formatdate() {
    // Python: formatdate(timeval=ts, localtime=False, usegmt=True).
    assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
    assert_eq!(http_date(1_792_496_587), "Tue, 20 Oct 2026 11:43:07 GMT");
    assert_eq!(http_date(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
}

#[test]
fn sync_binpkg_timestamp_sets_the_index_mtime() {
    let tmp = tempdir();
    let path = tmp.join("a.gpkg.tar");
    std::fs::write(&path, b"x").unwrap();
    let mtime = || {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(&path).unwrap().mtime()
    };
    let mut record = std::collections::HashMap::new();
    record.insert("MTIME".to_string(), "100".to_string());
    sync_binpkg_timestamp(&path, &record);
    assert_eq!(mtime(), 100);
    let mut record = std::collections::HashMap::new();
    record.insert("_mtime_".to_string(), "101".to_string());
    sync_binpkg_timestamp(&path, &record);
    assert_eq!(mtime(), 101);
    sync_binpkg_timestamp(&path, &std::collections::HashMap::new());
    assert_eq!(mtime(), 101);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn parse_http_date_is_the_inverse_of_http_date() {
    for ts in [0, 1, 1_792_496_587, 951_782_400] {
        assert_eq!(parse_http_date(&http_date(ts)), Some(ts), "ts={ts}");
    }
    assert_eq!(
        parse_http_date("Sat, 26 Dec 2026 13:04:07 GMT"),
        Some(1_798_290_247)
    );
    assert_eq!(parse_http_date("not a date"), None);
    assert_eq!(parse_http_date("Sat, 32 Dec 2026 13:04:07 GMT"), None);
}

#[test]
fn last_modified_from_transcript_reads_the_final_response_header() {
    let transcript = "--2026-12-26 13:04:07--  http://127.0.0.1:8765/Packages\n\
             Connecting to 127.0.0.1:8765... connected.\n\
             HTTP request sent, awaiting response... \n\
             \x20 HTTP/1.0 200 OK\n\
             \x20 Server: SimpleHTTP/0.6 Python/3.14.11\n\
             \x20 Last-Modified: Sat, 26 Dec 2026 13:04:07 GMT\n\
             Length: 3 [text/plain]\n";
    assert_eq!(
        last_modified_from_transcript(transcript),
        Some(1_798_290_247)
    );
    assert_eq!(last_modified_from_transcript("no headers here\n"), None);
}

#[test]
fn wget_http_error_and_304_read_server_response_headers() {
    // `wget --server-response` puts the status line on the next line after
    // `awaiting response...`; both parsers must see it exactly like the plain
    // single-line transcript.
    let with_headers = "--2026-12-26 13:04:07--  http://127.0.0.1:8765/Packages\n\
             HTTP request sent, awaiting response... \n\
             \x20 HTTP/1.0 500 Internal Server Error\n\
             2026-12-26 13:04:07 ERROR 500: Internal Server Error.\n";
    assert_eq!(
        wget_http_error(with_headers).as_deref(),
        Some("HTTP Error 500: Internal Server Error")
    );
    let not_modified = "HTTP request sent, awaiting response... \n\
             \x20 HTTP/1.1 304 Not Modified\n\
             2026-12-26 13:04:07 ERROR 304: Not Modified.\n";
    assert!(is_not_modified(not_modified));
    let plain = "HTTP request sent, awaiting response... 304 Not Modified\n";
    assert!(is_not_modified(plain));
    assert!(!is_not_modified(
        "HTTP request sent, awaiting response... 200 OK\n"
    ));
}

#[test]
fn refresh_accepts_a_remote_index_with_last_modified_and_no_timestamp() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let binrepo = BinRepo {
        name: "lm".to_string(),
        sync_uri: "http://example.invalid/binhost".to_string(),
        priority: 1,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let body = "VERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/foo-1.0\nSLOT: 0\n\n";
    let mut prefetched = PrefetchedIndexes::new();
    prefetched.insert(
        (binrepo.sync_uri.clone(), None),
        Ok(Some(FetchedRemoteIndex {
            text: body.to_string(),
            last_modified: Some(1_798_290_247),
        })),
    );
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: false,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut prefetched,
    });
    assert!(
        outcome.stderr_warning.is_none(),
        "{:?}",
        outcome.stderr_warning
    );
    let index = portage_repo::list_remote_binary_candidates(
        std::slice::from_ref(&binrepo),
        &root,
        &portage_repo::BinaryIndex::default(),
        "dev-libs",
        "foo",
    );
    assert_eq!(index.len(), 1);
    let cached = std::fs::read_to_string(binrepo.packages_dir(&root).join("Packages")).unwrap();
    assert!(
        !cached.lines().any(|line| line.starts_with("TIMESTAMP:")),
        "{cached}"
    );

    // With neither header the index is still dropped with the warning.
    let mut prefetched = PrefetchedIndexes::new();
    prefetched.insert(
        (binrepo.sync_uri.clone(), None),
        Ok(Some(FetchedRemoteIndex {
            text: body.to_string(),
            last_modified: None,
        })),
    );
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: false,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut prefetched,
    });
    assert_eq!(
        outcome.stderr_warning.as_deref(),
        Some(binhost_no_timestamp_warning("lm").as_str())
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_binhost_indexes_sends_if_modified_since_and_keeps_cache_on_304() {
    // Portage `_urlopen(if_modified_since=TIMESTAMP)` adds TIMESTAMP + 5 s;
    // the 304 keeps the cache (no rewrite). Without the header the server
    // would hand out a newer index, so an unchanged cache proves the 304.
    let tmp = tempdir();
    let root = tmp.join("root");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let _h = std::thread::spawn(move || {
        let Ok((mut stream, _)) = listener.accept() else {
            return;
        };
        let mut buf = [0u8; 4096];
        let n = stream.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]).into_owned();
        let ims = req
            .lines()
            .find_map(|l| l.strip_prefix("If-Modified-Since: "))
            .map(str::to_string);
        let _ = tx.send(req.lines().next().unwrap_or("").to_string());
        let _ = tx.send(ims.clone().unwrap_or_default());
        let resp = if ims.is_some() {
            "HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n".to_string()
        } else {
            "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
        };
        let _ = stream.write_all(resp.as_bytes());
    });
    let binrepo = BinRepo {
        name: "ims".to_string(),
        sync_uri: base,
        priority: 1,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let cache = binrepo.packages_dir(&root).join("Packages");
    std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
    let cached = "TIMESTAMP: 100\nVERSION: 0\nPACKAGES: 1\nDOWNLOAD_TIMESTAMP: 1\n\nCPV: dev-libs/foo-1.0\n\n";
    std::fs::write(&cache, cached).unwrap();
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: std::slice::from_ref(&binrepo),
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    assert_eq!(rx.recv().unwrap(), "GET /Packages.gz HTTP/1.1");
    assert_eq!(rx.recv().unwrap(), "Thu, 01 Jan 1970 00:01:45 GMT");
    assert_eq!(std::fs::read_to_string(&cache).unwrap(), cached);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_binhost_indexes_warns_and_continues_on_a_500ing_binhost() {
    // Every index URL 500s: the refresh must not fail and must leave no cache
    // file behind, so resolution proceeds against the local pool. (Stderr
    // itself is not capturable from a unit test; the run log shows the pair
    // and no wget transcript.)
    let tmp = tempdir();
    let root = tmp.join("root");
    let mut routes = HashMap::new();
    for path in ["/Packages.gz", "/Packages.zst", "/Packages"] {
        routes.insert(
            path.to_string(),
            (
                "500 Internal Server Error".to_string(),
                b"stub 500\n".to_vec(),
            ),
        );
    }
    // One connection per attempt: Packages.gz + Packages.zst +
    // Packages (wget does not retry a 500).
    let (base, _h) = serve_with_status(routes, 3);
    let binrepo = BinRepo {
        name: "l32-500".to_string(),
        sync_uri: base.clone(),
        priority: 50,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: std::slice::from_ref(&binrepo),
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    assert!(
        !binrepo.packages_dir(&root).join("Packages").exists(),
        "a failed refresh leaves no cache file for the resolver to trust"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Remote versions of `package` the resolver would see for
/// `binrepos` under `root` -- i.e. the live-refresh override when a
/// refresh ran, else the on-disk index.
fn remote_versions(binrepos: &[BinRepo], root: &Path, package: &str) -> Vec<String> {
    let local = portage_repo::BinaryIndex::from_entries(Vec::new());
    portage_repo::list_remote_binary_candidates(binrepos, root, &local, "dev-libs", package)
        .into_iter()
        .map(|c| c.version)
        .collect()
}

/// Per-binrepo `gpkg_only`: the run-wide
/// `FEATURES=binpkg-request-signature` forces every repo; otherwise each
/// repo's own `verify-signature` decides (an absent key inherits true
/// from the global `[DEFAULT]`, so only explicit `false` opts out).
#[test]
fn binrepo_gpkg_only_follows_request_signature_or_verify_signature() {
    let verifying = BinRepo {
        verify_signature: true,
        ..BinRepo::default()
    };
    let plain = BinRepo {
        verify_signature: false,
        ..BinRepo::default()
    };
    assert!(binrepo_gpkg_only(&verifying, false));
    assert!(binrepo_gpkg_only(&verifying, true));
    assert!(!binrepo_gpkg_only(&plain, false));
    assert!(binrepo_gpkg_only(&plain, true));
}

/// The inter-repo overlap gate keys shadowed entries by
/// instance (`CPV`, `BUILD_ID`, `SIZE`, `BUILD_TIME`), mirroring
/// `dbapi._instance_key` under binpkg-multi-instance — not by bare CPV.
/// Same instance in two repos shares one key however the `PATH`s differ;
/// a different `BUILD_ID` is a different key (both stay visible, newest
/// build wins at pick time, like Portage).
#[test]
fn remote_instance_key_groups_by_instance_not_path() {
    use std::collections::HashMap;
    let entry = |cpv: &str, path: &str, bid: &str| {
        let mut m = HashMap::new();
        m.insert("CPV".to_string(), cpv.to_string());
        m.insert("PATH".to_string(), path.to_string());
        m.insert("BUILD_ID".to_string(), bid.to_string());
        m.insert("SIZE".to_string(), "100".to_string());
        m.insert("BUILD_TIME".to_string(), "1000".to_string());
        m
    };
    // Same CPV+BUILD_ID, gpkg in one repo and unknown extension in the
    // other: one key, so the lower-priority copy is skipped silently.
    assert_eq!(
        remote_instance_key(&entry(
            "app-misc/s511ov-1",
            "app-misc/s511ov-1.gpkg.tar",
            "1"
        )),
        remote_instance_key(&entry("app-misc/s511ov-1", "app-misc/s511ov-1.weird", "1")),
    );
    // Same CPV, different BUILD_ID: different keys, both stay visible.
    assert_ne!(
        remote_instance_key(&entry(
            "app-misc/s511ov-1",
            "app-misc/s511ov-1.gpkg.tar",
            "1"
        )),
        remote_instance_key(&entry(
            "app-misc/s511ov-1",
            "app-misc/s511ov-1.gpkg.tar",
            "2"
        )),
    );
}

/// `filter_invalid_remote_cpv`: an entry whose CPV fails to parse is
/// skipped with Portage's `[repo] Ignoring remote binpkg with invalid
/// CPV in '<uri>': '<cpv>'` warning; valid entries keep their order.
// Portage: lib/portage/dbapi/bintree.py, _populate_remote_repo
#[test]
fn filter_invalid_remote_cpv_warns_and_skips_only_the_bad_entry() {
    let entry = |cpv: &str, path: &str| {
        std::collections::HashMap::from([
            ("CPV".to_string(), cpv.to_string()),
            ("PATH".to_string(), path.to_string()),
        ])
    };
    let (kept, stderr) = filter_invalid_remote_cpv(
        vec![
            entry("dev-libs/A-1", "dev-libs/A-1.gpkg.tar"),
            entry("not-a-valid-cpv", "x.gpkg.tar"),
        ],
        "test_binrepo",
        "file:///binhost",
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].get("CPV").map(String::as_str), Some("dev-libs/A-1"));
    assert_eq!(
        stderr,
        "[test_binrepo] Ignoring remote binpkg with invalid CPV in 'file:///binhost': 'not-a-valid-cpv'\n"
    );
}

/// End to end: a remote index with one malformed CPV still resolves the
/// valid entry and the invalid one is removed before the pool.
#[test]
fn refresh_binhost_indexes_skips_a_remote_entry_with_an_invalid_cpv() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let binhost = tmp.join("binhost");
    std::fs::create_dir_all(&binhost).unwrap();
    std::fs::write(
            binhost.join("Packages"),
            packages_index(&[
                "CPV: dev-libs/remotebinpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\nPATH: dev-libs/remotebinpkg-1.0.gpkg.tar",
                "CPV: not-a-valid-cpv\nPATH: x.gpkg.tar",
            ]),
        )
        .unwrap();
    let binrepo = BinRepo {
        name: "testbinrepo".to_string(),
        sync_uri: format!("file://{}", binhost.display()),
        priority: 1,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: std::slice::from_ref(&binrepo),
        root: &root,
        pretend: true,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    assert_eq!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "remotebinpkg"),
        vec!["1.0"],
        "the valid remote entry still resolves"
    );
    let local = portage_repo::BinaryIndex::from_entries(Vec::new());
    let all = portage_repo::list_remote_binary_candidates(
        std::slice::from_ref(&binrepo),
        &root,
        &local,
        "dev-libs",
        "remotebinpkg",
    );
    assert_eq!(all.len(), 1, "{all:?}");
    let _ = std::fs::remove_dir_all(&tmp);
}

/// `apply_gpkg_only`: a `.gpkg.tar` `PATH` is kept; xpak ones
/// (`.tbz2`/`.xpak`) are dropped with a single ignored warning no matter
/// how many; unknown or absent `PATH`s are dropped with one
/// `Unsupported …` line each, in index order. Exact texts are Portage's
/// (`get_binpkg_format` remote error).
#[test]
fn apply_gpkg_only_keeps_gpkg_warns_once_for_xpak_and_per_unknown_path() {
    let entry = |path: Option<&str>| {
        let mut e = std::collections::HashMap::new();
        e.insert("CPV".to_string(), "dev-libs/mix-1.0".to_string());
        if let Some(p) = path {
            e.insert("PATH".to_string(), p.to_string());
        }
        e
    };
    let (kept, stderr) = apply_gpkg_only(
        vec![
            entry(Some("dev-libs/mix-1-1.gpkg.tar")),
            entry(Some("dev-libs/mix-1-1.tbz2")),
            entry(Some("dev-libs/mix-1-1.xpak")),
            entry(Some("dev-libs/mix-1-1.weird")),
            entry(None),
        ],
        "mixsig",
        "file:///binhost-sig",
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(
        kept[0].get("PATH").map(String::as_str),
        Some("dev-libs/mix-1-1.gpkg.tar")
    );
    assert_eq!(
        stderr,
        "[mixsig] Remote XPAK binpkgs in 'file:///binhost-sig' ignored: signatures are missing (FEATURES=binpkg-request-signature or verify-signature in binrepos.conf).\n\
             Unsupported binary package format from 'dev-libs/mix-1-1.weird'\n\
             Unsupported binary package format from ''\n"
    );
}

/// End to end through `refresh_binhost_indexes`: a verifying repo serves
/// only the gpkg entry while a non-verifying repo serves both, and
/// `binpkg-request-signature` filters the non-verifying repo too.
#[test]
fn refresh_binhost_indexes_applies_gpkg_only_per_binrepo() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let sig = tmp.join("binhost-sig");
    let plain = tmp.join("binhost-plain");
    std::fs::create_dir_all(&sig).unwrap();
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(
            sig.join("Packages"),
            packages_index(&[
                "CPV: dev-libs/sig-g-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: s\nPATH: dev-libs/sig-g-1.0.gpkg.tar",
                "CPV: dev-libs/sig-x-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: s\nPATH: dev-libs/sig-x-1.0.tbz2",
            ]),
        )
        .unwrap();
    std::fs::write(
            plain.join("Packages"),
            packages_index(&[
                "CPV: dev-libs/plain-x-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: s\nPATH: dev-libs/plain-x-1.0.tbz2",
            ]),
        )
        .unwrap();
    let repo = |name: &str, dir: &std::path::Path, verify_signature: bool| BinRepo {
        name: name.to_string(),
        sync_uri: format!("file://{}", dir.display()),
        priority: 1,
        location: None,
        verify_signature,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let sig_repo = repo("mixsig", &sig, true);
    let plain_repo = repo("mixplain", &plain, false);
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: std::slice::from_ref(&sig_repo),
        root: &root,
        pretend: true,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    assert_eq!(
        remote_versions(std::slice::from_ref(&sig_repo), &root, "sig-g"),
        vec!["1.0"],
        "the verifying repo serves the gpkg entry",
    );
    assert!(
        remote_versions(std::slice::from_ref(&sig_repo), &root, "sig-x").is_empty(),
        "the verifying repo drops the xpak entry",
    );
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: std::slice::from_ref(&plain_repo),
        root: &root,
        pretend: true,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    assert_eq!(
        remote_versions(std::slice::from_ref(&plain_repo), &root, "plain-x"),
        vec!["1.0"],
        "the plain repo serves the xpak entry",
    );
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: std::slice::from_ref(&plain_repo),
        root: &root,
        pretend: true,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: true,
    });
    assert!(
        remote_versions(std::slice::from_ref(&plain_repo), &root, "plain-x").is_empty(),
        "binpkg-request-signature filters every repo",
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_pretend_reads_a_file_binhost_with_an_unwritable_edb_cache() {
    file_binhost_unwritable_cache_case(true);
}

#[test]
fn refresh_real_merge_reads_a_file_binhost_with_an_unwritable_edb_cache() {
    file_binhost_unwritable_cache_case(false);
}

/// The remote index is fetched first and a cache-write failure ignored -- no
/// `create_dir_all` before fetching, in `--pretend` exactly like in a
/// non-pretend merge. With `<EROOT>/var/cache/edb` unwritable the refresh
/// must still resolve from the in-memory index, warn about nothing, and
/// write no cache file.
fn file_binhost_unwritable_cache_case(pretend: bool) {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempdir();
    let root = tmp.join("root");
    let binhost = tmp.join("binhost");
    std::fs::create_dir_all(&binhost).unwrap();
    std::fs::write(
        binhost.join("Packages"),
        packages_index(&["CPV: dev-libs/remotebinpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo"]),
    )
    .unwrap();
    // Unwritable *ancestor*: the fetch must run before any mkdir, and the
    // write failure must be ignored like Portage.
    let edb = root.join("var/cache/edb");
    std::fs::create_dir_all(&edb).unwrap();
    std::fs::set_permissions(&edb, std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(edb.join(".portuale-probe"), b"").is_ok() {
        let _ = std::fs::remove_file(edb.join(".portuale-probe"));
        std::fs::set_permissions(&edb, std::fs::Permissions::from_mode(0o755)).unwrap();
        eprintln!("skipping unwritable-cache case: test user writes through 0o555 (root?)");
        let _ = std::fs::remove_dir_all(&tmp);
        return;
    }
    let binrepo = BinRepo {
        name: "filecache".to_string(),
        sync_uri: format!("file://{}", binhost.display()),
        priority: 1,
        location: None,
        // `false`: the served entry has no `PATH`, which Portage 3.0.83
        // drops from a verifying repo (`gpkg_only`); this case covers the
        // unwritable cache, not that policy.
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    });
    assert!(
        outcome.stderr_warning.is_none(),
        "pretend={pretend}: an unwritable cache dir is ignored silently like real: {:?}",
        outcome.stderr_warning
    );
    assert!(
        outcome.stdout_note.is_none(),
        "pretend={pretend}: a fresh fetch carries no skip note: {:?}",
        outcome.stdout_note
    );
    assert_eq!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "remotebinpkg"),
        vec!["1.0"],
        "pretend={pretend}: the run resolves from the in-memory index",
    );
    assert!(
        !edb_cache_packages_file(&root, &binrepo.sync_uri).is_file(),
        "pretend={pretend}: no cache file is fabricated on failure",
    );
    std::fs::set_permissions(&edb, std::fs::Permissions::from_mode(0o755)).unwrap();
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_pretend_failure_falls_back_to_the_stale_cache() {
    // On a fetch failure `--pretend` keeps the stale copy with the fallback
    // note.
    let tmp = tempdir();
    let root = tmp.join("root");
    let stale = "TIMESTAMP: 5\nPACKAGES: 1\n\nCPV: dev-libs/stalepkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n";
    let mut routes = HashMap::new();
    for path in ["/Packages.gz", "/Packages.zst", "/Packages"] {
        routes.insert(
            path.to_string(),
            (
                "500 Internal Server Error".to_string(),
                b"stub 500\n".to_vec(),
            ),
        );
    }
    let (base, _h) = serve_with_status(routes, 3);
    let binrepo = BinRepo {
        name: "stale500".to_string(),
        sync_uri: base.clone(),
        priority: 50,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    // A stale cache with no TTL headers (the TTL check must not fire).
    let cached = binrepo.packages_dir(&root).join("Packages");
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, stale).unwrap();
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: true,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    });
    assert!(
        outcome
            .stderr_warning
            .is_some_and(|w| w.contains("Error fetching binhost package info")),
        "the fetch failure still warns",
    );
    assert_eq!(
        outcome.stdout_note.as_deref(),
        Some("[stale500] Local copy of unavailable remote index will be used due to --pretend\n"),
    );
    assert_eq!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "stalepkg"),
        vec!["1.0"],
        "pretend resolves from the stale cache",
    );
    assert_eq!(
        std::fs::read_to_string(&cached).unwrap(),
        stale,
        "a failed refresh never rewrites the cache",
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_real_merge_failure_drops_the_stale_cache() {
    // Outside `--pretend` even the stale copy is dropped -- the same warning
    // pair, no fallback note, no candidates.
    let tmp = tempdir();
    let root = tmp.join("root");
    let stale = "TIMESTAMP: 5\nPACKAGES: 1\n\nCPV: dev-libs/stalepkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n";
    let mut routes = HashMap::new();
    for path in ["/Packages.gz", "/Packages.zst", "/Packages"] {
        routes.insert(
            path.to_string(),
            (
                "500 Internal Server Error".to_string(),
                b"stub 500\n".to_vec(),
            ),
        );
    }
    let (base, _h) = serve_with_status(routes, 3);
    let binrepo = BinRepo {
        name: "stale500".to_string(),
        sync_uri: base.clone(),
        priority: 50,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let cached = binrepo.packages_dir(&root).join("Packages");
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, stale).unwrap();
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: false,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    });
    assert!(
        outcome
            .stderr_warning
            .is_some_and(|w| w.contains("Error fetching binhost package info")),
        "the fetch failure still warns",
    );
    assert!(
        outcome.stdout_note.is_none(),
        "a real merge carries no pretend-fallback note: {:?}",
        outcome.stdout_note
    );
    assert!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "stalepkg").is_empty(),
        "a real merge drops even the stale cache",
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_within_ttl_uses_the_cache_without_fetching() {
    // `DOWNLOAD_TIMESTAMP + TTL` freshness: no fetch at all, Portage's own
    // note.
    let tmp = tempdir();
    let root = tmp.join("root");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let cached_body = format!(
        "TIMESTAMP: 100\nTTL: 3600\nDOWNLOAD_TIMESTAMP: {now}\nPACKAGES: 1\n\nCPV: dev-libs/ttlpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n"
    );
    // Zero expected connections: any fetch would hang this stub.
    let (base, _h) = serve_with_status(HashMap::new(), 0);
    let binrepo = BinRepo {
        name: "ttl".to_string(),
        sync_uri: base.clone(),
        priority: 50,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let cached = binrepo.packages_dir(&root).join("Packages");
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, &cached_body).unwrap();
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: true,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    });
    assert!(outcome.stderr_warning.is_none());
    assert_eq!(
        outcome.stdout_note.as_deref(),
        Some("[ttl] Local copy of remote index is within TTL and will be used.\n"),
    );
    assert_eq!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "ttlpkg"),
        vec!["1.0"],
    );
    assert_eq!(
        std::fs::read_to_string(&cached).unwrap(),
        cached_body,
        "a TTL hit rewrites nothing",
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_promotes_a_newer_remote_index_over_a_stale_cache() {
    // The remote index is served when strictly newer.
    let tmp = tempdir();
    let root = tmp.join("root");
    let stale = "TIMESTAMP: 5\nPACKAGES: 1\n\nCPV: dev-libs/tstpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n";
    let fresh = "TIMESTAMP: 9\nVERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/tstpkg-2.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n";
    let mut routes = HashMap::new();
    routes.insert("/Packages".to_string(), fresh.as_bytes().to_vec());
    // gz + zst 404, then the plain index: 3 connections.
    let (base, _h) = serve(routes, 3);
    let binrepo = BinRepo {
        name: "newer".to_string(),
        sync_uri: base.clone(),
        priority: 1,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let cached = binrepo.packages_dir(&root).join("Packages");
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, stale).unwrap();
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: false,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    });
    assert!(outcome.stderr_warning.is_none());
    assert!(outcome.stdout_note.is_none());
    let (header, entries) =
        portage_repo::parse_packages_index(&std::fs::read_to_string(&cached).unwrap());
    assert_eq!(entries.len(), 1);
    assert_eq!(
        entries[0].get("CPV").map(String::as_str),
        Some("dev-libs/tstpkg-2.0")
    );
    assert!(
        header.contains_key("DOWNLOAD_TIMESTAMP"),
        "promotion stamps DOWNLOAD_TIMESTAMP like real"
    );
    assert_eq!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "tstpkg"),
        vec!["2.0"],
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_keeps_a_newer_cache_over_a_stale_remote_index() {
    // An equally-old or older remote keeps the cache silently, with no
    // rewrite.
    let tmp = tempdir();
    let root = tmp.join("root");
    let cached_body = "TIMESTAMP: 9\nPACKAGES: 1\n\nCPV: dev-libs/tstpkg-2.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n";
    let stale_remote = "TIMESTAMP: 5\nVERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/tstpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n";
    let mut routes = HashMap::new();
    routes.insert("/Packages".to_string(), stale_remote.as_bytes().to_vec());
    let (base, _h) = serve(routes, 3);
    let binrepo = BinRepo {
        name: "older".to_string(),
        sync_uri: base.clone(),
        priority: 1,
        location: None,
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let cached = binrepo.packages_dir(&root).join("Packages");
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, cached_body).unwrap();
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: false,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    });
    assert!(outcome.stderr_warning.is_none());
    assert!(outcome.stdout_note.is_none());
    assert_eq!(
        std::fs::read_to_string(&cached).unwrap(),
        cached_body,
        "a stale remote rewrites nothing",
    );
    assert_eq!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "tstpkg"),
        vec!["2.0"],
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_frozen_repo_uses_the_cache_without_fetching() {
    // A frozen repo is never refreshed, used as-is.
    let tmp = tempdir();
    let root = tmp.join("root");
    let cached_body = "TIMESTAMP: 5\nPACKAGES: 1\n\nCPV: dev-libs/frzpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n";
    let (base, _h) = serve_with_status(HashMap::new(), 0);
    let binrepo = BinRepo {
        name: "frz".to_string(),
        sync_uri: base.clone(),
        priority: 1,
        location: None,
        verify_signature: false,
        frozen: true,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let cached = binrepo.packages_dir(&root).join("Packages");
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, cached_body).unwrap();
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend: true,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    });
    assert!(outcome.stderr_warning.is_none());
    assert_eq!(
        outcome.stdout_note.as_deref(),
        Some("[frz] Local copy of remote index is frozen and will be used.\n"),
    );
    assert_eq!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "frzpkg"),
        vec!["1.0"],
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn refresh_pretend_drops_a_remote_index_without_a_timestamp() {
    timestamp_or_version_drop_case(
        true,
        "VERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/newpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n",
        "\n\n!!! [drop] Binhost package index  has no TIMESTAMP field.\n",
    );
}

#[test]
fn refresh_real_merge_drops_a_remote_index_without_a_timestamp() {
    timestamp_or_version_drop_case(
        false,
        "VERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/newpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n",
        "\n\n!!! [drop] Binhost package index  has no TIMESTAMP field.\n",
    );
}

#[test]
fn refresh_pretend_drops_a_remote_index_with_an_unparseable_timestamp() {
    timestamp_or_version_drop_case(
        true,
        "TIMESTAMP: yesterday\nVERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/newpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n",
        "\n\n!!! [drop] Binhost package index  has no TIMESTAMP field.\n",
    );
}

#[test]
fn refresh_real_merge_drops_a_remote_index_with_an_unparseable_timestamp() {
    timestamp_or_version_drop_case(
        false,
        "TIMESTAMP: yesterday\nVERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/newpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n",
        "\n\n!!! [drop] Binhost package index  has no TIMESTAMP field.\n",
    );
}

#[test]
fn refresh_pretend_drops_a_remote_index_with_an_unsupported_version() {
    timestamp_or_version_drop_case(
        true,
        "TIMESTAMP: 9\nVERSION: 1\nPACKAGES: 1\n\nCPV: dev-libs/newpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n",
        "\n\n!!! [drop] Binhost package index version is not supported: '1'\n",
    );
}

#[test]
fn refresh_real_merge_drops_a_remote_index_with_an_unsupported_version() {
    timestamp_or_version_drop_case(
        false,
        "TIMESTAMP: 9\nVERSION: 1\nPACKAGES: 1\n\nCPV: dev-libs/newpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n",
        "\n\n!!! [drop] Binhost package index version is not supported: '1'\n",
    );
}

#[test]
fn refresh_pretend_drops_a_remote_index_without_a_version() {
    timestamp_or_version_drop_case(
        true,
        "TIMESTAMP: 9\nPACKAGES: 1\n\nCPV: dev-libs/newpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n",
        "\n\n!!! [drop] Binhost package index version is not supported: 'None'\n",
    );
}

#[test]
fn refresh_real_merge_drops_a_remote_index_without_a_version() {
    timestamp_or_version_drop_case(
        false,
        "TIMESTAMP: 9\nPACKAGES: 1\n\nCPV: dev-libs/newpkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n",
        "\n\n!!! [drop] Binhost package index version is not supported: 'None'\n",
    );
}

/// A fetched index with no (or unparseable) `TIMESTAMP` or an unsupported
/// `VERSION` is dropped -- `pkgindex = None`, so even a stale cache
/// contributes nothing for the run, in `--pretend` exactly like in a
/// non-pretend merge. A valid stale cache is seeded to prove suppression.
fn timestamp_or_version_drop_case(pretend: bool, remote_body: &str, expected_warning: &str) {
    let tmp = tempdir();
    let root = tmp.join("root");
    let binhost = tmp.join("binhost");
    std::fs::create_dir_all(&binhost).unwrap();
    std::fs::write(binhost.join("Packages"), remote_body).unwrap();
    let binrepo = BinRepo {
        name: "drop".to_string(),
        sync_uri: format!("file://{}", binhost.display()),
        priority: 1,
        location: None,
        // `false`: the entries here have no `PATH`, which Portage 3.0.83
        // drops from a verifying repo (`gpkg_only`); these cases cover
        // the TIMESTAMP/VERSION drop, not that policy.
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    };
    let stale = "TIMESTAMP: 5\nVERSION: 0\nPACKAGES: 1\n\nCPV: dev-libs/stalepkg-1.0\nSLOT: 0\nKEYWORDS: amd64\nREPO: gentoo\n\n";
    let cached = edb_cache_packages_file(&root, &binrepo.sync_uri);
    std::fs::create_dir_all(cached.parent().unwrap()).unwrap();
    std::fs::write(&cached, stale).unwrap();
    let outcome = refresh_one_binrepo(RefreshOneBinrepoArgs {
        binrepo: &binrepo,
        root: &root,
        pretend,
        filter: &GetbinpkgFilter::for_binrepo(&binrepo, &[], &[]),
        gpkg_only: false,
        accept_hint: false,
        seen: &mut std::collections::HashSet::new(),
        prefetched: &mut PrefetchedIndexes::new(),
    });
    assert_eq!(
        outcome.stderr_warning.as_deref(),
        Some(expected_warning),
        "pretend={pretend}: the drop warns exactly like real",
    );
    assert!(
        outcome.stdout_note.is_none(),
        "pretend={pretend}: a drop carries no skip note: {:?}",
        outcome.stdout_note
    );
    assert!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "newpkg").is_empty(),
        "pretend={pretend}: the dropped index contributes nothing",
    );
    assert!(
        remote_versions(std::slice::from_ref(&binrepo), &root, "stalepkg").is_empty(),
        "pretend={pretend}: the drop discards even the stale cache like real's pkgindex = None",
    );
    assert_eq!(
        std::fs::read_to_string(&cached).unwrap(),
        stale,
        "pretend={pretend}: a dropped index never rewrites the cache",
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn run_merge_plan_downloads_a_remote_binpkg_and_merges_it() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(&root).unwrap();

    let tbz2 = std::fs::read(fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2")).unwrap();
    let index = packages_index(&[
        "BUILD_ID: 1\nCPV: dev-libs/packagepkg-1.0\nDEFINED_PHASES: install\n\
             EAPI: 8\nKEYWORDS: amd64\nPATH: dev-libs/packagepkg-1.0.tbz2\n\
             RDEPEND: dev-libs/samepkg\nREPO: gentoo\nSIZE: 4618\nMD5: 54cab52a68eda02d7d41561b8f7d318a\nSLOT: 0\nUSE:",
    ]);
    let mut routes = HashMap::new();
    routes.insert("/Packages".to_string(), index);
    routes.insert("/dev-libs/packagepkg-1.0.tbz2".to_string(), tbz2);
    // Refresh tries Packages.gz + Packages.zst (both 404 here) before the
    // plain Packages, then the binpkg download = 4 connections.
    let (base, _h) = serve(routes, 4);

    let binrepos = vec![BinRepo {
        name: "test".into(),
        sync_uri: base.clone(),
        priority: 1,
        location: Some(
            root.join("var/cache/binhost/test")
                .to_string_lossy()
                .to_string(),
        ),
        // `false`: the tests below serve a `.tbz2`, which Portage 3.0.83
        // ignores from a verifying repo (`gpkg_only`); policy is covered
        // by the `gpkg_only` unit tests, not these download/merge paths.
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    }];
    // A failed refresh warns on stderr and resolves against the local pool --
    // here the plain Packages succeeds, so the live index lands in the cache.
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: &binrepos,
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    assert!(
        root.join("var/cache/edb/binhost/127.0.0.1/Packages")
            .is_file(),
        "the live Packages landed in the edb cache"
    );

    let config = Config {
        binrepos: binrepos.clone(),
        pkgdir: pkgdir.to_string_lossy().to_string(),
        ..Config::default()
    };
    let entry = GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "packagepkg".into(),
        outcome: PretendOutcome::New {
            version: "1.0".into(),
        },
        blockers: vec![],
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        repo_name: Some("gentoo".into()),
        oldbest: vec![],
        use_flags_display: vec![],
        use_expand_display: vec![],
        use_expand_display_p: vec![],
        keyword_mask: None,
        new_slot: false,
        interactive: false,
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: vec![],
        required_by: vec![],
        source: CandidateSource::Binary,
        provenance: Default::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: true,
        build_id: None,
        build_time: None,
        deps: Vec::new(),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    };

    run_merge_plan(RunMergePlanArgs {
        entries: &[entry],
        config: &config,
        repos: &[],
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &tmp.join("portage_tmpdir"),
        merge_options: &MergeOptions::default(),
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        mode: crate::emerge_build::StatusMode::for_tests(),
    })
    .expect("getbinpkg merge succeeds");

    assert!(
        root.join("var/cache/binhost")
            .join(&config.binrepos[0].name)
            .join("dev-libs/packagepkg-1.0.tbz2")
            .is_file(),
        "a binrepo `location` is the download directory"
    );
    assert!(
        root.join("usr/share/packagepkg/hello.txt").is_file(),
        "the binpkg image was merged into ROOT"
    );
    assert!(
        root.join("var/db/pkg/dev-libs/packagepkg-1.0/CONTENTS")
            .is_file()
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn run_merge_plan_refuses_a_remote_binpkg_whose_index_lacks_a_checksum() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(&root).unwrap();

    let tbz2 = std::fs::read(fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2")).unwrap();
    let index = packages_index(&[
        "BUILD_ID: 1\nCPV: dev-libs/packagepkg-1.0\nDEFINED_PHASES: install\n\
             EAPI: 8\nKEYWORDS: amd64\nPATH: dev-libs/packagepkg-1.0.tbz2\n\
             RDEPEND: dev-libs/samepkg\nREPO: gentoo\nSIZE: 4618\nSLOT: 0\nUSE:",
    ]);
    let mut routes = HashMap::new();
    routes.insert("/Packages".to_string(), index);
    routes.insert("/dev-libs/packagepkg-1.0.tbz2".to_string(), tbz2);
    // Refresh tries Packages.gz + Packages.zst (both 404 here) before the
    // plain Packages, then the binpkg download = 4 connections.
    let (base, _h) = serve(routes, 4);

    let binrepos = vec![BinRepo {
        name: "test".into(),
        sync_uri: base.clone(),
        priority: 1,
        location: Some(
            root.join("var/cache/binhost/test")
                .to_string_lossy()
                .to_string(),
        ),
        // `false`: the tests below serve a `.tbz2`, which Portage 3.0.83
        // ignores from a verifying repo (`gpkg_only`); policy is covered
        // by the `gpkg_only` unit tests, not these download/merge paths.
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    }];
    // A failed refresh warns on stderr and resolves against the local pool --
    // here the plain Packages succeeds, so the live index lands in the cache.
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: &binrepos,
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });
    assert!(
        root.join("var/cache/edb/binhost/127.0.0.1/Packages")
            .is_file(),
        "the live Packages landed in the edb cache"
    );

    let config = Config {
        binrepos: binrepos.clone(),
        pkgdir: pkgdir.to_string_lossy().to_string(),
        ..Config::default()
    };
    let entry = GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "packagepkg".into(),
        outcome: PretendOutcome::New {
            version: "1.0".into(),
        },
        blockers: vec![],
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        repo_name: Some("gentoo".into()),
        oldbest: vec![],
        use_flags_display: vec![],
        use_expand_display: vec![],
        use_expand_display_p: vec![],
        keyword_mask: None,
        new_slot: false,
        interactive: false,
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: vec![],
        required_by: vec![],
        source: CandidateSource::Binary,
        provenance: Default::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: true,
        build_id: None,
        build_time: None,
        deps: Vec::new(),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    };

    // Fetched, then refused before install; the `.partial` stays.
    let err = run_merge_plan(RunMergePlanArgs {
        entries: &[entry],
        config: &config,
        repos: &[],
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &tmp.join("portage_tmpdir"),
        merge_options: &MergeOptions::default(),
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        mode: crate::emerge_build::StatusMode::for_tests(),
    })
    .expect_err("a record without a checksum is refused");
    // The block and tail already went to stdout; the pass reports it silently.
    assert_eq!(err.to_string(), "failed packages already reported");
    let dir = root.join("var/cache/binhost/test/dev-libs");
    assert!(dir.join("packagepkg-1.0.tbz2.partial").is_file());
    assert!(!dir.join("packagepkg-1.0.tbz2").exists());
    assert!(!root.join("usr/share/packagepkg/hello.txt").exists());
    assert!(!root.join("var/db/pkg/dev-libs/packagepkg-1.0").exists());
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A digest mismatch on the file the pass fetched ends the pass with
/// Portage's verify-failure block: no `build-info` is unpacked, no
/// `pretend` phase runs, nothing merges, and nothing is downloaded a
/// second time. Ground: `t6/portage-bad-digest` (the `!!!
/// Digest verification failed:` block naming the `.partial` path,
/// `Got`/`Expected`, the `File renamed to ...` line, then
/// `>>> Failed to emerge ... for <root>/` with no `, Log file:` tail,
/// rc 1, nothing merged) and `lib/_emerge/Scheduler.py:1206-1212`
/// (`finish(verifier.returncode)` returns before the metadata step).
#[test]
fn remote_binary_verify_failure_aborts_before_anything_merges() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(&pkgdir).unwrap();
    std::fs::create_dir_all(&root).unwrap();

    let tbz2 =
        std::fs::read(fixtures_root().join("pkgdir/dev-libs/binpkgpretendpkg-1.0.tbz2")).unwrap();
    // The index lies about the size (S0(c) used 12345 for these bytes),
    // so the pass's verify fails like Portage's `BinpkgVerifier`.
    let index = "TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 1\n\n\
             CPV: dev-libs/binpkgpretendpkg-1.0\nDEFINED_PHASES: install postinst preinst pretend setup\n\
             EAPI: 8\nKEYWORDS: amd64\nPATH: dev-libs/binpkgpretendpkg-1.0.tbz2\nREPO: testrepo\n\
             SIZE: 12345\nMD5: 2891327f6efd7961432a0a2434431ade\nSHA1: e4d92ef1d47b305068a4efcc32a21abf27ace619\nSLOT: 0\nUSE:\n\n"
            .to_string();
    let mut routes = HashMap::new();
    routes.insert("/Packages".to_string(), index.into_bytes());
    routes.insert("/dev-libs/binpkgpretendpkg-1.0.tbz2".to_string(), tbz2);
    // Refresh tries Packages.gz + Packages.zst (both 404 here) before
    // the plain Packages, then one binpkg download per pass run = 5
    // connections: the explicit pass below plus the plan's own pass.
    // Any merge download would hit a closed stub.
    let (base, _h) = serve(routes, 5);

    let cache = tmp.join("cache");
    let binrepos = vec![BinRepo {
        name: "test".into(),
        sync_uri: base.clone(),
        priority: 1,
        location: Some(cache.to_string_lossy().to_string()),
        // `false`: the tests serve a `.tbz2`, which Portage 3.0.83
        // ignores from a verifying repo (`gpkg_only`).
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    }];
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: &binrepos,
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });

    let config = Config {
        binrepos: binrepos.clone(),
        pkgdir: pkgdir.to_string_lossy().to_string(),
        ..Config::default()
    };
    let mut entry = graph_entry("binpkgpretendpkg", CandidateSource::Binary, "1.0");
    entry.remote_binary = true;

    let config_root = fixtures_root();
    let repos = portage_repo::find_repos(&config_root).unwrap();
    let options = MergeOptions {
        distdir: tmp.join("distdir"),
        config_root: config_root.clone(),
        ..MergeOptions::default()
    };
    let wrapped = [MixedPretendEntry {
        entry: &entry,
        config: &config,
        repos: &repos,
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &tmp.join("portage_tmpdir"),
        options: &options,
    }];
    let mut replay: Vec<u8> = Vec::new();
    let failures = crate::emerge_build::run_pretend_pass(crate::emerge_build::RunPretendPassArgs {
        entries: &wrapped,
        jobs: 1,
        replay: &mut replay,
    });
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert_eq!(failures[0].0, 0);
    assert!(
        is_binpkg_digest_failure(&failures[0].1),
        "the silent sentinel, got: {}",
        failures[0].1
    );
    let text = String::from_utf8_lossy(&replay);
    assert!(
        text.contains(">>> Running pre-merge checks for dev-libs/binpkgpretendpkg-1.0"),
        "the pass got that far:\n{text}"
    );
    assert!(
        text.contains("!!! Digest verification failed:"),
        "Portage's block:\n{text}"
    );
    assert!(text.contains("!!! Got: 3394"), "actual size:\n{text}");
    assert!(text.contains("!!! Expected: 12345"), "index size:\n{text}");
    assert!(
        text.contains(">>> Failed to emerge dev-libs/binpkgpretendpkg-1.0 for "),
        "the tail:\n{text}"
    );
    assert!(
        !text.contains("Log file:"),
        "no build log, like Portage:\n{text}"
    );
    // The whole plan aborts: the merge never runs, so nothing is
    // downloaded a second time (the stub served exactly 4 connections).
    let err = run_merge_plan(RunMergePlanArgs {
        entries: &[entry],
        config: &config,
        repos: &repos,
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &tmp.join("portage_tmpdir"),
        merge_options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        mode: crate::emerge_build::StatusMode::for_tests(),
    })
    .expect_err("a verify failure in the pass aborts the plan");
    assert_eq!(err.to_string(), "failed packages already reported");
    assert!(
        !root
            .join("var/db/pkg/dev-libs/binpkgpretendpkg-1.0")
            .exists(),
        "nothing merged"
    );
    assert!(
        !root.join("usr/share/binpkgpretendpkg/payload.txt").exists(),
        "the image never landed"
    );
    let leftovers: Vec<_> = portage_util::read_dir_paths(&cache.join("dev-libs")).unwrap();
    assert!(
        leftovers.len() == 1
            && leftovers[0]
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(
                    |n| n.starts_with("binpkgpretendpkg-1.0.tbz2.partial._checksum_failure_.")
                ),
        "renamed, not re-downloaded: {leftovers:?}"
    );
    assert!(
        portage_util::read_dir_entries(&pkgdir).unwrap().is_empty(),
        "nothing was fetched into $PKGDIR"
    );
    portage_repo::set_remote_binary_index_override(&config.binrepos[0].packages_dir(&root), None);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn run_merge_plan_upgrades_over_an_installed_binpkg() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");

    // packagepkg-0.9 already installed, owning a soon-orphaned file.
    let pkgshare = root.join("usr/share/packagepkg");
    std::fs::create_dir_all(&pkgshare).unwrap();
    std::fs::write(pkgshare.join("old-only.txt"), "orphan\n").unwrap();
    let installed = root.join("var/db/pkg/dev-libs/packagepkg-0.9");
    std::fs::create_dir_all(&installed).unwrap();
    std::fs::write(installed.join("SLOT"), "0\n").unwrap();
    std::fs::write(installed.join("COUNTER"), "1").unwrap();
    std::fs::write(installed.join("PF"), "packagepkg-0.9\n").unwrap();
    std::fs::write(installed.join("CATEGORY"), "dev-libs\n").unwrap();
    std::fs::write(
        installed.join("CONTENTS"),
        "dir /usr\ndir /usr/share\ndir /usr/share/packagepkg\n\
             obj /usr/share/packagepkg/old-only.txt 0000 0\n",
    )
    .unwrap();

    let tbz2 = std::fs::read(fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2")).unwrap();
    let index = packages_index(&[
        "BUILD_ID: 1\nCPV: dev-libs/packagepkg-1.0\nDEFINED_PHASES: install\n\
             EAPI: 8\nKEYWORDS: amd64\nPATH: dev-libs/packagepkg-1.0.tbz2\n\
             RDEPEND: dev-libs/samepkg\nREPO: gentoo\nSIZE: 4618\nMD5: 54cab52a68eda02d7d41561b8f7d318a\nSLOT: 0\nUSE:",
    ]);
    let mut routes = HashMap::new();
    routes.insert("/Packages".to_string(), index);
    routes.insert("/dev-libs/packagepkg-1.0.tbz2".to_string(), tbz2);
    // Refresh tries Packages.gz + Packages.zst (both 404 here) before the
    // plain Packages, then the binpkg download = 4 connections.
    let (base, _h) = serve(routes, 4);

    let binrepos = vec![BinRepo {
        name: "test".into(),
        sync_uri: base.clone(),
        priority: 1,
        location: Some(
            root.join("var/cache/binhost/test")
                .to_string_lossy()
                .to_string(),
        ),
        // `false`: the tests below serve a `.tbz2`, which Portage 3.0.83
        // ignores from a verifying repo (`gpkg_only`); policy is covered
        // by the `gpkg_only` unit tests, not these download/merge paths.
        verify_signature: false,
        frozen: false,
        fetchcommand: None,
        resumecommand: None,
        getbinpkg_exclude: Vec::new(),
        getbinpkg_include: Vec::new(),
    }];
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: &binrepos,
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });

    let config = Config {
        binrepos: binrepos.clone(),
        pkgdir: pkgdir.to_string_lossy().to_string(),
        ..Config::default()
    };
    let entry = GraphEntry {
        bootstrap: None,
        discovery: 0,
        dep_input: None,
        category: "dev-libs".into(),
        package: "packagepkg".into(),
        outcome: PretendOutcome::Upgrade {
            from: "0.9".into(),
            to: "1.0".into(),
        },
        blockers: vec![],
        slot: Some("0".into()),
        sub_slot: Some("0".into()),
        repo_name: Some("gentoo".into()),
        oldbest: vec![],
        use_flags_display: vec![],
        use_expand_display: vec![],
        use_expand_display_p: vec![],
        keyword_mask: None,
        new_slot: false,
        interactive: false,
        fetch_restrict: false,
        fetch_restrict_satisfied: false,
        download_files: vec![],
        required_by: vec![],
        source: CandidateSource::Binary,
        provenance: Default::default(),
        keyword_suggestion: None,
        use_suggestion: None,
        parent_use_suggestion: None,
        targets_running_root: false,
        remote_binary: true,
        build_id: None,
        build_time: None,
        deps: Vec::new(),
        cycle_use_changes: None,
        cycle_targets: Vec::new(),
    };

    run_merge_plan(RunMergePlanArgs {
        entries: &[entry],
        config: &config,
        repos: &[],
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &tmp.join("portage_tmpdir"),
        merge_options: &MergeOptions::default(),
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        mode: crate::emerge_build::StatusMode::for_tests(),
    })
    .expect("getbinpkg merge succeeds");

    assert!(
        root.join("var/db/pkg/dev-libs/packagepkg-1.0/CONTENTS")
            .is_file(),
        "the new version is installed"
    );
    assert!(
        !root.join("var/db/pkg/dev-libs/packagepkg-0.9").exists(),
        "the old version's vdb entry is gone"
    );
    assert!(
        !pkgshare.join("old-only.txt").exists(),
        "the old version's orphaned file is unmerged"
    );
    assert!(
        root.join("usr/share/packagepkg/hello.txt").is_file(),
        "the new version's own file is present"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn run_merge_plan_merges_a_binary_and_a_source_entry_in_one_run() {
    // A mixed plan: one `Binary` entry (a local `$PKGDIR` `.tbz2`) and one
    // `Source` entry (built from its fixture ebuild), merged in one pass.
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(pkgdir.join("dev-libs")).unwrap();
    std::fs::copy(
        fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2"),
        pkgdir.join("dev-libs/packagepkg-1.0.tbz2"),
    )
    .unwrap();

    let config_root = fixtures_root();
    let repos = portage_repo::find_repos(&config_root).unwrap();
    let options = MergeOptions {
        distdir: tmp.join("distdir"),
        config_root: config_root.clone(),
        ..MergeOptions::default()
    };

    run_merge_plan(RunMergePlanArgs {
        entries: &[
            graph_entry("packagepkg", CandidateSource::Binary, "1.0"),
            graph_entry("binpkgphasepkg", CandidateSource::Ebuild, "1.0"),
        ],
        config: &Config::default(),
        repos: &repos,
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &tmp.join("portage_tmpdir"),
        merge_options: &options,
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        mode: crate::emerge_build::StatusMode::for_tests(),
    })
    .expect("mixed merge plan succeeds");

    // The Binary entry: merged from the local .tbz2.
    assert!(
        root.join("var/db/pkg/dev-libs/packagepkg-1.0/CONTENTS")
            .is_file()
    );
    assert!(root.join("usr/share/packagepkg/hello.txt").is_file());
    // The Source entry: built + merged from its ebuild, hooks ran.
    assert!(
        root.join("var/db/pkg/dev-libs/binpkgphasepkg-1.0/CONTENTS")
            .is_file()
    );
    assert!(root.join("usr/share/binpkgphasepkg/payload.txt").is_file());
    assert_eq!(
        std::fs::read_to_string(root.join("var/lib/binpkgphasepkg.phases")).unwrap(),
        "preinst\npostinst\n"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A resumed binary entry (`remote_binary: false` -- all `resume_entry`
/// records) with no local `$PKGDIR` file must FAIL with the local-only
/// error, never re-hit the binhost: Portage replays a resumed binary
/// against its local bintree only (a never-downloaded binary isn't
/// resumable at all).
#[test]
fn merge_one_binary_entry_never_refetches_for_a_non_remote_entry() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&pkgdir).unwrap();
    let binhost = tmp.join("binhost");
    std::fs::create_dir_all(binhost.join("dev-libs")).unwrap();
    std::fs::copy(
        fixtures_root().join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2"),
        binhost.join("dev-libs/binpkgrmpkg-1.0.tbz2"),
    )
    .unwrap();
    let size = std::fs::metadata(binhost.join("dev-libs/binpkgrmpkg-1.0.tbz2"))
        .unwrap()
        .len();
    let md5 = {
        use md5::Digest as _;
        md5::Md5::digest(std::fs::read(binhost.join("dev-libs/binpkgrmpkg-1.0.tbz2")).unwrap())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    std::fs::write(
        binhost.join("Packages"),
        format!(
            "TIMESTAMP: 0\nPACKAGES: 1\n\nBUILD_ID: 1\nCPV: dev-libs/binpkgrmpkg-1.0\n\
                 DEFINED_PHASES: -\nEAPI: 8\nKEYWORDS: amd64\nPATH: dev-libs/binpkgrmpkg-1.0.tbz2\n\
                 REPO: testrepo\nSIZE: {size}\nMD5: {md5}\nSLOT: 0\nUSE:\n"
        ),
    )
    .unwrap();
    let config = Config {
        binrepos: vec![BinRepo {
            name: "test".into(),
            sync_uri: format!("file://{}", binhost.display()),
            priority: 1,
            location: None,
            verify_signature: false,
            frozen: false,
            fetchcommand: None,
            resumecommand: None,
            getbinpkg_exclude: Vec::new(),
            getbinpkg_include: Vec::new(),
        }],
        ..Default::default()
    };
    // Sanity: the binhost serves this cpv (a fetch WOULD succeed) -- so the
    // failure below proves no fetch was tried.
    assert!(
        find_remote_binpkg(&config.binrepos, &root, "dev-libs", "binpkgrmpkg", "1.0").is_some()
    );

    // Resumed shape: `graph_entry` defaults match `resume_entry`
    // (`remote_binary: false`, `build_id: None`).
    let entry = graph_entry("binpkgrmpkg", CandidateSource::Binary, "1.0");
    assert!(!entry.remote_binary);
    // No local stanza vouches for it (empty `$PKGDIR`), so the failure is
    // Portage's `!!! Fetching Binary failed` arm -- never a refetch, and
    // never portuale's old `no binpkg file under ...` text.
    let err = merge_one_binary_entry(MergeOneBinaryEntryArgs {
        entry: &entry,
        config: &config,
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &tmp.join("pt"),
        merge_options: &MergeOptions::default(),
        progress: mrg_director::MergeProgress::single(),
        display: &crate::emerge_build::StatusDisplay::for_tests(),
    })
    .expect_err("a resumed binary with no local file must fail, not refetch");
    assert!(
        is_binpkg_missing_failure(&err),
        "silent missing-file sentinel, got: {err}"
    );
    assert!(
        !err.contains("no binpkg file under"),
        "portuale's own wording is gone, got: {err}"
    );
    assert!(
        !err.contains("binhost"),
        "must not mention the index, got: {err}"
    );
    assert!(
        portage_util::read_dir_entries(&pkgdir).unwrap().is_empty(),
        "nothing may be downloaded into $PKGDIR"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn allocated_download_rel_keeps_free_or_matching_names_and_moves_clashes() {
    let tmp = tempdir();
    let dest_dir = tmp.join("pkgdir");
    let rel = "dev-libs/a/a-1-1.gpkg.tar";
    std::fs::create_dir_all(dest_dir.join("dev-libs/a")).unwrap();
    let remote_body = b"remote build";
    let md5 = {
        use md5::Digest as _;
        portage_util::hex_lower(&md5::Md5::digest(remote_body))
    };
    let mut record = HashMap::new();
    record.insert("SIZE".to_string(), remote_body.len().to_string());
    record.insert("MD5".to_string(), md5);

    fn args<'a>(
        dest_dir: &'a Path,
        config: &'a Config,
        record: &'a HashMap<String, String>,
        rel: &'a str,
    ) -> DownloadRelArgs<'a> {
        DownloadRelArgs {
            dest_dir,
            config,
            rel,
            category: "dev-libs",
            package: "a",
            version: "1",
            record,
        }
    }

    let config = Config {
        pkgdir: dest_dir.to_string_lossy().to_string(),
        ..Config::default()
    };
    // Free destination: the remote PATH is kept as-is.
    assert_eq!(
        allocated_download_rel(args(&dest_dir, &config, &record, rel)),
        rel
    );

    // An existing file that already IS the remote instance is reused at `rel`.
    let dest = dest_dir.join(rel);
    std::fs::write(&dest, remote_body).unwrap();
    assert_eq!(
        allocated_download_rel(args(&dest_dir, &config, &record, rel)),
        rel
    );

    // A different local build of the same name is never replaced: a fresh
    // multi-instance name is returned and the local file is untouched.
    std::fs::write(&dest, b"local build").unwrap();
    let allocated = allocated_download_rel(args(&dest_dir, &config, &record, rel));
    assert_eq!(allocated, "dev-libs/a/a-1-2.gpkg.tar");
    assert!(!dest_dir.join(&allocated).exists());
    assert_eq!(std::fs::read(&dest).unwrap(), b"local build");

    // A separate binrepo cache directory (not $PKGDIR) keeps the index PATH.
    let other_dir = tmp.join("cache");
    let other_config = Config {
        pkgdir: dest_dir.to_string_lossy().to_string(),
        ..Config::default()
    };
    std::fs::create_dir_all(other_dir.join("dev-libs/a")).unwrap();
    std::fs::write(other_dir.join(rel), b"cached different bytes").unwrap();
    assert_eq!(
        allocated_download_rel(args(&other_dir, &other_config, &record, rel)),
        rel
    );
}

/// A remote binary entry merges the build its `build_time` names, even when
/// another binrepo has a build with the same `BUILD_ID` and its own
/// `location`: the merge fetches from the chosen build's binrepo into that
/// repo's `location`, never from the first binrepo listing `BUILD_ID`.
// Portage: _emerge/BinpkgFetcher.py, _main
#[test]
fn run_merge_plan_fetches_the_planned_build_across_binrepos() {
    let tmp = tempdir();
    let root = tmp.join("root");
    let pkgdir = tmp.join("pkgdir");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&pkgdir).unwrap();
    let tbz2 = std::fs::read(fixtures_root().join("pkgdir/dev-libs/packagepkg-1.0.tbz2")).unwrap();

    let binrepo = |name: &str, sub: &str, priority: i32, build_time: i64| -> BinRepo {
        let dir = tmp.join(sub);
        std::fs::create_dir_all(dir.join("dev-libs")).unwrap();
        std::fs::write(dir.join("dev-libs/packagepkg-1.0.tbz2"), &tbz2).unwrap();
        let stanza = format!(
            "BUILD_ID: 1\nBUILD_TIME: {build_time}\nCPV: dev-libs/packagepkg-1.0\n\
             DEFINED_PHASES: install\nEAPI: 8\nKEYWORDS: amd64\n\
             MD5: 54cab52a68eda02d7d41561b8f7d318a\n\
             PATH: dev-libs/packagepkg-1.0.tbz2\nREPO: gentoo\nSIZE: 4618\n\
             SHA1: 750847f2903fcc4f84bc657c6bb172501c4db490\nSLOT: 0\nUSE: foo"
        );
        std::fs::write(dir.join("Packages"), packages_index(&[&stanza])).unwrap();
        BinRepo {
            name: name.into(),
            sync_uri: format!("file://{}", dir.display()),
            priority,
            location: Some(
                tmp.join(format!("dl-{name}"))
                    .to_string_lossy()
                    .into_owned(),
            ),
            verify_signature: false,
            frozen: false,
            fetchcommand: None,
            resumecommand: None,
            getbinpkg_exclude: Vec::new(),
            getbinpkg_include: Vec::new(),
        }
    };
    // Ascending `(priority, name)`, as `parse_binrepos` sorts them: `o` first.
    let binrepos = vec![binrepo("o", "old", 1, 1000), binrepo("n", "new", 10, 2000)];
    refresh_binhost_indexes(RefreshBinhostIndexesArgs {
        binrepos: &binrepos,
        root: &root,
        pretend: false,
        cli_exclude: &[],
        cli_include: &[],
        binpkg_request_signature: false,
    });

    let config = Config {
        binrepos,
        pkgdir: pkgdir.to_string_lossy().to_string(),
        ..Config::default()
    };
    let mut entry = graph_entry("packagepkg", CandidateSource::Binary, "1.0");
    entry.remote_binary = true;
    entry.build_id = Some("1".into());
    entry.build_time = Some(2000);

    run_merge_plan(RunMergePlanArgs {
        entries: &[entry],
        config: &config,
        repos: &[],
        root: &root,
        pkgdir: &pkgdir,
        portage_tmpdir: &tmp.join("portage_tmpdir"),
        merge_options: &MergeOptions::default(),
        keep_going: false,
        buildpkg: None,
        buildpkg_exclude: &[],
        jobs: 1,
        mode: crate::emerge_build::StatusMode::for_tests(),
    })
    .expect("remote binary merge succeeds");

    assert!(
        tmp.join("dl-n/dev-libs/packagepkg-1.0.tbz2").is_file(),
        "the planned build came from binrepo `n`"
    );
    assert!(
        !tmp.join("dl-o/dev-libs/packagepkg-1.0.tbz2").exists(),
        "binrepo `o` (a different build) was not fetched"
    );
    assert!(root.join("usr/share/packagepkg/hello.txt").is_file());
}
