//! `dispatch-conf` and `etc-update` on a protected tree that holds symbolic
//! links (`/etc/ssl/certs/*.pem` pointing into `/usr/share/ca-certificates`).
//! No link is ever read or written through: the destinations live in a second
//! scratch directory whose bytes are checked before and after every run.

mod support;

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

const CERTS: &str = "etc/ssl/certs";

/// What one path holds: bytes for a file, the text for a link.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
    File(Vec<u8>),
    Link(String),
}

/// Every file and link under `root` with its content; links are never followed.
fn tree(root: &Path) -> BTreeMap<PathBuf, Kind> {
    fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Kind>) {
        for e in fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                walk(&p, out);
            } else if m.file_type().is_symlink() {
                let text = fs::read_link(&p).unwrap().to_str().unwrap().to_string();
                out.insert(p, Kind::Link(text));
            } else {
                let bytes = fs::read(&p).unwrap();
                out.insert(p, Kind::File(bytes));
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(root, &mut m);
    m
}

fn w(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, text).unwrap();
}

fn link(root: &Path, rel: &str, text: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    symlink(text, p).unwrap();
}

/// What `rel` is below `root`: a link text, file bytes, or nothing.
fn kind(root: &Path, rel: &str) -> Option<Kind> {
    let p = root.join(rel);
    let m = fs::symlink_metadata(&p).ok()?;
    if m.file_type().is_symlink() {
        Some(Kind::Link(
            fs::read_link(&p).unwrap().to_str().unwrap().to_string(),
        ))
    } else {
        Some(Kind::File(fs::read(&p).unwrap()))
    }
}

fn is_link(root: &Path, rel: &str, text: &str) -> bool {
    kind(root, rel) == Some(Kind::Link(text.to_string()))
}

fn is_file(root: &Path, rel: &str, text: &str) -> bool {
    kind(root, rel) == Some(Kind::File(text.as_bytes().to_vec()))
}

/// The scratch pair: a root and a separate directory the links point into.
struct World {
    root: PathBuf,
    outside: PathBuf,
}

impl World {
    /// The link text for a destination file.
    fn dest(&self, name: &str) -> String {
        self.outside.join(name).to_str().unwrap().to_string()
    }

    fn cert(&self, rel: &str) -> String {
        format!("{CERTS}/{rel}")
    }

    fn outside_tree(&self) -> BTreeMap<PathBuf, Kind> {
        tree(&self.outside)
    }
}

/// A root with a protected `etc/ssl/certs`, a dispatch-conf.conf and the
/// destinations the links point at. `conf` lines are appended to the conf.
fn world(name: &str, conf: &str) -> World {
    let root = support::scratch(name);
    let outside = support::scratch(&format!("{name}-outside"));
    for n in ["a", "b", "c", "e", "new"] {
        w(&outside, &format!("{n}.crt"), &format!("CA-{n}\n"));
    }
    w(
        &root,
        "etc/dispatch-conf.conf",
        &format!("archive-dir=/etc/config-archive\nlog-file=/var/log/dispatch-conf.log\n{conf}\n"),
    );
    fs::create_dir_all(root.join(CERTS)).unwrap();
    World { root, outside }
}

/// The five pairs of the case that filed this work: a equal link, b link over
/// a link, c regular file over a link, d link with no target, e link over a
/// regular file.
fn five(wd: &World) {
    let r = &wd.root;
    link(r, &wd.cert("a.pem"), &wd.dest("a.crt"));
    link(r, &wd.cert("b.pem"), &wd.dest("b.crt"));
    link(r, &wd.cert("c.pem"), &wd.dest("c.crt"));
    w(r, &wd.cert("e.pem"), "regular e\n");
    link(r, &wd.cert("._cfg0000_a.pem"), &wd.dest("a.crt"));
    link(r, &wd.cert("._cfg0000_b.pem"), &wd.dest("new.crt"));
    w(r, &wd.cert("._cfg0000_c.pem"), "regular update c\n");
    link(r, &wd.cert("._cfg0000_d.pem"), &wd.dest("new.crt"));
    link(r, &wd.cert("._cfg0000_e.pem"), &wd.dest("e.crt"));
}

