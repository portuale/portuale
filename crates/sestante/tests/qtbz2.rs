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
fn bad_input_fails() {
    let d = scratch("qtbz2-refuse");
    let (rc, _, _) = on(&d, &["qtbz2", "-j", "a.tar.bz2", "a.xpak"]);
    assert_eq!(rc, 2);
    assert!(!d.join("a.tbz2").exists());
    assert_eq!(on(&d, &["qtbz2", "a.tar.bz2"]).0, 2);
    let junk = d.join("junk.tbz2");
    fs::write(&junk, "not a tbz2 at all").unwrap();
    let (rc, _, e) = on(&d, &["qtbz2", junk.to_str().unwrap()]);
    assert_eq!(rc, 2);
    assert!(e.contains("Invalid tbz2"), "{e}");
    assert_eq!(on(&d, &["qtbz2"]).0, 2);
    assert_eq!(on(&d, &["qtbz2", "plain.txt"]).0, 2);
}

#[test]
fn join_then_split_round_trips() {
    let d = scratch("qtbz2-join");
    let dd = d.to_str().unwrap();
    fs::write(d.join("pkg-1.tar.bz2"), TAR).unwrap();
    fs::write(d.join("pkg-1.xpak"), XPAK).unwrap();
    let (rc, _, e) = on(&d, &["qtbz2", "-j", "-d", dd, "pkg-1.tar.bz2"]);
    assert_eq!((rc, e.as_str()), (0, ""));
    let mut expect = TAR.to_vec();
    expect.extend(XPAK);
    expect.extend((XPAK.len() as u32).to_be_bytes());
    expect.extend(b"STOP");
    assert_eq!(fs::read(d.join("pkg-1.tbz2")).unwrap(), expect);
    // Splitting it again gives the inputs back.
    let o = d.join("o");
    fs::create_dir(&o).unwrap();
    let (rc, _, _) = on(
        &d,
        &[
            "qtbz2",
            "-d",
            o.to_str().unwrap(),
            d.join("pkg-1.tbz2").to_str().unwrap(),
        ],
    );
    assert_eq!(rc, 0);
    assert_eq!(fs::read(o.join("pkg-1.tar.bz2")).unwrap(), TAR);
    assert_eq!(fs::read(o.join("pkg-1.xpak")).unwrap(), XPAK);
}

#[test]
fn join_names_and_refusals() {
    let d = scratch("qtbz2-join2");
    let dd = d.to_str().unwrap();
    fs::write(d.join("a.tar.bz2"), TAR).unwrap();
    fs::write(d.join("x.xpak"), XPAK).unwrap();
    // Explicit names; the autodetected `.tar.bz2` form needs no -j.
    let (rc, _, _) = on(&d, &["qtbz2", "-d", dd, "a.tar.bz2", "x.xpak", "out.tbz2"]);
    assert_eq!(rc, 0);
    assert!(d.join("out.tbz2").exists());
    // A missing xpak writes nothing.
    assert_eq!(on(&d, &["qtbz2", "-j", "-d", dd, "a.tar.bz2"]).0, 2);
    assert!(!d.join("a.tbz2").exists());
    // The output may not be an input.
    assert_eq!(
        on(
            &d,
            &["qtbz2", "-j", "-d", dd, "a.tar.bz2", "x.xpak", "x.xpak"]
        )
        .0,
        2
    );
    assert_eq!(fs::read(d.join("x.xpak")).unwrap(), XPAK);
}
