use super::*;
use std::os::fd::RawFd;

/// A pipe pair, or a panic; the caller closes both ends.
fn event_pipe() -> (RawFd, RawFd) {
    let mut fds = [0 as RawFd; 2];
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    (fds[0], fds[1])
}

fn close_fd(fd: RawFd) {
    assert_eq!(unsafe { libc::close(fd) }, 0);
}

/// Read `read_fd` to EOF (the child closed its copy on exit).
fn drain_fd(read_fd: RawFd) -> String {
    let mut out = Vec::new();
    let mut buf = vec![0u8; 65536];
    loop {
        let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n == 0 {
            break;
        }
        if n < 0 {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            panic!("reading the event pipe: {error}");
        }
        out.extend_from_slice(&buf[..n as usize]);
    }
    String::from_utf8(out).expect("event lines are UTF-8")
}

/// Run the built `portuale mrg` with `PORTUALE_EVENT_FD` on a fresh pipe.
/// Returns the process output and the raw event stream.
fn run_with_event_fd(args: &[&str], envs: &[(&str, &str)]) -> (std::process::Output, String) {
    let bin = s8_portuale_bin();
    assert!(bin.is_file(), "run cargo build --release -p portuale first");
    let (read_fd, write_fd) = event_pipe();
    let mut cmd = std::process::Command::new(&bin);
    cmd.args(args);
    for (key, value) in envs {
        cmd.env(key, value);
    }
    cmd.env("PORTUALE_EVENT_FD", write_fd.to_string());
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let output = cmd.spawn().and_then(|child| child.wait_with_output());
    close_fd(write_fd);
    let output = output.expect("portuale mrg spawns");
    let events = drain_fd(read_fd);
    close_fd(read_fd);
    (output, events)
}

/// Run the built `portuale mrg` with no event fd in its environment.
fn run_without_event_fd(args: &[&str], envs: &[(&str, &str)]) -> std::process::Output {
    let bin = s8_portuale_bin();
    assert!(bin.is_file(), "run cargo build --release -p portuale first");
    let mut cmd = std::process::Command::new(&bin);
    cmd.args(args);
    for (key, value) in envs {
        cmd.env(key, value);
    }
    cmd.env_remove("PORTUALE_EVENT_FD");
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .expect("portuale mrg spawns")
}

/// Every non-empty event line parsed as JSON.
fn parse_event_lines(text: &str) -> Vec<serde_json::Value> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line).unwrap_or_else(|error| {
                panic!("every event line is one JSON object: {error}: {line:?}")
            })
        })
        .collect()
}

/// The parsed lines with `"ev"` equal to `ev`.
fn with_ev<'a>(lines: &'a [serde_json::Value], ev: &str) -> Vec<&'a serde_json::Value> {
    lines
        .iter()
        .filter(|value| value.get("ev").and_then(|name| name.as_str()) == Some(ev))
        .collect()
}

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

/// One resolve run's scratch dirs: its own root, workdir, bin dir and
/// `PORTAGE_TMPDIR`, sharing the tree's clientetc, binhost and PKGDIR.
struct ResolveHost {
    root: std::path::PathBuf,
    work: std::path::PathBuf,
    bindir: std::path::PathBuf,
    tmp: std::path::PathBuf,
}

/// The fixture binhost, the shared PKGDIR and the client config the
/// resolve runs install the `dev-libs/binpkgrmpkg` atom from.
struct ResolveTree {
    base: TempDir,
    clientetc: std::path::PathBuf,
}

