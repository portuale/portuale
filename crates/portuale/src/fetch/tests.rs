use super::*;
use portage_util::TempDir;
use std::fs;

fn tempdir() -> TempDir {
    let dir = TempDir::new("portuale_fetch_test");
    fs::create_dir_all(&dir).unwrap();
    dir
}

// Fixed, known-good distfile payload ("hello world"; digests confirmed via
// the system `b2sum`/`sha512sum` tools).
const HELLO_BLAKE2B: &str = "021ced8799296ceca557832ab941a50b4a11f83478cf141f51f933f653ab9fbcc05a037cddbed06e309bf334942c4e58cdf1a46e237911ccd7fcf9787cbc7fd0";
const HELLO_SHA512: &str = "309ecc489c12d6eb4cc40f50c902f2b4d0ed77ee511a7c7a9bcd3ca86d4cd86f989dd35bc5ff499670da34255b45b0cfd830e81f605dcf7dc5542e93ae9cd76f";

fn write_manifest(pkg_dir: &Path, filename: &str, size: u64) {
    fs::write(
        pkg_dir.join("Manifest"),
        format!("DIST {filename} {size} BLAKE2B {HELLO_BLAKE2B} SHA512 {HELLO_SHA512}\n"),
    )
    .unwrap();
}

/// Serves `body` over loopback HTTP for exactly one connection, so tests
/// exercise the genuine `wget` subprocess end to end without internet.
fn serve_once(body: Vec<u8>) -> (String, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}/file"), handle)
}

/// A mirror-shaped HTTP server: serves `routes` by request path (404
/// otherwise), recording every requested path. A caller expecting fewer
/// requests than `connections` stops the thread with `unblock_server` (an empty
/// connection ends it).
#[allow(clippy::type_complexity)]
fn serve_mirror(
    routes: Vec<(&'static str, Vec<u8>)>,
    connections: usize,
) -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    std::thread::JoinHandle<()>,
) {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let requested = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = requested.clone();
    let handle = std::thread::spawn(move || {
        for _ in 0..connections {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]);
            let Some(path) = request.split_whitespace().nth(1) else {
                // `unblock_server`: stop serving.
                return;
            };
            log.lock().unwrap().push(path.to_string());
            let response = match routes.iter().find(|(p, _)| *p == path) {
                Some((_, body)) => {
                    let mut r = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    )
                    .into_bytes();
                    r.extend_from_slice(body);
                    r
                }
                None => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec(),
            };
            let _ = stream.write_all(&response);
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}"), requested, handle)
}

/// Connects (sending nothing) so a parked `serve_mirror` thread can exit.
fn unblock_server(root: &str) {
    let addr = root.trim_start_matches("http://");
    let _ = std::net::TcpStream::connect(addr);
}

#[test]
fn distfile_lock_creates_a_real_sibling_lockfile() {
    let dir = tempdir();
    let dest = dir.join("foo-1.0.tar.gz");

    let _lock = PortageLockfile::acquire_new_lockfile(&dest).expect("acquire succeeds");

    assert!(
        dir.join(".foo-1.0.tar.gz.portage_lockfile").is_file(),
        "real lockfile naming: '.' + basename + '.portage_lockfile'"
    );
}

#[test]
fn distfile_lock_release_on_drop_lets_a_second_acquire_succeed_immediately() {
    let dir = tempdir();
    let dest = dir.join("foo-1.0.tar.gz");

    let lock1 = PortageLockfile::acquire_new_lockfile(&dest).expect("first acquire succeeds");
    drop(lock1);

    // The lockfile is gone after release: a second acquire
    // must succeed immediately, not block on itself.
    PortageLockfile::acquire_new_lockfile(&dest)
        .expect("second acquire succeeds once the first is dropped");
}

/// A second acquire from another thread genuinely blocks until the first
/// lock is dropped.
#[test]
fn distfile_lock_blocks_a_second_acquire_until_released() {
    let dir = tempdir();
    let dest = dir.join("foo-1.0.tar.gz");

    let lock1 = PortageLockfile::acquire_new_lockfile(&dest).expect("first acquire succeeds");

    let dest2 = dest.to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let _lock2 = PortageLockfile::acquire_new_lockfile(&dest2)
            .expect("second acquire succeeds once unblocked");
        tx.send(()).unwrap();
    });

    assert!(
        rx.recv_timeout(std::time::Duration::from_millis(200))
            .is_err(),
        "a second acquire must block while the first lock is still held"
    );

    drop(lock1);

    rx.recv_timeout(std::time::Duration::from_secs(5))
        .expect("second acquire completes promptly once the first lock is released");
    handle.join().unwrap();
}