fn on(wd: &World, args: &[&str]) -> (u8, String, String) {
    let mut v: Vec<&str> = args.to_vec();
    v.push("/etc/ssl/certs");
    support::on(&wd.root, &v)
}

/// The archive entry of `name` under the default archive directory.
fn archived(name: &str) -> String {
    format!("etc/config-archive/{CERTS}/{name}")
}

#[test]
fn dispatch_auto_replaces_a_link_only_when_the_rules_say_so() {
    // Unmasked: the equal link is dropped, the changed one stays pending.
    let wd = world("cl-auto", "");
    five(&wd);
    let outside = wd.outside_tree();
    let (rc, out, err) = on(&wd, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("removed: /etc/ssl/certs/a.pem"), "{out}");
    assert!(out.contains("pending: /etc/ssl/certs/b.pem"), "{out}");
    assert!(out.contains("pending: /etc/ssl/certs/c.pem"), "{out}");
    assert!(out.contains("pending: /etc/ssl/certs/d.pem"), "{out}");
    assert!(out.contains("pending: /etc/ssl/certs/e.pem"), "{out}");
    assert!(!err.contains("skipping"), "{err}");
    assert!(!wd.root.join(wd.cert("._cfg0000_a.pem")).exists());
    assert!(fs::symlink_metadata(wd.root.join(wd.cert("._cfg0000_b.pem"))).is_ok());
    assert!(is_link(&wd.root, &wd.cert("b.pem"), &wd.dest("b.crt")));
    assert!(is_link(&wd.root, &wd.cert("a.pem"), &wd.dest("a.crt")));
    assert_eq!(wd.outside_tree(), outside);

    // Masked: every change is applied; the old link is archived as a link.
    let wd = world("cl-auto-masked", "");
    five(&wd);
    let outside = wd.outside_tree();
    let (rc, out, err) = on(
        &wd,
        &["dispatch-conf", "--auto", "--protect-mask=/etc/ssl/certs"],
    );
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("merged: /etc/ssl/certs/b.pem"), "{out}");
    assert!(is_link(&wd.root, &wd.cert("b.pem"), &wd.dest("new.crt")));
    assert!(is_file(&wd.root, &wd.cert("c.pem"), "regular update c\n"));
    assert!(is_link(&wd.root, &wd.cert("d.pem"), &wd.dest("new.crt")));
    assert!(is_link(&wd.root, &wd.cert("e.pem"), &wd.dest("e.crt")));
    assert!(is_link(&wd.root, &archived("b.pem"), &wd.dest("b.crt")));
    assert!(is_link(
        &wd.root,
        &archived("b.pem.dist"),
        &wd.dest("new.crt")
    ));
    assert!(is_link(&wd.root, &archived("c.pem"), &wd.dest("c.crt")));
    assert!(is_file(&wd.root, &archived("e.pem"), "regular e\n"));
    assert_eq!(kind(&wd.root, &archived("d.pem")), None);
    assert_eq!(wd.outside_tree(), outside, "a link was written through");
    let log = fs::read_to_string(wd.root.join("var/log/dispatch-conf.log")).unwrap();
    assert!(
        log.contains("SYM:") && log.contains(&wd.dest("new.crt")),
        "{log}"
    );
}