impl ResolveTree {
    fn fresh(tag: &str) -> Self {
        let fixtures = s8_fixtures();
        let base = TempDir::new(&format!("portuale-remote-events-{tag}"));
        let tbz2 = fixtures.join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2");
        assert!(tbz2.is_file(), "fixture binpkg missing: {}", tbz2.display());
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
                "[events]\nsync-uri = file://{}\nlocation = {}\npriority = 1\nverify-signature = false\n",
                binhost.display(),
                pkgdir.display()
            ),
        )
        .unwrap();
        let make_conf = clientetc.join("etc/portage/make.conf");
        let mut make_conf_text = std::fs::read_to_string(&make_conf).unwrap();
        make_conf_text.push_str(&format!("\nPKGDIR=\"{}\"\n", pkgdir.display()));
        std::fs::write(&make_conf, make_conf_text).unwrap();
        Self { base, clientetc }
    }

    fn host(&self, hostname: &str) -> ResolveHost {
        let dir = self.base.join(hostname);
        let root = dir.join("root");
        let work = dir.join("work");
        let bindir = dir.join("bin");
        let tmp = dir.join("pt");
        std::fs::create_dir_all(root.join("var/db/pkg")).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&bindir).unwrap();
        std::fs::create_dir_all(&tmp).unwrap();
        ResolveHost {
            root,
            work,
            bindir,
            tmp,
        }
    }

    /// Install `atom` for `hostname` over the local transport with the
    /// event fd on a pipe. `extra` appends argv (e.g. ledger options).
    fn run(
        &self,
        hostname: &str,
        host: &ResolveHost,
        atom: &str,
        extra: &[&str],
    ) -> (std::process::Output, String) {
        let bin = s8_portuale_bin();
        let etc = format!("server:{}", self.clientetc.display());
        let mut args = vec![
            "mrg",
            "--getbinpkgonly",
            "--remote-hostname",
            hostname,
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
            atom,
        ];
        args.extend(extra.iter().copied());
        run_with_event_fd(
            &args,
            &[
                ("PORTAGE_CONFIGROOT", self.clientetc.to_str().unwrap()),
                ("ROOT", host.root.to_str().unwrap()),
                ("DISTDIR", s8_fixtures().join("distfiles").to_str().unwrap()),
                ("PORTAGE_TMPDIR", host.tmp.to_str().unwrap()),
                ("FEATURES", "sandbox"),
            ],
        )
    }
}

/// Preflight-only local run with the event fd on a pipe. `extra` appends
/// argv; `envs` adds environment (e.g. a `PATH` with a fake `date`).
fn preflight_run_with_event_fd(
    root: &std::path::Path,
    work: &std::path::Path,
    extra: &[&str],
    envs: &[(&str, &str)],
) -> (std::process::Output, String) {
    let mut args = vec![
        "mrg",
        "--remote-hostname",
        "localtest",
        "--remote-transport",
        "local",
        "--remote-root",
        root.to_str().unwrap(),
        "--remote-workdir",
        work.to_str().unwrap(),
    ];
    args.extend(extra.iter().copied());
    run_with_event_fd(&args, envs)
}

/// Single-binpkg local run with the event fd on a pipe. `extra` appends argv.
fn single_run_with_event_fd(tree: &S8Tree, extra: &[&str]) -> (std::process::Output, String) {
    let binpkg = s8_fixtures().join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2");
    assert!(
        binpkg.is_file(),
        "fixture binpkg missing: {}",
        binpkg.display()
    );
    let shipped = s8_portuale_bin();
    let etc = format!("server:{}", tree.clientetc.display());
    let mut args = vec![
        "mrg",
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--remote-transport",
        "local",
        "--remote-root",
        tree.root.to_str().unwrap(),
        "--remote-workdir",
        tree.work.to_str().unwrap(),
        "--remote-etc-portage",
        etc.as_str(),
        "--remote-portuale-dir",
        tree.bindir.to_str().unwrap(),
        "--remote-portuale-binary",
        shipped.to_str().unwrap(),
        "--remote-binpkg",
        binpkg.to_str().unwrap(),
    ];
    args.extend(extra.iter().copied());
    run_with_event_fd(
        &args,
        &[
            ("PORTAGE_CONFIGROOT", tree.clientetc.to_str().unwrap()),
            ("ROOT", tree.root.to_str().unwrap()),
            ("DISTDIR", s8_fixtures().join("distfiles").to_str().unwrap()),
            ("PORTAGE_TMPDIR", tree.tmp.join("pt").to_str().unwrap()),
            ("FEATURES", "sandbox"),
        ],
    )
}

