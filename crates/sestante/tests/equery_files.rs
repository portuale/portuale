//! `equery files` and `equery belongs` over a hand-written VDB.

mod support;

use std::fs;
use std::path::Path;

use support::{entry, on, repo, scratch};

const SED: &str = "dir /bin\ndir /run\ndir /usr\ndir /usr/share\ndir /usr/share/man\nobj /bin/gsed d41d8cd98f00b204e9800998ecf8427e 1700000000\n\
sym /bin/sed -> gsed 1700000001\ndir /usr/share/man/man1\n\
obj /usr/share/man/man1/sed.1.bz2 aaaa 1700000002\ndir /usr/share/doc\ndir /usr/share/doc/sed-4\n\
obj /usr/share/doc/sed-4/README 0000 1700000003\nfif /run/f\n";

fn root(name: &str) -> std::path::PathBuf {
    let r = scratch(name);
    entry(&r, "sys-apps", "sed-4.10-r1", "0", SED, &[]);
    entry(
        &r,
        "app-portage",
        "elt-patches-1",
        "0",
        "dir /usr/share/elt-patches\nobj /usr/share/elt-patches/sed 1111 1700000000\n",
        &[],
    );
    r
}

fn run(r: &Path, args: &[&str]) -> (u8, String, String) {
    let mut v = vec!["equery", "-N"];
    v.extend(args);
    on(r, &v)
}

#[test]
fn plain_listing_is_sorted_with_targets_and_headers() {
    let r = root("eqf-plain");
    let (rc, out, _) = run(&r, &["files", "sed"]);
    assert_eq!(rc, 0);
    let l: Vec<&str> = out.lines().collect();
    assert_eq!(l[0], " * Searching for sed ...");
    assert_eq!(l[1], " * Contents of sys-apps/sed-4.10-r1:");
    assert_eq!(l[2], "/bin");
    assert_eq!(l[4], "/bin/sed -> gsed");
    assert!(l.contains(&"/run/f"));
}

#[test]
fn quiet_has_no_headers_and_no_targets() {
    let r = root("eqf-quiet");
    let (_, out, _) = on(&r, &["equery", "-q", "files", "sed"]);
    assert!(out.starts_with("/bin\n/bin/gsed\n/bin/sed\n"), "{out}");
}

#[test]
fn md5_time_and_type_columns() {
    let r = root("eqf-mst");
    let (_, out, _) = run(&r, &["files", "-mst", "sed"]);
    assert!(out.contains(" dir /bin    \n"), "{out}");
    assert!(
        out.contains("file /bin/gsed  2023-11-14 22:13:20  d41d8cd98f00b204e9800998ecf8427e\n")
    );
    assert!(out.contains(" sym /bin/sed -> gsed  2023-11-14 22:13:21  \n"));
}

#[test]
fn tree_nests_directories() {
    let r = root("eqf-tree");
    let (_, out, _) = run(&r, &["files", "--tree", "sed"]);
    assert!(
        out.contains("\n /bin\n   + gsed\n   + sed -> gsed\n /run\n"),
        "{out}"
    );
    assert!(out.contains("\n /usr\n"));
    assert!(
        out.contains("\n         > /man1\n            + sed.1.bz2\n"),
        "{out}"
    );
}

#[test]
fn filters_pick_kinds_and_places() {
    let r = root("eqf-filter");
    let (_, out, _) = run(&r, &["files", "-f", "sym,fifo", "sed"]);
    assert_eq!(
        out.lines().skip(2).collect::<Vec<_>>(),
        ["/bin/sed -> gsed", "/run/f"]
    );
    let (_, out, _) = run(&r, &["files", "-f", "man,doc", "sed"]);
    assert_eq!(
        out.lines().skip(2).collect::<Vec<_>>(),
        [
            "/usr/share/doc/sed-4/README",
            "/usr/share/man/man1/sed.1.bz2"
        ]
    );
    let (_, out, _) = run(&r, &["files", "-f", "path", "sed"]);
    assert_eq!(
        out.lines().skip(2).collect::<Vec<_>>(),
        [
            "/bin",
            "/run",
            "/usr/share/doc/sed-4",
            "/usr/share/man/man1"
        ]
    );
}

