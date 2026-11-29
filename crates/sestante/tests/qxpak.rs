//! `qxpak` over hand-built xpak, tbz2 and gpkg files.

mod support;

use std::fs;
use std::path::{Path, PathBuf};
use support::{on, scratch};

/// An xpak segment: `XPAKPACK`, sizes, index, data, `XPAKSTOP`.
fn xpak(members: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut index, mut data): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
    for (name, body) in members {
        index.extend((name.len() as u32).to_be_bytes());
        index.extend(name.as_bytes());
        index.extend((data.len() as u32).to_be_bytes());
        index.extend((body.len() as u32).to_be_bytes());
        data.extend(*body);
    }
    let mut s = b"XPAKPACK".to_vec();
    s.extend((index.len() as u32).to_be_bytes());
    s.extend((data.len() as u32).to_be_bytes());
    s.extend(index);
    s.extend(data);
    s.extend(b"XPAKSTOP");
    s
}

/// A tbz2: a stand-in tarball, the xpak, its length, `STOP`.
fn tbz2(members: &[(&str, &[u8])]) -> Vec<u8> {
    let x = xpak(members);
    let mut t = b"BZh-not-really-a-tarball".to_vec();
    t.extend(&x);
    t.extend((x.len() as u32).to_be_bytes());
    t.extend(b"STOP");
    t
}

fn put(dir: &Path, name: &str, bytes: &[u8]) -> String {
    let p = dir.join(name);
    fs::write(&p, bytes).unwrap();
    p.to_str().unwrap().to_string()
}

fn run(root: &Path, args: &[&str]) -> (u8, String, String) {
    on(root, args)
}

#[test]
fn lists_names_sizes_and_json() {
    let d = scratch("qxpak-list");
    let f = put(
        &d,
        "a.tbz2",
        &tbz2(&[("SLOT", b"0\n"), ("EAPI", b"8\n"), ("X", b"")]),
    );
    assert_eq!(
        run(&d, &["qxpak", "-l", &f]),
        (0, "SLOT\nEAPI\nX\n".into(), "".into())
    );
    let (rc, o, _) = run(&d, &["qxpak", "-lv", &f]);
    assert_eq!(
        (rc, o.as_str()),
        (0, "SLOT: 2 bytes\nEAPI: 2 bytes\nX: 0 byte\n")
    );
    let (_, o, _) = run(&d, &["qxpak", "--json", "-l", &f, "EAPI"]);
    assert_eq!(o, "{\"name\":\"EAPI\",\"bytes\":2}\n");
}

#[test]
fn bare_xpak_is_read_too() {
    let d = scratch("qxpak-bare");
    let f = put(&d, "a.xpak", &xpak(&[("SLOT", b"0\n")]));
    assert_eq!(run(&d, &["qxpak", "-l", &f]).1, "SLOT\n");
}

#[test]
fn extracts_into_dir_and_to_stdout() {
    let d = scratch("qxpak-x");
    let f = put(&d, "a.tbz2", &tbz2(&[("SLOT", b"0\n"), ("EAPI", b"8\n")]));
    let dest = d.join("out");
    fs::create_dir(&dest).unwrap();
    let (rc, o, _) = run(
        &d,
        &["qxpak", "-x", "-d", dest.to_str().unwrap(), &f, "EAPI"],
    );
    assert_eq!((rc, o.as_str()), (0, ""));
    assert_eq!(fs::read(dest.join("EAPI")).unwrap(), b"8\n");
    assert!(!dest.join("SLOT").exists());
    let (_, o, _) = run(&d, &["qxpak", "-xv", "-d", dest.to_str().unwrap(), &f]);
    assert_eq!(o, "SLOT\nEAPI\n");
    assert_eq!(run(&d, &["qxpak", "-xO", &f, "SLOT"]).1, "0\n");
}

#[test]
fn missing_member_exits_1_with_warning() {
    let d = scratch("qxpak-missing");
    let f = put(&d, "a.tbz2", &tbz2(&[("SLOT", b"0\n")]));
    let (rc, o, e) = run(&d, &["qxpak", "-l", &f, "NOPE"]);
    assert_eq!((rc, o.as_str()), (1, ""));
    assert!(e.contains("Could not locate 'NOPE'"), "{e}");
    assert_eq!(run(&d, &["qxpak", "-lq", &f, "NOPE"]).2, "");
}

#[test]
fn refuses_names_that_escape_the_destination() {
    let d = scratch("qxpak-escape");
    let f = put(&d, "a.tbz2", &tbz2(&[("../evil", b"x")]));
    let dest = d.join("out");
    fs::create_dir(&dest).unwrap();
    let (rc, _, e) = run(&d, &["qxpak", "-x", "-d", dest.to_str().unwrap(), &f]);
    assert_eq!(rc, 2);
    assert!(e.contains("would leave the destination"), "{e}");
    assert!(!d.join("evil").exists());
    // Listing is harmless.
    assert_eq!(run(&d, &["qxpak", "-l", &f]).0, 0);
}