#[test]
fn fetch_src_uri_is_empty_for_an_empty_src_uri() {
    let pkg_dir = tempdir();
    let distdir = tempdir();
    let result = fetch_src_uri(
        &pkg_dir,
        "",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert!(result.is_empty());
    assert!(
        !distdir.join("Manifest").exists(),
        "must not touch DISTDIR at all when there's nothing to fetch"
    );
}

#[test]
fn fetch_src_uri_skips_a_real_already_verified_file_without_touching_the_network() {
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    fs::write(distdir.join("hello-1.0.tar.gz"), b"hello world").unwrap();

    // Deliberately unreachable address: reaching the network at all would
    // hang/fail instead of returning immediately.
    let result = fetch_src_uri(
        &pkg_dir,
        "https://192.0.2.1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(result, vec!["hello-1.0.tar.gz".to_string()]);
}

/// Expected values from Portage (`app-shells/bash-completion[eselect]`):
/// an enabled conditional distfile is part of `A`; a `!flag?` one is not.
#[test]
fn fetch_src_uri_reduces_use_conditional_groups_against_the_resolved_use() {
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    fs::write(distdir.join("hello-1.0.tar.gz"), b"hello world").unwrap();
    let src_uri = "eselect? ( https://192.0.2.1/hello-1.0.tar.gz ) \
                       !eselect? ( https://192.0.2.1/unlisted-1.0.tar.gz )";
    let with_use = |flags: &[&str]| FetchOptions {
        distdir: distdir.path().to_path_buf(),
        gentoo_mirrors: vec![],
        use_flags: flags.iter().map(|f| f.to_string()).collect(),
        ..FetchOptions::default()
    };
    assert_eq!(
        fetch_src_uri(&pkg_dir, src_uri, &with_use(&["eselect"])).unwrap(),
        vec!["hello-1.0.tar.gz".to_string()]
    );
    // Flag off: the negated group is selected (and refused -- no
    // Manifest entry), the enabled-only file is not.
    let err = fetch_src_uri(&pkg_dir, src_uri, &with_use(&[])).unwrap_err();
    assert!(err.contains("unlisted-1.0.tar.gz"), "{err}");
}

#[test]
fn fetch_src_uri_runs_a_configured_fetchcommand() {
    // A configured FETCHCOMMAND is spawned directly, with substitutions.
    // The script runs through `sh`: executing a file another test's fork
    // may still hold open for writing fails with "Text file busy".
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    let uri = format!("{uri_base} -> hello-1.0.tar.gz");
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    let marker = distdir.join("marker");
    let script = distdir.join("fetch.sh");
    fs::write(
        &script,
        format!(
            "#!/bin/sh\ntouch {}\nwget -q -O \"$1\" \"$2\"\n",
            marker.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();

    let fetch_commands = portage_fetch::FetchCommands {
        fetchcommand: Some(format!(
            "/bin/sh {} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
            script.display()
        )),
        resumecommand: Some(format!(
            "/bin/sh {} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
            script.display()
        )),
        ..portage_fetch::FetchCommands::default()
    };
    let result = fetch_src_uri(
        &pkg_dir,
        &uri,
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            fetch_commands: Some(fetch_commands),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(result, vec!["hello-1.0.tar.gz".to_string()]);
    assert!(marker.is_file(), "the configured FETCHCOMMAND ran");
    assert_eq!(
        fs::read(distdir.join("hello-1.0.tar.gz")).unwrap(),
        b"hello world"
    );
    // Portage: fetch.py locks with `wantnewlockfile=1`, so `unlockfile`
    // removes the dotfile (host `-f app-misc/hello` leaves none).
    assert!(
        !distdir.join(".hello-1.0.tar.gz.portage_lockfile").exists(),
        "the distlocks lockfile is removed after the fetch"
    );
    handle.join().unwrap();
}

#[test]
fn fetch_commands_from_config_defaults_an_absent_fetchcommand() {
    // Without FETCHCOMMAND/RESUMECOMMAND the shipped defaults resolve,
    // never `None`.
    let commands = fetch_commands_from_config(&portage_profile::Config::default());
    assert_eq!(commands, portage_fetch::FetchCommands::default());
}

#[test]
fn portage_ssh_opts_from_config_reads_the_scalar() {
    // Absent `PORTAGE_SSH_OPTS` stays None (expands to empty, like Portage).
    let mut config = portage_profile::Config::default();
    config.other_vars.insert(
        "PORTAGE_SSH_OPTS".to_string(),
        "-o User=portage".to_string(),
    );
    assert_eq!(
        portage_ssh_opts_from_config(&config).as_deref(),
        Some("-o User=portage")
    );
    assert_eq!(
        portage_ssh_opts_from_config(&portage_profile::Config::default()),
        None
    );
}

#[test]
fn fetch_src_uri_uses_the_make_globals_default_without_a_config_value() {
    // A config root without make.globals still downloads via the default
    // template.
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    let uri = format!("{uri_base} -> hello-1.0.tar.gz");
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    let config_root = tempdir();
    let eroot = tempdir();
    let config = portage_profile::resolve_config(portage_profile::ResolveConfigArgs {
        config_root: &config_root,
        main_repo_location: &config_root,
        overlay_repos: &[],
        repo_aliases: &[],
        main_repo_name: "gentoo",
        repo_masters: &std::collections::HashMap::new(),
        eroot: &eroot,
    })
    .unwrap();
    assert!(
        !config_root
            .join("usr/share/portage/config/make.globals")
            .exists(),
        "fixture root must have no make.globals"
    );
    let result = fetch_src_uri(
        &pkg_dir,
        &uri,
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            fetch_commands: Some(fetch_commands_from_config(&config)),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(result, vec!["hello-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read(distdir.join("hello-1.0.tar.gz")).unwrap(),
        b"hello world"
    );
    handle.join().unwrap();
}

#[test]
fn fetch_src_uri_symlinks_a_verified_portage_ro_distdirs_file() {
    // A verified read-only copy is symlinked, never downloaded.
    let pkg_dir = tempdir();
    let distdir = tempdir();
    let ro = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    fs::write(ro.join("hello-1.0.tar.gz"), b"hello world").unwrap();
    let result = fetch_src_uri(
        &pkg_dir,
        "https://192.0.2.1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ro_distdirs: vec![ro.path().to_path_buf()],
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(result, vec!["hello-1.0.tar.gz".to_string()]);
    let dest = distdir.join("hello-1.0.tar.gz");
    assert!(
        fs::symlink_metadata(&dest)
            .unwrap()
            .file_type()
            .is_symlink(),
        "the RO distdir copy is symlinked, not copied"
    );
    assert_eq!(fs::read(&dest).unwrap(), b"hello world");
    // A non-existent RO entry is skipped, not an error. The fallback
    // fetch goes to a closed loopback port, which refuses at once.
    // A fresh empty distdir: the first one already holds the symlinked file.
    let fresh = tempdir();
    let err = fetch_src_uri(
        &pkg_dir,
        "http://127.0.0.1:1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: fresh.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ro_distdirs: vec![fresh.join("does-not-exist")],
            ..FetchOptions::default()
        },
    );
    assert!(err.is_err(), "no other candidate can serve the file");
}

#[test]
fn fetch_src_uri_refuses_a_file_with_no_manifest_entry() {
    let pkg_dir = tempdir();
    let distdir = tempdir();
    // No Manifest written at all.
    let err = fetch_src_uri(
        &pkg_dir,
        "https://192.0.2.1/nowhere-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.contains("no Manifest entry"), "{err}");
    assert!(!distdir.join("nowhere-1.0.tar.gz").exists());
}

#[test]
fn fetch_src_uri_refuses_a_manifest_with_only_unknown_algorithms_once() {
    let pkg_dir = tempdir();
    let distdir = tempdir();
    fs::write(
        pkg_dir.join("Manifest"),
        "DIST odd-1.0.tar.gz 11 NOSUCHHASH 00\n",
    )
    .unwrap();
    // A good file is already there: it must survive untouched.
    fs::write(distdir.join("odd-1.0.tar.gz"), b"hello world").unwrap();
    let err = fetch_src_uri(
        &pkg_dir,
        "https://192.0.2.1/odd-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.contains("incomplete digests: NOSUCHHASH"), "{err}");
    assert!(!err.contains("digest verification failed"), "{err}");
    let names: Vec<String> = fs::read_dir(&*distdir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["odd-1.0.tar.gz"], "nothing renamed aside or added");
}

#[test]
fn fetch_src_uri_really_downloads_via_a_real_wget_subprocess_and_verifies_it() {
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    let uri = format!("{uri_base} -> hello-1.0.tar.gz");

    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    let result = fetch_src_uri(
        &pkg_dir,
        &uri,
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(result, vec!["hello-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read(distdir.join("hello-1.0.tar.gz")).unwrap(),
        b"hello world"
    );
    handle.join().unwrap();
}

/// Serves `body` in two halves: the first connection drops mid-transfer;
/// the second answers `wget -c`'s `Range` request with the rest.
fn serve_dropped_then_resumed(
    body: Vec<u8>,
    split: usize,
) -> (String, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let total = body.len();
    let handle = std::thread::spawn(move || {
        // Connection 1: header promises `total`, but only `split`
        // bytes are written before the connection drops.
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\n\
                     Connection: close\r\n\r\n"
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body[..split]);
            let _ = stream.flush();
        }
        // Connection 2: `wget -c` asks for `bytes=split-`.
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(
                req.contains(&format!("Range: bytes={split}-")),
                "wget -c must send a Range header, got:\n{req}"
            );
            let header = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\n\
                     Content-Range: bytes {split}-{}/{total}\r\nConnection: close\r\n\r\n",
                total - split,
                total - 1
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body[split..]);
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}/file"), handle)
}

#[test]
fn fetch_src_uri_resumes_a_dropped_download_with_wget_c() {
    let (uri_base, handle) = serve_dropped_then_resumed(b"hello world".to_vec(), 5);
    let uri = format!("{uri_base} -> hello-1.0.tar.gz");

    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    let result = fetch_src_uri(
        &pkg_dir,
        &uri,
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .expect("the dropped download must be resumed and verified");
    assert_eq!(result, vec!["hello-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read(distdir.join("hello-1.0.tar.gz")).unwrap(),
        b"hello world"
    );
    handle.join().unwrap();
}

/// Serves `body[split..]` to one `wget -c` request asking for
/// `Range: bytes=split-`.
fn serve_range(body: Vec<u8>, split: usize) -> (String, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]);
            assert!(
                request.contains(&format!("Range: bytes={split}-")),
                "wget -c must send a Range header, got:\n{request}"
            );
            let total = body.len();
            let header = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\n\
                 Content-Range: bytes {split}-{}/{total}\r\nConnection: close\r\n\r\n",
                total - split,
                total - 1
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body[split..]);
            let _ = stream.flush();
        }
    });
    (format!("http://127.0.0.1:{port}/file"), handle)
}

#[test]
fn download_path_and_checksum_failure_path_use_portages_names() {
    let dest = Path::new("/distdir/a.bin");
    assert_eq!(
        download_path(dest),
        Path::new("/distdir/a.bin.__download__")
    );
    assert_eq!(
        checksum_failure_path(&download_path(dest), 2),
        Path::new("/distdir/a.bin._checksum_failure_2")
    );
}

#[test]
fn fetch_src_uri_moves_a_wrong_distfile_aside_instead_of_resuming_it() {
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    let uri = format!("{uri_base} -> hello-1.0.tar.gz");
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    fs::write(distdir.join("hello-1.0.tar.gz"), b"WRONG WORLD").unwrap();

    let result = fetch_src_uri(
        &pkg_dir,
        &uri,
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .expect("a wrong distfile must be moved aside and re-fetched");
    assert_eq!(result, vec!["hello-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read(distdir.join("hello-1.0.tar.gz")).unwrap(),
        b"hello world"
    );
    assert_eq!(
        fs::read(distdir.join("hello-1.0.tar.gz._checksum_failure_1")).unwrap(),
        b"WRONG WORLD"
    );
    assert!(!distdir.join("hello-1.0.tar.gz.__download__").exists());
    handle.join().unwrap();
}

#[test]
fn fetch_src_uri_keeps_a_failed_download_as_a_partial_for_the_next_run() {
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    let script = distdir.join("partial.sh");
    fs::write(&script, "#!/bin/sh\nprintf hello > \"$1\"\nexit 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mut perms = fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&script, perms).unwrap();
    let command = format!(
        "/bin/sh {} \"${{DISTDIR}}/${{FILE}}\" \"${{URI}}\"",
        script.display()
    );
    let commands = portage_fetch::FetchCommands {
        fetchcommand: Some(command.clone()),
        resumecommand: Some(command),
        ..portage_fetch::FetchCommands::default()
    };
    let err = fetch_src_uri(
        &pkg_dir,
        "http://127.0.0.1:1/hello-1.0.tar.gz -> hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            fetch_commands: Some(commands),
            ..FetchOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.contains("every candidate failed"), "{err}");
    assert_eq!(
        fs::read(distdir.join("hello-1.0.tar.gz.__download__")).unwrap(),
        b"hello",
        "a failed download keeps the partial for the next run"
    );
    assert!(!distdir.join("hello-1.0.tar.gz").exists());
}

#[test]
fn fetch_src_uri_resumes_a_leftover_partial_from_a_previous_run() {
    let body = b"hello world".to_vec();
    let (uri_base, handle) = serve_range(body.clone(), 5);
    let uri = format!("{uri_base} -> hello-1.0.tar.gz");
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    fs::write(distdir.join("hello-1.0.tar.gz.__download__"), b"hello").unwrap();

    let result = fetch_src_uri(
        &pkg_dir,
        &uri,
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .expect("a leftover partial must be resumed, not restarted");
    assert_eq!(result, vec!["hello-1.0.tar.gz".to_string()]);
    assert_eq!(fs::read(distdir.join("hello-1.0.tar.gz")).unwrap(), body);
    assert!(!distdir.join("hello-1.0.tar.gz.__download__").exists());
    handle.join().unwrap();
}

#[test]
fn fetch_src_uri_rejects_a_real_download_that_fails_digest_verification() {
    // Serves content that mismatches the Manifest's digests/size.
    let (uri_base, handle) = serve_once(b"this is not hello world at all".to_vec());
    let uri = format!("{uri_base} -> wrong-1.0.tar.gz");

    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "wrong-1.0.tar.gz", 11);

    let err = fetch_src_uri(
        &pkg_dir,
        &uri,
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.contains("digest verification failed"), "{err}");
    assert!(
        !distdir.join("wrong-1.0.tar.gz").exists(),
        "a failed-verification download must not be left behind"
    );
    handle.join().unwrap();
}

/// End-to-end `mirror://` resolution through a fixture repo checkout's own
/// `thirdpartymirrors`, fetched and digest-verified.
#[test]
fn fetch_src_uri_resolves_a_real_mirror_uri_via_thirdpartymirrors() {
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    // The stub handler ignores the request path, so appending a
    // `mirror://`-style extra segment is safe.
    let mirror_root = uri_base.trim_end_matches("/file");

    let repo_root = tempdir();
    fs::write(repo_root.join("profiles/repo_name"), "mirrortest\n").unwrap_or_else(|_| {
        fs::create_dir_all(repo_root.join("profiles")).unwrap();
        fs::write(repo_root.join("profiles/repo_name"), "mirrortest\n").unwrap();
    });
    fs::write(
        repo_root.join("profiles/thirdpartymirrors"),
        format!("testmirror {mirror_root}\n"),
    )
    .unwrap();
    let pkg_dir = repo_root.join("dev-libs/mirrorpkg");
    fs::create_dir_all(&pkg_dir).unwrap();
    write_manifest(&pkg_dir, "foo-1.0.tar.gz", 11);

    let distdir = tempdir();
    let filenames = fetch_src_uri(
        &pkg_dir,
        "mirror://testmirror/foo-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(filenames, vec!["foo-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read_to_string(distdir.join("foo-1.0.tar.gz")).unwrap(),
        "hello world"
    );
    handle.join().unwrap();
}

/// End-to-end `custommirrors` proof: resolves with no `thirdpartymirrors`
/// entry for the name, proving independent consultation.
#[test]
fn fetch_src_uri_resolves_a_real_mirror_uri_via_custommirrors() {
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    let mirror_root = uri_base.trim_end_matches("/file");

    let config_root = tempdir();
    fs::create_dir_all(config_root.join("etc/portage")).unwrap();
    fs::write(
        config_root.join("etc/portage/mirrors"),
        format!("testmirror {mirror_root}\n"),
    )
    .unwrap();

    let pkg_dir = tempdir();
    write_manifest(&pkg_dir, "foo-1.0.tar.gz", 11);

    let distdir = tempdir();
    let filenames = fetch_src_uri(
        &pkg_dir,
        "mirror://testmirror/foo-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            config_root: config_root.path().to_path_buf(),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(filenames, vec!["foo-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read_to_string(distdir.join("foo-1.0.tar.gz")).unwrap(),
        "hello world"
    );
    handle.join().unwrap();
}

/// The default `config_root` sentinel fails with `ENOTDIR`, not `NotFound`:
/// must still degrade to "no custommirrors" with a clean error.
#[test]
fn fetch_src_uri_degrades_gracefully_when_config_root_is_the_default_sentinel() {
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "foo-1.0.tar.gz", 11);

    let err = fetch_src_uri(
        &pkg_dir,
        "mirror://unknown-name/foo-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.contains("no working candidate mirror"), "{err}");
}

/// End-to-end `GENTOO_MIRRORS` fallback: the literal URI is unreachable, so
/// only the mirror can serve the file (flat path, nothing cached).
#[test]
fn fetch_src_uri_falls_back_to_gentoo_mirrors_when_the_primary_uri_is_unreachable() {
    let (mirror_root, requested, handle) = serve_mirror(
        vec![("/distfiles/hello-1.0.tar.gz", b"hello world".to_vec())],
        2,
    );

    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    let filenames = fetch_src_uri(
        &pkg_dir,
        "http://127.0.0.1:1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![mirror_root],
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(filenames, vec!["hello-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read_to_string(distdir.join("hello-1.0.tar.gz")).unwrap(),
        "hello world"
    );
    handle.join().unwrap();
    assert_eq!(
        *requested.lock().unwrap(),
        vec!["/distfiles/layout.conf", "/distfiles/hello-1.0.tar.gz"]
    );
    assert!(
        !distdir.join(".mirror-cache.json").exists(),
        "an unreadable layout.conf is not cached"
    );
}

/// A mirror's filename-hash layout: the file is fetched from the hashed
/// path Portage computes, the downloaded
/// `layout.conf` is left as `.layout.conf.<host>`, and the structure
/// is cached in Portage's `.mirror-cache.json` shape.
#[test]
fn fetch_src_uri_follows_a_mirrors_filename_hash_layout_and_caches_it() {
    let (mirror_root, requested, handle) = serve_mirror(
        vec![
            (
                "/distfiles/layout.conf",
                b"[structure]\n0=filename-hash BLAKE2B 8\n".to_vec(),
            ),
            ("/distfiles/ce/hello-1.0.tar.gz", b"hello world".to_vec()),
        ],
        2,
    );
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    fetch_src_uri(
        &pkg_dir,
        "http://127.0.0.1:1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![mirror_root.clone()],
            mirror_cache_now: Some(1800000000.5),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    handle.join().unwrap();
    assert_eq!(
        *requested.lock().unwrap(),
        vec!["/distfiles/layout.conf", "/distfiles/ce/hello-1.0.tar.gz"]
    );
    assert!(distdir.join(".layout.conf.127.0.0.1").is_file());
    assert_eq!(
        fs::read_to_string(distdir.join(".mirror-cache.json")).unwrap(),
        format!(r#"{{"{mirror_root}": [1800000000.5, [["filename-hash", "BLAKE2B", "8"]]]}}"#)
    );
}

/// A cache entry younger than a day is used as-is; an older one is
/// refreshed and rewritten.
#[test]
fn fetch_src_uri_uses_a_fresh_mirror_cache_entry_and_refreshes_a_stale_one() {
    let now = 1800000000.0;
    for (age, expect_layout_request) in [(10.0, false), (90000.0, true)] {
        let hashed = "/distfiles/ce/hello-1.0.tar.gz";
        let mut routes = vec![(hashed, b"hello world".to_vec())];
        if expect_layout_request {
            routes.push((
                "/distfiles/layout.conf",
                b"[structure]\n0=filename-hash BLAKE2B 8\n".to_vec(),
            ));
        }
        let connections = routes.len();
        let (mirror_root, requested, handle) = serve_mirror(routes, connections);
        let pkg_dir = tempdir();
        let distdir = tempdir();
        write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
        fs::write(
            distdir.join(".mirror-cache.json"),
            format!(
                r#"{{"{mirror_root}": [{}, [["filename-hash", "BLAKE2B", "8"]]]}}"#,
                now - age
            ),
        )
        .unwrap();

        fetch_src_uri(
            &pkg_dir,
            "http://127.0.0.1:1/hello-1.0.tar.gz",
            &FetchOptions {
                distdir: distdir.path().to_path_buf(),
                gentoo_mirrors: vec![mirror_root.clone()],
                mirror_cache_now: Some(now),
                ..FetchOptions::default()
            },
        )
        .unwrap();
        handle.join().unwrap();
        let requested = requested.lock().unwrap().clone();
        if expect_layout_request {
            assert_eq!(requested, vec!["/distfiles/layout.conf", hashed], "stale");
            assert!(
                fs::read_to_string(distdir.join(".mirror-cache.json"))
                    .unwrap()
                    .contains("[1800000000.0, "),
                "stale entry rewritten with the new time"
            );
        } else {
            assert_eq!(requested, vec![hashed], "fresh");
        }
    }
}

/// A file fetched from an earlier candidate never asks a later mirror for
/// its `layout.conf`.
#[test]
fn fetch_src_uri_never_contacts_a_mirror_it_does_not_reach() {
    let (literal_root, _, literal_handle) =
        serve_mirror(vec![("/hello-1.0.tar.gz", b"hello world".to_vec())], 1);
    let (mirror_root, mirror_requests, mirror_handle) = serve_mirror(vec![], 1);
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    fetch_src_uri(
        &pkg_dir,
        &format!("{literal_root}/hello-1.0.tar.gz"),
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![mirror_root.clone()],
            restrict_primaryuri: true,
            ..FetchOptions::default()
        },
    )
    .unwrap();
    literal_handle.join().unwrap();
    unblock_server(&mirror_root);
    mirror_handle.join().unwrap();
    assert!(mirror_requests.lock().unwrap().is_empty());
    assert!(!distdir.join(".mirror-cache.json").exists());
}

/// `RESTRICT=mirror`: the public fallback is not tried, so an unreachable
/// primary URI fails the fetch and the mirror is never contacted.
#[test]
fn fetch_src_uri_restrict_mirror_skips_the_gentoo_mirrors_fallback() {
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    let mirror_addr = uri_base
        .trim_start_matches("http://")
        .trim_end_matches("/file")
        .to_string();
    let mirror_root = format!("http://{mirror_addr}");

    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    let err = fetch_src_uri(
        &pkg_dir,
        "http://127.0.0.1:1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![mirror_root],
            restrict_mirror: true,
            ..FetchOptions::default()
        },
    )
    .unwrap_err();
    // Only the unreachable primary URI was tried.
    assert!(err.contains("127.0.0.1:1"), "{err}");
    assert!(!distdir.join("hello-1.0.tar.gz").exists());

    // Unblock the still-parked server thread so it can exit cleanly.
    let _ = std::net::TcpStream::connect(&mirror_addr);
    handle.join().unwrap();
}

/// A `mirror+` prefix re-permits the public fallback under
/// `RESTRICT=mirror`, so the mirror rescues the fetch.
#[test]
fn fetch_src_uri_mirror_prefix_re_permits_the_gentoo_mirrors_fallback_under_restrict_mirror() {
    // No `layout.conf` on this mirror (404): flat path.
    let (mirror_root, _, handle) = serve_mirror(
        vec![("/distfiles/hello-1.0.tar.gz", b"hello world".to_vec())],
        2,
    );

    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    let filenames = fetch_src_uri(
        &pkg_dir,
        "mirror+http://127.0.0.1:1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![mirror_root],
            restrict_mirror: true,
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(filenames, vec!["hello-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read_to_string(distdir.join("hello-1.0.tar.gz")).unwrap(),
        "hello world"
    );
    handle.join().unwrap();
}

/// `RESTRICT=mirror` bars only the public list: a `mirror://` URI's own
/// `custommirrors` expansion is still tried.
#[test]
fn fetch_src_uri_restrict_mirror_still_allows_a_custommirror() {
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    let mirror_root = uri_base.trim_end_matches("/file");

    let config_root = tempdir();
    fs::create_dir_all(config_root.join("etc/portage")).unwrap();
    fs::write(
        config_root.join("etc/portage/mirrors"),
        format!("testmirror {mirror_root}\n"),
    )
    .unwrap();

    let pkg_dir = tempdir();
    write_manifest(&pkg_dir, "foo-1.0.tar.gz", 11);

    let distdir = tempdir();
    let filenames = fetch_src_uri(
        &pkg_dir,
        "mirror://testmirror/foo-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            config_root: config_root.path().to_path_buf(),
            restrict_mirror: true,
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(filenames, vec!["foo-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read_to_string(distdir.join("foo-1.0.tar.gz")).unwrap(),
        "hello world"
    );
    handle.join().unwrap();
}

/// A `/`-rooted `GENTOO_MIRRORS` entry is a local directory the missing
/// file is copied from -- before any download, whatever the restrictions.
#[test]
fn fetch_src_uri_copies_a_missing_file_from_an_on_filesystem_mirror() {
    for (layout_conf, rel) in [
        (None, "hello-1.0.tar.gz"),
        (
            Some("[structure]\n0=filename-hash BLAKE2B 8\n"),
            "ce/hello-1.0.tar.gz",
        ),
    ] {
        for restrict_fetch in [false, true] {
            let mirror_dir = tempdir();
            if let Some(conf) = layout_conf {
                fs::write(mirror_dir.join("layout.conf"), conf).unwrap();
            }
            fs::create_dir_all(mirror_dir.join(rel).parent().unwrap()).unwrap();
            fs::write(mirror_dir.join(rel), "hello world").unwrap();
            let pkg_dir = tempdir();
            let distdir = tempdir();
            write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

            let filenames = fetch_src_uri(
                &pkg_dir,
                "http://127.0.0.1:1/hello-1.0.tar.gz",
                &FetchOptions {
                    distdir: distdir.path().to_path_buf(),
                    gentoo_mirrors: vec![format!("{}/", mirror_dir.display())],
                    restrict_fetch,
                    ..FetchOptions::default()
                },
            )
            .unwrap_or_else(|e| panic!("{rel} restrict_fetch={restrict_fetch}: {e}"));
            assert_eq!(filenames, vec!["hello-1.0.tar.gz".to_string()]);
            assert_eq!(
                fs::read_to_string(distdir.join("hello-1.0.tar.gz")).unwrap(),
                "hello world"
            );
            assert!(!distdir.join(".mirror-cache.json").exists());
        }
    }
}

/// `custommirrors["local"]` `/` entries come before `/`-rooted
/// `GENTOO_MIRRORS`; first mirror with a digest-satisfying copy wins.
#[test]
fn fetch_src_uri_tries_local_fsmirrors_before_gentoo_mirrors_dirs() {
    let empty_local = tempdir();
    let local = tempdir();
    fs::write(local.join("hello-1.0.tar.gz"), "hello world").unwrap();
    let public = tempdir();
    fs::write(public.join("hello-1.0.tar.gz"), "HELLO WORLD").unwrap();
    let config_root = tempdir();
    fs::create_dir_all(config_root.join("etc/portage")).unwrap();
    fs::write(
        config_root.join("etc/portage/mirrors"),
        format!("local {} {}\n", empty_local.display(), local.display()),
    )
    .unwrap();
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    fetch_src_uri(
        &pkg_dir,
        "http://127.0.0.1:1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![public.display().to_string()],
            config_root: config_root.path().to_path_buf(),
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(distdir.join("hello-1.0.tar.gz")).unwrap(),
        "hello world"
    );
}

/// A `/`-rooted entry is never handed to `wget`: only the download
/// candidates are tried and reported.
#[test]
fn fetch_src_uri_never_downloads_from_a_slash_rooted_gentoo_mirror() {
    let mirror_dir = tempdir();
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    let err = fetch_src_uri(
        &pkg_dir,
        "http://127.0.0.1:1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![mirror_dir.display().to_string()],
            ..FetchOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.contains("127.0.0.1:1"), "{err}");
    assert!(!err.contains(&mirror_dir.display().to_string()), "{err}");
}

#[test]
fn has_enough_space_checks_free_disk_space() {
    let distdir = tempdir();
    // Typical systems have at least a few GB of free space;
    // test with a huge number that should fail.
    assert!(
        has_enough_space(&distdir, 100),
        "typical DISTDIR should have more than 100 bytes free"
    );
    // A ridiculously large number (larger than most disks)
    let impossible_size = u64::MAX / 2;
    assert!(
        !has_enough_space(&distdir, impossible_size),
        "should not have {impossible_size} bytes free"
    );
}

#[test]
fn fetch_src_uri_fsmirrors_with_layout_conf_resolution() {
    let mirror = tempdir();
    // Create a file in the filesystem mirror using flat layout
    fs::write(mirror.join("hello-1.0.tar.gz"), "hello world").unwrap();
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    // Fetch from the filesystem mirror (flat layout)
    let result = fetch_src_uri(
        &pkg_dir,
        "http://127.0.0.1:999/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![mirror.display().to_string()],
            ..FetchOptions::default()
        },
    );

    assert!(
        result.is_ok(),
        "should successfully copy from filesystem mirror"
    );
    assert_eq!(
        fs::read_to_string(distdir.join("hello-1.0.tar.gz")).unwrap(),
        "hello world"
    );
}

/// `RESTRICT=fetch`: a missing distfile fails without ever contacting the
/// URI or the mirror server.
#[test]
fn fetch_src_uri_restrict_fetch_bars_the_plain_uri_and_public_mirrors() {
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    let mirror_addr = uri_base
        .trim_start_matches("http://")
        .trim_end_matches("/file")
        .to_string();
    let mirror_root = format!("http://{mirror_addr}");

    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    let err = fetch_src_uri(
        &pkg_dir,
        // A *reachable* server -- proving it's the RESTRICT=fetch
        // gate, not a connection failure, that stops the fetch.
        &format!("{uri_base} -> hello-1.0.tar.gz"),
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![mirror_root],
            restrict_fetch: true,
            ..FetchOptions::default()
        },
    )
    .unwrap_err();
    assert!(err.contains("RESTRICT=fetch"), "{err}");
    assert!(!distdir.join("hello-1.0.tar.gz").exists());

    // The server was never contacted -- unblock it so it exits.
    let _ = std::net::TcpStream::connect(&mirror_addr);
    handle.join().unwrap();
}

/// `RESTRICT=fetch` still accepts an already-verified `DISTDIR` copy.
#[test]
fn fetch_src_uri_restrict_fetch_uses_an_already_verified_distdir_copy() {
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    fs::write(distdir.join("hello-1.0.tar.gz"), b"hello world").unwrap();

    let filenames = fetch_src_uri(
        &pkg_dir,
        "https://192.0.2.1/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            restrict_fetch: true,
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(filenames, vec!["hello-1.0.tar.gz".to_string()]);
}

/// A `fetch+` prefix re-permits the plain URI under `RESTRICT=fetch`.
#[test]
fn fetch_src_uri_fetch_prefix_re_permits_the_uri_under_restrict_fetch() {
    let (uri_base, handle) = serve_once(b"hello world".to_vec());
    let uri = format!("fetch+{uri_base} -> hello-1.0.tar.gz");

    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

    let filenames = fetch_src_uri(
        &pkg_dir,
        &uri,
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            restrict_fetch: true,
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(filenames, vec!["hello-1.0.tar.gz".to_string()]);
    assert_eq!(
        fs::read_to_string(distdir.join("hello-1.0.tar.gz")).unwrap(),
        "hello world"
    );
    handle.join().unwrap();
}

fn test_entry(uri: &str, filename: &str) -> SrcUriEntry {
    SrcUriEntry {
        uri: uri.to_string(),
        filename: filename.to_string(),
        override_mirror: false,
        override_fetch: false,
    }
}

fn test_options() -> FetchOptions {
    let distdir = tempdir();
    FetchOptions {
        distdir: distdir.path().to_path_buf(),
        gentoo_mirrors: vec![
            "https://public1.example.com".to_string(),
            "https://public2.example.com".to_string(),
        ],
        ..FetchOptions::default()
    }
}

/// `--pretend --fetchonly` lists, per file, every candidate in `fetch()` order (mirrors
/// first, the literal URI last) without downloading; `--fetch-all-uri` lists the files
/// of USE-disabled groups too. Oracle: Portage 3.0.82.2 `-pf`/`-pF`
/// (`LLM/evidence/2026-10-18-401-s0/`).
#[test]
fn list_src_uri_lists_candidates_and_all_uri_files() {
    let mut options = test_options();
    options.gentoo_mirrors = vec!["/local/fsmirror".to_string()];
    let dir = tempdir();
    let src_uri = "https://example.invalid/a-1.tar.gz flag? ( https://example.invalid/b-1.tar.gz )";
    let listed = list_src_uri(&dir, src_uri, false, &options).unwrap();
    assert_eq!(listed, [vec!["https://example.invalid/a-1.tar.gz"]]);
    let all = list_src_uri(&dir, src_uri, true, &options).unwrap();
    assert_eq!(
        all,
        [
            vec!["https://example.invalid/a-1.tar.gz"],
            vec!["https://example.invalid/b-1.tar.gz"]
        ]
    );
}

/// A plain URI sorts after the mirror lists, last (Portage's `fetch`
/// order).
#[test]
fn assemble_candidates_orders_plain_uri_after_the_mirror_lists() {
    use std::collections::HashMap;
    let mut custom: HashMap<String, Vec<String>> = HashMap::new();
    custom.insert(
        "local".to_string(),
        vec!["https://local-mirror.example.com".to_string()],
    );
    let options = test_options();
    assert_eq!(
        assemble_candidates(
            &[&test_entry(
                "https://primary.example.com/f-1.0.tar.gz",
                "f-1.0.tar.gz"
            )],
            &custom,
            &HashMap::new(),
            &options,
        ),
        vec![
            mirror("https://local-mirror.example.com"),
            mirror("https://public1.example.com"),
            mirror("https://public2.example.com"),
            uri("https://primary.example.com/f-1.0.tar.gz"),
        ]
    );
}

fn mirror(root: &str) -> Candidate {
    Candidate::Mirror(root.to_string())
}

fn uri(uri: &str) -> Candidate {
    Candidate::Uri(uri.to_string())
}

/// Under `RESTRICT=primaryuri` the literal (plus third-party expansions)
/// moves ahead of the mirror lists.
#[test]
fn assemble_candidates_prepends_the_literal_under_restrict_primaryuri() {
    use std::collections::HashMap;
    let mut custom: HashMap<String, Vec<String>> = HashMap::new();
    custom.insert(
        "local".to_string(),
        vec!["https://local-mirror.example.com".to_string()],
    );
    let mut third: HashMap<String, Vec<String>> = HashMap::new();
    third.insert(
        "gentoo".to_string(),
        vec!["https://third.example.com/distfiles".to_string()],
    );
    let mut options = test_options();
    options.restrict_primaryuri = true;
    // Plain URI: literal first, then local, public (no expansions
    // for a non-mirror:// token, no third-party tail).
    assert_eq!(
        assemble_candidates(
            &[&test_entry(
                "https://primary.example.com/f-1.0.tar.gz",
                "f-1.0.tar.gz"
            )],
            &custom,
            &third,
            &options,
        )[..2],
        vec![
            uri("https://primary.example.com/f-1.0.tar.gz"),
            mirror("https://local-mirror.example.com"),
        ]
    );
    // mirror:// URI: literal group is empty, so the third-party
    // expansions lead (twice: the primary-uri group tail, then the
    // inline expansions after the mirror lists).
    let got = assemble_candidates(
        &[&test_entry("mirror://gentoo/f-1.0.tar.gz", "f-1.0.tar.gz")],
        &custom,
        &third,
        &options,
    );
    let third_url = uri("https://third.example.com/distfiles/f-1.0.tar.gz");
    assert_eq!(
        got,
        vec![
            third_url.clone(),
            mirror("https://local-mirror.example.com"),
            mirror("https://public1.example.com"),
            mirror("https://public2.example.com"),
            third_url,
        ]
    );
}

/// Expected values from Portage's `fetch(..., listonly=1)`: the public
/// mirror once, inline expansions, then literals last-listed-first plus
/// third-party expansions again -- or that group first under primaryuri.
#[test]
fn assemble_candidates_groups_a_files_uris_like_portage_listonly() {
    use std::collections::HashMap;
    let mut third: HashMap<String, Vec<String>> = HashMap::new();
    third.insert(
        "gnome".to_string(),
        vec!["https://download.gnome.org/".to_string()],
    );
    let mut options = test_options();
    options.gentoo_mirrors = vec!["http://127.0.0.1:1".to_string()];
    let public = mirror("http://127.0.0.1:1");
    let (a, b, c) = (
        test_entry("http://a.example/f-1.tar.gz", "f-1.tar.gz"),
        test_entry("http://b.example/f-1.tar.gz", "f-1.tar.gz"),
        test_entry("http://c.example/f-1.tar.gz", "f-1.tar.gz"),
    );
    let gnome = test_entry("mirror://gnome/x/f-1.tar.gz", "f-1.tar.gz");
    let gnome_url = uri("https://download.gnome.org/x/f-1.tar.gz");
    let (ua, ub, uc) = (
        uri("http://a.example/f-1.tar.gz"),
        uri("http://b.example/f-1.tar.gz"),
        uri("http://c.example/f-1.tar.gz"),
    );
    for (group, default, primaryuri) in [
        (
            vec![&a, &b, &c],
            vec![public.clone(), uc.clone(), ub.clone(), ua.clone()],
            vec![uc.clone(), ub.clone(), ua.clone(), public.clone()],
        ),
        (
            vec![&a, &gnome, &b],
            vec![
                public.clone(),
                gnome_url.clone(),
                ub.clone(),
                ua.clone(),
                gnome_url.clone(),
            ],
            vec![
                ub.clone(),
                ua.clone(),
                gnome_url.clone(),
                public.clone(),
                gnome_url.clone(),
            ],
        ),
    ] {
        options.restrict_primaryuri = false;
        assert_eq!(
            assemble_candidates(&group, &HashMap::new(), &third, &options),
            default
        );
        options.restrict_primaryuri = true;
        assert_eq!(
            assemble_candidates(&group, &HashMap::new(), &third, &options),
            primaryuri
        );
    }
}

/// The second digest failure jumps to the primary URIs (mirror 3 never
/// contacted); with a cap of 2 nothing after the second failure is tried.
#[test]
fn fetch_src_uri_checksum_failures_switch_to_primary_uris_then_stop_at_the_cap() {
    for (cap, expect_success) in [(5, true), (2, false)] {
        let bad = || {
            serve_mirror(
                vec![("/distfiles/hello-1.0.tar.gz", b"HELLO WORLD".to_vec())],
                2,
            )
        };
        let (m1, _, h1) = bad();
        let (m2, _, h2) = bad();
        let (m3, m3_requests, h3) = bad();
        let (literal_root, literal_requests, hl) =
            serve_mirror(vec![("/hello-1.0.tar.gz", b"hello world".to_vec())], 1);
        let pkg_dir = tempdir();
        let distdir = tempdir();
        write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);

        let result = fetch_src_uri(
            &pkg_dir,
            &format!("{literal_root}/hello-1.0.tar.gz"),
            &FetchOptions {
                distdir: distdir.path().to_path_buf(),
                gentoo_mirrors: vec![m1, m2, m3.clone()],
                checksum_failure_max_tries: cap,
                ..FetchOptions::default()
            },
        );
        h1.join().unwrap();
        h2.join().unwrap();
        unblock_server(&m3);
        h3.join().unwrap();
        if !expect_success {
            unblock_server(&literal_root);
        }
        hl.join().unwrap();
        assert!(
            m3_requests.lock().unwrap().is_empty(),
            "cap={cap}: mirror 3 never contacted"
        );
        if expect_success {
            result.unwrap_or_else(|e| panic!("cap={cap}: {e}"));
            assert_eq!(
                fs::read_to_string(distdir.join("hello-1.0.tar.gz")).unwrap(),
                "hello world"
            );
        } else {
            let err = result.unwrap_err();
            assert!(literal_requests.lock().unwrap().is_empty(), "{err}");
            assert_eq!(
                err.matches("digest verification failed").count(),
                2,
                "{err}"
            );
        }
    }
}

#[test]
fn checksum_failure_max_tries_parses_like_portage() {
    assert_eq!(checksum_failure_max_tries(None), (5, vec![]));
    assert_eq!(checksum_failure_max_tries(Some("3")), (3, vec![]));
    assert_eq!(
            checksum_failure_max_tries(Some("many")),
            (
                5,
                vec![
                    "!!! Variable PORTAGE_FETCH_CHECKSUM_TRY_MIRRORS contains non-integer value: 'many'"
                        .to_string(),
                    "!!! Using PORTAGE_FETCH_CHECKSUM_TRY_MIRRORS default value: 5".to_string(),
                ]
            )
        );
    assert_eq!(checksum_failure_max_tries(Some("0")).0, 5);
    assert_eq!(
        checksum_failure_max_tries(Some("0")).1[0],
        "!!! Variable PORTAGE_FETCH_CHECKSUM_TRY_MIRRORS contains value less than 1: '0'"
    );
}

#[test]
fn checksum_failures_rename_bad_files_with_deterministic_suffix() {
    let bad = || serve_mirror(vec![("/distfiles/bad-1.0.tar.gz", b"BAD DATA".to_vec())], 2);
    let (m1, _, _h1) = bad();
    let (m2, _, _h2) = bad();
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "bad-1.0.tar.gz", 8);

    let result = fetch_src_uri(
        &pkg_dir,
        &format!("{m1}/distfiles/bad-1.0.tar.gz"),
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![m2],
            checksum_failure_max_tries: 2,
            ..FetchOptions::default()
        },
    );

    assert!(
        result.is_err(),
        "fetch should fail after 2 checksum failures"
    );

    let entries = portage_util::read_dir_entries(&distdir).unwrap();
    let mut bad_files: Vec<_> = entries
        .into_iter()
        .filter_map(|e| {
            let path = e.path();
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.contains("_checksum_failure_"))
                .unwrap_or(false)
            {
                Some(path)
            } else {
                None
            }
        })
        .collect();

    assert_eq!(
        bad_files.len(),
        2,
        "should have 2 renamed bad files with _checksum_failure_ suffix"
    );
    bad_files.sort();
    for (i, path) in bad_files.iter().enumerate() {
        assert!(
            path.to_string_lossy()
                .contains(&format!("_checksum_failure_{}", i + 1)),
            "bad file {} should have suffix _checksum_failure_{}",
            i,
            i + 1
        );
    }
}

/// Entries grouped by distfile in first-seen order, duplicates dropped.
#[test]
fn group_by_filename_keeps_first_seen_order_and_drops_repeated_uris() {
    let entries = vec![
        test_entry("http://a.example/f-1.tar.gz", "f-1.tar.gz"),
        test_entry("http://a.example/g-1.tar.gz", "g-1.tar.gz"),
        test_entry("http://b.example/f-1.tar.gz", "f-1.tar.gz"),
        test_entry("http://a.example/f-1.tar.gz", "f-1.tar.gz"),
    ];
    let groups = group_by_filename(&entries);
    assert_eq!(
        groups
            .iter()
            .map(|(name, g)| (*name, g.iter().map(|e| e.uri.as_str()).collect::<Vec<_>>()))
            .collect::<Vec<_>>(),
        vec![
            (
                "f-1.tar.gz",
                vec!["http://a.example/f-1.tar.gz", "http://b.example/f-1.tar.gz"]
            ),
            ("g-1.tar.gz", vec!["http://a.example/g-1.tar.gz"]),
        ]
    );
}

/// A multiply-sourced file is still listed once.
#[test]
fn fetch_src_uri_returns_a_multiply_sourced_file_once() {
    let pkg_dir = tempdir();
    let distdir = tempdir();
    write_manifest(&pkg_dir, "hello-1.0.tar.gz", 11);
    fs::write(distdir.join("hello-1.0.tar.gz"), "hello world").unwrap();
    let filenames = fetch_src_uri(
        &pkg_dir,
        "http://a.example/hello-1.0.tar.gz http://b.example/hello-1.0.tar.gz",
        &FetchOptions {
            distdir: distdir.path().to_path_buf(),
            gentoo_mirrors: vec![],
            ..FetchOptions::default()
        },
    )
    .unwrap();
    assert_eq!(filenames, vec!["hello-1.0.tar.gz".to_string()]);
}

/// `RESTRICT=fetch` bars the literal (and `force-mirror` even a
/// re-permitted one); the mirror lists are unaffected.
#[test]
fn assemble_candidates_bars_the_literal_under_fetch_restrictions() {
    use std::collections::HashMap;
    let entry = test_entry("https://primary.example.com/f-1.0.tar.gz", "f-1.0.tar.gz");
    let mut options = test_options();
    options.restrict_fetch = true;
    let got = assemble_candidates(&[&entry], &HashMap::new(), &HashMap::new(), &options);
    assert!(
        got.is_empty(),
        "restrict_fetch bars the literal and the public list alike: {got:?}"
    );
    let mut options = test_options();
    options.force_mirror = true;
    let mut fetch_entry = entry.clone();
    fetch_entry.override_fetch = true;
    let got = assemble_candidates(&[&fetch_entry], &HashMap::new(), &HashMap::new(), &options);
    assert!(
        !got.iter()
            .any(|c| matches!(c, Candidate::Uri(u) if u.contains("primary.example.com"))),
        "force-mirror skips even a fetch+-re-permitted literal: {got:?}"
    );
}

/// Localhost addresses where nothing listens, so the failure text pins the
/// tried order without any server. The ports are privileged: the system
/// never hands them to another test's server.
const CLOSED_HOST: &str = "http://127.0.0.1:1";
const OTHER_CLOSED_HOST: &str = "http://127.0.0.1:2";

/// The failure report lists candidates in tried order: mirrors before
/// literals by default, literal first under primaryuri.
#[test]
fn fetch_src_uri_tries_candidates_in_assembled_order() {
    let public = format!("{CLOSED_HOST}/distfiles/");
    let literal = format!("{OTHER_CLOSED_HOST}/f-1.0.tar.gz");
    let run = |restrict_primaryuri: bool| {
        let pkg_dir = tempdir();
        let distdir = tempdir();
        write_manifest(&pkg_dir, "f-1.0.tar.gz", 11);
        fetch_src_uri(
            &pkg_dir,
            &literal,
            &FetchOptions {
                distdir: distdir.path().to_path_buf(),
                gentoo_mirrors: vec![CLOSED_HOST.to_string()],
                restrict_primaryuri,
                ..FetchOptions::default()
            },
        )
        .unwrap_err()
    };
    let err = run(false);
    let public_at = err.find(&public).expect("public mirror tried");
    let literal_at = err.find(&literal).expect("literal URI tried");
    assert!(
        public_at < literal_at,
        "mirrors before literals by default: {err}"
    );
    let err = run(true);
    let public_at = err.find(&public).expect("public mirror tried");
    let literal_at = err.find(&literal).expect("literal URI tried");
    assert!(
        literal_at < public_at,
        "literal first under primaryuri: {err}"
    );
}

/// A twice-listed third-party expansion is still attempted exactly once,
/// in both primaryuri modes.
#[test]
fn fetch_src_uri_attempts_a_repeated_candidate_only_once() {
    let mirror_root = CLOSED_HOST;
    let expanded = format!("{mirror_root}/foo-1.0.tar.gz");
    for restrict_primaryuri in [false, true] {
        let repo_root = tempdir();
        fs::create_dir_all(repo_root.join("profiles")).unwrap();
        fs::write(repo_root.join("profiles/repo_name"), "mirrortest\n").unwrap();
        fs::write(
            repo_root.join("profiles/thirdpartymirrors"),
            format!("testmirror {mirror_root}\n"),
        )
        .unwrap();
        let pkg_dir = repo_root.join("dev-libs/mirrorpkg");
        fs::create_dir_all(&pkg_dir).unwrap();
        write_manifest(&pkg_dir, "foo-1.0.tar.gz", 11);

        let distdir = tempdir();
        let err = fetch_src_uri(
            &pkg_dir,
            "mirror://testmirror/foo-1.0.tar.gz",
            &FetchOptions {
                distdir: distdir.path().to_path_buf(),
                gentoo_mirrors: vec![],
                restrict_primaryuri,
                ..FetchOptions::default()
            },
        )
        .unwrap_err();
        assert_eq!(
            err.matches(&expanded).count(),
            1,
            "primaryuri={restrict_primaryuri}: one attempt, one error: {err}"
        );
    }
}

#[test]
fn a_bad_file_moved_aside_never_replaces_an_earlier_one() {
    let distdir = tempdir();
    let dest = distdir.join("a.bin");
    let aside = |n: usize| fs::read(distdir.join(format!("a.bin._checksum_failure_{n}")));
    for body in [b"first", b"other"] {
        fs::write(&dest, body).unwrap();
        set_aside_for_refetch(&dest);
        assert!(!dest.exists());
    }
    assert_eq!(aside(1).unwrap(), b"first");
    assert_eq!(aside(2).unwrap(), b"other");
}