#[test]
fn bad_rule_and_missing_package() {
    let r = root("eqf-errors");
    let (rc, _, err) = run(&r, &["files", "-f", "bogus", "sed"]);
    assert_eq!(rc, 2);
    assert!(err.contains("invalid filter rule 'bogus'"), "{err}");
    let (rc, _, err) = run(&r, &["files", "nosuch"]);
    assert_eq!(rc, 1);
    assert!(err.contains("no installed package matches 'nosuch'"));
    assert_eq!(run(&r, &["files"]).0, 2);
}

/// A root with a repository (so the profile/config cascade loads) and one
/// package whose rows sit inside and outside the protected trees.
fn conf_root(name: &str, make_conf: &str) -> std::path::PathBuf {
    let r = scratch(name);
    repo(&r, "gentoo");
    fs::create_dir_all(r.join("etc/portage")).unwrap();
    fs::write(r.join("etc/portage/make.conf"), make_conf).unwrap();
    let contents = "dir /etc\ndir /etc/env.d\nobj /etc/env.d/00base 0000 1700000000\n\
        sym /etc/link -> passwd 1700000001\nobj /etc/passwd 0000 1700000002\n\
        dir /srv\ndir /srv/cfg\ndir /srv/cfg/private\ndir /srv/cfg/private/deep\n\
        obj /srv/cfg/app.conf 0000 1700000003\n\
        obj /srv/cfg/private/deep/secret.conf 0000 1700000004\n\
        dir /usr/share/doc\ndir /usr/share/doc/sed-4\n\
        obj /usr/share/doc/sed-4/README 0000 1700000005\n";
    entry(&r, "sys-apps", "sed-4.10-r1", "0", contents, &[]);
    r
}

