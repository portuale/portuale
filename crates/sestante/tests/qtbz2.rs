//! `qtbz2` splitting hand-built tbz2 files.

mod support;

use std::fs;
use std::path::Path;
use support::{on, scratch};

const TAR: &[u8] = b"BZh-pretend-tarball";
const XPAK: &[u8] = b"XPAKPACK-body-XPAKSTOP";

fn tbz2(dir: &Path, name: &str) -> String {
    let mut v = TAR.to_vec();
    v.extend(XPAK);
    v.extend((XPAK.len() as u32).to_be_bytes());
    v.extend(b"STOP");
    let p = dir.join(name);
    fs::write(&p, v).unwrap();
    p.to_str().unwrap().to_string()
}

#[test]
fn splits_into_derived_names_in_dir() {
    let d = scratch("qtbz2-split");
    let f = tbz2(&d, "pkg-1.tbz2");
    let out = d.join("out");
    fs::create_dir(&out).unwrap();
    let (rc, o, e) = on(&d, &["qtbz2", "-d", out.to_str().unwrap(), &f]);
    assert_eq!((rc, o.as_str(), e.as_str()), (0, "", ""));
    assert_eq!(fs::read(out.join("pkg-1.tar.bz2")).unwrap(), TAR);
    assert_eq!(fs::read(out.join("pkg-1.xpak")).unwrap(), XPAK);
}

#[test]
fn one_half_only_and_stdout() {
    let d = scratch("qtbz2-half");
    let f = tbz2(&d, "pkg-1.tbz2");
    assert_eq!(on(&d, &["qtbz2", "-sxO", &f]).1.as_bytes(), XPAK);
    assert_eq!(on(&d, &["qtbz2", "-tO", &f]).1.as_bytes(), TAR);
    let out = d.join("o");
    fs::create_dir(&out).unwrap();
    on(
        &d,
        &[
            "qtbz2",
            "-x",
            "-d",
            out.to_str().unwrap(),
            &f,
            "ignored",
            "named.xpak",
        ],
    );
    assert_eq!(fs::read(out.join("named.xpak")).unwrap(), XPAK);
    assert!(!out.join("pkg-1.tar.bz2").exists());
}

#[test]
fn json_reports_each_part() {
    let d = scratch("qtbz2-json");
    let f = tbz2(&d, "pkg-1.tbz2");
    let out = d.join("o");
    fs::create_dir(&out).unwrap();
    let (_, o, _) = on(&d, &["qtbz2", "--json", "-d", out.to_str().unwrap(), &f]);
    assert_eq!(o.lines().count(), 2);
    assert!(
        o.contains("\"part\":\"xpak\"") && o.contains("\"bytes\":22"),
        "{o}"
    );
}

#[test]
fn join_is_refused_and_bad_input_fails() {
    let d = scratch("qtbz2-refuse");
    let (rc, _, e) = on(&d, &["qtbz2", "-j", "a.tar.bz2", "a.xpak"]);
    assert_eq!(rc, 2);
    assert!(e.contains("writes files: not implemented yet"), "{e}");
    assert_eq!(on(&d, &["qtbz2", "a.tar.bz2"]).0, 2);
    let junk = d.join("junk.tbz2");
    fs::write(&junk, "not a tbz2 at all").unwrap();
    let (rc, _, e) = on(&d, &["qtbz2", junk.to_str().unwrap()]);
    assert_eq!(rc, 2);
    assert!(e.contains("Invalid tbz2"), "{e}");
    assert_eq!(on(&d, &["qtbz2"]).0, 2);
    assert_eq!(on(&d, &["qtbz2", "plain.txt"]).0, 2);
}
