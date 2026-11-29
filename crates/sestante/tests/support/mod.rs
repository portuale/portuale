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

/// Adds repository `name` under `root` (its `repos.conf` section and `profiles/repo_name`)
/// and returns its directory. The first one added is the main repository.
pub fn repo(root: &Path, name: &str) -> PathBuf {
    let loc = root.join("var/db/repos").join(name);
    fs::create_dir_all(loc.join("profiles")).unwrap();
    fs::create_dir_all(loc.join("metadata/md5-cache")).unwrap();
    fs::write(loc.join("profiles/repo_name"), format!("{name}\n")).unwrap();
    let conf = root.join("etc/portage/repos.conf");
    fs::create_dir_all(&conf).unwrap();
    fs::write(
        conf.join(format!("{name}.conf")),
        format!("[{name}]\nlocation = {}\n", loc.display()),
    )
    .unwrap();
    loc
}

/// An ebuild `category/pf` in repository `loc` and its md5-cache entry
/// (`meta` are the `KEY=value` lines, e.g. `("KEYWORDS", "amd64 ~arm")`).
pub fn ebuild(loc: &Path, cat: &str, pf: &str, meta: &[(&str, &str)]) {
    let pn = pf.rsplitn(2, '-').last().unwrap_or(pf);
    // `pf` is `name-version[-rN]`; the package directory is the name.
    let pn = if let Some((n, _)) = split_name(pf) {
        n
    } else {
        pn
    };
    let d = loc.join(cat).join(pn);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join(format!("{pf}.ebuild")), "EAPI=8\n").unwrap();
    let c = loc.join("metadata/md5-cache").join(cat);
    fs::create_dir_all(&c).unwrap();
    let text: String = meta.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    fs::write(c.join(pf), text).unwrap();
}

/// Splits `name-1.2-r1` into the name and the version.
fn split_name(pf: &str) -> Option<(&str, &str)> {
    let mut idx = None;
    for (i, _) in pf.match_indices('-') {
        if pf[i + 1..].starts_with(|c: char| c.is_ascii_digit()) {
            idx = Some(i);
            break;
        }
    }
    idx.map(|i| (&pf[..i], &pf[i + 1..]))
}