#[test]
fn conf_filter_is_obj_under_protect_minus_mask() {
    // Behaviour source: gentoolkit 0.8.2, equery/files.py:195-208
    // (`filter_by_conf`: only `obj` rows whose path starts with a
    // `CONFIG_PROTECT` entry, and not one starting with a
    // `CONFIG_PROTECT_MASK` entry; entries are `normpath`ed). The
    // `/etc` and `/etc/env.d` defaults come from `cnf/make.globals:134-135`.
    let r = conf_root(
        "eqf-conf",
        "CONFIG_PROTECT=\"/srv/cfg/\"\nCONFIG_PROTECT_MASK=\"/srv/cfg/private\"\n",
    );
    let (rc, out, _) = run(&r, &["files", "-f", "conf", "sed"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(
        out.lines().skip(2).collect::<Vec<_>>(),
        ["/etc/passwd", "/srv/cfg/app.conf"],
        "{out}"
    );
    // `files.py:308-310`: --tree turns every filter off.
    let (_, tree, _) = run(&r, &["files", "--tree", "-f", "conf", "sed"]);
    assert!(
        tree.contains("+ passwd") && tree.contains("+ secret.conf"),
        "{tree}"
    );
}

#[test]
fn conf_filter_follows_incremental_clearing() {
    // Behaviour source: gentoolkit 0.8.2, equery/files.py:195-208 reads
    // Portage's folded `CONFIG_PROTECT[_MASK]`; `-*` clears the stack
    // (`cnf/make.globals` sets both, config.py `regenerate`).
    let r = conf_root(
        "eqf-conf-clear",
        "CONFIG_PROTECT=\"-* /srv/cfg\"\nCONFIG_PROTECT_MASK=\"-* /srv/cfg/private\"\n",
    );
    let (rc, out, _) = run(&r, &["files", "-f", "conf", "sed"]);
    assert_eq!(rc, 0, "{out}");
    assert_eq!(
        out.lines().skip(2).collect::<Vec<_>>(),
        ["/srv/cfg/app.conf"],
        "{out}"
    );
}

#[test]
fn json_rows() {
    let r = root("eqf-json");
    let (_, out, _) = on(&r, &["equery", "--json", "files", "-f", "sym", "sed"]);
    assert_eq!(
        out.trim(),
        r#"{"cpv":"sys-apps/sed-4.10-r1","type":"sym","path":"/bin/sed","target":"gsed","md5":null,"mtime":1700000001}"#
    );
}

#[test]
fn belongs_by_path_suffix_name_and_regex() {
    let r = root("eqb");
    let (rc, out, _) = run(&r, &["belongs", "/bin/sed"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        " * Searching for /bin/sed ...\nsys-apps/sed-4.10-r1 (/bin/sed -> gsed)\n"
    );
    let (_, out, _) = run(&r, &["belongs", "-n", "sed"]);
    assert_eq!(
        out.lines().skip(1).collect::<Vec<_>>(),
        [
            "app-portage/elt-patches (/usr/share/elt-patches/sed)",
            "sys-apps/sed (/bin/sed -> gsed)"
        ]
    );
    let (_, out, _) = on(&r, &["equery", "-q", "belongs", "-f", "man1/.*bz2$"]);
    assert_eq!(out, "sys-apps/sed-4.10-r1\n");
    let (_, out, _) = on(&r, &["equery", "-q", "belongs", "-e", "-f", "/bin/"]);
    assert_eq!(out.lines().count(), 1);
    assert_eq!(run(&r, &["belongs", "/nope"]).0, 1);
    assert_eq!(run(&r, &["belongs"]).0, 2);
    assert_eq!(run(&r, &["belongs", "-f", "a("]).0, 2);
}

#[test]
fn belongs_json() {
    let r = root("eqb-json");
    let (_, out, _) = on(&r, &["equery", "--json", "belongs", "/bin/gsed"]);
    assert_eq!(
        out.trim(),
        r#"{"cpv":"sys-apps/sed-4.10-r1","type":"obj","path":"/bin/gsed","target":null}"#
    );
}

#[test]
fn belongs_short_help_and_deprecated_earlyout() {
    // Behaviour source: gentoolkit 0.8.2, equery/belongs.py:77-90 (options)
    // and :120-121 (short/long opts: --earlyout is accepted like --early-out).
    let r = root("eqb-opts");
    let (rc, out, _) = run(&r, &["belongs", "-h"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with("usage: equery belongs"), "{out}");
    let (rc, early, _) = on(&r, &["equery", "-q", "belongs", "--earlyout", "sed"]);
    assert_eq!(rc, 0);
    let (_, plain, _) = on(&r, &["equery", "-q", "belongs", "sed"]);
    assert_eq!(early.lines().count(), 1, "{early}");
    assert!(plain.lines().count() > 1, "{plain}");
}

#[test]
fn files_exact_name_flag_is_accepted() {
    // Behaviour source: gentoolkit 0.8.2, equery/files.py:287-293: -e,
    // --exact-name is a legacy no-op the parser still accepts.
    let r = root("eqf-exact");
    let (rc, out, _) = run(&r, &["files", "-e", "sed"]);
    let (_, want, _) = run(&r, &["files", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(out, want);
}

#[test]
fn size_exact_name_warns_and_continues() {
    // Behaviour source: gentoolkit 0.8.2, equery/size.py:149-153: -e,
    // --exact-name warns that exact matching is the default, then continues.
    let r = root("eqs-exact");
    let (rc, _, err) = run(&r, &["size", "-e", "sed"]);
    assert_eq!(rc, 0);
    assert!(err.contains("exact-name"), "{err}");
    let (rc, _, err) = run(&r, &["size", "--exact-name", "nosuch"]);
    assert_eq!(rc, 1);
    assert!(err.contains("exact-name"), "{err}");
}