/// A passing preflight emits one `remote_preflight` line per check.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn remote_preflight_events_cover_each_check() {
    let tree = S8Tree::fresh("events-preflight");
    let (output, events) = preflight_run_with_event_fd(&tree.root, &tree.work, &[], &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "passing preflight exits 0:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains(">>> Remote preflight localtest: ok"),
        "the text report still prints:\n{stdout}"
    );
    let lines = parse_event_lines(&events);
    let preflight = with_ev(&lines, "remote_preflight");
    assert!(
        preflight.len() >= 6,
        "one event per check, got {}: {events:?}",
        preflight.len()
    );
    for line in &preflight {
        assert!(
            line.get("name").and_then(|name| name.as_str()).is_some(),
            "name: {line}"
        );
        assert!(
            line.get("ok").and_then(|ok| ok.as_bool()).is_some(),
            "ok: {line}"
        );
        assert!(
            line.get("detail")
                .and_then(|detail| detail.as_str())
                .is_some(),
            "detail: {line}"
        );
    }
    assert!(
        preflight
            .iter()
            .any(
                |line| line.get("name").and_then(|name| name.as_str()) == Some("clock-skew")
                    && line.get("ok").and_then(|ok| ok.as_bool()) == Some(true)
            ),
        "the clock-skew check reports ok: {preflight:?}"
    );
}

/// A merged unit emits one `remote_unit` line with its outcome.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn remote_unit_merged_line_shape_and_outcome_vocabulary() {
    let tree = ResolveTree::fresh("unit");
    let host = tree.host("localtest");
    let (output, events) = tree.run("localtest", &host, "dev-libs/binpkgrmpkg", &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the resolve run merges:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains(">>> Remote merged dev-libs/binpkgrmpkg-1.0"),
        "the text trailer still prints:\n{stdout}"
    );
    let lines = parse_event_lines(&events);
    let units = with_ev(&lines, "remote_unit");
    assert!(!units.is_empty(), "one event per unit: {events:?}");
    for line in &units {
        assert!(
            line.get("cpv").and_then(|cpv| cpv.as_str()).is_some(),
            "cpv: {line}"
        );
        assert!(
            line.get("stage")
                .and_then(|stage| stage.as_str())
                .is_some_and(|stage| !stage.is_empty()),
            "stage: {line}"
        );
        let outcome = line
            .get("outcome")
            .and_then(|outcome| outcome.as_str())
            .unwrap_or_else(|| panic!("outcome: {line}"));
        assert!(
            outcome == "merged" || outcome == "failed" || outcome.starts_with("skipped:"),
            "outcome is merged, failed or skipped:<reason>: {line}"
        );
    }
    assert!(
        units
            .iter()
            .any(|line| line.get("cpv").and_then(|cpv| cpv.as_str())
                == Some("dev-libs/binpkgrmpkg-1.0")
                && line.get("outcome").and_then(|outcome| outcome.as_str()) == Some("merged")),
        "the merged unit reports merged: {units:?}"
    );
}

/// The resolve run ends with one `remote_summary` line counting the run.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn remote_summary_counts_the_resolve_run() {
    let tree = ResolveTree::fresh("summary");
    let host = tree.host("localtest");
    let (output, events) = tree.run("localtest", &host, "dev-libs/binpkgrmpkg", &[]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the resolve run merges:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains(">>> Remote summary: 1 merged, 0 failed, 0 skipped"),
        "the text summary still prints:\n{stdout}"
    );
    let lines = parse_event_lines(&events);
    let summaries = with_ev(&lines, "remote_summary");
    assert_eq!(summaries.len(), 1, "one summary per run: {events:?}");
    let summary = summaries[0];
    assert_eq!(
        summary.get("merged").and_then(|merged| merged.as_u64()),
        Some(1),
        "merged: {summary}"
    );
    assert_eq!(
        summary.get("failed").and_then(|failed| failed.as_u64()),
        Some(0),
        "failed: {summary}"
    );
    assert_eq!(
        summary.get("skipped").and_then(|skipped| skipped.as_u64()),
        Some(0),
        "skipped: {summary}"
    );
}

