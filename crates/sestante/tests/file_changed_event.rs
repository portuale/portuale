//! The `file_changed` event: sestante applets report the files they rewrote.

mod support;

use std::fs;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::process::Command;

use support::{ebuild, repo, scratch};

/// A repository with `nls` in `use.desc` and one `app-misc/foo` ebuild, and a
/// `make.conf` that does not enable it.
fn world(name: &str) -> PathBuf {
    let root = scratch(name);
    let loc = repo(&root, "gentoo");
    fs::write(
        loc.join("profiles/use.desc"),
        "nls - Native language support\nssl - Secure sockets\n",
    )
    .unwrap();
    fs::create_dir_all(loc.join("app-misc/foo")).unwrap();
    ebuild(
        &loc,
        "app-misc",
        "foo-1",
        &[("KEYWORDS", "amd64"), ("SLOT", "0"), ("IUSE", "nls ssl")],
    );
    fs::create_dir_all(root.join("etc/portage")).unwrap();
    fs::write(root.join("etc/portage/make.conf"), "USE=\"ssl\"\n").unwrap();
    root
}

/// A pipe pair: the read end and the write end.
fn pipe() -> (OwnedFd, OwnedFd) {
    let mut fds = [0 as RawFd; 2];
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
}

/// Runs the built binary on `root` with the write end of an event pipe when
/// `event` is set, then reads the pipe to its end.
fn run_sestante(root: &Path, args: &[&str], event: bool) -> (u8, String, String, String) {
    run_sestante_envs(root, args, event, &[])
}

/// [`run_sestante`] with extra child environment variables.
fn run_sestante_envs(
    root: &Path,
    args: &[&str],
    event: bool,
    envs: &[(&str, String)],
) -> (u8, String, String, String) {
    let (read, write) = pipe();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sestante"));
    cmd.args(args)
        .arg("--root")
        .arg(root)
        .env_remove("PORTUALE_EVENT_FD");
    if event {
        cmd.env("PORTUALE_EVENT_FD", write.as_raw_fd().to_string());
    }
    for (name, value) in envs {
        cmd.env(name, value);
    }
    let output = cmd.output().unwrap();
    drop(write);
    let mut events = String::new();
    fs::File::from(read).read_to_string(&mut events).unwrap();
    (
        output.status.code().unwrap_or(2) as u8,
        String::from_utf8(output.stdout).unwrap(),
        String::from_utf8(output.stderr).unwrap(),
        events,
    )
}

/// The events as parsed JSON objects, and a check that every line is one.
fn event_lines(events: &str) -> Vec<serde_json::Value> {
    events
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is valid JSON"))
        .collect()
}

#[test]
fn euse_enable_reports_the_written_file() {
    let world_args = ["euse", "-E", "-p", "app-misc/foo", "nls"];
    let root = world("file-changed-plain");
    let (plain_rc, plain_out, plain_err, plain_events) = run_sestante(&root, &world_args, false);
    assert_eq!(plain_events, "", "without the variable nothing is written");

    // The same root and the same run, so every printed path matches.
    let root = world("file-changed-plain");
    let (rc, out, err, events) = run_sestante(&root, &world_args, true);
    assert_eq!(rc, 0, "{err}");
    assert_eq!(
        (rc, &out, &err),
        (plain_rc, &plain_out, &plain_err),
        "the event must not change what the applet prints"
    );

    let target = root.join("etc/portage/package.use");
    let values = event_lines(&events);
    assert_eq!(values.len(), 1, "exactly one event: {events:?}");
    assert_eq!(values[0]["ev"], "file_changed");
    assert_eq!(values[0]["path"], target.to_str().unwrap());

    let text = fs::read_to_string(&target).unwrap();
    assert!(
        text.lines()
            .any(|l| l.starts_with("app-misc/foo") && l.contains("nls")),
        "{text}"
    );
}

