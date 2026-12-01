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
    for args in [&["mirrorselect", "-i"][..], &["mirrorselect"]] {
        assert_eq!(support::on(&root, args).0, 2, "{args:?}");
    }
}

/// A listener that greets like an rsync daemon, then closes.
fn rsync_mirror() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut s = s;
            let _ = s.write_all(b"@RSYNCD: 31.0\n");
        }
    });
    format!("rsync://127.0.0.1:{port}/gentoo/")
}

/// An rsync URL nobody listens on.
fn dead_rsync() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    drop(l);
    format!("rsync://127.0.0.1:{port}/gentoo/")
}

#[test]
fn rsync_prints_fastest_sync_uri_and_writes_nothing() {
    let root = support::scratch("ms-rsync-print");
    let (live, dead, http) = (rsync_mirror(), dead_rsync(), mirror());
    let f = list(&root, &[&dead, &http, &live]);
    let (rc, out, _) = support::on(&root, &["mirrorselect", "-q", "-r", "-m", &f]);
    assert_eq!(rc, 0, "{out}");
    // Only the live rsync mirror is chosen: the dead one is dropped and the
    // http mirror is not an rsync mirror.
    assert_eq!(out, format!("sync-uri = {live}\n"), "{out}");
    assert!(!root.join("etc/portage/repos.conf/gentoo.conf").exists());
    assert!(!root.join("etc/portage/make.conf").exists());
}

#[test]
fn rsync_none_answering_reports_one() {
    let root = support::scratch("ms-rsync-none");
    let d = dead_rsync();
    let f = list(&root, &[&d]);
    let (rc, out, _) = support::on(&root, &["mirrorselect", "-q", "-r", "-m", &f]);
    assert_eq!((rc, out.as_str()), (1, ""));
}

#[test]
fn rsync_output_writes_gentoo_conf() {
    let root = support::scratch("ms-rsync-write");
    let live = rsync_mirror();
    let f = list(&root, &[&live]);
    let conf = root.join("etc/portage/repos.conf/gentoo.conf");
    let (rc, out, _) = support::on(&root, &["mirrorselect", "-q", "-r", "-o", "-m", &f]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(out, format!("sync-uri = {live}\n"), "{out}");
    let text = fs::read_to_string(&conf).unwrap();
    assert!(
        text.contains("[gentoo]") && text.contains(&format!("sync-uri = {live}")),
        "{text}"
    );
    fs::write(
        &conf,
        "[gentoo]\nlocation = /var/db/repos/gentoo\nsync-type = rsync\nsync-uri = rsync://old.invalid/gentoo/\n# kept\n",
    )
    .unwrap();
    let (rc, _, _) = support::on(&root, &["mirrorselect", "-q", "-r", "-o", "-m", &f]);
    assert_eq!(rc, 0);
    assert_eq!(
        fs::read_to_string(&conf).unwrap(),
        format!(
            "[gentoo]\nlocation = /var/db/repos/gentoo\nsync-type = rsync\nsync-uri = {live}\n# kept\n"
        )
    );
    let names: Vec<_> = fs::read_dir(conf.parent().unwrap()).unwrap().collect();
    assert_eq!(names.len(), 1, "no temporary file is left");
}

#[test]
fn rsync_with_write_flag_is_refused() {
    let root = support::scratch("ms-rsync-write-flag");
    let live = rsync_mirror();
    let f = list(&root, &[&live]);
    let (rc, _, _) = support::on(&root, &["mirrorselect", "-q", "-r", "-w", "-m", &f]);
    assert_eq!(rc, 2);
    assert!(!root.join("etc/portage/make.conf").exists());
    assert!(!root.join("etc/portage/repos.conf/gentoo.conf").exists());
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

#[test]
fn write_refuses_a_parent_link_that_leaves_the_root() {
    let root = support::scratch("ms-parent-link");
    let outside = support::scratch("ms-parent-link-outside");
    fs::create_dir_all(root.join("etc")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("etc/portage")).unwrap();
    let f = list(&root, &[&mirror()]);
    let (rc, _, err) = support::on(&root, &["mirrorselect", "-q", "-w", "-m", &f]);
    assert_eq!(rc, 2, "{err}");
    assert!(
        !outside.join("make.conf").exists(),
        "nothing is written out"
    );
}

#[test]
fn rsync_output_refuses_a_parent_link_that_leaves_the_root() {
    let root = support::scratch("ms-rsync-parent-link");
    let outside = support::scratch("ms-rsync-parent-link-outside");
    fs::create_dir_all(root.join("etc/portage")).unwrap();
    std::os::unix::fs::symlink(&outside, root.join("etc/portage/repos.conf")).unwrap();
    let live = rsync_mirror();
    let f = list(&root, &[&live]);
    let (rc, _, err) = support::on(&root, &["mirrorselect", "-q", "-r", "-o", "-m", &f]);
    assert_eq!(rc, 2, "{err}");
    assert!(
        !outside.join("gentoo.conf").exists(),
        "nothing is written out"
    );
}
