//! The systemd units: their activation and environment settings, and a syntax
//! check with `systemd-analyze verify` when the tool is available.
//!
//! `systemd-analyze verify` is run on copies with the two host-specific values
//! replaced (`SocketGroup=ponte` with a group that exists, and the
//! `ExecStart` binary with `/bin/true`), because this test host has neither the
//! `ponte` group nor `/usr/bin/portuale-agent`. That checks the unit syntax;
//! when the tool is missing the structural checks below are the only check and
//! the test says so.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const SOCKET_UNIT: &str = "portuale-agent.socket";
const TCP_SOCKET_UNIT: &str = "portuale-agent-tcp.socket";
const SERVICE_UNIT: &str = "portuale-agent.service";

fn unit_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/systemd")
}

fn read_unit(name: &str) -> String {
    fs::read_to_string(unit_dir().join(name)).unwrap()
}

fn assert_directive(unit: &str, directive: &str) {
    assert!(
        unit.lines().any(|line| line.trim() == directive),
        "missing `{directive}`"
    );
}

#[test]
fn the_socket_unit_listens_for_the_ponte_group() {
    let unit = read_unit(SOCKET_UNIT);
    assert_directive(&unit, "[Socket]");
    assert_directive(&unit, "ListenStream=/run/portuale/agent.sock");
    assert_directive(&unit, "RuntimeDirectory=portuale");
    assert_directive(&unit, "SocketMode=0660");
    assert_directive(&unit, "SocketGroup=ponte");
    assert_directive(&unit, "FileDescriptorName=unix");
}

#[test]
fn the_tcp_socket_unit_is_opt_in_and_named_tcp() {
    let unit = read_unit(TCP_SOCKET_UNIT);
    assert_directive(&unit, "[Unit]");
    assert_directive(&unit, "[Socket]");
    assert_directive(&unit, "Service=portuale-agent.service");
    assert_directive(&unit, "FileDescriptorName=tcp");
    assert_directive(&unit, "[Install]");
    assert_directive(&unit, "WantedBy=sockets.target");
    assert!(
        !unit
            .lines()
            .any(|line| line.trim_start().starts_with("ListenStream=")),
        "the shipped tcp socket must not listen until a drop-in gives it an address"
    );
    assert!(
        unit.lines().any(|line| line.contains("ListenStream=")),
        "a comment must say a drop-in adds ListenStream="
    );
}

#[test]
fn the_service_unit_activates_the_socket_and_sets_the_job_environment() {
    let unit = read_unit(SERVICE_UNIT);
    assert_directive(&unit, "[Service]");
    assert_directive(
        &unit,
        "ExecStart=/usr/bin/portuale-agent --job-scope systemd",
    );
    assert_directive(&unit, "Restart=on-failure");
    assert_directive(&unit, "Environment=HOME=/root");
    assert!(
        !unit.contains("RuntimeDirectory"),
        "the runtime directory belongs to the socket unit, or a restart unlinks it"
    );
    assert!(
        unit.contains("locale.conf") && unit.contains("LANG"),
        "the unit must say where LANG comes from"
    );
    assert!(
        unit.contains("ponte") && unit.contains("group"),
        "the unit must say the ponte group is a prerequisite"
    );
}

#[test]
fn the_service_unit_keeps_job_terminals_in_the_fd_store() {
    let unit = read_unit(SERVICE_UNIT);
    assert_directive(&unit, "FileDescriptorStoreMax=64");
    assert_directive(&unit, "NotifyAccess=main");
    assert_directive(&unit, "FileDescriptorStorePreserve=yes");
    assert!(
        unit.contains("254"),
        "the unit must say that FileDescriptorStorePreserve needs systemd 254"
    );
}

#[test]
fn systemd_analyze_accepts_the_units_when_available() {
    if Command::new("systemd-analyze")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("systemd-analyze is missing; only the structural checks ran");
        return;
    }
    let dir = std::env::temp_dir().join(format!("portuale-agent-units-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    let socket = read_unit(SOCKET_UNIT)
        .replace("SocketGroup=ponte", "SocketGroup=root")
        .replace(
            "RuntimeDirectory=portuale",
            "RuntimeDirectory=portuale-check",
        );
    let service =
        read_unit(SERVICE_UNIT).replace("ExecStart=/usr/bin/portuale-agent", "ExecStart=/bin/true");
    // The shipped TCP unit has no ListenStream= on purpose, and systemd refuses
    // to verify a socket without one, so the checked copy gets a test address.
    let tcp_socket = read_unit(TCP_SOCKET_UNIT).replacen(
        "[Socket]\n",
        "[Socket]\nListenStream=127.0.0.1:7443\n",
        1,
    );
    fs::write(dir.join(SOCKET_UNIT), socket).unwrap();
    fs::write(dir.join(TCP_SOCKET_UNIT), tcp_socket).unwrap();
    fs::write(dir.join(SERVICE_UNIT), service).unwrap();

    let output = Command::new("systemd-analyze")
        .arg("verify")
        .arg("--man=no")
        .arg(dir.join(SOCKET_UNIT))
        .arg(dir.join(TCP_SOCKET_UNIT))
        .arg(dir.join(SERVICE_UNIT))
        .output()
        .unwrap();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "systemd-analyze verify failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
