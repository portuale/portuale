use super::*;

/// Recursively copy `src` to `dst`, preserving symlinks.
fn copy_tree(src: &std::path::Path, dst: &std::path::Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let dst_path = dst.join(entry.file_name());
        let ft = entry.file_type().unwrap();
        if ft.is_symlink() {
            let target = std::fs::read_link(entry.path()).unwrap();
            std::os::unix::fs::symlink(target, dst_path).unwrap();
        } else if ft.is_dir() {
            copy_tree(&entry.path(), &dst_path);
        } else if ft.is_file() {
            std::fs::copy(entry.path(), dst_path).unwrap();
        }
    }
}

/// One host's client-side paths: its own root, workdir, bin dir and
/// `PORTAGE_TMPDIR`. The config root is shared by every host of a test.
struct TwoHostRun {
    hostname: &'static str,
    root: std::path::PathBuf,
    work: std::path::PathBuf,
    bindir: std::path::PathBuf,
    tmp: std::path::PathBuf,
}

impl TwoHostRun {
    fn fresh(base: &std::path::Path, hostname: &'static str) -> Self {
        let dir = base.join(hostname);
        let root = dir.join("root");
        let work = dir.join("work");
        let bindir = dir.join("bin");
        let tmp = dir.join("pt");
        std::fs::create_dir_all(root.join("var/db/pkg")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&bindir).unwrap();
        std::fs::create_dir_all(&tmp).unwrap();
        Self {
            hostname,
            root,
            work,
            bindir,
            tmp,
        }
    }
}

