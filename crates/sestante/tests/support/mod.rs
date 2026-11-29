//! Shared helpers for the equery test files.
#![allow(dead_code, clippy::too_many_arguments)]

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

/// A scratch root under the target directory, removed first.
pub fn scratch(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sestante-{name}"));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// One installed package under `root/var/db/pkg`; `extra` are more metadata files.
pub fn entry(root: &Path, cat: &str, pf: &str, slot: &str, contents: &str, extra: &[(&str, &str)]) {
    let d = root.join("var/db/pkg").join(cat).join(pf);
    fs::create_dir_all(&d).unwrap();
    for (f, v) in [
        ("SLOT", slot),
        ("repository", "gentoo"),
        ("EAPI", "8"),
        ("CONTENTS", contents),
    ]
    .into_iter()
    .chain(extra.iter().copied())
    {
        fs::write(d.join(f), format!("{v}\n")).unwrap();
    }
}

/// Runs the multicall binary in-process with `--root` after the applet name.
pub fn on(root: &Path, args: &[&str]) -> (u8, String, String) {
    let r = root.to_str().unwrap();
    let mut v = vec!["sestante", args[0], "--root", r];
    v.extend(&args[1..]);
    let argv: Vec<OsString> = v.into_iter().map(Into::into).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let rc = sestante::run_with(&argv, &mut out, &mut err);
    (
        rc,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}
