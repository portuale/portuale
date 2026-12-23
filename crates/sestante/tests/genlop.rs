//! `genlop` over a hand-written `emerge.log`. Times use `-g` so the
//! output does not depend on the time zone of the machine.
//!
//! Expected behaviour comes from genlop 0.30.12 (Perl, host `/usr/bin/genlop`),
//! read for behaviour only; `--json` is sestante's own (plan §2), and each
//! test names the function it reads or the decision it pins.

mod support;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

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

/// A bare name lists every merge of the package with its start time and
/// duration (genlop 0.30.12 `genlop:1170-1225`, `print_gtime` at `:419-453`).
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

/// A name match is case-insensitive unless `-S`, and an incomplete name is no
/// match (genlop 0.30.12 `genlop:455-544` `gen_regexp`, called without `/i`
/// only under `-S`).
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

/// `cat/` and a complete `cat/pf` narrow the match; a version prefix is not
/// enough for a merge (genlop 0.30.12 `genlop:504-530`, the target split in
/// `gen_regexp`).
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

/// `+` in a name is literal; genlop 0.30.12 escapes only `+` (`genlop:873`),
/// where sestante regex-escapes every literal part
/// (`LLM/code-notes/sestante/applets/genlop.md` `fn Matcher::new`).
#[test]
fn a_plus_in_a_name_is_literal() {
    let (rc, out, _) = genlop("gl-plus", &["gtk+"]);
    assert_eq!(rc, 0);
    assert!(out.contains(">>> dev-libs/gtk+-3.24.1"));
}

/// A merge whose start and end are the same second prints the original's
/// `log error; merge time unknown.` (genlop 0.30.12 `genlop:1207-1219`).
#[test]
fn zero_merge_time_is_a_log_error() {
    let (_, out, _) = genlop("gl-zero", &["-t", "app-misc/Foo"]);
    assert!(out.contains("merge time: log error; merge time unknown.\n\n"));
}

/// `-s` treats the argument as a regular expression (genlop 0.30.12
/// `genlop:455-544` `gen_regexp`); a bad pattern is exit 2 by the sestante
/// decision where the original dies (`genlop.md` `fn run`).
#[test]
fn search_uses_a_regular_expression() {
    let (_, out, _) = genlop("gl-search", &["-s", "^app-misc/f"]);
    assert!(out.starts_with(" * matches found:\n\n"));
    assert_eq!(out.matches(">>>").count(), 2);
    let (rc, _, err) = genlop("gl-badre", &["-s", "("]);
    assert_eq!(rc, 2);
    assert!(err.contains("invalid pattern"));
}

/// `-l` lists merges, `-l -u` both headings in time order and `-u` alone the
/// unmerges (genlop 0.30.12 `genlop:1174-1200`).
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

/// `-r` lists the syncs and git pulls from the log (genlop 0.30.12
/// `genlop:995-1030`, `sub rsync`).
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

/// `--date` is sestante's own filter (genlop 0.30.12 takes any Date::Manip
/// text); the accepted forms and the future-date error are in
/// `LLM/code-notes/sestante/applets/genlop.md` `fn run`.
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

/// `--json` is sestante's own output mode, not an original option (plan §2).
#[test]
fn json_lines() {
    let (_, out, _) = genlop("gl-json", &["--json", "-t", "gtk+"]);
    assert_eq!(
        out,
        "{\"event\":\"merge\",\"timestamp\":1700000151,\"time\":\"2023-11-14T22:15:51Z\",\"package\":\"dev-libs/gtk+-3.24.1\",\"merge_seconds\":100}\n"
    );
}

/// The default log is `<root>/var/log/emerge.log` (genlop 0.30.12
/// `genlop:87-92` `get_logdir`, adapted to `--root`); an unreadable log is
/// exit 2 by the sestante decision (`genlop.md` `fn run`).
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

