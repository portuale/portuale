//! `mirrorselect` with local listeners as the mirrors; nothing leaves the machine.

mod support;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;

/// A listener that serves a short HTTP answer to every connection.
fn mirror() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut s = s;
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let _ = s.write_all(b"HTTP/1.0 200 OK\r\n\r\nhello distfile");
        }
    });
    format!("http://127.0.0.1:{port}/gentoo/")
}

/// A URL nobody listens on.
fn dead() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    format!("http://127.0.0.1:{port}/gentoo/")
}

fn list(root: &Path, urls: &[&str]) -> String {
    let p = root.join("mirrors.txt");
    fs::write(&p, urls.join("\n")).unwrap();
    p.to_str().unwrap().to_string()
}

#[test]
fn print_mode_drops_dead_mirrors_and_writes_nothing() {
    let root = support::scratch("ms-print");
    let (a, b, d) = (mirror(), mirror(), dead());
    let f = list(&root, &[&d, &b, &a]);
    let (rc, out, _) = support::on(&root, &["mirrorselect", "-q", "-s", "5", "-m", &f]);
    assert_eq!(rc, 0, "{out}");
    let mut want = [a.clone(), b.clone()];
    want.sort();
    assert!(out.starts_with("GENTOO_MIRRORS=\""), "{out}");
    assert!(
        out.contains(&a) && out.contains(&b) && !out.contains(&d),
        "{out}"
    );
    assert!(!root.join("etc/portage/make.conf").exists());
}

#[test]
fn deep_json_country_filter_and_nothing_answering() {
    let root = support::scratch("ms-deep");
    let a = mirror();
    let d = dead();
    let xml = format!(
        "<mirrors><mirrorgroup region=\"Europe\" country=\"DE\" countryname=\"Germany\">\
         <mirror><uri protocol=\"http\">{a}</uri></mirror></mirrorgroup>\
         <mirrorgroup region=\"Asia\" country=\"JP\" countryname=\"Japan\">\
         <mirror><uri protocol=\"http\">{d}</uri></mirror></mirrorgroup></mirrors>"
    );
    let f = root.join("mirrors3a.xml");
    fs::write(&f, xml).unwrap();
    let f = f.to_str().unwrap();
    let (rc, out, e) = support::on(
        &root,
        &[
            "mirrorselect",
            "--json",
            "-q",
            "-D",
            "-c",
            "germany",
            "-m",
            f,
        ],
    );
    assert_eq!(rc, 0, "{out}{e}");
    assert!(
        out.contains(&format!("\"url\":\"{a}\"")) && out.contains("\"ms\":"),
        "{out}"
    );
    let (rc, out, _) = support::on(&root, &["mirrorselect", "-q", "-c", "Japan", "-m", f]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

#[test]
fn refused_modes_and_missing_list() {
    let root = support::scratch("ms-refuse");
    for args in [
        &["mirrorselect", "-i"][..],
        &["mirrorselect", "-r"],
        &["mirrorselect"],
    ] {
        assert_eq!(support::on(&root, args).0, 2, "{args:?}");
    }
}

#[test]
fn write_changes_only_the_mirror_line() {
    let root = support::scratch("ms-write");
    let a = mirror();
    let f = list(&root, &[&a]);
    let conf = root.join("etc/portage/make.conf");
    fs::create_dir_all(conf.parent().unwrap()).unwrap();
    fs::write(
        &conf,
        "# mine\nCFLAGS=\"-O2\"\nGENTOO_MIRRORS=\"http://old\"\nUSE=\"x\"\n",
    )
    .unwrap();
    let (rc, _, _) = support::on(&root, &["mirrorselect", "-q", "-w", "-m", &f]);
    assert_eq!(rc, 0);
    assert_eq!(
        fs::read_to_string(&conf).unwrap(),
        format!("# mine\nCFLAGS=\"-O2\"\nGENTOO_MIRRORS=\"{a}\"\nUSE=\"x\"\n")
    );
    fs::write(&conf, "USE=\"x\"").unwrap();
    assert_eq!(
        support::on(&root, &["mirrorselect", "-q", "-w", "-m", &f]).0,
        0
    );
    assert_eq!(
        fs::read_to_string(&conf).unwrap(),
        format!("USE=\"x\"\nGENTOO_MIRRORS=\"{a}\"\n")
    );
    let names: Vec<_> = fs::read_dir(conf.parent().unwrap()).unwrap().collect();
    assert_eq!(names.len(), 1, "no temporary file is left");
}

#[test]
fn write_refuses_a_link_that_leaves_the_root() {
    let root = support::scratch("ms-link");
    let outside = support::scratch("ms-link-outside").join("real.conf");
    fs::write(&outside, "keep\n").unwrap();
    let conf = root.join("etc/portage/make.conf");
    fs::create_dir_all(conf.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&outside, &conf).unwrap();
    let f = list(&root, &[&mirror()]);
    let (rc, _, err) = support::on(&root, &["mirrorselect", "-q", "-w", "-m", &f]);
    assert_eq!(rc, 2, "{err}");
    assert_eq!(fs::read_to_string(&outside).unwrap(), "keep\n");
}
