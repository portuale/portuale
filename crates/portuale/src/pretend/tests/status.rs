//! `emerge --status`: the observability viewer wired to the `portageq jobs`
//! reader. Grounding: `LLM/evidence/02.930/S0-host-emerge-status.md` (host
//! Portage 3.0.83 `emerge --status` idle capture: empty stdout, the 126-byte
//! hint line on stderr (newline included), exit 1) and the oracle source it cites
//! (`lib/_emerge/main.py:1294-1314`, the `missing_feature_hint` branch;
//! `lib/_emerge/_observability.py:399-417`, the hint rule).

use super::*;
use std::process::Command;

/// Env for a spawned `emerge --status`: the fixture resolve env, the repo
/// pin (so the host's repos.conf cannot leak in, as in `news_resolve_env`),
/// and `EPREFIX` pointing at the scratch status dir.
fn status_env(
    eprefix: &std::path::Path,
    root: &std::path::Path,
    portage_tmpdir: &std::path::Path,
) -> Vec<(String, String)> {
    let mut env = fixture_resolve_env(root, portage_tmpdir);
    env.push((
        "PORTAGE_REPOSITORIES".to_string(),
        fixture_repos_conf_text(),
    ));
    env.push(("EPREFIX".to_string(), eprefix.display().to_string()));
    env
}

/// A scratch tree with `ROOT` and an empty `EPREFIX` (no `run/portage` at
/// all: nothing to observe). Returns the base plus the status env.
fn idle_tree(tag: &str) -> (TempDir, Vec<(String, String)>) {
    let base = TempDir::new(&format!("status_{tag}"));
    let root = base.join("root");
    std::fs::create_dir_all(&root).unwrap();
    let pt = base.join("pt");
    std::fs::create_dir_all(&pt).unwrap();
    let eprefix = base.join("eprefix");
    std::fs::create_dir_all(&eprefix).unwrap();
    let env = status_env(&eprefix, &root, &pt);
    (base, env)
}

fn spawn_status(env: &[(String, String)], extra: &[&str]) -> (i32, String, String) {
    let portuale_bin = built_portuale_bin();
    let out = Command::new(&portuale_bin)
        .args(["emerge", "--status"])
        .args(extra)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .envs(env.to_vec())
        .output()
        .expect("portuale emerge spawns");
    (
        out.status.code().unwrap(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// Idle, FEATURES without `observability`: empty stdout, the hint
/// byte-for-byte on stderr, exit 1 -- the S0 capture, not exit-0-always.
/// `--json` changes nothing on the hint path: stdout stays empty.
#[test]
fn status_shows_no_processes_when_idle() {
    let (base, env) = idle_tree("idle");
    let (rc, out, err) = spawn_status(&env, &[]);
    assert_eq!(rc, 1, "stdout: {out}\nstderr: {err}");
    assert_eq!(out, "", "idle --status prints nothing to stdout");
    assert_eq!(
        err,
        "Nothing to report. Note that emerge only publishes status when it is started with FEATURES=\"observability\"; see make.conf(5).\n",
        "the S0 hint, byte-for-byte"
    );
    let (rc, out, err) = spawn_status(&env, &["--json"]);
    assert_eq!((rc, out.as_str()), (1, ""), "stderr: {err}");
    assert!(err.starts_with("Nothing to report."), "stderr: {err}");
    let _ = std::fs::remove_dir_all(&base);
}

/// A live snapshot (a status file whose `emerge_pid` is this process, so it
/// passes the liveness check) prints the reader's table and exits 0, with
/// no hint on stderr.
#[test]
fn status_lists_a_live_snapshot() {
    let (base, env) = idle_tree("live");
    let pid = std::process::id();
    let dir = base.join("eprefix/run/portage");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("emerge-{pid}.json")),
        format!(
            "{{\"type\": \"snapshot\", \"schema\": 1, \"emerge_pid\": {pid}, \"timestamp\": 1.5, \
              \"jobs\": {{\"running\": 1, \"max\": 2, \"completed\": 3, \"total\": 5, \"failed\": 0}}, \
              \"tasks\": [{{\"cpv\": \"dev-libs/status-live-1.0\", \"kind\": \"build\", \"phase\": \"compile\", \"elapsed\": 12.7}}]}}"
        ),
    )
    .unwrap();
    let (rc, out, err) = spawn_status(&env, &[]);
    assert_eq!((rc, err.as_str()), (0, ""), "stdout: {out}");
    assert_eq!(
        out,
        format!(
            "emerge[{pid}]: 1 running, 3/5 done, 0 failed\n  {:<45} {:<10} {:>7}\n",
            "dev-libs/status-live-1.0", "compile", "12s"
        )
    );
    let _ = std::fs::remove_dir_all(&base);
}

/// Combined with another action, `--status` is ignored: the other action
/// runs (here `--version`, which prints the `Portage ...` line and exits 0)
/// with no hint on stderr.
#[test]
fn status_is_ignored_when_another_action_is_given() {
    let (base, env) = idle_tree("combo");
    let portuale_bin = built_portuale_bin();
    let out = Command::new(&portuale_bin)
        .args(["emerge", "--status", "--version"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .envs(env)
        .output()
        .expect("portuale emerge spawns");
    let rc = out.status.code().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!((rc, stderr.as_ref()), (0, ""), "stdout: {stdout}");
    assert!(
        stdout.starts_with("Portage "),
        "--version must win over --status: {stdout}"
    );
    let _ = std::fs::remove_dir_all(&base);
}