/// An unknown option and no target are exit 2 by the sestante decision
/// (plan §2); genlop 0.30.12 exits 255 and prints its help with 0
/// (`genlop.md` `fn run`).
#[test]
fn unknown_options_and_missing_targets_fail_with_two() {
    let (rc, _, err) = genlop("gl-bad", &["-z"]);
    assert_eq!(rc, 2);
    assert!(err.contains("not an option"));
    let (rc, _, err) = genlop("gl-none", &[]);
    assert_eq!(rc, 2);
    assert!(err.contains("usage"));
}

// `-c`, `-i`, `-p` and the `-q` no-op. Behaviour source for all
// of these tests is the original genlop 0.30.12 (Perl, host `/usr/bin/genlop`):
// `current()` for `-c`, `pretend()` for `-p`, `info()` for `-i`, and the `-q`
// online-query flag (obsolete, parsed and ignored here). Deterministic: every
// test uses a hand-written emerge.log under `--root` plus a fixture /proc
// tree for `-c`; the host /proc, the network and `EMERGE_LOG_DIR` are never
// read. The two live-duration lines of `-c` come from the clock, so they are
// asserted by shape; everything else is byte-exact.

/// A root with `var/log/emerge.log` holding `log`, so `-c`/`-i`/`-p` use the
/// default log path under `--root`.
fn root_log(name: &str, log: &str) -> PathBuf {
    let r = scratch(name);
    fs::create_dir_all(r.join("var/log")).unwrap();
    fs::write(r.join("var/log/emerge.log"), log).unwrap();
    r
}

/// A fake `sandbox` process under `<root>/proc/<pid>/cmdline`, NUL-separated
/// like the real file; the bracketed token is what `ps` shows for a merge.
fn sandbox_proc(root: &std::path::Path, pid: &str, cmdline: &[u8]) {
    let d = root.join("proc").join(pid);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("cmdline"), cmdline).unwrap();
}

/// `genlop -g ...` on the default log under the root.
fn run_g(root: &std::path::Path, args: &[&str]) -> (u8, String, String) {
    let mut a = vec!["genlop", "-g"];
    a.extend(args);
    on(root, &a)
}

const CUR_LOG: &str = "\
1700000000:  *** emerge --ask sys-apps/sed\n\
1700000010:  >>> emerge (1 of 2) sys-apps/sed-4.9 to /\n\
1700000050:  ::: completed emerge (1 of 2) sys-apps/sed-4.9 to /\n\
1700000100:  >>> emerge (2 of 2) sys-apps/sed-4.10 to /\n";

/// `-c` names the merge a fixture sandbox process runs, its position in the
/// run, and the ETA from the log history (genlop 0.30.12 `current()`). The
/// fixture merge started long ago, so the ETA is deterministically "any time
/// now."; only the live elapsed line is asserted by shape.
#[test]
fn current_shows_the_running_merge_and_an_eta() {
    let r = root_log("gl-cur", CUR_LOG);
    sandbox_proc(&r, "123", b"sandbox\0[sys-apps/sed-4.10]\0");
    let (rc, out, err) = run_g(&r, &["-c"]);
    assert_eq!(rc, 0);
    assert_eq!(err, "");
    let mut lines = out.lines();
    assert_eq!(lines.next(), Some(""));
    assert_eq!(lines.next(), Some(" Currently merging 2 out of 2"));
    assert_eq!(lines.next(), Some(""));
    assert_eq!(lines.next(), Some(" * sys-apps/sed-4.10"));
    assert_eq!(lines.next(), Some(""));
    let live = lines.next().unwrap();
    assert!(live.starts_with("       current merge time: "), "{live}");
    assert!(live.ends_with('.'), "{live}");
    assert_eq!(lines.next(), Some("       ETA: any time now."));
    assert_eq!(lines.next(), None);
}