/// Spawn one `mrg` subprocess run for `host`, sharing `clientetc` and its
/// configured `PKGDIR` with the other host. The barrier starts both
/// processes together.
fn run_host(
    bin: &std::path::Path,
    clientetc: &std::path::Path,
    host: &TwoHostRun,
    gate: &std::sync::Barrier,
) -> std::process::Output {
    let etc = format!("server:{}", clientetc.display());
    gate.wait();
    std::process::Command::new(bin)
        .args([
            "mrg",
            "--getbinpkgonly",
            "--remote-hostname",
            host.hostname,
            "--remote-transport",
            "local",
            "--remote-root",
            host.root.to_str().unwrap(),
            "--remote-workdir",
            host.work.to_str().unwrap(),
            "--remote-etc-portage",
            etc.as_str(),
            "--remote-portuale-dir",
            host.bindir.to_str().unwrap(),
            "--remote-portuale-binary",
            bin.to_str().unwrap(),
            "dev-libs/binpkgrmpkg",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .env("PORTAGE_CONFIGROOT", clientetc)
        .env("ROOT", &host.root)
        .env("DISTDIR", s8_fixtures().join("distfiles"))
        .env("PORTAGE_TMPDIR", &host.tmp)
        .env("FEATURES", "sandbox")
        .output()
        .expect("portuale mrg spawns")
}

/// Every `*.partial` file under `dir`, recursively.
fn partials_under(dir: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            partials_under(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "partial") {
            found.push(path);
        }
    }
}

/// Two `mrg` runs on the local transport, launched together for two
/// different `--remote-hostname` values, share one `PKGDIR` and one
/// binary package: both merge it into their own root, each host gets its
/// own one-line server ledger, and the shared download dir keeps no
/// `.partial`.
// Portage: _emerge/BinpkgFetcher.py:48 (`pkg_allocated_path + ".partial"`), dbapi/bintree.py:1477 (`<EROOT>/var/cache/edb/binhost/<host>/<path>/Packages`); the oracle is the files the runs leave.
#[test]
fn two_remote_runs_for_two_hosts_share_one_pkgdir() {
    let fixtures = s8_fixtures();
    let tbz2 = fixtures.join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2");
    assert!(tbz2.is_file(), "fixture binpkg missing: {}", tbz2.display());
    let base = TempDir::new("portuale-remote-two-hosts");

    // The binhost the two runs resolve from, and the shared PKGDIR they
    // download into (also the default server ledger base).
    let binhost = base.join("binhost");
    std::fs::create_dir_all(binhost.join("dev-libs")).unwrap();
    let served = binhost.join("dev-libs/binpkgrmpkg-1.0.tbz2");
    std::fs::copy(&tbz2, &served).unwrap();
    let size = std::fs::metadata(&served).unwrap().len();
    let digest = {
        use md5::Digest as _;
        portage_util::hex_lower(&md5::Md5::digest(std::fs::read(&served).unwrap()))
    };
    std::fs::write(
        binhost.join("Packages"),
        format!(
            "TIMESTAMP: 0\nVERSION: 0\nPACKAGES: 1\n\nBUILD_ID: 1\nCPV: dev-libs/binpkgrmpkg-1.0\nDEFINED_PHASES: -\nEAPI: 8\nKEYWORDS: amd64\nMD5: {digest}\nPATH: dev-libs/binpkgrmpkg-1.0.tbz2\nREPO: testrepo\nSIZE: {size}\nSLOT: 0\nUSE:\n"
        ),
    )
    .unwrap();
    let pkgdir = base.join("pkgdir");

    // One config root for both hosts: the fixture client config with the
    // shared binhost and the shared `PKGDIR`.
    let clientetc = base.join("clientetc");
    copy_tree(
        &fixtures.join("etc/portage"),
        &clientetc.join("etc/portage"),
    );
    let profile_link = clientetc.join("etc/portage/make.profile");
    std::fs::remove_file(&profile_link).unwrap();
    std::os::unix::fs::symlink(fixtures.join("repo/profiles/default"), &profile_link).unwrap();
    for entry in std::fs::read_dir(clientetc.join("etc/portage/repos.conf")).unwrap() {
        let entry = entry.unwrap();
        if !entry.file_type().unwrap().is_file() {
            continue;
        }
        let text = std::fs::read_to_string(entry.path()).unwrap();
        let mut lines = Vec::new();
        for line in text.lines() {
            let mut line = line.to_string();
            if line.trim_start().starts_with("location") && line.contains('=') {
                let value = line
                    .split('=')
                    .nth(1)
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if !value.is_empty() && !value.starts_with('/') {
                    line = line.replace(
                        value.as_str(),
                        fixtures.join(&value).display().to_string().as_str(),
                    );
                }
            }
            lines.push(line);
        }
        lines.push(String::new());
        std::fs::write(entry.path(), lines.join("\n")).unwrap();
    }
    std::fs::write(
        clientetc.join("etc/portage/binrepos.conf"),
        format!(
            // Unsigned test binhost: opt out of the verifying default, so
            // the `.tbz2` entry is served; downloads land in the shared dir.
            "[twohosts]\nsync-uri = file://{}\nlocation = {}\npriority = 1\nverify-signature = false\n",
            binhost.display(),
            pkgdir.display()
        ),
    )
    .unwrap();
    let make_conf = clientetc.join("etc/portage/make.conf");
    let mut make_conf_text = std::fs::read_to_string(&make_conf).unwrap();
    make_conf_text.push_str(&format!(
        "\n# Both runs download into this shared PKGDIR.\nPKGDIR=\"{}\"\n",
        pkgdir.display()
    ));
    std::fs::write(&make_conf, make_conf_text).unwrap();

    let hosts = [
        TwoHostRun::fresh(&base, "alpha"),
        TwoHostRun::fresh(&base, "beta"),
    ];
    let bin = s8_portuale_bin();
    let gate = std::sync::Barrier::new(hosts.len());
    let outputs: Vec<std::process::Output> = std::thread::scope(|scope| {
        let handles: Vec<_> = hosts
            .iter()
            .map(|host| scope.spawn(|| run_host(&bin, &clientetc, host, &gate)))
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("run thread panicked"))
            .collect()
    });

    for (host, output) in hosts.iter().zip(&outputs) {
        let stdout = s8_stdout(output);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{} exited non-zero:\nstdout:\n{stdout}\nstderr:\n{}",
            host.hostname,
            String::from_utf8_lossy(&output.stderr)
        );
        let vdb = host.root.join("var/db/pkg/dev-libs/binpkgrmpkg-1.0");
        assert!(
            vdb.is_dir(),
            "{} did not merge the package (no {}):\n{stdout}",
            host.hostname,
            vdb.display()
        );
        let ledger = pkgdir.join("remote-ledger").join(host.hostname);
        let text = std::fs::read_to_string(&ledger)
            .unwrap_or_else(|e| panic!("{} ledger {}: {e}", host.hostname, ledger.display()));
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(
            lines.len(),
            1,
            "{} ledger must hold one line, got {lines:?}",
            host.hostname
        );
        assert!(
            lines[0].contains("dev-libs/binpkgrmpkg-1.0"),
            "{} ledger line: {}",
            host.hostname,
            lines[0]
        );
    }

    // The download finished and was renamed into place.
    assert!(
        pkgdir.join("dev-libs/binpkgrmpkg-1.0.tbz2").is_file(),
        "the shared PKGDIR holds no verified binpkg: {}",
        pkgdir.display()
    );
    let mut partials = Vec::new();
    partials_under(&pkgdir, &mut partials);
    assert!(
        partials.is_empty(),
        "leftover .partial file(s) in the shared PKGDIR: {partials:?}"
    );
}