/// An unreachable client emits `remote_error` with reason `unreachable`.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn remote_error_unreachable_for_a_refused_port() {
    let tmp = TempDir::new("portuale-remote-events-unreachable");
    let root = tmp.join("root");
    let work = tmp.join("work");
    std::fs::create_dir_all(root.join("var/db/pkg")).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let home = tmp.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let (output, events) = run_with_event_fd(
        &[
            "mrg",
            "--remote-hostname",
            "127.0.0.1",
            "--remote-transport",
            "ssh",
            "--remote-port",
            "1",
            "--remote-timeout",
            "2",
            "--remote-root",
            root.to_str().unwrap(),
            "--remote-workdir",
            work.to_str().unwrap(),
        ],
        &[("HOME", home.to_str().unwrap())],
    );
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(255),
        "an unreachable client exits 255:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        format!("{stdout}\n{stderr}").contains("unreachable"),
        "the text report names the cause:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let lines = parse_event_lines(&events);
    let errors = with_ev(&lines, "remote_error");
    assert!(
        errors.iter().any(
            |line| line.get("reason").and_then(|reason| reason.as_str()) == Some("unreachable")
        ),
        "one remote_error with reason unreachable: {events:?}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A skewed client clock emits `remote_error` with reason `clock_skew`.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn remote_error_clock_skew_for_a_lying_client_clock() {
    let tree = S8Tree::fresh("events-clock-skew");
    let fakedir = tree.tmp.join("fakebin");
    std::fs::create_dir_all(&fakedir).unwrap();
    std::fs::write(fakedir.join("date"), "#!/bin/sh\necho 1\n").unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(fakedir.join("date"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        fakedir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // The leak keeps the joined `PATH` alive for the child's env.
    let path: &'static str = Box::leak(path.into_boxed_str());
    let (output, events) =
        preflight_run_with_event_fd(&tree.root, &tree.work, &[], &[("PATH", path)]);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(1),
        "a skewed clock fails the gate:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        format!("{stdout}\n{stderr}").contains("client/server clocks differ"),
        "the text report names the cause:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let lines = parse_event_lines(&events);
    let errors = with_ev(&lines, "remote_error");
    assert!(
        errors
            .iter()
            .any(|line| line.get("reason").and_then(|reason| reason.as_str())
                == Some("clock_skew")),
        "one remote_error with reason clock_skew: {events:?}"
    );
}

/// A diverged ledger emits `remote_error` with reason `ledger_mismatch`.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn remote_error_ledger_mismatch_for_diverged_provenance() {
    let tree = ResolveTree::fresh("ledger-mismatch");
    let host = tree.host("localtest");
    let ledgers = tree.base.join("ledgers");
    std::fs::create_dir_all(&ledgers).unwrap();
    std::fs::write(host.root.join("var/db/remote-repos"), "111 old 0 pkg\n").unwrap();
    std::fs::write(ledgers.join("localtest"), "222 new 1 pkg\n").unwrap();
    let (output, events) = tree.run(
        "localtest",
        &host,
        "dev-libs/binpkgrmpkg",
        &[
            "--remote-require-ledger-match",
            "--remote-ledger-dir",
            ledgers.to_str().unwrap(),
        ],
    );
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(1),
        "a diverged ledger aborts before anything ships:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        format!("{stdout}\n{stderr}").contains("--remote-require-ledger-match"),
        "the text report names the cause:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let lines = parse_event_lines(&events);
    let errors = with_ev(&lines, "remote_error");
    assert!(
        errors
            .iter()
            .any(|line| line.get("reason").and_then(|reason| reason.as_str())
                == Some("ledger_mismatch")),
        "one remote_error with reason ledger_mismatch: {events:?}"
    );
}

/// A missing client binary dir emits `remote_error` with reason
/// `no_writable_binary_dir`.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn remote_error_no_writable_binary_dir_for_a_missing_dir() {
    let tree = S8Tree::fresh("events-no-bindir");
    let missing = tree.tmp.join("no-such-bindir");
    assert!(!missing.exists());
    let binpkg = s8_fixtures().join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2");
    let shipped = s8_portuale_bin();
    let etc = format!("server:{}", tree.clientetc.display());
    let (output, events) = run_with_event_fd(
        &[
            "mrg",
            "--getbinpkgonly",
            "--remote-hostname",
            "localtest",
            "--remote-transport",
            "local",
            "--remote-root",
            tree.root.to_str().unwrap(),
            "--remote-workdir",
            tree.work.to_str().unwrap(),
            "--remote-etc-portage",
            etc.as_str(),
            "--remote-portuale-dir",
            missing.to_str().unwrap(),
            "--remote-portuale-binary",
            shipped.to_str().unwrap(),
            "--remote-binpkg",
            binpkg.to_str().unwrap(),
        ],
        &[
            ("PORTAGE_CONFIGROOT", tree.clientetc.to_str().unwrap()),
            ("ROOT", tree.root.to_str().unwrap()),
            ("FEATURES", "sandbox"),
        ],
    );
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(1),
        "a missing binary dir fails the gates:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        format!("{stdout}\n{stderr}").contains("--remote-portuale-dir"),
        "the text report names the cause:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let lines = parse_event_lines(&events);
    let errors = with_ev(&lines, "remote_error");
    assert!(
        errors
            .iter()
            .any(|line| line.get("reason").and_then(|reason| reason.as_str())
                == Some("no_writable_binary_dir")),
        "one remote_error with reason no_writable_binary_dir: {events:?}"
    );
}