#[test]
fn dispatch_auto_unmodified_rule_compares_the_archived_link() {
    let conf = "replace-unmodified=yes";
    // The archived .dist link equals the current link: unmodified, replaced.
    let wd = world("cl-unmod", conf);
    link(&wd.root, &wd.cert("b.pem"), &wd.dest("b.crt"));
    link(&wd.root, &wd.cert("._cfg0000_b.pem"), &wd.dest("new.crt"));
    link(&wd.root, &archived("b.pem.dist"), &wd.dest("b.crt"));
    let (rc, out, err) = on(&wd, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(is_link(&wd.root, &wd.cert("b.pem"), &wd.dest("new.crt")));

    // The user changed the link since: the archive no longer matches.
    let wd = world("cl-unmod-edited", conf);
    link(&wd.root, &wd.cert("b.pem"), &wd.dest("c.crt"));
    link(&wd.root, &wd.cert("._cfg0000_b.pem"), &wd.dest("new.crt"));
    link(&wd.root, &archived("b.pem.dist"), &wd.dest("b.crt"));
    let outside = wd.outside_tree();
    let (rc, out, err) = on(&wd, &["dispatch-conf", "--auto"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(out.contains("pending: /etc/ssl/certs/b.pem"), "{out}");
    assert!(is_link(&wd.root, &wd.cert("b.pem"), &wd.dest("c.crt")));
    assert_eq!(wd.outside_tree(), outside);

    // A regular file is never "unmodified" against a link in the archive.
    let wd = world("cl-unmod-mixed", conf);
    w(&wd.root, &wd.cert("b.pem"), "x\n");
    link(&wd.root, &wd.cert("._cfg0000_b.pem"), &wd.dest("new.crt"));
    link(&wd.root, &archived("b.pem.dist"), "x\n");
    let (_, out, _) = on(&wd, &["dispatch-conf", "--auto"]);
    assert!(out.contains("pending: /etc/ssl/certs/b.pem"), "{out}");
}

/// A pipe pair: the read end and the write end.
fn pipe() -> (OwnedFd, OwnedFd) {
    let mut fds = [0 as RawFd; 2];
    assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
    unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
}

/// Runs the built binary on the world with an event pipe; the `file_changed`
/// paths come back in order.
fn run_events(wd: &World, args: &[&str]) -> (u8, String, String, Vec<String>) {
    let (read, write) = pipe();
    let out = Command::new(env!("CARGO_BIN_EXE_sestante"))
        .args(args)
        .arg("--root")
        .arg(&wd.root)
        .arg("/etc/ssl/certs")
        .env("PORTUALE_EVENT_FD", write.as_raw_fd().to_string())
        .output()
        .unwrap();
    drop(write);
    let mut events = String::new();
    fs::File::from(read).read_to_string(&mut events).unwrap();
    let paths = events
        .lines()
        .map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            assert_eq!(v["ev"], "file_changed");
            v["path"].as_str().unwrap().to_string()
        })
        .collect();
    (
        out.status.code().unwrap_or(2) as u8,
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
        paths,
    )
}

#[test]
fn dispatch_answers_u_replaces_link_file_and_missing_kinds() {
    let wd = world("cl-answers-u", "");
    five(&wd);
    let outside = wd.outside_tree();
    // Updates are asked in name order: a (equal, no question), b, c, d, e.
    let (rc, out, err, paths) = run_events(&wd, &["dispatch-conf", "--answers=uuuu"]);
    assert_eq!(rc, 0, "{out}{err}");
    // link -> link
    assert!(is_link(&wd.root, &wd.cert("b.pem"), &wd.dest("new.crt")));
    // link -> file: the link itself is replaced, its destination is not written
    assert!(is_file(&wd.root, &wd.cert("c.pem"), "regular update c\n"));
    assert!(is_file(&wd.outside, "c.crt", "CA-c\n"));
    // missing -> link
    assert!(is_link(&wd.root, &wd.cert("d.pem"), &wd.dest("new.crt")));
    // file -> link: the file is replaced by the link
    assert!(is_link(&wd.root, &wd.cert("e.pem"), &wd.dest("e.crt")));
    assert_eq!(wd.outside_tree(), outside, "a link was written through");
    // every update is gone
    for n in ["a", "b", "c", "d", "e"] {
        let u = wd.root.join(wd.cert(&format!("._cfg0000_{n}.pem")));
        assert!(
            fs::symlink_metadata(u).is_err(),
            "update {n} is still there"
        );
    }
    // the archive keeps links as links and files as files
    assert!(is_link(&wd.root, &archived("b.pem"), &wd.dest("b.crt")));
    assert!(is_link(&wd.root, &archived("c.pem"), &wd.dest("c.crt")));
    assert!(is_file(&wd.root, &archived("e.pem"), "regular e\n"));
    assert_eq!(kind(&wd.root, &archived("d.pem")), None);
    assert!(is_file(
        &wd.root,
        &archived("c.pem.dist"),
        "regular update c\n"
    ));
    assert!(is_link(
        &wd.root,
        &archived("d.pem.dist"),
        &wd.dest("new.crt")
    ));
    // one file_changed per replaced path, naming the link path itself
    let want: Vec<String> = ["b", "c", "d", "e"]
        .iter()
        .map(|n| {
            wd.root
                .join(wd.cert(&format!("{n}.pem")))
                .display()
                .to_string()
        })
        .collect();
    assert_eq!(paths, want);
}

#[test]
fn dispatch_m_refuses_two_links_and_a_link_file_pair() {
    let wd = world("cl-merge", "");
    five(&wd);
    let (_, out, err) = on(&wd, &["dispatch-conf", "--answers=msmsmsms"]);
    assert!(
        out.contains("both files are symlinks, so they will not be merged"),
        "{out}{err}"
    );
    assert!(
        out.contains("one of the files is a symlink, so they will not be merged"),
        "{out}{err}"
    );
    assert!(!out.contains("Failure running"), "{out}");
    // nothing was merged: no merged file, the updates are all still there
    for n in ["b", "c", "d", "e"] {
        let u = wd.root.join(wd.cert(&format!("._cfg0000_{n}.pem")));
        assert!(fs::symlink_metadata(u).is_ok(), "update {n} was removed");
        let m = wd.root.join(wd.cert(&format!("._mrg0000_{n}.pem")));
        assert!(fs::symlink_metadata(m).is_err());
    }
}

#[test]
fn dispatch_prompt_shows_a_symlink_line() {
    let wd = world("cl-show", "");
    five(&wd);
    let (_, out, _) = on(&wd, &["dispatch-conf", "--answers=sssss"]);
    // link -> link
    assert!(
        out.contains(&format!(
            "-SYM: /etc/ssl/certs/b.pem -> {}\n+SYM: /etc/ssl/certs/b.pem -> {}",
            wd.dest("b.crt"),
            wd.dest("new.crt")
        )),
        "{out}"
    );
    // missing -> link
    assert!(
        out.contains(&format!(
            "+SYM: /etc/ssl/certs/d.pem -> {}",
            wd.dest("new.crt")
        )),
        "{out}"
    );
    // file -> link and link -> file
    assert!(out.contains("type: file -> symlink"), "{out}");
    assert!(out.contains("type: symlink -> file"), "{out}");
    assert!(out.contains("+regular update c"), "{out}");
}

#[test]
fn etc_update_modes_handle_links() {
    // -p drops only the equal link; the others stay.
    let wd = world("cl-eu-preen", "");
    five(&wd);
    let outside = wd.outside_tree();
    let (rc, out, err) = on(&wd, &["etc-update", "-p"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(!err.contains("skipping"), "{err}");
    assert!(!wd.root.join(wd.cert("._cfg0000_a.pem")).exists());
    for n in ["b", "c", "d", "e"] {
        let u = wd.root.join(wd.cert(&format!("._cfg0000_{n}.pem")));
        assert!(fs::symlink_metadata(u).is_ok(), "update {n} was removed");
    }
    assert!(out.contains("pending: /etc/ssl/certs/b.pem"), "{out}");
    assert!(is_link(&wd.root, &wd.cert("b.pem"), &wd.dest("b.crt")));
    assert_eq!(wd.outside_tree(), outside);

    // -p on a masked target replaces like a file.
    let wd = world("cl-eu-preen-masked", "");
    five(&wd);
    let outside = wd.outside_tree();
    let (rc, _, err) = on(&wd, &["etc-update", "-p", "--protect-mask=/etc/ssl/certs"]);
    assert_eq!(rc, 0, "{err}");
    assert!(is_link(&wd.root, &wd.cert("b.pem"), &wd.dest("new.crt")));
    assert!(is_file(&wd.root, &wd.cert("c.pem"), "regular update c\n"));
    assert!(is_link(&wd.root, &wd.cert("e.pem"), &wd.dest("e.crt")));
    assert_eq!(wd.outside_tree(), outside);

    // -3 and -5 replace every target.
    for mode in ["-3", "-5"] {
        let wd = world(&format!("cl-eu{mode}"), "");
        five(&wd);
        let outside = wd.outside_tree();
        let (rc, out, err) = on(&wd, &["etc-update", "--automode", mode]);
        assert_eq!(rc, 0, "{out}{err}");
        assert!(is_link(&wd.root, &wd.cert("b.pem"), &wd.dest("new.crt")));
        assert!(is_file(&wd.root, &wd.cert("c.pem"), "regular update c\n"));
        assert!(is_link(&wd.root, &wd.cert("d.pem"), &wd.dest("new.crt")));
        assert!(is_link(&wd.root, &wd.cert("e.pem"), &wd.dest("e.crt")));
        assert_eq!(wd.outside_tree(), outside, "{mode} wrote through a link");
        for n in ["a", "b", "c", "d", "e"] {
            let u = wd.root.join(wd.cert(&format!("._cfg0000_{n}.pem")));
            assert!(fs::symlink_metadata(u).is_err(), "{mode}: update {n} left");
        }
    }

    // -7 removes the updates and leaves every target alone.
    let wd = world("cl-eu-7", "");
    five(&wd);
    let outside = wd.outside_tree();
    let (rc, out, err) = on(&wd, &["etc-update", "--automode", "-7"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(is_link(&wd.root, &wd.cert("b.pem"), &wd.dest("b.crt")));
    assert!(is_link(&wd.root, &wd.cert("c.pem"), &wd.dest("c.crt")));
    assert!(is_file(&wd.root, &wd.cert("e.pem"), "regular e\n"));
    assert_eq!(wd.outside_tree(), outside);
    for n in ["a", "b", "c", "d", "e"] {
        let u = wd.root.join(wd.cert(&format!("._cfg0000_{n}.pem")));
        assert!(fs::symlink_metadata(u).is_err(), "update {n} left");
    }
}

#[test]
fn a_link_that_leaves_the_root_is_refused() {
    let wd = world("cl-leave", "");
    let r = &wd.root;
    w(r, &wd.cert("x.pem"), "x\n");
    // etc/ssl/certs is three levels deep: four `..` climb above the root.
    link(r, &wd.cert("._cfg0000_x.pem"), "../../../../evil");
    w(r, &wd.cert("y.pem"), "y\n");
    link(r, &wd.cert("._cfg0000_y.pem"), "../../../usr/share/y");
    w(r, &wd.cert("z.pem"), "z\n");
    link(r, &wd.cert("._cfg0000_z.pem"), "/usr/share/z");
    let before = tree(r);
    let (rc, out, err) = on(&wd, &["etc-update", "--automode", "-5"]);
    assert_eq!(rc, 0, "{out}{err}");
    assert!(
        err.contains("skipping /etc/ssl/certs/._cfg0000_x.pem: link leaves the root"),
        "{err}"
    );
    // refused: nothing written, the update stays
    assert!(is_file(r, &wd.cert("x.pem"), "x\n"));
    assert!(is_link(r, &wd.cert("._cfg0000_x.pem"), "../../../../evil"));
    // inside the root, relative and absolute: accepted
    assert!(is_link(r, &wd.cert("y.pem"), "../../../usr/share/y"));
    assert!(is_link(r, &wd.cert("z.pem"), "/usr/share/z"));
    let after = tree(r);
    let changed: Vec<_> = after
        .keys()
        .filter(|k| before.get(*k) != after.get(*k))
        .collect();
    assert!(
        changed.iter().all(|k| !k.ends_with("x.pem")),
        "refused pair was touched: {changed:?}"
    );
}