/// A second download of one destination reuses the already-verified final
/// file instead of re-fetching it: once the binhost no longer serves the
/// file, the download still succeeds from the verified destination under
/// the lock. The lock file is unlinked on release, so nothing is left
/// behind beside the index `PATH`.
// Portage: _emerge/Binpkg.py (`_verifier_exit` renames once verified), BinpkgFetcher.py:77-79 (distlocks serialize the shared path)
#[test]
fn a_second_download_reuses_the_verified_final_instead_of_refetching() {
    let base = TempDir::new("portuale-remote-two-hosts-reuse");
    let served = base.join("binhost");
    std::fs::create_dir_all(served.join("dev-libs")).unwrap();
    let body = b"payload";
    let source = served.join("dev-libs/pkg-1.0.tbz2");
    std::fs::write(&source, body).unwrap();
    let digest = {
        use md5::Digest as _;
        portage_util::hex_lower(&md5::Md5::digest(body))
    };
    let record: std::collections::HashMap<String, String> = [
        ("SIZE", body.len().to_string()),
        ("MD5", digest),
        ("PATH", "dev-libs/pkg-1.0.tbz2".to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect();
    let dest_dir = base.join("pkgdir");
    let sync_uri = format!("file://{}", served.display());
    let config = portage_profile::Config::default();
    let download = || {
        crate::emerge_getbinpkg::download_and_verify(
            crate::emerge_getbinpkg::DownloadAndVerifyArgs {
                sync_uri: &sync_uri,
                record: &record,
                category: "dev-libs",
                package: "pkg",
                version: "1.0",
                pkgdir: &dest_dir,
                config: &config,
            },
        )
    };
    let first = download().expect("the first download succeeds");
    assert_eq!(first, dest_dir.join("dev-libs/pkg-1.0.tbz2"));
    // The binhost loses the file, so only a reused, already-verified
    // destination can satisfy the second call.
    std::fs::remove_file(&source).unwrap();
    let second = download().expect("the second download reuses the verified final");
    assert_eq!(second, first);
    assert_eq!(std::fs::read(&second).unwrap(), body);
    assert!(!dest_dir.join("dev-libs/pkg-1.0.tbz2.partial").exists());
    assert!(
        !dest_dir
            .join("dev-libs/.pkg-1.0.tbz2.portage_lockfile")
            .exists(),
        "the lock file is unlinked on release"
    );
}