/// A foreign-architecture binary emits `remote_error` with reason
/// `arch_mismatch`.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn remote_error_arch_mismatch_for_a_foreign_binary() {
    let tree = S8Tree::fresh("events-arch-mismatch");
    // A minimal ELF header with `e_machine` 183 (AArch64) on this x86-64
    // host: a definite mismatch the gates report.
    let mut header = vec![0u8; 64];
    header[0..4].copy_from_slice(b"\x7fELF");
    header[4] = 2;
    header[5] = 1;
    header[18] = 183;
    header[19] = 0;
    let foreign = tree.tmp.join("foreign-portuale");
    std::fs::write(&foreign, &header).unwrap();
    let binpkg = s8_fixtures().join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2");
    let etc = format!("server:{}", tree.clientetc.display());
    let (output, events) = run_with_event_fd(
        &[
            "mrg",
            "--getbinpkgonly",
            "--remote-hostname",
            "localtest",
            "--remote-transport",
            "local",
            "--remote-root",
            tree.root.to_str().unwrap(),
            "--remote-workdir",
            tree.work.to_str().unwrap(),
            "--remote-etc-portage",
            etc.as_str(),
            "--remote-portuale-dir",
            tree.bindir.to_str().unwrap(),
            "--remote-portuale-binary",
            foreign.to_str().unwrap(),
            "--remote-binpkg",
            binpkg.to_str().unwrap(),
        ],
        &[
            ("PORTAGE_CONFIGROOT", tree.clientetc.to_str().unwrap()),
            ("ROOT", tree.root.to_str().unwrap()),
            ("FEATURES", "sandbox"),
        ],
    );
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(1),
        "a foreign binary fails the gates:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        format!("{stdout}\n{stderr}").contains("client architecture is"),
        "the text report names the cause:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let lines = parse_event_lines(&events);
    let errors = with_ev(&lines, "remote_error");
    assert!(
        errors
            .iter()
            .any(|line| line.get("reason").and_then(|reason| reason.as_str())
                == Some("arch_mismatch")),
        "one remote_error with reason arch_mismatch: {events:?}"
    );
}

