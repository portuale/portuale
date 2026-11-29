//! `qtegrity` on a hand-built IMA list and digest store.

mod support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn setup(name: &str) -> std::path::PathBuf {
    let root = support::scratch(name);
    for (f, mode) in [
        ("usr/bin/ok", 0o755),
        ("usr/bin/bad", 0o755),
        ("usr/bin/nostore", 0o755),
        ("etc/data", 0o644),
    ] {
        let p = root.join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, "x").unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(mode)).unwrap();
    }
    root
}

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn ima(lines: &[(&str, &str)]) -> String {
    let t = "a".repeat(40);
    lines
        .iter()
        .map(|(h, p)| format!("10 {t} ima-ng sha256:{h} {p}\n"))
        .collect()
}

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[test]
fn reports_each_kind_of_measurement() {
    let root = setup("qt-all");
    w(
        &root,
        "sys/kernel/security/ima/ascii_runtime_measurements",
        &ima(&[
            (A, "/usr/bin/ok"),
            (A, "/usr/bin/bad"),
            (A, "/usr/bin/nostore"),
            (A, "/etc/data"),
            (A, "/gone"),
            (A, "boot_aggregate"),
        ]),
    );
    w(
        &root,
        "var/db/QTEGRITY",
        &format!("sha256:{A} file:/usr/bin/ok\nsha256:{B} file:/usr/bin/bad\n"),
    );
    let (rc, out, _) = support::on(&root, &["qtegrity"]);
    assert_eq!(rc, 1);
    assert!(
        out.contains(&format!(
            "Digest didn't match for /usr/bin/bad\nKnown-good: '{B}'...\nRecorded: '{A}'"
        )),
        "{out}"
    );
    assert!(
        out.contains("No digest found for: /usr/bin/nostore"),
        "{out}"
    );
    assert!(
        out.contains("Couldn't access recorded file '/gone'"),
        "{out}"
    );
    assert!(
        out.contains("Seems like a kernel process: boot_aggregate"),
        "{out}"
    );
    assert!(
        !out.contains("/etc/data"),
        "non-executables are skipped: {out}"
    );
    assert!(!out.contains("Success"), "{out}");
}

#[test]
fn show_matches_ignore_missing_and_custom_store() {
    let root = setup("qt-opts");
    w(
        &root,
        "sys/kernel/security/ima/ascii_runtime_measurements",
        &ima(&[(A, "/usr/bin/ok"), (A, "/gone")]),
    );
    w(
        &root,
        "var/db/QTEGRITY",
        &format!("sha256:{B} file:/usr/bin/ok\n"),
    );
    w(
        &root,
        "var/db/QTEGRITY_custom",
        &format!("sha256:{A} file:/usr/bin/ok\n"),
    );
    let (rc, out, _) = support::on(&root, &["qtegrity", "-s", "-i"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(out, "Success! Digest matched for /usr/bin/ok\n");
}

#[test]
fn json_lines() {
    let root = setup("qt-json");
    w(
        &root,
        "sys/kernel/security/ima/ascii_runtime_measurements",
        &ima(&[(A, "/usr/bin/bad")]),
    );
    w(
        &root,
        "var/db/QTEGRITY",
        &format!("sha256:{B} file:/usr/bin/bad\n"),
    );
    let (rc, out, _) = support::on(&root, &["qtegrity", "--json"]);
    assert_eq!(rc, 1);
    assert_eq!(
        out,
        format!(
            "{{\"status\":\"mismatch\",\"path\":\"/usr/bin/bad\",\"recorded\":\"{A}\",\"known_good\":\"{B}\"}}\n"
        )
    );
}

#[test]
fn no_ima_and_add_are_errors() {
    let root = setup("qt-err");
    let (rc, _, err) = support::on(&root, &["qtegrity"]);
    assert_eq!(rc, 2);
    assert!(err.contains("cannot read"), "{err}");
    let (rc, _, err) = support::on(&root, &["qtegrity", "-a", "/usr/bin/ok"]);
    assert_eq!(rc, 2);
    assert!(err.contains("writes files: not implemented yet"), "{err}");
}