/// `-c` words a sub-minute elapsed time the way genlop does (genlop 0.30.12
/// `print_gtime()` with `current_found`: "less than a minute"). The log is
/// written at test time so the elapsed time is deterministically under a
/// minute; the history average is fixed, only the ETA value moves.
#[test]
fn current_time_under_a_minute_is_worded_like_genlop() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let start = now - 30;
    let log = format!(
        "{}:  >>> emerge (1 of 1) sys-apps/sed-4.9 to /\n{}:  ::: completed emerge (1 of 1) sys-apps/sed-4.9 to /\n{}:  >>> emerge (1 of 1) sys-apps/sed-4.10 to /\n",
        start - 200,
        start - 100,
        start,
    );
    let r = root_log("gl-curmin", &log);
    sandbox_proc(&r, "7", b"sandbox\0[sys-apps/sed-4.10]\0");
    let (rc, out, _) = run_g(&r, &["-c"]);
    assert_eq!(rc, 0);
    assert!(
        out.contains("       current merge time: less than a minute.\n"),
        "{out}"
    );
    let eta = out.lines().find(|l| l.starts_with("       ETA: ")).unwrap();
    assert!(eta.ends_with('.'), "{eta}");
}

/// `-c` with no sandbox process under `<root>/proc` reports the original's
/// error text (genlop 0.30.12 `current()`); the exit follows the sestante
/// convention (1 when nothing was shown).
#[test]
fn current_without_a_sandbox_process_reports_no_merge() {
    let r = root_log(
        "gl-curno",
        "1700000010:  >>> emerge (1 of 1) sys-apps/sed-4.9 to /\n\
         1700000050:  ::: completed emerge (1 of 1) sys-apps/sed-4.9 to /\n",
    );
    let (rc, out, err) = run_g(&r, &["-c"]);
    assert_eq!(rc, 1);
    assert_eq!(out, "");
    assert_eq!(
        err,
        "!!! Error: no working merge found.\n\
         (the -c option only works if there is an ongoing compilation, see manpage)\n"
    );
}

const INFO_LOG: &str = "\
1700000010:  >>> emerge (1 of 2) sys-apps/sed-4.9 to /\n\
1700000050:  ::: completed emerge (1 of 2) sys-apps/sed-4.9 to /\n\
1700000100:  >>> emerge (2 of 2) sys-apps/sed-4.9 to /\n\
1700000200:  ::: completed emerge (2 of 2) sys-apps/sed-4.9 to /\n";

/// An installed entry for the `-i` tests: the ebuild holds the IUSE flags,
/// the USE file the enabled ones, plus the three flag files genlop prints.
fn installed_sed(r: &std::path::Path) {
    use support::entry;
    entry(
        r,
        "sys-apps",
        "sed-4.9",
        "0",
        "",
        &[
            ("sed-4.9.ebuild", "IUSE=\"foo bar\"\n"),
            ("USE", "foo\n"),
            ("CFLAGS", "-O2\n"),
            ("CXXFLAGS", "-O2 -pipe\n"),
            ("LDFLAGS", "-Wl,-O1\n"),
        ],
    );
}

