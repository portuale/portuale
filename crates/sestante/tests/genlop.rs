//! `genlop` over a hand-written `emerge.log`. Times use `-g` so the
//! output does not depend on the time zone of the machine.

mod support;

use std::fs;
use std::path::PathBuf;

use support::{on, scratch};

/// 1700000000 is Tue Nov 14 22:13:20 2023 UTC.
const LOG: &str = "\
1700000000:  *** emerge --ask sys-apps/sed
1700000010:  >>> emerge (1 of 3) sys-apps/sed-4.9 to /
1700000050:  ::: completed emerge (1 of 3) sys-apps/sed-4.9 to /
1700000051:  >>> emerge (2 of 3) dev-libs/gtk+-3.24.1 to /
1700000151:  ::: completed emerge (2 of 3) dev-libs/gtk+-3.24.1 to /
1700000152:  === (3 of 3) Cleaning (sys-apps/sed-4.8::/x.ebuild)
1700000153:  === Unmerging... (sys-apps/sed-4.8)
1700000154:  >>> unmerge success: sys-apps/sed-4.8
1700003000:  >>> emerge (1 of 1) sys-apps/sed-4.9 to /
1700003100:  ::: completed emerge (1 of 1) sys-apps/sed-4.9 to /
1700004000:  >>> emerge (1 of 2) app-misc/foo-1.0-r1 to /
1700090000:  ::: completed emerge (1 of 2) app-misc/foo-1.0-r1 to /
1700091000:  >>> emerge (1 of 1) app-misc/Foo-2 to /
1700091000:  ::: completed emerge (1 of 1) app-misc/Foo-2 to /
1700092000:  >>> emerge (1 of 1) www-misc/foo-1.0-r1 to /
1700092000:  === Unmerging... (app-misc/foo-1.0-r1)
1700092005:  >>> unmerge success: app-misc/foo-1.0-r1
1700093001:  === sync
1700093030: === Sync completed for gentoo
1700093040: >>> Git pull in /x/y successful
";

fn log(name: &str) -> (PathBuf, String) {
    let r = scratch(name);
    let f = r.join("emerge.log");
    fs::write(&f, LOG).unwrap();
    let f = f.to_str().unwrap().to_string();
    (r, f)
}

fn genlop(name: &str, args: &[&str]) -> (u8, String, String) {
    let (r, f) = log(name);
    let mut v = vec!["genlop", "-f", f.as_str(), "-g"];
    v.extend(args);
    let (rc, out, err) = on(&r, &v);
    // The first line names the file, which differs per scratch dir.
    let out = match out.strip_prefix("using logfile ") {
        Some(t) => t.split_once('\n').map_or("", |(_, t)| t).to_string(),
        None => out,
    };
    (rc, out, err)
}