/// A changed host key emits `remote_error` with reason `host_key_changed`.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn remote_error_host_key_changed_for_a_changed_host_key() {
    let tmp = TempDir::new("portuale-remote-events-hostkey");
    let root = tmp.join("root");
    let work = tmp.join("work");
    std::fs::create_dir_all(root.join("var/db/pkg")).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    let home = tmp.join("home");
    std::fs::create_dir_all(&home).unwrap();
    // A stand-in `ssh` that fails exactly like a host key change: the two
    // sentences the classifier parses, exit 255.
    let fakedir = tmp.join("fakebin");
    std::fs::create_dir_all(&fakedir).unwrap();
    std::fs::write(
        fakedir.join("ssh"),
        "#!/bin/sh\necho 'WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!' >&2\necho 'Host key verification failed.' >&2\nexit 255\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(fakedir.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        fakedir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // The leak keeps the joined `PATH` alive for the child's env.
    let path: &'static str = Box::leak(path.into_boxed_str());
    let (output, events) = run_with_event_fd(
        &[
            "mrg",
            "--remote-hostname",
            "keychange.invalid",
            "--remote-transport",
            "ssh",
            "--remote-port",
            "22",
            "--remote-timeout",
            "2",
            "--remote-root",
            root.to_str().unwrap(),
            "--remote-workdir",
            work.to_str().unwrap(),
        ],
        &[("HOME", home.to_str().unwrap()), ("PATH", path)],
    );
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        format!("{stdout}\n{stderr}").contains("REMOTE HOST IDENTIFICATION HAS CHANGED"),
        "the text report keeps the ssh sentences:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    let lines = parse_event_lines(&events);
    let errors = with_ev(&lines, "remote_error");
    assert!(
        errors
            .iter()
            .any(|line| line.get("reason").and_then(|reason| reason.as_str())
                == Some("host_key_changed")),
        "one remote_error with reason host_key_changed: {events:?}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}

/// The text output is byte-identical with and without the event fd.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn text_output_is_byte_identical_with_and_without_the_event_fd() {
    let with_tree = S8Tree::fresh("events-identical-with");
    let (with_output, events) = single_run_with_event_fd(&with_tree, &[]);
    assert_eq!(
        with_output.status.code(),
        Some(0),
        "the run with the event fd merges:\n{}",
        String::from_utf8_lossy(&with_output.stderr)
    );
    let without_tree = S8Tree::fresh("events-identical-without");
    let binpkg = s8_fixtures().join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2");
    let shipped = s8_portuale_bin();
    let etc = format!("server:{}", without_tree.clientetc.display());
    let without_output = run_without_event_fd(
        &[
            "mrg",
            "--getbinpkgonly",
            "--remote-hostname",
            "localtest",
            "--remote-transport",
            "local",
            "--remote-root",
            without_tree.root.to_str().unwrap(),
            "--remote-workdir",
            without_tree.work.to_str().unwrap(),
            "--remote-etc-portage",
            etc.as_str(),
            "--remote-portuale-dir",
            without_tree.bindir.to_str().unwrap(),
            "--remote-portuale-binary",
            shipped.to_str().unwrap(),
            "--remote-binpkg",
            binpkg.to_str().unwrap(),
        ],
        &[
            (
                "PORTAGE_CONFIGROOT",
                without_tree.clientetc.to_str().unwrap(),
            ),
            ("ROOT", without_tree.root.to_str().unwrap()),
            ("FEATURES", "sandbox"),
        ],
    );
    assert_eq!(
        without_output.status.code(),
        Some(0),
        "the run without the event fd merges:\n{}",
        String::from_utf8_lossy(&without_output.stderr)
    );
    assert_eq!(
        with_output.stdout, without_output.stdout,
        "stdout is byte-identical with and without the event fd"
    );
    assert_eq!(
        with_output.stderr, without_output.stderr,
        "stderr is byte-identical with and without the event fd"
    );
    let lines = parse_event_lines(&events);
    assert!(
        !with_ev(&lines, "remote_preflight").is_empty(),
        "the event run still emits beside the text: {events:?}"
    );
}

/// With no event fd nothing is written and nothing panics.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn no_event_fd_writes_nothing_and_panics_nothing() {
    let tree = S8Tree::fresh("events-no-fd");
    let binpkg = s8_fixtures().join("pkgdir/dev-libs/binpkgrmpkg-1.0.tbz2");
    let shipped = s8_portuale_bin();
    let etc = format!("server:{}", tree.clientetc.display());
    let args = [
        "mrg",
        "--getbinpkgonly",
        "--remote-hostname",
        "localtest",
        "--remote-transport",
        "local",
        "--remote-root",
        tree.root.to_str().unwrap(),
        "--remote-workdir",
        tree.work.to_str().unwrap(),
        "--remote-etc-portage",
        etc.as_str(),
        "--remote-portuale-dir",
        tree.bindir.to_str().unwrap(),
        "--remote-portuale-binary",
        shipped.to_str().unwrap(),
        "--remote-binpkg",
        binpkg.to_str().unwrap(),
    ];
    let output = run_without_event_fd(
        &args,
        &[
            ("PORTAGE_CONFIGROOT", tree.clientetc.to_str().unwrap()),
            ("ROOT", tree.root.to_str().unwrap()),
            ("FEATURES", "sandbox"),
        ],
    );
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert_eq!(
        output.status.code(),
        Some(0),
        "the run without the event fd merges:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        !stdout.contains("{\"ev\":") && !stderr.contains("{\"ev\":"),
        "no event line leaks into the text:\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    // The control: the same run with the fd emits beside the text, so the
    // assertion above really observes the sink, not a broken harness.
    let control = S8Tree::fresh("events-no-fd-control");
    let (_, events) = single_run_with_event_fd(&control, &[]);
    let lines = parse_event_lines(&events);
    assert!(
        !with_ev(&lines, "remote_preflight").is_empty(),
        "the control run emits beside the text: {events:?}"
    );
}

/// Read whatever the pipe holds without waiting for EOF: the emission under
/// test fires synchronously before the stage returns, so anything present
/// after the call is the whole signal, and an empty pipe is itself the proof.
fn drain_available(read_fd: RawFd) -> String {
    let mut out = Vec::new();
    let mut buf = vec![0u8; 65536];
    // The sink set `O_NONBLOCK` on its own end only; a pipe's ends are
    // separate descriptions, so make the read end non-blocking too --
    // otherwise the second `read` below would sleep with the writer open.
    let flags = unsafe { libc::fcntl(read_fd, libc::F_GETFL) };
    assert!(flags >= 0, "the event pipe must stay open");
    assert_eq!(
        unsafe { libc::fcntl(read_fd, libc::F_SETFL, flags | libc::O_NONBLOCK) },
        0,
        "the drain must never block"
    );
    let mut polled = libc::pollfd {
        fd: read_fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // One wait: the write already happened (or never will) before this runs.
    let ready = unsafe { libc::poll(&mut polled, 1, 2_000) };
    if ready <= 0 {
        return String::new();
    }
    loop {
        let n = unsafe { libc::read(read_fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n > 0 {
            out.extend_from_slice(&buf[..n as usize]);
            continue;
        }
        if n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        // EOF, or `EAGAIN` once drained: nothing more to prove.
        break;
    }
    String::from_utf8(out).expect("event lines are UTF-8")
}

/// A warn-path pull failure emits no `remote_error`: the regen install folds
/// the pull into a warning and the merge continues, so a succeeding run
/// carries no error event beside its warning.
///
/// Portage has no remote mode; the oracle is the `progress` event shape
/// plus `docs/remote-merge.md`.
#[test]
fn warn_path_pull_failure_emits_no_remote_error() {
    let _guard = crate::progress::EVENT_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (read_fd, write_fd) = event_pipe();
    // SAFETY: the test holds the event lock; `from_env` removes the variable again immediately.
    unsafe { std::env::set_var("PORTUALE_EVENT_FD", write_fd.to_string()) };
    let sink = portage_util::EventSink::from_env().expect("an open pipe end is a usable sink");
    crate::progress::install(Some(sink));
    // The write end stays open for the rest of the process: the installed
    // sink keeps the number, and a reused number could feed a later pipe.
    let tmp = TempDir::new("portuale-remote-events-warn-path");
    let unit = tmp.join("unit");
    std::fs::create_dir_all(&unit).unwrap();
    // A refused port fails `cat` as a transport error, fast and without DNS.
    let mut ctx = ctx_with_args("127.0.0.1", None);
    ctx.port = 1;
    ctx.timeout_secs = 2;
    let err = install_regenerated_env(
        &ctx,
        None,
        unit.to_str().unwrap(),
        "/var/db/pkg/dev-libs/regen-1.0/environment.bz2",
        Some("bzip2"),
    )
    .expect_err("cat over a refused port must fail the pull");
    assert_eq!(err.0, "pull", "the warn path keeps its step tag: {err:?}");
    assert!(
        err.1.contains("unreachable:"),
        "the warning text is unchanged: {}",
        err.1
    );
    assert_eq!(
        crate::events::classify_remote_error(&err.1),
        crate::events::RemoteErrorReason::Unreachable,
        "the message still classifies without a new reason: {}",
        err.1
    );
    let events = drain_available(read_fd);
    close_fd(read_fd);
    let lines = parse_event_lines(&events);
    assert!(
        with_ev(&lines, "remote_error").is_empty(),
        "a succeeding run carries no remote_error beside its warning: {events:?}"
    );
    let _ = std::fs::remove_dir_all(&tmp);
}
