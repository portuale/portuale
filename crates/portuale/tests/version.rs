//! `portuale --version` names the release and the commit it was built from.

use std::process::Command;

/// The commit the build should carry: the checkout's `HEAD`, or `unknown`
/// for a source tree without git.
fn commit() -> String {
    Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map_or_else(
            || "unknown".into(),
            |o| String::from_utf8_lossy(&o.stdout).trim().to_string(),
        )
}

#[test]
fn version_prints_the_release_and_the_commit() {
    let out = Command::new(env!("CARGO_BIN_EXE_portuale"))
        .arg("--version")
        .output()
        .expect("portuale runs");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!(
            "portuale {} (commit {})\n",
            env!("CARGO_PKG_VERSION"),
            commit()
        )
    );
}