/// One event per file the run rewrites: a directory prune writes every file
/// that still sets the pruned flag.
#[test]
fn one_event_per_written_file() {
    let root = world("file-changed-two");
    let mc = root.join("etc/portage/make.conf");
    fs::remove_file(&mc).unwrap();
    fs::create_dir_all(&mc).unwrap();
    fs::write(mc.join("00default"), "USE=\"ssl\"\n").unwrap();
    fs::write(mc.join("10local"), "USE=\"ssl\"\n").unwrap();

    let (rc, _, err, events) = run_sestante(&root, &["euse", "-R", "ssl"], true);
    assert_eq!(rc, 0, "{err}");
    let mut paths: Vec<String> = event_lines(&events)
        .iter()
        .map(|value| {
            assert_eq!(value["ev"], "file_changed");
            value["path"].as_str().unwrap().to_string()
        })
        .collect();
    paths.sort();
    let mut expected = vec![
        mc.join("00default").display().to_string(),
        mc.join("10local").display().to_string(),
    ];
    expected.sort();
    assert_eq!(paths, expected, "one event for each written file");
}

/// A config root with one protected file and one pending update beside it.
fn cfg_world(name: &str) -> PathBuf {
    let root = scratch(name);
    fs::create_dir_all(root.join("etc")).unwrap();
    fs::write(root.join("etc/motif"), "old\n").unwrap();
    fs::write(root.join("etc/._cfg0000_motif"), "new\n").unwrap();
    root
}

/// The `CONFIG_PROTECT` environment a run needs, pointing at the root's `/etc`.
fn protect_env(root: &Path) -> Vec<(String, String)> {
    vec![(
        "CONFIG_PROTECT".to_owned(),
        root.join("etc").display().to_string(),
    )]
}

/// `dispatch-conf` reports the file it replaced, once.
#[test]
fn dispatch_conf_reports_the_replaced_target() {
    let root = cfg_world("file-changed-dispatch");
    let envs = protect_env(&root);
    let args = ["dispatch-conf", "--answers", "u"];
    let (plain_rc, plain_out, plain_err, plain_events) =
        run_sestante_envs(&root, &args, false, &envs);
    assert_eq!(plain_events, "", "without the variable nothing is written");

    let root = cfg_world("file-changed-dispatch");
    let envs = protect_env(&root);
    let (rc, out, err, events) = run_sestante_envs(&root, &args, true, &envs);
    assert_eq!(rc, plain_rc, "{out}{err}");
    assert_eq!((rc, &out, &err), (plain_rc, &plain_out, &plain_err));
    let target = root.join("etc/motif");
    let values = event_lines(&events);
    assert_eq!(values.len(), 1, "exactly one event: {events:?}");
    assert_eq!(values[0]["ev"], "file_changed");
    assert_eq!(values[0]["path"], target.to_str().unwrap());
    assert_eq!(fs::read_to_string(&target).unwrap(), "new\n");

    // A run that only discards rewrites nothing and reports nothing.
    let root = cfg_world("file-changed-dispatch-zap");
    let envs = protect_env(&root);
    let (_, _, err, events) = run_sestante_envs(&root, &["dispatch-conf", "--auto"], true, &envs);
    assert!(err.is_empty(), "{err}");
    assert_eq!(events, "", "a discard reported a change: {events:?}");
}

/// `etc-update` installing the newest update reports the file it replaced.
#[test]
fn etc_update_reports_the_replaced_target() {
    let root = cfg_world("file-changed-etcupdate");
    let envs = protect_env(&root);
    let args = ["etc-update", "--automode", "-5"];
    let (plain_rc, plain_out, plain_err, plain_events) =
        run_sestante_envs(&root, &args, false, &envs);
    assert_eq!(plain_events, "", "without the variable nothing is written");

    let root = cfg_world("file-changed-etcupdate");
    let envs = protect_env(&root);
    let (rc, out, err, events) = run_sestante_envs(&root, &args, true, &envs);
    assert_eq!(rc, plain_rc, "{out}{err}");
    assert_eq!((rc, &out, &err), (plain_rc, &plain_out, &plain_err));
    let target = root.join("etc/motif");
    let values = event_lines(&events);
    assert_eq!(values.len(), 1, "exactly one event: {events:?}");
    assert_eq!(values[0]["ev"], "file_changed");
    assert_eq!(values[0]["path"], target.to_str().unwrap());
    assert_eq!(fs::read_to_string(&target).unwrap(), "new\n");
}