/// `-i` prints the totals and average over the log history, then the
/// installed ebuild: install date, USE with the unused flags negated, and the
/// three flag files (genlop 0.30.12 `info()`).
#[test]
fn info_shows_totals_and_the_installed_build() {
    let r = root_log("gl-info", INFO_LOG);
    installed_sed(&r);
    let (rc, out, err) = run_g(&r, &["-i", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(err, "");
    assert_eq!(
        out,
        " * sys-apps/sed\n\
         \n\
         \n   Total builds: 2\n\
         \x20  Global build time: 2 minutes and 20 seconds.\n\
         \x20  Average merge time: 1 minute and 10 seconds.\n\
         \n   Info about currently installed ebuild:\n\
         \n   * sys-apps/sed-4.9\n\
         \x20  Install date: Tue Nov 14 22:16:40 2023\n\
         \x20  USE=\"foo -bar\"\n\
         \x20  CFLAGS=\"-O2\"   CXXFLAGS=\"-O2 -pipe\"   LDFLAGS=\"-Wl,-O1\"\n"
    );
}

/// `-i` with only instant merges reports the unknown total the original
/// prints instead of a zero average (genlop 0.30.12 `info()`).
#[test]
fn info_with_only_instant_merges_reports_unknown_total() {
    let r = root_log(
        "gl-infozero",
        "1700000100:  >>> emerge (1 of 1) sys-apps/sed-4.9 to /\n\
         1700000100:  ::: completed emerge (1 of 1) sys-apps/sed-4.9 to /\n",
    );
    installed_sed(&r);
    let (rc, out, _) = run_g(&r, &["-i", "sed"]);
    assert_eq!(rc, 0);
    assert!(
        out.starts_with(" * sys-apps/sed\n\n\nTotal merge time unknown.\n\n"),
        "{out}"
    );
    assert!(
        out.contains("\n   Info about currently installed ebuild:\n"),
        "{out}"
    );
}

/// `-i` with no installed ebuild says so (genlop 0.30.12 `info()`).
#[test]
fn info_without_an_installed_ebuild_says_so() {
    let r = root_log("gl-infonone", INFO_LOG);
    let (rc, out, _) = run_g(&r, &["-i", "sed"]);
    assert_eq!(rc, 0);
    assert!(
        out.ends_with("\n   Info about currently installed ebuild:\n   none installed.\n"),
        "{out}"
    );
}

/// `-p` averages every finished merge of the named package and sums one
/// average per package (genlop 0.30.12 `pretend()` reading piped
/// `emerge -p` output; package arguments are ours so tests stay in-process).
#[test]
fn pretend_averages_the_log_history() {
    let r = root_log("gl-pre", INFO_LOG);
    let (rc, out, err) = run_g(&r, &["-p", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(err, "");
    assert_eq!(
        out,
        "These are the pretended packages: (this may take a while; wait...)\n\n\
         \n\nEstimated update time: 1 minute and 10 seconds.\n"
    );
}

/// `-p` for a package with no history names it in both error lines
/// (genlop 0.30.12 `pretend()`); the exit follows the sestante convention.
#[test]
fn pretend_without_history_names_the_package() {
    let r = root_log("gl-preno", INFO_LOG);
    let (rc, out, err) = run_g(&r, &["-p", "nosuch"]);
    assert_eq!(rc, 1);
    assert_eq!(
        out,
        "These are the pretended packages: (this may take a while; wait...)\n\n"
    );
    assert_eq!(
        err,
        "\n!!! Error: couldn't get previous merge of nosuch; skipping...\
         \n!!! Error: nosuch never merged; estimated time unknown.\n"
    );
}

/// `-p` with neither arguments nor piped input reports the original's error
/// (genlop 0.30.12 `pretend()`); standard input is only read when it is not a
/// terminal, so this never blocks.
#[test]
fn pretend_without_packages_reports_nothing_pretended() {
    let r = root_log("gl-preempty", INFO_LOG);
    // A process of its own: in-process, `-p` would read the harness's stdin.
    let o = Command::new(env!("CARGO_BIN_EXE_sestante"))
        .args(["genlop", "--root"])
        .arg(&r)
        .args(["-g", "-p"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let out = String::from_utf8(o.stdout).unwrap();
    let err = String::from_utf8(o.stderr).unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(
        out,
        "These are the pretended packages: (this may take a while; wait...)\n\n"
    );
    assert_eq!(err, "\n!!! Error: no pretended packages found.\n");
}

/// `-q` is genlop 0.30.12's obsolete linuxhowtos query flag (`genlop:303`):
/// parsed (also bundled) and ignored here with no network (`genlop.md`
/// `fn run`).
#[test]
fn quiet_is_parsed_and_changes_nothing() {
    let plain = genlop("gl-qplain", &["-t", "sed"]);
    assert_eq!(plain, genlop("gl-qflag", &["-q", "-t", "sed"]));
    assert_eq!(plain, genlop("gl-qcomb", &["-tq", "sed"]));
    let (rc, _, err) = genlop("gl-qalone", &["-q"]);
    assert_eq!(rc, 2);
    assert!(err.contains("usage"), "{err}");
}

/// `-p` JSON: one prediction object per package plus the total, in sestante's
/// own output mode (plan §2; the fields are in `genlop.md`
/// `fn show_pretend`).
#[test]
fn pretend_json_lines() {
    let r = root_log("gl-prejson", INFO_LOG);
    let (rc, out, _) = on(&r, &["genlop", "--json", "-g", "-p", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "{\"event\":\"prediction\",\"name\":\"sed\",\"prediction\":70}\n\
         {\"event\":\"pretend_total\",\"prediction\":70}\n"
    );
}

/// `-c` JSON carries the same fields as the text lines; the elapsed time
/// moves, so only the shape around it is pinned. `--json` is sestante's own
/// output mode (plan §2; `genlop.md` `fn show_current`).
#[test]
fn current_json_lines() {
    let r = root_log("gl-curjson", CUR_LOG);
    sandbox_proc(&r, "123", b"sandbox\0[sys-apps/sed-4.10]\0");
    let (rc, out, _) = on(&r, &["genlop", "--json", "-g", "-c"]);
    assert_eq!(rc, 0);
    assert!(
        out.starts_with(
            "{\"event\":\"current\",\"package\":\"sys-apps/sed-4.10\",\
             \"position\":2,\"of\":2,\"elapsed\":"
        ),
        "{out}"
    );
    assert!(out.ends_with(",\"prediction\":40}\n"), "{out}");
}

/// The long `--current`, `--info` and `--pretend` spellings select the same
/// modes as the short ones (genlop 0.30.12 long options).
#[test]
fn long_modes_match_the_short_ones() {
    let r = root_log("gl-long", CUR_LOG);
    sandbox_proc(&r, "123", b"sandbox\0[sys-apps/sed-4.10]\0");
    let (rc, out, _) = run_g(&r, &["--current"]);
    assert_eq!(rc, 0);
    assert!(out.contains(" Currently merging 2 out of 2\n"), "{out}");
    let r = root_log("gl-longip", INFO_LOG);
    installed_sed(&r);
    let (rc, out, _) = run_g(&r, &["--info", "sed"]);
    assert_eq!(rc, 0);
    assert!(
        out.contains("   Average merge time: 1 minute and 10 seconds.\n"),
        "{out}"
    );
    let (rc, out, _) = run_g(&r, &["--pretend", "sed"]);
    assert_eq!(rc, 0);
    assert!(
        out.contains("Estimated update time: 1 minute and 10 seconds.\n"),
        "{out}"
    );
}

/// `-i` JSON: the totals object and one object per installed ebuild, in
/// sestante's own output mode (plan §2; the fields are in `genlop.md`
/// `fn show_info`).
#[test]
fn info_json_lines() {
    let r = root_log("gl-infojson", INFO_LOG);
    installed_sed(&r);
    let (rc, out, _) = on(&r, &["genlop", "--json", "-g", "-i", "sed"]);
    assert_eq!(rc, 0);
    assert_eq!(
        out,
        "{\"event\":\"info\",\"package\":\"sys-apps/sed\",\"builds\":2,\"total\":140,\"average\":70}\n\
         {\"event\":\"installed\",\"package\":\"sys-apps/sed-4.9\",\"installed\":1700000200,\
         \"time\":\"2023-11-14T22:16:40Z\",\"use\":[\"foo\"],\"unused_use\":[\"bar\"],\
         \"cflags\":\"-O2\",\"cxxflags\":\"-O2 -pipe\",\"ldflags\":\"-Wl,-O1\"}\n"
    );
}

/// A name with its own dash is split at the first `-digit`, so `x-y` and
/// `x-y-2.0-r1` both match (genlop 0.30.12 `genlop:514-525`; sestante keeps
/// the tail genlop dropped, `genlop.md` `fn Matcher::new`).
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