#[test]
fn refuses_to_write_through_a_symlink() {
    let d = scratch("qxpak-symlink");
    let f = put(&d, "a.tbz2", &tbz2(&[("SLOT", b"0\n")]));
    let dest = d.join("out");
    fs::create_dir(&dest).unwrap();
    let victim: PathBuf = d.join("victim");
    fs::write(&victim, "keep").unwrap();
    std::os::unix::fs::symlink(&victim, dest.join("SLOT")).unwrap();
    let (rc, _, e) = run(&d, &["qxpak", "-x", "-d", dest.to_str().unwrap(), &f]);
    assert_eq!(rc, 2);
    assert!(e.contains("symlink"), "{e}");
    assert_eq!(fs::read(&victim).unwrap(), b"keep");
}

#[test]
fn bad_input_fails() {
    let d = scratch("qxpak-refuse");
    let f = put(&d, "junk", b"this is not a package at all");
    let (rc, _, e) = run(&d, &["qxpak", "-l", &f]);
    assert_eq!(rc, 2);
    assert!(e.contains("not an xpak archive"), "{e}");
    assert_eq!(run(&d, &["qxpak"]).0, 2);
    assert_eq!(run(&d, &["qxpak", "-l"]).0, 2);
}

/// A gpkg: outer tar of `p-1/gpkg-1` and an uncompressed `p-1/metadata.tar`.
fn gpkg(members: &[(&str, &[u8])]) -> Vec<u8> {
    /// A ustar archive by hand: 512-byte headers, padded data, two zero blocks.
    fn tar_of(files: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (n, d) in files {
            let mut h = [0u8; 512];
            h[..n.len()].copy_from_slice(n.as_bytes());
            h[100..107].copy_from_slice(b"0000644");
            h[108..115].copy_from_slice(b"0000000");
            h[116..123].copy_from_slice(b"0000000");
            h[124..135].copy_from_slice(format!("{:011o}", d.len()).as_bytes());
            h[136..147].copy_from_slice(b"00000000000");
            h[148..156].copy_from_slice(b"        ");
            h[156] = b'0';
            h[257..263].copy_from_slice(b"ustar\0");
            h[263..265].copy_from_slice(b"00");
            let sum: u32 = h.iter().map(|b| u32::from(*b)).sum();
            h[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
            out.extend(h);
            out.extend(d);
            out.resize(out.len().next_multiple_of(512), 0);
        }
        out.resize(out.len() + 1024, 0);
        out
    }
    let meta: Vec<(String, Vec<u8>)> = members
        .iter()
        .map(|(n, d)| (format!("metadata/{n}"), d.to_vec()))
        .collect();
    tar_of(&[
        ("p-1/gpkg-1".into(), Vec::new()),
        ("p-1/metadata.tar".into(), tar_of(&meta)),
    ])
}

#[test]
fn gpkg_metadata_is_read_as_an_extension() {
    let d = scratch("qxpak-gpkg");
    let f = put(
        &d,
        "p-1.gpkg.tar",
        &gpkg(&[("SLOT", b"0\n"), ("EAPI", b"8\n")]),
    );
    let (rc, o, e) = run(&d, &["qxpak", "-lv", &f]);
    assert_eq!((rc, e.as_str()), (0, ""));
    assert_eq!(o, "SLOT: 2 bytes\nEAPI: 2 bytes\n");
    assert_eq!(run(&d, &["qxpak", "-xO", &f, "EAPI"]).1, "8\n");
}

#[test]
fn create_round_trips_and_writes_only_the_output() {
    let d = scratch("qxpak-create");
    let src = d.join("src");
    fs::create_dir(&src).unwrap();
    fs::write(src.join("SLOT"), "0\n").unwrap();
    fs::write(src.join("EAPI"), "8\n").unwrap();
    fs::write(src.join(".hidden"), "no").unwrap();
    let extra = put(&d, "CATEGORY", b"app-misc\n");
    let out = d.join("pkg.xpak");
    let (rc, _, e) = run(
        &d,
        &[
            "qxpak",
            "-c",
            out.to_str().unwrap(),
            src.to_str().unwrap(),
            &extra,
        ],
    );
    assert_eq!((rc, e.as_str()), (0, ""));
    let (rc, o, _) = run(&d, &["qxpak", "-l", out.to_str().unwrap()]);
    assert_eq!((rc, o.as_str()), (0, "EAPI\nSLOT\nCATEGORY\n"));
    let (_, o, _) = run(&d, &["qxpak", "-xO", out.to_str().unwrap(), "SLOT"]);
    assert_eq!(o, "0\n");
    // Inputs are untouched and nothing else appeared.
    assert_eq!(fs::read(src.join("SLOT")).unwrap(), b"0\n");
    let mut names: Vec<_> = fs::read_dir(&d)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["CATEGORY", "pkg.xpak", "src"]);
}

#[test]
fn create_needs_inputs_and_skips_missing_ones() {
    let d = scratch("qxpak-create-bad");
    let out = d.join("o.xpak");
    assert_eq!(run(&d, &["qxpak", "-c", out.to_str().unwrap()]).0, 2);
    assert!(!out.exists());
    let (rc, _, e) = run(
        &d,
        &["qxpak", "-c", out.to_str().unwrap(), "/nonexistent-q"],
    );
    assert_eq!(rc, 0);
    assert!(e.contains("cannot read"), "{e}");
    assert_eq!(run(&d, &["qxpak", "-l", out.to_str().unwrap()]).1, "");
}