#[test]
fn a_name_lists_its_merges_and_times() {
    let (rc, out, _) = genlop("gl-name", &["-t", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        " * sys-apps/sed\n\n\
         \x20    Tue Nov 14 22:14:10 2023 >>> sys-apps/sed-4.9\n\
         \x20      merge time: 40 seconds.\n\n\
         \x20    Tue Nov 14 23:05:00 2023 >>> sys-apps/sed-4.9\n\
         \x20      merge time: 1 minute and 40 seconds.\n\n"
    );
}

#[test]
fn a_name_is_exact_and_case_does_not_matter_unless_capital_s() {
    let (_, out, _) = genlop("gl-case", &["FOO"]);
    assert_eq!(out.matches(">>>").count(), 2);
    let (_, out, _) = genlop("gl-sens", &["-S", "foo"]);
    assert_eq!(out.matches(">>>").count(), 1);
    let (rc, out, err) = genlop("gl-part", &["fo"]);
    assert_eq!((rc, out.as_str()), (1, ""));
    assert_eq!(err, "!!! Error: no merge found for 'fo'\n");
}

#[test]
fn a_category_and_a_full_version_narrow_the_match() {
    let (_, out, _) = genlop("gl-cat", &["app-misc/"]);
    assert!(out.starts_with(" * app-misc/\n\n"));
    assert_eq!(out.matches(">>>").count(), 2);
    let (rc, out, _) = genlop("gl-ver", &["app-misc/foo-1.0-r1"]);
    assert_eq!((rc, out.matches(">>>").count()), (0, 1));
    // A version prefix is not enough for a merge.
    let (rc, ..) = genlop("gl-verpre", &["app-misc/foo-1.0"]);
    assert_eq!(rc, 1);
}

#[test]
fn a_plus_in_a_name_is_literal() {
    let (rc, out, _) = genlop("gl-plus", &["gtk+"]);
    assert_eq!(rc, 0);
    assert!(out.contains(">>> dev-libs/gtk+-3.24.1"));
}

#[test]
fn zero_merge_time_is_a_log_error() {
    let (_, out, _) = genlop("gl-zero", &["-t", "app-misc/Foo"]);
    assert!(out.contains("merge time: log error; merge time unknown.\n\n"));
}

#[test]
fn search_uses_a_regular_expression() {
    let (_, out, _) = genlop("gl-search", &["-s", "^app-misc/f"]);
    assert!(out.starts_with(" * matches found:\n\n"));
    assert_eq!(out.matches(">>>").count(), 2);
    let (rc, _, err) = genlop("gl-badre", &["-s", "("]);
    assert_eq!(rc, 2);
    assert!(err.contains("invalid pattern"));
}

#[test]
fn list_shows_merges_and_unmerge_adds_the_unmerges_in_time_order() {
    let (_, out, _) = genlop("gl-list", &["-l"]);
    assert!(out.starts_with(" * packages merged:\n\n"));
    assert_eq!(
        (out.matches(">>>").count(), out.matches("<<<").count()),
        (5, 0)
    );
    let (_, out, _) = genlop("gl-both", &["-l", "-u"]);
    assert!(out.starts_with(" * packages merged and unmerged:\n\n"));
    let order: Vec<&str> = out.lines().filter(|l| l.contains("<<<")).collect();
    assert_eq!(order.len(), 2);
    assert!(out.find("sed-4.8").unwrap() > out.find("gtk+").unwrap());
    // `-u` alone lists the unmerges only.
    let (_, out, _) = genlop("gl-unm", &["-u"]);
    assert!(out.starts_with(" * packages unmerged:\n\n"));
    assert_eq!(
        (out.matches(">>>").count(), out.matches("<<<").count()),
        (0, 2)
    );
    let (_, out, _) = genlop("gl-unmname", &["-u", "foo"]);
    assert_eq!(out.matches("<<<").count(), 1);
}

#[test]
fn rsync_lists_syncs_and_git_pulls() {
    let (rc, out, _) = genlop("gl-r", &["-r"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "     rsync'ed at >>> Thu Nov 16 00:03:50 2023\n\
         \x20    Git pulled at >>> Thu Nov 16 00:04:00 2023\n"
    );
}

#[test]
fn dates_limit_the_history() {
    let (_, out, _) = genlop("gl-date", &["-l", "--date", "2023-11-15"]);
    let n = out.matches(">>>").count();
    // Local midnight of that day is within a day of the UTC one.
    assert!((2..=3).contains(&n), "{out}");
    let (rc, _, err) = genlop("gl-future", &["-l", "--date", "2999-01-01"]);
    assert_eq!(rc, 2);
    assert!(err.contains("future"));
    let (rc, _, err) = genlop("gl-baddate", &["-l", "--date", "soonish"]);
    assert_eq!(rc, 2);
    assert!(err.contains("invalid date"));
}

#[test]
fn json_lines() {
    let (_, out, _) = genlop("gl-json", &["--json", "-t", "gtk+"]);
    assert_eq!(
        out,
        "{\"event\":\"merge\",\"timestamp\":1700000151,\"time\":\"2023-11-14T22:15:51Z\",\"package\":\"dev-libs/gtk+-3.24.1\",\"merge_seconds\":100}\n"
    );
}

#[test]
fn the_log_defaults_to_the_one_under_the_root() {
    let r = scratch("gl-root");
    fs::create_dir_all(r.join("var/log")).unwrap();
    fs::write(r.join("var/log/emerge.log"), LOG).unwrap();
    let (rc, out, _) = on(&r, &["genlop", "-g", "gtk+"]);
    assert_eq!(rc, 0);
    assert!(out.starts_with(" * dev-libs/gtk+\n"));
    let (rc, _, err) = on(&scratch("gl-nolog"), &["genlop", "sed"]);
    assert_eq!(rc, 2);
    assert!(err.contains("cannot read"));
}

#[test]
fn unsupported_options_and_missing_targets_fail_with_two() {
    for o in ["-c", "-i", "-p", "-q", "--current"] {
        let (rc, _, err) = genlop("gl-later", &[o, "sed"]);
        assert_eq!(rc, 2, "{o}");
        assert!(err.contains("not implemented yet"), "{o}: {err}");
    }
    let (rc, _, err) = genlop("gl-bad", &["-z"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not an option"));
    let (rc, _, err) = genlop("gl-none", &[]);
    assert_eq!(rc, 2);
    assert!(err.contains("usage"));
}

#[test]
fn a_name_with_a_dash_and_a_version_is_split_at_the_first_dash_digit() {
    let r = scratch("gl-dash");
    let f = r.join("e.log");
    fs::write(
        &f,
        "10:  >>> emerge (1 of 1) dev-lang/x-y-2.0-r1 to /\n20:  ::: completed emerge (1 of 1) dev-lang/x-y-2.0-r1 to /\n",
    )
    .unwrap();
    let f = f.to_str().unwrap();
    let (rc, ..) = on(&r, &["genlop", "-f", f, "dev-lang/x-y-2.0-r1"]);
    assert_eq!(rc, 0);
    let (rc, ..) = on(&r, &["genlop", "-f", f, "dev-lang/x-y"]);
    assert_eq!(rc, 0);
}
